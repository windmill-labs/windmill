//! What a caller who cannot see a dbt script gets from a run of it.
//!
//! The share-link case: `require_job_read_access` has already let them through
//! to the job, so `asset_graph_for` is handed the run — but the project itself
//! is not theirs to read. The graph's SHAPE must survive that and its model SQL
//! must not, and the two are decided by different predicates. Resolving the
//! version from the caller's `script` access instead of from the job emptied the
//! whole dbt half, and every later fix in this area re-touched one of the two.

use sqlx::{Pool, Postgres};
use windmill_api_assets::{
    asset_graph_for, dbt_column_lineage_for, ColumnLineageQuery, GraphQuery, PinnedRun,
};
use windmill_api_auth::ApiAuthed;
use windmill_common::db::UserDB;

const WS: &str = "test-workspace";
const PATH: &str = "f/private/proj";
const HASH: i64 = 42;

/// A member of the workspace with no grant on `f/private` — the reason someone
/// is sent a share link in the first place.
fn outsider() -> ApiAuthed {
    ApiAuthed {
        email: "outsider@windmill.dev".to_string(),
        username: "outsider".to_string(),
        is_admin: false,
        is_operator: false,
        groups: vec![],
        folders: vec![],
        scopes: None,
        username_override: None,
        username_override_is_token_label: false,
        is_session_token: false,
        token_prefix: None,
        read_only: false,
        job_id: None,
        credential_expiry: None,
        mcp_client: None,
        via_ext_jwt: false,
        capabilities: Some(windmill_common::roles::RoleCapabilities::FULL),
        allowed_ips: None,
        admin_withheld: false,
        super_admin_withheld: false,
    }
}

async fn seed(db: &Pool<Postgres>, job: uuid::Uuid) {
    sqlx::query!(
        "INSERT INTO folder (workspace_id, name, display_name, owners, extra_perms)
         VALUES ($1, 'private', 'private', '{}', '{}')",
        WS
    )
    .execute(db)
    .await
    .unwrap();
    sqlx::query!(
        "INSERT INTO script (workspace_id, hash, path, summary, description, content,
                             created_by, language, lock)
         VALUES ($1, $2, $3, '', '', 'profile: {}', 'test-user', 'dbt', '')",
        WS,
        HASH,
        PATH,
    )
    .execute(db)
    .await
    .unwrap();
    sqlx::query!(
        "INSERT INTO dbt_graph_snapshot (workspace_id, script_path, script_hash, job_id, digest)
         VALUES ($1, $2, $3, $4, 'd')",
        WS,
        PATH,
        HASH,
        job
    )
    .execute(db)
    .await
    .unwrap();
    sqlx::query!(
        r#"INSERT INTO dbt_node (workspace_id, script_path, script_hash, job_id, unique_id,
                                 resource_type, name, asset_path, raw_code, tags, description,
                                 columns, freshness)
           VALUES ($1, $2, $3, $4, 'model.p.orders', 'model', 'orders',
                   'u/a/wh/analytics/orders', 'select 1', '{finance}', 'daily order facts',
                   '{"order_id": {"description": "natural key"}}'::jsonb,
                   '{"warn_after": {"count": 12, "period": "hour"}}'::jsonb)"#,
        WS,
        PATH,
        HASH,
        job
    )
    .execute(db)
    .await
    .unwrap();
    // The relation it reads, and the column edge between them.
    sqlx::query!(
        "INSERT INTO dbt_node (workspace_id, script_path, script_hash, job_id, unique_id,
                               resource_type, name, asset_path, tags)
         VALUES ($1, $2, $3, $4, 'model.p.raw_orders', 'model', 'raw_orders',
                 'u/a/wh/analytics/raw_orders', '{}')",
        WS,
        PATH,
        HASH,
        job
    )
    .execute(db)
    .await
    .unwrap();
    sqlx::query!(
        "INSERT INTO dbt_column_edge (workspace_id, script_path, script_hash, job_id,
                                      parent_unique_id, parent_column, child_unique_id,
                                      child_column, lineage_kind)
         VALUES ($1, $2, $3, $4, 'model.p.raw_orders', 'id', 'model.p.orders', 'order_id',
                 'copy')",
        WS,
        PATH,
        HASH,
        job
    )
    .execute(db)
    .await
    .unwrap();
    // A test node, for the arguments it carries: `accepted_values` spells out a
    // column's domain.
    sqlx::query!(
        r#"INSERT INTO dbt_node (workspace_id, script_path, script_hash, job_id, unique_id,
                                 resource_type, name, tags, test_kind, test_column, test_args,
                                 attached_node)
           VALUES ($1, $2, $3, $4, 'test.p.accepted_values_orders_status', 'test',
                   'accepted_values_orders_status', '{}', 'accepted_values', 'status',
                   '{"values": ["gold", "silver"]}'::jsonb, 'model.p.orders')"#,
        WS,
        PATH,
        HASH,
        job
    )
    .execute(db)
    .await
    .unwrap();
}

