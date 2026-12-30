import { afterAll, expect, test } from "bun:test";
import { OpenAPI } from "../gen/index.ts";
import { findFailedLocks, waitForLocks } from "../src/core/deploy_locks.ts";

// Successive answers per item; the last one repeats.
let answers: Record<string, unknown[]> = {};

const server = Bun.serve({
  port: 0,
  fetch(req) {
    const url = new URL(req.url).pathname;
    const path = url.split("/p/")[1] ?? url.split("/").pop()!;
    const queue = answers[path];
    if (!queue) return new Response("not found", { status: 404 });
    return Response.json(queue.length > 1 ? queue.shift() : queue[0]);
  },
});
const previousBase = OpenAPI.BASE;
OpenAPI.BASE = `http://localhost:${server.port}/api`;
afterAll(() => {
  OpenAPI.BASE = previousBase;
  server.stop(true);
});

const script = (path: string) => ({ kind: "script" as const, path });
const flow = (path: string) => ({ kind: "flow" as const, path });

test("waits for every lock and reports the ones that failed", async () => {
  answers = {
    "f/ok": [{}, { lock: "" }],
    "f/codebase": [{ codebase: "x" }],
    "f/bad": [{ lock_error_logs: "no such package" }],
    // The job of the version decides, not the error of its flow.
    "f/flow": [{ lock_error_logs: "of an earlier version", job_id: "ok" }],
    "f/bad_flow": [{ job_id: "bad" }],
    // Deployed with a lock, that its job then fails to replace.
    "f/dedicated": [{ lock: "x", dedicated_worker: true, hash: "h1" }],
    h1: [{ job_id: "bad" }],
    ok: [{ type: "QueuedJob" }, { type: "CompletedJob", success: true }],
    bad: [{ type: "CompletedJob", success: false }],
  };
  const failed = await waitForLocks("w", [
    ...["f/ok", "f/codebase", "f/bad", "f/dedicated", "f/unreadable"].map(script),
    ...["f/flow", "f/bad_flow"].map(flow),
    { kind: "resource", path: "f/resource" },
  ]);
  expect(failed.map((f) => f.path).sort()).toEqual([
    "f/bad",
    "f/bad_flow",
    "f/dedicated",
    "f/unreadable",
  ]);
});

test("a lock that never lands is a failure", async () => {
  answers = { "f/stuck": [{}] };
  expect(await waitForLocks("w", [script("f/stuck")], 0)).toEqual([
    { ...script("f/stuck"), error: "its lock is still not generated" },
  ]);
});

test("finds what an earlier push left without a lock", async () => {
  answers = {
    list: [
      [
        { path: "f/bad", has_deploy_errors: true },
        { path: "f/not_local", has_deploy_errors: true },
        { path: "f/ok", has_deploy_errors: false },
      ],
    ],
    "f/bad": [{ lock_error_logs: "no such package" }],
    "f/bad_flow": [{ lock_error_logs: "step a failed" }],
    "f/flow": [{}],
  };
  const failed = await findFailedLocks("w", [
    ...["f/bad", "f/ok"].map(script),
    ...["f/flow", "f/bad_flow", "f/not_deployed"].map(flow),
  ]);
  expect(failed.map((f) => f.path).sort()).toEqual(["f/bad", "f/bad_flow"]);
});
