import { requireLogin } from "../../core/auth.ts";
import { resolveWorkspace, validatePath } from "../../core/context.ts";
import {
  mergeConfigWithConfigFile,
  readEffectiveSyncBehavior,
} from "../../core/conf.ts";
import { colors } from "@cliffy/ansi/colors";
import * as log from "../../core/log.ts";
import { sep as SEP } from "node:path";
import * as windmillUtils from "@windmill-labs/shared-utils";
import { yamlParseFile } from "../../utils/yaml.ts";
import { stringify as yamlStringify } from "yaml";
import * as wmill from "../../../gen/services.gen.ts";
import { AppIcon, Policy } from "../../../gen/types.gen.ts";
import path from "node:path";
import { readdir } from "node:fs/promises";

import { GlobalOptions } from "../../types.ts";
import { isUpToDate, withoutIgnoredFields, withResets } from "../../core/synced_fields.ts";
import { deepEqual, readTextFile } from "../../utils/utils.ts";

import {
  type AppExecutionMode,
  type AppIsolation,
  basePolicy,
  changedCustomPath,
  executionModeForPush,
  finalizeDerivedPolicy,
  iconForUpdate,
  iconUpToDate,
  isolationUpToDate,
  markAccessFromPolicy,
  policyUpToDate,
  preserveOnBehalfOfFields,
  replaceInlineScripts,
  repopulateFields,
  statedIsolation,
  checkIsolationForPush,
} from "./app.ts";
import type { PermissionedAsContext } from "../../core/permissioned_as.ts";
import { buildPermissionedAsContext } from "../../core/permissioned_as.ts";
import { createBundle, detectFrameworks } from "./bundle.ts";
import { importsSharedUi, sharedUiHash } from "../shared_ui.ts";
import { APP_BACKEND_FOLDER, RECORDINGS_FOLDER } from "./app_metadata.ts";
import {
  NEVER_DEPLOYED_DIRS,
  NEVER_DEPLOYED_FILES,
} from "../../utils/app_files.ts";
import { writeIfChanged } from "../../utils/utils.ts";
import { yamlOptions } from "../sync/sync.ts";
import { applyExtraPermsDiff } from "../../core/extra_perms.ts";
import {
  EXTENSION_TO_LANGUAGE,
  getLanguageFromExtension,
} from "../../../windmill-utils-internal/src/path-utils/path-assigner.ts";

export interface AppFile {
  guests?: boolean;
  runnables?: any;
  custom_path?: string;
  public?: boolean;
  sandbox?: boolean;
  frontend_api?: string[];
  summary: string;
  policy: Policy;
  icon?: AppIcon;
  data?: {
    tables?: string[];
    datatable?: string;
    schema?: string;
    /** The role the app uses each data table through, by data table name. */
    roles?: Record<string, string>;
  };
  // Mirrors granular ACLs on the raw_app path. Synced via /acls/* by
  // applyExtraPermsDiff — never through update_app_raw — so a perm-only
  // change never bumps the app version. Stripped from the yaml when empty.
  extra_perms?: Record<string, boolean>;
}

// Match siblings of a YAML metadata file case-insensitively. A buggy CLI
// release lowercased content/lock filenames while keeping mixed-case YAML
// filenames, so legacy repos can still pair correctly on the next push.
async function readSiblingLock(
  backendPath: string,
  runnableId: string,
  allFiles: string[],
): Promise<string | undefined> {
  const target = `${runnableId.toLowerCase()}.lock`;
  const lockFile = allFiles.find((f) => f.toLowerCase() === target);
  if (!lockFile) return undefined;
  try {
    return await readTextFile(path.join(backendPath, lockFile));
  } catch {
    return undefined;
  }
}

/**
 * Finds the content file for a runnable by looking for files matching the runnableId.
 * Returns the file extension and content, or undefined if not found.
 */