/// Everything on a node that the project's author wrote, rather than the shape
/// of the relation it produces.
const AUTHORED: [&str; 5] = [
    "select 1",
    "daily order facts",
    "finance",
    "natural key",
    "gold",
];

fn query() -> GraphQuery {
    GraphQuery { asset_kinds: Some("dbt".to_string()), folder: None, dbt_script_hash: None }
}

/// Pinned to a run they are entitled to, the outsider gets the model — and
/// nothing its author wrote. Both halves matter: dropping the first is the blank
/// Models panel under working progress rows, dropping the second hands the
/// project's source and documentation to anyone holding a link.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn a_pinned_run_survives_no_access_to_its_script(db: Pool<Postgres>) {
    let job = uuid::Uuid::from_u128(7);
    seed(&db, job).await;

    let pinned = PinnedRun { job_id: job, script_path: PATH.to_string(), script_hash: Some(HASH) };
    let res = asset_graph_for(
        &outsider(),
        WS,
        UserDB::new(db.clone()),
        db.clone(),
        query(),
        Some(pinned),
    )
    .await
    .unwrap();
    let body = serde_json::to_value(&res.0).unwrap();

    let nodes = body["dbt_nodes"]
        .as_array()
        .or(body["assets"].as_array())
        .unwrap();
    assert!(
        !nodes.is_empty(),
        "a run the caller may read must render, whatever their access to the project: {body}"
    );
    assert_eq!(
        body["dbt_snapshot_job"],
        serde_json::json!(job),
        "and the marker must agree with it, or the page polls the graph 40 times"
    );
    for authored in AUTHORED {
        assert!(
            !body.to_string().contains(authored),
            "`{authored}` is the project's, and stays behind access to it: {body}"
        );
    }
    assert!(
        body.to_string().contains("u/a/wh/analytics/orders"),
        "while the relation the run wrote is what the page is for: {body}"
    );

    // The same read by someone who may open the project: the gate has to be the
    // caller's access, not a field this endpoint stopped serving.
    let seen = asset_graph_for(
        &ApiAuthed { is_admin: true, ..outsider() },
        WS,
        UserDB::new(db.clone()),
        db.clone(),
        query(),
        Some(PinnedRun { job_id: job, script_path: PATH.to_string(), script_hash: Some(HASH) }),
    )
    .await
    .unwrap();
    let seen = serde_json::to_value(&seen.0).unwrap().to_string();
    for authored in AUTHORED {
        assert!(
            seen.contains(authored),
            "`{authored}` renders for a reader of the project: {seen}"
        );
    }
}

/// Unpinned, the same caller sees nothing of the project: the workspace graph
/// answers for their own access, and this one is not theirs. This is the half
/// that must NOT be relaxed by making the pinned case work.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn without_a_run_the_same_caller_sees_no_dbt_nodes(db: Pool<Postgres>) {
    let job = uuid::Uuid::from_u128(7);
    seed(&db, job).await;

    let res = asset_graph_for(
        &outsider(),
        WS,
        UserDB::new(db.clone()),
        db.clone(),
        query(),
        None,
    )
    .await
    .unwrap();
    let body = serde_json::to_value(&res.0).unwrap();
    assert!(
        !body.to_string().contains("orders"),
        "an unpinned graph is the caller's own view of the workspace: {body}"
    );
}

