//! Routes that reach the same data or the same write share a guard, and each class below lists the
//! routers it covers. Every route of a class either applies the guard in its handler, reaches it
//! through the helpers named in `via`, or is listed in `exempt` with the reason it needs none. A
//! route added to one of these routers fails here until it is one of the three.
//!
//! The routers are read from source, so a route is found whether or not `openapi.yaml` has it.

use std::collections::{BTreeMap, BTreeSet};

struct Class {
    name: &'static str,
    files: &'static [&'static str],
    /// Where handlers and helpers may be defined besides `files`.
    helper_files: &'static [&'static str],
    reads: bool,
    guards: &'static [&'static str],
    via: &'static [(&'static str, &'static [&'static str])],
    exempt: &'static [(&'static str, &'static str)],
}

const DEPLOY_RULES: Class = Class {
    name: "deploy rules",
    files: &[
        "windmill-api-scripts/src/scripts.rs",
        "windmill-api-flows/src/flows.rs",
        "windmill-api/src/apps.rs",
        "windmill-api-schedule/src/lib.rs",
        "windmill-trigger/src/handler.rs",
        "windmill-trigger-http/src/handler.rs",
        "windmill-native-triggers/src/handler.rs",
        "windmill-store/src/resources.rs",
        "windmill-store/src/variables.rs",
        "windmill-api-groups/src/folders.rs",
    ],
    helper_files: &[],
    reads: false,
    guards: &[
        "check_deploy_rules",
        "require_deploy_allowed",
        "require_deploy_of_kind_allowed",
        "check_runtime_write_deploy_rules",
    ],
    via: &[
        (
            "create_script",
            &["deploy_script", "create_script_internal"],
        ),
        (
            "update_script",
            &["deploy_script", "create_script_internal"],
        ),
        ("create_snapshot_script", &["create_script_internal"]),
        ("create_variable", &["create_variable_with_account"]),
    ],
    exempt: &[
        (
            "approve_app_run",
            "records the caller's own approval of a deployed version, deploys nothing",
        ),
        (
            "toggle_workspace_error_handler",
            "mutes the error handler for one item, like turning a schedule off",
        ),
        (
            "update_script_history",
            "edits the deployment message of a deployed version",
        ),
        (
            "update_flow_history",
            "edits the deployment message of a deployed version",
        ),
        (
            "update_app_history",
            "edits the deployment message of a deployed version",
        ),
        (
            "store_raw_script_temp",
            "stores preview content, deploys nothing",
        ),
        ("diff_raw_scripts_with_deployed", "read only"),
        ("get_ci_test_results_batch", "read only"),
        ("trigger_ci_tests_batch", "runs tests of deployed items"),
        ("check_schema_contracts", "read only"),
        ("mint_preview_sdk_token", "token for the editor's preview"),
        ("sign_s3_objects", "runtime of a deployed app"),
        ("execute_component", "runtime of a deployed app"),
        ("upload_s3_file_from_app", "runtime of a deployed app"),
        ("delete_s3_file_from_app", "runtime of a deployed app"),
        (
            "set_default_error_handler",
            "instance setting, superadmin only",
        ),
        ("do_catchup", "runs the missed ticks of a deployed schedule"),
        ("preview_schedule", "read only"),
        ("test_connection", "connection test"),
        ("exists_route", "read only"),
        (
            "clear_resource_history",
            "drops past versions, the deployed value is unchanged",
        ),
        ("pick_hub_resource_type", "records a Hub pick count"),
        ("encrypt_value", "stores nothing"),
        ("add_owner", "changes who administers the folder"),
        ("remove_owner", "changes who administers the folder"),
    ],
};