async function findRunnableContentFile(
  backendPath: string,
  runnableId: string,
  allFiles: string[],
): Promise<{ ext: string; content: string } | undefined> {
  // Look for files matching pattern: {runnableId}.{ext}
  // where ext is a known language extension. Match case-insensitively so
  // older repos pulled by a buggy CLI (which lowercased content filenames
  // while keeping mixed-case YAML filenames) can still pair correctly.
  const runnableIdLower = runnableId.toLowerCase();
  for (const fileName of allFiles) {
    // Skip yaml and lock files
    if (fileName.endsWith(".yaml") || fileName.endsWith(".lock")) {
      continue;
    }

    // Check if file starts with runnableId followed by a dot
    if (!fileName.toLowerCase().startsWith(runnableIdLower + ".")) {
      continue;
    }

    // Extract extension (everything after the first dot following runnableId)
    const ext = fileName.substring(runnableId.length + 1);

    // Check if this is a recognized extension
    if (EXTENSION_TO_LANGUAGE[ext]) {
      try {
        const content = await readTextFile(
          path.join(backendPath, fileName),
        );
        return { ext, content };
      } catch {
        continue;
      }
    }
  }
  return undefined;
}

/**
 * Extracts the runnable ID from a code file name.
 * Returns undefined if the file is not a recognized code file.
 *
 * Examples:
 * - "get_user.ts" -> "get_user"
 * - "fetch_data.bun.ts" -> "fetch_data"
 * - "query.pg.sql" -> "query"
 */
function getRunnableIdFromCodeFile(fileName: string): string | undefined {
  // Skip yaml and lock files
  if (fileName.endsWith(".yaml") || fileName.endsWith(".lock")) {
    return undefined;
  }

  // Try to find a matching extension
  for (const ext of Object.keys(EXTENSION_TO_LANGUAGE)) {
    if (fileName.endsWith("." + ext)) {
      return fileName.slice(0, -(ext.length + 1));
    }
  }

  return undefined;
}

/**
 * Loads all runnables from the backend folder.
 *
 * Supports two modes:
 * 1. Explicit YAML config: `<id>.yaml` with type specification + optional `<id>.<ext>` code file
 * 2. Code-only (auto-detect): Just `<id>.<ext>` - assumes type: inline with empty fields
 *
 * Converts from file format to API format:
 * - For inline scripts (type: 'inline'): derives inlineScript from sibling files
 * - For path-based runnables (type: 'script'|'hubscript'|'flow'): converts to API format
 *   e.g., { type: "script" } -> { type: "path", runType: "script" }
 *
 * Returns an empty object if the backend folder doesn't exist.
 *
 * @param backendPath - Path to the backend folder
 * @param defaultTs - TypeScript runtime a bare `.ts` denotes. Must match what
 *   newRawAppPathAssigner used to write the file, or the round-trip relabels it.
 */
