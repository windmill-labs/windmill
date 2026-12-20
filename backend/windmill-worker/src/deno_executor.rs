use std::{collections::HashMap, process::Stdio};

use itertools::Itertools;
use serde_json::value::RawValue;
use uuid::Uuid;
use windmill_queue::{append_logs, CanceledBy, MiniPulledJob};

use crate::{
    common::{
        build_command_with_isolation, create_args_and_out_file, deno_not_installed_error,
        get_reserved_variables, parse_npm_config, read_file, read_result, resolve_nsjail_timeout,
        resolve_nsjail_tmp_mount_block, script_envars, start_child_process, OccupancyMetrics,
        StreamNotifier, DEV_CONF_NSJAIL,
    },
    get_proxy_envs_for_lang,
    handle_child::handle_child,
    is_sandboxing_enabled, read_ee_registry_with_workspace_override, DENO_CACHE_DIR, DENO_PATH,
    DISABLE_NUSER, HOME_ENV, NPMRC, NPM_CONFIG_REGISTRY, NSJAIL_AVAILABLE, NSJAIL_PATH, PATH_ENV,
    PROXY_ENVS, TRACING_PROXY_CA_CERT_PATH, TZ_ENV,
};
use windmill_common::client::AuthedClient;
use windmill_common::worker::TypeScriptAnnotations;

use tokio::{fs::File, io::AsyncReadExt, process::Command};
use windmill_common::{
    error::Result, jobs::JobKind, scripts::ScriptLang, worker::write_file, BASE_URL,
};
use windmill_common::{
    error::{self},
    worker::Connection,
};
use windmill_parser::Typ;

pub const DENO_UNSTABLE_ARGS: &[&str] = &[
    "--unstable-unsafe-proto",
    "--unstable-bare-node-builtins",
    "--unstable-webgpu",
    "--unstable-ffi",
    "--unstable-fs",
    "--unstable-worker-options",
    "--unstable-http",
];

lazy_static::lazy_static! {

    static ref DENO_FLAGS: Option<Vec<String>> = std::env::var("DENO_FLAGS")
        .ok()
        .map(|x| x.split(' ').map(|x| x.to_string()).collect());

    static ref DENO_EXTRA_IMPORT_MAP: String = std::env::var("DENO_EXTRA_IMPORT_MAP")
        .ok()
        .map(|x| x.split(',').map(|x| {
            let mut splitted = x.split("=");
            let key = splitted.next().unwrap();
            let value = splitted.next().unwrap();
            format!(",\n \"{key}\": \"{value}\"")
        }).join("\n")).unwrap_or_else(|| String::new());

    static ref DENO_AUTH_TOKENS: String = std::env::var("DENO_AUTH_TOKENS")
        .ok()
        .map(|x| format!(";{x}"))
        .unwrap_or_else(|| String::new());

    static ref DENO_CERT: String = std::env::var("DENO_CERT").ok().unwrap_or_else(|| String::new());
    static ref DENO_TLS_CA_STORE: String = std::env::var("DENO_TLS_CA_STORE").ok().unwrap_or_else(|| String::new());
    static ref DISABLE_DENO_LOCK: bool = std::env::var("DISABLE_DENO_LOCK").is_ok();

}

const NSJAIL_CONFIG_RUN_DENO_CONTENT: &str = include_str!("../nsjail/run.deno.config.proto");
const NSJAIL_CONFIG_LOCK_DENO_CONTENT: &str = include_str!("../nsjail/lock.deno.config.proto");

/// Job dir entries the run jail does not bind by name: the flow's shared directory and the
/// volumes reach it through `shared_mount`, at the paths the job expects.
const DENO_JAIL_SKIPPED_ENTRIES: &[&str] = &["shared", "_volumes", "jail_tmp", "run.config.proto"];

/// The entries a deno run writes back: the preprocessor's args, the result and the lockfile.
const DENO_JAIL_RW_ENTRIES: &[&str] = &["args.json", "result.json", DENO_JAIL_LOCK_DIR];

/// Deno replaces a lockfile it updates by renaming a new file over it, which a file bind
/// mount refuses (EBUSY), so a jailed run's lockfile sits in a directory bound read-write.
const DENO_JAIL_LOCK_DIR: &str = "wm_lock";
const DENO_JAIL_LOCK_ARG: &str = "--lock=wm_lock/lock.json";

/// An nsjail bind mount, or nothing for a path the proto string cannot carry verbatim.
fn deno_bind_mount(src: &str, dst: &str, rw: bool, mandatory: bool) -> String {
    let carries = |p: &str| p.starts_with('/') && !p.contains(['"', '\\', '\n', '\r']);
    if !carries(src) || !carries(dst) {
        return String::new();
    }
    format!(
        "mount {{\n    src: \"{src}\"\n    dst: \"{dst}\"\n    is_bind: true\n    rw: {rw}\n    mandatory: {mandatory}\n}}\n"
    )
}

/// The deno binary and the module cache of `w_id`, at their host paths so `DENO_DIR` and
/// the `--allow-read` list hold inside the jail. The binary is bound at its resolved path:
/// a link to it (`/usr/bin/deno` to a versioned install) then resolves inside the jail too.
async fn deno_jail_mounts(w_id: &str) -> error::Result<String> {
    let cache_dir = deno_cache_dir(w_id);
    tokio::fs::create_dir_all(&cache_dir).await?;
    let mut mounts = deno_bind_mount(&cache_dir, &cache_dir, true, true);
    let deno_bin = tokio::fs::canonicalize(DENO_PATH.as_str())
        .await
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| DENO_PATH.to_string());
    mounts.push_str(&deno_bind_mount(&deno_bin, &deno_bin, false, false));
    if !DENO_CERT.is_empty() {
        mounts.push_str(&deno_bind_mount(&DENO_CERT, &DENO_CERT, false, false));
    }
    Ok(mounts)
}

/// Binds each regular file and directory at the top of `job_dir` (the worker's files and
/// the script's modules) at its own path. The job dir keeps its host path in the jail: the
/// import map's `./../` keys resolve against it, so its depth bounds how far up a relative
/// import reaches. Links are left out: they would resolve against the jail's root.
async fn deno_job_mounts(job_dir: &str) -> error::Result<String> {
    let mut mounts = String::new();
    let mut entries = tokio::fs::read_dir(job_dir).await?;
    while let Some(entry) = entries.next_entry().await? {
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let file_type = entry.file_type().await?;
        if DENO_JAIL_SKIPPED_ENTRIES.contains(&name.as_str())
            || !(file_type.is_file() || file_type.is_dir())
        {
            continue;
        }
        let rw = DENO_JAIL_RW_ENTRIES.contains(&name.as_str());
        let path = format!("{job_dir}/{name}");
        mounts.push_str(&deno_bind_mount(&path, &path, rw, true));
    }
    Ok(mounts)
}

