//! Follow-up for git-sync jobs: once a deployment callback completes, report it to
//! the pull request (check run and managed comment), record the synced head, and
//! open the deploy pull request.

use windmill_common::{error, DB};

pub(crate) async fn on_deployment_callback_completed(
    db: &DB,
    job_id: &uuid::Uuid,
    workspace_id: &str,
    success: bool,
    result: &str,
) {
    maybe_post_git_sync_check(db, job_id, workspace_id, success, result).await;
    {
        // Detached: on success it calls the Git host, and this runs in the serial result loop.
        let (db, job_id, w_id, result) = (
            db.clone(),
            *job_id,
            workspace_id.to_string(),
            result.to_string(),
        );
        tokio::spawn(async move {
            windmill_git_sync::git_sync_oss::git_model_push_completed(
                &db, &job_id, &w_id, success, &result,
            )
            .await
        });
    }
    if success {
        maybe_reconcile_git_sync_auto_pull(db, job_id, workspace_id, true, result).await;
        maybe_record_git_sync_pushed_head(db, job_id, workspace_id, result).await;
        maybe_open_git_sync_deploy_pr(db, job_id, workspace_id, result).await;
        windmill_git_sync::post_git_pr_review_result(db, job_id, workspace_id, true, result).await;
    } else {
        maybe_reconcile_git_sync_auto_pull(db, job_id, workspace_id, false, "").await;
        windmill_git_sync::post_git_pr_review_result(db, job_id, workspace_id, false, "").await;
    }
}

/// A git-sync check run threaded through a pull job: the PR diff preview (phase 4)
/// or the live deploy status (phase 6). Both markers carry the same shape.
#[derive(serde::Deserialize)]
struct GitSyncCheck {
    /// Absent when the repository's host has no check surface (GitLab): the
    /// result then reaches the pull request through the managed comment alone.
    #[serde(default)]
    check_run_id: Option<i64>,
    /// Only markers written before the repository URL moved out of job args
    /// carry one; the resource path on the job is what is used now.
    #[serde(default)]
    repo_url: Option<String>,
    /// Host and path of the repository the check was created on, with no
    /// credential in it. The resource path is mutable, so this is what proves
    /// the resource still points where the check lives.
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    pr_number: Option<i64>,
    #[serde(default)]
    head_sha: Option<String>,
    /// Whether the PR itself modifies wmill.yaml (None = undetermined); picks
    /// the wording for a settings difference in the diff summary.
    #[serde(default)]
    wmill_yaml_changed: Option<bool>,
}

/// Parsed diff summary from a (dry-run or real) pull result. `None` when the
/// result can't be parsed into the expected shape.
fn parse_git_sync_changes(result_raw: &str) -> Option<(Vec<(String, String)>, bool)> {
    use serde::Deserialize;
    #[derive(Deserialize)]
    struct Change {
        #[serde(rename = "type")]
        change_type: String,
        path: String,
    }
    #[derive(Deserialize)]
    struct SettingsDiff {
        #[serde(rename = "hasChanges", default)]
        has_changes: bool,
    }
    #[derive(Deserialize)]
    struct SyncResponse {
        changes: Option<Vec<Change>>,
        #[serde(rename = "settingsDiffResult")]
        settings_diff_result: Option<SettingsDiff>,
    }
    let resp = serde_json::from_str::<SyncResponse>(result_raw).ok()?;
    // A result carrying neither field isn't a recognizable diff; return None so the
    // caller falls back to the unsummarized path instead of a false "in sync".
    if resp.changes.is_none() && resp.settings_diff_result.is_none() {
        return None;
    }
    let settings_changed = resp
        .settings_diff_result
        .map(|s| s.has_changes)
        .unwrap_or(false);
    Some((
        resp.changes
            .unwrap_or_default()
            .into_iter()
            .map(|c| (c.change_type, c.path))
            .collect(),
        settings_changed,
    ))
}

/// The pull script reports an unmergeable PR as a top-level `pr_check_error`
/// sentinel field. Matched as an exact field, never a substring: a successful
/// diff lists user-controlled repo paths that could embed the sentinel text.
fn parse_pr_check_error(result_raw: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(result_raw)
        .ok()
        .and_then(|v| {
            v.get("pr_check_error")
                .and_then(|e| e.as_str())
                .map(|s| s.to_string())
        })
}

/// The run page for `job_id`, or `None` when the instance has no `BASE_URL` set
/// (it defaults to empty) — a check must not carry a link that goes nowhere.
fn job_run_url(base_url: &str, job_id: &uuid::Uuid, workspace_id: &str) -> Option<String> {
    let base = base_url.trim_end_matches('/');
    (!base.is_empty()).then(|| format!("{base}/run/{job_id}?workspace={workspace_id}"))
}

/// One workspace item touched by a diff, however many of its files changed.
#[derive(Debug, PartialEq)]
struct ChangedItem {
    change: String,
    kind: String,
    path: String,
    lockfile_only: bool,
    /// What changed inside a folder item: its flow steps, app runnables, raw app
    /// backend runnables and frontend files.
    parts: std::collections::BTreeMap<&'static str, std::collections::BTreeSet<String>>,
}

/// A step or runnable file's name without its extension, language qualifier or
/// legacy `.inline_script` infix: `fetch.inline_script.ts` and `fetch.lock` are both `fetch`.
fn runnable_name(file: &str) -> String {
    if let Some((name, _)) = file.split_once(".inline_script") {
        return name.to_string();
    }
    // Inline extensions the script layout lacks (`LANGUAGE_EXTENSIONS` in the
    // CLI's path assigner).
    for ext in [".native.ts", ".frontend.js", ".playbook.yml", ".dbt.yaml"] {
        if let Some(name) = file.strip_suffix(ext).filter(|n| !n.is_empty()) {
            return name.to_string();
        }
    }
    script_stem(file)
        .or_else(|| file.rsplit_once('.').map(|(name, _)| name))
        .unwrap_or(file)
        .to_string()
}

/// A script content file's name without its extension, `None` for any other file.
/// A language qualifier (`q.pg.sql`, `s.bun.ts`) belongs to the extension, as in
/// the CLI's `inferContentTypeFromFilePath`.
fn script_stem(file: &str) -> Option<&str> {
    let (name, ext) = file.rsplit_once('.')?;
    if name.is_empty() || !SCRIPT_EXTENSIONS.contains(&ext) {
        return None;
    }
    let qualified = name.rsplit_once('.').filter(|(n, q)| {
        !n.is_empty()
            && match ext {
                "ts" => matches!(*q, "fetch" | "bun" | "deno"),
                "sql" => matches!(*q, "my" | "bq" | "odb" | "duckdb" | "sf" | "ms" | "pg"),
                _ => false,
            }
    });
    Some(qualified.map_or(name, |(n, _)| n))
}

