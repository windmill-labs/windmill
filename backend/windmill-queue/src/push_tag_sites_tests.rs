//! Every call of [`crate::push`] outside tests either applies the workspace tag rule or is listed
//! here with the reason its tag needs none. A new call site fails this test until it is one of
//! the two.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

enum Site {
    /// The tag rule runs in this function, or in the one named, before the push.
    Checked(Option<&'static str>),
    /// Why no member chooses the tag this site pushes on.
    Exempt(&'static str),
}
use Site::*;

const DEFAULT_TAG: &str = "pushes no tag: the job runs on the default tag of its kind";
const OWN_TAG: &str = "re-pushes a job on its own tag, checked when that job was pushed";
const INSTANCE_TAG: &str = "the tag comes from instance configuration a superadmin writes";

const SITES: &[(&str, &str, Site)] = &[
    ("windmill-api-jobs/src/execution.rs", "run_flow", Checked(None)),
    ("windmill-api-jobs/src/execution.rs", "push_script_job_by_path_into_queue", Checked(None)),
    ("windmill-api-scripts/src/scripts.rs", "create_script_internal", Checked(None)),
    ("windmill-api-flows/src/flows.rs", "create_flow", Exempt(DEFAULT_TAG)),
    ("windmill-api-flows/src/flows.rs", "update_flow", Exempt(DEFAULT_TAG)),
    ("windmill-api-workspaces/src/workspaces.rs", "start_post_fork_script", Checked(None)),
    ("windmill-api-workspaces/src/datatable_migrations.rs", "run_datatable_migration_job", Exempt(DEFAULT_TAG)),
    ("windmill-api/src/apps.rs", "create_app_internal", Exempt(DEFAULT_TAG)),
    ("windmill-api/src/apps.rs", "update_app_internal", Exempt(DEFAULT_TAG)),
    ("windmill-api/src/apps.rs", "execute_component", Checked(None)),
    ("windmill-api/src/apps_raw_bundle.rs", "bundle_raw_app_sources", Exempt(DEFAULT_TAG)),
    ("windmill-api/src/agent_runs.rs", "run_agent_as", Exempt("pushes no tag: the flow job runs on the flow tag, and its steps and tools are checked when the flow pushes them")),
    ("windmill-api/src/ai_evals/run.rs", "push_run_flow", Exempt("pushes no tag: the flow job runs on the flow tag, and its steps are checked when the flow pushes them")),
    ("windmill-api/src/jobs.rs", "restart_flow", Checked(None)),
    ("windmill-api/src/jobs.rs", "run_workflow_as_code", Checked(None)),
    ("windmill-api/src/jobs.rs", "run_wait_result_job_by_path_get", Checked(None)),
    ("windmill-api/src/jobs.rs", "run_wait_result_script_by_path_internal", Checked(None)),
    ("windmill-api/src/jobs.rs", "run_wait_result_script_by_hash", Checked(None)),
    ("windmill-api/src/jobs.rs", "run_preview_script", Checked(None)),
    ("windmill-api/src/jobs.rs", "run_bundle_preview_script", Checked(None)),
    ("windmill-api/src/jobs.rs", "push_dependencies_job", Exempt(DEFAULT_TAG)),
    ("windmill-api/src/jobs.rs", "push_flow_dependencies_job", Exempt(DEFAULT_TAG)),
    ("windmill-api/src/jobs.rs", "push_preview_flow_job", Checked(None)),
    ("windmill-api/src/jobs.rs", "run_dynamic_select", Checked(None)),
    ("windmill-api/src/jobs.rs", "run_job_by_hash_inner", Checked(None)),
    ("windmill-api/src/teams_ee.rs", "run_workspace_function", Checked(None)),
    ("windmill-api/src/oauth2_ee.rs", "execute_slack_handler", Checked(None)),
    ("windmill-trigger/src/trigger_helpers.rs", "trigger_script_with_retry_and_error_handler", Checked(None)),
    ("windmill-dep-map/src/trigger_dependents.rs", "trigger_dependents_to_recompute_dependencies", Checked(None)),
    ("windmill-dep-map/src/ci_tests_ee.rs", "push_ci_test_job", Checked(Some("admit_ci_test_runs"))),
    ("windmill-queue/src/schedule.rs", "push_scheduled_job", Checked(None)),
    ("windmill-queue/src/asset_dispatch.rs", "push_subscriber", Checked(None)),
    ("windmill-queue/src/jobs.rs", "push_init_job", Exempt(INSTANCE_TAG)),
    ("windmill-queue/src/jobs.rs", "push_periodic_bash_job", Exempt(INSTANCE_TAG)),
    ("windmill-queue/src/jobs.rs", "restart_perpetual_run", Checked(None)),
    ("windmill-queue/src/jobs.rs", "restart_job_if_perpetual_inner", Exempt(OWN_TAG)),
    ("windmill-queue/src/jobs.rs", "maybe_enqueue_native_script_retry", Exempt(OWN_TAG)),
    ("windmill-queue/src/jobs.rs", "push_error_handler", Checked(None)),
    ("windmill-queue/src/jobs.rs", "push_variable_expiration_handler", Checked(None)),
    ("windmill-queue/src/jobs.rs", "push_success_handler", Checked(None)),
    ("windmill-queue/src/jobs_ee.rs", "handle_recovered_schedule", Checked(None)),
    ("windmill-queue/src/jobs_ee.rs", "handle_successful_schedule", Checked(None)),
    ("windmill-queue/src/freshness_watchdog_ee.rs", "push_freshness_run", Checked(None)),
    ("windmill-git-sync/src/git_sync_ee.rs", "push_git_sync_callback", Exempt(DEFAULT_TAG)),
    ("windmill-git-sync/src/git_sync_ee.rs", "handle_deployment_metadata_inner", Exempt(DEFAULT_TAG)),
    ("windmill-autoscaling/src/autoscaling_ee.rs", "run_integration", Exempt(INSTANCE_TAG)),
    ("windmill-worker/src/worker_flow.rs", "push_next_flow_job", Checked(None)),
    ("windmill-worker/src/bun_executor.rs", "handle_wac_v2_output", Checked(None)),
    ("windmill-worker/src/ai/tools.rs", "enqueue_windmill_tool", Checked(None)),
    ("windmill-worker/src/worker_lockfiles.rs", "maybe_queue_binary_prebuild", Exempt(INSTANCE_TAG)),
];

const CHECKS: &[&str] = &[
    "check_tag_available_for_workspace",
    "check_tag_available_for_push",
    "check_tag_written_as_available_for_push",
    "check_tag_reserved_for_push",
    "check_tag_reserved_for_workspace_internal",
];

fn backend_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn source_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if path.is_dir() {
            if !matches!(
                name.as_str(),
                "target" | "tests" | "benches" | "windmill-test-utils"
            ) && !name.starts_with('.')
            {
                source_files(&path, out);
            }
        } else if name.ends_with(".rs") && !name.ends_with("_tests.rs") && name != "tests.rs" {
            out.push(path);
        }
    }
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The name of the last `fn` declared before `at`.
fn enclosing_fn(src: &str, at: usize) -> Option<&str> {
    let before = &src[..at];
    let mut from = before.len();
    while let Some(i) = before[..from].rfind("fn ") {
        from = i;
        if i > 0 && is_ident(before[..i].chars().last().unwrap()) {
            continue;
        }
        let name = before[i + 3..].trim_start();
        let len = name.find(|c: char| !is_ident(c)).unwrap_or(name.len());
        if len > 0 {
            return Some(&name[..len]);
        }
    }
    None
}

/// The enclosing function of each call of the queue's `push`.
fn push_sites(src: &str) -> Vec<&str> {
    let mut out = vec![];
    for (i, _) in src.match_indices("push(") {
        let before = &src[..i];
        let qualified = ["windmill_queue::", "crate::", "jobs::"]
            .iter()
            .any(|q| before.ends_with(q));
        let prev = before.chars().last();
        if !qualified && prev.is_some_and(|c| is_ident(c) || c == '.' || c == ':') {
            continue;
        }
        let line = &before[before.rfind('\n').map_or(0, |n| n + 1)..];
        if line.trim_start().starts_with("//") || line.trim_end().ends_with("fn") {
            continue;
        }
        match enclosing_fn(src, i) {
            // a local helper named `push`, or `push` itself
            Some("push") | None => {}
            Some(f) => out.push(f),
        }
    }
    out
}

/// The text of every top-level function named `name` in `src`, to its closing brace.
fn bodies<'a>(src: &'a str, name: &str) -> Vec<&'a str> {
    let decl = format!("fn {name}");
    src.match_indices(&decl)
        .filter(|(i, _)| src[i + decl.len()..].starts_with(['(', '<']))
        .map(|(i, _)| {
            let rest = &src[i..];
            &rest[..rest.find("\n}").unwrap_or(rest.len())]
        })
        .collect()
}