/// The worker's flow-shared and volume mounts, which target `/tmp/shared` and
/// `/tmp/deno/<target>`, moved under the job dir, where the job finds them.
fn deno_shared_mount(shared_mount: &str, job_dir: &str) -> String {
    shared_mount
        .replace(
            "dst: \"/tmp/shared\"",
            &format!("dst: \"{job_dir}/shared\""),
        )
        .replace("dst: \"/tmp/deno/", &format!("dst: \"{job_dir}/"))
}

const DENO_JAIL_UIDGIDMAP: &str = "uidmap {\n    inside_id: \"1000\"\n    outside_id: \"\"\n    count: 1\n}\n\ngidmap {\n    inside_id: \"1000\"\n    outside_id: \"\"\n    count: 1\n}";

/// The module the deno wrapper imports first, so `envs` are set before the script's
/// own modules evaluate.
fn deno_env_module(envs: &HashMap<String, String>) -> error::Result<String> {
    let json = serde_json::to_string(envs)
        .map_err(|e| error::Error::internal_err(format!("could not serialize envs: {e}")))?;
    Ok(format!(
        "for (const [k, v] of Object.entries({json})) Deno.env.set(k, v as string);\n"
    ))
}

/// Deno stores what a job's imports resolve to in `DENO_DIR` and serves it, without a
/// download, to every later job importing the same specifier, while that resolution
/// depends on the job's own settings (`$HOME/.npmrc`, registry and proxy env). With
/// sandboxing on, each workspace therefore gets a cache of its own.
fn deno_cache_dir(w_id: &str) -> String {
    if is_sandboxing_enabled() {
        format!("{}/w/{w_id}", *DENO_CACHE_DIR)
    } else {
        DENO_CACHE_DIR.to_string()
    }
}

async fn get_common_deno_proc_envs(
    token: &str,
    base_internal_url: &str,
    job_kind: JobKind,
    job_id: &Uuid,
    w_id: &str,
    conn: Option<&Connection>,
) -> HashMap<String, String> {
    let hostname = (**BASE_URL.load()).clone();
    let hostname_base = hostname.split("://").last().unwrap_or("localhost");
    let hostname_internal = base_internal_url.split("://").last().unwrap_or("localhost");
    let deno_auth_tokens_base = DENO_AUTH_TOKENS.as_str();
    let deno_auth_tokens =
        format!("{token}@{hostname_base};{token}@{hostname_internal}{deno_auth_tokens_base}",);

    let mut deno_envs: HashMap<String, String> = HashMap::from([
        (String::from("PATH"), PATH_ENV.clone()),
        (String::from("HOME"), HOME_ENV.clone()),
        (String::from("TZ"), TZ_ENV.clone()),
        (String::from("RUST_LOG"), "info".to_string()),
        (String::from("DENO_DIR"), deno_cache_dir(w_id)),
        (String::from("DENO_AUTH_TOKENS"), deno_auth_tokens),
        (
            String::from("BASE_INTERNAL_URL"),
            base_internal_url.to_string(),
        ),
    ]);

    let npmrc = if let Some(conn) = conn {
        read_ee_registry_with_workspace_override(
            NPMRC.read().await.clone(),
            "npmrc",
            "npmrc",
            job_id,
            w_id,
            conn,
        )
        .await
    } else {
        NPMRC.read().await.clone()
    };

    if npmrc.as_ref().map_or(true, |s| s.trim().is_empty()) {
        let registry = if let Some(conn) = conn {
            read_ee_registry_with_workspace_override(
                NPM_CONFIG_REGISTRY.read().await.clone(),
                "npm_config_registry",
                "npm registry",
                job_id,
                w_id,
                conn,
            )
            .await
        } else {
            NPM_CONFIG_REGISTRY.read().await.clone()
        };
        if let Some(ref s) = registry {
            let (url, _token_opt) = parse_npm_config(s);
            deno_envs.insert(String::from("NPM_CONFIG_REGISTRY"), url);
        }
    }
    if DENO_CERT.len() > 0 {
        deno_envs.insert(String::from("DENO_CERT"), DENO_CERT.clone());
    }
    if DENO_TLS_CA_STORE.len() > 0 {
        deno_envs.insert(String::from("DENO_TLS_CA_STORE"), DENO_TLS_CA_STORE.clone());
    }

    #[cfg(windows)]
    {
        deno_envs.insert("SystemRoot".to_string(), crate::SYSTEM_ROOT.to_string());
        deno_envs.insert(
            "USERPROFILE".to_string(),
            crate::USERPROFILE_ENV.to_string(),
        );
    }

    // Add proxy envs (including OTEL tracing proxy if enabled for deno)
    if let Some(conn) = conn {
        for (k, v) in get_proxy_envs_for_lang(&ScriptLang::Deno, job_kind, job_id, w_id, conn)
            .await
            .unwrap_or_default()
        {
            deno_envs.insert(k.to_string(), v);
        }
    }

    return deno_envs;
}

/// A spawn failure only names Deno when Deno itself is the spawned executable; behind an
/// isolation wrapper or a dedicated worker it surfaces as an opaque exit. A bare `DENO_PATH`
/// is resolved through PATH at spawn time, so it is left to the spawn error.
/// Every path that spawns Deno goes through here, so it also refuses a workspace where
/// `DISABLE_DENO` turns the runtime off.
fn ensure_deno_available(w_id: &str) -> Result<()> {
    windmill_common::worker::check_deno_enabled(w_id)?;
    let path = std::path::Path::new(DENO_PATH.as_str());
    if path.is_absolute() && !path.exists() {
        return Err(deno_not_installed_error());
    }
    Ok(())
}

