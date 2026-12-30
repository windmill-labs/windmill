import { mkdir, stat, writeFile, readdir } from "node:fs/promises";
import { stringify as yamlStringify } from "yaml";
import nodePath from "node:path";

import {
  GlobalOptions,
  parseFromFile,
  removeType,
} from "../../types.ts";
import { requireLogin } from "../../core/auth.ts";
import { resolveWorkspace, validatePath } from "../../core/context.ts";
import { isUpToDate, withResets } from "../../core/synced_fields.ts";
import { Command } from "@cliffy/command";
import { Table } from "@cliffy/table";
import { colors } from "@cliffy/ansi/colors";
import * as log from "../../core/log.ts";
import { ciTestBatchDeployed, ciTestBatchSkip } from "../../core/ci_test_batch.ts";
import { sep as SEP } from "node:path";
import * as wmill from "../../../gen/services.gen.ts";
import { Resource } from "../../../gen/types.gen.ts";
import {
  inlinePathWithin,
  readInlinePathSync,
  readTextFile,
} from "../../utils/utils.ts";
import { applyExtraPermsDiff } from "../../core/extra_perms.ts";
import { isWorkspaceSpecificFile } from "../../core/specific_items.ts";
import { getCurrentGitBranch } from "../../utils/git.ts";
import {
  buildPermissionedAsContext,
  type PermissionedAsContext,
} from "../../core/permissioned_as.ts";
import { readEffectiveSyncBehavior } from "../../core/conf.ts";

export interface ResourceFile {
  value: any;
  description?: string;
  resource_type: string;
  is_oauth?: boolean; // deprecated
  extra_perms?: Record<string, boolean>;
}

async function readFilesetDirectory(dirPath: string): Promise<Record<string, string>> {
  const result: Record<string, string> = {};
  async function walk(currentPath: string, prefix: string) {
    const entries = await readdir(currentPath, { withFileTypes: true });
    for (const entry of entries) {
      const entryPath = nodePath.join(currentPath, entry.name);
      const relPath = prefix ? prefix + "/" + entry.name : entry.name;
      if (entry.isDirectory()) {
        await walk(entryPath, relPath);
      } else if (entry.isFile()) {
        result[relPath] = await readTextFile(entryPath);
      }
    }
  }
  await walk(dirPath, "");
  return result;
}

/**
 * A fileset directory must live at the server-canonical location
 * `<resource path>.fileset` — that is the only layout the sync diff engine
 * can round-trip (remote state is always rendered there, including for
 * workspace-specific resources). Any other pointer breaks change detection:
 * children are planned as full delete/re-add churn and adds under the custom
 * directory are dropped, which manifests as erased or stale fileset content.
 */
export function validateFilesetPointer(
  dirPath: string,
  remotePath: string,
): void {
  const normalize = (p: string) =>
    p.replaceAll("\\", "/").replace(/\/+$/, "");
  const pointer = normalize(dirPath);
  const expected = normalize(remotePath.replaceAll(SEP, "/")) + ".fileset";
  if (pointer !== expected) {
    throw new Error(
      `Resource ${remotePath.replaceAll(SEP, "/")} uses '!inline_fileset ${dirPath}', ` +
        `but a fileset directory must live next to its resource file, at '${expected}'. ` +
        `Move the directory there (e.g. 'git mv ${pointer} ${expected}') and update the ` +
        `'!inline_fileset' value to match.`,
    );
  }
}

/**
 * A synced resource's `!inline` content pointer must name its own
 * `<resource path>.resource.file.<ext>`, the only file a pull writes for it.
 * The pointer is pulled verbatim from the stored value, so any other target
 * would read an unrelated local file into the pushed resource.
 */
export function validateInlineResourcePointer(
  ref: string,
  remotePath: string,
  localPath?: string,
): void {
  const normalize = (p: string) => p.replaceAll("\\", "/");
  const pointer = normalize(ref);
  const bases = [normalize(remotePath.replaceAll(SEP, "/"))];
  if (localPath) {
    bases.push(normalize(localPath).replace(/\.resource\.(ya?ml|json)$/, ""));
  }
  const ok = bases.some((base) => {
    const prefix = base + ".resource.file.";
    const ext = pointer.slice(prefix.length);
    return pointer.startsWith(prefix) && ext !== "" && !ext.includes("/");
  });
  if (!ok) {
    const expected = bases[0] + ".resource.file.<ext>";
    throw new Error(
      `Resource ${bases[0]} uses '!inline ${ref}', but a resource's content ` +
        `file must live next to it, at '${expected}'. Move the file there and ` +
        `update the '!inline' value to match.`,
    );
  }
}

