use anyhow::anyhow;
use serde_json::value::RawValue;
#[cfg(feature = "csharp")]
use std::{io, path::Path, process::Stdio};

use std::collections::HashMap;
use uuid::Uuid;
#[cfg(feature = "csharp")]
use windmill_parser_csharp::parse_csharp_reqs;

#[cfg(feature = "csharp")]
use itertools::Itertools;
#[cfg(feature = "csharp")]
use tokio::{fs::File, io::AsyncReadExt, process::Command};
#[cfg(feature = "csharp")]
use windmill_common::worker::write_file;

#[cfg(feature = "csharp")]
use crate::global_cache::save_cache;
use windmill_common::error::{self, Error};
#[cfg(feature = "csharp")]
use windmill_queue::append_logs;

use windmill_queue::CanceledBy;

#[cfg(feature = "csharp")]
use crate::{
    common::{
        build_command_with_isolation, check_executor_binary_exists, create_args_and_out_file,
        ensure_regular_job_files, get_reserved_variables, read_result, resolve_nsjail_timeout,
        resolve_nsjail_tmp_mount_block, script_envars, start_child_process, DEV_CONF_NSJAIL,
    },
    get_proxy_envs_for_lang,
    handle_child::handle_child,
    is_sandboxing_enabled, read_ee_registry_with_workspace_override, CSHARP_CACHE_DIR,
    DISABLE_NUSER, DOTNET_PATH, HOME_ENV, NSJAIL_PATH, NUGET_CONFIG, PATH_ENV, PROXY_ENVS,
    TRACING_PROXY_CA_CERT_PATH, TZ_ENV,
};
#[cfg(feature = "csharp")]
use windmill_common::scripts::ScriptLang;

use crate::common::OccupancyMetrics;
use windmill_common::client::AuthedClient;

#[cfg(all(windows, feature = "csharp"))]
use crate::SYSTEM_ROOT;

#[cfg(all(unix, feature = "csharp"))]
const CSHARP_BUILD_OUTPUT: &str = "out/Main";
#[cfg(all(windows, feature = "csharp"))]
const CSHARP_BUILD_OUTPUT: &str = "out/Main.exe";

#[cfg(feature = "csharp")]
const NSJAIL_CONFIG_RUN_CSHARP_CONTENT: &str = include_str!("../nsjail/run.csharp.config.proto");
#[cfg(feature = "csharp")]
const NSJAIL_CONFIG_BUILD_CSHARP_CONTENT: &str =
    include_str!("../nsjail/build.csharp.config.proto");

#[cfg(feature = "csharp")]
#[cfg(windows)]
const DOTNET_ROOT_DEFAULT: &str = "C:\\Program Files\\dotnet";

#[cfg(feature = "csharp")]
#[cfg(unix)]
const DOTNET_ROOT_DEFAULT: &str = "/usr/share/dotnet";

#[cfg(feature = "csharp")]
const DOTNET_TARGET_FRAMEWORK_DEFAULT: &str = "net9.0";

#[cfg(feature = "csharp")]
lazy_static::lazy_static! {
    static ref DOTNET_ROOT: String = std::env::var("DOTNET_ROOT").unwrap_or_else(|_| DOTNET_ROOT_DEFAULT.to_string());
    static ref DOTNET_TARGET_FRAMEWORK: String = std::env::var("DOTNET_TARGET_FRAMEWORK").unwrap_or_else(|_| DOTNET_TARGET_FRAMEWORK_DEFAULT.to_string());
}

#[cfg(feature = "csharp")]
const CSHARP_OBJECT_STORE_PREFIX: &str =
    const_format::concatcp!(crate::global_cache::TARGET, "_csharpbin/");

#[cfg(feature = "csharp")]
const CSHARP_WRAPPER_VERSION: &str = "wrapper-v2";