/// Archiving retires the script; it must not retire the runs that already
/// happened. The pinned read resolves versions through a CTE that skips archived
/// rows, so nothing about the CURRENT workspace graph depends on the sidecar
/// surviving — which is exactly why deleting it looks safe and is not.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn archiving_the_script_leaves_its_finished_runs_renderable(db: Pool<Postgres>) {
    let job = uuid::Uuid::from_u128(7);
    seed(&db, job).await;
    sqlx::query!(
        "UPDATE script SET archived = true WHERE workspace_id = $1 AND hash = $2",
        WS,
        HASH
    )
    .execute(&db)
    .await
    .unwrap();

    let admin = ApiAuthed { is_admin: true, ..outsider() };
    let pinned = PinnedRun { job_id: job, script_path: PATH.to_string(), script_hash: Some(HASH) };
    let res = asset_graph_for(
        &admin,
        WS,
        UserDB::new(db.clone()),
        db.clone(),
        query(),
        Some(pinned),
    )
    .await
    .unwrap();
    assert!(
        serde_json::to_value(&res.0)
            .unwrap()
            .to_string()
            .contains("orders"),
        "a completed run of an archived version still renders its models"
    );

    let now = asset_graph_for(
        &admin,
        WS,
        UserDB::new(db.clone()),
        db.clone(),
        query(),
        None,
    )
    .await
    .unwrap();
    assert!(
        !serde_json::to_value(&now.0)
            .unwrap()
            .to_string()
            .contains("model.p.orders"),
        "while the workspace graph, which describes what is live, drops it"
    );
}

/// `extra_perms` is a grant on a ROW, so a path recreated with narrower ones
/// leaves the old version readable to whoever the old row named. The source
/// probe therefore has to name the version it is about to return: matched on
/// the path alone, that stale grant answered for the pinned version's SQL and
/// handed a viewer the body of a project they were never given.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn an_old_grant_at_the_same_path_does_not_expose_a_newer_version(db: Pool<Postgres>) {
    const V2: i64 = 43;
    let v1_job = uuid::Uuid::from_u128(7);
    let v2_job = uuid::Uuid::from_u128(8);
    seed(&db, v1_job).await;

    // The version the outsider WAS granted, archived — the shape the grant
    // outlives the deploy in.
    sqlx::query!(
        r#"UPDATE script SET archived = true, extra_perms = '{"u/outsider": true}'::jsonb
            WHERE workspace_id = $1 AND hash = $2"#,
        WS,
        HASH
    )
    .execute(&db)
    .await
    .unwrap();

    // The version they were not.
    sqlx::query!(
        "INSERT INTO script (workspace_id, hash, path, summary, description, content,
                             created_by, language, lock)
         VALUES ($1, $2, $3, '', '', 'profile: {}', 'test-user', 'dbt', '')",
        WS,
        V2,
        PATH,
    )
    .execute(&db)
    .await
    .unwrap();
    sqlx::query!(
        "INSERT INTO dbt_graph_snapshot (workspace_id, script_path, script_hash, job_id, digest)
         VALUES ($1, $2, $3, $4, 'd2')",
        WS,
        PATH,
        V2,
        v2_job
    )
    .execute(&db)
    .await
    .unwrap();
    sqlx::query!(
        "INSERT INTO dbt_node (workspace_id, script_path, script_hash, job_id, unique_id,
                               resource_type, name, asset_path, raw_code, tags)
         VALUES ($1, $2, $3, $4, 'model.p.orders', 'model', 'orders',
                 'u/a/wh/analytics/orders', 'select 2', '{}')",
        WS,
        PATH,
        V2,
        v2_job
    )
    .execute(&db)
    .await
    .unwrap();

    let pinned = PinnedRun { job_id: v2_job, script_path: PATH.to_string(), script_hash: Some(V2) };
    let res = asset_graph_for(
        &outsider(),
        WS,
        UserDB::new(db.clone()),
        db.clone(),
        query(),
        Some(pinned),
    )
    .await
    .unwrap();
    let body = serde_json::to_value(&res.0).unwrap().to_string();

    assert!(
        body.contains("orders"),
        "the run they were given still renders its models: {body}"
    );
    assert!(
        !body.contains("select 2"),
        "but not the SQL of a version their grant never covered: {body}"
    );
}

/// The editor's own graph, keyed to the parse job and to no version.
async fn seed_editor_graph(db: &Pool<Postgres>, job: uuid::Uuid) {
    sqlx::query!(
        "INSERT INTO dbt_graph_snapshot (workspace_id, script_path, script_hash, job_id, digest)
         VALUES ($1, $2, NULL, $3, 'd')",
        WS,
        PATH,
        job
    )
    .execute(db)
    .await
    .unwrap();
    sqlx::query!(
        r#"INSERT INTO dbt_node (workspace_id, script_path, script_hash, job_id, unique_id,
                                 resource_type, name, asset_path, raw_code, tags)
           VALUES ($1, $2, NULL, $3, 'model.p.draft', 'model', 'draft',
                   'u/a/wh/analytics/draft', 'select 3', '{}'),
                  ($1, $2, NULL, $3, 'model.p.draft_src', 'model', 'draft_src',
                   'u/a/wh/analytics/draft_src', 'select 4', '{}')"#,
        WS,
        PATH,
        job
    )
    .execute(db)
    .await
    .unwrap();
    // A version-less row's `script_hash` is NULL on both sides of every join and
    // every visibility check, and `= NULL` is never true — so the column edges
    // need the same NULL arm the node query has, or a buffer parse renders its
    // columns and none of their lineage.
    sqlx::query!(
        "INSERT INTO dbt_column_edge (workspace_id, script_path, script_hash, job_id,
                                      parent_unique_id, parent_column, child_unique_id,
                                      child_column, lineage_kind)
         VALUES ($1, $2, NULL, $3, 'model.p.draft_src', 'raw', 'model.p.draft', 'clean', 'mod')",
        WS,
        PATH,
        job
    )
    .execute(db)
    .await
    .unwrap();
}

