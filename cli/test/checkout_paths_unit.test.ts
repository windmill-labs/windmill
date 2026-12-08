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
  gitDeployServerOptions,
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
  test("regular file and missing parents inside the checkout are accepted", async () => {
    await assertPlainTargetInside(root, join(root, "f", "app", "a.yaml"));
    await assertPlainTargetInside(root, join(root, "f", "new", "dir", "c.yaml"));
  });

  test("target that is a link is rejected", async () => {
    symlinkSync(join(root, "f", "app", "a.yaml"), join(root, "f", "link.yaml"));
    await expect(
      assertPlainTargetInside(root, join(root, "f", "link.yaml")),
    ).rejects.toThrow("symbolic link");
  });

  test("target under a linked directory pointing outside is rejected", async () => {
    symlinkSync(outside, join(root, "f", "out.raw_app"));
    await expect(
      assertPlainTargetInside(root, join(root, "f", "out.raw_app", "x", "c.json")),
    ).rejects.toThrow("outside");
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
        else paths.push(c.path);
      }
    };
    await visit(await FSFSElement(root, [], true));
    return paths.sort();
  }

  test("links to files outside the checkout and to directories are skipped", async () => {
    symlinkSync(join(outside, "b.yaml"), join(root, "f", "out.yaml"));
    symlinkSync(outside, join(root, "f", "dir.raw_app"));
    symlinkSync(join(root, "f", "app", "a.yaml"), join(root, "f", "in.yaml"));
    expect(await walk()).toEqual(["f/app/a.yaml", "f/in.yaml"]);
  });
});

describe("gitDeployServerOptions", () => {
  test("options read from wmill.yaml are not carried over", () => {
    expect(
      gitDeployServerOptions({ skipSecrets: true }),
    ).toEqual({
      includeKey: false,
      includeSettings: false,
      includeUsers: false,
      includeGroups: false,
      plainSecrets: false,
      skipSecrets: true,
    });
    expect(
      gitDeployServerOptions({ includeKey: true, includeUsers: true }),
    ).toMatchObject({ includeKey: true, includeUsers: true, skipSecrets: false });
  });
});