const JOB_READS: Class = Class {
    name: "job reads",
    files: &[
        "windmill-api/src/jobs.rs",
        "windmill-api-inputs/src/lib.rs",
        "windmill-api/src/concurrency_groups.rs",
        "windmill-api-jobs/src/concurrency_groups.rs",
        "windmill-api-jobs/src/job_metrics.rs",
        "windmill-api-jobs/src/jobs_export.rs",
    ],
    helper_files: &["windmill-api/src/jobs_recent_runs.rs"],
    reads: true,
    guards: &[
        "require_job_read_access",
        "require_opt_authed_job_read_access",
        "require_job_update_read_access",
        "authorize_flow_tree_read",
        "confine_list_to_read_scope",
        "job_list_read_scope_clause",
        "readable_jobs",
    ],
    via: &[
        ("get_dbt_run_graph", &["dbt_pinned_run"]),
        ("get_dbt_run_column_lineage", &["dbt_pinned_run"]),
        ("get_flow_all_logs", &["collect_flow_log_entries"]),
        ("get_flow_all_logs_structured", &["collect_flow_log_entries"]),
        ("get_concurrency_key", &["require_concurrency_key_read"]),
        ("get_concurrency_key_status", &["require_concurrency_key_read"]),
    ],
    exempt: &[
        (
            "list_recent_runs",
            "tag-filtered in its query; refused to path-scoped job reads by the route layer",
        ),
        (
            "run_wait_result_job_by_path_get",
            "starts a run and returns that run's result",
        ),
        (
            "run_wait_result_flow_by_path_get",
            "starts a run and returns that run's result",
        ),
        (
            "run_wait_result_flow_by_version_get",
            "starts a run and returns that run's result",
        ),
        ("stream_flow_by_path", "starts a run and streams that run"),
        (
            "stream_flow_by_version",
            "starts a run and streams that run",
        ),
        ("stream_script_by_path", "starts a run and streams that run"),
        ("stream_script_by_hash", "starts a run and streams that run"),
        (
            "get_dynamic_select_approval",
            "no job: a runnable's code, read under its row policies and the run path scope",
        ),
        ("get_oldest_job", "a timestamp"),
        ("count_queue_jobs", "a count"),
        ("count_completed_jobs", "a count"),
        ("count_completed_jobs_detail", "counts"),
        ("count_by_tag", "counts, superadmin only"),
        ("get_queue_position", "a position"),
        ("get_scheduled_for", "a timestamp"),
        ("get_db_clock", "the database clock"),
        (
            "list_asset_dispatch_edges",
            "dispatch edges under the caller's row policies",
        ),
        ("list_filtered_job_uuids", "ids, admin only"),
        ("list_filtered_uuids", "ids, admin only"),
        ("export_queued_jobs", "admin only"),
        ("export_completed_jobs", "admin only"),
        (
            "create_job_signature",
            "signs a resume of the caller's own run lineage",
        ),
        (
            "get_resume_urls",
            "signs a resume of the caller's own run lineage",
        ),
        (
            "get_wac_approval_urls",
            "signs a resume of the caller's own run lineage",
        ),
        ("worker_is_draining", "a flag about the caller's own job"),
        ("resume_suspended_job", "authorized by the resume signature"),
        ("cancel_suspended_job", "authorized by the resume signature"),
        ("get_root_job", "lineage id only"),
        ("list_saved_inputs", "saved inputs, not runs"),
        ("list_concurrency_groups", "group keys and counts"),
        (
            "get_concurrent_intervals",
            "job ids and timings under the caller's row policies",
        ),
        ("get_job_progress", "a progress number"),
    ],
};

