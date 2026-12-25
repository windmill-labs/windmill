import { expect, test } from "bun:test";
import { mkdtemp, rm } from "node:fs/promises";
import { execSync } from "node:child_process";
import os from "node:os";
import path from "node:path";

import {
  inferWsNameFromForkBranch,
  isOwnWorkspaceEntry,
  type SyncOptions,
} from "../src/core/conf.ts";
import { skipForkCustomPaths } from "../src/commands/sync/sync.ts";

// A fork id never has a wmill.yaml entry of its own. Unless it resolves to its
// parent's entry, a sync on the fork branch pushes the base files over the
// workspace-specific values the fork cloned from its parent.
test("a fork branch resolves to its parent's workspace entry", async () => {
  const repoDir = await mkdtemp(path.join(os.tmpdir(), "wmill_fork_specific_"));
  const originalCwd = process.cwd();
  try {
    execSync(
      `git init -q -b wm-fork/dev-branch/t1 && git -c user.email=t@t -c user.name=t commit -q --allow-empty -m init`,
      { cwd: repoDir },
    );
    process.chdir(repoDir);

    const config: SyncOptions = {
      workspaces: {
        dev: {
          baseUrl: "http://localhost:8000/",
          workspaceId: "dev-ws",
          gitBranch: "dev-branch",
          specificItems: { folders: ["f/team"] },
        },
      },
    };

    expect(inferWsNameFromForkBranch(config, "wm-fork-t1")).toEqual("dev");
    // Only the fork the branch names inherits the parent's entry.
    expect(inferWsNameFromForkBranch(config, "other-ws")).toBeUndefined();
  } finally {
    process.chdir(originalCwd);
    await rm(repoDir, { recursive: true, force: true });
  }
});

test("a fork without its own entry leaves custom-path files out of the diff", () => {
  const none = () => false;
  const file = "f/web/dash.cpar.custom_path.yaml";
  expect(skipForkCustomPaths(none, "wm-fork-x", false)(file, false)).toBe(true);
  expect(skipForkCustomPaths(none, "wm-fork-x", false)("f/web/dash.app/app.yaml", false)).toBe(false);
  // A dev workspace, or a fork with its own wmill.yaml entry, owns its URL.
  expect(skipForkCustomPaths(none, "dev", false)(file, false)).toBe(false);
  expect(skipForkCustomPaths(none, "wm-fork-x", true)(file, false)).toBe(false);
});

test("only an entry for the target workspace itself counts as its own", () => {
  const workspaces = {
    main: { workspaceId: "prod", gitBranch: "main" },
    dev: { gitBranch: "dev" },
  } as any;
  expect(isOwnWorkspaceEntry(workspaces, "main", "prod")).toBe(true);
  expect(isOwnWorkspaceEntry(workspaces, "dev", "dev")).toBe(true);
  // --branch main --workspace wm-fork-x names the parent's entry.
  expect(isOwnWorkspaceEntry(workspaces, "main", "wm-fork-x")).toBe(false);
  // --branch with no matching entry falls back to the raw branch name.
  expect(isOwnWorkspaceEntry(workspaces, "wm-fork/main/x", "wm-fork-x")).toBe(false);
  expect(isOwnWorkspaceEntry(workspaces, undefined, "wm-fork-x")).toBe(false);
});
