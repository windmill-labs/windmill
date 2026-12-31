use convert_case::{Case, Casing};
use itertools::Itertools;
use regex::Regex;
use serde_json::value::RawValue;
use std::{collections::HashMap, path::Path, process::Stdio};
use tokio::process::Command;
use uuid::Uuid;
use windmill_common::{
    error::{self, to_anyhow, Result},
    scripts::ScriptLang,
    utils::calculate_hash,
    worker::{write_file, Connection},
    workspace_dependencies::clean_lock_from_annotations,
};
use windmill_queue::MiniPulledJob;

use windmill_parser::{MainArgSignature, Typ};
use windmill_queue::{append_logs, CanceledBy};

use crate::common::DEV_CONF_NSJAIL;
use crate::{
    common::{
        build_command_with_isolation, create_args_and_out_file, get_reserved_variables,
        read_regular_file, read_result, resolve_nsjail_timeout, resolve_nsjail_tmp_mount_block,
        script_envars, start_child_process, JobStagingDir, MaybeLock, OccupancyMetrics,
    },
    handle_child::handle_child,
    is_sandboxing_enabled, COMPOSER_CACHE_DIR, COMPOSER_PATH, DISABLE_NUSER, NSJAIL_PATH, PATH_ENV,
    PHP_PATH, PROXY_ENVS, TRACING_PROXY_CA_CERT_PATH,
};
use windmill_common::client::AuthedClient;

const NSJAIL_CONFIG_RUN_PHP_CONTENT: &str = include_str!("../nsjail/run.php.config.proto");
const NSJAIL_CONFIG_LOCK_PHP_CONTENT: &str = include_str!("../nsjail/lock.php.config.proto");

lazy_static::lazy_static! {
    static ref RE: Regex = Regex::new(r"^//\s?(\S+)\s*$").unwrap();
    // Set COMPOSER_VENDOR_CACHE_DISABLED=1 to always run `composer install`
    // instead of reusing a previously cached vendor directory.
    pub static ref COMPOSER_VENDOR_CACHE_DISABLED: bool =
        std::env::var("COMPOSER_VENDOR_CACHE_DISABLED").is_ok();
}

const COMPOSER_LOCK_SPLIT: &str = "\nLOCK\n";

/// Installed `vendor/` trees, keyed by requirements + lock. Only the worker writes here, by
/// copying a finished install out of its staging dir; no jail mounts the directory writable.
fn installed_vendor_path(hash: &str) -> String {
    format!("{}/installed/{hash}", *COMPOSER_CACHE_DIR)
}

fn ensure_php_tool_installed(tool: &str, path: &str) -> Result<()> {
    // A bare name is resolved through PATH when the process starts, not here.
    let path_ref = Path::new(path);
    if !path_ref.is_absolute() || path_ref.exists() {
        return Ok(());
    }
    Err(error::Error::ExecutionErr(format!(
        "{tool} is not installed on this worker (looked for it at {path}). PHP and Composer are no \
         longer included in the standard windmill and windmill-ee images: they ship only in the \
         full images. To run PHP scripts, switch the workers that run PHP jobs to \
         ghcr.io/windmill-labs/windmill-full (Community Edition) or \
         ghcr.io/windmill-labs/windmill-ee-full (Enterprise Edition), or install PHP and Composer \
         on them and point PHP_PATH and COMPOSER_PATH at them."
    )))
}

static PHP_PARSER_SLOT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

pub(crate) async fn php_main_signature(
    code: &str,
    main_override: Option<String>,
) -> Result<MainArgSignature> {
    php_main_signature_with_slot(code, main_override, &PHP_PARSER_SLOT).await
}

async fn php_main_signature_with_slot(
    code: &str,
    main_override: Option<String>,
    slot: &'static tokio::sync::Semaphore,
) -> Result<MainArgSignature> {
    let acquire = slot.acquire();
    tokio::pin!(acquire);
    // Retain the acquisition across the warning to preserve its FIFO queue position.
    let permit = tokio::select! {
        permit = &mut acquire => permit,
        _ = tokio::time::sleep(std::time::Duration::from_secs(1)) => {
            tracing::warn!("Waiting over a second for PHP signature parser capacity");
            acquire.await
        }
    }
    .map_err(to_anyhow)?;
    let code = code.to_owned();
    tokio::task::spawn_blocking(move || {
        // Parsing walks the entire AST. Keep its stack off async workers and retain
        // the process-wide CPU limit even if the awaiting job is cancelled.
        let _permit = permit;
        windmill_parse_helper::php_signature_blocking(
            &windmill_parse_helper::ParseCtx::NONE,
            &code,
            main_override,
        )
    })
    .await
    .map_err(|e| error::Error::internal_err(format!("PHP signature parsing task failed: {e}")))?
    .map_err(Into::into)
}