#[test]
fn every_push_site_checks_the_tag_or_says_why_not() {
    let root = backend_dir();
    let mut files = vec![];
    source_files(&root, &mut files);
    let table: BTreeMap<(&str, &str), &Site> =
        SITES.iter().map(|(f, n, s)| ((*f, *n), s)).collect();
    let mut found = BTreeSet::new();
    let mut failures = vec![];
    for file in &files {
        let Ok(src) = std::fs::read_to_string(file) else {
            continue;
        };
        let rel = file
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        for f in push_sites(&src) {
            let key = table
                .keys()
                .find(|(tf, tn)| *tf == rel && *tn == f)
                .copied();
            let Some(key) = key else {
                failures.push(format!(
                    "{rel}: `{f}` pushes a job. Check its tag with `check_tag_reserved_for_push` \
                     (a tag stored with a runnable) or `check_tag_available_for_workspace` (a tag \
                     the caller chose), or list it in SITES with the reason it needs neither"
                ));
                continue;
            };
            found.insert(key);
            match table[&key] {
                Checked(by) => {
                    let by = by.unwrap_or(f);
                    if !bodies(&src, by)
                        .iter()
                        .any(|b| CHECKS.iter().any(|c| b.contains(c)))
                    {
                        failures.push(format!(
                            "{rel}: `{by}` is listed as checking the tag but does not"
                        ));
                    }
                }
                Exempt(reason) if reason.trim().is_empty() => {
                    failures.push(format!("{rel}: `{f}` is exempt without a reason"));
                }
                Exempt(_) => {}
            }
        }
    }
    for (file, name, _) in SITES {
        if root.join(file).exists() && !found.contains(&(*file, *name)) {
            failures.push(format!(
                "{file}: `{name}` no longer pushes a job; remove it from SITES"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
