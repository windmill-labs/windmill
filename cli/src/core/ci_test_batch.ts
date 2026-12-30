import * as wmill from "../../gen/services.gen.ts";
import * as log from "./log.ts";

type CiTestedKind = "script" | "flow" | "resource";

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

function listPaths(paths: string[]): string {
  const more = paths.length > 5 ? ` and ${paths.length - 5} more` : "";
  return paths.slice(0, 5).join(", ") + more;
}

const POLL_MS = 2000;
const MAX_WAIT_MS = 10 * 60 * 1000;

/**
 * Queue the CI tests of everything deployed since `openCiTestBatch`, once none
 * of it is still being locked. The server does the waiting; one that predates
 * `defer` answers without `deferred`, and is polled instead. After `MAX_WAIT_MS`
 * the tests are queued regardless, so a stuck lock job cannot leave the batch
 * untested.
 */
export async function closeCiTestBatch(workspace: string): Promise<string[]> {
  const items = [...(batch?.values() ?? [])];
  batch = undefined;
  if (items.length === 0) return [];
  const deadline = Date.now() + MAX_WAIT_MS;
  let announced = false;
  try {
    while (true) {
      const ignorePending = Date.now() >= deadline;
      const res = await wmill.triggerCiTestsBatch({
        workspace,
        requestBody: { items, ignore_pending: ignorePending, defer: true },
      });
      if (res.deferred) {
        log.info(
          `The server will queue the CI tests once the locks of ${listPaths(res.pending)} are generated. Each tested item shows their results, or why one did not run`,
        );
        return [];
      }
      if (res.pending.length === 0 || ignorePending) {
        if (res.job_ids.length > 0) {
          log.info(`Queued ${res.job_ids.length} CI test job(s)`);
        }
        // Absent from servers that predate it.
        for (const s of res.skipped ?? []) {
          log.warn(
            `CI test ${s.test_script_path} for ${s.tested_item} not run: ${s.reason}`,
          );
        }
        return res.job_ids;
      }
      if (!announced) {
        log.info(
          `Waiting for lock generation of ${listPaths(res.pending)} before running CI tests...`,
        );
        announced = true;
      }
      await new Promise((r) => setTimeout(r, POLL_MS));
    }
  } catch (e: any) {
    // A server that predates this endpoint already ran the tests on each deploy.
    if (e?.status === 404) return [];
    log.warn(`Failed to queue CI tests: ${e?.body ?? e?.message ?? e}`);
    return [];
  }
}
