import { expect, test, describe, beforeEach, afterEach } from "bun:test";
import {
  mkdtempSync,
  mkdirSync,
  writeFileSync,
  rmSync,
  symlinkSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  FSFSElement,
  gitDeployRestrictedOptions,
} from "../src/commands/sync/sync.ts";
import { assertPlainTargetInside } from "../src/utils/checkout_paths.ts";

let base: string;
let root: string;
let outside: string;

beforeEach(() => {
  base = mkdtempSync(join(tmpdir(), "wm-checkout-"));
  root = join(base, "repo");
  outside = join(base, "outside");
  mkdirSync(join(root, "f", "app"), { recursive: true });
  mkdirSync(outside);
  writeFileSync(join(root, "f", "app", "a.yaml"), "a");
  writeFileSync(join(outside, "b.yaml"), "b");
});

afterEach(() => rmSync(base, { recursive: true, force: true }));

describe("assertPlainTargetInside", () => {
  test("files, links and linked directories inside the checkout are accepted", async () => {
    symlinkSync(join(root, "f", "app", "a.yaml"), join(root, "f", "link.yaml"));
    symlinkSync(join(root, "f", "app"), join(root, "f", "alias"));
    await assertPlainTargetInside(root, join(root, "f", "app", "a.yaml"));
    await assertPlainTargetInside(root, join(root, "f", "new", "dir", "c.yaml"));
    await assertPlainTargetInside(root, join(root, "f", "link.yaml"));
    await assertPlainTargetInside(root, join(root, "f", "alias", "c.yaml"));
  });

  test("a link resolving outside the checkout is rejected with its path", async () => {
    symlinkSync(join(outside, "b.yaml"), join(root, "f", "out.yaml"));
    await expect(
      assertPlainTargetInside(root, join(root, "f", "out.yaml")),
    ).rejects.toThrow(`${join(root, "f", "out.yaml")}: it is a symbolic link`);
  });

  test("target under a linked directory pointing outside is rejected", async () => {
    symlinkSync(outside, join(root, "f", "out.raw_app"));
    await expect(
      assertPlainTargetInside(root, join(root, "f", "out.raw_app", "x", "c.json")),
    ).rejects.toThrow("outside");
  });

  test("git's own files are rejected, directly or through a link", async () => {
    mkdirSync(join(root, ".git"));
    writeFileSync(join(root, ".git", "config"), "c");
    mkdirSync(join(root, ".github"));
    symlinkSync(join(root, ".git"), join(root, "f", "meta"));
    symlinkSync(join(root, ".git", "config"), join(root, "f", "cfg.yaml"));
    await assertPlainTargetInside(root, join(root, ".github", "ci.yaml"));
    for (const target of [
      join(root, ".git", "config"),
      join(root, "f", "meta", "config"),
      join(root, "f", "cfg.yaml"),
    ]) {
      await expect(assertPlainTargetInside(root, target)).rejects.toThrow(".git");
    }
  });

  test("target with dot segments leaving the checkout is rejected", async () => {
    await expect(
      assertPlainTargetInside(root, join(root, "..", "outside", "b.yaml")),
    ).rejects.toThrow("outside");
  });
});

describe("local walk", () => {
  async function walk(): Promise<string[]> {
    const paths: string[] = [];
    const visit = async (el: any) => {
      for await (const c of el.getChildren()) {
        if (c.isDirectory) await visit(c);
        else paths.push(c.path.replaceAll("\\", "/"));
      }
    };
    await visit(await FSFSElement(root, [], true));
    return paths.sort();
  }

  test("only links resolving outside the checkout are skipped", async () => {
    symlinkSync(join(outside, "b.yaml"), join(root, "f", "out.yaml"));
    symlinkSync(outside, join(root, "f", "dir.raw_app"));
    symlinkSync(join(root, "f", "app", "a.yaml"), join(root, "f", "in.yaml"));
    symlinkSync(join(root, "f", "app"), join(root, "f", "alias"));
    mkdirSync(join(root, ".git"));
    writeFileSync(join(root, ".git", "config"), "c");
    symlinkSync(join(root, ".git", "config"), join(root, "f", "cfg.yaml"));
    expect(await walk()).toEqual([".git/config", "f/alias", "f/app/a.yaml", "f/in.yaml"]);
  });
});

describe("gitDeployRestrictedOptions", () => {
  const none = {
    includeKey: false,
    includeSettings: false,
    includeUsers: false,
    includeGroups: false,
  };

  test("wmill.yaml may narrow what the repository's settings include", () => {
    const r = gitDeployRestrictedOptions(
      { includeUsers: false, includeGroups: true, skipSecrets: true },
      {},
      { ...none, includeUsers: true, includeGroups: true },
    );
    expect(r).toEqual({ options: {}, ignored: [] });
  });

  test("includes beyond the settings and plainSecrets are ignored with a warning", () => {
    const r = gitDeployRestrictedOptions(
      { includeKey: true, includeUsers: true, plainSecrets: true },
      { includeUsers: true },
      none,
    );
    expect(r.options).toEqual({ includeKey: false, plainSecrets: false });
    expect(r.ignored).toHaveLength(2);
    expect(r.ignored[0]).toContain("Ignoring 'includeKey: true' from wmill.yaml");
  });
});