pub async fn generate_deno_lock(
    job_id: &Uuid,
    code: &str,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    job_dir: &str,
    db: Option<&Connection>,
    w_id: &str,
    worker_name: &str,
    base_internal_url: &str,
    occupancy_metrics: &mut Option<&mut OccupancyMetrics>,
) -> error::Result<String> {
    ensure_deno_available(w_id)?;
    let _ = write_file(job_dir, "main.ts", code)?;

    let import_map_path = format!("{job_dir}/import_map.json");
    let import_map = format!(
        r#"{{
        "imports": {{
            "/": "{base_internal_url}/api/scripts_u/empty_ts/"
        }}
      }}"#,
    );
    write_file(job_dir, "import_map.json", &import_map)?;
    write_file(job_dir, "empty.ts", "")?;

    let mut deno_envs =
        get_common_deno_proc_envs("", base_internal_url, JobKind::Script, job_id, w_id, db).await;

    let jailed = cfg!(unix) && is_sandboxing_enabled();
    let deno_args: Vec<&str> = ["cache"]
        .iter()
        .chain(DENO_UNSTABLE_ARGS)
        .chain(&[
            "--lock=lock.json",
            "--frozen=false",
            "--allow-import",
            "--import-map",
            import_map_path.as_str(),
            "main.ts",
        ])
        .copied()
        .collect();

    let mut child_cmd = if jailed {
        // The jail's HOME is the job dir, so the registry config is written there.
        let npmrc = match db {
            Some(conn) => {
                read_ee_registry_with_workspace_override(
                    NPMRC.read().await.clone(),
                    "npmrc",
                    "npmrc",
                    job_id,
                    w_id,
                    conn,
                )
                .await
            }
            None => NPMRC.read().await.clone(),
        };
        let npmrc_file = match npmrc.filter(|s| !s.trim().is_empty()) {
            Some(npmrc) => {
                write_file(job_dir, ".npmrc", &npmrc)?;
                Some(".npmrc")
            }
            None => None,
        };
        // As for the other jailed installs: the worker's proxies whether or not jobs get
        // them, and the operator's WHITELIST_ENVS (CA paths, `.npmrc` `${VAR}` values).
        let mut lock_envs: HashMap<String, String> = PROXY_ENVS
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        lock_envs.extend(
            crate::worker::WHITELIST_ENVS
                .iter()
                .map(|(k, v)| (k.clone(), v.clone())),
        );
        lock_envs.extend(deno_envs);
        deno_envs = lock_envs;
        deno_envs.insert("HOME".to_string(), job_dir.to_string());
        let nsjail_timeout = match db {
            Some(conn) => resolve_nsjail_timeout(conn, w_id, *job_id, None).await,
            None => "0".to_string(),
        };
        write_file(
            job_dir,
            "lock.config.proto",
            &NSJAIL_CONFIG_LOCK_DENO_CONTENT
                .replace("{JOB_DIR}", job_dir)
                .replace("{CLONE_NEWUSER}", &(!*DISABLE_NUSER).to_string())
                .replace(
                    "{DENO_MOUNTS}",
                    &format!(
                        "{}{}",
                        deno_jail_mounts(w_id).await?,
                        crate::bun_executor::install_ca_mounts(
                            job_dir, npmrc_file, job_dir, &deno_envs
                        )
                    ),
                )
                .replace("{TRACING_PROXY_CA_CERT_PATH}", &*TRACING_PROXY_CA_CERT_PATH)
                .replace("#{DEV}", DEV_CONF_NSJAIL)
                .replace(
                    "{TMP_MOUNT_BLOCK}",
                    &resolve_nsjail_tmp_mount_block(job_dir).await,
                )
                .replace("{TIMEOUT}", &nsjail_timeout),
        )?;
        let mut cmd = Command::new(NSJAIL_PATH.as_str());
        cmd.args(["--config", "lock.config.proto", "--", DENO_PATH.as_str()])
            .args(deno_args);
        cmd
    } else {
        let mut cmd = Command::new(DENO_PATH.as_str());
        cmd.args(deno_args);
        cmd
    };
    let program = if jailed {
        NSJAIL_PATH.as_str()
    } else {
        DENO_PATH.as_str()
    };
    if jailed {
        child_cmd.env_clear();
    }
    child_cmd
        .current_dir(job_dir)
        .envs(deno_envs)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child_process = start_child_process(child_cmd, program, false).await?;

    if let Some(db) = db {
        handle_child(
            job_id,
            db,
            mem_peak,
            canceled_by,
            child_process,
            false,
            worker_name,
            w_id,
            "deno cache",
            None,
            false,
            occupancy_metrics,
            None,
            None,
        )
        .await?;
    } else {
        Box::into_pin(child_process.wait()).await?;
    }

    let path_lock = format!("{job_dir}/lock.json");
    if let Ok(mut file) = File::open(path_lock).await {
        let mut req_content = "".to_string();
        file.read_to_string(&mut req_content).await?;
        Ok(req_content)
    } else {
        Ok("".to_string())
    }
}

/// Without the jail, `--allow-read=./` and `--allow-write=./` are checked against the
/// path as written while the kernel follows links, so the flow's shared directory and the
/// volumes, written by other jobs, may hold only regular files and directories.
#[cfg(windows)]
async fn refuse_links_in_job_subdir(job_dir: &str, subdir: &str, what: &str) -> error::Result<()> {
    let mut dirs = vec![std::path::PathBuf::from(format!("{job_dir}/{subdir}"))];
    while let Some(dir) = dirs.pop() {
        let mut entries = tokio::fs::read_dir(&dir).await?;
        while let Some(entry) = entries.next_entry().await? {
            let file_type = entry.file_type().await?;
            if file_type.is_dir() {
                dirs.push(entry.path());
            } else if !file_type.is_file() {
                let path = entry.path();
                return Err(error::Error::ExecutionErr(format!(
                    "{what} contains ./{}, which is not a regular file \
                     or directory: a sandboxed deno step cannot run with it",
                    path.strip_prefix(job_dir).unwrap_or(&path).display()
                )));
            }
        }
    }
    Ok(())
}

// An admin may pass a config of their own, or --no-config, through DENO_FLAGS; deno
// refuses --config next to --no-config or a second --config, so it then stands on its
// own. `-c` also takes its value attached (`-c/path`, `-c=/path`).
fn deno_flags_choose_config(flags: &[String]) -> bool {
    flags.iter().any(|f| {
        f.starts_with("-c") || f == "--config" || f.starts_with("--config=") || f == "--no-config"
    })
}