/// A buffer parse is the third provenance: no deployed version behind it, and
/// its models are ones no `asset` row has heard of. It renders when pinned to
/// the job that produced it — the only way in — and its SQL comes with it, since
/// it exists because this caller's own parse job wrote the buffer.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn an_editor_graph_renders_only_through_its_own_job(db: Pool<Postgres>) {
    let job = uuid::Uuid::from_u128(7);
    seed(&db, job).await;
    let parse = uuid::Uuid::from_u128(9);
    seed_editor_graph(&db, parse).await;

    let admin = ApiAuthed { is_admin: true, ..outsider() };
    let pinned = asset_graph_for(
        &admin,
        WS,
        UserDB::new(db.clone()),
        db.clone(),
        query(),
        Some(PinnedRun { job_id: parse, script_path: PATH.to_string(), script_hash: None }),
    )
    .await
    .unwrap();
    let body = serde_json::to_value(&pinned.0).unwrap();
    assert!(
        body.to_string().contains("u/a/wh/analytics/draft"),
        "the buffer's own models render: {body}"
    );
    assert!(
        body.to_string().contains("select 3"),
        "and their SQL, which is what the caller just wrote: {body}"
    );
    assert_eq!(
        body["dbt_snapshot_job"],
        serde_json::json!(parse),
        "labelled as a graph of its own, so the editor can say where it came from"
    );
    assert!(
        !body.to_string().contains("select 1"),
        "and the deployed version's models are not mixed into it: {body}"
    );

    // Through the PATH — which is what the workspace graph and every run of the
    // deployed version ask for — a buffer parse must not appear at all. It
    // describes an editor's unsaved state, not what the script owns.
    let workspace = asset_graph_for(
        &admin,
        WS,
        UserDB::new(db.clone()),
        db.clone(),
        query(),
        None,
    )
    .await
    .unwrap();
    let workspace = serde_json::to_value(&workspace.0).unwrap().to_string();
    assert!(
        !workspace.contains("u/a/wh/analytics/draft"),
        "an editor's buffer is not part of the workspace graph: {workspace}"
    );

    let deployed_run = asset_graph_for(
        &admin,
        WS,
        UserDB::new(db.clone()),
        db.clone(),
        query(),
        Some(PinnedRun { job_id: job, script_path: PATH.to_string(), script_hash: Some(HASH) }),
    )
    .await
    .unwrap();
    let deployed_run = serde_json::to_value(&deployed_run.0).unwrap().to_string();
    assert!(
        !deployed_run.contains("u/a/wh/analytics/draft"),
        "nor of a run of the deployed version: {deployed_run}"
    );
}

async fn column_lineage_q(
    db: &Pool<Postgres>,
    authed: &ApiAuthed,
    pairs: Vec<(String, String)>,
    pinned: Option<PinnedRun>,
) -> serde_json::Value {
    let res = dbt_column_lineage_for(
        authed,
        WS,
        UserDB::new(db.clone()),
        ColumnLineageQuery::from_query_pairs(pairs).unwrap(),
        pinned,
    )
    .await
    .unwrap();
    serde_json::to_value(&res.0).unwrap()
}

async fn column_lineage(
    db: &Pool<Postgres>,
    authed: &ApiAuthed,
    asset_paths: &[&str],
    pinned: Option<PinnedRun>,
) -> serde_json::Value {
    let pairs = asset_paths
        .iter()
        .map(|p| ("asset_path".to_string(), p.to_string()))
        .collect();
    column_lineage_q(db, authed, pairs, pinned).await
}

