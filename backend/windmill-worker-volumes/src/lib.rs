#[cfg(feature = "private")]
mod volume_ee;
mod volume_oss;
pub use volume_oss::*;

pub use object_store::ObjectStore as DynObjectStore;

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::PathBuf;
use windmill_common::scripts::ScriptLang;

pub const MAX_VOLUMES_PER_JOB: usize = 10;

/// Object requests a pull or a sync-back keeps in flight for one volume.
pub const VOLUME_TRANSFER_CONCURRENCY: usize = 16;

/// An upload holds its whole file in memory, so a sync-back bounds the bytes of the uploads in
/// flight as well as their count: a file at least this large is uploaded alone.
pub const VOLUME_UPLOAD_BYTES_IN_FLIGHT: u64 = 256 * 1024 * 1024;

/// Deletes `paths` concurrently, an object already gone counting as deleted. Returns how many
/// were deleted, or the first failure and how many failed: a delete is never assumed to succeed.
pub async fn delete_objects(
    client: &dyn object_store::ObjectStore,
    paths: Vec<object_store::path::Path>,
) -> Result<usize, String> {
    use futures::StreamExt;
    let results: Vec<Result<(), String>> = futures::stream::iter(paths)
        .map(|path| async move {
            match client.delete(&path).await {
                Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
                Err(e) => Err(format!("{path}: {e}")),
            }
        })
        .buffer_unordered(VOLUME_TRANSFER_CONCURRENCY)
        .collect()
        .await;
    let total = results.len();
    let failures: Vec<String> = results.into_iter().filter_map(Result::err).collect();
    match failures.first() {
        None => Ok(total),
        Some(first) => Err(format!(
            "failed to delete {} of {total} removed file(s), first: {first}",
            failures.len()
        )),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub md5: Option<String>,
    /// The object's ETag when this content was last read or written. A store's ETag need not be
    /// a content hash (Azure's never is), so only the same store's ETag can vouch for a copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub e_tag: Option<String>,
}

pub fn compute_md5_hex(data: &[u8]) -> String {
    use md5::{Digest, Md5};
    md5_digest_hex(&Md5::digest(data))
}

pub fn md5_digest_hex(result: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut hex = String::with_capacity(32);
    for &b in result.iter() {
        hex.push(HEX[(b >> 4) as usize] as char);
        hex.push(HEX[(b & 0x0f) as usize] as char);
    }
    hex
}

/// The content MD5 an ETag carries, if it is one: S3's for a single-part upload. Multipart S3
/// ETags (`<hex>-<parts>`) and Azure's (`0x8D…`) are opaque and must not be compared with a hash.
pub fn etag_to_md5(e_tag: Option<&str>) -> Option<String> {
    let tag = e_tag?.trim_matches('"');
    if tag.len() != 32 || !tag.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(tag.to_ascii_lowercase())
}

lazy_static::lazy_static! {
    static ref ARGS_INTERPOLATION_RE: regex::Regex =
        regex::Regex::new(r#"\$args\[((?:\w+\.)*\w+)\]"#).unwrap();
    static ref VALID_VOLUME_NAME_RE: regex::Regex =
        regex::Regex::new(r"^[a-zA-Z0-9][a-zA-Z0-9._-]{0,253}[a-zA-Z0-9]$").unwrap();
}

#[derive(Debug, Clone, PartialEq)]
pub struct VolumeMount {
    pub name: String,
    pub target: String,
    /// `volume:ro`: pulled without the volume's lease and never synced back.
    pub read_only: bool,
}

/// A file's size and last change time. Sync-back trusts a pulled file's stored hash only while
/// its stamp is the one taken at hand-off: size alone misses a rewrite of the same length. A
/// write within the filesystem's timestamp granularity of the hand-off is not seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    size: u64,
    changed: Option<(i64, i64)>,
}

impl FileStamp {
    /// Whether the file is as it was at `earlier`. An unreadable change time never matches.
    pub fn unchanged_since(&self, earlier: &FileStamp) -> bool {
        self.changed.is_some() && self == earlier
    }

    pub fn of(meta: &std::fs::Metadata) -> Self {
        // ctime rather than mtime: a tool that restores mtime (cp -p, tar, rsync -t) cannot set it.
        #[cfg(unix)]
        let changed = {
            use std::os::unix::fs::MetadataExt;
            Some((meta.ctime(), meta.ctime_nsec()))
        };
        #[cfg(not(unix))]
        let changed = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| (d.as_secs() as i64, d.subsec_nanos() as i64));
        Self { size: meta.len(), changed }
    }
}