export async function loadRunnablesFromBackend(
  backendPath: string,
  defaultTs: "bun" | "deno" = "bun",
): Promise<Record<string, any>> {
  const runnables: Record<string, any> = {};

  try {
    // First, collect all files in the backend folder
    const allFiles: string[] = [];
    const _entries = await readdir(backendPath, { withFileTypes: true });
    for (const entry of _entries) {
      if (entry.isFile()) {
        allFiles.push(entry.name);
      }
    }

    // Track which runnable IDs have been processed (from YAML files).
    // Stored lowercase so a YAML and a code file that differ only in case
    // (e.g. legacy repos pulled by a buggy CLI that lowercased content
    // filenames) are treated as the same runnable rather than duplicated.
    const processedIds = new Set<string>();

    // Process YAML files first (explicit configuration)
    for (const fileName of allFiles) {
      if (!fileName.endsWith(".yaml")) {
        continue;
      }

      const runnableId = fileName.replace(".yaml", "");
      processedIds.add(runnableId.toLowerCase());

      const filePath = path.join(backendPath, fileName);
      const runnable = (await yamlParseFile(filePath)) as Record<string, any>;

      // If this is an inline script (type: 'inline'), derive inlineScript from files
      if (runnable?.type === "inline") {
        const contentFile = await findRunnableContentFile(
          backendPath,
          runnableId,
          allFiles,
        );

        if (contentFile) {
          const language = getLanguageFromExtension(contentFile.ext, defaultTs);
          const lock = await readSiblingLock(backendPath, runnableId, allFiles);

          // Reconstruct inlineScript object
          runnable.inlineScript = {
            content: contentFile.content,
            language,
            ...(lock ? { lock } : {}),
          };
        }
      } else if (
        runnable?.type === "script" ||
        runnable?.type === "hubscript" ||
        runnable?.type === "flow" ||
        runnable?.type === "agent"
      ) {
        // For path-based runnables, convert from file format to API format
        // { type: "script" } -> { type: "path", runType: "script" }
        // { type: "hubscript" } -> { type: "path", runType: "hubscript" }
        // { type: "flow" } -> { type: "path", runType: "flow" }
        const { type, schema: _schema, ...rest } = runnable;
        runnable.type = "path";
        runnable.runType = type;
        // Remove schema if present
        delete runnable.schema;
        Object.assign(runnable, rest);
      }

      runnables[runnableId] = runnable;
    }

    // Auto-detect code files without YAML config (assume type: inline)
    for (const fileName of allFiles) {
      const runnableId = getRunnableIdFromCodeFile(fileName);

      if (!runnableId) {
        continue; // Not a recognized code file
      }

      if (processedIds.has(runnableId.toLowerCase())) {
        continue; // Already processed via YAML file
      }

      // Found a code file without corresponding YAML - treat as inline runnable
      processedIds.add(runnableId.toLowerCase());

      const contentFile = await findRunnableContentFile(
        backendPath,
        runnableId,
        allFiles,
      );

      if (contentFile) {
        const language = getLanguageFromExtension(contentFile.ext, defaultTs);
        const lock = await readSiblingLock(backendPath, runnableId, allFiles);

        // Create inline runnable with default empty fields
        runnables[runnableId] = {
          type: "inline",
          inlineScript: {
            content: contentFile.content,
            language,
            ...(lock ? { lock } : {}),
          },
        };
      }
    }
  } catch (error: any) {
    if (error.code !== "ENOENT") {
      throw error;
    }
  }

  return runnables;
}

/**
 * Writes a single runnable to its YAML file in the backend folder.
 * The file will be named `<runnableId>.yaml`.
 *
 * Converts from API format to file format:
 * - For inline scripts: keeps type: "inline"
 * - For path-based runnables: converts { type: "path", runType: "script" } to { type: "script" }
 *   and removes schema field
 */
export function writeRunnableToBackend(
  backendPath: string,
  runnableId: string,
  runnable: any,
): void {
  let runnableToWrite = { ...runnable };

  // Convert path-based runnables from API format to file format
  if (runnable.type === "path" && runnable.runType) {
    // { type: "path", runType: "script" } -> { type: "script" }
    const { type: _type, runType, schema: _schema, ...rest } = runnable;
    runnableToWrite = {
      type: runType,
      ...rest,
    };
  }

  const filePath = path.join(backendPath, `${runnableId}.yaml`);
  writeIfChanged(filePath, yamlStringify(runnableToWrite, yamlOptions));
}

const alreadySynced: string[] = [];

async function collectAppFiles(
  localPath: string,
): Promise<Record<string, string>> {
  const files: Record<string, string> = {};

  async function readDirRecursive(dir: string, basePath: string = "/") {
    const dirEntries = await readdir(dir, { withFileTypes: true });
    for (const entry of dirEntries) {
      const fullPath = dir + entry.name;
      const relativePath = basePath + entry.name;

      if (entry.isDirectory()) {
        // The backend folder deploys as `value.runnables`, not as a bundled
        // file; the rest reach the server through no channel at all.
        if (
          entry.name === APP_BACKEND_FOLDER ||
          NEVER_DEPLOYED_DIRS.has(entry.name)
        ) {
          continue;
        }
        // Session recordings, which the dev server only ever writes at the app
        // root. Matched there alone, so an app of its own with a `recordings/`
        // component folder still ships it.
        if (basePath === "/" && entry.name === RECORDINGS_FOLDER) {
          continue;
        }
        await readDirRecursive(fullPath + SEP, relativePath + "/");
      } else if (entry.isFile()) {
        // `raw_app.yaml` deploys as the request's metadata rather than as a
        // bundled file; the rest reach the server through no channel at all.
        if (
          entry.name === "raw_app.yaml" ||
          NEVER_DEPLOYED_FILES.has(entry.name)
        ) {
          continue;
        }
        const content = await readTextFile(fullPath);
        files[relativePath] = content;
      }
    }
  }

  await readDirRecursive(localPath);
  return files;
}

