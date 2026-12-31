//! Integration tests for workspace protection rulesets.
//!
//! Tests verify that DisableDirectDeployment and RestrictDeployToDeployers
//! protection rules correctly block/allow operations based on user permissions.

use serde_json::json;
use sqlx::{Pool, Postgres};
use windmill_common::workspaces::invalidate_protection_rules_cache;

use windmill_test_utils::*;

fn client() -> reqwest::Client {
    reqwest::Client::new()
}

fn authed(builder: reqwest::RequestBuilder, token: &str) -> reqwest::RequestBuilder {
    builder.header("Authorization", format!("Bearer {}", token))
}

fn new_script(path: &str, summary: &str) -> serde_json::Value {
    json!({
        "path": path,
        "summary": summary,
        "description": "",
        "content": "export async function main() { return 42; }",
        "language": "deno",
        "schema": {
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "type": "object",
            "properties": {},
            "required": []
        }
    })
}

fn new_flow(path: &str, summary: &str) -> serde_json::Value {
    json!({
        "path": path,
        "summary": summary,
        "description": "",
        "value": { "modules": [] },
        "schema": {
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "type": "object",
            "properties": {},
            "required": []
        }
    })
}

/// Comprehensive test for protection rules functionality.
/// Tests all essential cases in a single test to avoid cache interference.
#[sqlx::test(fixtures("base"))]
async fn test_protection_rules(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    invalidate_protection_rules_cache("test-workspace");

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let base = format!("http://localhost:{port}/api/w/test-workspace");

    // ========================================
    // 1. Without protection rule, non-admin can create scripts and flows
    // ========================================

    let resp = authed(
        client().post(format!("{base}/scripts/create")),
        "SECRET_TOKEN_2",
    )
    .json(&new_script("u/test-user-2/script_no_rule", "No rule"))
    .send()
    .await?;
    assert_eq!(
        resp.status(),
        201,
        "Should create script without rule: {}",
        resp.text().await?
    );

    let resp = authed(
        client().post(format!("{base}/flows/create")),
        "SECRET_TOKEN_2",
    )
    .json(&new_flow("u/test-user-2/flow_no_rule", "No rule"))
    .send()
    .await?;
    assert_eq!(
        resp.status(),
        201,
        "Should create flow without rule: {}",
        resp.text().await?
    );

    // ========================================
    // 2. Non-admin cannot create protection rules
    // ========================================

    let resp = authed(
        client().post(format!("{base}/workspaces/protection_rules")),
        "SECRET_TOKEN_2",
    )
    .json(&json!({
        "name": "unauthorized-rule",
        "rules": ["DisableDirectDeployment"],
        "bypass_users": [],
        "bypass_groups": []
    }))
    .send()
    .await?;
    assert!(
        !resp.status().is_success(),
        "Non-admin should not create rules: {}",
        resp.status()
    );

    // ========================================
    // 3. Admin creates protection rule
    // ========================================

    let resp = authed(
        client().post(format!("{base}/workspaces/protection_rules")),
        "SECRET_TOKEN",
    )
    .json(&json!({
        "name": "test-rule",
        "rules": ["DisableDirectDeployment"],
        "bypass_users": [],
        "bypass_groups": []
    }))
    .send()
    .await?;
    assert_eq!(
        resp.status(),
        200,
        "Admin should create rule: {}",
        resp.text().await?
    );

    // ========================================
    // 4. With rule, non-admin is blocked from creating scripts/flows
    // ========================================

    let resp = authed(
        client().post(format!("{base}/scripts/create")),
        "SECRET_TOKEN_2",
    )
    .json(&new_script("u/test-user-2/blocked_script", "Blocked"))
    .send()
    .await?;
    assert!(
        !resp.status().is_success(),
        "Non-admin should be blocked from scripts: {}",
        resp.status()
    );
    let body = resp.text().await?;
    assert!(
        body.contains("blocked") || body.contains("Blocked"),
        "Error should mention blocking: {}",
        body
    );

    let resp = authed(
        client().post(format!("{base}/flows/create")),
        "SECRET_TOKEN_2",
    )
    .json(&new_flow("u/test-user-2/blocked_flow", "Blocked"))
    .send()
    .await?;
    assert!(
        !resp.status().is_success(),
        "Non-admin should be blocked from flows: {}",
        resp.status()
    );

    // ========================================
    // 5. Admin bypasses protection rule
    // ========================================

    let resp = authed(
        client().post(format!("{base}/scripts/create")),
        "SECRET_TOKEN",
    )
    .json(&new_script("u/test-user/admin_script", "Admin"))
    .send()
    .await?;
    assert_eq!(
        resp.status(),
        201,
        "Admin should bypass rule: {}",
        resp.text().await?
    );

    // ========================================
    // 6. Update rule to bypass test-user-2
    // ========================================

    let resp = authed(
        client().post(format!("{base}/workspaces/protection_rules/test-rule")),
        "SECRET_TOKEN",
    )
    .json(&json!({
        "rules": ["DisableDirectDeployment"],
        "bypass_users": ["test-user-2"],
        "bypass_groups": []
    }))
    .send()
    .await?;
    assert_eq!(
        resp.status(),
        200,
        "Should update rule: {}",
        resp.text().await?
    );

    // Invalidate cache to pick up the update
    invalidate_protection_rules_cache("test-workspace");

    // ========================================
    // 7. Bypassed user can now create
    // ========================================

    let resp = authed(
        client().post(format!("{base}/scripts/create")),
        "SECRET_TOKEN_2",
    )
    .json(&new_script("u/test-user-2/bypassed_script", "Bypassed"))
    .send()
    .await?;
    assert_eq!(
        resp.status(),
        201,
        "Bypassed user should create: {}",
        resp.text().await?
    );

    // ========================================
    // 8. Non-bypassed user (test-user-3) is still blocked
    // ========================================

    let resp = authed(
        client().post(format!("{base}/scripts/create")),
        "SECRET_TOKEN_3",
    )
    .json(&new_script("u/test-user-3/still_blocked", "Blocked"))
    .send()
    .await?;
    assert!(
        !resp.status().is_success(),
        "Non-bypassed user should be blocked: {}",
        resp.status()
    );

    // ========================================
    // 9. Delete rule
    // ========================================

    let resp = authed(
        client().delete(format!("{base}/workspaces/protection_rules/test-rule")),
        "SECRET_TOKEN",
    )
    .send()
    .await?;
    assert_eq!(
        resp.status(),
        200,
        "Should delete rule: {}",
        resp.text().await?
    );

    // Invalidate cache to pick up the deletion
    invalidate_protection_rules_cache("test-workspace");

    // ========================================
    // 10. After deletion, non-admin can create again
    // ========================================

    let resp = authed(
        client().post(format!("{base}/scripts/create")),
        "SECRET_TOKEN_3",
    )
    .json(&new_script("u/test-user-3/after_delete", "After delete"))
    .send()
    .await?;
    assert_eq!(
        resp.status(),
        201,
        "Should create after rule deletion: {}",
        resp.text().await?
    );

    // ========================================
    // 11. Verify rule list is empty
    // ========================================

    let resp = authed(
        client().get(format!("{base}/workspaces/protection_rules")),
        "SECRET_TOKEN",
    )
    .send()
    .await?;
    assert_eq!(resp.status(), 200);
    let rules: Vec<serde_json::Value> = resp.json().await?;
    assert!(rules.is_empty(), "Should have no rules after deletion");

    Ok(())
}