/// The part of a folder item a file inside it belongs to, as `(label, name)`.
/// `inner` is the file's path below the item's folder.
fn folder_item_part(kind: &str, inner: &[&str]) -> Option<(&'static str, String)> {
    match (kind, inner) {
        ("flow", [file]) if !matches!(*file, "flow.yaml" | "flow.json") => {
            Some(("steps", runnable_name(file)))
        }
        ("app", [file]) if !matches!(*file, "app.yaml" | "app.json") => {
            Some(("runnables", runnable_name(file)))
        }
        ("raw app", ["backend", rest @ ..]) if !rest.is_empty() => {
            Some(("backend runnables", runnable_name(&rest.join("/"))))
        }
        ("raw app", [file]) if matches!(*file, "raw_app.yaml" | "raw_app.json") => None,
        ("raw app", _) => Some(("frontend", inner.join("/"))),
        _ => None,
    }
}

const SCRIPT_EXTENSIONS: &[&str] = &[
    "ts", "py", "go", "sh", "sql", "gql", "ps1", "js", "php", "rs", "cs", "nu", "java", "rb", "r",
];

/// Maps a file path from the CLI's sync output to `(kind, item path, part inside it)`,
/// following the CLI's repo layout (`getTypeStrFromPath`). A path it does not
/// recognize stays a file of its own, so nothing in the diff is ever hidden.
fn item_of_path(path: &str) -> (String, String, Option<(&'static str, String)>) {
    const FOLDER_SUFFIXES: &[(&str, &str)] = &[
        (".flow", "flow"),
        ("__flow", "flow"),
        (".raw_app", "raw app"),
        ("__raw_app", "raw app"),
        (".app", "app"),
        ("__app", "app"),
        ("__mod", "script"),
        ("__dbt", "script"),
        (".fileset", "resource"),
    ];
    let path = path.replace('\\', "/");
    let segments: Vec<&str> = path.split('/').collect();
    let (base, dir) = segments.split_last().expect("split yields one segment");
    for (i, seg) in dir.iter().enumerate() {
        for (suffix, kind) in FOLDER_SUFFIXES {
            if let Some(name) = seg.strip_suffix(suffix).filter(|n| !n.is_empty()) {
                let mut item = segments[..i].to_vec();
                item.push(name);
                let part = folder_item_part(kind, &segments[i + 1..]);
                return (kind.to_string(), item.join("/"), part);
            }
        }
    }
    // `migrations/datatable/<datatable>/<timestamp>_<name>.(up|down).sql`: both
    // halves are one migration (the CLI's `parseDatatableMigrationPath`).
    if let ["migrations", "datatable", datatable, file] = segments.as_slice() {
        if let Some(name) = file
            .strip_suffix(".up.sql")
            .or_else(|| file.strip_suffix(".down.sql"))
        {
            return (
                "datatable migration".into(),
                format!("{datatable}/{name}"),
                None,
            );
        }
    }
    if path.starts_with("dependencies/") {
        return ("workspace dependencies".into(), path, None);
    }
    let dir = dir.join("/");
    let join = |name: &[&str]| {
        let name = name.join(".");
        if dir.is_empty() {
            name
        } else {
            format!("{dir}/{name}")
        }
    };
    let parts: Vec<&str> = base.split('.').collect();
    let n = parts.len();
    if n >= 4 && parts[n - 3] == "resource" && parts[n - 2] == "file" {
        return ("resource".into(), join(&parts[..n - 3]), None);
    }
    if let Some(stem) = script_stem(base) {
        return ("script".into(), join(&[stem]), None);
    }
    if n >= 3 && matches!(parts[n - 1], "yaml" | "yml" | "json" | "lock") {
        let kind = match parts[n - 2] {
            "meta" if parts[n - 3] == "folder" => return ("folder".into(), dir, None),
            "script" | "playbook" => "script".into(),
            "variable" => "variable".into(),
            "resource" => "resource".into(),
            "resource-type" => "resource type".into(),
            "app" => "app".into(),
            "custom_path" => "custom path".into(),
            "schedule" => "schedule".into(),
            "user" => "user".into(),
            "group" => "group".into(),
            t if t.ends_with("_trigger") => t.replace('_', " "),
            _ => return ("file".into(), path, None),
        };
        return (kind, join(&parts[..n - 2]), None);
    }
    ("file".into(), path, None)
}

/// Collapses the per-file changes into one entry per item, in section order.
fn group_changes(changes: &[(String, String)]) -> Vec<ChangedItem> {
    let mut items = std::collections::BTreeMap::new();
    for (change, path) in changes {
        let (kind, item_path, part) = item_of_path(path);
        let is_lock = kind != "file" && path.ends_with(".lock");
        let item = items
            .entry((kind_rank(&kind), kind.clone(), item_path.clone()))
            .and_modify(|item: &mut ChangedItem| {
                if item.change != *change {
                    item.change = "edited".to_string();
                }
                item.lockfile_only &= is_lock;
            })
            .or_insert_with(|| ChangedItem {
                change: change.clone(),
                kind,
                path: item_path,
                lockfile_only: is_lock,
                parts: Default::default(),
            });
        if let Some((label, name)) = part {
            item.parts.entry(label).or_default().insert(name);
        }
    }
    items.into_values().collect()
}

/// Section order: the runnables a reviewer reads first, unrecognized files last.
fn kind_rank(kind: &str) -> usize {
    const ORDER: &[&str] = &[
        "script",
        "flow",
        "raw app",
        "app",
        "resource",
        "variable",
        "resource type",
        "schedule",
        "trigger",
        "custom path",
        "datatable migration",
        "folder",
        "workspace dependencies",
        "user",
        "group",
    ];
    let kind = if kind.ends_with(" trigger") {
        "trigger"
    } else {
        kind
    };
    ORDER.iter().position(|k| *k == kind).unwrap_or(ORDER.len())
}

/// "http trigger" -> "HTTP triggers".
fn kind_heading(kind: &str) -> String {
    match kind {
        "file" => return "Other files".to_string(),
        "workspace dependencies" => return "Workspace dependencies".to_string(),
        _ => {}
    }
    let words: Vec<String> = kind
        .split(' ')
        .map(|w| match w {
            "http" | "sqs" | "gcp" | "mqtt" | "amqp" | "nats" => w.to_uppercase(),
            _ => w.to_string(),
        })
        .collect();
    let heading = words.join(" ");
    let mut chars = heading.chars();
    let first = chars.next().map(|c| c.to_uppercase().to_string());
    format!("{}{}s", first.unwrap_or_default(), chars.as_str())
}

/// One heading per kind with its count, so every kind shows however long another
/// one is. A long section folds its tail into a `<details>` block, which both
/// GitHub and GitLab render in comments and check summaries.
fn format_change_list(items: &[ChangedItem]) -> String {
    const VISIBLE: usize = 10;
    // GitHub refuses a check-run summary over 65,535 characters, and the check
    // then stays unfinished. Item lines share this budget; headings and the
    // surrounding text fit in what is left.
    let mut budget: usize = 40_000;
    const NAMES_SHOWN: usize = 5;
    let line = |item: &ChangedItem| {
        let mut notes = Vec::new();
        if item.lockfile_only && item.change == "edited" {
            notes.push("lockfile only".to_string());
        }
        for (label, names) in &item.parts {
            notes.push(if *label == "frontend" {
                let s = if names.len() == 1 { "" } else { "s" };
                format!("frontend: {} file{s}", names.len())
            } else {
                // Step file names are slugs of their summaries, which can run long.
                let mut shown: Vec<String> = names
                    .iter()
                    .take(NAMES_SHOWN)
                    .map(|n| match n.char_indices().nth(40) {
                        Some((i, _)) => format!("{}…", &n[..i]),
                        None => n.clone(),
                    })
                    .collect();
                if names.len() > NAMES_SHOWN {
                    shown.push(format!("+{} more", names.len() - NAMES_SHOWN));
                }
                format!("{label}: {}", shown.join(", "))
            });
        }
        let notes = if notes.is_empty() {
            String::new()
        } else {
            format!(" ({})", notes.join("; "))
        };
        format!("- {} `{}`{notes}", item.change, item.path)
    };
    let mut out = Vec::new();
    for section in items.chunk_by(|a, b| a.kind == b.kind) {
        out.push(format!(
            "**{}** ({})\n",
            kind_heading(&section[0].kind),
            section.len()
        ));
        let mut lines = Vec::new();
        for item in section {
            let l = line(item);
            let Some(left) = budget.checked_sub(l.len() + 1) else {
                break;
            };
            budget = left;
            lines.push(l);
        }
        let omitted = section.len() - lines.len();
        let folded = lines.split_off(lines.len().min(VISIBLE));
        out.extend(lines);
        if folded.is_empty() {
            if omitted > 0 {
                out.push(format!("- and {omitted} more"));
            }
        } else {
            out.push(format!(
                "\n<details><summary>and {} more</summary>\n",
                section.len() - VISIBLE
            ));
            out.extend(folded);
            if omitted > 0 {
                out.push(format!("- and {omitted} more"));
            }
            out.push("\n</details>".to_string());
        }
        out.push(String::new());
    }
    out.join("\n").trim_end().to_string()
}

/// "3 changes" or, when items span several files each, "3 changes (7 files)".
fn change_count(items: &[ChangedItem], files: usize) -> String {
    let n = items.len();
    let s = if n == 1 { "change" } else { "changes" };
    if files == n {
        format!("{n} {s}")
    } else {
        format!("{n} {s} ({files} files)")
    }
}

#[cfg(test)]
mod git_sync_check_tests {
    use super::{
        change_count, format_change_list, group_changes, job_run_url, parse_git_sync_changes,
        parse_pr_check_error,
    };

    #[test]
    fn job_run_url_is_none_without_a_base_url() {
        let id = uuid::Uuid::nil();
        assert_eq!(
            job_run_url("https://app.windmill.dev/", &id, "w").as_deref(),
            Some("https://app.windmill.dev/run/00000000-0000-0000-0000-000000000000?workspace=w")
        );
        // BASE_URL defaults to empty; a link built from it would 404 the reader.
        assert_eq!(job_run_url("", &id, "w"), None);
        assert_eq!(job_run_url("/", &id, "w"), None);
    }

    #[test]
    fn pr_check_error_is_a_field_not_a_substring() {
        // A diff whose paths embed the sentinel text must not trip the verdict.
        let diff = r#"{"changes":[{"type":"edited","path":"f/team/PR_MERGE_CONFLICTS.ts"}]}"#;
        assert_eq!(parse_pr_check_error(diff), None);
        let sentinel = r#"{"pr_check_error":"PR_MERGE_CONFLICTS","message":"m"}"#;
        assert_eq!(
            parse_pr_check_error(sentinel).as_deref(),
            Some("PR_MERGE_CONFLICTS")
        );
    }

    #[test]
    fn parse_empty_changes_is_in_sync() {
        // Present-but-empty diff → a real "in sync" result, not None.
        let (changes, settings) = parse_git_sync_changes(r#"{"changes":[]}"#).unwrap();
        assert!(changes.is_empty());
        assert!(!settings);
    }

    #[test]
    fn parse_missing_fields_is_none() {
        // Neither field present → unrecognizable, falls back to the caller's path.
        assert!(parse_git_sync_changes("{}").is_none());
    }

    #[test]
    fn parse_unparseable_is_none() {
        assert!(parse_git_sync_changes("not json").is_none());
    }

    #[test]
    fn parse_changes_and_settings() {
        let (changes, settings) = parse_git_sync_changes(
            r#"{"changes":[{"type":"edited","path":"f/a"}],"settingsDiffResult":{"hasChanges":true}}"#,
        )
        .unwrap();
        assert_eq!(changes, vec![("edited".to_string(), "f/a".to_string())]);
        assert!(settings);
    }

    #[test]
    fn changes_group_by_item() {
        let c = |t: &str, p: &str| (t.to_string(), p.to_string());
        let items = group_changes(&[
            c("edited", "f/a/charge.ts"),
            c("edited", "f/a/charge.script.yaml"),
            c("edited", "f/a/charge.script.lock"),
            c("edited", "f/a/deps.script.lock"),
            c("edited", "f/a/query.pg.sql"),
            c("edited", "f/a/query.script.yaml"),
            c("added", "f/a/nightly__flow/flow.yaml"),
            c("added", "f/a/nightly__flow/step.inline_script.ts"),
            c("edited", "f/a/etl__flow/step.inline_script.lock"),
            c("deleted", "f/a/dash.raw_app/index.tsx"),
            c("added", "f/a/new.py"),
            c("edited", "f/a/new.script.yaml"),
            c("deleted", "f/a/hook.http_trigger.yaml"),
            c("added", "f/a/hook.kafka_trigger.yaml"),
            c("edited", "f/a/folder.meta.yaml"),
            c("edited", "locks/x.lock"),
            c("added", "migrations/datatable/main/17_init.up.sql"),
            c("added", "migrations/datatable/main/17_init.down.sql"),
        ]);
        let got: Vec<_> = items
            .iter()
            .map(|i| {
                (
                    i.change.as_str(),
                    i.kind.as_str(),
                    i.path.as_str(),
                    i.lockfile_only,
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![
                ("edited", "script", "f/a/charge", false),
                ("edited", "script", "f/a/deps", true),
                ("edited", "script", "f/a/new", false),
                ("edited", "script", "f/a/query", false),
                ("edited", "flow", "f/a/etl", true),
                ("added", "flow", "f/a/nightly", false),
                ("deleted", "raw app", "f/a/dash", false),
                ("deleted", "http trigger", "f/a/hook", false),
                ("added", "kafka trigger", "f/a/hook", false),
                ("added", "datatable migration", "main/17_init", false),
                ("edited", "folder", "f/a", false),
                ("edited", "file", "locks/x.lock", false),
            ]
        );
        assert_eq!(change_count(&items, 18), "12 changes (18 files)");
    }

    #[test]
    fn long_lists_fold_past_the_visible_items() {
        let mut changes: Vec<(String, String)> = (0..150)
            .map(|i| ("edited".to_string(), format!("f/a/s{i:03}.ts")))
            .collect();
        changes.push((
            "deleted".to_string(),
            "f/a/hook.http_trigger.yaml".to_string(),
        ));
        let out = format_change_list(&group_changes(&changes));
        let (visible, rest) = out.split_once("<details>").unwrap();
        assert!(visible.starts_with("**Scripts** (150)\n"));
        assert_eq!(visible.matches("\n- edited").count(), 10);
        assert!(rest.starts_with("<summary>and 140 more</summary>"));
        // A long section does not push the next kind out of sight.
        assert!(rest.ends_with("</details>\n\n**HTTP triggers** (1)\n\n- deleted `f/a/hook`"));
    }

    #[test]
    fn folder_items_name_what_changed_inside() {
        let c = |t: &str, p: &str| (t.to_string(), p.to_string());
        let out = format_change_list(&group_changes(&[
            c("edited", "f/a/etl__flow/flow.yaml"),
            c("edited", "f/a/etl__flow/fetch.inline_script.ts"),
            c("edited", "f/a/etl__flow/load.pg.sql"),
            c("edited", "f/a/etl__flow/load.lock"),
            c("edited", "f/a/sync__flow/notify.lock"),
            c("edited", "f/a/dash__raw_app/raw_app.yaml"),
            c("edited", "f/a/dash__raw_app/backend/save.native.ts"),
            c("edited", "f/a/etl__flow/flow.inline_script.ts"),
            c("edited", "f/a/dash__raw_app/backend/save.yaml"),
            c("edited", "f/a/dash__raw_app/src/App.tsx"),
            c("edited", "f/a/dash__raw_app/src/index.css"),
        ]));
        assert!(out.contains("- edited `f/a/etl` (steps: fetch, flow, load)\n"));
        assert!(out.contains("- edited `f/a/sync` (lockfile only; steps: notify)\n"));
        assert!(out.contains("- edited `f/a/dash` (backend runnables: save; frontend: 2 files)"));
    }

    #[test]
    fn many_long_paths_stay_under_the_check_summary_limit() {
        let long = "x".repeat(220);
        let changes: Vec<(String, String)> = (0..300)
            .flat_map(|i| {
                [
                    format!("f/a/{long}{i}.ts"),
                    format!("f/a/{long}{i}__flow/flow.yaml"),
                    format!("f/a/{long}{i}.resource.yaml"),
                ]
            })
            .map(|p| ("edited".to_string(), p))
            .collect();
        let out = format_change_list(&group_changes(&changes));
        assert!(out.len() < 45_000, "{}", out.len());
        for heading in [
            "**Scripts** (300)",
            "**Flows** (300)",
            "**Resources** (300)",
        ] {
            assert!(out.contains(heading));
        }
        assert!(out.contains("- and 300 more"));
    }
}

/// When an auto-pull job (carrying `__git_sync_auto_pull`) completes: on success,
/// record the commit as a head the workspace reflects; on failure, roll the
/// optimistic `last_synced_sha` advance back to the pre-pull value so the commit
/// is retried instead of being silently treated as synced, and record the failure.
/// The recorded commit is the one the pull script reports having checked out
/// (`{sha, branch}` in its result): the branch can move between the observation
/// the marker holds and the clone. A result without it falls back to the marker.
async fn maybe_reconcile_git_sync_auto_pull(
    db: &DB,
    job_id: &uuid::Uuid,
    workspace_id: &str,
    success: bool,
    result: &str,
) {
    let marker: Option<serde_json::Value> = match sqlx::query_scalar!(
        "SELECT args->'__git_sync_auto_pull' FROM v2_job WHERE id = $1",
        job_id
    )
    .fetch_optional(db)
    .await
    {
        Ok(v) => v.flatten(),
        Err(e) => {
            tracing::error!("git auto-pull: failed to read job args: {e:#}");
            return;
        }
    };
    let Some(marker) = marker else {
        return;
    };
    #[derive(serde::Deserialize)]
    struct AutoPullMarker {
        repo_resource_path: String,
        branch: Option<String>,
        head_sha: Option<String>,
        #[serde(default)]
        prev_synced: std::collections::HashMap<String, String>,
    }
    let Ok(m) = serde_json::from_value::<AutoPullMarker>(marker) else {
        return;
    };
    if success {
        // The optimistic synced state is already correct; record that the workspace
        // now reflects the commit, which the PR CI-test check waits for.
        #[derive(serde::Deserialize)]
        struct PullResult {
            sha: Option<String>,
            branch: Option<String>,
        }
        let applied = serde_json::from_str::<PullResult>(result).ok();
        let branch = applied
            .as_ref()
            .and_then(|r| r.branch.as_deref())
            .or(m.branch.as_deref());
        let sha = applied
            .as_ref()
            .and_then(|r| r.sha.as_deref())
            .or(m.head_sha.as_deref());
        if let (Some(branch), Some(sha)) = (branch, sha) {
            if let Err(e) = windmill_git_sync::record_synced_head(
                db,
                workspace_id,
                &m.repo_resource_path,
                branch,
                sha,
                "pull",
                Some(*job_id),
            )
            .await
            {
                tracing::warn!(
                    "git auto-pull: failed to record synced head {sha} on {branch}: {e:#}"
                );
            }
        }
        return;
    }
    windmill_git_sync::record_auto_pull_failure(
        db,
        workspace_id,
        &m.repo_resource_path,
        &m.prev_synced,
        "auto-pull job failed".to_string(),
    )
    .await;
}

/// Branch a git-sync push job deployed to, mirroring the hub script's
/// derivation: a dev workspace deploys to its environment-label branch
/// (`dev`, `staging`, ...), other fork workspaces to `wm-fork/<base>/<id-suffix>`,
/// else the promotion `wm_deploy/**` formula (per-folder or per-item form).
/// A dev workspace in promotion mode is the exception: it takes the promotion
/// `wm_deploy/**` formula (per-item PRs into the parent) instead of its label
/// branch. `None` when the deploy stays on the base branch (workspace-wide
/// mode) and has no PR to open.
fn git_sync_deploy_pr_head_branch(
    workspace_id: &str,
    parent_workspace_id: Option<&str>,
    dev_workspace_label: Option<&str>,
    base: &str,
    use_individual_branch: bool,
    group_by_folder: bool,
    item_path: &str,
    item_parent_path: &str,
    path_type: &str,
) -> Option<String> {
    let is_dev = dev_workspace_label.is_some();
    // A dev workspace with promotion on falls through to the wm_deploy/**
    // formula below; the label/fork branches only apply when promotion is off.
    if !(is_dev && use_individual_branch) {
        let is_fork = parent_workspace_id.is_some()
            || workspace_id.starts_with(windmill_common::workspaces::WM_FORK_PREFIX);
        if is_dev || is_fork {
            return Some(windmill_common::workspaces::fork_deploy_branch(
                workspace_id,
                base,
                dev_workspace_label,
            ));
        }
    }
    if !use_individual_branch {
        return None;
    }
    // Mirrors the CLI's computeGitSyncDeployBranch: user/group objects are
    // pushed to the base branch and never get their own wm_deploy branch.
    if path_type == "user" || path_type == "group" {
        return None;
    }
    let git_ref = if !item_path.is_empty() {
        item_path
    } else {
        item_parent_path
    };
    if git_ref.is_empty() {
        return None;
    }
    Some(if group_by_folder {
        format!(
            "wm_deploy/{workspace_id}/{}",
            git_ref.split('/').take(2).collect::<Vec<_>>().join("__")
        )
    } else {
        format!(
            "wm_deploy/{workspace_id}/{}/{}",
            path_type,
            git_ref.replace('/', "__")
        )
    })
}

/// Whether the push job's result says a commit was actually pushed. `None`
/// when the result doesn't carry the flag (hub script versions predating it).
fn git_sync_push_result_pushed(result: &str) -> Option<bool> {
    serde_json::from_str::<serde_json::Value>(result)
        .ok()?
        .get("pushed")?
        .as_bool()
}

/// When a git-sync push job pushed a commit, record it as a head the workspace
/// reflects, the way a successful pull records the commit it applied. The PR
/// CI-test check waits for that record. Best-effort: failures are logged, never
/// propagated.
async fn maybe_record_git_sync_pushed_head(
    db: &DB,
    job_id: &uuid::Uuid,
    workspace_id: &str,
    result: &str,
) {
    #[derive(serde::Deserialize)]
    struct PushResult {
        pushed: bool,
        sha: Option<String>,
        branch: Option<String>,
        #[serde(default)]
        rebased: bool,
        /// The commit the pushed one sits on; absent from older hub script versions.
        base_sha: Option<String>,
    }
    let Ok(PushResult { pushed: true, sha: Some(sha), branch: Some(branch), rebased, base_sha }) =
        serde_json::from_str::<PushResult>(result)
    else {
        return;
    };
    // A push that had to rebase sits on commits this workspace has not pulled, so the
    // pushed head is not something it reflects yet; the pull those commits trigger
    // records the head once they are in.
    if rebased {
        tracing::info!(
            "git sync push: {sha} on {branch} was rebased onto unpulled commits; not recording it as synced for {workspace_id}"
        );
        return;
    }
    let repo_path = match sqlx::query_scalar!(
        "SELECT args->>'repo_url_resource_path' FROM v2_job WHERE id = $1",
        job_id
    )
    .fetch_optional(db)
    .await
    {
        Ok(Some(Some(p))) => p,
        Ok(_) => return,
        Err(e) => {
            tracing::error!("git sync push: failed to read job args: {e:#}");
            return;
        }
    };
    if let Err(e) = windmill_git_sync::record_synced_head(
        db,
        workspace_id,
        &repo_path,
        &branch,
        &sha,
        "push",
        Some(*job_id),
    )
    .await
    {
        tracing::warn!(
            "git sync push: failed to record pushed head {sha} on {branch} for {workspace_id}/{repo_path}: {e:#}"
        );
    }
    if let Some(base_sha) = base_sha {
        if let Err(e) = windmill_git_sync::advance_synced_sha_past_own_push(
            db,
            workspace_id,
            &repo_path,
            &branch,
            &base_sha,
            &sha,
            *job_id,
        )
        .await
        {
            tracing::warn!(
                "git sync push: failed to advance the synced sha past {sha} on {branch} for {workspace_id}/{repo_path}: {e:#}"
            );
        }
    }
}

/// When a git-sync push job carrying `__git_sync_open_pr` succeeds, open (or
/// reopen) the PR for the branch it pushed: `wm-fork/<base>/<id>` for a fork
/// deploy, `wm_deploy/**` for a promotion deploy. Runs outbound with the
/// installation token, so it works regardless of webhook reachability.
/// Best-effort: failures are logged, never propagated.
async fn maybe_open_git_sync_deploy_pr(
    db: &DB,
    job_id: &uuid::Uuid,
    workspace_id: &str,
    result: &str,
) {
    // A no-op push (workspace already matches the repo — e.g. the deploy was
    // itself caused by an auto-pull) must not ensure a PR: it would recreate
    // PRs the user closed and spam creation attempts with no diff.
    if git_sync_push_result_pushed(result) == Some(false) {
        return;
    }
    let row = match sqlx::query!(
        r#"SELECT
            args->'__git_sync_open_pr' as "marker",
            args->>'repo_url_resource_path' as "repo_path",
            args->>'parent_workspace_id' as "parent_workspace_id",
            args->>'dev_workspace_label' as "dev_workspace_label",
            args->>'parent_dev_workspace_label' as "parent_dev_workspace_label",
            COALESCE((args->'use_individual_branch')::bool, false) as "use_individual_branch!",
            COALESCE((args->'group_by_folder')::bool, false) as "group_by_folder!",
            COALESCE(args->'items'->0->>'path', args->>'path', '') as "item_path!",
            COALESCE(args->'items'->0->>'parent_path', args->>'parent_path', '') as "item_parent_path!",
            COALESCE(args->'items'->0->>'path_type', args->>'path_type', '') as "path_type!",
            COALESCE(args->'items'->0->>'commit_msg', args->>'commit_msg', '') as "commit_msg!"
        FROM v2_job WHERE id = $1"#,
        job_id
    )
    .fetch_optional(db)
    .await
    {
        Ok(Some(r)) => r,
        Ok(None) => return,
        Err(e) => {
            tracing::error!("git sync PR: failed to read job args: {e:#}");
            return;
        }
    };
    if row.marker.is_none() {
        return;
    }
    let Some(repo_path) = row.repo_path else {
        return;
    };

    // Base = the tracked branch (resource branch, else the repo default). Also
    // acts as the gate: PR creation needs a credential the server itself holds.
    let base = match windmill_common::git_sync_ee::managed_pr_base_branch(
        db,
        workspace_id,
        &repo_path,
    )
    .await
    {
        Ok(Some(branch)) => branch,
        Ok(None) => {
            tracing::warn!(
                "git sync PR: repo {repo_path} in {workspace_id} has a PR-on-deploy toggle set but the server holds no credential for it; skipping (connect the repo through the GitHub App or a GitLab token, or use the open-pr-on-commit workflow)"
            );
            return;
        }
        Err(e) => {
            tracing::warn!("git sync PR: could not resolve base branch for {repo_path}: {e:#}");
            return;
        }
    };

    let Some(head) = git_sync_deploy_pr_head_branch(
        workspace_id,
        row.parent_workspace_id.as_deref(),
        row.dev_workspace_label.as_deref(),
        &base,
        row.use_individual_branch,
        row.group_by_folder,
        &row.item_path,
        &row.item_parent_path,
        &row.path_type,
    ) else {
        return;
    };

    let repo_url = match windmill_common::git_sync_ee::resolve_repo_url_interpolated(
        db,
        workspace_id,
        &repo_path,
    )
    .await
    {
        Ok(url) => url,
        Err(e) => {
            tracing::warn!("git sync PR: could not resolve repo url for {repo_path}: {e:#}");
            return;
        }
    };
    // A fork of a dev workspace diverged from the dev's label branch, so its PR
    // merges back there; everything else targets the tracked branch.
    let pr_base = row.parent_dev_workspace_label.as_deref().unwrap_or(&base);
    match windmill_common::git_sync_ee::ensure_pull_request(
        db,
        workspace_id,
        &repo_url,
        &head,
        pr_base,
        &row.commit_msg,
    )
    .await
    {
        Ok(()) => {
            persist_git_sync_open_pr_error(db, workspace_id, &repo_path, None).await;
        }
        Err(e) => {
            tracing::warn!(
                "git sync PR: failed to open PR {head} -> {pr_base} for {repo_path}: {e:#}"
            );
            let msg: String = format!("{e:#}").chars().take(400).collect();
            persist_git_sync_open_pr_error(db, workspace_id, &repo_path, Some(msg)).await;
        }
    }
}

/// Best-effort: record (or clear) the last PR-creation failure on the repo's
/// settings so the toggle can explain a silent no-op in the UI (the usual
/// cause is a GitHub App installation that hasn't approved the pull-request
/// permission yet). Merges into a fresh read of the row, only writes on change.
async fn persist_git_sync_open_pr_error(
    db: &DB,
    workspace_id: &str,
    repo_path: &str,
    error: Option<String>,
) {
    // Single targeted update (like the EE auto-pull status writer): a full
    // read-modify-write of the column would race the poller's concurrent
    // last_synced_sha/last_pull_status writes and silently clobber them.
    let bare_path = repo_path.trim_start_matches("$res:");
    let result: error::Result<()> = async {
        sqlx::query!(
            r#"
            UPDATE workspace_settings
            SET git_sync = jsonb_set(
                git_sync,
                '{repositories}',
                (SELECT jsonb_agg(
                    CASE WHEN elem->>'git_repo_resource_path' IN ($2, '$res:' || $2)
                        THEN CASE WHEN $3::text IS NULL THEN elem - 'open_pr_error'
                             ELSE jsonb_set(elem, '{open_pr_error}', to_jsonb($3::text), true) END
                        ELSE elem END)
                 FROM jsonb_array_elements(git_sync->'repositories') AS elem)
            )
            WHERE workspace_id = $1
              AND jsonb_typeof(git_sync->'repositories') = 'array'
            "#,
            workspace_id,
            bare_path,
            error.as_deref(),
        )
        .execute(db)
        .await?;
        Ok(())
    }
    .await;
    if let Err(e) = result {
        tracing::warn!("git sync PR: failed to persist open_pr_error for {repo_path}: {e:#}");
    }
}

/// When a git-sync pull job carrying a check marker completes, post the outcome
/// to its GitHub check run: the PR diff preview (`__git_sync_pr_check`, phase 4)
/// or the live deploy status (`__git_sync_deploy_check`, phase 6).
/// A one-line description of the repo's sync filters, appended to an "in sync"
/// PR verdict: a PR that only touches files outside these paths deploys
/// nothing on merge, which otherwise looks like a wrong verdict.
fn format_git_sync_scope_note(include: &[String], exclude: &[String]) -> Option<String> {
    if include.is_empty() {
        return None;
    }
    let fmt = |paths: &[String]| {
        paths
            .iter()
            .map(|p| format!("`{p}`"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut note = format!(
        "\n\nOnly files matching this repository's sync filters deploy on merge: {}",
        fmt(include)
    );
    if !exclude.is_empty() {
        note.push_str(&format!(" (excluding {})", fmt(exclude)));
    }
    note.push('.');
    Some(note)
}

async fn git_sync_repo_scope_note(
    db: &DB,
    workspace_id: &str,
    repo_path: Option<&str>,
) -> Option<String> {
    let repo_path = repo_path?;
    let settings = sqlx::query_scalar!(
        "SELECT git_sync FROM workspace_settings WHERE workspace_id = $1",
        workspace_id
    )
    .fetch_optional(db)
    .await
    .ok()?
    .flatten()?;
    let settings: windmill_common::workspaces::WorkspaceGitSyncSettings =
        serde_json::from_value(settings).ok()?;
    // Job args carry the bare resource path; stored settings keep the $res: prefix.
    let repo = settings.repositories.iter().find(|r| {
        r.git_repo_resource_path.trim_start_matches("$res:")
            == repo_path.trim_start_matches("$res:")
    })?;
    let s = repo.settings.as_ref()?;
    format_git_sync_scope_note(
        &s.include_path,
        s.exclude_path.as_deref().unwrap_or_default(),
    )
}

async fn maybe_post_git_sync_check(
    db: &DB,
    job_id: &uuid::Uuid,
    workspace_id: &str,
    success: bool,
    result_raw: &str,
) {
    // Only git-sync pull jobs carry one of these markers; everything else no-ops.
    let row = match sqlx::query!(
        r#"SELECT args->'__git_sync_pr_check' AS "pr", args->'__git_sync_deploy_check' AS "deploy",
           args->>'repo_url_resource_path' AS "repo_path"
           FROM v2_job WHERE id = $1"#,
        job_id
    )
    .fetch_optional(db)
    .await
    {
        Ok(r) => r,
        Err(e) => {
            tracing::error!("git sync-check: failed to read job args: {e:#}");
            return;
        }
    };
    let Some(row) = row else {
        return;
    };
    // A PR dry-run and a deploy pull are mutually exclusive markers.
    let (is_deploy, marker) = match (row.pr, row.deploy) {
        (Some(pr), _) => (false, pr),
        (None, Some(deploy)) => (true, deploy),
        (None, None) => return,
    };
    let Ok(check) = serde_json::from_value::<GitSyncCheck>(marker) else {
        return;
    };
    // Job args are persisted, so the repository URL is not among them: it is
    // re-resolved here from the resource path the pull job carries. A marker
    // written before that change still has the URL, and is honoured until the
    // last such job has drained.
    // The resource path is mutable, so it is only trusted when the marker also
    // carries the identity to check it against. A marker written before that
    // identity existed keeps using the URL it captured at enqueue, which cannot
    // have been repointed since.
    let repo_url = match (
        check.repo.is_some(),
        row.repo_path.as_deref(),
        check.repo_url.clone(),
    ) {
        // The resource path is mutable, so following it is only safe when the
        // marker also carries the identity to check the result against.
        (true, Some(path), _) => {
            windmill_common::git_sync_ee::resolve_repo_url_interpolated(db, workspace_id, path)
                .await
        }
        // A marker written before that identity existed captured the URL itself,
        // which cannot have been repointed since.
        (_, _, Some(url)) => {
            windmill_common::variables::get_variable_or_self(url, db, workspace_id).await
        }
        // Neither: nothing here can prove which repository this check belongs to,
        // and resolving the path anyway is how a preview reaches the wrong one.
        // Leaving the check unfinished is the safe failure.
        _ => {
            tracing::error!(
                "git sync-check: the marker carries neither a repository identity nor a url; not acting on it"
            );
            return;
        }
    };
    let repo_url = match repo_url {
        Ok(u) => u,
        Err(e) => {
            tracing::error!("git sync-check: cannot resolve repo url: {e:#}");
            return;
        }
    };
    // A resource repointed while the diff was running would otherwise close a
    // check, or post a preview, on a repository that has nothing to do with it.
    if check.repo.is_some() && windmill_common::git_sync_ee::repo_identity(&repo_url) != check.repo
    {
        tracing::warn!(
            "git sync-check: the repository moved since the check was created; leaving it alone"
        );
        return;
    }
    // "In sync" on a PR that visibly changes files reads as a bug when those
    // files are outside the repo's sync filters — say what the scope is.
    let scope_note = if !is_deploy && success {
        git_sync_repo_scope_note(db, workspace_id, row.repo_path.as_deref()).await
    } else {
        None
    };
    // The creating call could only link the check to the workspace's run list —
    // the check predates the job fulfilling it. Now that the job is known, point
    // both the summary and the check's "Details" link at its logs.
    let job_url = job_run_url(&windmill_common::BASE_URL.load(), job_id, workspace_id);

    let (conclusion, title, summary): (&str, String, String) = if is_deploy {
        // Phase 6: real deploy pull -> "Deployed N changes" / "In sync" / failure.
        if !success {
            (
                "failure",
                format!("Deploy to {} failed", workspace_id),
                "Deploying the latest commit failed.".to_string(),
            )
        } else {
            match parse_git_sync_changes(result_raw) {
                Some((changes, settings_changed)) if changes.is_empty() && !settings_changed => (
                    "success",
                    format!("In sync with {}", workspace_id),
                    format!(
                        "No changes to deploy to `{}` from this commit.",
                        workspace_id
                    ),
                ),
                Some((changes, settings_changed)) => {
                    let items = group_changes(&changes);
                    let mut lines = vec![
                        format!(
                            "Deployed {} to `{}`:\n",
                            change_count(&items, changes.len()),
                            workspace_id
                        ),
                        format_change_list(&items),
                    ];
                    if settings_changed {
                        lines.push("\nWorkspace settings also changed.".to_string());
                    }
                    (
                        "success",
                        format!(
                            "Deployed {} to {}",
                            change_count(&items, items.len()),
                            workspace_id
                        ),
                        lines.join("\n"),
                    )
                }
                None => (
                    "success",
                    format!("Deployed to {}", workspace_id),
                    format!("Windmill deployed the latest commit to `{}`.", workspace_id),
                ),
            }
        }
    } else {
        // Phase 4: dry-run diff preview for a PR. An unmergeable PR has no
        // diff; the pull script reports which sentinel applies (returned as a
        // result — thrown bun errors reach the job result as truncated log tails).
        let pr_check_error = parse_pr_check_error(result_raw);
        if pr_check_error.as_deref() == Some("PR_MERGE_CONFLICTS") {
            (
                "failure",
                "Merge conflicts with the base branch".to_string(),
                "This branch cannot be merged cleanly, so there is no deploy diff to compute. Resolve the conflicts and push again to re-run this check."
                    .to_string(),
            )
        } else if pr_check_error.as_deref() == Some("PR_HEAD_REF_UNAVAILABLE") {
            // Neutral, not failure: a transient fetch problem is Windmill-side
            // and, unlike conflicts, has no fixing push that would re-run the
            // check on its own — it must not hard-block the PR.
            (
                "neutral",
                "Could not compute the deploy diff".to_string(),
                "Windmill could not fetch this branch's head, or enough history, to compute its merge with the base. Push again to re-run this check."
                    .to_string(),
            )
        } else if pr_check_error.is_some() {
            // Unknown sentinel (script newer than this backend): an explicit
            // error signal must not degrade into a "diff computed" verdict.
            (
                "failure",
                "Windmill diff failed".to_string(),
                "The dry-run pull reported an unrecognized error.".to_string(),
            )
        } else if !success {
            (
                "failure",
                "Windmill diff failed".to_string(),
                "The dry-run pull to compute the diff failed.".to_string(),
            )
        } else {
            match parse_git_sync_changes(result_raw) {
                Some((changes, settings_changed)) if changes.is_empty() && !settings_changed => (
                    "success",
                    "In sync".to_string(),
                    format!(
                        "Merging this branch would make no changes to the workspace.{}",
                        scope_note.as_deref().unwrap_or_default()
                    ),
                ),
                Some((changes, settings_changed)) => {
                    let items = group_changes(&changes);
                    let mut lines = vec![
                        format!(
                            "Merging this branch would apply {} to the workspace:\n",
                            change_count(&items, changes.len())
                        ),
                        format_change_list(&items),
                    ];
                    if settings_changed {
                        lines.push(match check.wmill_yaml_changed {
                            Some(true) => "\nThis branch changes wmill.yaml: pulling also applies the updated workspace settings.".to_string(),
                            Some(false) => "\nIndependent of this branch, the workspace's git-sync settings differ from the repo's wmill.yaml and a pull updates them to match.".to_string(),
                            None => "\nA pull also updates the workspace's git-sync settings to match the repo's wmill.yaml.".to_string(),
                        });
                    }
                    (
                        "neutral",
                        format!("{} to deploy", change_count(&items, items.len())),
                        lines.join("\n"),
                    )
                }
                None => (
                    "neutral",
                    "Diff computed".to_string(),
                    "Windmill computed a diff but could not summarize it.".to_string(),
                ),
            }
        }
    };

    let check_summary = match job_url.as_deref() {
        Some(url) => format!("{summary}\n\n[See the job in Windmill]({url})"),
        None => summary.clone(),
    };
    if let Some(check_run_id) = check.check_run_id {
        if let Err(e) = windmill_common::git_sync_ee::update_check_run(
            db,
            workspace_id,
            &repo_url,
            check_run_id,
            conclusion,
            &title,
            &check_summary,
            job_url.as_deref(),
        )
        .await
        {
            tracing::error!("git sync-check: failed to update check run: {e:#}");
        }
    }

    // Phase 4 also maintains ONE managed comment on the PR (Cloudflare
    // deploy-preview style): upserted on every synchronize, so reviewers see the
    // current diff without opening the Checks tab.
    if !is_deploy {
        if let Some(pr_number) = check.pr_number {
            let marker = "<!-- windmill-diff -->";
            let head = check
                .head_sha
                .as_deref()
                .map(|s| &s[..s.len().min(7)])
                .unwrap_or("latest");
            let job_row = job_url
                .as_deref()
                .map(|url| format!("\n| **Job** | [See the logs]({url}) |"))
                .unwrap_or_default();
            let body = format!(
                "{marker}\n### Windmill deploy preview\n\n| | |\n|---|---|\n| **Workspace** | `{workspace_id}` |\n| **Status** | {title} |\n| **Commit** | `{head}` |{job_row}\n\n{summary}"
            );
            if let Err(e) = windmill_common::git_sync_ee::upsert_pr_comment(
                db,
                workspace_id,
                &repo_url,
                pr_number,
                marker,
                &body,
            )
            .await
            {
                tracing::warn!("git sync-check: failed to upsert PR diff comment: {e:#}");
            }
        }
    }
}

#[cfg(test)]
mod git_sync_pr_tests {
    use super::{git_sync_deploy_pr_head_branch, git_sync_push_result_pushed};

    #[test]
    fn user_and_group_items_get_no_promotion_branch() {
        for path_type in ["user", "group"] {
            assert_eq!(
                git_sync_deploy_pr_head_branch(
                    "ws",
                    None,
                    None,
                    "main",
                    true,
                    false,
                    "u/someone",
                    "",
                    path_type
                ),
                None
            );
        }
    }

    #[test]
    fn scope_note_lists_filters() {
        use super::format_git_sync_scope_note;
        assert_eq!(format_git_sync_scope_note(&[], &[]), None);
        assert_eq!(
            format_git_sync_scope_note(&["f/**".into()], &[]).unwrap(),
            "\n\nOnly files matching this repository's sync filters deploy on merge: `f/**`."
        );
        assert_eq!(
            format_git_sync_scope_note(&["f/**".into(), "u/**".into()], &["f/pat/**".into()])
                .unwrap(),
            "\n\nOnly files matching this repository's sync filters deploy on merge: `f/**`, `u/**` (excluding `f/pat/**`)."
        );
    }

    #[test]
    fn push_result_pushed_flag() {
        assert_eq!(
            git_sync_push_result_pushed(r#"{"pushed": true}"#),
            Some(true)
        );
        assert_eq!(
            git_sync_push_result_pushed(r#"{"pushed": false}"#),
            Some(false)
        );
        // Older hub script versions return null / no flag: undetermined.
        assert_eq!(git_sync_push_result_pushed("null"), None);
        assert_eq!(git_sync_push_result_pushed(r#"{"other": 1}"#), None);
        assert_eq!(git_sync_push_result_pushed("not json"), None);
    }

    #[test]
    fn fork_branch_wins_and_strips_the_id_prefix() {
        // Generated fork id: branch suffix drops the wm-fork- prefix.
        assert_eq!(
            git_sync_deploy_pr_head_branch(
                "wm-fork-abc",
                Some("prod"),
                None,
                "main",
                false,
                false,
                "",
                "",
                ""
            ),
            Some("wm-fork/main/abc".to_string())
        );
        // Dev workspace (prefix-less id, detected via parent): verbatim suffix.
        assert_eq!(
            git_sync_deploy_pr_head_branch(
                "staging",
                Some("prod"),
                None,
                "main",
                false,
                false,
                "",
                "",
                ""
            ),
            Some("wm-fork/main/staging".to_string())
        );
        // Orphaned fork (parent deleted): the id prefix still identifies it.
        assert_eq!(
            git_sync_deploy_pr_head_branch(
                "wm-fork-abc",
                None,
                None,
                "main",
                true,
                false,
                "f/x/y",
                "",
                "script"
            ),
            Some("wm-fork/main/abc".to_string())
        );
    }

    #[test]
    fn promotion_branch_matches_the_hub_script_formula() {
        // Per-item form: wm_deploy/<ws>/<path_type>/<path with / -> __>.
        assert_eq!(
            git_sync_deploy_pr_head_branch(
                "dev",
                None,
                None,
                "main",
                true,
                false,
                "f/folder/my_script",
                "",
                "script"
            ),
            Some("wm_deploy/dev/script/f__folder__my_script".to_string())
        );
        // Grouped-by-folder form: first two path segments joined by __.
        assert_eq!(
            git_sync_deploy_pr_head_branch(
                "dev",
                None,
                None,
                "main",
                true,
                true,
                "f/folder/my_script",
                "",
                "script"
            ),
            Some("wm_deploy/dev/f__folder".to_string())
        );
        // Renamed object: falls back to the parent path.
        assert_eq!(
            git_sync_deploy_pr_head_branch(
                "dev",
                None,
                None,
                "main",
                true,
                false,
                "",
                "f/folder/old",
                "script"
            ),
            Some("wm_deploy/dev/script/f__folder__old".to_string())
        );
    }

    #[test]
    fn no_branch_when_deploy_stays_on_base() {
        // Workspace-wide mode commits straight to the tracked branch.
        assert_eq!(
            git_sync_deploy_pr_head_branch(
                "dev", None, None, "main", false, false, "f/x/y", "", "script"
            ),
            None
        );
        // Promotion mode but no per-item ref (e.g. user/group objects).
        assert_eq!(
            git_sync_deploy_pr_head_branch("dev", None, None, "main", true, false, "", "", "user"),
            None
        );
    }

    #[test]
    fn dev_workspace_label_branch_wins() {
        // Dev workspaces deploy to their environment-label branch verbatim.
        assert_eq!(
            git_sync_deploy_pr_head_branch(
                "staging-ws",
                Some("prod"),
                Some("staging"),
                "main",
                false,
                false,
                "",
                "",
                ""
            ),
            Some("staging".to_string())
        );
        // Label present even on a wm-fork-prefixed id: label still wins.
        assert_eq!(
            git_sync_deploy_pr_head_branch(
                "wm-fork-x",
                Some("prod"),
                Some("dev"),
                "main",
                false,
                false,
                "",
                "",
                ""
            ),
            Some("dev".to_string())
        );
    }

    #[test]
    fn dev_workspace_promotion_uses_wm_deploy_branch() {
        // Promotion on: a dev workspace gets per-item wm_deploy/** branches
        // (namespaced by its own id), not its env-label branch.
        assert_eq!(
            git_sync_deploy_pr_head_branch(
                "dev",
                Some("prod"),
                Some("dev"),
                "main",
                true,
                false,
                "f/folder/my_script",
                "",
                "script"
            ),
            Some("wm_deploy/dev/script/f__folder__my_script".to_string())
        );
        // Per-folder form still honored for a promotion dev workspace.
        assert_eq!(
            git_sync_deploy_pr_head_branch(
                "dev",
                Some("prod"),
                Some("dev"),
                "main",
                true,
                true,
                "f/folder/my_script",
                "",
                "script"
            ),
            Some("wm_deploy/dev/f__folder".to_string())
        );
        // Promotion off: the env-label branch still wins.
        assert_eq!(
            git_sync_deploy_pr_head_branch(
                "dev",
                Some("prod"),
                Some("dev"),
                "main",
                false,
                false,
                "f/x/y",
                "",
                "script"
            ),
            Some("dev".to_string())
        );
    }

    #[test]
    fn dev_promotion_user_group_items_open_no_pr() {
        // User/group objects get no wm_deploy branch even on a dev workspace; the
        // CLI isolates them to the env-label branch, so the backend opens no PR
        // (never a PR from the env-label branch into the parent for these).
        for path_type in ["user", "group"] {
            assert_eq!(
                git_sync_deploy_pr_head_branch(
                    "dev",
                    Some("prod"),
                    Some("dev"),
                    "main",
                    true,
                    false,
                    "u/alice",
                    "",
                    path_type
                ),
                None
            );
        }
    }
}
