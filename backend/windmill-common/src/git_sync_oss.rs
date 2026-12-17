#[cfg(feature = "private")]
#[allow(unused)]
pub use crate::git_sync_ee::*;
#[cfg(not(all(feature = "private", feature = "enterprise")))]
use sqlx::{Pool, Postgres};
use url::Url;

/// Gated on the pair to match [`with_stored_credential`] below, whose callers
/// reach it through this facade un-gated and so depend on it. Nothing routes
/// here today (the one caller imports the enterprise item directly), so this is
/// for uniformity: the next plain caller would otherwise find no definition
/// under `private` without `enterprise`.
#[cfg(not(all(feature = "private", feature = "enterprise")))]
pub async fn get_github_app_token_internal(
    _db: &Pool<Postgres>,
    _job_token: &str,
    _repo_url: Option<&str>,
) -> crate::error::Result<String> {
    return Err(crate::error::Error::BadRequest(
        "Github app authentication is not available on the open source build".to_string(),
    ));
}

/// Server-held git credentials are an enterprise feature, so on this build a
/// repository URL authenticates with whatever it already carries.
///
/// Gated on the pair rather than on `private` alone: `private` does not imply
/// `enterprise`, and the callers are plain (no `#[cfg]`), so a build with one
/// and not the other would find neither this nor the enterprise definition.
#[cfg(not(all(feature = "private", feature = "enterprise")))]
pub async fn with_stored_credential(
    _db: &Pool<Postgres>,
    _w_id: &str,
    url: String,
) -> crate::error::Result<String> {
    Ok(url)
}

lazy_static::lazy_static! {
    /// Matches a `user:password@` (or `user@`) userinfo component right after the URL scheme.
    static ref GIT_URL_USERINFO_RE: regex::Regex =
        regex::Regex::new(r"://[^/@]+@").unwrap();
}

/// Strip embedded credentials (the `user:password@` userinfo component) from a git URL so it can be
/// safely included in error messages and logs. Falls back to a regex when the URL does not parse.
pub fn sanitize_git_url(url: &str) -> String {
    if let Ok(mut parsed) = Url::parse(url) {
        if !parsed.username().is_empty() || parsed.password().is_some() {
            // These setters only fail for cannot-be-a-base URLs, in which case we keep the parsed
            // string as-is and let the regex fallback below handle stripping.
            let _ = parsed.set_username("");
            let _ = parsed.set_password(None);
        }
        return GIT_URL_USERINFO_RE
            .replace(parsed.as_str(), "://***@")
            .into_owned();
    }
    GIT_URL_USERINFO_RE.replace(url, "://***@").into_owned()
}

/// Validate a user-supplied git remote URL before it is handed to `git` (`clone`,
/// `ls-remote`, `remote add`, `fetch`, ...). Two classes of abuse are rejected:
///  - Argument injection: a URL that git parses as a command-line option (e.g.
///    `--upload-pack=<cmd>`) turns `git ls-remote <url> HEAD` into arbitrary command
///    execution on the worker host, outside any job sandbox.
///  - Dangerous transports: git's remote-helper syntax (`ext::sh -c ...`, `fd::...`) runs
///    arbitrary programs, and `file://` / local paths read host files — both escape the
///    intended network-only fetch.
///
/// Only the standard network transports are allowed: `http(s)`, `ssh`, `git`, and the
/// scp-like `[user@]host:path` shorthand. Validation is transport-syntax based (not git
/// version dependent) so it holds regardless of git's own option/protocol handling.
pub fn validate_git_repo_url(url: &str) -> crate::error::Result<()> {
    let reject =
        |msg: &str| crate::error::Error::BadRequest(format!("Invalid git repository URL: {msg}"));

    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err(reject("the URL is empty"));
    }
    // Leading '-' makes git parse the URL as an option (argument injection).
    if trimmed.starts_with('-') {
        return Err(reject("the URL must not start with '-'"));
    }
    // `<helper>::<address>` remote-helper transports execute arbitrary programs.
    if trimmed.contains("::") {
        return Err(reject("remote-helper transports (`::`) are not allowed"));
    }

    if let Some((scheme, _rest)) = trimmed.split_once("://") {
        // A real scheme is ASCII-alnum plus `+ - .` and holds no slash (a slash means the
        // `://` came from the path, so there is no scheme and this is not a valid URL).
        let is_scheme = !scheme.is_empty()
            && !scheme.contains('/')
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        if !is_scheme {
            return Err(reject("malformed URL scheme"));
        }
        match scheme.to_ascii_lowercase().as_str() {
            "http" | "https" | "ssh" | "git" => Ok(()),
            other => Err(reject(&format!(
                "scheme `{other}` is not allowed (use http(s), ssh, or git)"
            ))),
        }
    } else {
        // No scheme: accept only the scp-like `[user@]host:path` shorthand. The host (the
        // part before the first `:`) must be non-empty and slash-free; a slash there means a
        // local path (`./repo`, `/abs/repo`), and a single-letter host is a Windows drive.
        let Some((host, _path)) = trimmed.split_once(':') else {
            return Err(reject(
                "local paths are not allowed; use an http(s), ssh, or git URL",
            ));
        };
        let bad_host = host.is_empty()
            || host.contains('/')
            || (host.len() == 1 && host.chars().all(|c| c.is_ascii_alphabetic()));
        if bad_host {
            return Err(reject(
                "local paths are not allowed; use an http(s), ssh, or git URL",
            ));
        }
        Ok(())
    }
}