/// Test the `RestrictDeployToDeployers` rule.
///
/// Admins and members of the `wm_deployers` group can deploy, everyone else
/// is blocked. Uses a dedicated workspace + token prefixes so it doesn't
/// race against `test_protection_rules` on the shared PROTECTION_RULES_CACHE
/// and AUTH_CACHE lazy_statics.
#[sqlx::test(fixtures("restrict_deploy_to_deployers"))]
async fn test_restrict_deploy_to_deployers(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    invalidate_protection_rules_cache("rdd-ws");

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let base = format!("http://localhost:{port}/api/w/rdd-ws");

    // Admin creates the rule.
    let resp = authed(
        client().post(format!("{base}/workspaces/protection_rules")),
        "RDD_ADMIN_TOKEN",
    )
    .json(&json!({
        "name": "deployers-only",
        "rules": ["RestrictDeployToDeployers"],
        "bypass_users": [],
        "bypass_groups": []
    }))
    .send()
    .await?;
    assert_eq!(
        resp.status(),
        200,
        "Admin should create rule: {}",
        resp.text().await?
    );

    // Admin can still deploy.
    let resp = authed(
        client().post(format!("{base}/scripts/create")),
        "RDD_ADMIN_TOKEN",
    )
    .json(&new_script("u/rdd-admin/admin_deploys", "admin"))
    .send()
    .await?;
    assert_eq!(
        resp.status(),
        201,
        "Admin should deploy: {}",
        resp.text().await?
    );

    // wm_deployers member can deploy.
    let resp = authed(
        client().post(format!("{base}/scripts/create")),
        "RDD_DEPLOYER_TOKEN",
    )
    .json(&new_script("u/rdd-deployer/deployer_deploys", "deployer"))
    .send()
    .await?;
    assert_eq!(
        resp.status(),
        201,
        "wm_deployers member should deploy: {}",
        resp.text().await?
    );

    // Regular non-deployer is blocked.
    let resp = authed(
        client().post(format!("{base}/scripts/create")),
        "RDD_USER_TOKEN",
    )
    .json(&new_script("u/rdd-user/blocked", "blocked"))
    .send()
    .await?;
    assert!(
        !resp.status().is_success(),
        "non-deployer should be blocked: {}",
        resp.status()
    );
    let body = resp.text().await?;
    assert!(
        body.contains("wm_deployers"),
        "Error should mention wm_deployers: {}",
        body
    );

    // Extend the rule with the user as a bypass_user — they can then deploy.
    let resp = authed(
        client().post(format!("{base}/workspaces/protection_rules/deployers-only")),
        "RDD_ADMIN_TOKEN",
    )
    .json(&json!({
        "rules": ["RestrictDeployToDeployers"],
        "bypass_users": ["rdd-user"],
        "bypass_groups": []
    }))
    .send()
    .await?;
    assert_eq!(resp.status(), 200, "Should update rule");
    invalidate_protection_rules_cache("rdd-ws");

    let resp = authed(
        client().post(format!("{base}/scripts/create")),
        "RDD_USER_TOKEN",
    )
    .json(&new_script("u/rdd-user/bypassed", "bypassed"))
    .send()
    .await?;
    assert_eq!(
        resp.status(),
        201,
        "bypass_users should allow deploy: {}",
        resp.text().await?
    );

    Ok(())
}

