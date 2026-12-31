import { afterAll, expect, test } from "bun:test";
import { OpenAPI } from "../gen/index.ts";
import {
  ciTestBatchDeployed,
  closeCiTestBatch,
  openCiTestBatch,
  runCiTestBatch,
} from "../src/core/ci_test_batch.ts";

const REPLACED = "00000000-0000-4000-8000-000000000001";
const REPLACEMENT = "00000000-0000-4000-8000-000000000002";
const PASSING = "00000000-0000-4000-8000-000000000003";
const UNREADABLE = "00000000-0000-4000-8000-000000000004";

let batchResponse: Record<string, unknown> = {};
let batchRequests: any[] = [];
let failNextBatch = false;

const server = Bun.serve({
  port: 0,
  async fetch(req) {
    const url = new URL(req.url);
    if (url.pathname.endsWith("/trigger_ci_tests_batch")) {
      batchRequests.push(await req.json());
      if (failNextBatch) {
        failNextBatch = false;
        return new Response("pool timed out", { status: 400 });
      }
      return Response.json(batchResponse);
    }
    const id = url.pathname.split("/").pop()!;
    if (url.pathname.includes("/get_result_maybe/")) {
      // What a token restricted to other tags is told, however long it asks.
      if (id === UNREADABLE) return Response.json({ completed: false });
      return Response.json(
        {
          [REPLACED]: {
            completed: true,
            success: true,
            is_skipped: true,
            result: `Debounced by ${REPLACEMENT}`,
          },
          [REPLACEMENT]: {
            completed: true,
            success: false,
            result: { error: { message: "expected 42" } },
          },
          [PASSING]: { completed: true, success: true, result: true },
        }[id],
      );
    }
    if (id === UNREADABLE) return new Response("not found", { status: 404 });
    return Response.json({ id, script_path: `f/tests/${id.slice(-1)}` });
  },
});
const previousBase = OpenAPI.BASE;
OpenAPI.BASE = `http://localhost:${server.port}/api`;
afterAll(() => {
  OpenAPI.BASE = previousBase;
  server.stop(true);
});

function deploy(response: Record<string, unknown>) {
  batchResponse = response;
  batchRequests = [];
  openCiTestBatch();
  ciTestBatchDeployed("script", "f/a");
}

test("waiting reports the outcome of the run that replaced a queued one, and the tests not run", async () => {
  deploy({
    pending: [],
    job_ids: [REPLACED, PASSING],
    skipped: [
      { test_script_path: "f/tests/s", tested_item: "script/f/a", reason: "no author" },
    ],
    lock_failed: [],
  });
  failNextBatch = true;
  const res = await runCiTestBatch("w");
  expect(batchRequests.map((r) => r.defer)).toEqual([false, false]);
  expect(res.passed).toEqual([{ path: "f/tests/3", job_id: PASSING }]);
  expect(res.failed).toEqual([
    { path: "f/tests/s", error: "not run for script/f/a: no author" },
    { path: "f/tests/2", job_id: REPLACEMENT, error: "expected 42" },
  ]);
});

test("passing tests do not vouch for a push they could not check", async () => {
  const failures = async (response: Record<string, unknown>) => {
    deploy({ pending: [], job_ids: [PASSING], skipped: [], ...response });
    return (await runCiTestBatch("w")).failed.map((f) => f.path);
  };
  expect(await failures({ lock_failed: [] })).toEqual([]);
  expect(await failures({ lock_failed: ["f/a"] })).toEqual(["f/a"]);
  expect(await failures({ lock_failed: [], job_ids: [UNREADABLE] })).toEqual([UNREADABLE]);
  expect(await failures({ lock_failed: [], job_ids: [], unsupported: true })).toEqual([""]);
  // A server that cannot tell which locks failed.
  expect(await failures({})).toEqual([""]);
});

test("a push that does not wait hands the batch over in one call", async () => {
  deploy({ pending: ["f/a"], job_ids: [], skipped: [], deferred: true });
  await closeCiTestBatch("w");
  expect(batchRequests.map((r) => r.defer)).toEqual([true]);
});