/** What a push states of the app besides its content, policy and icon. */
function rawAppMetadata(localApp: AppFile & { labels?: string[] }, app?: unknown) {
  const { summary, labels } = withResets("app", localApp, app);
  return { summary, labels };
}

export async function pushRawApp(
  workspace: string,
  remotePath: string,
  localPath: string,
  message?: string,
  defaultTs: "bun" | "deno" = "bun",
  permissionedAsContext?: PermissionedAsContext,
  customPathFromFile = true,
): Promise<void> {
  if (alreadySynced.includes(localPath)) {
    return;
  }
  alreadySynced.push(localPath);
  remotePath = remotePath.replaceAll(SEP, "/");
  let app: any = undefined;
  // deleting old app if it exists in raw mode
  try {
    app = await wmill.getAppByPath({
      workspace,
      path: remotePath,
    });
  } catch {
    //ignore
  }
  // `app.policy` is cleared a few lines down, so capture it first. `raw_app.yaml`
  // records none of the policy, so anything the deploy drawer set is only here.
  const deployedPolicy: Policy | undefined = app?.policy;

  markAccessFromPolicy(app);
  // console.log(app);
  if (app) {
    app.policy = undefined;
  }

  if (!localPath.endsWith(SEP)) {
    localPath += SEP;
  }
  const appFilePath = localPath + "raw_app.yaml";
  const localApp = (await yamlParseFile(appFilePath)) as AppFile;
  const isolation = statedIsolation(localApp, true);

  // Load runnables from separate YAML files in the backend folder
  // Falls back to reading from raw_app.yaml if no separate files exist (backward compat)
  const backendPath = path.join(localPath, APP_BACKEND_FOLDER);
  const runnablesFromBackend = await loadRunnablesFromBackend(
    backendPath,
    defaultTs,
  );

  let runnables: Record<string, any>;
  if (Object.keys(runnablesFromBackend).length > 0) {
    // Use runnables from separate files (new format)
    runnables = runnablesFromBackend;
    log.info(
      colors.gray(
        `Loaded ${Object.keys(runnables).length} runnables from backend folder`,
      ),
    );
  } else if (localApp.runnables) {
    // Fall back to runnables from raw_app.yaml (old format)
    runnables = localApp.runnables;
    log.info(
      colors.gray(
        `Loaded ${
          Object.keys(runnables).length
        } runnables from raw_app.yaml (legacy format)`,
      ),
    );
  } else {
    runnables = {};
  }

  replaceInlineScripts(runnables, backendPath + SEP, true);
  repopulateFields(runnables);

  // Create a temporary app object for policy generation
  const appForPolicy = { ...localApp, runnables };
  // On create the backend applies folder defaults, so there is nothing to preserve.
  const preserveFields = preserveOnBehalfOfFields(
    remotePath,
    deployedPolicy,
    permissionedAsContext,
  );
  await generatingPolicy(
    appForPolicy,
    remotePath,
    executionModeForPush(localApp, deployedPolicy),
    basePolicy(
      localApp,
      deployedPolicy,
      !!preserveFields.preserve_on_behalf_of,
    ),
    isolation,
  );
  await warnAboutPinnedHashesMissingFromWorkspace(workspace, remotePath, runnables);

  const files = await collectAppFiles(localPath);
  checkIsolationForPush(
    remotePath,
    appForPolicy.policy as Policy | undefined,
    app ? { policy: deployedPolicy, sandbox_optional: app.sandbox_optional } : undefined,
    { runnables, files },
  );
  async function createBundleRaw() {
    log.info(colors.yellow.bold(`Creating raw app ${remotePath} bundle...`));
    // Detect frameworks to determine entry point
    const frameworks = detectFrameworks(localPath);
    const entryFile = frameworks.svelte
      ? "index.ts"
      : "index.tsx";
    const entryPoint = localPath + entryFile;
    const sharedUiDir = path.join(process.cwd(), "ui");
    return await createBundle({
      entryPoint: entryPoint,
      production: true,
      minify: true,
      sharedUiDir,
    });
  }
  // Build the value object, including data if present
  const value: Record<string, any> = { runnables, files };
  if (localApp.data) {
    value.data = localApp.data;
  }
  // The bundle inlines ui/, so its content decides staleness as much as the
  // app's own files do. Only the CLI reads this key back.
  const uiHash = importsSharedUi(files) ? await sharedUiHash() : undefined;
  if (uiHash) {
    value.shared_ui_hash = uiHash;
  }

  // extra_perms is synced independently via /acls/* — strip from the
  // up-to-date comparison so a perm-only edit doesn't trigger a rebuild +
  // new app_version. The kind segment is "raw_app" so git-sync writes back
  // to `<path>.raw_app.json`, not `<path>.app.json`. The backend granular_acls
  // handler routes "raw_app" to the `app` table (where v2 raw apps actually
  // live) while still dispatching DeployedObject::RawApp for git-sync.
  const {
    extra_perms: localPerms,
    sandbox: _sandbox,
    frontend_api: _frontendApi,
    custom_path: localCustomPath,
    ...localAppNoPerms
  } = withoutIgnoredFields("app", localApp) as AppFile & {
    extra_perms?: Record<string, boolean>;
  };
  const customPath = customPathFromFile ? localCustomPath : undefined;

  if (app) {
    // Check both metadata/runnables AND files for changes
    // Files need separate comparison because the metadata comparison leaves `value` out
    // The deployed app keeps runnables and data under `value`, and its policy
    // is compared regenerated, so none of the three is matched at the top level.
    const {
      runnables: _legacyRunnables,
      data: _data,
      policy: _statedPolicy,
      icon: _icon,
      ...localMetadata
    } = localAppNoPerms as typeof localAppNoPerms & { runnables?: unknown; data?: unknown };
    const metadataUpToDate =
      isUpToDate("app", localMetadata, app) &&
      iconUpToDate(localApp.icon, app) &&
      deepEqual(runnables, app.value?.runnables) &&
      deepEqual(value.data, app.value?.data) &&
      policyUpToDate(appForPolicy.policy, deployedPolicy) &&
      changedCustomPath(customPath, app) === undefined &&
      isolationUpToDate(isolation, deployedPolicy, true);
    const filesUpToDate =
      deepEqual(files, app.value?.files) &&
      app.value?.shared_ui_hash === value.shared_ui_hash;
    if (metadataUpToDate && filesUpToDate) {
      log.info(colors.green(`App ${remotePath} is up to date`));
    } else {
      const { js, css } = await createBundleRaw();
      log.info(colors.bold.yellow(`Updating app ${remotePath}...`));
      await wmill.updateAppRaw({
        workspace,
        path: remotePath,
        formData: {
          app: {
            value,
            path: remotePath,
            ...rawAppMetadata(localApp, app),
            policy: appForPolicy.policy,
            icon: iconForUpdate(localApp.icon),
            ...preserveFields,
            deployment_message: message,
            // Preserve any user draft at this path (see backend skip_draft_deletion).
            skip_draft_deletion: true,
            custom_path: changedCustomPath(customPath, app),
          },
          js,
          css,
        },
      });
    }
  } else {
    const { js, css } = await createBundleRaw();
    await wmill.createAppRaw({
      workspace,
      formData: {
        app: {
          value,
          path: remotePath,
          ...rawAppMetadata(localApp),
          policy: appForPolicy.policy,
          ...(localApp.icon ? { icon: localApp.icon } : {}),
          deployment_message: message,
          // Preserve any user draft at this path (see backend skip_draft_deletion).
          skip_draft_deletion: true,
          ...(customPath ? { custom_path: customPath } : {}),
        },
        js,
        css,
      },
    });
  }

  // No refetch needed: folder perms are never merged into item.extra_perms,
  // and the body sent to update_app_raw / create_app_raw omits the field.
  await applyExtraPermsDiff(
    workspace,
    "raw_app",
    remotePath,
    localPerms,
    (app as any)?.extra_perms,
  );
}