pub fn parse_php_imports(code: &str) -> anyhow::Result<Option<String>> {
    let find_requirements = code
        .lines()
        .find_position(|x| x.starts_with("//require:") || x.starts_with("// require:"));

    if let Some((pos, _)) = find_requirements {
        let requirements = code
            .lines()
            .skip(pos + 1)
            .map_while(|x| {
                RE.captures(x).map(|x| {
                    match x.get(1).unwrap().as_str().split("@").collect_vec()[..] {
                        [path, version] => (path.to_string(), version.to_string()),
                        [path] | [path, ..] => (path.to_string(), "*".to_string()),
                        [] => unreachable!(),
                    }
                })
            })
            .collect::<HashMap<_, _>>();

        let composer_json =
            serde_json::to_string_pretty(&HashMap::from([("require", requirements)]))
                .map_err(to_anyhow)?;

        Ok(Some(composer_json))
    } else {
        Ok(None)
    }
}

pub async fn composer_install(
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    job_id: &Uuid,
    w_id: &str,
    conn: &Connection,
    job_dir: &str,
    worker_name: &str,
    requirements: String,
    lock: Option<String>,
    occupancy_metrics: &mut OccupancyMetrics,
) -> Result<String> {
    ensure_php_tool_installed("PHP", PHP_PATH.as_str())?;
    ensure_php_tool_installed("Composer", COMPOSER_PATH.as_str())?;

    // When no lock is provided (previews), try to reuse a previously resolved
    // lockfile from the DB so we can hit the same vendor cache as deployed scripts.
    let lock = if lock.is_none() && !*COMPOSER_VENDOR_CACHE_DISABLED {
        let req_hash = format!("composer-{}", calculate_hash(&requirements));
        if let Some(db) = conn.as_sql() {
            sqlx::query_scalar!(
                "SELECT lockfile FROM pip_resolution_cache WHERE hash = $1",
                req_hash
            )
            .fetch_optional(db)
            .await
            .ok()
            .flatten()
        } else {
            None
        }
    } else {
        lock
    };

    // Cache the installed vendor/ directory keyed by requirements + lock content.
    // Set COMPOSER_VENDOR_CACHE_DISABLED=1 to opt out.
    let vendor_cache_hit = if !*COMPOSER_VENDOR_CACHE_DISABLED {
        if let Some(ref lock_content) = lock {
            let hash = calculate_hash(&format!("{requirements}{lock_content}"));
            let vendor_cache_path = installed_vendor_path(&hash);
            let remote_path = format!("composer/vendor/{hash}");

            let (hit, cache_logs) =
                crate::global_cache::load_cache(&vendor_cache_path, &remote_path, true).await;

            if hit {
                append_logs(
                    job_id,
                    w_id,
                    format!("vendor cache hit, skipping composer install\n{cache_logs}"),
                    conn,
                )
                .await;

                #[cfg(unix)]
                std::os::unix::fs::symlink(&vendor_cache_path, format!("{job_dir}/vendor"))
                    .map_err(|e| {
                        error::Error::ExecutionErr(format!(
                            "could not symlink cached vendor dir: {e}"
                        ))
                    })?;

                #[cfg(not(unix))]
                windmill_common::worker::copy_dir_recursively(
                    &std::path::PathBuf::from(&vendor_cache_path),
                    &std::path::PathBuf::from(&format!("{job_dir}/vendor")),
                )?;

                true
            } else {
                false
            }
        } else {
            false
        }
    } else {
        false
    };

    if vendor_cache_hit {
        return Ok(match lock {
            Some(l) => format!("{requirements}{COMPOSER_LOCK_SPLIT}{l}"),
            None => unreachable!("cache hit requires a lock"),
        });
    }

    // composer runs package code (plugins, scripts) in a directory of its own: the worker
    // takes back vendor/ and composer.lock from it, and nothing else reaches job_dir.
    let staging = JobStagingDir::new(job_dir, "composer").await?;
    write_file(&staging.path, "composer.json", &requirements)?;

    if let Some(lock) = lock.as_ref() {
        write_file(&staging.path, "composer.lock", lock)?;
    }

    // COMPOSER_HOME (config.json, auth.json, global plugins) and composer's download cache
    // are trusted by every later composer run that reads them, so each install gets fresh
    // ones inside its staging dir and they are discarded with it. Reuse across jobs comes
    // from the installed vendor/ trees only.
    let composer_home = staging.entry(".composer-home");
    let composer_download_cache = staging.entry(".composer-cache");
    tokio::fs::create_dir(&composer_home).await?;
    tokio::fs::create_dir(&composer_download_cache).await?;
    // Operators keep private-repository credentials in `<cache>/composer/auth.json`, which no
    // job can write. Only that file is carried into the job's home, not a `config.json`
    // beside it. `COMPOSER_AUTH` works too.
    if let Ok(auth) = read_regular_file(&format!("{}/auth.json", *COMPOSER_CACHE_DIR)).await {
        write_file(&composer_home, "auth.json", &auth)?;
    }

    // `composer install` runs the plugin and script code of installed packages, so
    // when sandboxing is on it is confined under nsjail like the run step, with only
    // the staging dir writable. Inside the jail the environment is cleared down to
    // what composer needs: PATH, COMPOSER_HOME and COMPOSER_CACHE_DIR (both in the
    // staging dir), the proxies, the operator-controlled WHITELIST_ENVS, and every
    // other COMPOSER_* var from the worker env — Windmill has no managed
    // composer-registry setting, so operators supply private Packagist auth and
    // composer tuning (COMPOSER_AUTH, COMPOSER_PROCESS_TIMEOUT, …) through those. A
    // custom COMPOSER_CAFILE/COMPOSER_CAPATH is bind-mounted so TLS to private feeds
    // keeps working. COMPOSER_PATH is Windmill-internal. Without sandboxing composer
    // runs directly, with no isolation.
    let composer_args = ["install", "--no-dev", "--no-progress"];
    let child_cmd = if is_sandboxing_enabled() {
        let nsjail_timeout = resolve_nsjail_timeout(conn, w_id, *job_id, None).await;
        // A custom CA bundle/dir lives outside the jail's mounts; bind it in so
        // composer's TLS can read it (mandatory: false → skipped when the path is unset).
        let ca_mount = ["COMPOSER_CAFILE", "COMPOSER_CAPATH"]
            .iter()
            .filter_map(|k| std::env::var(k).ok().filter(|v| !v.trim().is_empty()))
            .map(|p| {
                format!(
                    "mount {{\n    src: \"{p}\"\n    dst: \"{p}\"\n    is_bind: true\n    mandatory: false\n}}\n"
                )
            })
            .collect::<String>();
        write_file(
            job_dir,
            "lock.config.proto",
            NSJAIL_CONFIG_LOCK_PHP_CONTENT
                .replace("{TIMEOUT}", &nsjail_timeout)
                .replace("{STAGING_DIR}", &staging.path)
                .replace("{CLONE_NEWUSER}", &(!*DISABLE_NUSER).to_string())
                .replace("{TRACING_PROXY_CA_CERT_PATH}", &*TRACING_PROXY_CA_CERT_PATH)
                .replace("{CA_MOUNT}", &ca_mount)
                .replace("#{DEV}", DEV_CONF_NSJAIL)
                .replace(
                    "{TMP_MOUNT_BLOCK}",
                    &resolve_nsjail_tmp_mount_block(&staging.path).await,
                )
                .as_str(),
        )?;

        let composer_passthrough_envs: Vec<(String, String)> = std::env::vars()
            .filter(|(k, _)| {
                k.starts_with("COMPOSER_")
                    && k != "COMPOSER_HOME"
                    && k != "COMPOSER_CACHE_DIR"
                    && k != "COMPOSER_PATH"
            })
            .collect();

        let mut nsjail_args = vec![
            "--config",
            "lock.config.proto",
            "--",
            COMPOSER_PATH.as_str(),
        ];
        nsjail_args.extend(composer_args);

        let mut child_cmd = Command::new(NSJAIL_PATH.as_str());
        child_cmd
            .current_dir(job_dir)
            .env_clear()
            // HOME is set to /tmp by the nsjail config; keep_env passes the rest.
            .env("PATH", PATH_ENV.as_str())
            .envs(PROXY_ENVS.clone())
            .envs(&*crate::worker::WHITELIST_ENVS)
            .envs(composer_passthrough_envs)
            .env("COMPOSER_HOME", &composer_home)
            .env("COMPOSER_CACHE_DIR", &composer_download_cache)
            .args(nsjail_args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        child_cmd
    } else {
        let mut child_cmd = Command::new(&*COMPOSER_PATH);
        child_cmd
            .current_dir(&staging.path)
            .env("COMPOSER_HOME", &composer_home)
            .env("COMPOSER_CACHE_DIR", &composer_download_cache)
            .args(composer_args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        child_cmd
    };
    let child_executable = if is_sandboxing_enabled() {
        NSJAIL_PATH.as_str()
    } else {
        COMPOSER_PATH.as_str()
    };
    let child_process = start_child_process(child_cmd, child_executable, false).await?;

    handle_child(
        job_id,
        conn,
        mem_peak,
        canceled_by,
        child_process,
        // jailed when sandboxing is on, so mem sampling finds the real process
        is_sandboxing_enabled(),
        worker_name,
        w_id,
        "composer install",
        None,
        false,
        &mut Some(occupancy_metrics),
        None,
        None,
    )
    .await?;

    // lock was `None` means composer resolved deps from scratch (no lock from
    // caller or DB). This is the only case where we should update the DB cache.
    let freshly_resolved = lock.is_none();
    let resolved_lock = match lock {
        Some(l) => l,
        None => read_regular_file(&staging.entry("composer.lock")).await?,
    };
    take_vendor_dir(&staging.entry("vendor"), &format!("{job_dir}/vendor")).await?;
    drop(staging);
    write_file(job_dir, "composer.json", &requirements)?;
    write_file(job_dir, "composer.lock", &resolved_lock)?;

    // Save the freshly installed vendor/ to the cache for future executions.
    if !*COMPOSER_VENDOR_CACHE_DISABLED {
        let hash = calculate_hash(&format!("{requirements}{resolved_lock}"));
        let vendor_cache_path = installed_vendor_path(&hash);
        if let Err(e) = crate::global_cache::save_cache(
            &vendor_cache_path,
            &format!("composer/vendor/{hash}"),
            &format!("{job_dir}/vendor"),
            true,
        )
        .await
        {
            tracing::warn!("Could not save composer vendor dir to cache: {e:?}");
        }

        // Cache the resolved lockfile in the DB so future previews (which lack a
        // lock file) can look it up by requirements hash and hit the same vendor
        // cache. TTL of 7 days keeps previews reasonably fresh.
        // Only write when composer resolved from scratch (no lock from caller or
        // DB) to avoid endlessly refreshing the TTL on stale resolutions.
        if freshly_resolved {
            let req_hash = format!("composer-{}", calculate_hash(&requirements));
            if let Some(db) = conn.as_sql() {
                if let Err(e) = sqlx::query!(
                    "INSERT INTO pip_resolution_cache (hash, lockfile, expiration) VALUES ($1, $2, now() + ('7 days')::interval) ON CONFLICT (hash) DO UPDATE SET lockfile = EXCLUDED.lockfile, expiration = EXCLUDED.expiration",
                    req_hash,
                    &resolved_lock
                )
                .execute(db)
                .await
                {
                    tracing::warn!("Could not cache composer lockfile resolution: {e:?}");
                }
            }
        }
    }

    Ok(format!(
        "{requirements}{COMPOSER_LOCK_SPLIT}{resolved_lock}"
    ))
}

/// Moves the vendor dir composer installed into the job dir, if it is a real directory. Its
/// content is the installed packages' own and is mounted as such into the run.
async fn take_vendor_dir(src: &str, dst: &str) -> Result<()> {
    match tokio::fs::symlink_metadata(src).await {
        Ok(m) if m.is_dir() => Ok(tokio::fs::rename(src, dst).await?),
        Ok(_) => Err(error::Error::ExecutionErr(
            "composer install left a vendor entry that is not a directory".to_string(),
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn generate_resource_class(rt_name: &str, arg_name: &str) -> String {
    let rt_name = rt_name.to_case(Case::Pascal);
    format!(
        "#[AllowDynamicProperties]
class {rt_name} {{
  public function __construct($data) {{
    foreach ($data AS $key => $value) $this->{{$key}} = $value;
  }}
}}
$args->{arg_name} = new {rt_name}($args->{arg_name});"
    )
}

fn split_reqs_and_lock(content: &String) -> error::Result<(Option<String>, Option<String>)> {
    let splitted = content.split(COMPOSER_LOCK_SPLIT).collect_vec();
    if splitted.len() != 2 {
        return Err(error::Error::ExecutionErr(format!(
            "Invalid requirements, expected to find LOCK split pattern in reqs. Found: |{content}|"
        )));
    }

    Ok((
        Some(clean_lock_from_annotations(splitted[0], ScriptLang::Php)),
        Some(splitted[1].to_string()),
    ))
}

#[tracing::instrument(level = "trace", skip_all)]
pub async fn handle_php_job(
    maybe_lock: MaybeLock,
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
    occupancy_metrics: &mut OccupancyMetrics,
) -> error::Result<Box<RawValue>> {
    ensure_php_tool_installed("PHP", PHP_PATH.as_str())?;

    let (composer_json, composer_lock) = match &maybe_lock {
        MaybeLock::Resolved { lock } if !lock.is_empty() => split_reqs_and_lock(lock)?,
        MaybeLock::Unresolved { workspace_dependencies } => (
            workspace_dependencies
                .get_php()?
                .or(parse_php_imports(inner_content)?),
            None,
        ),
        _ => (parse_php_imports(inner_content)?, None),
    };

    let autoload_line = if let Some(composer_json) = composer_json {
        let logs1 = "\n\n--- COMPOSER INSTALL ---\n".to_string();
        append_logs(&job.id, &job.workspace_id, logs1, conn).await;

        composer_install(
            mem_peak,
            canceled_by,
            &job.id,
            &job.workspace_id,
            conn,
            job_dir,
            worker_name,
            composer_json,
            composer_lock,
            occupancy_metrics,
        )
        .await?;
        "require './vendor/autoload.php';"
    } else {
        ""
    };

    let init_logs = "\n\n--- PHP CODE EXECUTION ---\n".to_string();

    append_logs(&job.id, job.workspace_id.to_string(), init_logs, conn).await;

    let _ = write_file(job_dir, "main.php", inner_content)?;

    let main_override = job.script_entrypoint_override.as_deref();

    let write_wrapper_f = async {
        let args = php_main_signature(inner_content, main_override.map(ToString::to_string))
            .await?
            .args;

        let args_to_include = args
            .iter()
            .filter(|x| {
                !x.has_default || job.args.as_ref().is_some_and(|a| a.contains_key(&x.name))
            })
            .collect::<Vec<_>>();

        let func_args_str = args_to_include
            .iter()
            .map(|x| format!("$args->{}", x.name))
            .collect::<Vec<String>>()
            .join(",");

        let resource_classes = args_to_include
            .iter()
            .filter_map(|x| match &x.typ {
                Typ::Resource(name) => Some((name, &x.name)),
                _ => None,
            })
            .unique()
            .map(|(rt_name, arg_name)| generate_resource_class(rt_name, arg_name))
            .collect::<Vec<_>>()
            .join("\n\n");

        let main_name = main_override.unwrap_or("main");

        let wrapper_content: String = format!(
            r#"
<?php
{autoload_line}
require './main.php';

$args_str = file_get_contents('./args.json');
$args = json_decode($args_str);

{resource_classes}

try {{
  $res = {main_name}({func_args_str});
  file_put_contents("result.json", json_encode($res));
}} catch (Exception $e) {{
    $err = [
        "message" => $e->getMessage(),
        "name" => get_class($e),
        "stack" => $e->getTraceAsString()
    ];
    $step_id = getenv('WM_FLOW_STEP_ID');
    if ($step_id) {{
        $err["step_id"] = $step_id;
    }}
    $job_id = getenv('WM_JOB_ID');
    if ($job_id) {{
        $err["job_id"] = $job_id;
    }}
    $flow_path = getenv('WM_FLOW_PATH');
    if ($flow_path) {{
        $err["flow_path"] = $flow_path;
    }}
    file_put_contents("result.json", json_encode($err));
    exit(1);
}}
    "#,
        );
        write_file(job_dir, "wrapper.php", &wrapper_content)?;
        Ok(()) as error::Result<()>
    };

    let reserved_variables_args_out_f = async {
        let args_and_out_f = async {
            create_args_and_out_file(&client, job, job_dir, conn).await?;
            Ok(()) as Result<()>
        };
        let reserved_variables_f = async {
            let vars =
                get_reserved_variables(job, &client.token, conn, parent_runnable_path.clone())
                    .await?;
            Ok(vars) as Result<HashMap<String, String>>
        };
        let (_, reserved_variables) = tokio::try_join!(args_and_out_f, reserved_variables_f)?;
        Ok(reserved_variables) as error::Result<HashMap<String, String>>
    };

    let (reserved_variables, _) = tokio::try_join!(reserved_variables_args_out_f, write_wrapper_f)?;

    let child = if is_sandboxing_enabled() {
        let nsjail_timeout =
            resolve_nsjail_timeout(conn, &job.workspace_id, job.id, job.timeout).await;

        let mut nsjail_cmd = Command::new(NSJAIL_PATH.as_str());
        let args = vec![
            "--config",
            "run.config.proto",
            "--",
            &PHP_PATH,
            "/tmp/wrapper.php",
        ];
        nsjail_cmd
            .current_dir(job_dir)
            .env_clear()
            .envs(reserved_variables)
            .envs(crate::get_otel_context_envs(&job.id))
            .env("BASE_INTERNAL_URL", base_internal_url)
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let _ = write_file(
            job_dir,
            "run.config.proto",
            &NSJAIL_CONFIG_RUN_PHP_CONTENT
                .replace("{JOB_DIR}", job_dir)
                .replace("{CLONE_NEWUSER}", &(!*DISABLE_NUSER).to_string())
                .replace("{SHARED_MOUNT}", shared_mount)
                .replace(
                    "{TMP_MOUNT_BLOCK}",
                    &resolve_nsjail_tmp_mount_block(job_dir).await,
                )
                .replace("{TIMEOUT}", &nsjail_timeout)
                .replace("{ENVARS}", &script_envars(&envs, &nsjail_cmd, &[])),
        )?;
        start_child_process(nsjail_cmd, NSJAIL_PATH.as_str(), false).await?
    } else {
        let script_path = format!("{job_dir}/wrapper.php");
        let args = vec![script_path.as_str()];

        let mut php_cmd = build_command_with_isolation(&*PHP_PATH, &args);
        php_cmd
            .current_dir(job_dir)
            .env_clear()
            .envs(envs)
            .envs(reserved_variables)
            .envs(crate::get_otel_context_envs(&job.id))
            .env("BASE_INTERNAL_URL", base_internal_url)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        start_child_process(php_cmd, &*PHP_PATH, false).await?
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
        "php run",
        job.timeout,
        false,
        &mut Some(occupancy_metrics),
        None,
        None,
    )
    .await?;
    read_result(job_dir, None).await
}

#[cfg(test)]
mod tests {
    use super::{php_main_signature_with_slot, NSJAIL_CONFIG_LOCK_PHP_CONTENT};

    #[test]
    fn install_jail_writes_only_to_its_staging_dir() {
        let writable: Vec<&str> = NSJAIL_CONFIG_LOCK_PHP_CONTENT
            .split("mount {")
            .skip(1)
            .filter_map(|m| m.split("\n}").next())
            .filter(|m| m.lines().any(|l| l.trim() == "rw: true"))
            .filter_map(|m| {
                m.lines()
                    .find_map(|l| l.trim().strip_prefix("src: "))
                    .map(|s| s.trim_matches('"'))
            })
            .collect();
        assert_eq!(writable, ["/dev/null", "{STAGING_DIR}"]);
    }

    #[test]
    fn cancelled_parse_retains_slot_until_blocking_work_finishes() {
        static SLOT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .max_blocking_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let blocker = runtime.spawn_blocking(move || {
            started_tx.send(()).unwrap();
            let _ = release_rx.recv();
        });

        runtime.block_on(async {
            started_rx.await.unwrap();
            let parse = tokio::spawn(php_main_signature_with_slot(
                "<?php function main() {}",
                None,
                &SLOT,
            ));
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                while SLOT.available_permits() != 0 {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();

            parse.abort();
            assert!(parse.await.unwrap_err().is_cancelled());
            assert!(SLOT.try_acquire().is_err());

            release_tx.send(()).unwrap();
            blocker.await.unwrap();
            let _permit = tokio::time::timeout(std::time::Duration::from_secs(5), SLOT.acquire())
                .await
                .unwrap()
                .unwrap();
        });
    }
}
