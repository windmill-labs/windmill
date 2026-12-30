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

type Item = { kind: CiTestedKind; path: string };
type LockFailure = Item & { error: string };

const MAX_WAIT_MS = 10 * 60 * 1000;

/** The error of a failed lock, "" once locked, undefined while neither is known. */
async function lockOutcome(
  workspace: string,
  { kind, path }: Item,
): Promise<string | undefined> {
  if (kind === "flow") {
    // Set to "" by a deploy, and cleared once every step is locked.
    const { lock_error_logs } = await wmill.getFlowDeploymentStatus({
      workspace,
      path,
    });
    return lock_error_logs === "" ? undefined : (lock_error_logs ?? "");
  }
  const script = await wmill.getScriptByPath({ workspace, path });
  if (script.lock_error_logs != null) {
    return script.lock_error_logs || "no logs";
  }
  // A codebase script carries its imports in its bundle and is never locked.
  return script.lock != null || script.codebase ? "" : undefined;
}

/**
 * Wait for the latest version of each script and flow to be locked, and return
 * those that were not. An outcome that cannot be read, or is still unknown
 * after `maxWaitMs`, is a failure: a cancelled lock job never reports one.
 */
export async function waitForLocks(
  workspace: string,
  items: Item[],
  maxWaitMs = MAX_WAIT_MS,
): Promise<LockFailure[]> {
  let waiting = items.filter((i) => i.kind !== "resource");
  const failed: LockFailure[] = [];
  const deadline = Date.now() + maxWaitMs;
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
