//! Which workspace item a file of a synced repository belongs to, following the CLI's repository
//! layout. Read by the Git sync job's diff and by the Git model's review, which places a comment
//! on a line of a file on the item that file is part of.

/// A step or runnable file's name without its extension, language qualifier or
/// legacy `.inline_script` infix: `fetch.inline_script.ts` and `fetch.lock` are both `fetch`.
pub fn runnable_name(file: &str) -> String {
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
pub fn script_stem(file: &str) -> Option<&str> {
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
pub fn item_of_path(path: &str) -> (String, String, Option<(&'static str, String)>) {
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

#[cfg(test)]
mod tests {
    use super::item_of_path;

    #[test]
    fn review_comment_files_map_to_their_item() {
        assert_eq!(
            item_of_path("f/finance/late_fee.ts"),
            ("script".into(), "f/finance/late_fee".into(), None)
        );
        assert_eq!(
            item_of_path("f/finance/late_fee.script.yaml"),
            ("script".into(), "f/finance/late_fee".into(), None)
        );
        assert_eq!(
            item_of_path("f/finance/invoice_reminders__flow/add_late_fee.inline_script.ts"),
            (
                "flow".into(),
                "f/finance/invoice_reminders".into(),
                Some(("steps", "add_late_fee".into()))
            )
        );
        assert_eq!(
            item_of_path("f/finance/invoice_reminders.flow/flow.yaml"),
            ("flow".into(), "f/finance/invoice_reminders".into(), None)
        );
    }
}