const ITEM_READS: Class = Class {
    name: "item reads",
    files: &[
        "windmill-api-scripts/src/scripts.rs",
        "windmill-api/src/scripts.rs",
        "windmill-api-flows/src/flows.rs",
        "windmill-api/src/flows.rs",
        "windmill-api/src/apps.rs",
        "windmill-api-schedule/src/lib.rs",
        "windmill-trigger/src/handler.rs",
        "windmill-native-triggers/src/handler.rs",
        "windmill-store/src/resources.rs",
        "windmill-store/src/variables.rs",
        "windmill-api-groups/src/folders.rs",
        "windmill-api-groups/src/groups.rs",
        "windmill-api/src/drafts.rs",
    ],
    helper_files: &["windmill-api/src/app_icon.rs"],
    reads: true,
    guards: &[
        "check_scopes",
        "build_scope_path_predicate",
        "build_scope_path_filter",
    ],
    via: &[
        ("raw_script_by_path", &["raw_script_by_path_internal"]),
        (
            "raw_script_by_path_unpinned",
            &["raw_script_by_path_internal"],
        ),
        (
            "get_tokened_raw_script_by_path",
            &["raw_script_by_path", "raw_script_by_path_internal"],
        ),
    ],
    exempt: &[
        ("get_top_hub_scripts", "Hub content"),
        ("get_hub_script_by_path", "Hub content"),
        ("get_full_hub_script_by_path", "Hub content"),
        ("pick_hub_script_by_path", "Hub content"),
        ("list_hub_flows", "Hub content"),
        ("get_hub_flow_by_id", "Hub content"),
        ("list_hub_apps", "Hub content"),
        ("get_hub_app_by_id", "Hub content"),
        ("get_hub_raw_app_by_id", "Hub content"),
        ("list_hub_resource_type_info", "Hub content"),
        (
            "get_empty_ts_script_by_path",
            "a template, no stored content",
        ),
        (
            "get_raw_app_data",
            "keyed by version id, served under the app's policy",
        ),
        ("custom_path_exists", "a custom URL, not an item path"),
        (
            "app_download_s3_parquet_file_as_csv",
            "an object key, checked against the app's policy",
        ),
        (
            "app_load_file_metadata",
            "an object key, checked against the app's policy",
        ),
        (
            "app_load_file_preview",
            "an object key, checked against the app's policy",
        ),
        (
            "app_load_table_count",
            "an object key, checked against the app's policy",
        ),
        (
            "app_load_parquet_preview",
            "an object key, checked against the app's policy",
        ),
        (
            "app_load_csv_preview",
            "an object key, checked against the app's policy",
        ),
        ("get_guest_entry", "authorized by the app's secret"),
        ("get_app_embed_token", "authorized by the app's secret"),
        ("get_public_resource", "public resource types only"),
        ("list_catchup", "a schedule's missed ticks"),
        (
            "list_resource_types",
            "resource types are named, not pathed",
        ),
        (
            "list_resource_types_names",
            "resource types are named, not pathed",
        ),
        ("get_resource_type", "resource types are named, not pathed"),
        (
            "exists_resource_type",
            "resource types are named, not pathed",
        ),
        (
            "file_resource_ext_to_resource_type",
            "resource types are named, not pathed",
        ),
        ("custom_component", "resource types are named, not pathed"),
        ("list_external_secret_prefixes", "instance configuration"),
        ("is_owner_api", "about the caller"),
        ("is_owner", "about the caller"),
        ("list_groups", "group names, not path-filtered"),
        ("list_group_names", "group names, not path-filtered"),
        ("list_igroups", "instance groups"),
        ("list_igroups_with_workspaces", "instance groups"),
        ("get_igroup", "instance groups"),
        ("export_igroups", "instance groups"),
    ],
};

/// The jobs router's own gate (`gate_role_runs`) covers every path it says starts a run; any other
/// run path checks the role in its handler.
const RUNS: Class = Class {
    name: "runs",
    files: &["windmill-api/src/jobs.rs"],
    helper_files: &[],
    reads: false,
    guards: &["check_role_can_run", "check_role_can_code", "caps.run", "role_can_code", "check_operator_can_build"],
    via: &[
        ("run_dependencies_job", &["push_dependencies_job"]),
        ("run_dependencies_job_async", &["push_dependencies_job"]),
        ("run_flow_dependencies_job", &["push_flow_dependencies_job"]),
        ("run_flow_dependencies_job_async", &["push_flow_dependencies_job"]),
    ],
    exempt: &[
        (
            "run_preview_script",
            "checks the role after the in-job data table exemption",
        ),
        (
            "run_inline_preview_script",
            "checks the role after the in-job data table exemption",
        ),
        (
            "run_wait_result_preview_script",
            "checks the role after the in-job data table exemption",
        ),
        ("run_workflow_as_code", "a step of a run already started"),
    ],
};

fn source(file: &str) -> String {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    std::fs::read_to_string(root.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"))
}

/// `(path, method, handler)` of every `.route(...)` in `src`.
fn routes(src: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for (start, _) in src.match_indices(".route(") {
        let bytes = src.as_bytes();
        let (mut depth, mut end) = (1, start + ".route(".len());
        while depth > 0 && end < bytes.len() {
            match bytes[end] {
                b'(' => depth += 1,
                b')' => depth -= 1,
                _ => {}
            }
            end += 1;
        }
        let inner = src[start + ".route(".len()..end - 1].trim_start();
        let Some(rest) = inner.strip_prefix('"') else {
            continue;
        };
        let Some(close) = rest.find('"') else {
            continue;
        };
        let path = &rest[..close];
        for method in ["get", "post", "put", "patch", "delete"] {
            let needle = format!("{method}(");
            for (at, _) in inner.match_indices(&needle) {
                let before = inner[..at].chars().last();
                if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                    continue;
                }
                let ident: String = inner[at + needle.len()..]
                    .trim_start()
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == ':')
                    .collect();
                if let Some(handler) = ident.split("::").filter(|s| !s.is_empty()).last() {
                    out.push((path.to_string(), method.to_string(), handler.to_string()));
                }
            }
        }
    }
    out
}