/**
 * `@windmill-labs/shared-utils` up to 1.0.13 derives the policy without `viewer_data_access`,
 * which would silently deploy an inline runnable that asks to connect as its viewer as one
 * connecting as the app. The server honors the flag on inline runnables only.
 */
export function carryViewerDataAccess(
  runnables: Record<string, any> | undefined,
  policy: Policy | undefined,
) {
  const triggerables = policy?.triggerables_v2 as Record<string, any> | undefined;
  if (!runnables || !triggerables) return;
  for (const [id, runnable] of Object.entries(runnables)) {
    if (runnable?.viewer_data_access !== true) continue;
    if (runnable.type !== "inline" && runnable.type !== "runnableByName") continue;
    for (const [key, triggerable] of Object.entries(triggerables)) {
      if (key.startsWith(`${id}:rawscript/`)) triggerable.viewer_data_access = true;
    }
  }
}

function pinnedScripts(
  runnables: Record<string, any> | undefined,
): [string, any, string][] {
  return Object.entries(runnables ?? {}).flatMap(([id, runnable]) =>
    (runnable?.type === "path" || runnable?.type === "runnableByPath") &&
      runnable.runType === "script" &&
      typeof runnable.hash === "string" &&
      runnable.hash !== ""
      ? [[id, runnable, runnable.hash]]
      : []
  );
}