/// The buffer parse's own lineage, which is the case the versionless rows exist
/// for. Its `script_hash` is NULL on both sides of every join and every
/// visibility check, and `= NULL` is never true — so the versionless arm has to
/// be written for it, or a parse renders its columns and none of their lineage.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn an_editor_buffers_column_lineage_answers_through_its_job(db: Pool<Postgres>) {
    let parse = uuid::Uuid::from_u128(9);
    seed(&db, uuid::Uuid::from_u128(7)).await;
    seed_editor_graph(&db, parse).await;
    let admin = ApiAuthed { is_admin: true, ..outsider() };

    let pinned = PinnedRun { job_id: parse, script_path: PATH.to_string(), script_hash: None };
    assert_eq!(
        column_lineage(&db, &admin, &["u/a/wh/analytics/draft"], Some(pinned)).await["edges"],
        serde_json::json!([{
            "from_asset_path": "u/a/wh/analytics/draft_src",
            "from_column": "raw",
            "to_asset_path": "u/a/wh/analytics/draft",
            "to_column": "clean",
            "kind": "mod",
        }]),
    );
    // Unpinned, the same relation resolves through the deployed version, which
    // never heard of the buffer's models.
    assert_eq!(
        column_lineage(&db, &admin, &["u/a/wh/analytics/draft"], None).await["edges"],
        serde_json::json!([]),
        "a buffer's lineage is reachable only through the job that parsed it"
    );
}

/// Being entitled to a RUN is not being entitled to the SQL behind it, and
/// column lineage is that SQL's shape. The pinned graph draws the relations for
/// a share-link viewer and redacts what the author wrote; the lineage is the
/// second, and resolving the version from the job must not be mistaken for
/// deciding that too.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn a_pinned_run_does_not_hand_over_the_projects_column_lineage(db: Pool<Postgres>) {
    let job = uuid::Uuid::from_u128(7);
    seed(&db, job).await;
    let pinned =
        || PinnedRun { job_id: job, script_path: PATH.to_string(), script_hash: Some(HASH) };

    assert_eq!(
        column_lineage(
            &db,
            &outsider(),
            &["u/a/wh/analytics/orders"],
            Some(pinned())
        )
        .await["edges"],
        serde_json::json!([]),
        "the run renders for them, its column-level shape does not"
    );
    assert_eq!(
        column_lineage(
            &db,
            &ApiAuthed { is_admin: true, ..outsider() },
            &["u/a/wh/analytics/orders"],
            Some(pinned())
        )
        .await["edges"],
        serde_json::json!([{
            "from_asset_path": "u/a/wh/analytics/raw_orders",
            "from_column": "id",
            "to_asset_path": "u/a/wh/analytics/orders",
            "to_column": "order_id",
            "kind": "copy",
        }]),
        "while a reader of the project gets it"
    );
}

/// The deployed version of the same two models, plus a `scan` edge beside the
/// direct one: `seed`'s rows are a run's snapshot, and the unpinned answer is
/// the version's own graph.
async fn seed_deployed_orders(db: &Pool<Postgres>) {
    sqlx::query!(
        "INSERT INTO dbt_node (workspace_id, script_path, script_hash, job_id, unique_id,
                               resource_type, name, asset_path, tags)
         VALUES ($1, $2, $3, '00000000-0000-0000-0000-000000000000', 'model.p.raw_orders',
                 'model', 'raw_orders', 'u/a/wh/analytics/raw_orders', '{}'),
                ($1, $2, $3, '00000000-0000-0000-0000-000000000000', 'model.p.orders',
                 'model', 'orders', 'u/a/wh/analytics/orders', '{}')",
        WS,
        PATH,
        HASH,
    )
    .execute(db)
    .await
    .unwrap();
    sqlx::query!(
        "INSERT INTO dbt_column_edge (workspace_id, script_path, script_hash, job_id,
                                      parent_unique_id, parent_column, child_unique_id,
                                      child_column, lineage_kind)
         VALUES ($1, $2, $3, '00000000-0000-0000-0000-000000000000',
                 'model.p.raw_orders', 'id', 'model.p.orders', 'order_id', 'copy'),
                ($1, $2, $3, '00000000-0000-0000-0000-000000000000',
                 'model.p.raw_orders', 'status', 'model.p.orders', 'order_id', 'scan')",
        WS,
        PATH,
        HASH,
    )
    .execute(db)
    .await
    .unwrap();
}