/// The dev-workspace pairing owns `dev_workspace_lock` by name: attaching creates it, detaching
/// deletes it. Only those two ends of the name are reserved. Updating the rule has to stay open,
/// since relaxing a restriction from the rulesets UI is the only way an admin can loosen a pairing's
/// lock without detaching the dev workspace outright.
///
/// Reads the row directly rather than through `list_protection_rules`, which goes via the
/// process-wide PROTECTION_RULES_CACHE that other tests in this file share.
#[sqlx::test(fixtures("base"))]
async fn test_dev_workspace_lock_rule_reservation(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let base = format!("http://localhost:{port}/api/w/test-workspace");
    let name = windmill_common::workspaces::DEV_WORKSPACE_LOCK_RULE_NAME;

    let resp = authed(
        client().post(format!("{base}/workspaces/protection_rules")),
        "SECRET_TOKEN",
    )
    .json(&json!({
        "name": name,
        "rules": ["DisableDirectDeployment"],
        "bypass_users": [],
        "bypass_groups": []
    }))
    .send()
    .await?;
    assert_eq!(
        resp.status(),
        400,
        "creating the reserved rule by hand should be refused"
    );

    // Stands in for an attach, which is what really creates the rule. 3 = DisableDirectDeployment |
    // DisableWorkspaceForking, the pairing's default lock.
    sqlx::query(
        "INSERT INTO workspace_protection_rule (workspace_id, name, rules, bypass_groups, bypass_users)
         VALUES ('test-workspace', $1, 3, '{}', '{}')",
    )
    .bind(name)
    .execute(&db)
    .await?;

    let resp = authed(
        client().post(format!("{base}/workspaces/protection_rules/{name}")),
        "SECRET_TOKEN",
    )
    .json(&json!({
        "rules": ["DisableWorkspaceForking"],
        "bypass_users": [],
        "bypass_groups": []
    }))
    .send()
    .await?;
    assert_eq!(
        resp.status(),
        200,
        "an admin must be able to drop a restriction from the reserved rule: {}",
        resp.text().await?
    );

    let rules: i32 = sqlx::query_scalar(
        "SELECT rules FROM workspace_protection_rule WHERE workspace_id = 'test-workspace' AND name = $1",
    )
    .bind(name)
    .fetch_one(&db)
    .await?;
    assert_eq!(rules, 2, "only DisableWorkspaceForking should remain");

    // Renaming it away would strand the pairing's lock, which is located by name.
    let resp = authed(
        client().post(format!("{base}/workspaces/protection_rules/{name}")),
        "SECRET_TOKEN",
    )
    .json(&json!({
        "name": "renamed-lock",
        "rules": ["DisableWorkspaceForking"],
        "bypass_users": [],
        "bypass_groups": []
    }))
    .send()
    .await?;
    assert_eq!(
        resp.status(),
        400,
        "renaming the reserved rule should be refused"
    );

    let resp = authed(
        client().delete(format!("{base}/workspaces/protection_rules/{name}")),
        "SECRET_TOKEN",
    )
    .send()
    .await?;
    assert_eq!(
        resp.status(),
        400,
        "deleting the reserved rule should stay refused: detaching the dev workspace removes it"
    );

    Ok(())
}

/// The name is half the row's primary key, so a rename has to move the row: the update applies the
/// name from the body, not just the one in the path. Collisions and the reserved name are refused,
/// and a name submitted unchanged is left exactly as stored.
#[sqlx::test(fixtures("base"))]
async fn test_protection_rule_rename(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;

    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();
    let base = format!("http://localhost:{port}/api/w/test-workspace");

    for name in ["before-rename", "occupied"] {
        let resp = authed(
            client().post(format!("{base}/workspaces/protection_rules")),
            "SECRET_TOKEN",
        )
        .json(&json!({
            "name": name,
            "rules": ["DisableDirectDeployment"],
            "bypass_users": [],
            "bypass_groups": []
        }))
        .send()
        .await?;
        assert_eq!(resp.status(), 200, "setup: create '{}'", name);
    }

    let resp = authed(
        client().post(format!("{base}/workspaces/protection_rules/before-rename")),
        "SECRET_TOKEN",
    )
    .json(&json!({
        "name": "after-rename",
        "rules": ["DisableWorkspaceForking"],
        "bypass_users": [],
        "bypass_groups": []
    }))
    .send()
    .await?;
    assert_eq!(
        resp.status(),
        200,
        "rename should succeed: {}",
        resp.text().await?
    );

    let names: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM workspace_protection_rule WHERE workspace_id = 'test-workspace' ORDER BY name",
    )
    .fetch_all(&db)
    .await?;
    assert_eq!(
        names,
        vec!["after-rename".to_string(), "occupied".to_string()],
        "the row should have moved to the new name, not been duplicated"
    );

    for (target, why) in [
        (
            "occupied",
            "renaming onto an existing rule should be refused",
        ),
        (
            windmill_common::workspaces::DEV_WORKSPACE_LOCK_RULE_NAME,
            "renaming onto the reserved name should be refused",
        ),
    ] {
        let resp = authed(
            client().post(format!("{base}/workspaces/protection_rules/after-rename")),
            "SECRET_TOKEN",
        )
        .json(&json!({
            "name": target,
            "rules": ["DisableWorkspaceForking"],
            "bypass_users": [],
            "bypass_groups": []
        }))
        .send()
        .await?;
        assert_eq!(resp.status(), 400, "{}", why);
    }

    // Names are stored verbatim and the editor submits the current name on every save, so a padded
    // name has to survive a restrictions-only edit rather than being trimmed into a rename.
    let padded = " padded-name ";
    let resp = authed(
        client().post(format!("{base}/workspaces/protection_rules")),
        "SECRET_TOKEN",
    )
    .json(&json!({
        "name": padded,
        "rules": ["DisableDirectDeployment"],
        "bypass_users": [],
        "bypass_groups": []
    }))
    .send()
    .await?;
    assert_eq!(resp.status(), 200, "setup: create the padded rule");

    let resp = authed(
        client().post(format!(
            "{base}/workspaces/protection_rules/%20padded-name%20"
        )),
        "SECRET_TOKEN",
    )
    .json(&json!({
        "name": padded,
        "rules": ["DisableWorkspaceForking"],
        "bypass_users": [],
        "bypass_groups": []
    }))
    .send()
    .await?;
    assert_eq!(
        resp.status(),
        200,
        "restrictions-only edit of a padded name should succeed: {}",
        resp.text().await?
    );

    let still_there: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workspace_protection_rule WHERE workspace_id = 'test-workspace' AND name = $1)",
    )
    .bind(padded)
    .fetch_one(&db)
    .await?;
    assert!(
        still_there,
        "the padded name must not have been trimmed into a rename"
    );

    // The mirror case: a name differing only in surrounding whitespace is a real rename, applied
    // verbatim rather than collapsing into a success that changed nothing.
    let resp = authed(
        client().post(format!("{base}/workspaces/protection_rules/after-rename")),
        "SECRET_TOKEN",
    )
    .json(&json!({
        "name": " after-rename ",
        "rules": ["DisableWorkspaceForking"],
        "bypass_users": [],
        "bypass_groups": []
    }))
    .send()
    .await?;
    assert_eq!(
        resp.status(),
        200,
        "whitespace-only rename should apply: {}",
        resp.text().await?
    );
    let renamed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workspace_protection_rule WHERE workspace_id = 'test-workspace' AND name = ' after-rename ')",
    )
    .fetch_one(&db)
    .await?;
    assert!(renamed, "the padded form should now be the stored name");

    Ok(())
}