/// The bodies of every `fn name` in `src`, every cfg variant included.
fn bodies<'a>(src: &'a str, name: &str) -> Vec<&'a str> {
    let needle = format!("fn {name}");
    let bytes = src.as_bytes();
    let mut out = Vec::new();
    for (at, _) in src.match_indices(&needle) {
        let after = at + needle.len();
        if !matches!(bytes.get(after), Some(b'(' | b'<')) {
            continue;
        }
        let Some(open) = src[after..].find('(').map(|i| after + i) else {
            continue;
        };
        let (mut depth, mut i) = (1, open + 1);
        while depth > 0 {
            match bytes[i] {
                b'(' => depth += 1,
                b')' => depth -= 1,
                _ => {}
            }
            i += 1;
        }
        let Some(body_open) = src[i..].find('{').map(|j| i + j) else {
            continue;
        };
        let (mut depth, mut j) = (1, body_open + 1);
        while depth > 0 && j < bytes.len() {
            match bytes[j] {
                b'{' => depth += 1,
                b'}' => depth -= 1,
                _ => {}
            }
            j += 1;
        }
        out.push(&src[body_open..j]);
    }
    out
}

fn check(class: &Class, admit: impl Fn(&str) -> bool) {
    let all: String = class
        .files
        .iter()
        .chain(class.helper_files)
        .map(|f| source(f))
        .collect::<Vec<_>>()
        .join("\n");
    let via: BTreeMap<_, _> = class.via.iter().copied().collect();
    let exempt: BTreeMap<_, _> = class.exempt.iter().copied().collect();
    let guarded = |body: &str| class.guards.iter().any(|g| body.contains(g));
    let mut seen = BTreeSet::new();
    let mut failures = Vec::new();
    for file in class.files {
        for (path, method, handler) in routes(&source(file)) {
            if (method == "get") != class.reads || !admit(&path) {
                continue;
            }
            seen.insert(handler.clone());
            if exempt.contains_key(handler.as_str()) {
                continue;
            }
            let ok = match via.get(handler.as_str()) {
                Some(chain) => {
                    let mut caller = handler.as_str();
                    chain.iter().all(|callee| {
                        let calls = bodies(&all, caller).iter().any(|b| b.contains(callee));
                        caller = callee;
                        calls
                    }) && bodies(&all, caller).iter().any(|b| guarded(b))
                }
                None => bodies(&all, &handler).iter().any(|b| guarded(b)),
            };
            if !ok {
                failures.push(format!("{file}: {method} {path} -> {handler}"));
            }
        }
    }
    for name in class
        .via
        .iter()
        .map(|(n, _)| n)
        .chain(class.exempt.iter().map(|(n, _)| n))
    {
        if !seen.contains(*name) {
            failures.push(format!(
                "`{name}` is listed but no route of the class reaches it"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} routes without their guard ({}), or listed for nothing. Apply the guard, or list the \
         handler in `via` or `exempt` with the reason:\n{}",
        class.name,
        class.guards.join(", "),
        failures.join("\n")
    );
}

#[test]
fn every_deploy_route_checks_the_deploy_rules() {
    check(&DEPLOY_RULES, |_| true);
}

#[test]
fn every_job_read_route_applies_the_job_read_gate() {
    check(&JOB_READS, |_| true);
}

#[test]
fn every_item_read_route_applies_token_path_scopes() {
    check(&ITEM_READS, |_| true);
}

#[test]
fn every_run_route_checks_the_role() {
    check(&RUNS, |path| {
        let mut segments = path.trim_start_matches('/').split('/');
        let first = segments.next().unwrap_or_default();
        let starts = matches!(
            first,
            "run"
                | "run_inline"
                | "run_wait_result"
                | "run_and_stream"
                | "restart"
                | "add_batch_jobs"
        );
        starts && !crate::starts_run(path)
    });
}

/// Where each module mounted without a workspace in `windmill-api/src/lib.rs` defines its
/// services and handlers. A file that is absent (an enterprise file in a build without them) is
/// skipped.
const GLOBAL_MODULES: &[(&str, &[&str])] = &[
    ("ai", &["windmill-api/src/ai.rs"]),
    ("apps", &["windmill-api/src/apps.rs"]),
    (
        "apps_oss",
        &[
            "windmill-api/src/apps_oss.rs",
            "windmill-api/src/apps_ee.rs",
        ],
    ),
    (
        "concurrency_groups",
        &[
            "windmill-api/src/concurrency_groups.rs",
            "windmill-api-jobs/src/concurrency_groups.rs",
        ],
    ),
    ("db_health", &["windmill-api/src/db_health.rs"]),
    ("docs", &["windmill-api/src/docs/mod.rs"]),
    ("embeddings", &["windmill-api-embeddings/src/lib.rs"]),
    ("flows", &["windmill-api-flows/src/flows.rs"]),
    (
        "git_sync_oss",
        &[
            "windmill-api/src/git_sync_oss.rs",
            "windmill-api/src/git_sync_ee.rs",
        ],
    ),
    ("groups", &["windmill-api-groups/src/groups.rs"]),
    ("health", &["windmill-api/src/health.rs"]),
    (
        "indexer_oss",
        &[
            "windmill-api/src/indexer_oss.rs",
            "windmill-api/src/indexer_ee.rs",
        ],
    ),
    ("integration", &["windmill-api/src/integration.rs"]),
    ("jobs", &["windmill-api/src/jobs.rs"]),
    (
        "mcp_oauth_oss",
        &[
            "windmill-api/src/mcp_oauth_oss.rs",
            "windmill-api/src/mcp_oauth_ee.rs",
        ],
    ),
    (
        "oauth2_oss",
        &[
            "windmill-api/src/oauth2_oss.rs",
            "windmill-api/src/oauth2_ee.rs",
        ],
    ),
    (
        "oauth_server",
        &[
            "windmill-api/src/mcp/oauth_server.rs",
            "windmill-api/src/mcp/role_access.rs",
        ],
    ),
    (
        "oidc_oss",
        &[
            "windmill-api/src/oidc_oss.rs",
            "windmill-api/src/oidc_ee.rs",
        ],
    ),
    (
        "saml_oss",
        &[
            "windmill-api/src/saml_oss.rs",
            "windmill-api/src/saml_ee.rs",
        ],
    ),
    (
        "scim_oss",
        &[
            "windmill-api/src/scim_oss.rs",
            "windmill-api/src/scim_ee.rs",
        ],
    ),
    ("scripts", &["windmill-api-scripts/src/scripts.rs"]),
    ("service_logs", &["windmill-api/src/service_logs.rs"]),
    (
        "teams_oss",
        &[
            "windmill-api/src/teams_oss.rs",
            "windmill-api/src/teams_ee.rs",
        ],
    ),
    (
        "token",
        &[
            "windmill-api/src/token.rs",
            "windmill-api/src/admin_reliance.rs",
        ],
    ),
    (
        "users",
        &[
            "windmill-api/src/users.rs",
            "windmill-api-users/src/users.rs",
            "windmill-api/src/offboarding.rs",
            "windmill-api/src/users_oss.rs",
            "windmill-api/src/users_ee.rs",
        ],
    ),
    (
        "windmill_api_agent_workers",
        &[
            "windmill-api-agent-workers/src/lib.rs",
            "windmill-api-agent-workers/src/ee.rs",
        ],
    ),
    ("windmill_api_configs", &["windmill-api-configs/src/lib.rs"]),
    ("windmill_api_debug", &["windmill-api-debug/src/lib.rs"]),
    (
        "windmill_api_schedule",
        &["windmill-api-schedule/src/lib.rs"],
    ),
    (
        "windmill_api_settings",
        &["windmill-api-settings/src/lib.rs"],
    ),
    ("windmill_api_workers", &["windmill-api-workers/src/lib.rs"]),
    (
        "workspaces",
        &[
            "windmill-api-workspaces/src/workspaces.rs",
            "windmill-api-workspaces/src/workspaces_extra.rs",
        ],
    ),
    // The routers `lib.rs` builds into locals before mounting them.
    ("mcp_list_tools_service", &["windmill-api/src/mcp/core.rs"]),
    ("mcp_toolset_service", &["windmill-api/src/mcp/core.rs"]),
];

/// Reads of the caller's admin claim. On a route with no workspace the claim speaks for no
/// workspace, and instance rights come from the account (`is_instance_admin`).
const ADMIN_CLAIM_READS: &[&str] = &["authed.is_admin", "auth.is_admin"];

/// Handlers that read the claim without deciding anything on it.
const ADMIN_CLAIM_REPORTS: &[(&str, &str)] = &[(
    "introspect_token",
    "describes the presented token, resolving it in the workspace the query names",
)];

fn source_if_present(file: &str) -> Option<String> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    std::fs::read_to_string(root.join(file)).ok()
}

/// `(prefix, service)` of every router mounted outside `/w/{workspace}` in the API router.
fn global_mounts() -> Vec<(String, String)> {
    let src = source("windmill-api/src/lib.rs");
    let start = src
        .find(".nest(\"/workspaces\", workspaces::global_service())")
        .expect("the first global mount");
    let end = start
        + src[start..]
            .find("\"/openapi.json\"")
            .expect("the last global route");
    let section = &src[start..end];
    let bytes = section.as_bytes();
    let mut out = Vec::new();
    let mut workspaced_until = 0;
    for (at, _) in section.match_indices(".nest(") {
        if at < workspaced_until {
            continue;
        }
        let (mut depth, mut close) = (1, at + ".nest(".len());
        while depth > 0 && close < bytes.len() {
            match bytes[close] {
                b'(' => depth += 1,
                b')' => depth -= 1,
                _ => {}
            }
            close += 1;
        }
        let inner = section[at + ".nest(".len()..close - 1].trim_start();
        let Some(prefix) = inner.strip_prefix('"').and_then(|r| r.split('"').next()) else {
            continue;
        };
        if prefix.contains("/w/") {
            workspaced_until = close;
            continue;
        }
        let mut seen = BTreeSet::new();
        for (i, _) in inner.match_indices("service") {
            let tail = &inner[i + "service".len()..];
            let ident_end = tail
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(tail.len());
            let path_start = inner[..i]
                .rfind(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':'))
                .map_or(0, |p| p + 1);
            let path = &inner[path_start..i + "service".len() + ident_end];
            if seen.insert(path.to_string()) {
                out.push((prefix.to_string(), path.to_string()));
            }
        }
    }
    out
}

