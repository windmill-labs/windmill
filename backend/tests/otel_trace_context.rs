//! The OpenTelemetry trace context `push` stores on a job while tracing is on: the caller's
//! trace when the job's effective `_wm_traceparent` is valid, else the UUID trace of its
//! `flow_innermost_root_job` (or its own ID).

use std::collections::HashMap;
use std::sync::atomic::Ordering;

use serde_json::{json, value::RawValue};
use sqlx::{Pool, Postgres};
use uuid::Uuid;
use windmill_common::jobs::{JobPayload, JobTraceContext, WM_TRACEPARENT};
use windmill_common::OTEL_TRACING_ENABLED;
use windmill_queue::{PushArgs, PushIsolationLevel};

const CALLER: &str = "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-00";
const OTHER_CALLER: &str = "00-11111111111111111111111111111111-2222222222222222-01";

fn tp(v: &str) -> HashMap<String, Box<RawValue>> {
    HashMap::from([(
        WM_TRACEPARENT.to_string(),
        serde_json::value::to_raw_value(&json!(v)).unwrap(),
    )])
}

async fn push(
    db: &Pool<Postgres>,
    args: &HashMap<String, Box<RawValue>>,
    extra: Option<HashMap<String, Box<RawValue>>>,
    parent_job: Option<Uuid>,
    root_job: Option<Uuid>,
    flow_innermost_root_job: Option<Uuid>,
) -> anyhow::Result<(Uuid, Option<JobTraceContext>)> {
    let (id, tx) = windmill_queue::push(
        db,
        PushIsolationLevel::IsolatedRoot(db.clone()),
        "test-workspace",
        JobPayload::Noop,
        PushArgs { args, extra },
        "test-user",
        "test@windmill.dev",
        "u/test-user".to_string(),
        None,
        None,
        None,
        None,
        parent_job,
        root_job,
        flow_innermost_root_job,
        None,
        false,
        false,
        None,
        true,
        None,
        None,
        None,
        None,
        None,
        false,
        None,
        None,
        None,
        None,
    )
    .await?;
    tx.commit().await?;
    let stored = sqlx::query_scalar::<_, Option<JobTraceContext>>(
        "SELECT otel_trace_context FROM v2_job WHERE id = $1",
    )
    .bind(id)
    .fetch_one(db)
    .await?;
    Ok((id, stored))
}

fn caller(tp: &str) -> ([u8; 16], [u8; 8], u8) {
    let p: Vec<&str> = tp.split('-').collect();
    let mut t = [0u8; 16];
    let mut s = [0u8; 8];
    hex::decode_to_slice(p[1], &mut t).unwrap();
    hex::decode_to_slice(p[2], &mut s).unwrap();
    (t, s, u8::from_str_radix(p[3], 16).unwrap())
}

#[sqlx::test(fixtures("base"))]
async fn push_decides_the_trace_once(db: Pool<Postgres>) -> anyhow::Result<()> {
    // One test: the flag is process-wide, and the tracing-off case must not race the others.
    OTEL_TRACING_ENABLED.store(false, Ordering::SeqCst);
    let (_, stored) = push(&db, &tp(CALLER), None, None, None, None).await?;
    assert_eq!(stored, None, "nothing is decided while tracing is off");

    OTEL_TRACING_ENABLED.store(true, Ordering::SeqCst);
    let none = HashMap::new();
    let root = Uuid::new_v4();
    let (ct, cs, cf) = caller(CALLER);
    let (ot, os, of) = caller(OTHER_CALLER);
    let check =
        |name: &str, stored: Option<JobTraceContext>, want: ([u8; 16], Option<[u8; 8]>, u8)| {
            let stored = stored.unwrap_or_else(|| panic!("{name}: no context stored"));
            assert_eq!(
                (stored.trace_id, stored.caller_span_id, stored.trace_flags),
                want,
                "{name}"
            );
        };
    let uuid_trace = |id: Uuid| (id.as_u128().to_be_bytes(), None, 1);

    // A root job: its own trace, or its caller's (flags kept, `-00` included).
    let (id, s) = push(&db, &none, None, None, None, None).await?;
    check("root", s, uuid_trace(id));
    let (_, s) = push(&db, &tp(CALLER), None, None, None, None).await?;
    check("root with a caller", s, (ct, Some(cs), cf));

    // A step, a tool or a handler: `flow_innermost_root_job`'s trace, or the caller's when its
    // args carry one (flow steps inherit it, agent tools and error handlers don't).
    let (_, s) = push(&db, &none, None, Some(root), None, Some(root)).await?;
    check("step", s, uuid_trace(root));
    let (_, s) = push(&db, &tp(CALLER), None, Some(root), None, Some(root)).await?;
    check("step under a caller", s, (ct, Some(cs), cf));
    // A standalone WAC task or native retry: a parent, no innermost root.
    let (id, s) = push(&db, &none, None, Some(root), Some(root), None).await?;
    check("parent without innermost root", s, uuid_trace(id));
    // `root_job` alone doesn't choose the trace; only the innermost root does.
    let (id, s) = push(&db, &none, None, None, Some(root), None).await?;
    check("root_job without innermost root", s, uuid_trace(id));

    // `extra` wins over `args`, as it does in the stored args, valid or not.
    let (_, s) = push(&db, &tp(CALLER), Some(tp(OTHER_CALLER)), None, None, None).await?;
    check("valid extra over args", s, (ot, Some(os), of));
    let (id, s) = push(&db, &tp(CALLER), Some(tp("garbage")), None, None, None).await?;
    check("invalid extra over args", s, uuid_trace(id));
    Ok(())
}

#[test]
fn trace_context_round_trips_and_skips_unknown_fields() {
    let c = JobTraceContext::new(Some(CALLER), Uuid::new_v4());
    assert_eq!(JobTraceContext::from_bytes(&c.to_bytes()), Some(c));
    let wire = serde_json::to_string(&c).unwrap();
    assert_eq!(wire.len(), 2 + 2 * 26, "sent as the hex of its bytes");
    assert_eq!(serde_json::from_str::<JobTraceContext>(&wire).unwrap(), c);

    // A field added later sets the next presence bit and is appended: this reader keeps the rest.
    let mut newer = c.to_bytes();
    newer[0] |= 0b10;
    newer.extend_from_slice(&[7; 8]);
    assert_eq!(JobTraceContext::from_bytes(&newer), Some(c));
}