/// A column-level view is the shape of what the author WROTE, so it takes the
/// script's own gate — the same one that keeps `raw_code` behind access to the
/// project. `scan` says the column was read to produce the ROW rather than the
/// value, so it reaches every output column of its model and is never served.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn column_lineage_takes_the_scripts_gate_and_only_the_direct_kinds(db: Pool<Postgres>) {
    seed(&db, uuid::Uuid::from_u128(7)).await;
    seed_deployed_orders(&db).await;

    let admin = ApiAuthed { is_admin: true, ..outsider() };
    assert_eq!(
        column_lineage(&db, &admin, &["u/a/wh/analytics/orders"], None).await["edges"],
        serde_json::json!([{
            "from_asset_path": "u/a/wh/analytics/raw_orders",
            "from_column": "id",
            "to_asset_path": "u/a/wh/analytics/orders",
            "to_column": "order_id",
            "kind": "copy",
        }]),
        "the direct edge, and not the `scan` one beside it"
    );
    assert_eq!(
        column_lineage(&db, &outsider(), &["u/a/wh/analytics/orders"], None).await["edges"],
        serde_json::json!([]),
        "and nothing at all for a caller who cannot read the project"
    );
}

/// One project routinely holds model families that share no column, and the
/// canvas lays out the connected component of the selected relation's columns.
/// Answering with the project's other components sends edges nothing can draw.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn column_lineage_stops_at_the_selected_relations_component(db: Pool<Postgres>) {
    let job = uuid::Uuid::from_u128(7);
    seed(&db, job).await;
    // A second family in the same project version, reaching neither of the two
    // relations `seed` wired together.
    sqlx::query!(
        "INSERT INTO dbt_node (workspace_id, script_path, script_hash, job_id, unique_id,
                               resource_type, name, asset_path, tags)
         VALUES ($1, $2, $3, $4, 'model.p.stock', 'model', 'stock',
                 'u/a/wh/analytics/stock', '{}'),
                ($1, $2, $3, $4, 'model.p.stock_daily', 'model', 'stock_daily',
                 'u/a/wh/analytics/stock_daily', '{}')",
        WS,
        PATH,
        HASH,
        job
    )
    .execute(&db)
    .await
    .unwrap();
    sqlx::query!(
        "INSERT INTO dbt_column_edge (workspace_id, script_path, script_hash, job_id,
                                      parent_unique_id, parent_column, child_unique_id,
                                      child_column, lineage_kind)
         VALUES ($1, $2, $3, $4, 'model.p.stock', 'sku', 'model.p.stock_daily', 'sku', 'copy')",
        WS,
        PATH,
        HASH,
        job
    )
    .execute(&db)
    .await
    .unwrap();

    let admin = ApiAuthed { is_admin: true, ..outsider() };
    let pinned =
        || PinnedRun { job_id: job, script_path: PATH.to_string(), script_hash: Some(HASH) };
    assert_eq!(
        column_lineage(&db, &admin, &["u/a/wh/analytics/orders"], Some(pinned())).await["edges"],
        serde_json::json!([{
            "from_asset_path": "u/a/wh/analytics/raw_orders",
            "from_column": "id",
            "to_asset_path": "u/a/wh/analytics/orders",
            "to_column": "order_id",
            "kind": "copy",
        }]),
        "the orders family, and not the stock one beside it in the same project"
    );
    assert_eq!(
        column_lineage(
            &db,
            &admin,
            &["u/a/wh/analytics/stock_daily"],
            Some(pinned())
        )
        .await["edges"],
        serde_json::json!([{
            "from_asset_path": "u/a/wh/analytics/stock",
            "from_column": "sku",
            "to_asset_path": "u/a/wh/analytics/stock_daily",
            "to_column": "sku",
            "kind": "copy",
        }]),
        "and the other way round — reached from the child end, which is upstream"
    );
}

