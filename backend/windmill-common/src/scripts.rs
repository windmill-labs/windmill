/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

pub use windmill_types::scripts::*;

use crate::{
    error::to_anyhow,
    runnable_settings::{self},
    utils::http_get_from_hub,
    workspace_dependencies::WorkspaceDependenciesAnnotatedRefs,
    DB, DEFAULT_HUB_BASE_URL, HUB_BASE_URL, PRIVATE_HUB_MIN_VERSION,
};

use crate::worker::HUB_CACHE_DIR;
use anyhow::Context;
use backon::ConstantBuilder;
use backon::{BackoffBuilder, Retryable};
use itertools::Itertools;
use regex::Regex;

use crate::utils::{parse_hub_id, StripPath};

/// The tag a script's dependency job runs on, given the script's own tag; `None` leaves it to
/// `push`'s default (the language tag). Every relock of a script must use this, or a relock
/// lands on a worker pool other than the one its deploy locked on and resolves packages
/// differently.
/// Dedicated workers are handled by `push`, which gives `dedicated_worker` precedence. Below
/// that, `push` replaces this result with the instance's `dependency_job_tag` setting when it is
/// set, except for bunnative.
pub fn dependency_job_tag(tag: Option<String>, language: &ScriptLang) -> Option<String> {
    if tag.as_ref().is_some_and(|x| x.contains("$args[")) {
        None
    } else if *language == ScriptLang::Bunnative {
        // the bundle must be built on a worker with the bun tag, whatever the script's tag
        None
    } else {
        tag
    }
}

pub fn extract_workspace_dependencies_annotated_refs(
    lang: &ScriptLang,
    code: &str,
    runnable_path: &str,
) -> Option<WorkspaceDependenciesAnnotatedRefs<String>> {
    use ScriptLang::*;
    lazy_static::lazy_static! {
        static ref RE_PYTHON: Regex = Regex::new(r"^\#\s?(\S+)\s*$").unwrap();
    }
    match lang {
        // TODO: Maybe use regex
        Bun | Bunnative | Nativets => WorkspaceDependenciesAnnotatedRefs::parse(
            "//",
            "package_json",
            code,
            None,
            runnable_path,
        ),
        Python3 => WorkspaceDependenciesAnnotatedRefs::parse(
            "#",
            "requirements",
            code,
            Some(&RE_PYTHON),
            runnable_path,
        ),
        Go => WorkspaceDependenciesAnnotatedRefs::parse("//", "go_mod", code, None, runnable_path),
        Php => WorkspaceDependenciesAnnotatedRefs::parse(
            "//",
            "composer_json",
            code,
            None,
            runnable_path,
        ),
        Powershell => WorkspaceDependenciesAnnotatedRefs::parse(
            "#",
            "modules_json",
            code,
            None,
            runnable_path,
        ),
        // A workspace renv.lock is used whole, so R takes no inline content: the regex matches
        // nothing, which keeps a `# pin:` or `#r:` line after the annotation out of it.
        Rlang => {
            lazy_static::lazy_static! {
                static ref NO_INLINE: regex::Regex = regex::Regex::new(r"[^\s\S]").unwrap();
            }
            WorkspaceDependenciesAnnotatedRefs::parse(
                "#",
                "renv_lock",
                code,
                Some(&NO_INLINE),
                runnable_path,
            )
        }
        _ => return None,
    }
}

pub async fn prefetch_cached_script(
    script: Script<ScriptRunnableSettingsHandle>,
    db: &DB,
) -> crate::error::Result<Script<ScriptRunnableSettingsInline>> {
    prefetch_cached_script_inner(script, db, true).await
}

/// [`prefetch_cached_script`] without deriving the address, for callers that resolve it
/// themselves — the workspace export memoizes one lookup per distinct principal, and skips it
/// altogether for clients that only want the marker.
pub async fn prefetch_cached_script_without_email(
    script: Script<ScriptRunnableSettingsHandle>,
    db: &DB,
) -> crate::error::Result<Script<ScriptRunnableSettingsInline>> {
    prefetch_cached_script_inner(script, db, false).await
}