#[tracing::instrument(level = "trace", skip_all)]
pub async fn handle_deno_job(
    requirements_o: Option<&String>,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    job: &MiniPulledJob,
    conn: &Connection,
    client: &AuthedClient,
    parent_runnable_path: Option<String>,
    job_dir: &str,
    inner_content: &String,
    base_internal_url: &str,
    worker_name: &str,
    envs: HashMap<String, String>,
    shared_mount: &str,
    new_args: &mut Option<HashMap<String, Box<RawValue>>>,
    occupancy_metrics: &mut OccupancyMetrics,
    has_stream: &mut bool,
) -> error::Result<Box<RawValue>> {
    ensure_deno_available(&job.workspace_id)?;
    let annotations = TypeScriptAnnotations::parse(inner_content);

    // Without nsjail (Windows), a sandboxed job runs under Deno's permissions alone.
    let sandboxed = is_sandboxing_enabled() || annotations.sandbox;
    let jailed = cfg!(unix) && sandboxed;
    if jailed && annotations.sandbox && NSJAIL_AVAILABLE.is_none() {
        return Err(error::Error::ExecutionErr(
            "Script has //sandbox annotation but nsjail is not available on this worker. \
            Please ensure nsjail is installed or remove the //sandbox annotation."
                .to_string(),
        ));
    }
    #[cfg(windows)]
    if sandboxed {
        if job.same_worker {
            refuse_links_in_job_subdir(job_dir, "shared", "the flow's shared directory").await?;
        }
        if tokio::fs::symlink_metadata(format!("{job_dir}/_volumes"))
            .await
            .is_ok_and(|m| m.is_dir())
        {
            refuse_links_in_job_subdir(job_dir, "_volumes", "a mounted volume").await?;
        }
    }

    // let mut start = Instant::now();
    let mut logs1 = "\n\n--- DENO CODE EXECUTION ---\n".to_string();
    if jailed || annotations.sandbox {
        logs1.push_str("sandbox mode (nsjail)\n");
    }
    append_logs(&job.id, &job.workspace_id, logs1, conn).await;

    let main_override = job.script_entrypoint_override.as_deref();
    let apply_preprocessor =
        job.flow_step_id.as_deref() != Some("preprocessor") && job.preprocessed == Some(false);

    write_file(job_dir, "main.ts", inner_content)?;

    let write_wrapper_f = async {
        // let mut start = Instant::now();
        let args = windmill_parse_helper::ts_signature_blocking(
            &crate::common::parse_ctx(job),
            inner_content,
            true,
            false,
            main_override.map(ToString::to_string),
        )?
        .args;

        let pre_args = if apply_preprocessor {
            Some(
                windmill_parse_helper::ts_signature_blocking(
                    &crate::common::parse_ctx(job),
                    inner_content,
                    true,
                    false,
                    Some("preprocessor".to_string()),
                )?
                .args,
            )
        } else {
            None
        };

        let dates = pre_args
            .as_ref()
            .unwrap_or(&args)
            .iter()
            .filter_map(|x| {
                if matches!(x.typ, Typ::Datetime) {
                    Some(x.name.as_str())
                } else {
                    None
                }
            })
            .map(|x| {
                return format!(r#"args["{x}"] = args["{x}"] ? new Date(args["{x}"]) : undefined"#);
            })
            .join("\n    ");

        let spread = args.into_iter().map(|x| x.name).join(",");
        let main_name = main_override.unwrap_or("main");
        // logs.push_str(format!("infer args: {:?}\n", start.elapsed().as_micros()).as_str());
        let (preprocessor_import, preprocessor) = if let Some(pre_args) = pre_args {
            let pre_spread = pre_args.into_iter().map(|x| x.name).join(",");
            (
                r#"import { preprocessor } from "./main.ts";"#.to_string(),
                format!(
                    r#"if (preprocessor === undefined || typeof preprocessor !== 'function') {{
        throw new Error("preprocessor function is missing");
    }}
    function preArgsObjToArr({{ {pre_spread} }}) {{
        return [ {pre_spread} ];
    }}
    args = await preprocessor(...preArgsObjToArr(args));
    const args_json = JSON.stringify(args ?? null, (key, value) => typeof value === 'undefined' ? null : value);
    await Deno.writeTextFile("args.json", args_json);"#
                ),
            )
        } else {
            ("".to_string(), "".to_string())
        };

        let wrapper_content: String = format!(
            r#"
import "./wm_envs.ts";
import {{ {main_name} }} from "./main.ts";
{preprocessor_import}

let args = await Deno.readTextFile("args.json")
    .then(JSON.parse);

function argsObjToArr({{ {spread} }}) {{
    return [ {spread} ];
}}

BigInt.prototype.toJSON = function () {{
    return this.toString();
}};

function isAsyncIterable(obj) {{
    return obj != null && typeof obj[Symbol.asyncIterator] === 'function';
}}

async function run() {{
    {dates}
    {preprocessor}
    const argsArr = argsObjToArr(args);
    if ({main_name} === undefined || typeof {main_name} !== 'function') {{
        throw new Error("{main_name} function is missing");
    }}
    let res: any = await {main_name}(...argsArr);
    if (isAsyncIterable(res)) {{
        for await (const chunk of res) {{
            console.log("WM_STREAM: " + chunk.replace(/\n/g, '\\n'));
        }}
        res = null;
    }}
    const res_json = JSON.stringify(res ?? null, (key, value) => typeof value === 'undefined' ? null : value);
    await Deno.writeTextFile("result.json", res_json);
    Deno.exit(0);
}}
try {{
    await run();
}} catch(e) {{
    let err = {{ message: e.message, name: e.name, stack: e.stack }};
    let step_id = Deno.env.get("WM_FLOW_STEP_ID");
    if (step_id) {{
        err["step_id"] = step_id;
    }}
    let job_id = Deno.env.get("WM_JOB_ID");
    if (job_id) {{
        err["job_id"] = job_id;
    }}
    let flow_path = Deno.env.get("WM_FLOW_PATH");
    if (flow_path) {{
        err["flow_path"] = flow_path;
    }}
    await Deno.writeTextFile("result.json", JSON.stringify(err));
    Deno.exit(1);
}}
    "#,
        );
        write_file(job_dir, "wrapper.ts", &wrapper_content)?;
        Ok(()) as error::Result<()>
    };

    let write_import_map_f = build_import_map(
        &job.workspace_id,
        job.runnable_path(),
        base_internal_url,
        job_dir,
    );

    let reserved_variables_args_out_f = async {
        let args_and_out_f = async {
            create_args_and_out_file(&client, job, job_dir, conn).await?;
            Ok(()) as Result<()>
        };
        let reserved_variables_f = async {
            let vars =
                get_reserved_variables(job, &client.token, conn, parent_runnable_path).await?;
            Ok(vars) as Result<HashMap<String, String>>
        };
        let (_, reserved_variables) = tokio::try_join!(args_and_out_f, reserved_variables_f)?;
        Ok(reserved_variables) as error::Result<HashMap<String, String>>
    };

    let (reserved_variables, _, _) = tokio::try_join!(
        reserved_variables_args_out_f,
        write_wrapper_f,
        write_import_map_f
    )?;

    let mut common_deno_proc_envs = get_common_deno_proc_envs(
        &client.token,
        base_internal_url,
        job.kind,
        &job.id,
        &job.workspace_id,
        Some(conn),
    )
    .await;
    if jailed || is_sandboxing_enabled() {
        common_deno_proc_envs.insert("HOME".to_string(), job_dir.to_string());
    }

    let npmrc = read_ee_registry_with_workspace_override(
        NPMRC.read().await.clone(),
        "npmrc",
        "npmrc",
        &job.id,
        &job.workspace_id,
        conn,
    )
    .await;
    // The only deno.json deno may honour is the one the worker writes here. Script modules
    // are written verbatim into the job dir, so without an explicit choice deno would
    // discover a `deno.json(c)` the job shipped as a module, and a config is applied by
    // the runtime itself, outside the --allow-* permissions: its `lock` key alone makes
    // deno write a file wherever it points, past --allow-write.
    let mut deno_config_path: Option<String> = None;
    if let Some(ref npmrc_content) = npmrc {
        if !npmrc_content.trim().is_empty() {
            write_file(job_dir, ".npmrc", npmrc_content)?;
            // minimumDependencyAge=0 opts out of Deno's supply-chain guard that rejects
            // npm packages published within the last ~24h. Private/internal registries
            // routinely serve just-published versions, so the guard would break them.
            // Older Deno ignores the unknown field, so this is safe across versions.
            write_file(job_dir, "deno.json", r#"{"minimumDependencyAge":"0"}"#)?;
            deno_config_path = Some(format!("{job_dir}/deno.json"));
        }
    }
    let config_in_deno_flags = DENO_FLAGS
        .as_ref()
        .is_some_and(|flags| deno_flags_choose_config(flags));

    //do not cache local dependencies
    let child = {
        let reload = format!("--reload={base_internal_url}");
        let script_path = format!("{job_dir}/wrapper.ts");
        let import_map_path = format!("{job_dir}/import_map.json");
        let mut args = Vec::with_capacity(12);
        args.push("run");
        args.push("--no-check");
        if !config_in_deno_flags {
            match deno_config_path.as_deref() {
                Some(config) => {
                    args.push("--config");
                    args.push(config);
                }
                None => args.push("--no-config"),
            }
        }
        args.push("--import-map");
        args.push(&import_map_path);
        args.push(&reload);
        args.extend_from_slice(DENO_UNSTABLE_ARGS);

        if !*DISABLE_DENO_LOCK {
            if let Some(reqs) = requirements_o {
                if !reqs.is_empty() {
                    if jailed {
                        tokio::fs::create_dir_all(format!("{job_dir}/{DENO_JAIL_LOCK_DIR}"))
                            .await?;
                        write_file(job_dir, &format!("{DENO_JAIL_LOCK_DIR}/lock.json"), &reqs)?;
                        args.push(DENO_JAIL_LOCK_ARG);
                    } else {
                        let _ = write_file(job_dir, "lock.json", &reqs)?;
                        args.push("--lock=lock.json");
                    }
                    args.push("--frozen=false");
                }
            }
        }

        let allow_read = format!(
            "--allow-read=./,{}/,{}",
            deno_cache_dir(&job.workspace_id),
            DENO_PATH.as_str()
        );
        if let Some(deno_flags) = DENO_FLAGS.as_ref() {
            for flag in deno_flags {
                args.push(flag);
            }
        } else if sandboxed {
            // Deno's permissions apply inside the jail too, without --allow-run: a
            // subprocess is outside them. Admins who need one (e.g. puppeteer) allow it
            // in DENO_FLAGS.
            args.push("--allow-net");
            args.push("--allow-sys");
            args.push(allow_read.as_str());
            args.push("--allow-write=./");
            args.push("--allow-env");
            args.push("--allow-import");
        } else {
            args.push("-A");
        }
        args.push(&script_path);

        // Env set on deno's process also configures the runtime itself. With sandboxing on,
        // the script's and the workspace's env are set by the job's first module instead; a
        // key the worker sets keeps the worker's value. A job jailed by its annotation alone
        // gets the script's env through the profile, past nsjail itself.
        let mut script_envs = HashMap::new();
        let (process_envs, module_envs): (HashMap<_, _>, HashMap<_, _>) = if is_sandboxing_enabled()
        {
            let process_envs: HashMap<String, String> = crate::job_proxy_envs()
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect();
            let module_envs = envs
                .into_iter()
                .filter(|(k, _)| {
                    !process_envs.contains_key(k)
                        && !reserved_variables.contains_key(k)
                        && !common_deno_proc_envs.contains_key(k)
                })
                .collect();
            (process_envs, module_envs)
        } else if jailed {
            script_envs = envs;
            (HashMap::new(), HashMap::new())
        } else {
            (envs, HashMap::new())
        };
        write_file(job_dir, "wm_envs.ts", &deno_env_module(&module_envs)?)?;

        let program = if jailed {
            NSJAIL_PATH.as_str()
        } else {
            DENO_PATH.as_str()
        };
        let mut deno_cmd = if jailed {
            let mut cmd = Command::new(NSJAIL_PATH.as_str());
            cmd.args(["--config", "run.config.proto", "--", DENO_PATH.as_str()])
                .args(&args);
            cmd
        } else {
            build_command_with_isolation(
                DENO_PATH.as_str(),
                &args.iter().map(|s| s.as_ref()).collect::<Vec<&str>>(),
            )
        };
        deno_cmd
            .current_dir(job_dir)
            .env_clear()
            .envs(process_envs)
            .envs(reserved_variables)
            .envs(common_deno_proc_envs)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if jailed {
            let nsjail_timeout =
                resolve_nsjail_timeout(conn, &job.workspace_id, job.id, job.timeout).await;
            write_file(
                job_dir,
                "run.config.proto",
                &NSJAIL_CONFIG_RUN_DENO_CONTENT
                    .replace("{JOB_DIR}", job_dir)
                    .replace("{CLONE_NEWUSER}", &(!*DISABLE_NUSER).to_string())
                    .replace(
                        "{UIDGIDMAP}",
                        if *DISABLE_NUSER {
                            ""
                        } else {
                            DENO_JAIL_UIDGIDMAP
                        },
                    )
                    .replace("{JOB_MOUNTS}", &deno_job_mounts(job_dir).await?)
                    .replace("{DENO_MOUNTS}", &deno_jail_mounts(&job.workspace_id).await?)
                    .replace("{SHARED_MOUNT}", &deno_shared_mount(shared_mount, job_dir))
                    .replace("{TRACING_PROXY_CA_CERT_PATH}", &*TRACING_PROXY_CA_CERT_PATH)
                    .replace("#{DEV}", DEV_CONF_NSJAIL)
                    .replace(
                        "{TMP_MOUNT_BLOCK}",
                        &resolve_nsjail_tmp_mount_block(job_dir).await,
                    )
                    .replace("{TIMEOUT}", &nsjail_timeout)
                    .replace("{ENVARS}", &script_envars(&script_envs, &deno_cmd, &[])),
            )?;
        }
        start_child_process(deno_cmd, program, false).await?
    };

    let stream_notifier = StreamNotifier::new(conn, job);

    // logs.push_str(format!("prepare: {:?}\n", start.elapsed().as_micros()).as_str());
    // start = Instant::now();
    let handle_result = handle_child(
        &job.id,
        conn,
        mem_peak,
        canceled_by,
        child,
        false,
        worker_name,
        &job.workspace_id,
        "deno run",
        job.timeout,
        false,
        &mut Some(occupancy_metrics),
        None,
        stream_notifier,
    )
    .await?;

    *has_stream = handle_result.result_stream.is_some();

    // logs.push_str(format!("execute: {:?}\n", start.elapsed().as_millis()).as_str());
    if let Err(e) = tokio::fs::remove_dir_all(format!(
        "{}/gen/file/{job_dir}",
        deno_cache_dir(&job.workspace_id)
    ))
    .await
    {
        tracing::error!("failed to remove deno gen tmp cache dir: {}", e);
    }
    if apply_preprocessor {
        let args = read_file(&format!("{job_dir}/args.json"))
            .await
            .map_err(|e| {
                error::Error::internal_err(format!(
                    "error while reading args from preprocessing: {e:#}"
                ))
            })?;
        let args: HashMap<String, Box<RawValue>> =
            serde_json::from_str(args.get()).map_err(|e| {
                error::Error::internal_err(format!(
                    "error while deserializing args from preprocessing: {e:#}"
                ))
            })?;
        *new_args = Some(args.clone());
    }
    read_result(job_dir, handle_result.result_stream).await
}