#[test]
fn no_route_without_a_workspace_reads_the_admin_claim() {
    let modules: BTreeMap<_, _> = GLOBAL_MODULES.iter().copied().collect();
    let mut failures = Vec::new();
    let mut handlers_checked = 0;
    for (prefix, service) in global_mounts() {
        let mut parts: Vec<&str> = service.split("::").collect();
        let service_fn = parts.pop().unwrap_or_default();
        let module = parts.last().copied().unwrap_or(service_fn);
        let Some(files) = modules.get(module) else {
            failures.push(format!(
                "{prefix}: `{service}` is mounted without a workspace; list the files of \
                 `{module}` in GLOBAL_MODULES"
            ));
            continue;
        };
        let all = files
            .iter()
            .filter_map(|f| source_if_present(f))
            .collect::<Vec<_>>()
            .join("\n");
        if all.is_empty() {
            continue;
        }
        let service_fn = match service_fn {
            "mcp_list_tools_service" => "list_tools_service",
            "mcp_toolset_service" => "toolset_service",
            other => other,
        };
        // A service may assemble others (`.merge(inner_service())`, `.nest(..)`) by name.
        let mut pending = vec![service_fn.to_string()];
        let mut services = BTreeSet::new();
        while let Some(name) = pending.pop() {
            if !services.insert(name.clone()) {
                continue;
            }
            for body in bodies(&all, &name) {
                for (i, _) in body.match_indices("service(") {
                    let ident_start = body[..i]
                        .rfind(|c: char| !(c.is_alphanumeric() || c == '_'))
                        .map_or(0, |p| p + 1);
                    pending.push(format!("{}service", &body[ident_start..i]));
                }
            }
        }
        for name in &services {
            for body in bodies(&all, name) {
                for (path, method, handler) in routes(body) {
                    if ADMIN_CLAIM_REPORTS.iter().any(|(h, _)| *h == handler) {
                        continue;
                    }
                    for handler_body in bodies(&all, &handler) {
                        handlers_checked += 1;
                        if let Some(read) =
                            ADMIN_CLAIM_READS.iter().find(|r| handler_body.contains(*r))
                        {
                            failures.push(format!(
                                "{method} {prefix}{path} -> {handler} reads `{read}`"
                            ));
                        }
                    }
                }
            }
        }
    }
    assert!(
        handlers_checked > 100,
        "found only {handlers_checked} handlers"
    );
    let lib = source("windmill-api-auth/src/lib.rs");
    for gate in ["is_instance_admin", "require_instance_admin"] {
        for body in bodies(&lib, gate) {
            if body.contains(".is_admin") {
                failures.push(format!("`{gate}` reads the admin claim"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "Routes mounted without a workspace must decide instance rights from the account \
         (`is_instance_admin`, `require_super_admin`, `require_devops_role`), not from the \
         token's admin claim, which applies only in the workspaces the token names:\n{}",
        failures.join("\n")
    );
}