async fn prefetch_cached_script_inner(
    script: Script<ScriptRunnableSettingsHandle>,
    db: &DB,
    derive_email: bool,
) -> crate::error::Result<Script<ScriptRunnableSettingsInline>> {
    let derived_email = match script.on_behalf_of.as_deref().filter(|_| derive_email) {
        Some(permissioned_as) => Some(
            crate::users::get_email_from_permissioned_as_uncached(
                permissioned_as,
                &script.workspace_id,
                db,
            )
            .await?,
        ),
        None => None,
    };
    let rs = runnable_settings::from_handle(script.runnable_settings.runnable_settings_handle, db)
        .await?;
    let (debouncing_settings, concurrency_settings) =
        runnable_settings::prefetch_cached(&rs, db).await?;

    Ok(Script {
        workspace_id: script.workspace_id,
        hash: script.hash,
        path: script.path,
        parent_hashes: script.parent_hashes,
        summary: script.summary,
        description: script.description,
        content: script.content,
        created_by: script.created_by,
        created_at: script.created_at,
        archived: script.archived,
        schema: script.schema,
        deleted: script.deleted,
        is_template: script.is_template,
        extra_perms: script.extra_perms,
        lock: script.lock,
        lock_error_logs: script.lock_error_logs,
        language: script.language,
        kind: script.kind,
        tag: script.tag,
        envs: script.envs,
        dedicated_worker: script.dedicated_worker,
        ws_error_handler_muted: script.ws_error_handler_muted,
        priority: script.priority,
        cache_ttl: script.cache_ttl,
        cache_ignore_s3_path: script.cache_ignore_s3_path,
        timeout: script.timeout,
        delete_after_use: script.delete_after_use,
        delete_after_secs: script.delete_after_secs,
        restart_unless_cancelled: script.restart_unless_cancelled,
        visible_to_runner_only: script.visible_to_runner_only,
        auto_kind: script.auto_kind,
        codebase: script.codebase,
        has_preprocessor: script.has_preprocessor,
        // Derived, not stored: see the field's doc comment.
        on_behalf_of_email: derived_email,
        on_behalf_of: script.on_behalf_of,
        assets: script.assets,
        modules: script.modules,
        labels: script.labels,
        job_token_scopes: script.job_token_scopes,
        inherited_labels: script.inherited_labels,
        runnable_settings: ScriptRunnableSettingsInline {
            concurrency_settings: concurrency_settings.maybe_fallback(
                script.runnable_settings.concurrency_key,
                script.runnable_settings.concurrent_limit,
                script.runnable_settings.concurrency_time_window_s,
            ),
            debouncing_settings: debouncing_settings.maybe_fallback(
                script.runnable_settings.debounce_key,
                script.runnable_settings.debounce_delay_s,
            ),
        },
    })
}

pub async fn prefetch_cached_script_with_starred(
    sws: ScriptWithStarred<ScriptRunnableSettingsHandle>,
    db: &DB,
) -> crate::error::Result<ScriptWithStarred<ScriptRunnableSettingsInline>> {
    Ok(ScriptWithStarred {
        script: prefetch_cached_script(sws.script, db).await?,
        starred: sws.starred,
    })
}

pub async fn get_hub_script_by_path(
    path: StripPath,
    http_client: &reqwest::Client,
    db: &DB,
) -> crate::error::Result<String> {
    let id = parse_hub_id(path.to_path(), "hub/")?;
    let hub_base_url = (**HUB_BASE_URL.load()).clone();

    let result = http_get_from_hub(
        http_client,
        &format!("{hub_base_url}/raw/{id}/script.ts"),
        true,
        None,
        Some(db),
    )
    .await?
    .error_for_status()
    .map_err(to_anyhow)?
    .text()
    .await
    .map_err(to_anyhow);

    match result {
        Ok(result) => Ok(result),
        Err(e) => {
            if hub_base_url != DEFAULT_HUB_BASE_URL && id < PRIVATE_HUB_MIN_VERSION {
                tracing::info!("Not found on private hub, fallback to default hub for {id}");
                let content = http_get_from_hub(
                    http_client,
                    &format!("{DEFAULT_HUB_BASE_URL}/raw/{id}/script.ts"),
                    true,
                    None,
                    Some(db),
                )
                .await?
                .error_for_status()
                .map_err(to_anyhow)?
                .text()
                .await
                .map_err(to_anyhow)?;

                Ok(content)
            } else {
                Err(e)?
            }
        }
    }
}