pub fn prepend_token_to_github_url(
    github_url: &str,
    installation_token: &str,
) -> crate::error::Result<String> {
    let url = Url::parse(github_url)?;

    let host = url.host_str().ok_or_else(|| {
        crate::error::Error::BadRequest("Invalid GitHub URL: no host".to_string())
    })?;

    Ok(format!(
        "https://x-access-token:{}@{}{}",
        installation_token,
        host,
        url.path()
    ))
}

/// Make the URL an admin just saved on an app-backed `git_repository`
/// resource the only repository the GitHub App installation serves non-admins
/// through it, or revoke it when the save names none. Run in the admin's write
/// transaction, after a write that carries the value, so the approval commits
/// with the value it approves and no later write can be overtaken by it.
///
/// Only a literal URL is approved. A `$var:` resolves to whatever its owner
/// sets, which the admin never saw, so such a resource stays admin-only.
pub async fn approve_github_app_repo(
    tx: &mut sqlx::PgConnection,
    w_id: &str,
    path: &str,
) -> crate::error::Result<()> {
    sqlx::query!(
        "DELETE FROM github_app_repo_approval WHERE workspace_id = $1 AND path = $2",
        w_id,
        path
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "INSERT INTO github_app_repo_approval (workspace_id, path, url)
         SELECT workspace_id, path, value->>'url' FROM resource
         WHERE workspace_id = $1 AND path = $2
           AND value->'is_github_app' = 'true'::jsonb
           AND left(value->>'url', 1) <> '$'",
        w_id,
        path
    )
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// Validates a git branch/ref name before it is passed to git.
pub fn validate_git_ref(ref_name: &str) -> crate::error::Result<()> {
    use crate::error::Error;
    let ref_name = ref_name.trim();
    if ref_name.is_empty() {
        return Err(Error::BadRequest("Git ref cannot be empty".to_string()));
    }
    if ref_name.starts_with('-') {
        return Err(Error::BadRequest(
            "Git ref cannot start with '-'".to_string(),
        ));
    }
    if ref_name.contains('\0')
        || ref_name.contains('\n')
        || ref_name.contains('\r')
        || ref_name.contains("..")
        || ref_name.contains("@{")
        || ref_name.ends_with('.')
        || ref_name.ends_with('/')
        || ref_name.contains("//")
    {
        return Err(Error::BadRequest(
            "Git ref contains invalid characters or patterns".to_string(),
        ));
    }
    Ok(())
}

/// Default for [`git_sync_commit_message_max_chars`]. Git sync scripts before
/// argument lists pass the whole message as one command-line argument, which
/// Linux caps at 128 KiB: 20 000 characters stays below it in any encoding.
pub const GIT_SYNC_MESSAGE_MAX_CHARS: usize = 20_000;

/// Longest deployment message a git sync commit keeps, in characters:
/// `GIT_SYNC_COMMIT_MESSAGE_MAX_CHARS` or [`GIT_SYNC_MESSAGE_MAX_CHARS`].
pub fn git_sync_commit_message_max_chars() -> usize {
    lazy_static::lazy_static! {
        static ref MAX: usize = std::env::var("GIT_SYNC_COMMIT_MESSAGE_MAX_CHARS")
            .ok()
            .and_then(|v| v.parse().ok())
            .filter(|n| *n > 0)
            .unwrap_or(GIT_SYNC_MESSAGE_MAX_CHARS);
    }
    *MAX
}

/// The commit message of a deployment as written, `\r\n` made `\n`. A message
/// longer than [`git_sync_commit_message_max_chars`] is cut there and ends with
/// a line saying so.
pub fn git_sync_commit_text(msg: &str) -> String {
    let max = git_sync_commit_message_max_chars();
    let msg = msg.replace("\r\n", "\n");
    match msg.char_indices().nth(max) {
        None => msg,
        Some((cut, _)) => format!(
            "{}\n\n[deployment message cut at {max} characters; set \
             GIT_SYNC_COMMIT_MESSAGE_MAX_CHARS to keep more]",
            &msg[..cut]
        ),
    }
}

/// [`git_sync_commit_text`] for git sync scripts that build the commit command
/// line from it inside double quotes: control characters other than line
/// breaks and tabs become spaces, and `"`, `` ` ``, `$` and `\` become
/// look-alikes. Scripts that take the message as one argument read
/// [`git_sync_commit_text`] instead.
pub fn git_sync_commit_message(msg: &str) -> String {
    git_sync_commit_text(msg)
        .chars()
        .map(|c| match c {
            '\n' | '\t' => c,
            '"' | '`' => '\'',
            '$' => '\u{FF04}',
            '\\' => '/',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect()
}

fn git_sync_input_error(what: &str, value: &str, rule: &str) -> crate::error::Error {
    crate::error::Error::BadRequest(format!(
        "Git sync cannot use the {what} '{}': {rule}",
        value.escape_default()
    ))
}

/// Characters that end or extend a command in `sh`. Git sync scripts before
/// argument lists join the repository settings and item paths into one `sh`
/// command line unquoted, so these are what such a value must not hold.
const SH_COMMAND_CHARS: &str = "` $ \" ' \\ ; | & < > ( )";

fn has_sh_command_char(value: &str) -> bool {
    value.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '`' | '$' | '"' | '\'' | '\\' | ';' | '|' | '&' | '<' | '>' | '(' | ')'
            )
    })
}