/// Cache key of a C# build. The run path and the deploy-time prebuild must derive it the
/// same way or the prebuilt binary is never found and gets rebuilt on first run.
#[cfg(feature = "csharp")]
async fn csharp_cache_key(
    code: &str,
    requirements_o: Option<&str>,
    w_id: &str,
    modules: Option<&HashMap<String, windmill_common::scripts::ScriptModule>>,
) -> String {
    // The SDK project globs every `.cs` under the job dir, so companion modules are
    // compiled into the binary this key names and have to be part of it.
    // The generated wrapper is compiled into the binary too: bump the version when it
    // changes, or binaries built with the previous wrapper keep running.
    let base = format!(
        "{}{}{}{}",
        code,
        requirements_o.unwrap_or(""),
        DOTNET_TARGET_FRAMEWORK.as_str(),
        CSHARP_WRAPPER_VERSION
    );
    let mut hash = crate::worker::artifact_cache_name(base, modules);
    hash.push_str(&crate::workspace_registry_cache_suffix(w_id).await);
    hash
}

#[cfg(feature = "csharp")]
pub async fn generate_nuget_lockfile(
    job_id: &Uuid,
    code: &str,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    job_dir: &str,
    conn: &Connection,
    worker_name: &str,
    w_id: &str,
    occupancy_metrics: &mut OccupancyMetrics,
) -> error::Result<String> {
    check_executor_binary_exists("dotnet", DOTNET_PATH.as_str(), "C#")?;

    if let Some(nuget_config) = read_ee_registry_with_workspace_override(
        NUGET_CONFIG.read().await.clone(),
        "nuget_config",
        "nuget config",
        job_id,
        w_id,
        conn,
    )
    .await
    {
        if !nuget_config.trim().is_empty() {
            write_file(job_dir, "nuget.config", &nuget_config)?;
        }
    }

    let (reqs, lines_to_remove) = parse_csharp_reqs(code);

    gen_cs_proj(code, job_dir, reqs, lines_to_remove)?;

    // `dotnet restore` resolves and downloads packages but does not import their
    // MSBuild `build/*.targets`, so it runs no package code — only `dotnet publish`
    // (jailed below) does — so it runs unsandboxed.
    let mut gen_lockfile_cmd = Command::new(DOTNET_PATH.as_str());
    gen_lockfile_cmd
        .current_dir(job_dir)
        .env("DOTNET_CLI_HOME", &*CSHARP_CACHE_DIR)
        .env("NUGET_PACKAGES", format!("{}/nuget", *CSHARP_CACHE_DIR))
        .env("DOTNET_CLI_TELEMETRY_OPTOUT", "true")
        .env("DOTNET_NOLOGO", "true")
        // The SDK's first run otherwise generates an HTTPS dev certificate and puts the global
        // tools directory on PATH, in a home every worker sharing the cache may enter at once.
        .env("DOTNET_GENERATE_ASPNET_CERTIFICATE", "false")
        .env("DOTNET_ADD_GLOBAL_TOOLS_TO_PATH", "false")
        .env("MSBUILDDISABLENODEREUSE", "1")
        .env("DOTNET_ROOT", DOTNET_ROOT.as_str())
        .args(vec!["restore", "--use-lock-file"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    gen_lockfile_cmd
        .env("SystemRoot", SYSTEM_ROOT.as_str())
        .env("SystemRoot", SYSTEM_ROOT.as_str())
        .env(
            "TMP",
            std::env::var("TMP").unwrap_or_else(|_| "C:\\tmp".to_string()),
        )
        .env("USERPROFILE", crate::USERPROFILE_ENV.as_str())
        .env(
            "APPDATA",
            std::env::var("APPDATA")
                .unwrap_or_else(|_| format!("{}\\AppData\\Roaming", HOME_ENV.as_str())),
        )
        .env(
            "ProgramFiles",
            std::env::var("ProgramFiles").unwrap_or_else(|_| String::from("C:\\Program Files")),
        )
        .env(
            "LOCALAPPDATA",
            std::env::var("LOCALAPPDATA")
                .unwrap_or_else(|_| format!("{}\\AppData\\Local", HOME_ENV.as_str())),
        );

    let gen_lockfile_process =
        start_child_process(gen_lockfile_cmd, DOTNET_PATH.as_str(), true).await?;
    handle_child(
        job_id,
        conn,
        mem_peak,
        canceled_by,
        gen_lockfile_process,
        false,
        worker_name,
        w_id,
        "dotnet restore",
        None,
        false,
        &mut Some(occupancy_metrics),
        None,
        None,
    )
    .await?;

    if let Err(e) = std::fs::remove_file(Path::new(job_dir).join("nuget.config")) {
        if e.kind() != io::ErrorKind::NotFound {
            Err(anyhow!("Error erasing nuget.config: {}", e))?;
        }
    }

    let path_lock = format!("{job_dir}/packages.lock.json");
    let mut file = File::open(path_lock).await?;
    let mut req_content = String::new();
    file.read_to_string(&mut req_content).await?;
    Ok(req_content)
}

#[cfg(not(feature = "csharp"))]
pub async fn generate_nuget_lockfile(
    _job_id: &Uuid,
    _code: &str,
    _mem_peak: &mut i32,
    _canceled_by: &mut Option<CanceledBy>,
    _job_dir: &str,
    _conn: &Connection,
    _worker_name: &str,
    _w_id: &str,
    _occupancy_metrics: &mut OccupancyMetrics,
) -> error::Result<String> {
    Err(anyhow!("C# is not available because the feature is not enabled").into())
}

#[cfg(feature = "csharp")]
fn gen_cs_proj(
    code: &str,
    job_dir: &str,
    reqs: Vec<(String, Option<String>)>,
    lines_to_remove: Vec<usize>,
) -> anyhow::Result<()> {
    let code = remove_lines_from_text(code, lines_to_remove);

    let pkgs = reqs
        .into_iter()
        .map(|(pkg, vrsion_o)| {
            let version = vrsion_o
                .map(|v| format!("Version=\"{v}\""))
                .unwrap_or("".to_string());
            format!("    <PackageReference Include=\"{pkg}\" {version}/>")
        })
        .join("\n");

    let item_group = if pkgs.is_empty() {
        "".to_string()
    } else {
        format!(
            r#"  <ItemGroup>
{pkgs}
  </ItemGroup>
"#
        )
    };

    let target_framework = DOTNET_TARGET_FRAMEWORK.as_str();
    write_file(
        job_dir,
        "Main.csproj",
        &format!(
            r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <OutputType>Exe</OutputType>
    <TargetFramework>{target_framework}</TargetFramework>
    <ImplicitUsings>enable</ImplicitUsings>
    <StartupObject>WindmillScriptCSharpInternal.Wrapper</StartupObject>
    <RestorePackagesWithLockFile>true</RestorePackagesWithLockFile>
  </PropertyGroup>
{item_group}
</Project>
"#
        ),
    )?;

    write_file(job_dir, "Script.cs", code.as_str())?;

    let sig_meta = windmill_parser_csharp::parse_csharp_sig_meta(code.as_str())?;
    let args = &sig_meta.main_sig.args;
    let class_name = sig_meta.class_name.unwrap_or("Script".to_string());
    let otyp = |x: &windmill_parser::Arg| {
        x.otyp
            .clone()
            .ok_or(anyhow!("Type not found for argument {}", x.name))
    };
    let args_class_body = &args
        .iter()
        .map(|x| {
            // The schema keys a verbatim identifier (`@class`) with its `@`, which is not
            // part of the C# name the serializer would match on.
            let json_name = if x.name.starts_with('@') {
                format!(
                    "[System.Text.Json.Serialization.JsonPropertyName(\"{}\")] ",
                    x.name
                )
            } else {
                String::new()
            };
            Ok(format!(
                "        {json_name}public {} {} {{ get; set; }}",
                otyp(x)?,
                &x.name
            ))
        })
        .collect::<Result<Vec<String>, anyhow::Error>>()?
        .join("\n");

    // An argument left out of args.json must take the default declared on Main, not
    // default(T). It is read back from the compiled method because the default
    // expression may name a constant the wrapper cannot see. The parser does not list
    // every parameter (`params T[] x` is not one), so Main is matched on the names it
    // does list and each default is looked up by name, never by position.
    let mut resolve_defaults = String::new();
    if args.iter().any(|x| x.has_default) {
        let names = args
            .iter()
            .map(|x| format!("\"{}\"", x.name.trim_start_matches('@')))
            .join(", ");
        resolve_defaults.push_str(&format!(
            r#"
                using JsonDocument __argsDoc = JsonDocument.Parse(__argsJson);
                var __mainParams = typeof({class_name})
                    .GetMethods(System.Reflection.BindingFlags.Public | System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Static)
                    .First(m => m.Name == "Main" && new string[] {{ {names} }}.All(n => m.GetParameters().Any(p => p.Name == n)))
                    .GetParameters();"#
        ));
        for (i, x) in args.iter().enumerate().filter(|(_, x)| x.has_default) {
            resolve_defaults.push_str(&format!(
                "\n                {t} __arg{i} = __argsDoc.RootElement.TryGetProperty(\"{n}\", out _) ? parsedArgs.{n} : DeclaredDefault<{t}>(__mainParams.First(p => p.Name == \"{c}\"));",
                t = otyp(x)?,
                n = x.name,
                c = x.name.trim_start_matches('@'),
            ));
        }
    }
    let spread = &args
        .iter()
        .enumerate()
        .map(|(i, x)| {
            if x.has_default {
                format!("__arg{i}")
            } else {
                format!("parsedArgs.{}", &x.name)
            }
        })
        .join(", ");

    let script_call = match (sig_meta.is_async, sig_meta.returns_void) {
        (true, true) => format!(
            r#"
            {class_name}.Main({spread}).Wait();
            File.WriteAllText("result.json", "null");
            "#
        ),
        (false, true) => format!(
            r#"
            {class_name}.Main({spread});
            File.WriteAllText("result.json", "null");
            "#
        ),

        (false, false) => format!(
            r#"
            var result = {class_name}.Main({spread});

            var jsonResult = JsonSerializer.Serialize(result);

            File.WriteAllText("result.json", jsonResult);"#
        ),
        (true, false) => format!(
            r#"
            var result = {class_name}.Main({spread}).Result;

            var jsonResult = JsonSerializer.Serialize(result);

            File.WriteAllText("result.json", jsonResult);"#
        ),
    };

    write_file(
        job_dir,
        "Wrapper.cs",
        &format!(
            r#"using System;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Threading.Tasks;

namespace WindmillScriptCSharpInternal {{

    struct Args {{
{args_class_body}
    }}

    class Wrapper
    {{
        static T DeclaredDefault<T>(System.Reflection.ParameterInfo p) => p.DefaultValue is T v ? v : default;

        static void Main(string[] args)
        {{
            string __argsJson = File.ReadAllText("args.json");
            Args parsedArgs = JsonSerializer.Deserialize<Args>(__argsJson);

            try
            {{{resolve_defaults}
                {script_call}
            }}
            catch (Exception ex)
            {{
                Console.Error.WriteLine("Unhandeled Exception: " + ex.ToString());
                Environment.Exit(1);
            }}
        }}
    }}
}}
"#,
        ),
    )?;

    Ok(())
}

#[cfg(feature = "csharp")]
async fn build_cs_proj(
    job_id: &Uuid,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    job_dir: &str,
    conn: &Connection,
    worker_name: &str,
    w_id: &str,
    base_internal_url: &str,
    hash: &str,
    occupancy_metrics: &mut OccupancyMetrics,
) -> error::Result<String> {
    if let Some(nuget_config) = read_ee_registry_with_workspace_override(
        NUGET_CONFIG.read().await.clone(),
        "nuget_config",
        "nuget config",
        job_id,
        w_id,
        conn,
    )
    .await
    {
        if !nuget_config.trim().is_empty() {
            write_file(job_dir, "nuget.config", &nuget_config)?;
        }
    }

    let out_dir = format!("{job_dir}/out");
    let publish_args = vec![
        "publish",
        "--configuration",
        "Release",
        "-o",
        out_dir.as_str(),
        "--no-self-contained",
        "-p:PublishSingleFile=true",
        "-p:IncludeNativeLibrariesForSelfExtract=true",
    ];
    // `dotnet publish` imports and runs the MSBuild targets/tasks of restored NuGet
    // packages (a package's build/*.targets execute at build, not at restore), i.e.
    // arbitrary package code. Confine it under nsjail when sandboxing is on, the same
    // way the run step is; HOME is set to /tmp by the config, keep_env passes the
    // explicit dotnet/proxy vars, and the job dir + shared nuget cache are writable.
    // Without sandboxing, publish runs directly with no isolation.
    // mut is required by the #[cfg(windows)] env block below; unused on unix.
    #[allow(unused_mut)]
    let mut build_cs_cmd = if is_sandboxing_enabled() {
        std::fs::create_dir_all(&*CSHARP_CACHE_DIR)?;
        let nsjail_timeout = resolve_nsjail_timeout(conn, w_id, *job_id, None).await;
        write_file(
            job_dir,
            "build.config.proto",
            NSJAIL_CONFIG_BUILD_CSHARP_CONTENT
                .replace("{TIMEOUT}", &nsjail_timeout)
                .replace("{JOB_DIR}", job_dir)
                .replace("{CSHARP_CACHE_DIR}", &*CSHARP_CACHE_DIR)
                .replace("{DOTNET_ROOT}", DOTNET_ROOT.as_str())
                .replace("{CLONE_NEWUSER}", &(!*DISABLE_NUSER).to_string())
                .replace("{TRACING_PROXY_CA_CERT_PATH}", &*TRACING_PROXY_CA_CERT_PATH)
                .replace("#{DEV}", DEV_CONF_NSJAIL)
                .replace(
                    "{TMP_MOUNT_BLOCK}",
                    &resolve_nsjail_tmp_mount_block(job_dir).await,
                )
                .as_str(),
        )?;
        let mut nsjail_args = vec!["--config", "build.config.proto", "--", DOTNET_PATH.as_str()];
        nsjail_args.extend(publish_args.iter().copied());
        let mut cmd = Command::new(NSJAIL_PATH.as_str());
        cmd.current_dir(job_dir)
            .env_clear()
            .env("PATH", PATH_ENV.as_str())
            .env("BASE_INTERNAL_URL", base_internal_url)
            .env("DOTNET_CLI_HOME", &*CSHARP_CACHE_DIR)
            .env("NUGET_PACKAGES", format!("{}/nuget", *CSHARP_CACHE_DIR))
            .env("DOTNET_CLI_TELEMETRY_OPTOUT", "true")
            .env("DOTNET_NOLOGO", "true")
            .env("DOTNET_GENERATE_ASPNET_CERTIFICATE", "false")
            .env("DOTNET_ADD_GLOBAL_TOOLS_TO_PATH", "false")
            .env("MSBUILDDISABLENODEREUSE", "1")
            .env("DOTNET_ROOT", DOTNET_ROOT.as_str())
            .envs(PROXY_ENVS.clone())
            .envs(&*crate::worker::WHITELIST_ENVS)
            .args(nsjail_args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd
    } else {
        let mut cmd = Command::new(DOTNET_PATH.as_str());
        cmd.current_dir(job_dir)
            .env_clear()
            .env("PATH", PATH_ENV.as_str())
            .env("BASE_INTERNAL_URL", base_internal_url)
            .env("HOME", HOME_ENV.as_str())
            .env("DOTNET_CLI_HOME", &*CSHARP_CACHE_DIR)
            .env("NUGET_PACKAGES", format!("{}/nuget", *CSHARP_CACHE_DIR))
            .env("DOTNET_CLI_TELEMETRY_OPTOUT", "true")
            .env("DOTNET_NOLOGO", "true")
            .env("DOTNET_GENERATE_ASPNET_CERTIFICATE", "false")
            .env("DOTNET_ADD_GLOBAL_TOOLS_TO_PATH", "false")
            .env("MSBUILDDISABLENODEREUSE", "1")
            .env("DOTNET_ROOT", DOTNET_ROOT.as_str())
            .args(publish_args.clone())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd
    };

    #[cfg(windows)]
    build_cs_cmd
        .env("SystemRoot", SYSTEM_ROOT.as_str())
        .env(
            "TMP",
            std::env::var("TMP").unwrap_or_else(|_| "C:\\tmp".to_string()),
        )
        .env("USERPROFILE", crate::USERPROFILE_ENV.as_str())
        .env(
            "APPDATA",
            std::env::var("APPDATA")
                .unwrap_or_else(|_| format!("{}\\AppData\\Roaming", HOME_ENV.as_str())),
        )
        .env(
            "ProgramFiles",
            std::env::var("ProgramFiles").unwrap_or_else(|_| String::from("C:\\Program Files")),
        )
        .env(
            "LOCALAPPDATA",
            std::env::var("LOCALAPPDATA")
                .unwrap_or_else(|_| format!("{}\\AppData\\Local", HOME_ENV.as_str())),
        );

    let build_cs_executable = if is_sandboxing_enabled() {
        NSJAIL_PATH.as_str()
    } else {
        DOTNET_PATH.as_str()
    };
    let build_cs_process = start_child_process(build_cs_cmd, build_cs_executable, true).await?;
    handle_child(
        job_id,
        conn,
        mem_peak,
        canceled_by,
        build_cs_process,
        // jailed when sandboxing is on, so mem sampling finds the real process
        is_sandboxing_enabled(),
        worker_name,
        w_id,
        "dotnet publish",
        None,
        false,
        &mut Some(occupancy_metrics),
        None,
        None,
    )
    .await?;
    append_logs(job_id, w_id, "\n\n", conn).await;
    if let Err(e) = std::fs::remove_file(Path::new(job_dir).join("nuget.config")) {
        if e.kind() != io::ErrorKind::NotFound {
            Err(anyhow!("Error erasing nuget.config: {}", e))?;
        }
    }

    let bin_path = format!("{}/{hash}", *CSHARP_CACHE_DIR);
    // The build ran package code with the job dir writable: its output is taken only if it
    // is a regular file there, as it is then cached and mounted into the run, and so are the
    // files the worker writes into the job dir after it.
    ensure_regular_job_files(
        job_dir,
        &[
            CSHARP_BUILD_OUTPUT,
            "args.json",
            "result.json",
            "run.config.proto",
        ],
    )?;
    let target = format!("{job_dir}/{CSHARP_BUILD_OUTPUT}");

    match save_cache(
        &bin_path,
        &format!("{CSHARP_OBJECT_STORE_PREFIX}{hash}"),
        &target,
        false,
    )
    .await
    {
        Err(e) => {
            let em = format!("could not save {job_dir}/out/Main to C# cache: {e:?}",);
            tracing::error!(em);
            Ok(em)
        }
        Ok(logs) => Ok(logs),
    }
}

/// Build a deployed C# script ahead of its first run and push the binary to the shared
/// cache.
#[cfg(feature = "csharp")]
pub async fn prebuild_csharp_binary(
    job: &MiniPulledJob,
    code: &str,
    lock: &str,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    job_dir: &str,
    conn: &Connection,
    worker_name: &str,
    base_internal_url: &str,
    occupancy_metrics: &mut OccupancyMetrics,
    modules: Option<&HashMap<String, windmill_common::scripts::ScriptModule>>,
) -> error::Result<Option<String>> {
    check_executor_binary_exists("dotnet", DOTNET_PATH.as_str(), "C#")?;

    let hash = csharp_cache_key(code, Some(lock), &job.workspace_id, modules).await;
    let remote_path = format!("{CSHARP_OBJECT_STORE_PREFIX}{hash}");
    if crate::global_cache::exists_in_object_store(&remote_path).await {
        return Ok(None);
    }

    let (reqs, lines_to_remove) = parse_csharp_reqs(code);
    gen_cs_proj(code, job_dir, reqs, lines_to_remove)?;
    write_file(job_dir, "packages.lock.json", lock)?;

    let logs = build_cs_proj(
        &job.id,
        mem_peak,
        canceled_by,
        job_dir,
        conn,
        worker_name,
        &job.workspace_id,
        base_internal_url,
        &hash,
        occupancy_metrics,
    )
    .await?;
    crate::global_cache::ensure_pushed_to_object_store(&remote_path).await?;
    Ok(Some(logs))
}

#[cfg(feature = "csharp")]
fn remove_lines_from_text(contents: &str, indices_to_remove: Vec<usize>) -> String {
    let mut result = Vec::new();

    for (i, line) in contents.lines().enumerate() {
        if !indices_to_remove.contains(&i) {
            result.push(line);
        }
    }

    result.join("\n")
}

use windmill_common::worker::Connection;
use windmill_queue::MiniPulledJob;

#[cfg(not(feature = "csharp"))]
pub async fn handle_csharp_job(
    _mem_peak: &mut i32,
    _canceled_by: &mut Option<CanceledBy>,
    _job: &MiniPulledJob,
    _conn: &Connection,
    _client: &AuthedClient,
    _parent_runnable_path: Option<String>,
    _inner_content: &str,
    _job_dir: &str,
    _requirements_o: Option<&String>,
    _shared_mount: &str,
    _base_internal_url: &str,
    _worker_name: &str,
    _envs: HashMap<String, String>,
    _occupancy_metrics: &mut OccupancyMetrics,
    _modules: Option<&HashMap<String, windmill_common::scripts::ScriptModule>>,
) -> Result<Box<RawValue>, Error> {
    Err(anyhow!("C# is not available because the feature is not enabled").into())
}
#[cfg(feature = "csharp")]
pub async fn handle_csharp_job(
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    job: &MiniPulledJob,
    conn: &Connection,
    client: &AuthedClient,
    parent_runnable_path: Option<String>,
    inner_content: &str,
    job_dir: &str,
    requirements_o: Option<&String>,
    shared_mount: &str,
    base_internal_url: &str,
    worker_name: &str,
    envs: HashMap<String, String>,
    occupancy_metrics: &mut OccupancyMetrics,
    modules: Option<&HashMap<String, windmill_common::scripts::ScriptModule>>,
) -> Result<Box<RawValue>, Error> {
    check_executor_binary_exists("dotnet", DOTNET_PATH.as_str(), "C#")?;

    let hash = csharp_cache_key(
        inner_content,
        requirements_o.map(|x| x.as_str()),
        &job.workspace_id,
        modules,
    )
    .await;
    let bin_path = format!("{}/{hash}", *CSHARP_CACHE_DIR);
    let remote_path = format!("{CSHARP_OBJECT_STORE_PREFIX}{hash}");

    let (cache, cache_logs) = crate::global_cache::load_cache(&bin_path, &remote_path, false).await;

    let cache_logs = if cache {
        #[cfg(unix)]
        {
            let out_dir = format!("{job_dir}/out");
            std::fs::create_dir_all(&out_dir).map_err(|e| {
                Error::ExecutionErr(format!(
                    "could not create output directory {out_dir}: {e:?}"
                ))
            })?;
            let target = format!("{out_dir}/Main");
            let symlink = std::os::unix::fs::symlink(&bin_path, &target);
            symlink.map_err(|e| {
                Error::ExecutionErr(format!(
                    "could not copy cached binary from {bin_path} to {target}: {e:?}"
                ))
            })?;
        }

        cache_logs
    } else {
        let logs1 = format!("{cache_logs}\n\n--- DOTNET BUILD ---\n");
        append_logs(&job.id, &job.workspace_id, logs1, conn).await;

        let (reqs, lines_to_remove) = parse_csharp_reqs(inner_content);
        for req in &reqs {
            append_logs(
                &job.id,
                &job.workspace_id,
                format!(
                    "Requirement detected: {} {}\n",
                    req.0,
                    req.1.as_ref().unwrap_or(&"".to_string())
                ),
                conn,
            )
            .await;
        }

        gen_cs_proj(inner_content, job_dir, reqs, lines_to_remove)?;

        if let Some(reqs) = requirements_o {
            if !reqs.is_empty() {
                write_file(job_dir, "packages.lock.json", &reqs)?;
            }
        }

        build_cs_proj(
            &job.id,
            mem_peak,
            canceled_by,
            job_dir,
            conn,
            worker_name,
            &job.workspace_id,
            base_internal_url,
            &hash,
            occupancy_metrics,
        )
        .await?
    };

    create_args_and_out_file(client, job, job_dir, conn).await?;

    let logs2 = format!("{cache_logs}\n\n--- C# CODE EXECUTION ---\n");
    append_logs(&job.id, &job.workspace_id, format!("{}\n", logs2), conn).await;

    let reserved_variables =
        get_reserved_variables(job, &client.token, conn, parent_runnable_path).await?;

    let child = if is_sandboxing_enabled() {
        let nsjail_timeout =
            resolve_nsjail_timeout(conn, &job.workspace_id, job.id, job.timeout).await;
        let mut nsjail_cmd = Command::new(NSJAIL_PATH.as_str());
        nsjail_cmd
            .current_dir(job_dir)
            .env_clear()
            .envs(reserved_variables)
            .envs(
                get_proxy_envs_for_lang(
                    &ScriptLang::CSharp,
                    job.kind,
                    &job.id,
                    &job.workspace_id,
                    conn,
                )
                .await?,
            )
            .env("PATH", PATH_ENV.as_str())
            .env("TZ", TZ_ENV.as_str())
            .env("BASE_INTERNAL_URL", base_internal_url)
            .env("DOTNET_CLI_HOME", &*CSHARP_CACHE_DIR)
            .env("NUGET_PACKAGES", format!("{}/nuget", *CSHARP_CACHE_DIR))
            .env("DOTNET_CLI_TELEMETRY_OPTOUT", "true")
            .env("DOTNET_NOLOGO", "true")
            .env("DOTNET_ROOT", DOTNET_ROOT.as_str())
            .args(vec!["--config", "run.config.proto", "--", "/tmp/main"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(windows)]
        nsjail_cmd.env("SystemRoot", SYSTEM_ROOT.as_str());

        write_file(
            job_dir,
            "run.config.proto",
            &NSJAIL_CONFIG_RUN_CSHARP_CONTENT
                .replace("{JOB_DIR}", job_dir)
                .replace("{CACHE_DIR}", &*CSHARP_CACHE_DIR)
                .replace("{CACHE_HASH}", &hash)
                .replace("{CLONE_NEWUSER}", &(!*DISABLE_NUSER).to_string())
                .replace("{SHARED_MOUNT}", shared_mount)
                .replace("{TRACING_PROXY_CA_CERT_PATH}", &*TRACING_PROXY_CA_CERT_PATH)
                .replace("#{DEV}", DEV_CONF_NSJAIL)
                .replace(
                    "{TMP_MOUNT_BLOCK}",
                    &resolve_nsjail_tmp_mount_block(job_dir).await,
                )
                .replace("{TIMEOUT}", &nsjail_timeout)
                .replace("{ENVARS}", &script_envars(&envs, &nsjail_cmd, &[])),
        )?;
        start_child_process(nsjail_cmd, NSJAIL_PATH.as_str(), true).await?
    } else {
        #[cfg(unix)]
        let compiled_executable_name = "./out/Main".to_string();
        #[cfg(windows)]
        let compiled_executable_name = if cache {
            bin_path.to_string()
        } else {
            format!("{job_dir}/out/Main.exe")
        };

        let mut run_csharp = build_command_with_isolation(&compiled_executable_name, &[]);
        run_csharp
            .current_dir(job_dir)
            .env_clear()
            .envs(envs)
            .envs(reserved_variables)
            .envs(
                get_proxy_envs_for_lang(
                    &ScriptLang::CSharp,
                    job.kind,
                    &job.id,
                    &job.workspace_id,
                    conn,
                )
                .await?,
            )
            .env("PATH", PATH_ENV.as_str())
            .env("TZ", TZ_ENV.as_str())
            .env("DOTNET_CLI_HOME", &*CSHARP_CACHE_DIR)
            .env("NUGET_PACKAGES", format!("{}/nuget", *CSHARP_CACHE_DIR))
            .env("DOTNET_CLI_TELEMETRY_OPTOUT", "true")
            .env("DOTNET_NOLOGO", "true")
            .env("DOTNET_ROOT", DOTNET_ROOT.as_str())
            .env("BASE_INTERNAL_URL", base_internal_url)
            .env("HOME", HOME_ENV.as_str())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        run_csharp
            .env("SystemRoot", SYSTEM_ROOT.as_str())
            .env("SystemRoot", SYSTEM_ROOT.as_str())
            .env(
                "TMP",
                std::env::var("TMP").unwrap_or_else(|_| "C:\\tmp".to_string()),
            )
            .env("USERPROFILE", crate::USERPROFILE_ENV.as_str())
            .env(
                "APPDATA",
                std::env::var("APPDATA")
                    .unwrap_or_else(|_| format!("{}\\AppData\\Roaming", HOME_ENV.as_str())),
            )
            .env(
                "ProgramFiles",
                std::env::var("ProgramFiles").unwrap_or_else(|_| String::from("C:\\Program Files")),
            )
            .env(
                "LOCALAPPDATA",
                std::env::var("LOCALAPPDATA")
                    .unwrap_or_else(|_| format!("{}\\AppData\\Local", HOME_ENV.as_str())),
            );

        start_child_process(run_csharp, &compiled_executable_name, true).await?
    };

    handle_child(
        &job.id,
        conn,
        mem_peak,
        canceled_by,
        child,
        is_sandboxing_enabled(),
        worker_name,
        &job.workspace_id,
        "csharp run",
        job.timeout,
        false,
        &mut Some(occupancy_metrics),
        None,
        None,
    )
    .await?;
    read_result(job_dir, None).await
}