pub async fn get_full_hub_script_by_path(
    path: StripPath,
    http_client: &reqwest::Client,
    db: Option<&DB>,
) -> crate::error::Result<HubScript> {
    get_full_hub_script_by_id(parse_hub_id(path.to_path(), "hub/")?, http_client, db).await
}

/// Performs no authorization and uses the instance's Hub credentials and shared cache: the caller
/// must already have decided this user may run or read this script.
pub async fn get_full_hub_script_by_id(
    version: i32,
    http_client: &reqwest::Client,
    db: Option<&DB>,
) -> crate::error::Result<HubScript> {
    // A cache entry that cannot be read or parsed counts as a miss rather than an error:
    // a truncated write leaves a file that exists but deserializes to nothing, and refetching
    // it is always preferable to failing the job push it was read for.
    let cache_path = format!("{}/{version}", *HUB_CACHE_DIR);
    let cached = match tokio::fs::read_to_string(&cache_path).await {
        Ok(content) => serde_json::from_str::<HubScript>(&content)
            .inspect_err(|e| {
                tracing::error!("hub script cache at {cache_path} is unparseable, refetching: {e}")
            })
            .ok(),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::error!("hub script cache at {cache_path} is unreadable, refetching: {e}");
            }
            None
        }
    };
    if let Some(script) = cached {
        tracing::info!("read hub script {version} from cache");
        return Ok(script);
    }

    let script = fetch_hub_script(version, http_client, db).await?;
    if let Err(e) = crate::worker::write_file(
        &HUB_CACHE_DIR,
        &version.to_string(),
        &serde_json::to_string(&script).map_err(to_anyhow)?,
    ) {
        tracing::error!("failed to write hub script {version} to cache: {e}");
    } else {
        tracing::info!("wrote hub script {version} to cache");
    }
    Ok(script)
}

async fn fetch_hub_script(
    id: i32,
    http_client: &reqwest::Client,
    db: Option<&DB>,
) -> crate::error::Result<HubScript> {
    let hub_base_url = (**HUB_BASE_URL.load()).clone();

    // The body is read inside the retry: the hub can send its headers and then stall.
    (|| async {
        let response = http_get_from_hub(
            http_client,
            &format!("{hub_base_url}/raw2/{id}/script"),
            true,
            None,
            db,
        )
        .await
        .and_then(|r| r.error_for_status().map_err(|e| to_anyhow(e).into()));

        let response = match response {
            Ok(response) => response,
            Err(e) => {
                if hub_base_url != DEFAULT_HUB_BASE_URL && id < PRIVATE_HUB_MIN_VERSION {
                    // TODO: should only fallback to default hub if status is 404 (hub returns 500 currently)
                    tracing::info!("Not found on private hub, fallback to default hub for {id}");
                    http_get_from_hub(
                        http_client,
                        &format!("{DEFAULT_HUB_BASE_URL}/raw2/{id}/script"),
                        true,
                        None,
                        db,
                    )
                    .await?
                    .error_for_status()
                    .map_err(to_anyhow)?
                } else {
                    return Err(e);
                }
            }
        };

        response
            .json::<HubScript>()
            .await
            .context(format!("Decoding hub response for script {id}"))
            .map_err(crate::error::Error::from)
    })
    .retry(
        ConstantBuilder::default()
            .with_delay(std::time::Duration::from_secs(5))
            .with_max_times(2)
            .build(),
    )
    .notify(|err, dur| {
        tracing::warn!("Could not get hub script {id}, retrying in {dur:#?}, err: {err:#?}");
    })
    .sleep(tokio::time::sleep)
    .await
}