/// `RequireIsolatedForks` refuses a non-bypassing forker any data shared with the workspace, on
/// both fork entry points, and lets an admin through.
#[sqlx::test(fixtures("base"))]
async fn test_require_isolated_forks(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    // Not `test-workspace`: PROTECTION_RULES_CACHE is process-wide and keyed by workspace id, so
    // the other tests here, running concurrently on their own databases, would overwrite its rules.
    invalidate_protection_rules_cache("iso-ws");
    // `dt2` is a clone governed from `gov`, but its database is this workspace's; `dt3` points
    // into `gov`'s database.
    let pg = r#"{"resource_type": "postgresql", "resource_path": "u/test-user/pg"}"#;
    let gov = r#"{"workspace_id": "gov", "datatable": "src"}"#;
    sqlx::raw_sql(
        "INSERT INTO workspace (id, name, owner) VALUES
             ('gov', 'gov', 'test-user'), ('iso-ws', 'iso-ws', 'test-user');
         INSERT INTO workspace_settings (workspace_id) VALUES ('gov'), ('iso-ws');
         INSERT INTO workspace_key (workspace_id, kind, key) VALUES ('iso-ws', 'cloud', 'iso-key');
         INSERT INTO group_ (workspace_id, name, summary, extra_perms) VALUES
             ('iso-ws', 'all', 'All users', '{}');
         INSERT INTO usr (workspace_id, email, username, is_admin, role) VALUES
             ('iso-ws', 'test@windmill.dev', 'test-user', true, 'Admin'),
             ('iso-ws', 'test2@windmill.dev', 'test-user-2', false, 'User')",
    )
    .execute(&db)
    .await?;
    for (w_id, datatables) in [
        ("gov", format!(r#"{{"src": {{"database": {pg}}}}}"#)),
        (
            "iso-ws",
            format!(
                r#"{{"dt1": {{"database": {pg}}}, "dt2": {{"database": {pg}, "governed_by": {gov}}},
                    "dt3": {{"reference": {gov}}}}}"#
            ),
        ),
    ] {
        sqlx::query(
            "UPDATE workspace_settings SET datatable = jsonb_build_object('datatables', $2::jsonb) \
             WHERE workspace_id = $1",
        )
        .bind(w_id)
        .bind(datatables)
        .execute(&db)
        .await?;
    }

    let server = ApiServer::start(db.clone()).await?;
    let base = format!("http://localhost:{}/api/w/iso-ws", server.addr.port());
    let resp = authed(
        client().post(format!("{base}/workspaces/protection_rules")),
        "SECRET_TOKEN",
    )
    .json(&json!({
        "name": "isolate",
        "rules": ["RequireIsolatedForks"],
        "bypass_users": [],
        "bypass_groups": []
    }))
    .send()
    .await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);

    let cloned =
        json!([{"name": "dt1", "new_dbname": "wm_fork_iso__dt1", "fork_behavior": "schema_only"}]);
    for (route, body, shared) in [
        (
            "create_fork",
            json!({"shared_storages": ["_default_"], "forked_datatables": cloned}),
            "storage",
        ),
        (
            "create_workspace_fork_branch",
            json!({"shared_ducklakes": ["main"], "forked_datatables": cloned}),
            "ducklake",
        ),
        (
            "create_fork",
            json!({"forked_datatables": cloned}),
            "data table `dt2`",
        ),
    ] {
        let mut body = body;
        body["id"] = json!("wm-fork-iso");
        body["name"] = json!("iso");
        let resp = authed(
            client().post(format!("{base}/workspaces/{route}")),
            "SECRET_TOKEN_2",
        )
        .json(&body)
        .send()
        .await?;
        let status = resp.status();
        let text = resp.text().await?;
        assert!(
            status == 403 && text.contains(shared) && !text.contains("dt3"),
            "{route} sharing {shared} should be refused: {status} {text}"
        );
    }

    // An admin bypasses the rule: what stops this request is the unknown storage name.
    let resp = authed(
        client().post(format!("{base}/workspaces/create_fork")),
        "SECRET_TOKEN",
    )
    .json(&json!({"id": "wm-fork-iso", "name": "iso", "shared_storages": ["_default_"]}))
    .send()
    .await?;
    let text = resp.text().await?;
    assert!(
        !text.contains("isolate"),
        "admin should bypass the rule: {text}"
    );

    Ok(())
}

