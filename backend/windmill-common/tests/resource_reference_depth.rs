use serde_json::json;
use sqlx::{Pool, Postgres};
use windmill_common::workspaces::{
    get_datatable_resource_from_db_unchecked, get_ducklake_from_db_unchecked,
    transform_json_value_unchecked,
};

const WORKSPACE: &str = "test-workspace";

async fn put_resource(db: &Pool<Postgres>, path: &str, value: serde_json::Value) {
    sqlx::query(
        "INSERT INTO resource (workspace_id, path, value, resource_type, created_by) \
         VALUES ($1, $2, $3, 'postgresql', 'test-user')",
    )
    .bind(WORKSPACE)
    .bind(path)
    .bind(value)
    .execute(db)
    .await
    .unwrap();
}

async fn point_settings_at(db: &Pool<Postgres>, path: &str) {
    sqlx::query(
        "UPDATE workspace_settings SET \
         datatable = jsonb_build_object('datatables', jsonb_build_object('main', \
             jsonb_build_object('database', jsonb_build_object( \
                 'resource_type', 'postgresql', 'resource_path', $2::text)))), \
         ducklake = jsonb_build_object('ducklakes', jsonb_build_object('main', \
             jsonb_build_object( \
                 'catalog', jsonb_build_object('resource_type', 'postgresql', 'resource_path', $2::text), \
                 'storage', jsonb_build_object('path', 'lake')))) \
         WHERE workspace_id = $1",
    )
    .bind(WORKSPACE)
    .bind(path)
    .execute(db)
    .await
    .unwrap();
}

fn is_cycle_error<T>(r: windmill_common::error::Result<T>) -> bool {
    r.is_err_and(|e| e.to_string().contains("references itself"))
}

#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn circular_resource_references_end_in_an_error(db: Pool<Postgres>) {
    put_resource(&db, "u/test-user/self", json!("$res:u/test-user/self")).await;
    put_resource(&db, "u/test-user/a", json!({"inner": "$res:u/test-user/b"})).await;
    put_resource(&db, "u/test-user/b", json!(["$res:u/test-user/a"])).await;

    for path in ["u/test-user/self", "u/test-user/a"] {
        let reference = json!(format!("$res:{path}"));
        assert!(is_cycle_error(
            transform_json_value_unchecked(&reference, WORKSPACE, &db).await
        ));
        point_settings_at(&db, path).await;
        assert!(is_cycle_error(
            get_datatable_resource_from_db_unchecked(&db, WORKSPACE, "main").await
        ));
        assert!(is_cycle_error(
            get_ducklake_from_db_unchecked("main", WORKSPACE, &db).await
        ));
    }
}

/// `top` holds 300 references to `mid`, which holds 300 references to `leaf`: 90k copies
/// of a 1 KB value.
async fn put_fanned_out_resources(db: &Pool<Postgres>) {
    let refs = |path: &str| {
        serde_json::Value::Object(
            (0..300)
                .map(|i| (format!("k{i}"), json!(format!("$res:{path}"))))
                .collect(),
        )
    };
    put_resource(db, "u/test-user/leaf", json!("x".repeat(1024))).await;
    put_resource(db, "u/test-user/mid", refs("u/test-user/leaf")).await;
    put_resource(db, "u/test-user/top", refs("u/test-user/mid")).await;
}

#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn fanned_out_resource_references_end_in_an_error(db: Pool<Postgres>) {
    put_fanned_out_resources(&db).await;
    let started = std::time::Instant::now();
    let r = transform_json_value_unchecked(&json!("$res:u/test-user/top"), WORKSPACE, &db).await;
    assert!(r.is_err_and(|e| e.to_string().contains("copies more than")));
    assert!(started.elapsed() < std::time::Duration::from_secs(10));

    let mid = transform_json_value_unchecked(&json!("$res:u/test-user/mid"), WORKSPACE, &db)
        .await
        .unwrap();
    assert_eq!(mid.as_object().unwrap().len(), 300);
    assert_eq!(mid["k0"], json!("x".repeat(1024)));
}

#[sqlx::test(migrations = "../migrations", fixtures("base"))]
async fn chained_resource_references_resolve(db: Pool<Postgres>) {
    put_resource(
        &db,
        "u/test-user/one",
        json!({"host": "$res:u/test-user/two", "port": 5432}),
    )
    .await;
    put_resource(&db, "u/test-user/two", json!("$res:u/test-user/three")).await;
    put_resource(&db, "u/test-user/three", json!("db.internal")).await;

    let resolved =
        transform_json_value_unchecked(&json!("$res:u/test-user/one"), WORKSPACE, &db).await;
    assert_eq!(
        resolved.unwrap(),
        json!({"host": "db.internal", "port": 5432})
    );
}
