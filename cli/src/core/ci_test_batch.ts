import * as wmill from "../../gen/services.gen.ts";
import type { TriggerCiTestsBatchResponse } from "../../gen/types.gen.ts";
import * as log from "./log.ts";

export type CiTestedKind = "script" | "flow" | "resource";

// A test run between two deploys of a batch resolves its imports against a
// half-deployed workspace, so while a batch is open every deploy asks the
// server to hold its CI tests back, and the batch queues them once at the end.
// Nothing else queues them: a push that dies before `closeCiTestBatch` leaves
// its batch untested.
let batch: Map<string, { kind: CiTestedKind; path: string }> | undefined;

export function openCiTestBatch() {
  batch = new Map();
}

/** The deploy call's `skipCiTests` argument: set only while a batch is open. */
export function ciTestBatchSkip(): { skipCiTests?: boolean } {
  return batch ? { skipCiTests: true } : {};
}

/**
 * Record a deploy made with `ciTestBatchSkip`, once it has succeeded: the batch
 * endpoint refuses an item the caller may not deploy, and with it the batch.
 */
export function ciTestBatchDeployed(kind: CiTestedKind, path: string) {
  batch?.set(`${kind}:${path}`, { kind, path });
}

/** What the open batch has deployed so far. */
export function ciTestBatchItems() {
  return [...(batch?.values() ?? [])];
}

function listPaths(paths: string[]): string {
  const more = paths.length > 5 ? ` and ${paths.length - 5} more` : "";
  return paths.slice(0, 5).join(", ") + more;
}

export const POLL_MS = 2000;
const MAX_WAIT_MS = 10 * 60 * 1000;
export const STATUS_CONCURRENCY = 10;
// About a minute of an unreachable server, longer than a restart takes.
export const MAX_FAILED_POLLS = 30;
const SERVER_TOO_OLD = "this server is too old for its CI tests to be waited for";

/** Not 400: the server answers it for a database hiccup too. */
export const isRefusal = (e: any) => [401, 403, 404].includes(e?.status);

type QueuedCiTests = {
  job_ids: string[];
  skipped: { test_script_path: string; tested_item: string; reason: string }[];
  deferred: boolean;
  /** Why passing tests would not vouch for the push. */
  unverified: { path: string; error: string }[];
};

/**
 * Queue the CI tests of the batch once none of it is still being locked. With
 * `defer` the server does the waiting; one that predates it answers without
 * `deferred`, and is polled instead. After `MAX_WAIT_MS` the tests are queued
 * regardless, so a stuck lock job cannot leave the batch untested.
 */
async function queueCiTests(
  workspace: string,
  items: { kind: CiTestedKind; path: string }[],
  defer: boolean,
): Promise<QueuedCiTests> {
  const deadline = Date.now() + MAX_WAIT_MS;
  let announced = false;
  let failedPolls = 0;
  while (true) {
    const ignorePending = Date.now() >= deadline;
    let res: TriggerCiTestsBatchResponse;
    try {
      res = await wmill.triggerCiTestsBatch({
        workspace,
        requestBody: { items, ignore_pending: ignorePending, defer },
      });
      failedPolls = 0;
    } catch (e) {
      // Pushing again would not queue the tests: nothing is left to push.
      if (defer || isRefusal(e) || ++failedPolls >= MAX_FAILED_POLLS) throw e;
      await new Promise((r) => setTimeout(r, POLL_MS));
      continue;
    }
    if (res.deferred) {
      log.info(
        `The server will queue the CI tests once the locks of ${listPaths(res.pending)} are generated`,
      );
      return { job_ids: [], skipped: [], deferred: true, unverified: [] };
    }
    if (res.pending.length === 0 || ignorePending) {
      if (res.job_ids.length > 0) {
        log.info(`Queued ${res.job_ids.length} CI test job(s)`);
      }
      // Absent from servers that predate it.
      const skipped = res.skipped ?? [];
      for (const s of skipped) {
        log.warn(
          `CI test ${s.test_script_path} for ${s.tested_item} not run: ${s.reason}`,
        );
      }
      return {
        job_ids: res.job_ids,
        skipped,
        deferred: false,
        unverified: unverifiedPaths(res),
      };
    }
    if (!announced) {
      log.info(
        `Waiting for lock generation of ${listPaths(res.pending)} before running CI tests...`,
      );
      announced = true;
    }
    await new Promise((r) => setTimeout(r, POLL_MS));
  }
}

function unverifiedPaths(res: TriggerCiTestsBatchResponse) {
  // Typed as required, but absent from servers that predate it.
  if (res.lock_failed === undefined) {
    return [{ path: "", error: SERVER_TOO_OLD }];
  }
  const unverified = [
    ...res.lock_failed.map((path) => ({
      path,
      error:
        "its lock could not be generated, so passing tests do not vouch for its latest version",
    })),
    ...res.pending.map((path) => ({
      path,
      error: "its lock was still being generated when the tests were queued",
    })),
  ];
  if (res.unsupported) {
    unverified.push({
      path: "",
      error: "CI tests cover the pushed changes, but this server runs none",
    });
  }
  return unverified;
}

function takeBatch() {
  const items = ciTestBatchItems();
  batch = undefined;
  return items;
}

