/**
 * `wmill app push` of an app that matches the deployed one must not write a new
 * version. The deployed policy carries the run-as identity the server stamps on
 * every deploy, which the regenerated policy lacks, and a raw app keeps its
 * runnables under `value`: neither may make an unchanged app count as changed.
 */

import { beforeEach, expect, test } from "bun:test";
import { mkdtemp, mkdir, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { mockServices } from "./mock_services.ts";

let deployed: any;
let writes: string[] = [];

/** What the server stores for a create or an update: the body as sent, with
 * the pusher stamped as the run-as identity. */
function store(body: any) {
  deployed = {
    ...body,
    policy: {
      ...body.policy,
      on_behalf_of: "u/admin",
      on_behalf_of_email: "admin@windmill.dev",
    },
  };
}

mockServices({
  getAppByPath: async () => {
    if (!deployed) throw new Error("not found");
    return structuredClone(deployed);
  },
  createApp: async ({ requestBody }: any) => {
    writes.push("create");
    store(requestBody);
  },
  updateApp: async ({ requestBody }: any) => {
    writes.push("update");
    store(requestBody);
  },
  createAppRaw: async ({ formData }: any) => {
    writes.push("create");
    store(formData.app);
  },
  updateAppRaw: async ({ formData }: any) => {
    writes.push("update");
    store(formData.app);
  },
});

const { pushApp } = await import("../src/commands/app/app.ts");
const { pushRawApp } = await import("../src/commands/app/raw_apps.ts");

beforeEach(() => {
  deployed = undefined;
  writes = [];
});

const LOW_CODE_VALUE = `value:
  grid:
    - id: a
      data:
        type: buttoncomponent
        id: a
        configuration: {}
        componentInput:
          type: runnable
          fieldType: any
          fields: {}
          runnable:
            type: runnableByPath
            runType: script
            path: f/test/s
            name: s
            schema: {}
  hiddenInlineScripts: []
  css: {}
  norefresh: false
`;

async function lowCodeDir(summary: string): Promise<string> {
  const dir = await mkdtemp(join(tmpdir(), "windmill_app_push_"));
  await writeFile(join(dir, "app.yaml"), `summary: ${summary}\n${LOW_CODE_VALUE}`);
  return dir;
}

async function rawDir(summary: string, code = "return 1"): Promise<string> {
  const dir = await mkdtemp(join(tmpdir(), "windmill_raw_push_"));
  await writeFile(join(dir, "raw_app.yaml"), `summary: ${summary}\n`);
  await writeFile(join(dir, "index.tsx"), "export default 1\n");
  await writeFile(join(dir, "package.json"), JSON.stringify({ name: "app", private: true }));
  await mkdir(join(dir, "backend"));
  await writeFile(join(dir, "backend", "a.ts"), `export async function main() { ${code} }\n`);
  await writeFile(join(dir, "backend", "a.yaml"), "type: inline\n");
  await symlink(join(process.cwd(), "node_modules"), join(dir, "node_modules"));
  return dir;
}

test("a low-code push of an unchanged app writes nothing; a changed one updates", async () => {
  await pushApp("w", "f/test/low", await lowCodeDir("low"));
  await pushApp("w", "f/test/low", await lowCodeDir("low"));
  expect(writes).toEqual(["create"]);

  await pushApp("w", "f/test/low", await lowCodeDir("low2"));
  expect(writes).toEqual(["create", "update"]);
});

test("a raw-app push of an unchanged app writes nothing; a changed one updates", async () => {
  await pushRawApp("w", "f/test/raw", await rawDir("raw"));
  await pushRawApp("w", "f/test/raw", await rawDir("raw"));
  expect(writes).toEqual(["create"]);

  await pushRawApp("w", "f/test/raw", await rawDir("raw2"));
  expect(writes).toEqual(["create", "update"]);

  await pushRawApp("w", "f/test/raw", await rawDir("raw2", "return 2"));
  expect(writes).toEqual(["create", "update", "update"]);
});
