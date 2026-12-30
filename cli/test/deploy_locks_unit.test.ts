import { afterAll, expect, test } from "bun:test";
import { OpenAPI } from "../gen/index.ts";
import { waitForLocks } from "../src/core/deploy_locks.ts";

// Successive answers per item; the last one repeats.
let answers: Record<string, unknown[]> = {};

const server = Bun.serve({
  port: 0,
  fetch(req) {
    const path = new URL(req.url).pathname.split("/p/")[1];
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
    "f/flow": [{ lock_error_logs: "" }, {}],
    "f/bad_flow": [{ lock_error_logs: "step a failed" }],
  };
  const failed = await waitForLocks("w", [
    ...["f/ok", "f/codebase", "f/bad", "f/unreadable"].map(script),
    ...["f/flow", "f/bad_flow"].map(flow),
    { kind: "resource", path: "f/resource" },
  ]);
  expect(failed.map((f) => f.path).sort()).toEqual([
    "f/bad",
    "f/bad_flow",
    "f/unreadable",
  ]);
});

test("a lock that never lands is a failure", async () => {
  answers = { "f/stuck": [{}] };
  expect(await waitForLocks("w", [script("f/stuck")], 0)).toEqual([
    { ...script("f/stuck"), error: "its lock is still not generated" },
  ]);
});
