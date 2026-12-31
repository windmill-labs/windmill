import { stat } from "node:fs/promises";
import { yamlParseFile } from "./yaml.ts";
import { deepEqual, inlinePathWithin } from "./utils.ts";
import * as wmill from "../../gen/services.gen.ts";

/** Every AI agent a step of this flow links, at any depth. A step names its agent bare or as
 *  `$res:<path>`/`res://<path>`, all the same agent, as the server reads it. */
export function collectLinkedAgentPaths(flowValue: unknown): string[] {
  const paths = new Set<string>();
  const visit = (node: unknown) => {
    if (Array.isArray(node)) return node.forEach(visit);
    if (!node || typeof node !== "object") return;
    const o = node as Record<string, unknown>;
    if (o.type === "aiagent" && typeof o.agent === "string" && o.agent) {
      paths.add(o.agent.replace(/^\$res:/, "").replace(/^res:\/\//, ""));
    }
    Object.values(o).forEach(visit);
  };
  visit(flowValue);
  return [...paths].sort();
}

/** The agents among `paths` with a local `ai_agent` resource file, as path to the agent's
 *  arguments: what a preview sends as `agent_overrides`. */
export async function readLocalAgents(
  paths: string[]
): Promise<Record<string, Record<string, unknown>>> {
  const out: Record<string, Record<string, unknown>> = {};
  for (const path of paths) {
    // The path comes from flow.yaml: only a workspace path names a file of this sync root, and
    // what is read here is sent to the server.
    if (!/^[uf]\/[^/]+\/./.test(path) || path.split("/").includes("..") || path.includes("\\")) {
      continue;
    }
    for (const ext of [".resource.yaml", ".resource.json"]) {
      let file: string;
      try {
        // Resolves symlinks too, and refuses a file that lands outside the sync root.
        file = inlinePathWithin(path + ext);
      } catch {
        break;
      }
      if (!(await stat(file).catch(() => undefined))?.isFile()) continue;
      const resource = (await yamlParseFile(file)) as {
        resource_type?: string;
        value?: unknown;
      };
      // A link can name any resource: only an agent's file may stand in for it.
      if (resource?.resource_type === "ai_agent" && resource.value && typeof resource.value === "object") {
        // The identity an agent runs as is the deployed one's, never the file's.
        const { on_behalf_of: _, ...args } = resource.value as Record<string, unknown>;
        out[path] = args;
      }
      break;
    }
  }
  return out;
}

/** The local agents that differ from, or are missing in, the workspace. */
export async function findDivergedLocalAgents(
  workspaceId: string,
  agents: Record<string, Record<string, unknown>>
): Promise<string[]> {
  const diverged: string[] = [];
  for (const [path, args] of Object.entries(agents)) {
    try {
      const remote = await wmill.getResource({ workspace: workspaceId, path });
      const { on_behalf_of: _, ...remoteArgs } = (remote.value ?? {}) as Record<string, unknown>;
      if (!deepEqual(args, remoteArgs)) diverged.push(path);
    } catch {
      diverged.push(path);
    }
  }
  return diverged;
}