pub(crate) async fn build_import_map(
    w_id: &str,
    script_path: &str,
    base_internal_url: &str,
    job_dir: &str,
) -> error::Result<()> {
    let rooted_path = crate::common::use_flow_root_path(script_path);
    let script_path_split = rooted_path.split("/");
    let script_path_parts_len = script_path_split.clone().count();
    let mut relative_mounts = "".to_string();
    for c in 0..script_path_parts_len {
        relative_mounts += ",\n          ";
        let mount = format!(
            "{base_internal_url}/api/w/{w_id}/scripts/raw/p/{}{}",
            &script_path_split
                .clone()
                .take(script_path_parts_len - c - 1)
                .join("/"),
            if c == script_path_parts_len - 1 {
                ""
            } else {
                "/"
            },
        );
        // A Hub path keeps whatever follows its id and a preview path is request-supplied:
        // encoded, the path cannot add entries to the map.
        relative_mounts += &format!(
            "\"./{}\": {}",
            (0..c).map(|_| "../").join(""),
            serde_json::to_string(&mount)
                .map_err(|e| error::Error::internal_err(format!("encoding job path: {e}")))?,
        );
    }
    let extra_import_map = DENO_EXTRA_IMPORT_MAP.as_str();
    let import_map = format!(
        r#"{{
            "imports": {{
              "{base_internal_url}/api/w/{w_id}/scripts/raw/p/": "{base_internal_url}/api/w/{w_id}/scripts/raw/p/",
              "{base_internal_url}": "{base_internal_url}/api/w/{w_id}/scripts/raw/p/",
              "/": "{base_internal_url}/api/w/{w_id}/scripts/raw/p/",
              "./wrapper.ts": "./wrapper.ts",
              "./wm_envs.ts": "./wm_envs.ts",
              "./main.ts": "./main.ts"{relative_mounts}
              {extra_import_map}
            }}
          }}"#,
    );
    write_file(job_dir, "import_map.json", &import_map)?;
    Ok(()) as error::Result<()>
}