#[sqlx::test(fixtures("base"))]
async fn test_require_sso(db: Pool<Postgres>) -> anyhow::Result<()> {
    sqlx::raw_sql(
        "INSERT INTO workspace (id, name, owner) VALUES ('sso-ws', 'sso-ws', 'test-user');
         INSERT INTO workspace_settings (workspace_id) VALUES ('sso-ws');
         INSERT INTO group_ (workspace_id, name, summary, extra_perms) VALUES
             ('sso-ws', 'all', 'All users', '{}');
         INSERT INTO usr (workspace_id, email, username, is_admin, role) VALUES
             ('sso-ws', 'test@windmill.dev', 'test-user', true, 'Admin');
         INSERT INTO password (email, login_type, verified, username) VALUES
             ('sso@windmill.dev', 'google', true, 'sso-user'),
             ('pw@windmill.dev', 'password', true, 'pw-user'),
             ('pw-bypass@windmill.dev', 'password', true, 'pw-bypass')",
    )
    .execute(&db)
    .await?;

    let server = ApiServer::start(db.clone()).await?;
    let api = format!("http://localhost:{}/api", server.addr.port());
    let post = |path: String, body: serde_json::Value| {
        authed(client().post(format!("{api}{path}")), "SECRET_TOKEN").json(&body)
    };
    let add = |email: &str| {
        post(
            "/w/sso-ws/workspaces/add_user".to_string(),
            json!({"email": email, "is_admin": false, "operator": false}),
        )
    };

    let resp = post(
        "/w/sso-ws/workspaces/protection_rules".to_string(),
        json!({"name": "sso", "rules": ["RequireSso"], "bypass_groups": [], "bypass_users": ["pw-bypass"]}),
    )
    .send()
    .await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);

    let resp = add("pw@windmill.dev").send().await?;
    let status = resp.status();
    let text = resp.text().await?;
    assert_eq!(status, 400, "a password account must not join: {text}");
    assert!(text.contains("requires SSO"), "{text}");

    for email in ["sso@windmill.dev", "pw-bypass@windmill.dev"] {
        let resp = add(email).send().await?;
        assert_eq!(resp.status(), 201, "{email}: {}", resp.text().await?);
    }

    let to_password = |email: &str| {
        post(
            format!("/users/set_login_type/{email}"),
            json!({"login_type": "password"}),
        )
    };
    let resp = to_password("sso@windmill.dev").send().await?;
    assert_eq!(resp.status(), 400, "{}", resp.text().await?);
    let login_type: String =
        sqlx::query_scalar("SELECT login_type FROM password WHERE email = 'sso@windmill.dev'")
            .fetch_one(&db)
            .await?;
    assert_eq!(login_type, "google");

    // A bypasser is not held by the rule.
    let resp = to_password("pw-bypass@windmill.dev").send().await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);

    // Every new member is in `all`, so bypassing it admits anyone.
    let resp = post(
        "/w/sso-ws/workspaces/protection_rules/sso".to_string(),
        json!({"name": "sso", "rules": ["RequireSso"], "bypass_groups": ["all"], "bypass_users": []}),
    )
    .send()
    .await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);
    let resp = add("pw@windmill.dev").send().await?;
    assert_eq!(resp.status(), 201, "{}", resp.text().await?);

    Ok(())
}

/// A job of `test-user-2` of `kind` running `runnable` (path, version), under `parent` when
/// given, and a token for it.
async fn job_token(
    db: &Pool<Postgres>,
    kind: &str,
    runnable: (&str, Option<i64>),
    parent: Option<uuid::Uuid>,
) -> anyhow::Result<(uuid::Uuid, String)> {
    let id = uuid::Uuid::new_v4();
    sqlx::query(
        "INSERT INTO v2_job_queue (id, workspace_id, scheduled_for, running)
            VALUES ($1, 'lock-ws', now() + interval '1 day', false);",
    )
    .bind(id)
    .execute(db)
    .await?;
    sqlx::query(
        "INSERT INTO v2_job (id, workspace_id, created_by, permissioned_as, permissioned_as_email,
            kind, script_lang, tag, parent_job, runnable_path, runnable_id)
        VALUES ($1, 'lock-ws', 'test-user-2', 'u/test-user-2', 'test2@windmill.dev',
            $2::job_kind, 'deno', 'deno', $3, $4, $5)",
    )
    .bind(id)
    .bind(kind)
    .bind(parent)
    .bind(runnable.0)
    .bind(runnable.1)
    .execute(db)
    .await?;
    sqlx::query(
        "INSERT INTO job_perms (job_id, email, username, is_admin, is_operator, folders, groups,
            workspace_id)
        VALUES ($1, 'test2@windmill.dev', 'test-user-2', false, false, '{}', '{}', 'lock-ws')",
    )
    .bind(id)
    .execute(db)
    .await?;
    let token = windmill_common::auth::create_token_for_owner(
        db,
        "lock-ws",
        "u/test-user-2",
        "ephemeral-script",
        300,
        "test2@windmill.dev",
        &id,
        None,
        None,
    )
    .await?;
    Ok((id, token))
}