/// Checks the deployer a git sync job commits as, and a repository's signing
/// email. With `shell_line`, for scripts that pass them unquoted to
/// `git config user.name` / `user.email` on a shell command line, spaces and
/// shell characters are refused too; a leading '-' always is.
pub fn check_git_sync_author(
    username: &str,
    email: &str,
    shell_line: bool,
) -> crate::error::Result<()> {
    for (what, value) in [("author name", username), ("author email", email)] {
        check_git_sync_identity(what, value, shell_line)?;
    }
    Ok(())
}

pub fn check_git_sync_identity(
    what: &str,
    value: &str,
    shell_line: bool,
) -> crate::error::Result<()> {
    if value.starts_with('-')
        || value.chars().any(char::is_control)
        || (shell_line && (has_sh_command_char(value) || value.chars().any(char::is_whitespace)))
    {
        return Err(git_sync_input_error(
            what,
            value,
            &if shell_line {
                format!("it must not start with '-' or contain spaces or any of {SH_COMMAND_CHARS}")
            } else {
                "it must not start with '-' or contain control characters".to_string()
            },
        ));
    }
    Ok(())
}

/// A `.git` segment, at any depth and in any case, names git's own files.
fn has_git_dir_segment(path: &str) -> bool {
    path.split('/').any(|s| s.eq_ignore_ascii_case(".git"))
}

/// Checks the repository path of a deployed item, as git sync stages it.
pub fn check_git_sync_item_path(path: &str, shell_line: bool) -> crate::error::Result<()> {
    check_git_sync_relative_path("item path", path, shell_line)
}

fn check_git_sync_relative_path(
    what: &str,
    path: &str,
    shell_line: bool,
) -> crate::error::Result<()> {
    if path.starts_with('-')
        || path.starts_with('/')
        || path.split('/').any(|s| s == "..")
        || has_git_dir_segment(path)
        || path.chars().any(char::is_control)
        || (shell_line && has_sh_command_char(path))
    {
        return Err(git_sync_input_error(
            what,
            path,
            &if shell_line {
                format!(
                    "it must be a relative path not starting with '-', without a '..' or '.git' \
                     segment, control characters or any of {SH_COMMAND_CHARS}"
                )
            } else {
                "it must be a relative path not starting with '-', without a '..' or '.git' \
                 segment or control characters"
                    .to_string()
            },
        ));
    }
    Ok(())
}

/// Checks a git ref a git sync job clones or fetches. With `shell_line`,
/// whitespace is refused as well: such a script would pass the words after it
/// to `git clone` as options.
pub fn check_git_sync_ref(what: &str, value: &str, shell_line: bool) -> crate::error::Result<()> {
    validate_git_ref(value)?;
    if shell_line && (has_sh_command_char(value) || value.chars().any(char::is_whitespace)) {
        return Err(git_sync_input_error(
            what,
            value,
            &format!("it must not contain spaces or any of {SH_COMMAND_CHARS}"),
        ));
    }
    Ok(())
}