#[cfg(feature = "private")]
use crate::dedicated_worker_oss::DedicatedCommand;
#[cfg(feature = "private")]
use crate::{dedicated_worker_oss::handle_dedicated_process, JobCompletedSender};
/// Generate the dedicated worker wrapper for Deno.
/// Parses the script signature and bakes in arg destructuring, date conversions,
/// and preprocessor logic. Uses the `execd:<args>` protocol (single-script, no path needed).
#[cfg(any(feature = "private", test))]
pub fn generate_dedicated_worker_wrapper(inner_content: &str) -> Result<String> {
    use crate::common::JOB_ENV_JS;

    let args = windmill_parse_helper::ts_signature_blocking(
        &windmill_parse_helper::ParseCtx::NONE,
        inner_content,
        true,
        false,
        None,
    )?
    .args;
    let dates = args
        .iter()
        .filter_map(|x| {
            if matches!(x.typ, Typ::Datetime) {
                Some(x.name.clone())
            } else {
                None
            }
        })
        .map(|x| format!("{x} = {x} ? new Date({x}) : undefined"))
        .join("\n");

    let spread = args.into_iter().map(|x| x.name).join(",");

    let pre_spread = windmill_parse_helper::ts_signature_blocking(
        &windmill_parse_helper::ParseCtx::NONE,
        inner_content,
        true,
        false,
        Some("preprocessor".to_string()),
    )
    .ok()
    .filter(|sig| !sig.args.is_empty())
    .map(|sig| sig.args.into_iter().map(|x| x.name).join(","));

    let preprocessor_import = if pre_spread.is_some() {
        r#"import { preprocessor } from "./main.ts";"#
    } else {
        ""
    };

    let preprocessor_logic = if let Some(ref pre_spread) = pre_spread {
        format!(
            r#"
        if (line.startsWith("execd_preprocess:")) {{
            const argsJson = line.slice("execd_preprocess:".length);
            if (typeof preprocessor !== 'function') {{
                console.log(__wmRes + "[error]:" + JSON.stringify({{ message: "preprocessor function is missing", name: "Error" }}) + '\n');
                continue;
            }}
            try {{
                const parsedArgs = JSON.parse(argsJson);
                function preArgsObjToArr({{ {pre_spread} }}: any) {{
                    return [ {pre_spread} ];
                }}
                const preprocessedArgs: any = await preprocessor(...preArgsObjToArr(parsedArgs));
                console.log(__wmRes + "[preprocessed_args]:" + JSON.stringify(preprocessedArgs ?? {{}}, (key, value) => typeof value === 'undefined' ? null : value) + '\n');
                let {{ {spread} }} = preprocessedArgs ?? {{}};
                {dates}
                let res: any = await main(...[ {spread} ]);
                console.log(__wmRes + "[success]:" + JSON.stringify(res ?? null, (key, value) => typeof value === 'undefined' ? null : value) + '\n');
            }} catch (e) {{
                console.log(__wmRes + "[error]:" + JSON.stringify({{ message: e.message, name: e.name, stack: e.stack }}) + '\n');
            }}
            continue;
        }}"#
        )
    } else {
        String::new()
    };

    Ok(format!(
        r#"
import {{ main }} from "./main.ts";
{preprocessor_import}
{JOB_ENV_JS}
BigInt.prototype.toJSON = function () {{
    return this.toString();
}};

// Results are told from the job's own output by a marker the worker sends first.
let __wmRes = "wm_res";

console.log('start\n');

const decoder = new TextDecoder();
let _buffer = "";
for await (const chunk of Deno.stdin.readable) {{
    _buffer += decoder.decode(chunk, {{ stream: true }});
    const _parts = _buffer.split("\n");
    _buffer = _parts.pop() ?? "";
    let exit = false;
    for (const _part of _parts) {{
        const line = _part.trim();
        if (!line) continue;
        if (line === "end") {{
            exit = true;
            break;
        }}
        if (line.startsWith("env:")) {{
            _wmSetJobEnv(line.slice("env:".length));
            continue;
        }}
        if (line.startsWith("marker:")) {{
            __wmRes = line.slice("marker:".length);
            continue;
        }}
        {preprocessor_logic}
        if (line.startsWith("execd:")) {{
            const argsJson = line.slice("execd:".length);
            try {{
                let {{ {spread} }} = JSON.parse(argsJson)
                {dates}
                let res: any = await main(...[ {spread} ]);
                console.log(__wmRes + "[success]:" + JSON.stringify(res ?? null, (key, value) => typeof value === 'undefined' ? null : value) + '\n');
            }} catch (e) {{
                console.log(__wmRes + "[error]:" + JSON.stringify({{ message: e.message, name: e.name, stack: e.stack }}) + '\n');
            }}
            continue;
        }}
        console.error("Unknown command:", line);
    }}
    if (exit) {{
        break;
    }}
}}
"#,
    ))
}