/// The writes `setResource`, `setState` and `setVariable` make pass the deploy rules when the
/// job and every job above it run deployed code, and only then. Its own workspace keeps the
/// process-wide rule cache from mixing with the other tests' `test-workspace` rules.
#[sqlx::test(fixtures("base"))]
async fn test_deployed_job_writes_values_under_deploy_rules(
    db: Pool<Postgres>,
) -> anyhow::Result<()> {
    initialize_tracing().await;
    set_jwt_secret().await;
    sqlx::raw_sql(
        "INSERT INTO workspace (id, name, owner) VALUES ('lock-ws', 'lock-ws', 'test-user');
         INSERT INTO workspace_settings (workspace_id) VALUES ('lock-ws');
         INSERT INTO group_ (workspace_id, name, summary, extra_perms) VALUES
             ('lock-ws', 'all', 'All users', '{}');
         INSERT INTO usr (workspace_id, email, username, is_admin, role) VALUES
             ('lock-ws', 'test@windmill.dev', 'test-user', true, 'Admin'),
             ('lock-ws', 'test2@windmill.dev', 'test-user-2', false, 'User')",
    )
    .execute(&db)
    .await?;
    invalidate_protection_rules_cache("lock-ws");
    let server = ApiServer::start(db.clone()).await?;
    let base = format!("http://localhost:{}/api/w/lock-ws", server.addr.port());

    let resp = authed(
        client().post(format!("{base}/resources/create")),
        "SECRET_TOKEN_2",
    )
    .json(&json!({"path": "u/test-user-2/record", "value": {"n": 0}, "resource_type": "any"}))
    .send()
    .await?;
    assert_eq!(resp.status(), 201, "{}", resp.text().await?);
    let resp = authed(client().post(format!("{base}/variables/create")), "SECRET_TOKEN_2")
        .json(&json!({"path": "u/test-user-2/counter", "value": "0", "is_secret": false, "description": ""}))
        .send()
        .await?;
    assert_eq!(resp.status(), 201, "{}", resp.text().await?);
    let resp = authed(
        client().post(format!("{base}/scripts/create")),
        "SECRET_TOKEN_2",
    )
    .json(&new_script("u/test-user-2/writer", "writer"))
    .send()
    .await?;
    assert_eq!(resp.status(), 201, "{}", resp.text().await?);
    let resp = authed(
        client().post(format!("{base}/flows/create")),
        "SECRET_TOKEN_2",
    )
    .json(&new_flow("u/test-user-2/flow", "flow"))
    .send()
    .await?;
    assert_eq!(resp.status(), 201, "{}", resp.text().await?);
    let script_hash: i64 = sqlx::query_scalar(
        "SELECT hash FROM script WHERE workspace_id = 'lock-ws' AND path = 'u/test-user-2/writer'",
    )
    .fetch_one(&db)
    .await?;
    let flow_version: i64 = sqlx::query_scalar(
        "SELECT id FROM flow_version WHERE workspace_id = 'lock-ws' AND path = 'u/test-user-2/flow'",
    )
    .fetch_one(&db)
    .await?;
    let writer = ("u/test-user-2/writer", Some(script_hash));

    let resp = authed(
        client().post(format!("{base}/workspaces/protection_rules")),
        "SECRET_TOKEN",
    )
    .json(&json!({
        "name": "lock",
        "rules": ["DisableDirectDeployment"],
        "bypass_users": [],
        "bypass_groups": []
    }))
    .send()
    .await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);
    invalidate_protection_rules_cache("lock-ws");

    let update_value = |token: String| {
        authed(
            client().post(format!(
                "{base}/resources/update_value/u/test-user-2/record"
            )),
            &token,
        )
        .json(&json!({"value": {"n": 1}}))
        .send()
    };

    let resp = update_value("SECRET_TOKEN_2".to_string()).await?;
    assert_eq!(resp.status(), 403, "the user's own edit stays blocked");

    let (_, script) = job_token(&db, "script", writer, None).await?;
    let resp = update_value(script.clone()).await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);
    let resp = authed(client().post(format!("{base}/resources/create")), &script)
        .json(&json!({"path": "u/test-user-2/state", "value": 1, "resource_type": "state"}))
        .send()
        .await?;
    assert_eq!(resp.status(), 201, "{}", resp.text().await?);
    // An upsert would rewrite the existing resource's type: only a create is a value write.
    let resp = authed(
        client().post(format!("{base}/resources/create?update_if_exists=true")),
        &script,
    )
    .json(&json!({"path": "u/test-user-2/record", "value": 2, "resource_type": "state"}))
    .send()
    .await?;
    assert!(!resp.status().is_success(), "{}", resp.text().await?);
    let record_type: String = sqlx::query_scalar(
        "SELECT resource_type FROM resource WHERE workspace_id = 'lock-ws'
            AND path = 'u/test-user-2/record'",
    )
    .fetch_one(&db)
    .await?;
    assert_eq!(record_type, "any");
    // Marking a resource workspace-specific marks the variables it links too.
    let resp = authed(client().post(format!("{base}/resources/create")), &script)
        .json(
            &json!({"path": "u/test-user-2/linked", "value": "$var:u/test-user-2/counter",
            "resource_type": "any", "ws_specific": true}),
        )
        .send()
        .await?;
    assert_eq!(resp.status(), 403, "{}", resp.text().await?);
    let marked: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM ws_specific WHERE workspace_id = 'lock-ws'
            AND path = 'u/test-user-2/counter')",
    )
    .fetch_one(&db)
    .await?;
    assert!(!marked);
    let resp = authed(
        client().post(format!("{base}/variables/update/u/test-user-2/counter")),
        &script,
    )
    .json(&json!({"value": "1"}))
    .send()
    .await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);
    // Renaming the variable is configuration, not a value write.
    let resp = authed(
        client().post(format!("{base}/variables/update/u/test-user-2/counter")),
        &script,
    )
    .json(&json!({"path": "u/test-user-2/moved"}))
    .send()
    .await?;
    assert_eq!(resp.status(), 403, "{}", resp.text().await?);

    // An inline step stored in a deployed flow's value runs as a `preview` job.
    let flow_path = "u/test-user-2/flow";
    let (flow, _) = job_token(&db, "flow", (flow_path, Some(flow_version)), None).await?;
    let (_, inline_step) =
        job_token(&db, "preview", ("u/test-user-2/flow/a", None), Some(flow)).await?;
    let resp = update_value(inline_step).await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);

    let (_, preview) = job_token(&db, "preview", writer, None).await?;
    let resp = update_value(preview).await?;
    assert_eq!(resp.status(), 403, "{}", resp.text().await?);

    let (_, hub) = job_token(&db, "script_hub", ("hub/1/setter", None), None).await?;
    let resp = update_value(hub).await?;
    assert_eq!(resp.status(), 403, "{}", resp.text().await?);

    let (flow_preview, _) = job_token(&db, "flowpreview", (flow_path, None), None).await?;
    let (_, deployed_step) = job_token(&db, "script", writer, Some(flow_preview)).await?;
    let resp = update_value(deployed_step).await?;
    assert_eq!(resp.status(), 403, "{}", resp.text().await?);

    let version: i64 = sqlx::query_scalar(
        "SELECT min(id) FROM resource_version WHERE workspace_id = 'lock-ws'
            AND path = 'u/test-user-2/record'",
    )
    .fetch_one(&db)
    .await?;
    let resp = authed(
        client().post(format!("{base}/resources/history/restore/v/{version}")),
        &script,
    )
    .send()
    .await?;
    assert_eq!(resp.status(), 403, "{}", resp.text().await?);

    Ok(())
}