export async function pushResource(
  workspace: string,
  remotePath: string,
  resource: ResourceFile | Resource | undefined,
  localResource: ResourceFile,
  originalLocalPath?: string,
  wsSpecific?: boolean,
  // Sync pushes reject non-canonical fileset and content-file pointers (the
  // diff engine can only round-trip the canonical layout, and the pointer is
  // pulled data); the standalone `resource push` command pushes a single
  // explicit file, where any pointer inside the current directory is fine.
  enforceCanonicalPointers?: boolean,
  permissionedAsContext?: PermissionedAsContext,
): Promise<void> {
  remotePath = removeType(remotePath, "resource");
  try {
    resource = await wmill.getResource({
      workspace: workspace,
      path: remotePath.replaceAll(SEP, "/"),
    });
  } catch {
    // flow doesn't exist
  }
  // Synced through /acls/* below, so a perm-only edit never rewrites the resource.
  const { extra_perms: localPerms, ...localBody } = localResource;
  localResource = localBody;
  const claimed = agentOnBehalfOf(
    resource,
    localResource,
    permissionedAsContext
  );

  // Helper function to resolve inline content
  const resolveInlineContent = async () => {
    if (typeof localResource.value === "string" && localResource.value.startsWith("!inline_fileset ")) {
      const dirPath = localResource.value.split(" ")[1];
      if (enforceCanonicalPointers) {
        validateFilesetPointer(dirPath, remotePath);
      }
      localResource.value = await readFilesetDirectory(inlinePathWithin(dirPath));
    } else if (
      typeof localResource.value?.["content"] === "string" &&
      localResource.value["content"].startsWith("!inline ")
    ) {
      const basePath = localResource.value["content"].split(" ")[1];
      if (enforceCanonicalPointers) {
        validateInlineResourcePointer(basePath, remotePath, originalLocalPath);
      }

      // If we're processing a branch-specific metadata file, read from branch-specific resource file

      let pathToRead = basePath;

      if (originalLocalPath && isWorkspaceSpecificFile(originalLocalPath)) {
        const currentBranch = getCurrentGitBranch();
        if (currentBranch) {
          // Directly construct branch-specific resource file path
          const resourcePathSegments = basePath.split(".");
          if (resourcePathSegments.length >= 4 && resourcePathSegments[resourcePathSegments.length - 3] === "resource" && resourcePathSegments[resourcePathSegments.length - 2] === "file") {
            const fileBaseParts = resourcePathSegments.slice(0, -3);
            const fileExt = resourcePathSegments.slice(-3);
            pathToRead = [...fileBaseParts, currentBranch, ...fileExt].join(".");
          }
        }
      }

      localResource.value["content"] = readInlinePathSync(pathToRead);
    }
  };

  // Before the comparison: the deployed value holds the content, not its pointer.
  await resolveInlineContent();

  if (resource) {
    // A sync push sends the flag on its own only for a resource it lists no other
    // change for, and a permissions-only change is one.
    const flagPending =
      wsSpecific === true && (resource as Resource).ws_specific === false;
    if (flagPending || !isUpToDate("resource", localResource, resource)) {
      if (claimed) {
        log.info(`Preserving ${claimed} as permissioned_as for agent ${remotePath}`);
      }

      await wmill.updateResource({
        workspace: workspace,
        path: remotePath.replaceAll(SEP, "/"),
        ...ciTestBatchSkip(),
        requestBody: {
          ...withResets("resource", localResource, resource),
          ...(wsSpecific !== undefined ? { ws_specific: wsSpecific } : {}),
          ...(claimed
            ? {
                value: { ...localResource.value, on_behalf_of: claimed },
                preserve_on_behalf_of: true,
              }
            : {}),
        },
      });
      ciTestBatchDeployed("resource", remotePath.replaceAll(SEP, "/"));
    }
  } else {
    if (localResource.is_oauth) {
      log.info(
        colors.yellow(
          "! is_oauth has been removed in newer versions. Ignoring."
        )
      );
    }

    log.info(colors.yellow.bold("Creating new resource..."));
    await wmill.createResource({
      workspace: workspace,
      ...ciTestBatchSkip(),
      requestBody: {
        path: remotePath.replaceAll(SEP, "/"),
        ...localResource,
        ...(wsSpecific !== undefined ? { ws_specific: wsSpecific } : {}),
      },
    });
    ciTestBatchDeployed("resource", remotePath.replaceAll(SEP, "/"));
  }

  // Synced whether or not the body changed. No refetch: the body carries no
  // extra_perms, so what getResource read above is still the deployed value.
  await applyExtraPermsDiff(
    workspace,
    "resource",
    remotePath.replaceAll(SEP, "/"),
    localPerms,
    resource?.extra_perms,
  );
}

/**
 * An agent with `run_on_behalf_of` runs as the identity in its value's
 * `on_behalf_of`, which the backend sets to whoever writes the agent and clears
 * while the toggle is off. Like an app's, it is never taken from the
 * tracked file, which the pull leaves it out of: the deployed one is claimed
 * back only by a pusher the backend lets keep it, an admin or a `wm_deployers`
 * member. Strips the key from `localResource` (and from the deployed value, so
 * an unchanged agent still compares equal) and returns the identity to claim.
 */