/// A deployed dbt project in `folder`, declaring `parent`'s relation as a source
/// and deriving `child` from it. `orders → mart → secret_out` is three projects
/// chained through two shared relations.
async fn seed_neighbour_project(
    db: &Pool<Postgres>,
    folder: &str,
    hash: i64,
    parent: (&str, &str),
    child: (&str, &str),
) {
    let path = format!("f/{folder}/proj");
    sqlx::query!(
        "INSERT INTO folder (workspace_id, name, display_name, owners, extra_perms)
         VALUES ($1, $2, $2, '{}', '{}')",
        WS,
        folder
    )
    .execute(db)
    .await
    .unwrap();
    sqlx::query!(
        "INSERT INTO script (workspace_id, hash, path, summary, description, content,
                             created_by, language, lock)
         VALUES ($1, $2, $3, '', '', 'profile: {}', 'test-user', 'dbt', '')",
        WS,
        hash,
        path,
    )
    .execute(db)
    .await
    .unwrap();
    sqlx::query!(
        "INSERT INTO dbt_node (workspace_id, script_path, script_hash, job_id, unique_id,
                               resource_type, name, asset_path, tags)
         VALUES ($1, $2, $3, '00000000-0000-0000-0000-000000000000', 'source.q.' || $4,
                 'source', $4, $5, '{}'),
                ($1, $2, $3, '00000000-0000-0000-0000-000000000000', 'model.q.' || $6,
                 'model', $6, $7, '{}')",
        WS,
        path,
        hash,
        parent.0,
        parent.1,
        child.0,
        child.1,
    )
    .execute(db)
    .await
    .unwrap();
    sqlx::query!(
        "INSERT INTO dbt_column_edge (workspace_id, script_path, script_hash, job_id,
                                      parent_unique_id, parent_column, child_unique_id,
                                      child_column, lineage_kind)
         VALUES ($1, $2, $3, '00000000-0000-0000-0000-000000000000',
                 'source.q.' || $4, 'k', 'model.q.' || $5, 'k', 'copy')",
        WS,
        path,
        hash,
        parent.0,
        child.0,
    )
    .execute(db)
    .await
    .unwrap();
}

/// A trace crosses out of the project it started in, and the gate crosses with
/// it.
///
/// A relation one project produces is another's source, so the component reaches
/// edges the first project's owner set never named — that is what resolving
/// owners to a fixpoint is for. The other half is that the caller's access has
/// to be re-decided for each project discovered on the way: reaching a relation
/// says nothing about who may read the project on the far side of it.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn column_lineage_crosses_projects_only_where_the_caller_may_read_them(db: Pool<Postgres>) {
    seed(&db, uuid::Uuid::from_u128(7)).await;
    seed_deployed_orders(&db).await;
    seed_neighbour_project(
        &db,
        "mid",
        43,
        ("orders", "u/a/wh/analytics/orders"),
        ("mart", "u/a/wh/analytics/mart"),
    )
    .await;
    seed_neighbour_project(
        &db,
        "secret",
        44,
        ("mart", "u/a/wh/analytics/mart"),
        ("secret_out", "u/a/wh/analytics/secret_out"),
    )
    .await;

    let admin = ApiAuthed { is_admin: true, ..outsider() };
    let reached = |body: &serde_json::Value| {
        body["edges"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["to_asset_path"].as_str().unwrap().to_string())
            .collect::<std::collections::BTreeSet<_>>()
    };

    let all = column_lineage(&db, &admin, &["u/a/wh/analytics/orders"], None).await;
    assert_eq!(
        reached(&all),
        [
            "u/a/wh/analytics/mart",
            "u/a/wh/analytics/orders",
            "u/a/wh/analytics/secret_out"
        ]
        .map(String::from)
        .into(),
        "two projects out from the one asked about, not one: {all}"
    );

    // Granted the first two folders and not the third. The edges of the project
    // they may read are theirs; the one beyond it is not, even though the
    // relation joining them is in the answer.
    let partial = ApiAuthed {
        folders: vec![
            ("private".to_string(), false, false),
            ("mid".to_string(), false, false),
        ],
        ..outsider()
    };
    let some = column_lineage(&db, &partial, &["u/a/wh/analytics/orders"], None).await;
    assert_eq!(
        reached(&some),
        ["u/a/wh/analytics/mart", "u/a/wh/analytics/orders"]
            .map(String::from)
            .into(),
        "the trace stops where the caller's access does: {some}"
    );

    // The other half of the same gate, and the half that is hand-written SQL
    // rather than RLS: a token scoped to one folder reaches the projects in it
    // and no others, whatever its grants say.
    let scoped = ApiAuthed {
        is_admin: true,
        scopes: Some(vec!["scripts:read:f/private/*".to_string()]),
        ..outsider()
    };
    let scoped = column_lineage(&db, &scoped, &["u/a/wh/analytics/orders"], None).await;
    assert_eq!(
        reached(&scoped),
        ["u/a/wh/analytics/orders"].map(String::from).into(),
        "and where its scope does: {scoped}"
    );

    // A version pin answers for that version's project alone — the dbt editor,
    // which draws one project as of one deploy. Crossing into `mid` here would
    // annotate that canvas with relations it does not draw.
    let pinned_version = column_lineage_q(
        &db,
        &admin,
        vec![
            (
                "asset_path".to_string(),
                "u/a/wh/analytics/orders".to_string(),
            ),
            ("dbt_script_hash".to_string(), format!("{:016x}", HASH)),
        ],
        None,
    )
    .await;
    assert_eq!(
        reached(&pinned_version),
        ["u/a/wh/analytics/orders"].map(String::from).into(),
        "a version pin does not cross into the project beside it: {pinned_version}"
    );
}

