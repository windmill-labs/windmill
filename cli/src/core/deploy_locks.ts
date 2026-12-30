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

export type Item = { kind: CiTestedKind; path: string };
export type LockFailure = Item & { error: string; unchanged?: boolean };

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

/** The error of a failed lock, "" once locked, undefined while neither is known. */
async function lockOutcome(
  workspace: string,
  { kind, path }: Item,
): Promise<string | undefined> {
  if (kind === "flow") {
    // The error is the flow's, not the version's: a job of an earlier version or
    // of an import can still change it, so the version's own job decides.
    const { lock_error_logs, job_id } = await wmill.getFlowDeploymentStatus({
      workspace,
      path,
    });
    const outcome = job_id
      ? await jobOutcome(workspace, job_id)
      : lock_error_logs === ""
        ? undefined
        : (lock_error_logs ?? "");
    return outcome && (lock_error_logs || outcome);
  }
  const script = await wmill.getScriptByPath({ workspace, path });
  if (script.lock_error_logs != null) {
    return script.lock_error_logs || "no logs";
  }
  if (script.dedicated_worker) {
    // Its job runs even when it was deployed with a lock, and can still fail it.
    const { job_id } = await wmill.getScriptDeploymentStatus({
      workspace,
      hash: script.hash,
    });
    if (job_id) return jobOutcome(workspace, job_id);
  }
  // A codebase script carries its imports in its bundle and is never locked.
  return script.lock != null || script.codebase ? "" : undefined;
}

/**
 * The given scripts and flows whose deployed version failed to lock earlier. A
 * push deploys nothing for an item that did not change, so pushing again after a
 * failure would otherwise pass.
 */
export async function findFailedLocks(
  workspace: string,
  items: Item[],
): Promise<LockFailure[]> {
  const failedScripts = new Set<string>();
  if (items.some((i) => i.kind === "script")) {
    // In one page: the server drops the scripts a scoped token may not read after
    // paging, so a short page does not mean the last one.
    const scripts = await wmill.listScripts({
      workspace,
      perPage: 1_000_000,
      includeWithoutMain: true,
      withoutDescription: true,
    });
    for (const s of scripts) {
      if (s.has_deploy_errors) failedScripts.add(s.path);
    }
  }
  const failed: LockFailure[] = [];
  const toRead = items.filter(
    (i) => i.kind === "flow" || failedScripts.has(i.path),
  );
  for (let i = 0; i < toRead.length; i += STATUS_CONCURRENCY) {
    await Promise.all(
      toRead.slice(i, i + STATUS_CONCURRENCY).map(async (item) => {
        try {
          const { lock_error_logs: error } =
            item.kind === "flow"
              ? await wmill.getFlowDeploymentStatus({
                  workspace,
                  path: item.path,
                })
              : await wmill.getScriptByPath({ workspace, path: item.path });
          if (error) failed.push({ ...item, error });
        } catch (e: any) {
          // Not deployed: the push reported why.
          if (e?.status === 404) return;
          failed.push({
            ...item,
            error: `its lock cannot be read: ${errorMessage(e)}`,
          });
        }
      }),
    );
  }
  return failed;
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
          } catch (e) {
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