/// Checks the `url` (with any `$var:` already resolved), `branch` and `folder` of
/// the repository resource a git sync job uses, and the directory name the job
/// clones into (the url's last path segment). A url naming a local path, as a
/// path or a `file://` url, is accepted only where local git remotes are allowed.
pub fn check_git_sync_repo(
    url: &str,
    branch: Option<&str>,
    folder: Option<&str>,
    shell_line: bool,
) -> crate::error::Result<()> {
    check_git_sync_repo_with(
        url,
        branch,
        folder,
        shell_line,
        crate::ssrf::local_git_remotes_allowed(),
    )
}

fn check_git_sync_repo_with(
    url: &str,
    branch: Option<&str>,
    folder: Option<&str>,
    shell_line: bool,
    local_allowed: bool,
) -> crate::error::Result<()> {
    lazy_static::lazy_static! {
        static ref AZURE_TOKEN_PLACEHOLDER: regex::Regex =
            regex::Regex::new(r"AZURE_DEVOPS_TOKEN\([^)]*\)").unwrap();
    }
    let url = url.trim();
    let bare = AZURE_TOKEN_PLACEHOLDER.replace(url, "token");
    let local = bare.starts_with('/') || bare.starts_with("file:///");
    if !(local && local_allowed) {
        validate_git_repo_url(&bare)?;
    }
    if shell_line && (has_sh_command_char(&bare) || bare.chars().any(char::is_whitespace)) {
        return Err(crate::error::Error::BadRequest(format!(
            "Git sync cannot use this repository url: it must not contain spaces or any of \
             {SH_COMMAND_CHARS} (percent-encode them)"
        )));
    }
    let name = bare
        .trim_end_matches('/')
        .rsplit(['/', ':'])
        .next()
        .unwrap_or("");
    let name = name.strip_suffix(".git").unwrap_or(name);
    if name.is_empty() || name == "." || name == ".." || name.starts_with('-') {
        return Err(crate::error::Error::BadRequest(
            "Git sync cannot derive a directory name from the repository url".to_string(),
        ));
    }
    if let Some(branch) = branch.filter(|b| !b.is_empty()) {
        check_git_sync_ref("branch", branch, shell_line)?;
    }
    if let Some(folder) = folder.filter(|f| !f.is_empty()) {
        check_git_sync_relative_path("folder", folder, shell_line)?;
    }
    Ok(())
}

/// Checks the repository resource a git sync job names, as stored now: its url
/// (with `$var:` resolved), branch, folder and signing email. Run when the job is
/// queued and again when it starts, since the script reads the resource itself.
pub async fn check_git_sync_repo_resource(
    db: &crate::DB,
    w_id: &str,
    resource_path: &str,
    shell_line: bool,
) -> crate::error::Result<()> {
    let path = resource_path.strip_prefix("$res:").unwrap_or(resource_path);
    let value: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM resource WHERE workspace_id = $1 AND path = $2")
            .bind(w_id)
            .bind(path)
            .fetch_optional(db)
            .await?
            .flatten();
    let Some(value) = value else {
        return Ok(());
    };
    let field = |k: &str| value.get(k).and_then(|v| v.as_str()).map(|s| s.to_string());
    if let Some(url) = field("url") {
        let url = crate::variables::get_variable_or_self(url, db, w_id).await?;
        check_git_sync_repo(
            &url,
            field("branch").as_deref(),
            field("folder").as_deref(),
            shell_line,
        )?;
    }
    if let Some(email) = value
        .get("gpg_key")
        .and_then(|k| k.get("email"))
        .and_then(|e| e.as_str())
    {
        check_git_sync_identity("signing email", email, shell_line)?;
    }
    Ok(())
}

/// Hub scripts that run git for git sync, by slug at any hub version.
const GIT_SYNC_HUB_SCRIPT_SLUGS: [&str; 6] = [
    "sync-script-to-git-repo-windmill",
    "git-sync-init-repository-windmill",
    "git-sync%3A-init-repository-windmill",
    "git-sync-review-pull-request-windmill",
    "git-repo-test-read-write-windmill",
    "git-sync-push-windmill",
];