/// The bound on the answer, and that hitting it is said rather than silently
/// cut: a trace that stops reads exactly like one that ends.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn a_component_past_the_bound_is_cut_and_says_so(db: Pool<Postgres>) {
    seed(&db, uuid::Uuid::from_u128(7)).await;
    seed_deployed_orders(&db).await;
    // One direct edge per column pair, more of them than a trace may carry.
    sqlx::query!(
        "INSERT INTO dbt_column_edge (workspace_id, script_path, script_hash, job_id,
                                      parent_unique_id, parent_column, child_unique_id,
                                      child_column, lineage_kind)
         SELECT $1, $2, $3, '00000000-0000-0000-0000-000000000000',
                'model.p.raw_orders', 'c' || i, 'model.p.orders', 'c' || i, 'copy'
           FROM generate_series(1, 6000) i",
        WS,
        PATH,
        HASH,
    )
    .execute(&db)
    .await
    .unwrap();

    let admin = ApiAuthed { is_admin: true, ..outsider() };
    let body = column_lineage(&db, &admin, &["u/a/wh/analytics/orders"], None).await;
    assert_eq!(body["edges"].as_array().unwrap().len(), 5000);
    assert_eq!(body["truncated"], serde_json::json!(true));
}

/// The other side of the same flag: a project big enough to stop the expansion
/// still answers a small component WHOLE, and must not claim it was cut.
///
/// Reaching the size that stops expansion says nothing on its own — nor does a
/// relation whose owners have not been asked about, since those owners are
/// usually the project already in hand. Only a project this caller may read and
/// this answer does not contain is a cut.
#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn a_whole_component_in_a_big_project_is_not_called_cut(db: Pool<Postgres>) {
    seed(&db, uuid::Uuid::from_u128(7)).await;
    seed_deployed_orders(&db).await;
    // A second family, two relations and one edge, sharing no column with the
    // first — the whole of what a selection on it should return.
    sqlx::query!(
        "INSERT INTO dbt_node (workspace_id, script_path, script_hash, job_id, unique_id,
                               resource_type, name, asset_path, tags)
         VALUES ($1, $2, $3, '00000000-0000-0000-0000-000000000000', 'model.p.stock',
                 'model', 'stock', 'u/a/wh/analytics/stock', '{}'),
                ($1, $2, $3, '00000000-0000-0000-0000-000000000000', 'model.p.stock_daily',
                 'model', 'stock_daily', 'u/a/wh/analytics/stock_daily', '{}')",
        WS,
        PATH,
        HASH,
    )
    .execute(&db)
    .await
    .unwrap();
    sqlx::query!(
        "INSERT INTO dbt_column_edge (workspace_id, script_path, script_hash, job_id,
                                      parent_unique_id, parent_column, child_unique_id,
                                      child_column, lineage_kind)
         VALUES ($1, $2, $3, '00000000-0000-0000-0000-000000000000',
                 'model.p.stock', 'sku', 'model.p.stock_daily', 'sku', 'copy')",
        WS,
        PATH,
        HASH,
    )
    .execute(&db)
    .await
    .unwrap();
    // And enough unrelated families beside them to pass the expansion budget.
    sqlx::query!(
        "INSERT INTO dbt_column_edge (workspace_id, script_path, script_hash, job_id,
                                      parent_unique_id, parent_column, child_unique_id,
                                      child_column, lineage_kind)
         SELECT $1, $2, $3, '00000000-0000-0000-0000-000000000000',
                'model.p.raw_orders', 'c' || i, 'model.p.orders', 'c' || i, 'copy'
           FROM generate_series(1, 100000) i",
        WS,
        PATH,
        HASH,
    )
    .execute(&db)
    .await
    .unwrap();

    let admin = ApiAuthed { is_admin: true, ..outsider() };
    let body = column_lineage(&db, &admin, &["u/a/wh/analytics/stock_daily"], None).await;
    assert_eq!(
        body["edges"],
        serde_json::json!([{
            "from_asset_path": "u/a/wh/analytics/stock",
            "from_column": "sku",
            "to_asset_path": "u/a/wh/analytics/stock_daily",
            "to_column": "sku",
            "kind": "copy",
        }]),
    );
    assert_eq!(body["truncated"], serde_json::json!(false));
}