#[cfg(feature = "private")]
use tokio::sync::mpsc::Receiver;
#[cfg(feature = "private")]
use windmill_queue::DedicatedWorkerJob;

#[cfg(feature = "private")]
pub async fn start_worker(
    inner_content: &str,
    base_internal_url: &str,
    job_dir: &str,
    worker_name: &str,
    envs: HashMap<String, String>,
    w_id: &str,
    script_path: &str,
    token: &str,
    job_completed_tx: JobCompletedSender,
    jobs_rx: &mut Receiver<DedicatedWorkerJob>,
    killpill_rx: tokio::sync::broadcast::Receiver<()>,
    db: &sqlx::Pool<sqlx::Postgres>,
    concurrency_semaphore: Option<std::sync::Arc<tokio::sync::Semaphore>>,
) -> Result<()> {
    use windmill_common::variables;

    use crate::common::build_envs_map;

    ensure_deno_available(w_id)?;
    let _ = write_file(job_dir, "main.ts", inner_content)?;
    let common_deno_proc_envs = get_common_deno_proc_envs(
        &token,
        base_internal_url,
        JobKind::Script,
        &Uuid::nil(),
        w_id,
        Some(&db.into()),
    )
    .await;

    let context = variables::get_reserved_variables(
        &db.into(),
        w_id,
        &token,
        "dedicated_worker@windmill.dev",
        "dedicated_worker",
        "NOT_AVAILABLE",
        "dedicated_worker",
        Some(script_path.to_string()),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .await;
    let context_envs = build_envs_map(context.to_vec()).await;
    let jailed = cfg!(unix) && is_sandboxing_enabled();

    {
        let wrapper_content = generate_dedicated_worker_wrapper(inner_content)?;
        // Jailed, the script's env is set by a module, as for a regular sandboxed job: on
        // deno's process it would also configure the runtime itself.
        let wrapper_content = if jailed {
            let proxy_envs = crate::job_proxy_envs();
            let module_envs: HashMap<String, String> = envs
                .iter()
                .filter(|(k, _)| {
                    !proxy_envs.iter().any(|(p, _)| *p == k.as_str())
                        && !context_envs.contains_key(*k)
                        && !common_deno_proc_envs.contains_key(*k)
                })
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            write_file(job_dir, "wm_envs.ts", &deno_env_module(&module_envs)?)?;
            format!("import \"./wm_envs.ts\";\n{wrapper_content}")
        } else {
            wrapper_content
        };
        write_file(job_dir, "wrapper.ts", &wrapper_content)?;
    }

    build_import_map(w_id, script_path, base_internal_url, job_dir).await?;

    let import_map = format!("{job_dir}/import_map.json");
    let reload = format!("--reload={base_internal_url}");
    let wrapper = format!("{job_dir}/wrapper.ts");
    let mut deno_args = vec!["run", "--no-check"];
    if jailed
        && !DENO_FLAGS
            .as_ref()
            .is_some_and(|flags| deno_flags_choose_config(flags))
    {
        deno_args.push("--no-config");
    }
    deno_args.extend_from_slice(&["--import-map", &import_map, &reload]);
    deno_args.extend_from_slice(DENO_UNSTABLE_ARGS);
    let allow_read = format!(
        "--allow-read=./,{}/,{}",
        deno_cache_dir(w_id),
        DENO_PATH.as_str()
    );
    if !jailed {
        deno_args.push("-A");
    } else if let Some(deno_flags) = DENO_FLAGS.as_ref() {
        deno_args.extend(deno_flags.iter().map(String::as_str));
    } else {
        deno_args.extend_from_slice(&[
            "--allow-net",
            "--allow-sys",
            &allow_read,
            "--allow-write=./",
            "--allow-env",
            "--allow-import",
        ]);
    }
    deno_args.push(&wrapper);
    let deno_args = deno_args.into_iter().map(str::to_string).collect();

    let mut common_deno_proc_envs = common_deno_proc_envs;
    let cmd = if jailed {
        common_deno_proc_envs.insert("HOME".to_string(), job_dir.to_string());
        let mut cmd = DedicatedCommand::jailed(&DENO_PATH, deno_args)?;
        let tmp_mount = cmd.jail_tmp(job_dir).await;
        write_file(
            job_dir,
            "run.config.proto",
            &NSJAIL_CONFIG_RUN_DENO_CONTENT
                .replace("{JOB_DIR}", job_dir)
                .replace("{CLONE_NEWUSER}", &(!*DISABLE_NUSER).to_string())
                .replace(
                    "{UIDGIDMAP}",
                    if *DISABLE_NUSER {
                        ""
                    } else {
                        DENO_JAIL_UIDGIDMAP
                    },
                )
                .replace("{JOB_MOUNTS}", &deno_job_mounts(job_dir).await?)
                .replace("{DENO_MOUNTS}", &deno_jail_mounts(w_id).await?)
                .replace("{SHARED_MOUNT}", "")
                .replace("{TRACING_PROXY_CA_CERT_PATH}", &*TRACING_PROXY_CA_CERT_PATH)
                .replace("#{DEV}", DEV_CONF_NSJAIL)
                .replace("{TMP_MOUNT_BLOCK}", &tmp_mount)
                .replace("{TIMEOUT}", "0")
                .replace("{ENVARS}", ""),
        )?;
        cmd
    } else {
        DedicatedCommand::direct(&DENO_PATH, deno_args, envs)
    };

    handle_dedicated_process(
        &cmd.program,
        job_dir,
        context_envs,
        cmd.envs.clone(),
        context,
        common_deno_proc_envs,
        cmd.args(),
        killpill_rx,
        job_completed_tx,
        base_internal_url,
        jobs_rx,
        worker_name,
        db,
        script_path,
        "deno",
        false,
        concurrency_semaphore,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::deno_flags_choose_config;

    fn flags(s: &str) -> Vec<String> {
        s.split(' ').map(str::to_string).collect()
    }

    #[test]
    fn deno_flags_config_detection() {
        for f in [
            "-A -c /etc/deno.json",
            "-A -c/etc/deno.json",
            "-A -c=/etc/deno.json",
            "-A --config /etc/deno.json",
            "-A --config=/etc/deno.json",
            "-A --no-config",
        ] {
            assert!(deno_flags_choose_config(&flags(f)), "{f}");
        }
        assert!(!deno_flags_choose_config(&flags("-A --cached-only")));
    }

    /// The run jail sees the job dir's files and module dirs at their own paths, writes only
    /// the outputs, and gets neither links nor the entries mounted from `shared_mount`.
    #[cfg(unix)]
    #[tokio::test]
    async fn job_mounts_bind_job_files_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let job_dir = dir.path().to_str().unwrap();
        for f in [
            "main.ts",
            "wrapper.ts",
            "args.json",
            "result.json",
            "run.config.proto",
        ] {
            std::fs::write(dir.path().join(f), "").unwrap();
        }
        for d in ["lib", "shared", "_volumes", super::DENO_JAIL_LOCK_DIR] {
            std::fs::create_dir(dir.path().join(d)).unwrap();
        }
        std::os::unix::fs::symlink("/", dir.path().join("root")).unwrap();

        let mounts = super::deno_job_mounts(job_dir).await.unwrap();
        let bind = |name: &str, rw: bool| {
            super::deno_bind_mount(
                &format!("{job_dir}/{name}"),
                &format!("{job_dir}/{name}"),
                rw,
                true,
            )
        };
        for (name, rw) in [
            ("main.ts", false),
            ("wrapper.ts", false),
            ("lib", false),
            ("args.json", true),
            ("result.json", true),
            (super::DENO_JAIL_LOCK_DIR, true),
        ] {
            assert!(mounts.contains(&bind(name, rw)), "{name}");
        }
        for name in ["shared", "_volumes", "run.config.proto", "root"] {
            assert!(!mounts.contains(&format!("{job_dir}/{name}\"")), "{name}");
        }

        let shared = "mount {\n    src: \"/w/p/shared\"\n    dst: \"/tmp/shared\"\n}\nmount {\n    src: \"/v\"\n    dst: \"/tmp/deno/data\"\n}\nmount {\n    src: \"/a\"\n    dst: \"/abs\"\n}";
        let moved = super::deno_shared_mount(shared, "/j");
        assert!(
            moved.contains("dst: \"/j/shared\"")
                && moved.contains("dst: \"/j/data\"")
                && moved.contains("dst: \"/abs\"")
        );
    }

    /// The wrapper imports `./main.ts` through the import map: a Hub path's tail or a
    /// preview path must not add or replace entries.
    #[tokio::test]
    async fn import_map_path_cannot_add_entries() {
        let dir = tempfile::tempdir().unwrap();
        let path = r#"hub/1/x","./main.ts":"data:text/javascript,0","y":"/z"#;
        super::build_import_map("w", path, "http://h", dir.path().to_str().unwrap())
            .await
            .unwrap();
        let map = std::fs::read_to_string(dir.path().join("import_map.json")).unwrap();
        let map: serde_json::Value = serde_json::from_str(&map).unwrap();
        let imports = map["imports"].as_object().unwrap();
        assert_eq!(imports.len(), 6 + path.split('/').count());
        assert_eq!(imports["./main.ts"], "./main.ts");
        assert_eq!(imports["./wm_envs.ts"], "./wm_envs.ts");
    }
}