/// Whether a job runs git on a repository for git sync: every deployment
/// callback, and the git sync hub scripts the settings page runs by path.
pub fn is_git_sync_job(kind: &crate::jobs::JobKind, runnable_path: Option<&str>) -> bool {
    match kind {
        crate::jobs::JobKind::DeploymentCallback => true,
        crate::jobs::JobKind::Script_Hub => runnable_path.is_some_and(|p| {
            p.starts_with("hub/")
                && p.rsplit('/')
                    .next()
                    .is_some_and(|slug| GIT_SYNC_HUB_SCRIPT_SLUGS.contains(&slug))
        }),
        _ => false,
    }
}

/// Git configuration for every git process of a git sync job, on the command scope,
/// which ranks above every configuration file: no hook or fsmonitor command runs, no
/// submodule is entered, a `file://` remote stays usable while a submodule cannot use
/// one, and no attributes file outside the repository is read. `safe.directory` stands
/// in for the entry older scripts add to their global file. The system configuration
/// (CA bundle, proxy, `insteadOf`) still applies.
const GIT_SYNC_JOB_GIT_CONFIG: [(&str, &str); 6] = [
    ("core.hooksPath", "/dev/null"),
    ("core.fsmonitor", "false"),
    ("submodule.recurse", "false"),
    ("protocol.file.allow", "user"),
    ("safe.directory", "*"),
    ("core.attributesFile", "/dev/null"),
];

/// Scripts that run git from a folder of the checkout find the repository from there:
/// with this, only the checkout's own `.git` is taken as one, never a directory of the
/// checked-out tree that looks like a bare repository. The review script works in a
/// bare clone of its own, so it goes without it.
const GIT_SYNC_REPOSITORY_DISCOVERY: (&str, &str) = ("safe.bareRepository", "explicit");

/// The variables that give every git process of a git sync job its configuration, as
/// `GIT_CONFIG_COUNT` entries scripts can append to. The user-level file is set by the
/// worker, see [`git_sync_job_global_config`].
pub fn git_sync_job_git_env(runnable_path: Option<&str>) -> Vec<(String, String)> {
    let review = runnable_path
        .and_then(|p| p.rsplit('/').next())
        .is_some_and(|slug| slug == "git-sync-review-pull-request-windmill");
    let entries = GIT_SYNC_JOB_GIT_CONFIG
        .iter()
        .chain((!review).then_some(&GIT_SYNC_REPOSITORY_DISCOVERY))
        .enumerate();
    let mut env = vec![];
    for (i, (key, value)) in entries {
        env.push((format!("GIT_CONFIG_KEY_{i}"), key.to_string()));
        env.push((format!("GIT_CONFIG_VALUE_{i}"), value.to_string()));
    }
    env.push(("GIT_CONFIG_COUNT".to_string(), (env.len() / 2).to_string()));
    env
}

/// The user-level git configuration file of a git sync job: an empty file of the job's
/// own, beside the checkout rather than in it, so neither the checked-out tree nor a
/// script running `git config --global` reaches anything outside the job.
pub fn git_sync_job_global_config(job_dir: &str) -> String {
    format!("{job_dir}/git-sync-job.gitconfig")
}

#[cfg(test)]
mod tests {
    use super::sanitize_git_url;

    #[test]
    fn strips_username_and_password() {
        assert_eq!(
            sanitize_git_url("https://user:p4ssw0rd@github.com/org/repo.git"),
            "https://github.com/org/repo.git"
        );
    }

    #[test]
    fn strips_token_only_userinfo() {
        assert_eq!(
            sanitize_git_url("https://ghp_secrettoken@github.com/org/repo.git"),
            "https://github.com/org/repo.git"
        );
    }

    #[test]
    fn leaves_credential_free_url_untouched() {
        assert_eq!(
            sanitize_git_url("https://github.com/org/repo.git"),
            "https://github.com/org/repo.git"
        );
    }

    #[test]
    fn strips_credentials_from_unparseable_url() {
        // scp-like syntax that `url::Url` cannot parse
        assert_eq!(
            sanitize_git_url("not a url://user:secret@host/repo"),
            "not a url://***@host/repo"
        );
    }

    use super::validate_git_repo_url;

    #[test]
    fn accepts_standard_transports() {
        for url in [
            "https://github.com/org/repo.git",
            "http://internal.example/org/repo.git",
            "https://user:token@github.com/org/repo.git",
            "ssh://git@github.com/org/repo.git",
            "ssh://git@github.com:2222/org/repo.git",
            "git://github.com/org/repo.git",
            "git@github.com:org/repo.git",
            "user@host.example:path/to/repo",
        ] {
            assert!(validate_git_repo_url(url).is_ok(), "should accept {url}");
        }
    }