pub async fn fetch_script_for_update<'a>(
    path: &str,
    w_id: &str,
    e: impl sqlx::Executor<'a, Database = sqlx::Postgres>,
) -> crate::error::Result<Option<Script<ScriptRunnableSettingsHandle>>> {
    sqlx::query_as::<_, Script<ScriptRunnableSettingsHandle>>(
        &format!(
            "SELECT {} FROM script WHERE path = $1 AND workspace_id = $2 AND archived = false ORDER BY created_at DESC LIMIT 1 FOR UPDATE",
            SCRIPT_COLUMNS,
        ),
    )
    .bind(path)
    .bind(w_id)
    .fetch_optional(e)
    .await
    .map_err(crate::error::Error::from)
}

/// Deploys the outcome of a relative-import relock as a new version of `head`, the path's live
/// version that the caller holds `FOR UPDATE`, and archives `head`. A `lock` of `None` records
/// a failed generation: the version carries `lock_error_logs` instead and runs keep resolving
/// to the last version that has a lock. A `modules` of `None` keeps the head's module locks.
///
/// Writes whatever `head` names and checks nothing: callers are responsible for having
/// established access to its workspace and path, as a dependency job's push already has.
///
/// `created_at` is stamped when the insert runs, not at transaction start. The row lock on
/// `head` is what orders one relock after another, and with `now()` a transaction that began
/// first but locked second commits a live child older than its archived parent, which every
/// "latest version" read then mis-orders.
pub async fn deploy_relocked_version(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    head: Script<ScriptRunnableSettingsHandle>,
    deployment_message: Option<String>,
    lock: Option<&str>,
    modules: Option<&std::collections::HashMap<String, ScriptModule>>,
    lock_error_logs: Option<&str>,
) -> crate::error::Result<i64> {
    let s = head;
    let w_id = s.workspace_id.as_str();

    let rs =
        runnable_settings::from_handle(s.runnable_settings.runnable_settings_handle, &mut **tx)
            .await?;
    let (debouncing_settings, concurrency_settings) =
        runnable_settings::prefetch_cached_tx(&rs, &mut *tx).await?;

    // What the row stores is what the hash covers: the new module locks when there are any.
    let modules = modules.cloned().or(s.modules);
    let modules_json = modules.as_ref().map(serde_json::to_value).transpose()?;

    let ns = NewScript {
        path: s.path.clone(),
        parent_hash: Some(s.hash),
        summary: s.summary,
        description: s.description,
        content: s.content,
        schema: s.schema,
        is_template: s.is_template,
        lock: lock.map(str::to_string),
        language: s.language,
        kind: Some(s.kind),
        tag: s.tag,
        envs: s.envs,
        concurrency_settings: concurrency_settings.maybe_fallback(
            s.runnable_settings.concurrency_key,
            s.runnable_settings.concurrent_limit,
            s.runnable_settings.concurrency_time_window_s,
        ),
        debouncing_settings: debouncing_settings.maybe_fallback(
            s.runnable_settings.debounce_key,
            s.runnable_settings.debounce_delay_s,
        ),
        cache_ttl: s.cache_ttl,
        cache_ignore_s3_path: s.cache_ignore_s3_path,
        dedicated_worker: s.dedicated_worker,
        ws_error_handler_muted: s.ws_error_handler_muted,
        priority: s.priority,
        timeout: s.timeout,
        delete_after_use: s.delete_after_use,
        delete_after_secs: s.delete_after_secs,
        restart_unless_cancelled: s.restart_unless_cancelled,
        deployment_message,
        visible_to_runner_only: s.visible_to_runner_only,
        auto_kind: s.auto_kind,
        codebase: s.codebase,
        has_preprocessor: s.has_preprocessor,
        on_behalf_of_email: s.on_behalf_of_email,
        on_behalf_of: s.on_behalf_of,
        preserve_on_behalf_of: None,
        assets: s.assets,
        modules,
        auto_parent: None,
        labels: s.labels,
        job_token_scopes: Some(s.job_token_scopes.clone()),
        skip_draft_deletion: None,
    };

    let new_hash = hash_script(&ns);

    tracing::debug!(
        "deploying relocked version of script at path {} from '{}' to '{}'",
        s.path,
        *s.hash,
        new_hash
    );

    sqlx::query!("
    INSERT INTO script
    (workspace_id, hash, path, parent_hashes, summary, description, content, \
    created_by, schema, is_template, extra_perms, lock, language, kind, tag, \
    envs, concurrent_limit, concurrency_time_window_s, cache_ttl, cache_ignore_s3_path, \
    dedicated_worker, ws_error_handler_muted, priority, restart_unless_cancelled, \
    delete_after_use, delete_after_secs, timeout, concurrency_key, visible_to_runner_only, auto_kind, \
    codebase, has_preprocessor, on_behalf_of, on_behalf_of_email, schema_validation, assets, debounce_key, debounce_delay_s, runnable_settings_handle, modules, labels, \
    job_token_scopes, lock_error_logs, created_at)

    SELECT  workspace_id, $1, path, array_prepend($2::bigint, COALESCE(parent_hashes, '{}'::bigint[])), summary, description, \
            content, created_by, schema, is_template, extra_perms, $4::text, language, kind, tag, \
            envs, concurrent_limit, concurrency_time_window_s, cache_ttl, cache_ignore_s3_path, \
            dedicated_worker, ws_error_handler_muted, priority, restart_unless_cancelled, \
            delete_after_use, delete_after_secs, timeout, concurrency_key, visible_to_runner_only, auto_kind, \
            codebase, has_preprocessor, on_behalf_of, on_behalf_of_email, schema_validation, assets, debounce_key, debounce_delay_s, runnable_settings_handle, COALESCE($5::jsonb, modules), labels, \
            job_token_scopes, $6::text, clock_timestamp()

    FROM script WHERE hash = $2 AND workspace_id = $3;
            ", new_hash, s.hash.0, w_id, lock, modules_json, lock_error_logs).execute(&mut **tx).await?;

    // Archive base.
    sqlx::query!(
        "UPDATE script SET archived = true WHERE hash = $1 AND workspace_id = $2",
        *s.hash,
        w_id
    )
    .execute(&mut **tx)
    .await?;

    Ok(new_hash)
}

/// The file extensions a companion module of `lang` may take: that language's source files.
fn module_source_extensions(lang: ScriptLang) -> &'static [&'static str] {
    match lang {
        ScriptLang::Bun | ScriptLang::Bunnative | ScriptLang::Deno | ScriptLang::Nativets => {
            &["ts"]
        }
        ScriptLang::Python3 => &["py"],
        ScriptLang::Go => &["go"],
        ScriptLang::Bash => &["sh"],
        ScriptLang::Powershell => &["ps1"],
        ScriptLang::Postgresql
        | ScriptLang::Mysql
        | ScriptLang::Bigquery
        | ScriptLang::Snowflake
        | ScriptLang::Mssql
        | ScriptLang::OracleDB
        | ScriptLang::DuckDb => &["sql"],
        ScriptLang::Graphql => &["gql"],
        ScriptLang::Php => &["php"],
        ScriptLang::Rust => &["rs"],
        ScriptLang::Ansible => &["yml", "yaml"],
        ScriptLang::CSharp => &["cs"],
        ScriptLang::Nu => &["nu"],
        ScriptLang::Java => &["java"],
        ScriptLang::Ruby => &["rb"],
        ScriptLang::Rlang => &["r"],
        ScriptLang::Dbt => &[],
    }
}