pub struct VolumeState {
    pub mount: VolumeMount,
    pub local_dir: PathBuf,
    pub manifest: HashMap<String, FileEntry>,
    pub symlinks: HashMap<String, String>,
    /// Stamp of each pulled file as the job received it, keyed like `manifest`.
    pub stamps: HashMap<String, FileStamp>,
}

pub struct DownloadStats {
    pub total_files: usize,
    pub from_cache: usize,
    pub downloaded: usize,
}

pub struct SyncStats {
    pub new_size_bytes: u64,
    pub file_count: usize,
    pub uploaded: usize,
    pub skipped: usize,
    pub deleted: usize,
}

pub fn validate_volume_name(name: &str) -> Result<(), String> {
    if name.contains("..") {
        return Err(format!(
            "Volume name '{}' contains '..' which is not allowed",
            name
        ));
    }
    if !VALID_VOLUME_NAME_RE.is_match(name) {
        return Err(format!(
            "Volume name '{}' is invalid. Names must be 2-255 characters, \
             start and end with alphanumeric, and contain only alphanumeric, '.', '_', or '-'",
            name
        ));
    }
    Ok(())
}

const ALLOWED_ABSOLUTE_PREFIXES: &[&str] = &["/tmp/", "/mnt/", "/opt/", "/home/", "/data/"];

const MAX_VOLUME_TARGET_LEN: usize = 512;

/// A target is held to a plain path: ASCII letters, digits, `.`, `_`, `-` and `/`
/// separators, with no empty, `.` or `..` segments.
pub fn validate_volume_target(target: &str) -> Result<(), String> {
    if target.is_empty() || target.len() > MAX_VOLUME_TARGET_LEN {
        return Err(format!(
            "Volume target must be 1-{MAX_VOLUME_TARGET_LEN} characters long"
        ));
    }
    if let Some(c) = target
        .chars()
        .find(|c| !(c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-')))
    {
        return Err(format!(
            "Volume target {target:?} contains {c:?}: only ASCII letters, digits, '/', '.', '_' and '-' are allowed"
        ));
    }
    let segments = target.strip_prefix('/').unwrap_or(target).split('/');
    for seg in segments {
        if seg == ".." {
            return Err(format!(
                "Volume target '{target}' contains '..' segments which is not allowed"
            ));
        }
        if seg.is_empty() || seg == "." {
            return Err(format!(
                "Volume target '{target}' must not contain empty or '.' path segments (no '//' or './')"
            ));
        }
    }
    if target.starts_with('/')
        && !ALLOWED_ABSOLUTE_PREFIXES
            .iter()
            .any(|p| target.starts_with(p))
    {
        return Err(format!(
            "Volume target '{target}' must be a relative path or start with one of: {}",
            ALLOWED_ABSOLUTE_PREFIXES.join(", ")
        ));
    }
    if target.starts_with('/') {
        let worker_dir = windmill_common::worker::WINDMILL_DIR.as_str();
        let worker_dir_canon = std::fs::canonicalize(worker_dir)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| worker_dir.to_string());
        if overlaps_dir(target, worker_dir) || overlaps_dir(target, &worker_dir_canon) {
            return Err(format!(
                "Volume target '{target}' must not be inside or contain the worker directory {worker_dir}"
            ));
        }
    }
    Ok(())
}

/// Whether `path` is `dir` or lies under it.
fn under_dir(path: &str, dir: &str) -> bool {
    path.strip_prefix(dir)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Whether `a` and `b` are the same path or one lies under the other.
fn overlaps_dir(a: &str, b: &str) -> bool {
    under_dir(a, b) || under_dir(b, a)
}

/// Quote a string as an nsjail (protobuf text format) string literal, with the same
/// output as `proto_str` in windmill-worker.
pub fn nsjail_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for &b in s.as_bytes() {
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            b'{' | b'}' => out.push_str(&format!("\\{b:03o}")),
            0x20..=0x7e => out.push(b as char),
            _ => out.push_str(&format!("\\{b:03o}")),
        }
    }
    out.push('"');
    out
}