    #[test]
    fn rejects_argument_injection() {
        for url in [
            "--upload-pack=touch /tmp/pwned",
            "-oProxyCommand=touch /tmp/pwned",
            "--config=core.fsmonitor=touch /tmp/pwned",
        ] {
            assert!(validate_git_repo_url(url).is_err(), "should reject {url}");
        }
    }

    #[test]
    fn rejects_remote_helpers_and_local_transports() {
        for url in [
            "ext::sh -c 'id > /tmp/pwned'",
            "fd::17/foo",
            "file:///etc/passwd",
            "/etc/passwd",
            "./local/repo",
            "../local/repo",
            "ftp://host/repo",
            "C:\\path\\to\\repo",
            "",
            "   ",
        ] {
            assert!(validate_git_repo_url(url).is_err(), "should reject {url:?}");
        }
    }

    #[test]
    fn commit_message_keeps_plain_text_and_line_breaks() {
        use super::git_sync_commit_message;
        assert_eq!(
            git_sync_commit_message("Fix it\n\nwith details"),
            "Fix it\n\nwith details"
        );
        assert_eq!(git_sync_commit_message("a\r\nb"), "a\nb");
    }

    #[test]
    fn commit_message_with_quotes_dollar_backtick_and_control_characters() {
        use super::git_sync_commit_message;
        assert_eq!(
            git_sync_commit_message("say \"hi\" `x` $(y) a\\b\u{7}c"),
            "say 'hi' 'x' \u{FF04}(y) a/b c"
        );
    }

    #[test]
    fn commit_text_is_kept_as_written_up_to_the_limit() {
        use super::{git_sync_commit_text, GIT_SYNC_MESSAGE_MAX_CHARS};
        for msg in [
            "Fix \"quoted\" $HOME `x` a\\b",
            "-leading dash",
            "emoji \u{1F680} and accents \u{e9}\nsecond line\n\n\tindented",
        ] {
            assert_eq!(git_sync_commit_text(msg), msg);
        }
        let exact = "\u{e9}".repeat(GIT_SYNC_MESSAGE_MAX_CHARS);
        assert_eq!(git_sync_commit_text(&exact), exact);
        let long = format!("{exact}tail");
        let cut = git_sync_commit_text(&long);
        assert!(cut.starts_with(&exact));
        assert!(cut.ends_with("set GIT_SYNC_COMMIT_MESSAGE_MAX_CHARS to keep more]"));
    }

    #[test]
    fn commit_message_for_older_scripts_keeps_ordinary_text() {
        use super::git_sync_commit_message;
        for msg in [
            "Fix it: it's done, 100% (really) & more; a|b <c> 'single'",
            "-leading dash",
            "emoji \u{1F680} and accents \u{e9}\nsecond line",
        ] {
            assert_eq!(git_sync_commit_message(msg), msg);
        }
    }

    #[test]
    fn author_name_and_email() {
        use super::check_git_sync_author;
        for (name, email) in [
            ("alice", "alice+ops@example.com"),
            ("bob_2", "jos\u{e9}.o-brien@example.co.uk"),
            ("c", "first.last=x%y!z*{t}~#@example.com"),
        ] {
            assert!(
                check_git_sync_author(name, email, true).is_ok(),
                "should accept {email}"
            );
        }
        for (name, email) in [
            ("al\"ice", "alice@example.com"),
            ("alice bob", "alice@example.com"),
            ("alice", "o'brien@example.com"),
            ("alice", "a&b@example.com"),
            ("alice", "a;b@example.com"),
            ("alice", "a$(b)@example.com"),
            ("alice", "a`b`@example.com"),
            ("alice", "-x@example.com"),
            ("alice", "a b@example.com"),
        ] {
            assert!(
                check_git_sync_author(name, email, true).is_err(),
                "should refuse {name} {email}"
            );
        }
    }

    #[test]
    fn item_paths() {
        use super::check_git_sync_item_path;
        for ok in [
            "f/folder/script",
            "u/alice/my-flow",
            "users/alice+ops@example.com",
            "groups/data team",
            "settings.yaml",
            "migrations/datatable/main/0001_init",
            "f/\u{e9}t\u{e9}/caf\u{e9}",
            "f/app/[id]/page*?!{x}#y:z",
            ":top",
            "f/x/.github/ci",
            "f/x/my.git",
        ] {
            assert!(
                check_git_sync_item_path(ok, true).is_ok(),
                "should accept {ok}"
            );
        }
        for bad in [
            "f/x'y",
            "f/$(id)",
            "f/a;b",
            "-f/x",
            "/abs",
            "f/../x",
            "f/x\ny",
            ".git/config",
            "f/x/.GIT/hooks",
        ] {
            assert!(
                check_git_sync_item_path(bad, true).is_err(),
                "should reject {bad:?}"
            );
        }
    }