/// Source-file names a toolchain still treats as its own build input.
const MODULE_RESERVED_NAMES: [&str; 1] = ["build.rs"];

/// Whether `path` may name a companion module of a `main_lang` script: a source file of that
/// language or of the module's own, never a dotfile or dot directory. The job dir also holds
/// the files package managers and bundlers read their configuration from (`bunfig.toml`,
/// `.npmrc`, `package.json`, ...), so a module name must not be one of them.
///
/// A dbt script's modules are its project, whose files dbt itself reads, so any name is
/// accepted there.
pub fn check_module_path(
    main_lang: Option<ScriptLang>,
    path: &str,
    module_lang: ScriptLang,
) -> std::result::Result<(), String> {
    if main_lang == Some(ScriptLang::Dbt) {
        return Ok(());
    }
    let segments = path.split('/').filter(|s| !s.is_empty() && *s != ".");
    if segments.clone().any(|s| s.starts_with('.')) {
        return Err(format!(
            "module file `{path}` is not allowed: names starting with `.` are reserved"
        ));
    }
    let Some(name) = segments.last() else {
        return Err("module file name cannot be empty".to_string());
    };
    if MODULE_RESERVED_NAMES
        .iter()
        .any(|r| r.eq_ignore_ascii_case(name))
    {
        return Err(format!(
            "module file `{path}` is not allowed: reserved name"
        ));
    }
    let ext = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase());
    let allowed = main_lang
        .into_iter()
        .chain(std::iter::once(module_lang))
        .filter(|l| *l != ScriptLang::Dbt)
        .flat_map(|l| module_source_extensions(l).iter().copied())
        .collect::<Vec<_>>();
    if ext.as_deref().is_some_and(|e| allowed.contains(&e)) {
        Ok(())
    } else {
        Err(format!(
            "module file `{path}` is not allowed: expected a source file ending in {}",
            allowed.iter().unique().map(|e| format!(".{e}")).join(", ")
        ))
    }
}

