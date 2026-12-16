use sqlx::{Pool, Postgres};
use windmill_common::get_flow_version_info_for_run_by_version;

#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn only_the_latest_flow_version_runs_on_behalf_of(db: Pool<Postgres>) {
    sqlx::raw_sql(
        "INSERT INTO flow_version (id, workspace_id, path, value, schema, created_by) VALUES
            (100, 'test-workspace', 'f/t/a', '{}', '{}', 'u'),
            (101, 'test-workspace', 'f/t/a', '{}', '{}', 'u');
         INSERT INTO flow (workspace_id, path, summary, description, value, edited_by, schema,
                           extra_perms, versions, on_behalf_of)
         VALUES ('test-workspace', 'f/t/a', '', '', '{}', 'u', '{}', '{}', '{100,101}', 'u/test-user')",
    )
    .execute(&db)
    .await
    .unwrap();

    let run_as = |v| {
        let db = db.clone();
        async move {
            get_flow_version_info_for_run_by_version(&db, v, "test-workspace", "f/t/a")
                .await
                .unwrap()
                .on_behalf_of
        }
    };
    assert_eq!(run_as(101).await.as_deref(), Some("u/test-user"));
    assert_eq!(run_as(100).await, None);
}