    #[test]
    fn repository_settings() {
        use super::check_git_sync_repo;
        assert!(check_git_sync_repo(
            "https://github.com/org/repo.git",
            Some("main"),
            Some("ws/prod"),
            true
        )
        .is_ok());
        assert!(check_git_sync_repo(
            "git@github.com:org/repo.git",
            Some("release/v2"),
            None,
            true
        )
        .is_ok());
        assert!(check_git_sync_repo(
            "https://AZURE_DEVOPS_TOKEN(u/admin/azure)@dev.azure.com/org/project/_git/repo",
            None,
            None,
            true
        )
        .is_ok());
        assert!(check_git_sync_repo(
            "https://x-access-token:abc@github.com/org/repo",
            None,
            None,
            true
        )
        .is_ok());
        assert!(check_git_sync_repo(
            "https://user:p!ss*w#rd~@gitlab.example/gr%C3%BCn/repo.git",
            Some("feature/caf\u{e9}#12"),
            Some("my folder/\u{e9}t\u{e9}"),
            true
        )
        .is_ok());
        for (url, branch, folder) in [
            ("https://github.com/org/repo;id", None, None),
            ("https://github.com/org/$(id).git", None, None),
            ("https://github.com/org/repo with space", None, None),
            ("https://github.com/org/..", None, None),
            ("https://github.com/org/-repo", None, None),
            ("file:///srv/repo.git", None, None),
            ("https://github.com/org/repo", Some("main branch"), None),
            ("https://github.com/org/repo", Some("-b"), None),
            ("https://github.com/org/repo", Some("a$(b)"), None),
            ("https://github.com/org/repo", None, Some("a;b")),
            ("https://github.com/org/repo", None, Some("ws/.git")),
            ("https://github.com/org/repo", None, Some("../x")),
            ("https://github.com/org/repo", None, Some("-x")),
        ] {
            assert!(
                check_git_sync_repo(url, branch, folder, true).is_err(),
                "should reject {url:?} {branch:?} {folder:?}"
            );
        }
    }

    #[test]
    fn scripts_with_argument_lists_keep_only_the_structural_checks() {
        use super::{check_git_sync_author, check_git_sync_item_path, check_git_sync_repo};
        assert!(check_git_sync_author("alice", "o'brien&co@example.com", false).is_ok());
        assert!(check_git_sync_item_path("users/a&b@example.com", false).is_ok());
        assert!(check_git_sync_item_path("f/x;y $(z)", false).is_ok());
        assert!(check_git_sync_repo(
            "https://github.com/org/repo.git",
            Some("main;x"),
            Some("my (folder)"),
            false
        )
        .is_ok());
        for bad in ["-x", "f/../x", "f/.git/hooks", "/abs", "f/x\ny"] {
            assert!(
                check_git_sync_item_path(bad, false).is_err(),
                "should refuse {bad:?}"
            );
        }
        assert!(check_git_sync_author("alice", "-x@example.com", false).is_err());
        assert!(
            check_git_sync_repo("https://github.com/org/repo", Some("-b"), None, false).is_err()
        );
        assert!(
            check_git_sync_repo("https://github.com/org/repo", None, Some("ws/.git"), false)
                .is_err()
        );
        assert!(check_git_sync_repo("file:///srv/repo.git", None, None, false).is_err());
    }

    #[test]
    fn local_remotes_where_allowed() {
        use super::check_git_sync_repo_with as check;
        for url in ["/srv/git/repo.git", "file:///srv/git/repo.git"] {
            assert!(check(url, Some("main"), None, true, true).is_ok(), "{url}");
            assert!(check(url, Some("main"), None, true, false).is_err(), "{url}");
        }
        assert!(check("file://host/srv/repo.git", None, None, false, true).is_err());
    }