/// [`check_module_path`] for every module of a `main_lang` script.
pub fn check_module_paths(
    main_lang: Option<ScriptLang>,
    modules: &std::collections::HashMap<String, ScriptModule>,
) -> crate::error::Result<()> {
    for (path, module) in modules {
        check_module_path(main_lang, path, module.language)
            .map_err(crate::error::Error::BadRequest)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_names_are_source_files_of_the_script_language() {
        let bun = Some(ScriptLang::Bun);
        let ok = |main, p: &str, l| check_module_path(main, p, l).is_ok();
        assert!(ok(bun, "helper.ts", ScriptLang::Bun));
        assert!(ok(bun, "lib/util.ts", ScriptLang::Bun));
        assert!(ok(bun, "./lib/util.TS", ScriptLang::Bun));
        // A module declared in another language keeps that language's extension.
        assert!(ok(bun, "queries/q.sql", ScriptLang::Postgresql));
        assert!(ok(
            Some(ScriptLang::Python3),
            "pkg/mod.py",
            ScriptLang::Python3
        ));
        assert!(ok(Some(ScriptLang::Go), "go/inner/x.go", ScriptLang::Go));

        for name in [
            "bunfig.toml",
            ".npmrc",
            "package.json",
            "tsconfig.json",
            "deno.json",
            "ansible.cfg",
            "Cargo.toml",
            "go.mod",
            "Directory.Build.props",
            "pyproject.toml",
            "Gemfile",
            ".Rprofile",
            "lib/.hidden.ts",
            ".config/x.ts",
            "helper",
        ] {
            assert!(!ok(bun, name, ScriptLang::Bun), "{name}");
            assert!(!ok(bun, name, ScriptLang::Dbt), "{name}");
        }
        assert!(!ok(Some(ScriptLang::Rust), "build.rs", ScriptLang::Rust));

        // A dbt project carries its own files, configuration included.
        let dbt = Some(ScriptLang::Dbt);
        assert!(ok(dbt, "dbt_project.yml", ScriptLang::Dbt));
        assert!(ok(dbt, ".gitignore", ScriptLang::Dbt));
    }

    #[test]
    fn hub_script_id_is_the_first_segment_only() {
        let id = |p: &str| parse_hub_id(p, "hub/").ok();
        assert_eq!(id("hub/28102/windmill/git_sync"), Some(28102));
        assert_eq!(id("hub/28102/../19862/x"), Some(28102));
        assert_eq!(id("hub/../19862/x"), None);
        assert_eq!(id("hub/flows/76"), None);
    }

    #[test]
    fn r_workspace_lock_takes_no_inline_content() {
        let code = "# renv_lock: legacy\n# pin: glue@1.6.0\n#r: 3.6\nlibrary(glue)\n";
        let refs = extract_workspace_dependencies_annotated_refs(&ScriptLang::Rlang, code, "f/x/y")
            .unwrap();
        assert_eq!(refs.external, vec!["legacy".to_owned()]);
        assert!(refs.inline.is_none());
    }
}
