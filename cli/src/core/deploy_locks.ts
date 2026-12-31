import * as wmill from "../../gen/services.gen.ts";
import {
  type CiTestedKind,
  errorMessage,
  isRefusal,
  MAX_FAILED_POLLS,
  POLL_MS,
  STATUS_CONCURRENCY,
} from "./ci_test_batch.ts";
import * as log from "./log.ts";

export type Item = {
  kind: CiTestedKind;
  path: string;
  /** Not deployed by this push: an earlier one may have left it without a lock. */
  unchanged?: boolean;
};
export type LockFailure = Item & { error: string };

const MAX_WAIT_MS = 10 * 60 * 1000;

/** The error of the job, "" once it succeeded, undefined while it runs. */
async function jobOutcome(
  workspace: string,
  id: string,
): Promise<string | undefined> {
  const job = await wmill.getJob({ workspace, id, noLogs: true, noCode: true });
  if (job.type !== "CompletedJob") return undefined;
  const result = job.result as any;
  // A job replaced by a later one ends as a success: the replacement decides.
  const replacedBy =
    typeof result === "string"
      ? result.match(/^Debounced by ([0-9a-f-]{36})$/)?.[1]
      : undefined;
  if (replacedBy) return jobOutcome(workspace, replacedBy);
  if (job.success) return "";
  return job.canceled
    ? "its lock job was cancelled"
    : (result?.error?.message ?? "its lock job failed");
}

/** The outcome of an item's latest job, or `otherwise` when that job is gone. */
async function jobOutcomeOr(
  workspace: string,
  id: string,
  { unchanged }: Item,
  otherwise: string | undefined,
): Promise<string | undefined> {
  try {
    return await jobOutcome(workspace, id);
  } catch (e: any) {
    // Old jobs are deleted.
    if (unchanged && e?.status === 404) return otherwise;
    throw e;
  }
}

/** The error of a failed lock, "" once locked, undefined while neither is known. */
async function lockOutcome(
  workspace: string,
  item: Item,
): Promise<string | undefined> {
  const { kind, path, unchanged } = item;
  if (kind === "flow") {
    // The error is the flow's, not the version's: a job of an earlier version or
    // of an import can still change it, so the version's own job decides.
    const { lock_error_logs, job_id } = await wmill.getFlowDeploymentStatus({
      workspace,
      path,
    });
    const recorded = lock_error_logs === "" ? undefined : (lock_error_logs ?? "");
    // A relock since then can have changed what the job of an earlier push left.
    if (!job_id || (unchanged && recorded !== undefined)) return recorded;
    const outcome = await jobOutcomeOr(workspace, job_id, item, recorded);
    return outcome && (lock_error_logs || outcome);
  }
  const script = await wmill.getScriptByPath({ workspace, path });
  if (script.lock_error_logs != null) {
    return script.lock_error_logs || "no logs";
  }
  // A codebase script carries its imports in its bundle and is never locked.
  const recorded = script.lock != null || script.codebase ? "" : undefined;
  if (script.dedicated_worker) {
    // Its job runs even when it was deployed with a lock, and can still fail it.
    const { job_id } = await wmill.getScriptDeploymentStatus({
      workspace,
      hash: script.hash,
    });
    if (job_id) return jobOutcomeOr(workspace, job_id, item, recorded);
  }
  return recorded;
}

/**
 * Wait for the latest version of each script and flow to be locked, and return
 * those that were not. An outcome that cannot be read is a failure, and so are
 * those still unknown once none was settled for `maxWaitMs`: a cancelled lock job
 * leaves its script without one.
 */
export async function waitForLocks(
  workspace: string,
  items: Item[],
  maxWaitMs = MAX_WAIT_MS,
): Promise<LockFailure[]> {
  let waiting = items.filter((i) => i.kind !== "resource");
  const failed: LockFailure[] = [];
  let deadline = Date.now() + maxWaitMs;
  let announced = false;
  let failedPolls = 0;
  while (true) {
    const next: Item[] = [];
    let pollError: unknown;
    for (let i = 0; i < waiting.length; i += STATUS_CONCURRENCY) {
      await Promise.all(
        waiting.slice(i, i + STATUS_CONCURRENCY).map(async (item) => {
          try {
            const error = await lockOutcome(workspace, item);
            if (error === undefined) next.push(item);
            else if (error) failed.push({ ...item, error });
          } catch (e: any) {
            // Not deployed: the push reported why.
            if (item.unchanged && e?.status === 404) return;
            if (isRefusal(e)) {
              failed.push({
                ...item,
                error: `its lock cannot be read: ${errorMessage(e)}`,
              });
              return;
            }
            pollError = e;
            next.push(item);
          }
        }),
      );
    }
    if (next.length < waiting.length) deadline = Date.now() + maxWaitMs;
    waiting = next;
    if (waiting.length === 0) return failed;
    failedPolls = pollError ? failedPolls + 1 : 0;
    const gaveUp =
      failedPolls >= MAX_FAILED_POLLS
        ? `its lock cannot be read: ${errorMessage(pollError)}`
        : Date.now() >= deadline
          ? "its lock is still not generated"
          : undefined;
    if (gaveUp) {
      return [...failed, ...waiting.map((i) => ({ ...i, error: gaveUp }))];
    }
    if (!announced) {
      log.info(
        `Waiting for the locks of ${waiting.length} script(s) and flow(s) to be generated...`,
      );
      announced = true;
    }
    await new Promise((r) => setTimeout(r, POLL_MS));
  }
}
