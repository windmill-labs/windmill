//! Try/catch steps: which failures `catch` handles, and which go on to the flow's error handler.

use serde_json::{json, Value};
use sqlx::{Pool, Postgres};
use windmill_common::{flows::FlowValue, jobs::JobPayload};
use windmill_test_utils::*;

fn bash(id: &str, content: &str) -> Value {
    json!({"id": id, "value": {
        "type": "rawscript", "language": "bash", "content": content, "input_transforms": {}
    }})
}

fn echo(id: &str, expr: &str) -> Value {
    json!({"id": id, "value": {
        "type": "rawscript",
        "language": "bash",
        "content": "x=\"$1\"\necho \"$x\"",
        "input_transforms": {"x": {"type": "javascript", "expr": expr}}
    }})
}

fn parallel_loop(id: &str, step: Value) -> Value {
    json!({"id": id, "value": {
        "type": "forloopflow",
        "iterator": {"type": "javascript", "expr": "[1, 2]"},
        "modules": [step],
        "parallel": true,
        "skip_failures": false
    }})
}

/// Sequential, over three items, failing at its second failed iteration.
fn threshold_loop(content: &str) -> Value {
    json!({"id": "l", "value": {
        "type": "forloopflow",
        "iterator": {"type": "javascript", "expr": "[1, 2, 3]"},
        "modules": [{"id": "a", "value": {
            "type": "rawscript",
            "language": "bash",
            "content": format!("x=\"$1\"\n{content}"),
            "input_transforms": {"x": {"type": "javascript", "expr": "flow_input.iter.value"}}
        }}],
        "skip_failures": true,
        "failure_threshold": 2
    }})
}

#[cfg(feature = "quickjs")]
#[sqlx::test(fixtures("base"))]
async fn test_trycatch_catches_step_errors_but_not_kills(db: Pool<Postgres>) -> anyhow::Result<()> {
    initialize_tracing().await;
    let server = ApiServer::start(db.clone()).await?;
    let port = server.addr.port();

    let read_error = || echo("c", "`${error.step_id} ${error.exit_code}`");
    // Name, `try`, `catch`, `catch_if`, and the flow's result, None when its error handler ran.
    let cases = [
        (
            "caught",
            json!([bash("a", "exit 3")]),
            json!([read_error()]),
            None,
            Some("a 3"),
        ),
        (
            "condition false",
            json!([bash("a", "exit 3")]),
            json!([read_error()]),
            Some("error.exit_code === 4"),
            None,
        ),
        (
            "catch fails",
            json!([bash("a", "exit 3")]),
            json!([bash("c", "exit 5")]),
            None,
            None,
        ),
        (
            "failed parallel loop",
            json!([parallel_loop("l", bash("a", "exit 3"))]),
            json!([echo("c", "error.name")]),
            None,
            Some("MultipleErrors"),
        ),
        (
            "killed step",
            json!([bash("a", "kill -9 $$")]),
            json!([read_error()]),
            None,
            None,
        ),
        (
            "step killed in a parallel loop",
            json!([parallel_loop("l", bash("a", "kill -9 $$"))]),
            json!([read_error()]),
            None,
            None,
        ),
        (
            "failure threshold",
            json!([threshold_loop("exit 3")]),
            json!([echo("c", "error.name")]),
            None,
            Some("FailureThresholdReached"),
        ),
        (
            "failure threshold after a kill",
            json!([threshold_loop("[ \"$x\" = 1 ] && kill -9 $$; exit 3")]),
            json!([read_error()]),
            None,
            None,
        ),
    ];

    for (name, try_steps, catch_steps, catch_if, expected) in cases {
        let mut step = json!({"type": "trycatch", "try": try_steps, "catch": catch_steps});
        if let Some(catch_if) = catch_if {
            step["catch_if"] = json!(catch_if);
        }
        let flow: FlowValue = serde_json::from_value(json!({
            "modules": [{"id": "t", "value": step}, echo("z", "results.t")],
            "failure_module": bash("failure", "echo handler")
        }))?;
        let job = run_job_in_new_worker_until_complete(
            &db,
            false,
            JobPayload::RawFlow { value: flow, path: None, restarted_from: None },
            port,
        )
        .await;

        let status = serde_json::to_value(&job.flow_status)?;
        let handler_ran = status["failure_module"]["type"] != "WaitingForPriorSteps";
        let caught = status["continued_on_error"][0]["caught"] == true;
        assert_eq!(job.success, expected.is_some(), "{name}: {status}");
        assert_eq!(handler_ran, expected.is_none(), "{name}: {status}");
        // An error raised by `catch` itself does not undo that the first one was caught.
        assert_eq!(
            caught,
            expected.is_some() || name == "catch fails",
            "{name}: {status}"
        );
        if let Some(expected) = expected {
            assert_eq!(job.json_result(), Some(json!(expected)), "{name}");
        }
    }
    Ok(())
}