/// Where a target is mounted in the jail: an absolute target as is, a relative one under the
/// directory the job's language runs its scripts from.
pub fn volume_mount_destination(target: &str, language: ScriptLang) -> String {
    if target.starts_with('/') {
        return target.to_string();
    }
    let cwd = match language {
        ScriptLang::Bun | ScriptLang::Bunnative | ScriptLang::Nativets => "/tmp/bun",
        ScriptLang::Deno => "/tmp/deno",
        _ => "/tmp",
    };
    format!("{cwd}/{target}")
}

/// Where a same-worker flow's shared folder is mounted for a job of `language`. Bun's run
/// config rewrites every `/tmp/shared` of the mounts it is given to its own folder (`/tmp/bun`
/// or `/tmp/nodejs`), so for Bun a volume under any of the three lands in the shared folder.
pub fn shared_folder_destinations(language: ScriptLang) -> &'static [&'static str] {
    match language {
        ScriptLang::Deno => &[],
        ScriptLang::Go => &["/tmp/go/shared"],
        ScriptLang::Bun | ScriptLang::Bunnative | ScriptLang::Nativets => {
            &["/tmp/bun/shared", "/tmp/nodejs/shared", "/tmp/shared"]
        }
        _ => &["/tmp/shared"],
    }
}

/// Refuses a target mounted at or under the job's shared folder, whose content earlier flow
/// steps may have written: the mount destination would be resolved through it.
/// `has_shared_folder` is whether the job's working directory holds that folder.
pub fn check_shared_folder_targets(
    mounts: &[VolumeMount],
    language: ScriptLang,
    has_shared_folder: bool,
) -> Result<(), String> {
    if !has_shared_folder {
        return Ok(());
    }
    for v in mounts {
        let dst = volume_mount_destination(&v.target, language);
        if let Some(shared) = shared_folder_destinations(language)
            .iter()
            .find(|shared| under_dir(&dst, shared))
        {
            return Err(format!(
                "Volume target '{}' is in {shared}, the job's shared folder: choose another path",
                v.target
            ));
        }
    }
    Ok(())
}

pub fn validate_volume_mounts(mounts: &[VolumeMount], language: ScriptLang) -> Result<(), String> {
    if mounts.len() > MAX_VOLUMES_PER_JOB {
        return Err(format!(
            "Too many volume mounts ({}, max {})",
            mounts.len(),
            MAX_VOLUMES_PER_JOB
        ));
    }
    let mut seen_names = HashSet::new();
    let mut seen_targets = HashSet::new();
    for v in mounts {
        if !seen_names.insert(&v.name) {
            return Err(format!("Duplicate volume name: '{}'", v.name));
        }
        if !seen_targets.insert(&v.target) {
            return Err(format!("Duplicate volume target: '{}'", v.target));
        }
    }
    // A volume mounted inside another would be placed through the outer volume's content,
    // links included.
    for (i, a) in mounts.iter().enumerate() {
        for b in &mounts[i + 1..] {
            if overlaps_dir(
                &volume_mount_destination(&a.target, language),
                &volume_mount_destination(&b.target, language),
            ) {
                return Err(format!(
                    "Volume targets '{}' and '{}' are nested: a volume cannot be mounted inside \
                     another",
                    a.target, b.target
                ));
            }
        }
    }
    Ok(())
}

pub fn interpolate_volume_name(
    name: &str,
    args: Option<&HashMap<String, Box<serde_json::value::RawValue>>>,
    workspace_id: &str,
) -> String {
    let name = name.replace("$workspace", workspace_id);
    if !name.contains("$args[") {
        return name;
    }
    let Some(args) = args else {
        return name;
    };
    let mut result = name.clone();
    for cap in ARGS_INTERPOLATION_RE.captures_iter(&name) {
        let full_match = cap.get(0).unwrap().as_str();
        let arg_name = cap.get(1).unwrap().as_str();
        let arg_value = if arg_name.contains('.') {
            let parts: Vec<&str> = arg_name.split('.').collect();
            let root = parts[0];
            let mut value = args
                .get(root)
                .map(|x| x.get().to_string())
                .unwrap_or_default();
            for part in parts.iter().skip(1) {
                if let Ok(obj) = serde_json::from_str::<serde_json::Value>(&value) {
                    value = obj
                        .get(part)
                        .map(|v| v.to_string())
                        .unwrap_or_default()
                        .to_string();
                } else {
                    value = String::new();
                    break;
                }
            }
            value.trim_matches('"').to_string()
        } else {
            args.get(arg_name)
                .map(|x| x.get().trim_matches('"').to_string())
                .unwrap_or_default()
        };
        result = result.replace(full_match, &arg_value);
    }
    result
}