    #[test]
    fn git_sync_jobs_are_deployment_callbacks_and_git_sync_hub_scripts() {
        use super::is_git_sync_job;
        use crate::jobs::JobKind;
        for path in [
            "hub/30879/sync-script-to-git-repo-windmill",
            "hub/30864/git-sync-init-repository-windmill",
            "hub/13952/git-sync%3A-init-repository-windmill",
            "hub/30452/git-sync-review-pull-request-windmill",
            "hub/30867/git-repo-test-read-write-windmill",
            "hub/11414/git-sync-push-windmill",
        ] {
            assert!(is_git_sync_job(&JobKind::Script_Hub, Some(path)), "{path}");
            assert!(!is_git_sync_job(&JobKind::Script, Some(path)), "{path}");
        }
        assert!(is_git_sync_job(&JobKind::DeploymentCallback, Some("f/any/script")));
        assert!(!is_git_sync_job(&JobKind::Script_Hub, Some("hub/1/other-script")));
        assert!(!is_git_sync_job(&JobKind::Script_Hub, None));
    }

    /// A checkout's own `.gitconfig` (and XDG config) runs nothing under the
    /// job's git environment, even with `HOME` set to the checkout.
    // Unix only: the fixtures put a temp path into git config values and shell
    // commands, both of which read Windows' backslashes as escapes.
    #[cfg(unix)]
    #[test]
    fn checkout_config_is_not_read_as_user_config() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        let marker = dir.path().join("marker");
        std::fs::create_dir_all(repo.join(".config/git")).unwrap();
        let config = format!(
            "[core]\n\tfsmonitor = \"touch {} #\"\n",
            marker.display()
        );
        std::fs::write(repo.join(".gitconfig"), &config).unwrap();
        std::fs::write(repo.join(".config/git/config"), &config).unwrap();
        let git = |args: &[&str], job_env: bool| {
            assert!(
                git_in(&repo, args, job_env, dir.path()).success(),
                "git {args:?}"
            );
        };
        git(&["init", "-q"], true);
        git(&["add", "-A"], true);
        git(&["ls-files", "-s"], true);
        assert!(!marker.exists());
        git(&["ls-files", "-s"], false);
        assert!(marker.exists(), "the fixture runs its command without the job's environment");
    }

    /// From a folder of the checkout, git works on the checkout's own repository,
    /// and refuses a folder laid out like a bare repository instead of using it.
    #[cfg(unix)]
    #[test]
    fn repository_from_a_folder_is_the_checkouts_own() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        let marker = dir.path().join("marker");
        let folder = repo.join("f");
        std::fs::create_dir_all(folder.join("objects/info")).unwrap();
        std::fs::create_dir_all(folder.join("refs/heads")).unwrap();
        std::fs::create_dir_all(repo.join("g")).unwrap();
        std::fs::write(folder.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(
            folder.join("config"),
            format!(
                "[core]\n\tbare = false\n\tworktree = .\n\trepositoryformatversion = 0\n[filter \"x\"]\n\tclean = \"touch {}; cat\"\n",
                marker.display()
            ),
        )
        .unwrap();
        std::fs::write(folder.join(".gitattributes"), "* filter=x\n").unwrap();
        std::fs::write(folder.join("a.ts"), "a").unwrap();
        std::fs::write(repo.join("g/b.ts"), "b").unwrap();
        assert!(git_in(&repo, &["init", "-q"], true, dir.path()).success());

        assert!(git_in(&repo.join("g"), &["add", "--", "b.ts"], true, dir.path()).success());
        assert!(!git_in(&folder, &["add", "--", "a.ts"], true, dir.path()).success());
        assert!(!marker.exists());
        git_in(&folder, &["add", "--", "a.ts"], false, dir.path());
        assert!(
            marker.exists(),
            "the fixture runs its command without the job's environment"
        );

        // Every review script version runs git from inside its own bare clone.
        let review =
            super::git_sync_job_git_env(Some("hub/30882/git-sync-review-pull-request-windmill"));
        assert!(!review.iter().any(|(_, v)| v == "safe.bareRepository"));
    }

    #[cfg(unix)]
    fn git_in(
        cwd: &std::path::Path,
        args: &[&str],
        job_env: bool,
        job_dir: &std::path::Path,
    ) -> std::process::ExitStatus {
        let global = super::git_sync_job_global_config(job_dir.to_str().unwrap());
        if !std::path::Path::new(&global).exists() {
            std::fs::write(&global, "").unwrap();
        }
        let mut cmd = std::process::Command::new("git");
        cmd.args(args)
            .current_dir(cwd)
            .env("HOME", ".")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_CONFIG_COUNT");
        if job_env {
            cmd.env("GIT_CONFIG_GLOBAL", global)
                .envs(super::git_sync_job_git_env(Some(
                    "hub/1/sync-script-to-git-repo-windmill",
                )));
        } else {
            cmd.env_remove("GIT_CONFIG_GLOBAL");
        }
        cmd.stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap()
    }
}
