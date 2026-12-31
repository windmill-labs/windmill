/**
 * Regression guard: the standalone `wmill schedule push` must resolve ownership
 * the same way `wmill sync push` does. It only preserves the remote's
 * `permissioned_as` when the command hands `pushSchedule` a context, so a push
 * that builds none silently reassigns the schedule to whoever ran it.
 */

import { expect, test, describe, afterAll, beforeEach, mock } from "bun:test";
import { mkdtemp, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { mockServices } from "./mock_services.ts";

let updateScheduleCalls: any[] = [];
let remotePermissionedAs: string | undefined = "u/svc";
let remoteScriptPath = "u/admin/script";
let remoteOnFailure: string | undefined;

const REMOTE_SCHEDULE = () => ({
  path: "u/admin/sched",
  schedule: "0 0 */6 * * *",
  timezone: "Etc/UTC",
  script_path: remoteScriptPath,
  is_flow: false,
  args: {},
  enabled: false,
  summary: "before",
  permissioned_as: remotePermissionedAs,
  on_failure: remoteOnFailure,
});

// A module mock is process-global and outlives the file that installs it, and
// `mock.restore()` does not undo one: every mocked module has to be handed back
// its real exports here, or whichever file `bun test` happens to run next gets
// this file's stubs.
const realModules: [string, Record<string, unknown>][] = [];
async function mockModule(
  specifier: string,
  factory: (real: Record<string, unknown>) => Record<string, unknown>
): Promise<void> {
  const real = { ...((await import(specifier)) as Record<string, unknown>) };
  realModules.push([specifier, real]);
  mock.module(specifier, () => factory(real));
}

afterAll(() => {
  for (const [specifier, real] of realModules) {
    mock.module(specifier, () => real);
  }
});

mockServices({
  getSchedule: async () => REMOTE_SCHEDULE(),
  updateSchedule: async (a: unknown) => {
    updateScheduleCalls.push(a);
  },
  whoami: async () => ({
    email: "deployer@windmill.dev",
    username: "deployer",
    is_admin: true,
    groups: [],
  }),
});

await mockModule("../src/core/context.ts", (real) => ({
  ...real,
  resolveWorkspace: async () => ({
    workspaceId: "w",
    name: "w",
    remote: "http://localhost/",
    token: "t",
  }),
}));

await mockModule("../src/core/auth.ts", (real) => ({
  ...real,
  requireLogin: async () => ({}),
}));

const scheduleModule = await import("../src/commands/schedule/schedule.ts");
const scheduleCommand = scheduleModule.default;

async function pushIn(wmillYamlTail: string): Promise<void> {
  const dir = await mkdtemp(join(tmpdir(), "windmill_sched_push_"));
  await writeFile(
    join(dir, "wmill.yaml"),
    `defaultTs: bun\nincludeSchedules: true\n${wmillYamlTail}`,
    "utf-8"
  );
  await writeFile(
    join(dir, "sched.schedule.yaml"),
    `schedule: "0 0 */6 * * *"\ntimezone: Etc/UTC\nscript_path: u/admin/script\nis_flow: false\nargs: {}\nenabled: false\nsummary: after\n`,
    "utf-8"
  );

  const cwd = process.cwd();
  process.chdir(dir);
  try {
    await scheduleCommand.parse([
      "push",
      "sched.schedule.yaml",
      "u/admin/sched",
    ]);
  } finally {
    process.chdir(cwd);
  }
}

describe("wmill schedule push ownership", () => {
  beforeEach(() => {
    updateScheduleCalls = [];
    remotePermissionedAs = "u/svc";
    remoteScriptPath = "u/admin/script";
    remoteOnFailure = undefined;
  });

  test("keeps the remote's permissioned_as under syncBehavior v1", async () => {
    await pushIn("syncBehavior: v1\n");

    expect(updateScheduleCalls).toHaveLength(1);
    const body = updateScheduleCalls[0].requestBody;
    expect(body.summary).toBe("after");
    expect(body.permissioned_as).toBe("u/svc");
    expect(body.preserve_permissioned_as).toBe(true);
  });

  // The entry to read is the one matching the workspace being pushed to, not
  // the top level: a repo that varies settings per workspace puts syncBehavior
  // under `overrides` and nowhere else.
  test("reads syncBehavior from the target workspace's overrides", async () => {
    await pushIn(
      `workspaces:\n  other:\n    baseUrl: http://localhost/\n    workspaceId: w\n    overrides:\n      syncBehavior: v1\n`
    );

    expect(updateScheduleCalls).toHaveLength(1);
    const body = updateScheduleCalls[0].requestBody;
    expect(body.permissioned_as).toBe("u/svc");
    expect(body.preserve_permissioned_as).toBe(true);
  });

  test("leaves ownership to the backend below syncBehavior v1", async () => {
    await pushIn("");

    expect(updateScheduleCalls).toHaveLength(1);
    const body = updateScheduleCalls[0].requestBody;
    expect(body.permissioned_as).toBeUndefined();
    expect(body.preserve_permissioned_as).toBeUndefined();
  });

  for (const [server, stored] of [
    ["a current server", "u/admin/script"],
    ["an older server", "/u/admin/script"],
  ]) {
    test(`a target written with one leading slash matches what ${server} stores (${stored})`, async () => {
      remoteScriptPath = stored;
      const { permissioned_as: _, path: __, ...remote } = REMOTE_SCHEDULE();
      await scheduleModule.pushSchedule("w", "u/admin/sched.schedule.yaml", undefined, {
        ...remote,
        script_path: "/u/admin/script",
      } as any);

      expect(updateScheduleCalls).toHaveLength(0);
    });
  }

  test("a handler the file omits or states empty is cleared, once", async () => {
    const { permissioned_as: _, path: __, on_failure: ___, ...file } = REMOTE_SCHEDULE();
    const push = (extra: object) =>
      scheduleModule.pushSchedule("w", "u/admin/sched.schedule.yaml", undefined, {
        ...file,
        ...extra,
      } as any);

    remoteOnFailure = "";
    await push({});
    remoteOnFailure = "script/f/ops/alert";
    await push({ on_failure: "" });
    expect(updateScheduleCalls).toHaveLength(2);
    for (const call of updateScheduleCalls) {
      expect(call.requestBody.on_failure ?? null).toBeNull();
    }

    remoteOnFailure = undefined;
    await push({ on_failure: "", permissioned_as: "u/someone_else" });
    expect(updateScheduleCalls).toHaveLength(2);
  });
});