/// PHP's opening tag, which is case-insensitive and may be followed by code.
fn is_php_open_tag(trimmed_line: &str) -> bool {
    trimmed_line
        .get(..5)
        .is_some_and(|p| p.eq_ignore_ascii_case("<?php"))
}

/// `ro` glued to `volume:` (`volume:ro <name> <target>`) marks a read-only mount. With a space
/// after the colon, `ro` is a volume's name: `volume: ro /tmp/x` mounts the volume `ro`.
pub fn split_read_only_flag(after_colon: &str) -> (bool, &str) {
    match after_colon.strip_prefix("ro") {
        Some(rest) if rest.starts_with(char::is_whitespace) => (true, rest),
        _ => (false, after_colon),
    }
}

/// Scans the leading comment block for `<prefix> volume: <name> <target>` lines,
/// stopping at the first line that is neither blank nor a comment. A PHP script
/// opens with `<?php`, which is not a comment, so that line is skipped like a blank
/// one; otherwise the block would end before reaching any annotation. The whole line
/// goes, since the tag may carry code (`<?php declare(strict_types=1);`) — so an
/// annotation must sit on its own line, below the opener.
///
/// A language without a line-comment prefix has no annotations: an empty prefix would make
/// every line part of the comment block.
pub fn parse_volume_annotations(content: &str, comment_prefix: &str) -> Vec<VolumeMount> {
    let mut volumes = Vec::new();
    if comment_prefix.is_empty() {
        return volumes;
    }
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || is_php_open_tag(trimmed) {
            continue;
        }
        if !trimmed.starts_with(comment_prefix) {
            break;
        }
        let after_prefix = trimmed[comment_prefix.len()..].trim();
        if let Some(rest) = after_prefix.strip_prefix("volume:") {
            let (read_only, rest) = split_read_only_flag(rest);
            let mut parts = rest.trim().splitn(2, char::is_whitespace);
            if let (Some(name), Some(target)) = (parts.next(), parts.next()) {
                let name = name.trim();
                let target = target.trim();
                // `/tmp/data/` names the same directory as `/tmp/data`; `/` alone is kept for
                // validation to refuse.
                let target = match target.trim_end_matches('/') {
                    "" => target,
                    trimmed => trimmed,
                };
                if !name.is_empty() && !target.is_empty() {
                    volumes.push(VolumeMount {
                        name: name.to_string(),
                        target: target.to_string(),
                        read_only,
                    });
                }
            }
        }
    }
    volumes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_empty_prefix_has_no_annotations() {
        let content = "volume: mydata /tmp/data\nvars:\n  volume: other /tmp/other";
        assert!(parse_volume_annotations(content, "").is_empty());
    }

    #[test]
    fn parse_python_single_volume() {
        let content = "# volume: mydata /tmp/data\ndef main():\n    pass";
        let result = parse_volume_annotations(content, "#");
        assert_eq!(
            result,
            vec![VolumeMount {
                name: "mydata".to_string(),
                target: "/tmp/data".to_string(),
                read_only: false
            }]
        );
    }

    #[test]
    fn parse_typescript_single_volume() {
        let content = "// volume: mydata /tmp/data\nexport function main() {}";
        let result = parse_volume_annotations(content, "//");
        assert_eq!(
            result,
            vec![VolumeMount {
                name: "mydata".to_string(),
                target: "/tmp/data".to_string(),
                read_only: false
            }]
        );
    }

    #[test]
    fn parse_php_volume_after_open_tag() {
        let content =
            "<?php declare(strict_types=1);\n\n// volume: mydata /tmp/data\nfunction main() {}";
        let result = parse_volume_annotations(content, "//");
        assert_eq!(
            result,
            vec![VolumeMount {
                name: "mydata".to_string(),
                target: "/tmp/data".to_string(),
                read_only: false
            }]
        );
    }

    #[test]
    fn parse_multiple_volumes() {
        let content = "# volume: data1 /tmp/data1\n# volume: data2 /tmp/data2\n# volume: models /opt/models\ndef main():\n    pass";
        let result = parse_volume_annotations(content, "#");
        assert_eq!(
            result,
            vec![
                VolumeMount {
                    name: "data1".to_string(),
                    target: "/tmp/data1".to_string(),
                    read_only: false
                },
                VolumeMount {
                    name: "data2".to_string(),
                    target: "/tmp/data2".to_string(),
                    read_only: false
                },
                VolumeMount {
                    name: "models".to_string(),
                    target: "/opt/models".to_string(),
                    read_only: false
                },
            ]
        );
    }

    #[test]
    fn parse_mixed_annotations_and_volumes() {
        let content = "# sandbox\n# volume: mydata /tmp/data\ndef main():\n    pass";
        let result = parse_volume_annotations(content, "#");
        assert_eq!(
            result,
            vec![VolumeMount {
                name: "mydata".to_string(),
                target: "/tmp/data".to_string(),
                read_only: false
            }]
        );
    }

    #[test]
    fn parse_read_only_volume() {
        let content = "# volume:ro models /opt/models\n# volume: ro /tmp/ro\n# volume:robots /tmp/r\ndef main():\n    pass";
        let result = parse_volume_annotations(content, "#");
        assert_eq!(
            result,
            vec![
                VolumeMount {
                    name: "models".to_string(),
                    target: "/opt/models".to_string(),
                    read_only: true,
                },
                VolumeMount {
                    name: "ro".to_string(),
                    target: "/tmp/ro".to_string(),
                    read_only: false
                },
                VolumeMount {
                    name: "robots".to_string(),
                    target: "/tmp/r".to_string(),
                    read_only: false,
                },
            ]
        );
    }

    #[test]
    fn parse_no_volumes() {
        let content = "# sandbox\ndef main():\n    pass";
        let result = parse_volume_annotations(content, "#");
        assert!(result.is_empty());
    }

    #[test]
    fn parse_empty_content() {
        let result = parse_volume_annotations("", "#");
        assert!(result.is_empty());
    }

    #[test]
    fn parse_stops_at_non_comment_line() {
        let content =
            "# volume: data1 /tmp/data1\ndef main():\n    # volume: data2 /tmp/data2\n    pass";
        let result = parse_volume_annotations(content, "#");
        assert_eq!(
            result,
            vec![VolumeMount {
                name: "data1".to_string(),
                target: "/tmp/data1".to_string(),
                read_only: false
            }]
        );
    }

    #[test]
    fn parse_skips_blank_lines_in_header() {
        let content =
            "# volume: data1 /tmp/data1\n\n# volume: data2 /tmp/data2\ndef main():\n    pass";
        let result = parse_volume_annotations(content, "#");
        assert_eq!(
            result,
            vec![
                VolumeMount {
                    name: "data1".to_string(),
                    target: "/tmp/data1".to_string(),
                    read_only: false
                },
                VolumeMount {
                    name: "data2".to_string(),
                    target: "/tmp/data2".to_string(),
                    read_only: false
                },
            ]
        );
    }

    #[test]
    fn parse_ignores_malformed_volume_lines() {
        let content =
            "# volume:\n# volume: onlyname\n# volume: good /tmp/good\ndef main():\n    pass";
        let result = parse_volume_annotations(content, "#");
        assert_eq!(
            result,
            vec![VolumeMount {
                name: "good".to_string(),
                target: "/tmp/good".to_string(),
                read_only: false
            }]
        );
    }

    #[test]
    fn parse_extra_whitespace() {
        let content = "#   volume:   mydata   /tmp/data  \ndef main():\n    pass";
        let result = parse_volume_annotations(content, "#");
        assert_eq!(
            result,
            vec![VolumeMount {
                name: "mydata".to_string(),
                target: "/tmp/data".to_string(),
                read_only: false
            }]
        );
    }

    #[test]
    fn parse_target_with_spaces_in_path() {
        let content = "// volume: mydata /tmp/my data dir\nexport function main() {}";
        let result = parse_volume_annotations(content, "//");
        assert_eq!(
            result,
            vec![VolumeMount {
                name: "mydata".to_string(),
                target: "/tmp/my data dir".to_string(),
                read_only: false,
            }]
        );
    }

    #[test]
    fn parse_volume_with_dashes_and_underscores() {
        let content = "# volume: my-data_v2 /tmp/data\ndef main():\n    pass";
        let result = parse_volume_annotations(content, "#");
        assert_eq!(
            result,
            vec![VolumeMount {
                name: "my-data_v2".to_string(),
                target: "/tmp/data".to_string(),
                read_only: false
            }]
        );
    }

    #[test]
    fn interpolate_workspace() {
        let name = "$workspace-data";
        let result = interpolate_volume_name(name, None, "my_ws");
        assert_eq!(result, "my_ws-data");
    }

    #[test]
    fn interpolate_args_simple() {
        let mut args = HashMap::new();
        args.insert(
            "env".to_string(),
            serde_json::value::RawValue::from_string("\"prod\"".to_string()).unwrap(),
        );
        let result = interpolate_volume_name("data-$args[env]", Some(&args), "ws");
        assert_eq!(result, "data-prod");
    }

    #[test]
    fn interpolate_args_and_workspace() {
        let mut args = HashMap::new();
        args.insert(
            "env".to_string(),
            serde_json::value::RawValue::from_string("\"staging\"".to_string()).unwrap(),
        );
        let result = interpolate_volume_name("$workspace-$args[env]-cache", Some(&args), "acme");
        assert_eq!(result, "acme-staging-cache");
    }

    #[test]
    fn interpolate_no_placeholders() {
        let result = interpolate_volume_name("plain-name", None, "ws");
        assert_eq!(result, "plain-name");
    }

    #[test]
    fn interpolate_missing_arg() {
        let args = HashMap::new();
        let result = interpolate_volume_name("data-$args[missing]", Some(&args), "ws");
        assert_eq!(result, "data-");
    }

    #[test]
    fn interpolate_nested_arg() {
        let mut args = HashMap::new();
        args.insert(
            "config".to_string(),
            serde_json::value::RawValue::from_string(
                r#"{"env": "prod", "region": "us-east"}"#.to_string(),
            )
            .unwrap(),
        );
        let result = interpolate_volume_name(
            "data-$args[config.env]-$args[config.region]",
            Some(&args),
            "ws",
        );
        assert_eq!(result, "data-prod-us-east");
    }

    #[test]
    fn parse_wrong_prefix_returns_empty() {
        let content = "# volume: mydata /tmp/data\ndef main():\n    pass";
        let result = parse_volume_annotations(content, "//");
        assert!(result.is_empty());
    }

    #[test]
    fn parse_relative_path() {
        let content = "// volume: agent-memory .claude\nexport function main() {}";
        let result = parse_volume_annotations(content, "//");
        assert_eq!(
            result,
            vec![VolumeMount {
                name: "agent-memory".to_string(),
                target: ".claude".to_string(),
                read_only: false
            }]
        );
    }

    #[test]
    fn parse_relative_nested_path() {
        let content = "# volume: data data/models\ndef main():\n    pass";
        let result = parse_volume_annotations(content, "#");
        assert_eq!(
            result,
            vec![VolumeMount {
                name: "data".to_string(),
                target: "data/models".to_string(),
                read_only: false
            }]
        );
    }

    #[test]
    fn validate_valid_names() {
        assert!(validate_volume_name("mydata").is_ok());
        assert!(validate_volume_name("my-data_v2").is_ok());
        assert!(validate_volume_name("acme-staging-cache").is_ok());
        assert!(validate_volume_name("a1").is_ok());
        assert!(validate_volume_name("data.v2").is_ok());
        assert!(validate_volume_name("A0").is_ok());
    }

    #[test]
    fn validate_rejects_path_traversal() {
        assert!(validate_volume_name("../other-workspace").is_err());
        assert!(validate_volume_name("data/../secrets").is_err());
        assert!(validate_volume_name("a..b").is_err());
    }

    #[test]
    fn validate_rejects_special_start_end() {
        assert!(validate_volume_name("-data").is_err());
        assert!(validate_volume_name("data-").is_err());
        assert!(validate_volume_name(".data").is_err());
        assert!(validate_volume_name("data.").is_err());
        assert!(validate_volume_name("_data").is_err());
    }

    #[test]
    fn validate_rejects_path_separators() {
        assert!(validate_volume_name("data/secrets").is_err());
        assert!(validate_volume_name("data\\secrets").is_err());
    }

    #[test]
    fn validate_rejects_too_short() {
        assert!(validate_volume_name("").is_err());
        assert!(validate_volume_name("a").is_err());
    }

    #[test]
    fn validate_rejects_too_long() {
        let long_name = format!("a{}a", "b".repeat(254));
        assert!(validate_volume_name(&long_name).is_err());
    }

    #[test]
    fn validate_rejects_spaces_and_special() {
        assert!(validate_volume_name("my data").is_err());
        assert!(validate_volume_name("my@data").is_err());
        assert!(validate_volume_name("my$data").is_err());
    }

    #[test]
    fn validate_target_allows_relative() {
        assert!(validate_volume_target("data").is_ok());
        assert!(validate_volume_target("data/models").is_ok());
        assert!(validate_volume_target(".claude").is_ok());
    }

    #[test]
    fn validate_target_allows_safe_absolute() {
        assert!(validate_volume_target("/tmp/data").is_ok());
        assert!(validate_volume_target("/mnt/data").is_ok());
        assert!(validate_volume_target("/opt/models").is_ok());
        assert!(validate_volume_target("/home/user/data").is_ok());
        assert!(validate_volume_target("/data/cache").is_ok());
    }

    #[test]
    fn validate_target_rejects_dangerous_absolute() {
        assert!(validate_volume_target("/etc/passwd").is_err());
        assert!(validate_volume_target("/proc/self").is_err());
        assert!(validate_volume_target("/sys/fs").is_err());
        assert!(validate_volume_target("/dev/null").is_err());
        assert!(validate_volume_target("/usr/bin").is_err());
        assert!(validate_volume_target("/var/log").is_err());
    }

    #[test]
    fn validate_target_rejects_worker_dir() {
        let worker_dir = windmill_common::worker::WINDMILL_DIR.as_str();
        assert!(validate_volume_target(worker_dir).is_err());
        assert!(validate_volume_target(&format!("{worker_dir}/cache/python_3_12")).is_err());
        assert!(overlaps_dir("/tmp", "/tmp/windmill"));
        assert!(overlaps_dir("/tmp/windmill/cache", "/tmp/windmill"));
        assert!(!overlaps_dir("/tmp/windmill2", "/tmp/windmill"));
        assert!(validate_volume_target("/tmp/windmill-data").is_ok());
    }

    #[test]
    fn validate_target_rejects_traversal() {
        assert!(validate_volume_target("../../etc").is_err());
        assert!(validate_volume_target("data/../../../etc").is_err());
        assert!(validate_volume_target("/tmp/../etc/passwd").is_err());
    }

    #[test]
    fn validate_target_accepts_only_plain_paths() {
        assert!(validate_volume_target("/tmp/my-data_v2.0/cache").is_ok());
        for target in [
            "/tmp/a\"b",
            "/tmp/a}b",
            "/tmp/a b",
            "/tmp/a\tb",
            "/tmp/a\nb",
            "/tmp/a\\b",
            "/tmp/é",
            "/tmp//a",
            "/tmp/./a",
            "/tmp/a/",
            "/tmp/",
            "",
        ] {
            assert!(validate_volume_target(target).is_err(), "{target:?}");
        }
        assert!(validate_volume_target(&format!("/tmp/{}", "a".repeat(600))).is_err());
    }

    #[test]
    fn nsjail_str_encodes_quotes_braces_and_newlines() {
        assert_eq!(nsjail_str("/tmp/data"), "\"/tmp/data\"");
        assert_eq!(nsjail_str("a\"b{c}\n"), "\"a\\\"b\\173c\\175\\n\"");
    }

    #[test]
    fn validate_mounts_rejects_too_many() {
        let mounts: Vec<VolumeMount> = (0..11)
            .map(|i| VolumeMount {
                name: format!("v{:02}", i),
                target: format!("t{}", i),
                read_only: false,
            })
            .collect();
        assert!(validate_volume_mounts(&mounts, ScriptLang::Python3).is_err());
    }

    #[test]
    fn validate_mounts_rejects_duplicate_name() {
        let mounts = vec![
            VolumeMount {
                name: "data".to_string(),
                target: "/tmp/a".to_string(),
                read_only: false,
            },
            VolumeMount {
                name: "data".to_string(),
                target: "/tmp/b".to_string(),
                read_only: false,
            },
        ];
        assert!(validate_volume_mounts(&mounts, ScriptLang::Python3).is_err());
    }

    #[test]
    fn validate_mounts_rejects_duplicate_target() {
        let mounts = vec![
            VolumeMount {
                name: "v1".to_string(),
                target: "/tmp/data".to_string(),
                read_only: false,
            },
            VolumeMount {
                name: "v2".to_string(),
                target: "/tmp/data".to_string(),
                read_only: false,
            },
        ];
        assert!(validate_volume_mounts(&mounts, ScriptLang::Python3).is_err());
    }

    #[test]
    fn validate_mounts_rejects_nested_targets() {
        let mount = |name: &str, target: &str| VolumeMount {
            name: name.to_string(),
            target: target.to_string(),
            read_only: false,
        };
        let nested = [
            ("/mnt/data", "/mnt/data/cache"),
            ("data", "data/cache"),
            ("/tmp/data", "data/cache"),
        ];
        for (outer, inner) in nested {
            let mounts = vec![mount("v1", inner), mount("v2", outer)];
            assert!(
                validate_volume_mounts(&mounts, ScriptLang::Python3).is_err(),
                "{outer} {inner}"
            );
        }
        let siblings = vec![mount("v1", "/mnt/data"), mount("v2", "/mnt/data2")];
        assert!(validate_volume_mounts(&siblings, ScriptLang::Python3).is_ok());
    }

    #[test]
    fn relative_targets_resolve_under_the_language_working_directory() {
        let mount = |name: &str, target: &str| VolumeMount {
            name: name.to_string(),
            target: target.to_string(),
            read_only: false,
        };
        for language in [
            ScriptLang::Python3,
            ScriptLang::Bun,
            ScriptLang::Deno,
            ScriptLang::Go,
        ] {
            for other in ["bun", "deno", "go"] {
                let mounts = vec![mount("v1", "data"), mount("v2", other)];
                assert!(
                    validate_volume_mounts(&mounts, language).is_ok(),
                    "{language:?} {other}"
                );
            }
        }
        let bun_and_absolute = vec![mount("v1", "data"), mount("v2", "/tmp/bun/data/cache")];
        assert!(validate_volume_mounts(&bun_and_absolute, ScriptLang::Bun).is_err());
        assert!(validate_volume_mounts(&bun_and_absolute, ScriptLang::Python3).is_ok());
    }

    #[test]
    fn shared_folder_targets_depend_on_language_and_flow() {
        let check = |target: &str, language: ScriptLang, shared: bool| {
            let mounts = [VolumeMount {
                name: "v1".to_string(),
                target: target.to_string(),
                read_only: false,
            }];
            check_shared_folder_targets(&mounts, language, shared)
        };
        assert!(check("shared", ScriptLang::Python3, false).is_ok());
        assert!(check("shared", ScriptLang::Python3, true).is_err());
        assert!(check("/tmp/shared/x", ScriptLang::Python3, true).is_err());
        assert!(check("shared-data", ScriptLang::Python3, true).is_ok());
        assert!(check("shared/x", ScriptLang::Bun, true).is_err());
        assert!(check("/tmp/shared/x", ScriptLang::Bun, true).is_err());
        assert!(check("go/shared/x", ScriptLang::Go, true).is_err());
        assert!(check("shared", ScriptLang::Go, true).is_ok());
        assert!(check("shared", ScriptLang::Deno, true).is_ok());
    }

    #[test]
    fn parse_target_trailing_slash_is_trimmed() {
        let content = "# volume: data /tmp/data/\n# volume: cache models//\n# volume: root /\n";
        let targets: Vec<String> = parse_volume_annotations(content, "#")
            .into_iter()
            .map(|v| v.target)
            .collect();
        assert_eq!(targets, ["/tmp/data", "models", "/"]);
        assert!(validate_volume_target(&targets[0]).is_ok());
        assert!(validate_volume_target(&targets[2]).is_err());
    }

    #[test]
    fn validate_mounts_ok() {
        let mounts = vec![
            VolumeMount { name: "v1".to_string(), target: "/tmp/a".to_string(), read_only: false },
            VolumeMount { name: "v2".to_string(), target: "/tmp/b".to_string(), read_only: false },
        ];
        assert!(validate_volume_mounts(&mounts, ScriptLang::Python3).is_ok());
    }
}