/**
 * `@windmill-labs/shared-utils` up to 1.0.14 derives the policy without a script runnable's
 * pinned `hash`. The server fills it in on deploy, so without it here `policyUpToDate` would
 * find a pinned app changed on every push.
 */
export function carryPinnedHashes(
  runnables: Record<string, any> | undefined,
  policy: Policy | undefined,
) {
  const triggerables = policy?.triggerables_v2 as Record<string, any> | undefined;
  if (!triggerables) return;
  for (const [id, runnable, hash] of pinnedScripts(runnables)) {
    const triggerable = triggerables[`${id}:script/${runnable.path}`];
    if (triggerable) triggerable.hash = hash;
  }
}

// A script hash covers the version history and the deployer, so the same script pushed to
// another workspace gets another hash: a runnable pinned to one in an app pulled elsewhere
// names a version the target never had, and fails there with "script not found".
async function warnAboutPinnedHashesMissingFromWorkspace(
  workspace: string,
  remotePath: string,
  runnables: Record<string, any> | undefined,
): Promise<void> {
  const missing: string[] = [];
  for (const [id, runnable, hash] of pinnedScripts(runnables)) {
    try {
      await wmill.getScriptByHash({ workspace, hash });
    } catch (e: any) {
      if (e?.status === 404) {
        missing.push(`- ${id}: ${runnable.path} (hash ${hash})`);
      }
    }
  }
  if (missing.length > 0) {
    log.warn(
      `App ${remotePath} has runnable(s) locked to a script version that does not exist in workspace ${workspace}:\n` +
        `${missing.join("\n")}\n` +
        `A script's hash depends on its version history and on who deployed it, so it usually differs between workspaces, ` +
        `and these runnables will fail with "script not found". ` +
        `Remove the \`hash:\` line from these runnables so they run the latest version deployed at their path.`,
    );
  }
}

export async function generatingPolicy(
  app: any,
  path: string,
  executionMode: AppExecutionMode,
  base: Policy | undefined,
  isolation?: AppIsolation,
) {
  log.info(colors.gray(`Generating fresh policy for app ${path}...`));
  try {
    app.policy = await windmillUtils.updateRawAppPolicy(app.runnables, base);
    carryViewerDataAccess(app.runnables, app.policy);
    carryPinnedHashes(app.runnables, app.policy);
    finalizeDerivedPolicy(app.policy, executionMode, isolation, true);
  } catch (e) {
    log.error(colors.red(`Error generating policy for app ${path}: ${e}`));
    throw e;
  }
}

async function pushRawAppCommand(
  opts: GlobalOptions,
  filePath: string,
  remotePath: string,
) {
  if (!validatePath(remotePath)) {
    return;
  }
  const workspace = await resolveWorkspace(opts);
  await requireLogin(opts);
  const merged = await mergeConfigWithConfigFile(opts);

  await pushRawApp(
    workspace.workspaceId,
    remotePath,
    filePath,
    undefined,
    merged.defaultTs,
    await buildPermissionedAsContext(
      workspace.workspaceId,
      await readEffectiveSyncBehavior(opts, workspace),
    ),
  );
  log.info(colors.bold.underline.green("Raw app pushed"));
}
