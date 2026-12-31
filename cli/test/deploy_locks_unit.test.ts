import { afterAll, expect, test } from "bun:test";
import { sep as SEP } from "node:path";
import { OpenAPI } from "../gen/index.ts";
import { lockedItemsOf } from "../src/commands/sync/sync.ts";
import { waitForLocks } from "../src/core/deploy_locks.ts";

// Successive answers per item; the last one repeats.
let answers: Record<string, unknown[]> = {};

const server = Bun.serve({
  port: 0,
  fetch(req) {
    const url = new URL(req.url).pathname;
    const path = url.split("/p/")[1] ?? url.split("/").pop()!;
    const queue = answers[path];
    if (!queue) return new Response("not found", { status: 404 });
    const answer = queue.length > 1 ? queue.shift() : queue[0];
    if (answer === 500) return new Response("down", { status: 500 });
    return Response.json(answer);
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
  answers = {
    "f/stuck": [{}],
    "f/dedicated": [{ dedicated_worker: true, hash: "h1" }],
    h1: [{ job_id: "gone" }],
  };
  const items = [
    script("f/stuck"),
    { ...script("f/dedicated"), unchanged: true },
  ];
  const error = "its lock is still not generated";
  expect(await waitForLocks("w", items, 0)).toEqual(
    items.map((i) => ({ ...i, error })),
  );
});

test("reports what an earlier push left without a lock", async () => {
  answers = {
    "f/bad": [{ lock_error_logs: "no such package" }],
    "f/bad_flow": [{ lock_error_logs: "step a failed", job_id: "gone" }],
    "f/cancelled": [{ lock_error_logs: "", job_id: "cancelled" }],
    cancelled: [{ type: "CompletedJob", success: false, canceled: true }],
    // Relocked since its own job failed.
    "f/flow": [{ job_id: "cancelled" }],
    "f/dedicated": [{ lock: "x", dedicated_worker: true, hash: "h1" }],
    h1: [{ job_id: "gone" }],
  };
  const items = [
    ...["f/bad", "f/dedicated"].map(script),
    ...["f/bad_flow", "f/cancelled", "f/flow"].map(flow),
  ];
  const failed = await waitForLocks(
    "w",
    [...items, flow("f/not_deployed")].map((i) => ({ ...i, unchanged: true })),
  );
  expect(failed.map((f) => f.path).sort()).toEqual([
    "f/bad",
    "f/bad_flow",
    "f/cancelled",
  ]);
});

test("a temporary server error is retried", async () => {
  answers = { "f/ok": [500, { lock: "" }] };
  expect(await waitForLocks("w", [script("f/ok")])).toEqual([]);
});

test("finds the scripts and flows of a folder", () => {
  const files = [
    "f/a.script.yaml",
    "f/a.py",
    "f/source_only.ts",
    "f/folder__mod/script.yaml",
    "f/folder__mod/helper.ts",
    "f/b.flow/flow.yaml",
    "f/b.flow/step.ts",
    "f/c.app/inline.ts",
    "f/r.resource.yaml",
    "migrations/datatable/main/20260101000000_init.up.sql",
  ].map((f) => f.replaceAll("/", SEP));
  expect(lockedItemsOf(files)).toEqual([
    script("f/a"),
    script("f/source_only"),
    script("f/folder"),
    flow("f/b"),
  ]);
});