export function agentOnBehalfOf(
  deployed: ResourceFile | Resource | undefined,
  localResource: ResourceFile,
  permissionedAsContext: PermissionedAsContext | undefined
): string | undefined {
  // What the push writes is the tracked file's type: an agent retyped into
  // another resource keeps its value exactly as the file states it.
  if (localResource.resource_type !== "ai_agent") {
    return undefined;
  }
  const local = localResource.value;
  if (local && typeof local === "object") {
    delete local.on_behalf_of;
  }
  const value = deployed?.resource_type === "ai_agent" ? deployed.value : undefined;
  const onBehalfOf =
    value && typeof value === "object" ? value.on_behalf_of : undefined;
  if (deployed && onBehalfOf !== undefined) {
    const { on_behalf_of: _, ...rest } = value;
    deployed.value = rest;
  }
  if (!onBehalfOf || !permissionedAsContext?.userIsAdminOrDeployer) {
    return undefined;
  }
  return onBehalfOf;
}

type PushOptions = GlobalOptions;
async function push(opts: PushOptions, filePath: string, remotePath: string) {
  const workspace = await resolveWorkspace(opts);
  await requireLogin(opts);

  if (!validatePath(remotePath)) {
    return;
  }

  const fstat = await stat(filePath);
  if (!fstat.isFile()) {
    throw new Error("file path must refer to a file.");
  }

  log.info(colors.bold.yellow("Pushing resource..."));

  await pushResource(
    workspace.workspaceId,
    remotePath,
    undefined,
    parseFromFile(filePath),
    filePath, // Pass the local file path for branch-specific inline content resolution
    undefined,
    undefined,
    await buildPermissionedAsContext(
      workspace.workspaceId,
      await readEffectiveSyncBehavior(opts, workspace)
    )
  );
  log.info(colors.bold.underline.green(`Resource ${remotePath} pushed`));
}

async function list(opts: GlobalOptions & { json?: boolean }) {
  if (opts.json) log.setSilent(true);
  const workspace = await resolveWorkspace(opts);
  await requireLogin(opts);
  let page = 0;
  const perPage = 10;
  const total: Resource[] = [];
  while (true) {
    const res = await wmill.listResource({
      workspace: workspace.workspaceId,
      page,
      perPage,
    });
    total.push(...res);
    page += 1;
    if (res.length < perPage) {
      break;
    }
  }

  if (opts.json) {
    console.log(JSON.stringify(total));
  } else {
    new Table()
      .header(["Path", "Resource Type"])
      .padding(2)
      .border(true)
      .body(total.map((x) => [x.path, x.resource_type]))
      .render();
  }
}

async function newResource(opts: GlobalOptions, path: string) {
  if (!validatePath(path)) {
    return;
  }
  const filePath = path + ".resource.yaml";
  try {
    await stat(filePath);
    throw new Error("File already exists: " + filePath);
  } catch (e: any) {
    if (e.message?.startsWith("File already exists")) throw e;
    // file doesn't exist, proceed
  }
  const template: ResourceFile = {
    value: {},
    resource_type: "",
    description: "",
  };
  await mkdir(nodePath.dirname(filePath), { recursive: true });
  await writeFile(filePath, yamlStringify(template as Record<string, any>), {
    flag: "wx",
    encoding: "utf-8",
  });
  log.info(colors.green(`Created ${filePath}`));
}

async function get(opts: GlobalOptions & { json?: boolean }, path: string) {
  if (opts.json) log.setSilent(true);
  const workspace = await resolveWorkspace(opts);
  await requireLogin(opts);
  const r = await wmill.getResource({
    workspace: workspace.workspaceId,
    path,
  });
  if (opts.json) {
    console.log(JSON.stringify(r));
  } else {
    console.log(colors.bold("Path:") + " " + r.path);
    console.log(colors.bold("Resource Type:") + " " + (r.resource_type ?? ""));
    console.log(colors.bold("Description:") + " " + (r.description ?? ""));
    console.log(colors.bold("Value:") + " " + JSON.stringify(r.value, null, 2));
  }
}

const command = new Command()
  .description("resource related commands")
  .option("--json", "Output as JSON (for piping to jq)")
  .action(list as any)
  .command("list", "list all resources")
  .option("--json", "Output as JSON (for piping to jq)")
  .action(list as any)
  .command("get", "get a resource's details")
  .arguments("<path:string>")
  .option("--json", "Output as JSON (for piping to jq)")
  .action(get as any)
  .command("new", "create a new resource locally")
  .arguments("<path:string>")
  .action(newResource as any)
  .command(
    "push",
    "push a local resource spec. This overrides any remote versions."
  )
  .arguments("<file_path:string> <remote_path:string>")
  .action(push as any);

export default command;
