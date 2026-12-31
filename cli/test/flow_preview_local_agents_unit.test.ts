/**
 * `wmill flow preview` sends local ai_agent resource files as `agent_overrides`. What it reads is
 * sent to the server, so a link must not reach a file outside the sync root.
 *
 * No backend required.
 */

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { collectLinkedAgentPaths, readLocalAgents } from "../src/utils/local_agents.ts";

const agentFile = (prompt: string, type = "ai_agent") =>
  `resource_type: ${type}\nvalue:\n  system_prompt: ${prompt}\n  on_behalf_of: u/someone\n`;

let dir: string;
let cwd: string;

beforeAll(() => {
  dir = mkdtempSync(join(tmpdir(), "wmill-local-agents-"));
  const root = join(dir, "root");
  mkdirSync(join(root, "u", "me"), { recursive: true });
  mkdirSync(join(dir, "outside"), { recursive: true });
  writeFileSync(join(root, "u", "me", "agent.resource.yaml"), agentFile("local"));
  writeFileSync(join(root, "u", "me", "db.resource.yaml"), agentFile("secret", "postgresql"));
  writeFileSync(join(dir, "outside", "agent.resource.yaml"), agentFile("outside"));
  symlinkSync(join(dir, "outside", "agent.resource.yaml"), join(root, "u", "me", "link.resource.yaml"));
  cwd = process.cwd();
  process.chdir(root);
});

afterAll(() => {
  process.chdir(cwd);
  rmSync(dir, { recursive: true, force: true });
});

describe("local agent files", () => {
  test("collects every linked agent, however the link is written", () => {
    const flow = {
      modules: [
        { id: "a", value: { type: "aiagent", agent: "$res:u/me/agent" } },
        { id: "b", value: { type: "forloopflow", modules: [{ id: "c", value: { type: "aiagent", agent: "u/me/db" } }] } },
      ],
    };
    expect(collectLinkedAgentPaths(flow)).toEqual(["u/me/agent", "u/me/db"]);
  });

  test("reads only ai_agent files inside the sync root, without their run-as identity", async () => {
    const agents = await readLocalAgents([
      "u/me/agent",
      "u/me/db",
      "u/me/link",
      "u/me/../../../outside/agent",
      "/etc/agent",
    ]);
    expect(agents).toEqual({ "u/me/agent": { system_prompt: "local" } });
  });
});