export function errorMessage(e: any): string {
  const body = e?.body ?? e?.message ?? e;
  return typeof body === "string" ? body : (JSON.stringify(body) ?? String(e));
}

/** Have the CI tests of everything deployed since `openCiTestBatch` queued. */
export async function closeCiTestBatch(workspace: string): Promise<void> {
  const items = takeBatch();
  if (items.length === 0) return;
  try {
    const { deferred, job_ids } = await queueCiTests(workspace, items, true);
    if (deferred || job_ids.length > 0) {
      log.info(
        "Their results are not checked by this push: use --wait-ci-tests to wait for them, and exit with an error if one fails",
      );
    }
  } catch (e: any) {
    // A server that predates this endpoint already ran the tests on each deploy.
    if (e?.status === 404) return;
    log.warn(`Failed to queue CI tests: ${errorMessage(e)}`);
  }
}

export type CiTestResults = {
  passed: { path: string; job_id: string }[];
  /** Includes the tests that could not be run. */
  failed: { path: string; job_id?: string; error: string }[];
};

/**
 * `closeCiTestBatch`, then wait for the tests to finish. Anything that leaves
 * the outcome of a test unknown is a failure: the caller gates on the result.
 */
export async function runCiTestBatch(
  workspace: string,
): Promise<CiTestResults> {
  const results: CiTestResults = { passed: [], failed: [] };
  const items = takeBatch();
  if (items.length === 0) return results;
  let queued: QueuedCiTests;
  try {
    queued = await queueCiTests(workspace, items, false);
  } catch (e: any) {
    const error =
      e?.status === 404
        ? SERVER_TOO_OLD
        : `failed to queue the CI tests: ${errorMessage(e)}`;
    log.error(error);
    results.failed.push({ path: "", error });
    return results;
  }
  for (const u of queued.unverified) {
    log.error(u.path ? `${u.path}: ${u.error}` : u.error);
    results.failed.push(u);
  }
  for (const s of queued.skipped) {
    results.failed.push({
      path: s.test_script_path,
      error: `not run for ${s.tested_item}: ${s.reason}`,
    });
  }
  if (queued.job_ids.length === 0) {
    if (results.failed.length === 0) {
      log.info("No CI test covers the pushed changes");
    }
    return results;
  }
  await waitForCiTests(workspace, queued.job_ids, results);
  return results;
}

const PROGRESS_MS = 30_000;

async function waitForCiTests(
  workspace: string,
  jobIds: string[],
  results: CiTestResults,
) {
  log.info(`Waiting for ${jobIds.length} CI test(s) to finish...`);
  const paths = new Map<string, string>();
  let running = new Set(jobIds);
  let failedPolls = 0;
  let lastProgress = Date.now();
  while (running.size > 0) {
    const next = new Set<string>();
    let pollError: unknown;
    const ids = [...running];
    for (let i = 0; i < ids.length; i += STATUS_CONCURRENCY) {
      await Promise.all(
        ids.slice(i, i + STATUS_CONCURRENCY).map(async (id) => {
          try {
            // Read first: a token restricted to some tags sees a job of another
            // tag as never completing, where this read is refused.
            if (!paths.has(id)) {
              const job = await wmill.getJob({
                workspace,
                id,
                noLogs: true,
                noCode: true,
              });
              paths.set(id, job.script_path ?? id);
            }
            const path = paths.get(id)!;
            const res = await wmill.getCompletedJobResultMaybe({
              workspace,
              id,
            });
            if (!res.completed) {
              next.add(id);
              return;
            }
            // A run replaced by one a later deploy queued ends as skipped, which
            // counts as a success: the replacement holds the outcome.
            const replacedBy =
              typeof res.result === "string"
                ? res.result.match(/^Debounced by ([0-9a-f-]{36})$/)?.[1]
                : undefined;
            if (replacedBy) {
              next.add(replacedBy);
              return;
            }
            if (res.success) {
              results.passed.push({ path, job_id: id });
              log.info(`✓ CI test ${path} passed`);
            } else {
              const error =
                (res.result as any)?.error?.message ?? errorMessage(res.result);
              results.failed.push({ path, job_id: id, error });
              log.error(`✗ CI test ${path} failed (job ${id}): ${error}`);
            }
          } catch (e: any) {
            if (isRefusal(e)) {
              const error = `its result cannot be read: ${errorMessage(e)}`;
              results.failed.push({
                path: paths.get(id) ?? id,
                job_id: id,
                error,
              });
              log.error(`✗ CI test job ${id}: ${error}`);
              return;
            }
            pollError = e;
            next.add(id);
          }
        }),
      );
    }
    running = next;
    failedPolls = pollError ? failedPolls + 1 : 0;
    if (failedPolls >= MAX_FAILED_POLLS) {
      const error = `its result cannot be read: ${errorMessage(pollError)}`;
      log.error(`${running.size} CI test(s): ${error}`);
      for (const id of running) {
        results.failed.push({ path: paths.get(id) ?? id, job_id: id, error });
      }
      return;
    }
    if (running.size === 0) return;
    if (Date.now() - lastProgress > PROGRESS_MS) {
      log.info(`${running.size} CI test(s) still queued or running...`);
      lastProgress = Date.now();
    }
    await new Promise((r) => setTimeout(r, POLL_MS));
  }
}