/// Schedules and triggers are deployed items: the deploy rules hold their writes, except turning
/// one off.
#[sqlx::test(fixtures("base"))]
async fn test_deploy_rules_hold_schedules_and_triggers(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    sqlx::raw_sql(
        "INSERT INTO workspace (id, name, owner) VALUES ('sched-lock-ws', 'sched-lock-ws', 'test-user');
         INSERT INTO workspace_settings (workspace_id) VALUES ('sched-lock-ws');
         INSERT INTO group_ (workspace_id, name, summary, extra_perms) VALUES
             ('sched-lock-ws', 'all', 'All users', '{}'),
             ('sched-lock-ws', 'schedulers', '', '{}');
         INSERT INTO usr (workspace_id, email, username, is_admin, role) VALUES
             ('sched-lock-ws', 'test@windmill.dev', 'test-user', true, 'Admin'),
             ('sched-lock-ws', 'test2@windmill.dev', 'test-user-2', false, 'User');
         INSERT INTO usr_to_group (workspace_id, usr, group_) VALUES
             ('sched-lock-ws', 'test-user-2', 'schedulers')",
    )
    .execute(&db)
    .await?;
    invalidate_protection_rules_cache("sched-lock-ws");
    let server = ApiServer::start(db.clone()).await?;
    let base = format!(
        "http://localhost:{}/api/w/sched-lock-ws",
        server.addr.port()
    );
    let send = |method: reqwest::Method, route: &str, body: Option<serde_json::Value>| {
        let mut req = authed(
            client().request(method, format!("{base}/{route}")),
            "SECRET_TOKEN_2",
        );
        if let Some(body) = body {
            req = req.json(&body);
        }
        async move {
            let resp = req.send().await.unwrap();
            (resp.status().as_u16(), resp.text().await.unwrap())
        }
    };
    let schedule = |path: &str| {
        json!({"path": path, "schedule": "0 0 0 * * *", "timezone": "UTC",
               "script_path": "u/test-user-2/s", "is_flow": false, "enabled": true})
    };
    let post = reqwest::Method::POST;
    let delete = reqwest::Method::DELETE;

    let (s, b) = send(
        post.clone(),
        "scripts/create",
        Some(new_script("u/test-user-2/s", "s")),
    )
    .await;
    assert_eq!(s, 201, "{b}");
    let (s, b) = send(
        post.clone(),
        "schedules/create",
        Some(schedule("u/test-user-2/sched")),
    )
    .await;
    assert_eq!(s, 200, "{b}");
    #[cfg(feature = "http_trigger")]
    let route = |path: &str, route_path: &str| {
        json!({
            "path": path, "script_path": "u/test-user-2/s", "is_flow": false,
            "mode": "enabled", "route_path": route_path, "request_type": "async",
            "authentication_method": "none", "http_method": "post", "is_static_website": false,
            "workspaced_route": true, "wrap_body": false, "raw_string": false,
        })
    };
    #[cfg(feature = "http_trigger")]
    {
        let body = route("u/test-user-2/route", "open_route");
        let (s, b) = send(post.clone(), "http_triggers/create", Some(body)).await;
        assert_eq!(s, 201, "{b}");
    }

    let resp = authed(
        client().post(format!("{base}/workspaces/protection_rules")),
        "SECRET_TOKEN",
    )
    .json(
        &json!({"name": "lock", "rules": ["DisableDirectDeployment"],
                  "bypass_users": [], "bypass_groups": []}),
    )
    .send()
    .await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);
    invalidate_protection_rules_cache("sched-lock-ws");

    let (s, b) = send(
        post.clone(),
        "schedules/create",
        Some(schedule("u/test-user-2/new")),
    )
    .await;
    assert_eq!(s, 403, "create: {b}");
    let (s, b) = send(
        post.clone(),
        "schedules/update/u/test-user-2/sched",
        Some(json!({"schedule": "0 0 1 * * *", "timezone": "UTC"})),
    )
    .await;
    assert_eq!(s, 403, "update: {b}");
    let (s, b) = send(delete.clone(), "schedules/delete/u/test-user-2/sched", None).await;
    assert_eq!(s, 403, "delete: {b}");
    let set_enabled = |enabled: bool| {
        send(
            post.clone(),
            "schedules/setenabled/u/test-user-2/sched",
            Some(json!({"enabled": enabled})),
        )
    };
    let (s, b) = set_enabled(false).await;
    assert_eq!(s, 200, "disable: {b}");
    let (s, b) = set_enabled(true).await;
    assert_eq!(s, 403, "enable: {b}");

    #[cfg(feature = "http_trigger")]
    {
        let new_route = route("u/test-user-2/new_route", "locked_route");
        let (s, b) = send(
            post.clone(),
            "http_triggers/create",
            Some(new_route.clone()),
        )
        .await;
        assert_eq!(s, 403, "http trigger create: {b}");
        let (s, b) = send(
            post.clone(),
            "http_triggers/create_many",
            Some(json!([new_route])),
        )
        .await;
        assert_eq!(s, 403, "http trigger create_many: {b}");
        let set_mode = |mode: &str| {
            send(
                post.clone(),
                "http_triggers/setmode/u/test-user-2/route",
                Some(json!({"mode": mode})),
            )
        };
        let (s, b) = set_mode("disabled").await;
        assert_eq!(s, 200, "http trigger disable: {b}");
        let (s, b) = set_mode("enabled").await;
        assert_eq!(s, 403, "http trigger enable: {b}");
        let (s, b) = send(
            delete.clone(),
            "http_triggers/delete/u/test-user-2/route",
            None,
        )
        .await;
        assert_eq!(s, 403, "http trigger delete: {b}");
    }

    // A bypass limited to schedules opens them alone, and has to hold in every ruleset with a deploy rule.
    let set_bypass = |name: &'static str, body: serde_json::Value| {
        let req = authed(
            client().post(format!("{base}/workspaces/protection_rules/{name}")),
            "SECRET_TOKEN",
        )
        .json(&body);
        async move {
            let resp = req.send().await.unwrap();
            invalidate_protection_rules_cache("sched-lock-ws");
            (resp.status().as_u16(), resp.text().await.unwrap())
        }
    };
    let lock = |bypasser: serde_json::Value| {
        json!({"rules": ["DisableDirectDeployment", "RestrictDeployToDeployers"],
               "bypassers": [bypasser]})
    };
    // Each would exempt from every kind of item if its `kinds` were ignored.
    for kinds in [
        json!({"kinds": ["script"]}),
        json!({"kinds": []}),
        json!({"kinds": null}),
        json!({"kind": "schedule"}),
    ] {
        let mut row = kinds.clone();
        row["users"] = json!(["test-user-2"]);
        let (s, b) = set_bypass("lock", lock(row)).await;
        assert!(s == 400 || s == 422, "{kinds}: {s} {b}");
    }
    let (s, b) = set_bypass(
        "lock",
        lock(json!({"groups": ["schedulers"], "kinds": ["schedule"]})),
    )
    .await;
    assert_eq!(s, 200, "{b}");

    // A client that predates `bypassers` states the two lists alone, and keeps the row.
    let mut old_client = lock(json!({}));
    old_client.as_object_mut().unwrap().remove("bypassers");
    old_client["bypass_groups"] = json!([]);
    old_client["bypass_users"] = json!([]);
    let (s, b) = set_bypass("lock", old_client).await;
    assert_eq!(s, 200, "{b}");
    let mut disagreeing = lock(json!({"users": ["test-user-2"]}));
    disagreeing["bypass_users"] = json!([]);
    let (s, b) = set_bypass("lock", disagreeing).await;
    assert_eq!(s, 400, "disagreeing lists: {b}");

    let (s, b) = set_enabled(true).await;
    assert_eq!(s, 200, "bypassed enable: {b}");
    let (s, b) = send(
        post.clone(),
        "schedules/create",
        Some(schedule("u/test-user-2/new")),
    )
    .await;
    assert_eq!(s, 200, "bypassed create: {b}");
    let (s, b) = send(delete.clone(), "schedules/delete/u/test-user-2/new", None).await;
    assert_eq!(s, 200, "bypassed delete: {b}");
    let (s, b) = send(
        post.clone(),
        "scripts/create",
        Some(new_script("u/test-user-2/s2", "s2")),
    )
    .await;
    assert_eq!(s, 403, "script under a schedule bypass: {b}");
    #[cfg(feature = "http_trigger")]
    {
        let body = route("u/test-user-2/new_route", "locked_route");
        let (s, b) = send(post.clone(), "http_triggers/create", Some(body)).await;
        assert_eq!(s, 403, "http trigger under a schedule bypass: {b}");

        let (s, b) = set_bypass(
            "lock",
            lock(json!({"users": ["test-user-2"], "kinds": ["http"]})),
        )
        .await;
        assert_eq!(s, 200, "{b}");
        let body = route("u/test-user-2/new_route", "locked_route");
        let (s, b) = send(post.clone(), "http_triggers/create", Some(body)).await;
        assert_eq!(s, 201, "bypassed http trigger: {b}");
        let (s, b) = set_enabled(true).await;
        assert_eq!(s, 403, "schedule under an http bypass: {b}");
        let (s, b) = set_bypass(
            "lock",
            lock(json!({"groups": ["schedulers"], "kinds": ["schedule"]})),
        )
        .await;
        assert_eq!(s, 200, "{b}");
    }

    let resp = authed(
        client().post(format!("{base}/workspaces/protection_rules")),
        "SECRET_TOKEN",
    )
    .json(
        &json!({"name": "second", "rules": ["DisableDirectDeployment"],
                  "bypass_users": [], "bypass_groups": []}),
    )
    .send()
    .await?;
    assert_eq!(resp.status(), 200, "{}", resp.text().await?);
    invalidate_protection_rules_cache("sched-lock-ws");
    let (s, b) = send(
        post.clone(),
        "schedules/create",
        Some(schedule("u/test-user-2/new")),
    )
    .await;
    assert_eq!(s, 403, "bypassed in one of two rulesets: {b}");

    Ok(())
}
