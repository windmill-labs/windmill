import { Command } from "@cliffy/command";
import { colors } from "@cliffy/ansi/colors";
import * as log from "../../core/log.ts";
import { sep as SEP } from "node:path";
import * as windmillUtils from "@windmill-labs/shared-utils";
import { yamlParseFile } from "../../utils/yaml.ts";
import * as getPort from "get-port";
import { resolveBindPort } from "../../utils/port-probe.ts";
import * as open from "open";
import { GlobalOptions } from "../../types.ts";
import * as http from "node:http";
import * as fs from "node:fs";
import * as path from "node:path";
import process from "node:process";
import { Buffer } from "node:buffer";
import { writeFileSync } from "node:fs";
import { getHeaders, readTextFile } from "../../utils/utils.ts";
import { detectAuthGatewayChallenge } from "../../utils/http_guards.ts";
import { WebSocket, WebSocketServer } from "ws";
import {
  createFrameworkPlugins,
  createSharedUiPlugin,
  detectFrameworks,
  ensureNodeModules,
  findSharedUiDir,
  getDevBuildOptions,
} from "./bundle.ts";
import { wmillTsDev as wmillTs } from "./wmillTsDev.ts";
import * as wmill from "../../../gen/services.gen.ts";
import { logQueueStatus } from "../../utils/job_polling.ts";
import { resolveWorkspace } from "../../core/context.ts";
import { requireLogin } from "../../core/auth.ts";
import {
  getWmillYamlPath,
  GLOBAL_CONFIG_OPT,
  mergeConfigWithConfigFile,
} from "../../core/conf.ts";
import { listSyncCodebases } from "../../utils/codebase.ts";
import { replaceInlineScripts, repopulateFields } from "./app.ts";
import { Runnable } from "./metadata.ts";
import {
  APP_BACKEND_FOLDER,
  inferAllInlineSchemas,
  inferRunnableSchemaFromFile,
} from "./app_metadata.ts";
import { loadRunnablesFromBackend } from "./raw_apps.ts";
import { regenerateAgentDocs } from "./generate_agents.ts";
import {
  getFolderSuffix,
  hasFolderSuffix,
  loadNonDottedPathsSetting,
} from "../../utils/resource_folders.ts";
import { isAllowedHostHeader, isJobId } from "../../utils/dev_server_access.ts";
import {
  createRecorderShellHTML,
  DEV_RECORDER_BUNDLE,
  isOwnOrigin,
  isRecordingFileName,
  RECORDER_BUNDLE_PATH,
  RECORDER_SAVE_PATH,
  RECORDER_SHELL_PATH,
  recordingFileName,
  RECORDINGS_FOLDER,
} from "./devRecorder.ts";

// Resolved once per `wmill app dev` run from wmill.yaml; a bare `.ts` under
// backend/ denotes this runtime, so readers must agree with the path assigner.
let defaultTs: "bun" | "deno" = "bun";
const DEFAULT_PORT = 4000;
const DEFAULT_HOST = "localhost";

// HTML template with live reload and SQL migration modal
const createHTML = (jsPath: string, cssPath: string, appCtx: unknown) => `
<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>Windmill App Dev Preview</title>
  <style>
    /* Declared before the user stylesheet so Tailwind's layers (theme, base,
       components, utilities) are appended after wmill-shell and win the
       cascade. Unlayered styles would override Tailwind utilities. */
    @layer wmill-shell {
      * {
        margin: 0;
        padding: 0;
        box-sizing: border-box;
      }
    }
  </style>
  <link rel="stylesheet" href="${cssPath}">
  <style>
    body {
      font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', 'Roboto', 'Oxygen',
        'Ubuntu', 'Cantarell', 'Fira Sans', 'Droid Sans', 'Helvetica Neue', sans-serif;
      -webkit-font-smoothing: antialiased;
      -moz-osx-font-smoothing: grayscale;
    }
    #root {
      width: 100%;
      height: 100vh;
    }
    /* SQL Migration Modal Styles */
    .sql-modal-overlay {
      display: none;
      position: fixed;
      top: 0;
      left: 0;
      width: 100%;
      height: 100%;
      background: rgba(0, 0, 0, 0.5);
      z-index: 10000;
      justify-content: center;
      align-items: center;
    }
    .sql-modal-overlay.visible {
      display: flex;
    }
    .sql-modal {
      background: white;
      border-radius: 8px;
      max-width: 700px;
      width: 90%;
      max-height: 80vh;
      display: flex;
      flex-direction: column;
      box-shadow: 0 4px 20px rgba(0, 0, 0, 0.3);
    }
    .sql-modal-header {
      padding: 16px 20px;
      border-bottom: 1px solid #e0e0e0;
      display: flex;
      justify-content: space-between;
      align-items: center;
    }
    .sql-modal-header h2 {
      margin: 0;
      font-size: 18px;
      color: #333;
    }
    .sql-modal-header .close-btn {
      background: none;
      border: none;
      font-size: 24px;
      cursor: pointer;
      color: #666;
    }
    .sql-modal-body {
      padding: 20px;
      overflow-y: auto;
      flex: 1;
    }
    .sql-modal-body p {
      margin-bottom: 12px;
      color: #555;
    }
    .sql-modal-body pre {
      background: #f5f5f5;
      padding: 12px;
      border-radius: 4px;
      overflow-x: auto;
      font-size: 13px;
      max-height: 300px;
      overflow-y: auto;
    }
    .sql-modal-footer {
      padding: 16px 20px;
      border-top: 1px solid #e0e0e0;
      display: flex;
      justify-content: flex-end;
      gap: 12px;
    }
    .sql-modal-footer button {
      padding: 10px 20px;
      border-radius: 4px;
      cursor: pointer;
      font-size: 14px;
    }
    .sql-modal-footer .cancel-btn {
      background: #f0f0f0;
      border: 1px solid #ccc;
      color: #333;
    }
    .sql-modal-footer .apply-btn {
      background: #3b82f6;
      border: none;
      color: white;
    }
    .sql-modal-footer .apply-btn:hover {
      background: #2563eb;
    }
    .sql-modal-footer .apply-btn:disabled {
      background: #9ca3af;
      cursor: not-allowed;
    }
    .sql-result {
      margin-top: 12px;
      padding: 12px;
      border-radius: 4px;
    }
    .sql-result.success {
      background: #dcfce7;
      color: #166534;
    }
    .sql-result.error {
      background: #fee2e2;
      color: #991b1b;
    }
  </style>
</head>
<body>
  <div id="root"></div>
  <!-- SQL Migration Modal -->
  <div id="sql-modal-overlay" class="sql-modal-overlay">
    <div class="sql-modal">
      <div class="sql-modal-header">
        <h2>Apply SQL Migration</h2>
        <button class="close-btn" onclick="closeSqlModal()">&times;</button>
      </div>
      <div class="sql-modal-body">
        <p><strong>File:</strong> <span id="sql-file-name"></span></p>
        <p><strong>Datatable:</strong> <span id="sql-datatable"></span></p>
        <p><strong>SQL to execute:</strong></p>
        <pre id="sql-content"></pre>
        <div id="sql-result"></div>
      </div>
      <div class="sql-modal-footer">
        <button class="cancel-btn" onclick="closeSqlModal()">Cancel</button>
        <button class="apply-btn" id="apply-sql-btn" onclick="applySql()">Apply SQL</button>
      </div>
    </div>
  </div>
  <script>window.ctx = ${JSON.stringify(appCtx).replace(/</g, "\\u003c")}; window.ctx.query = Object.fromEntries(new URLSearchParams(location.search));</script>
  <script src="${jsPath}"></script>
  <script>
    // Live reload via EventSource
    const evtSource = new EventSource('/__events');
    evtSource.addEventListener('change', () => {
      console.log('🔄 Files changed, reloading...');
      location.reload();
    });
    evtSource.addEventListener('error', () => {
      console.log('⚠️ Lost connection to dev server, retrying...');
    });

    // SQL Migration Modal handling
    let pendingSqlMigration = null;
    let sqlWebSocket = null;
    let closeModalTimeout = null;

    function initSqlWebSocket() {
      const wsProtocol = location.protocol === 'https:' ? 'wss:' : 'ws:';
      sqlWebSocket = new WebSocket(wsProtocol + '//' + location.host);

      sqlWebSocket.onmessage = (event) => {
        const data = JSON.parse(event.data);
        if (data.type === 'sqlMigration') {
          showSqlModal(data);
        } else if (data.type === 'sqlMigrationResult') {
          showSqlResult(data);
        }
      };

      sqlWebSocket.onclose = () => {
        // Reconnect after a delay
        setTimeout(initSqlWebSocket, 1000);
      };
    }

    function showSqlModal(data) {
      // Cancel any pending close from a previous migration's success
      if (closeModalTimeout) {
        clearTimeout(closeModalTimeout);
        closeModalTimeout = null;
      }
      pendingSqlMigration = data;
      document.getElementById('sql-file-name').textContent = data.fileName;
      document.getElementById('sql-datatable').textContent = data.datatable || 'Not configured';
      document.getElementById('sql-content').textContent = data.sql;
      document.getElementById('sql-result').innerHTML = '';
      document.getElementById('sql-result').className = 'sql-result';
      document.getElementById('apply-sql-btn').disabled = !data.datatable;
      document.getElementById('apply-sql-btn').textContent = 'Apply SQL';
      document.getElementById('sql-modal-overlay').classList.add('visible');
    }

    function closeSqlModal(skip = true) {
      if (skip && pendingSqlMigration && sqlWebSocket) {
        // Notify server that user skipped this file
        sqlWebSocket.send(JSON.stringify({
          type: 'skipSqlMigration',
          fileName: pendingSqlMigration.fileName
        }));
      }
      document.getElementById('sql-modal-overlay').classList.remove('visible');
      pendingSqlMigration = null;
    }

    function applySql() {
      if (!pendingSqlMigration || !sqlWebSocket) return;

      document.getElementById('apply-sql-btn').disabled = true;
      document.getElementById('apply-sql-btn').textContent = 'Applying...';

      sqlWebSocket.send(JSON.stringify({
        type: 'applySqlMigration',
        fileName: pendingSqlMigration.fileName,
        sql: pendingSqlMigration.sql,
        datatable: pendingSqlMigration.datatable
      }));
    }

    function showSqlResult(data) {
      const resultDiv = document.getElementById('sql-result');
      if (data.error) {
        resultDiv.className = 'sql-result error';
        resultDiv.innerHTML = '<strong>Error:</strong> ' + escapeHtml(data.message);
        document.getElementById('apply-sql-btn').disabled = false;
        document.getElementById('apply-sql-btn').textContent = 'Apply SQL';
      } else {
        resultDiv.className = 'sql-result success';
        resultDiv.innerHTML = '<strong>Success!</strong> SQL applied and file deleted.';
        // Auto-close after success (don't send skip since server already handled it)
        // Save timeout ID so it can be cancelled if a new migration arrives
        closeModalTimeout = setTimeout(() => {
          closeModalTimeout = null;
          closeSqlModal(false);
        }, 1500);
      }
    }

    function escapeHtml(text) {
      const div = document.createElement('div');
      div.textContent = text;
      return div.innerHTML;
    }

    // Initialize WebSocket for SQL migrations
    initSqlWebSocket();
  </script>
</body>
</html>
`;

interface DevOptions extends GlobalOptions {
  port?: number;
  host?: string;
  entry?: string;
  open?: boolean;
  recording?: boolean;
  runInstallScripts?: boolean;
}

async function dev(opts: DevOptions, appFolder?: string) {
  GLOBAL_CONFIG_OPT.noCdToRoot = true;

  // Search for wmill.yaml by traversing upward (without git root constraint)
  // to initialize nonDottedPaths setting before using folder suffix functions
  await loadNonDottedPathsSetting();

  // Resolve target directory from argument or use current directory
  const originalCwd = process.cwd();
  let targetDir = originalCwd;

  if (appFolder) {
    targetDir = path.isAbsolute(appFolder)
      ? appFolder
      : path.join(originalCwd, appFolder);

    if (!fs.existsSync(targetDir)) {
      log.error(colors.red(`Error: Directory not found: ${targetDir}`));
      process.exit(1);
    }
  }

  // Validate that target is a .raw_app folder
  const targetDirName = path.basename(targetDir);

  if (!hasFolderSuffix(targetDirName, "raw_app")) {
    log.error(
      colors.red(
        `Error: The dev command must be run inside a ${
          getFolderSuffix("raw_app")
        } folder.\n` +
          `Target directory: ${targetDirName}\n` +
          `Please navigate to a folder ending with '${
            getFolderSuffix("raw_app")
          }' or specify one as argument.`,
      ),
    );
    process.exit(1);
  }

  // Check for raw_app.yaml in target directory
  const rawAppPath = path.join(targetDir, "raw_app.yaml");
  if (!fs.existsSync(rawAppPath)) {
    log.error(
      colors.red(
        `Error: raw_app.yaml not found in ${targetDir}.\n` +
          `The dev command requires a ${
            getFolderSuffix("raw_app")
          } folder containing a raw_app.yaml file.`,
      ),
    );
    process.exit(1);
  }

  // Resolve workspace and authenticate (from original cwd to find wmill.yaml)
  const workspace = await resolveWorkspace(opts);
  await requireLogin(opts);
  const workspaceId = workspace.workspaceId;

  // What the deployed app receives as `window.ctx`: the viewer's membership in this
  // workspace, shaped as the frontend's UserExt, or no viewer when it can't be looked up.
  const viewer = await wmill.whoami({ workspace: workspaceId }).catch(() => undefined);
  const appCtx = {
    ctx: viewer && {
      ...viewer,
      workspace_id: workspaceId,
      pgroups: (viewer.groups ?? []).map((g) => `g/${g}`),
    },
    workspace: workspaceId,
  };

  // Resolve relative imports in app inline scripts from local (not-yet-deployed)
  // content so previews use locally-edited workspace libs instead of deployed.
  // Computed here as a startup snapshot; re-run `wmill app dev` to pick up
  // later edits to imported workspace scripts. Degrades gracefully (undefined)
  // on older backends. The walk must run from the wmill.yaml root so that the
  // supported `cd <app>__raw_app && wmill app dev` invocation (cwd is the
  // raw_app folder) still sees sibling workspace scripts like `f/lib.ts`.
  let appTempRefs: Record<string, string> | undefined = undefined;
  {
    const wmillYamlPath = getWmillYamlPath();
    const workspaceRoot = wmillYamlPath
      ? path.dirname(wmillYamlPath)
      : originalCwd;
    const relAppFolder = path.relative(workspaceRoot, targetDir) || ".";
    const mergedOpts = await mergeConfigWithConfigFile(opts);
    defaultTs = mergedOpts.defaultTs ?? "bun";
    const codebases = await listSyncCodebases(mergedOpts);
    const { buildPreviewTempScriptRefs } = await import(
      "../generate-metadata/generate-metadata.ts"
    );
    const savedCwd = process.cwd();
    if (workspaceRoot !== savedCwd) {
      process.chdir(workspaceRoot);
    }
    try {
      appTempRefs = await buildPreviewTempScriptRefs(
        workspace,
        mergedOpts as any,
        codebases,
        { kind: "app", folder: relAppFolder, rawApp: true },
      );
    } finally {
      if (workspaceRoot !== savedCwd) {
        process.chdir(savedCwd);
      }
    }
  }

  // Change to target directory for the rest of the command
  if (appFolder) {
    process.chdir(targetDir);
  }

  // Load app path from raw_app.yaml
  const rawApp = (await yamlParseFile(rawAppPath)) as any;
  const appPath = rawApp?.custom_path ?? "u/unknown/newapp";

  // Dynamically import esbuild only when the dev command is called.
  // Native-only here (no esbuild-wasm fallback via getEsbuild): dev is a local
  // interactive command that relies on context()/watch, whose semantics under
  // wasm are untested. The host/binary-mismatch fallback covers the bundling
  // paths that run on workers/CI via `wmill sync push`.
  const esbuild = await import("esbuild");

  const host = opts.host ?? DEFAULT_HOST;
  // Probe both IPv4 and IPv6 stacks only when binding to localhost — that's
  // the case where the OS may route traffic to a leftover listener on the
  // other stack (see cli/src/utils/port-probe.ts). For an explicit IP host
  // there's only one stack to worry about, so don't move the user's
  // requested port over a phantom v6 collision.
  const probeBothStacks = host === DEFAULT_HOST;
  const port = opts.port !== undefined
    ? (probeBothStacks
      ? await resolveBindPort(opts.port, "--port", {
          info: (m) => log.info(m),
          warn: (m) => log.warn(m),
        })
      : opts.port)
    : await getPort.default({
        port: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10].map((p) => p + DEFAULT_PORT),
      });
  const shouldOpen = opts.open ?? true;

  // Detect frameworks to determine default entry point
  const frameworks = detectFrameworks(process.cwd());
  const defaultEntry = frameworks.svelte
    ? "index.ts"
    : "index.tsx";
  const entryPoint = opts.entry ?? defaultEntry;

  // Verify entry point exists
  if (!fs.existsSync(entryPoint)) {
    log.error(
      colors.red(
        `Entry point "${entryPoint}" not found. Please specify a valid entry point with --entry.`,
      ),
    );
    process.exit(1);
  }

  // Ensure node_modules exists
  const appDir = path.dirname(entryPoint) || process.cwd();
  await ensureNodeModules(appDir, opts.runInstallScripts);

  // In-memory cache of inferred schemas (runnableId -> schema)
  // Used to generate wmill.d.ts without modifying raw_app.yaml
  // Seed with schemas inferred from every inline code file in the backend folder
  // so the initial wmill.d.ts already has typed args (without waiting for a file
  // change to trigger the watcher).
  const inferredSchemas: Record<string, any> = {};
  try {
    Object.assign(
      inferredSchemas,
      await inferAllInlineSchemas(process.cwd(), defaultTs),
    );
  } catch (err: any) {
    log.warn(
      colors.yellow(
        `Could not seed inline schemas at startup: ${err.message}`,
      ),
    );
  }

  // In-memory cache of schemas for path-based runnables fetched from the API.
  // Path-based runnables don't carry their schema in the local YAML (the script /
  // flow at the path is the source of truth), so we fetch once at dev start and
  // reuse for every wmill.d.ts regeneration.
  const pathRunnableSchemas: Record<string, any> = {};
  try {
    const initialRunnables = await loadRunnablesFromBackend(
      path.join(process.cwd(), APP_BACKEND_FOLDER),
      defaultTs,
    );
    Object.assign(
      pathRunnableSchemas,
      await fetchPathRunnableSchemas(workspaceId, initialRunnables),
    );
  } catch (err: any) {
    log.warn(
      colors.yellow(
        `Could not fetch schemas for path-based runnables: ${err.message}`,
      ),
    );
  }

  await genRunnablesTs(inferredSchemas, pathRunnableSchemas);

  // Ensure dist directory exists
  const distDir = path.join(process.cwd(), "dist");
  if (!fs.existsSync(distDir)) {
    fs.mkdirSync(distDir);
  }

  // Session recording: the app moves into an iframe of a shell page holding the
  // recorder toolbar, and finished recordings land in the app folder.
  const recordingEnabled = opts.recording ?? false;
  const recordingsDir = path.join(process.cwd(), RECORDINGS_FOLDER);
  // The player is a page of the instance this app is developed against, so the
  // recording it fetches from here crosses origins.
  const playerBaseUrl = workspace.remote.endsWith("/")
    ? workspace.remote
    : `${workspace.remote}/`;
  const playerOrigin = (() => {
    try {
      return new URL(playerBaseUrl).origin;
    } catch {
      return undefined;
    }
  })();

  // SSE clients for live reload
  const clients: http.ServerResponse[] = [];

  function notifyClients() {
    clients.forEach((client) => {
      client.write(`event: change\ndata: reload\n\n`);
    });
  }

  const buildOptions = getDevBuildOptions(entryPoint, frameworks.svelte);

  const foundUiDir = findSharedUiDir(appDir);
  const sharedUiDir =
    foundUiDir && fs.existsSync(foundUiDir) ? foundUiDir : undefined;

  // Load framework-specific plugins (svelte, tailwind) based on package.json
  const frameworkPlugins = await createFrameworkPlugins(appDir, sharedUiDir);

  const sharedUiPlugins = sharedUiDir
    ? [createSharedUiPlugin(sharedUiDir, appDir)]
    : [];

  const wmillPlugin = {
    name: "wmill-virtual",
    setup(build: any) {
      // Intercept imports of wmill with various path formats:
      // - wmill, wmill.ts (bare import)
      // - /wmill, /wmill.ts (absolute)
      // - ./wmill, ./wmill.ts (same directory)
      // - ../wmill, ../../wmill, etc. (parent directories)
      build.onResolve(
        { filter: /^(\.\.\/)+wmill(\.ts)?$|^(\.\/|\/)?wmill(\.ts)?$/ },
        (args: any) => {
          log.info(colors.yellow(`[wmill-virtual] Intercepted: ${args.path}`));
          return {
            path: args.path,
            namespace: "wmill-virtual",
          };
        },
      );

      // Provide the virtual module content
      build.onLoad(
        { filter: /.*/, namespace: "wmill-virtual" },
        (args: any) => {
          const contents = wmillTs();
          log.info(
            colors.yellow(
              `[wmill-virtual] Loading virtual module: ${args.path}`,
            ),
          );
          log.info(
            colors.gray(
              `[wmill-virtual] Exports: ${
                contents.match(/export (const|function) \w+/g)?.join(", ") ??
                  "none"
              }`,
            ),
          );
          return {
            contents,
            loader: "ts",
          };
        },
      );
    },
  };

  // Create esbuild context
  const ctx = await esbuild.context({
    ...buildOptions,
    plugins: [
      ...frameworkPlugins,
      {
        name: "notify-on-rebuild",
        setup(build: any) {
          build.onEnd((result: any) => {
            if (result.errors.length === 0) {
              log.info(
                colors.green("✅ Build succeeded, notifying clients..."),
              );
              notifyClients();
            } else {
              log.error(colors.red("❌ Build failed:"));
              result.errors.forEach((error: any) => {
                log.error(colors.red(error.text));
              });
            }
          });
        },
      },
      wmillPlugin,
      ...sharedUiPlugins,
    ],
  });

  // Start watching
  await ctx.watch();
  log.info(colors.blue("👀 Watching for file changes...\n"));

  // Initial build
  await ctx.rebuild();

  // Watch runnables folder for changes
  const runnablesPath = path.join(process.cwd(), APP_BACKEND_FOLDER);
  let runnablesWatcher: fs.FSWatcher | undefined;

  if (fs.existsSync(runnablesPath)) {
    log.info(
      colors.blue(`👁️  Watching runnables folder at: ${runnablesPath}\n`),
    );
    runnablesWatcher = fs.watch(runnablesPath, { recursive: true });

    // Per-file debounce timeouts for schema inference (longer debounce for typing)
    const schemaInferenceTimeouts: Record<string, ReturnType<typeof setTimeout>> = {};
    const SCHEMA_DEBOUNCE_MS = 500; // Wait 500ms after last change before inferring schema

    // Handle runnables file changes via callback
    runnablesWatcher.on("change", (_eventType, filename) => {
      if (!filename) return;
      const fileStr = typeof filename === "string" ? filename : filename.toString();
      const changedPath = path.join(runnablesPath, fileStr);
      const relativePath = path.relative(process.cwd(), changedPath);
      const relativeToRunnables = fileStr;

      // Skip lock files
      if (changedPath.endsWith(".lock")) {
        return;
      }

      // Log the change event
      log.info(
        colors.cyan(
          `📝 Runnable changed [${_eventType}]: ${relativePath}`,
        ),
      );

      // Debounce schema inference per file (wait for typing to finish)
      if (schemaInferenceTimeouts[changedPath]) {
        clearTimeout(schemaInferenceTimeouts[changedPath]);
      }

      schemaInferenceTimeouts[changedPath] = setTimeout(async () => {
        delete schemaInferenceTimeouts[changedPath];

        try {
          log.info(
            colors.cyan(
              `📝 Inferring schema for: ${relativeToRunnables}`,
            ),
          );
          // Infer schema for this runnable (returns schema in memory, doesn't write to file)
          const result = await inferRunnableSchemaFromFile(
            process.cwd(),
            relativeToRunnables,
            defaultTs,
          );
          if (result) {
            // Store inferred schema in memory
            inferredSchemas[result.runnableId] = result.schema;
            log.info(
              colors.green(
                `  Inferred Schemas: ${
                  JSON.stringify(
                    inferredSchemas,
                    null,
                    2,
                  )
                }`,
              ),
            );
            // Regenerate wmill.d.ts with updated schema from memory
            await genRunnablesTs(inferredSchemas, pathRunnableSchemas);
          }
        } catch (error: any) {
          log.error(
            colors.red(`Error inferring schema: ${error.message}`),
          );
        }
      }, SCHEMA_DEBOUNCE_MS);
    });

    runnablesWatcher.on("error", (error: Error) => {
      log.error(colors.red(`Error watching runnables: ${error.message}`));
    });
  } else {
    log.info(
      colors.gray(
        "ℹ️  No runnables folder found (will not watch for runnable changes)\n",
      ),
    );
  }

  // Same ceiling the player refuses to load past, so nothing is written here
  // that could not be replayed.
  const MAX_RECORDING_BYTES = 100 * 1024 * 1024;

  function sendJson(res: http.ServerResponse, status: number, body: unknown) {
    res.writeHead(status, { "Content-Type": "application/json" });
    res.end(JSON.stringify(body));
  }

  /** Write the recording under a name nothing else holds. `wx` is what makes
   * this safe: two tabs stopping in the same millisecond both create, and the
   * loser retries rather than overwriting the winner. */
  async function writeRecording(body: string): Promise<string> {
    const now = new Date();
    for (let attempt = 0; attempt < 100; attempt++) {
      const file = recordingFileName(now, attempt);
      try {
        await fs.promises.writeFile(path.join(recordingsDir, file), body, {
          flag: "wx",
        });
        return file;
      } catch (error: any) {
        if (error?.code !== "EEXIST") throw error;
      }
    }
    throw new Error("Could not find a free recording file name");
  }

  function saveRecording(req: http.IncomingMessage, res: http.ServerResponse) {
    if (!isOwnOrigin(req.headers.origin, req.headers.host)) {
      sendJson(res, 403, { error: "Cross-origin recording upload refused" });
      return;
    }
    const chunks: Buffer[] = [];
    let size = 0;
    let refused = false;
    // An upload cut short (by the refusal below, or by the browser) raises
    // 'error' on the request, which unhandled takes the dev server down.
    req.on("error", (error: Error) => {
      if (!refused) {
        log.warn(colors.yellow(`Recording upload failed: ${error.message}`));
      }
    });
    req.on("data", (chunk: Buffer) => {
      if (refused) return;
      size += chunk.length;
      if (size > MAX_RECORDING_BYTES) {
        refused = true;
        // Torn down only once the 413 is on the wire: destroying the socket
        // first loses the response the browser is waiting to read.
        res.on("finish", () => req.destroy());
        sendJson(res, 413, {
          error: `Recording exceeds ${MAX_RECORDING_BYTES} bytes`,
        });
        return;
      }
      chunks.push(chunk);
    });
    req.on("end", async () => {
      if (refused) return;
      const body = Buffer.concat(chunks).toString("utf-8");
      try {
        JSON.parse(body);
      } catch {
        sendJson(res, 400, { error: "Body is not valid JSON" });
        return;
      }
      let file: string;
      try {
        await fs.promises.mkdir(recordingsDir, { recursive: true });
        file = await writeRecording(body);
      } catch (error: any) {
        log.error(colors.red(`Failed to save recording: ${error.message}`));
        sendJson(res, 500, { error: error.message });
        return;
      }
      log.info(
        colors.green(
          `🎬 Recording saved to ${path.join(RECORDINGS_FOLDER, file)}`,
        ),
      );
      log.info(
        colors.gray(
          `   Replay it at ${playerBaseUrl}replay (open the file, or use ?src=)`,
        ),
      );
      sendJson(res, 200, { file });
    });
  }

  function serveRecording(url: string, res: http.ServerResponse) {
    const file = url.slice(RECORDER_SAVE_PATH.length + 1);
    if (!isRecordingFileName(file)) {
      sendJson(res, 400, { error: "Invalid recording name" });
      return;
    }
    const filePath = path.join(recordingsDir, file);
    if (!fs.existsSync(filePath)) {
      sendJson(res, 404, { error: "Recording not found" });
      return;
    }
    res.writeHead(200, {
      "Content-Type": "application/json",
      // The player runs on the instance, not on the dev server: without this it
      // can fetch the recording but never read it.
      ...(playerOrigin ? { "Access-Control-Allow-Origin": playerOrigin } : {}),
    });
    // Streamed: a recording is megabytes, and this server also carries the app,
    // its live reload and every runnable call.
    fs.createReadStream(filePath).on("error", () => res.end()).pipe(res);
  }

  // Create HTTP server
  const server = http.createServer((req, res) => {
    const url = req.url || "/";

    if (recordingEnabled) {
      const pathname = url.split("?")[0];
      if (pathname === RECORDER_BUNDLE_PATH) {
        res.writeHead(200, { "Content-Type": "application/javascript" });
        res.end(DEV_RECORDER_BUNDLE);
        return;
      }
      if (pathname === RECORDER_SAVE_PATH && req.method === "POST") {
        saveRecording(req, res);
        return;
      }
      if (
        pathname.startsWith(`${RECORDER_SAVE_PATH}/`) && req.method === "GET"
      ) {
        serveRecording(pathname, res);
        return;
      }
      if (pathname === RECORDER_SHELL_PATH) {
        res.writeHead(200, { "Content-Type": "text/html" });
        res.end(
          createRecorderShellHTML({
            appPath,
            workspace: workspaceId,
            playerBaseUrl,
          }),
        );
        return;
      }
    }

    // SSE endpoint for live reload
    if (url === "/__events") {
      res.writeHead(200, {
        "Content-Type": "text/event-stream",
        "Cache-Control": "no-cache",
        Connection: "keep-alive",
      });
      res.write("data: connected\n\n");
      clients.push(res);

      req.on("close", () => {
        const index = clients.indexOf(res);
        if (index !== -1) clients.splice(index, 1);
      });
      return;
    }

    // Serve the bundled JS
    if (url === "/dist/bundle.js" || url === "/bundle.js") {
      const jsPath = path.join(process.cwd(), "dist/bundle.js");
      if (fs.existsSync(jsPath)) {
        res.writeHead(200, { "Content-Type": "application/javascript" });
        res.end(fs.readFileSync(jsPath));
      } else {
        res.writeHead(404);
        res.end("Bundle not found");
      }
      return;
    }

    // Serve the bundled CSS
    if (url === "/dist/bundle.css" || url === "/bundle.css") {
      const cssPath = path.join(process.cwd(), "dist/bundle.css");
      if (fs.existsSync(cssPath)) {
        res.writeHead(200, { "Content-Type": "text/css" });
        res.end(fs.readFileSync(cssPath));
      } else {
        res.writeHead(404);
        res.end("CSS not found");
      }
      return;
    }

    // Serve source maps
    if (url === "/dist/bundle.js.map" || url === "/bundle.js.map") {
      const mapPath = path.join(process.cwd(), "dist/bundle.js.map");
      if (fs.existsSync(mapPath)) {
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(fs.readFileSync(mapPath));
      } else {
        res.writeHead(404);
        res.end("Source map not found");
      }
      return;
    }

    if (url === "/dist/bundle.css.map" || url === "/bundle.css.map") {
      const mapPath = path.join(process.cwd(), "dist/bundle.css.map");
      if (fs.existsSync(mapPath)) {
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(fs.readFileSync(mapPath));
      } else {
        res.writeHead(404);
        res.end("Source map not found");
      }
      return;
    }

    // Serve injected HTML for root and any other path
    res.writeHead(200, { "Content-Type": "text/html" });
    res.end(createHTML("/dist/bundle.js", "/dist/bundle.css", appCtx));
  });

  // Its messages run runnables, SQL and API calls with the CLI's token, and a
  // browser lets a page of any origin open `ws://localhost:<port>`: only the
  // page this server serves, reached under a name DNS cannot re-point, may
  // upgrade.
  const wss = new WebSocketServer({
    server,
    verifyClient: (info: { req: http.IncomingMessage }) => {
      const { origin, host: hostHeader } = info.req.headers;
      if (
        isOwnOrigin(origin, hostHeader) &&
        isAllowedHostHeader(hostHeader, host)
      ) {
        return true;
      }
      log.warn(
        colors.yellow(
          `[WebSocket] Refused connection from origin ${JSON.stringify(origin)} (host ${JSON.stringify(hostHeader)}). Open http://localhost:${port}, or start with --host <name> to accept that name.`,
        ),
      );
      return false;
    },
  });

  // SQL migration state (defined here so it's accessible in WebSocket handler)
  const sqlToApplyPath = path.join(process.cwd(), "sql_to_apply");
  const sqlFileQueue: string[] = [];
  let currentSqlFile: string | null = null;

  // Helper to read datatable from raw_app.yaml
  async function getDatatableConfig(): Promise<string | undefined> {
    try {
      const rawApp = (await yamlParseFile(
        path.join(process.cwd(), "raw_app.yaml"),
      )) as any;
      return rawApp?.data?.datatable;
    } catch {
      return undefined;
    }
  }

  // Helper to broadcast SQL migration notification to all WebSocket clients
  function broadcastSqlMigration(
    fileName: string,
    sql: string,
    datatable: string | undefined,
  ) {
    const message = JSON.stringify({
      type: "sqlMigration",
      fileName,
      sql,
      datatable,
    });

    wss.clients.forEach((client: WebSocket) => {
      if (client.readyState === WebSocket.OPEN) {
        client.send(message);
      }
    });
  }

  // Helper to add a SQL file to the queue (if not already queued)
  function queueSqlFile(filePath: string): void {
    if (currentSqlFile === filePath) {
      return; // Already being shown
    }
    if (sqlFileQueue.includes(filePath)) {
      return; // Already in queue
    }
    sqlFileQueue.push(filePath);
  }

  // Helper to process the next SQL file in the queue
  async function processNextSqlFile(): Promise<void> {
    if (currentSqlFile !== null) {
      // Already showing a file, wait for it to be processed
      return;
    }

    if (sqlFileQueue.length === 0) {
      return;
    }

    const filePath = sqlFileQueue.shift()!;

    // Check if file still exists (might have been deleted)
    if (!fs.existsSync(filePath)) {
      log.info(
        colors.gray(`File no longer exists: ${path.basename(filePath)}`),
      );
      // Try next file
      await processNextSqlFile();
      return;
    }

    currentSqlFile = filePath;
    const fileName = path.basename(filePath);

    try {
      const sqlContent = await readTextFile(filePath);

      if (!sqlContent.trim()) {
        log.info(colors.gray(`Skipping empty file: ${fileName}`));
        currentSqlFile = null;
        await processNextSqlFile();
        return;
      }

      const datatable = await getDatatableConfig();

      log.info(
        colors.magenta(
          `📋 SQL file ready: ${fileName} (datatable: ${
            datatable || "not configured"
          }) [${sqlFileQueue.length} more in queue]`,
        ),
      );

      broadcastSqlMigration(fileName, sqlContent, datatable);
    } catch (error: any) {
      log.error(colors.red(`Error reading SQL file: ${error.message}`));
      currentSqlFile = null;
      await processNextSqlFile();
    }
  }

  // Helper to handle SQL file completion (success or skip)
  async function onSqlFileCompleted(
    filePath: string,
    deleteFile: boolean,
  ): Promise<void> {
    if (deleteFile && fs.existsSync(filePath)) {
      try {
        fs.unlinkSync(filePath);
        log.info(colors.green(`✓ Deleted: ${path.basename(filePath)}`));
      } catch (error: any) {
        log.error(
          colors.red(
            `Failed to delete ${path.basename(filePath)}: ${error.message}`,
          ),
        );
      }
    }

    currentSqlFile = null;
    // Process next file in queue
    await processNextSqlFile();
  }

  wss.on("connection", async (ws: WebSocket) => {
    log.info(colors.cyan("[WebSocket] Client connected"));

    // If there's a current SQL file being shown, send it to the new client
    if (currentSqlFile && fs.existsSync(currentSqlFile)) {
      try {
        const sqlContent = await readTextFile(currentSqlFile);
        const datatable = await getDatatableConfig();
        const fileName = path.basename(currentSqlFile);

        ws.send(JSON.stringify({
          type: "sqlMigration",
          fileName,
          sql: sqlContent,
          datatable,
        }));
        log.info(
          colors.magenta(`📋 Sent pending SQL file to new client: ${fileName}`),
        );
      } catch {
        // File might have been deleted, ignore
      }
    } else if (fs.existsSync(sqlToApplyPath)) {
      // No current file, but check if there are files to process
      const entries = fs.readdirSync(sqlToApplyPath);
      const sqlFiles = entries.filter((entry: string) =>
        entry.endsWith(".sql")
      );

      if (sqlFiles.length > 0 && sqlFileQueue.length === 0) {
        // Queue and process files
        for (const sqlFile of sqlFiles.sort()) {
          queueSqlFile(path.join(sqlToApplyPath, sqlFile));
        }
        await processNextSqlFile();
      }
    }

    ws.on("message", async (data: Buffer) => {
      try {
        const message = JSON.parse(data.toString());
        log.info(
          colors.cyan(`[WebSocket] Received: ${JSON.stringify(message)}`),
        );

        const { type, reqId, runnable_id, v, jobId, memoryId } = message;

        // Helper to send response
        const respond = (responseType: string, result: any, error: boolean) => {
          ws.send(JSON.stringify({ type: responseType, reqId, result, error }));
        };

        // Helper to execute and wait for result
        const runAndWaitForResult = async (
          runnableId: string,
          args: any,
          memoryId?: string,
        ): Promise<{ uuid: string; result: any }> => {
          const runnables = await loadRunnables();
          const runnable = runnables[runnableId];

          if (!runnable) {
            throw new Error(`Runnable not found: ${runnableId}`);
          }

          const uuid = await executeRunnable(
            runnable,
            workspaceId,
            appPath,
            runnableId,
            args,
            appTempRefs,
            previewModules(runnables, runnableId),
            memoryId,
          );
          log.info(colors.gray(`[backend] Job started: ${uuid}`));

          const result = await waitForJob(workspaceId, uuid);
          return { uuid, result };
        };

        if (
          (type === "waitJob" || type === "getJob" || type === "streamJob") &&
          !isJobId(jobId)
        ) {
          respond(
            type === "streamJob" ? "streamJobRes" : "backendRes",
            { message: `Invalid job id: ${JSON.stringify(jobId)}` },
            true,
          );
          return;
        }

        switch (type) {
          case "backend": {
            // Run a runnable synchronously and wait for result
            log.info(colors.blue(`[backend] Running runnable: ${runnable_id}`));
            try {
              const { result } = await runAndWaitForResult(runnable_id, v, memoryId);
              respond("backendRes", result, false);
            } catch (error: any) {
              log.error(colors.red(`[backend] Error: ${error.message}`));
              respond(
                "backendRes",
                { message: error.message, stack: error.stack },
                true,
              );
            }
            break;
          }

          case "backendAsync": {
            // Run a runnable asynchronously and return job ID immediately
            log.info(
              colors.blue(
                `[backendAsync] Running runnable async: ${runnable_id}`,
              ),
            );
            try {
              const runnables = await loadRunnables();
              const runnable = runnables[runnable_id];

              if (!runnable) {
                throw new Error(`Runnable not found: ${runnable_id}`);
              }

              const uuid = await executeRunnable(
                runnable,
                workspaceId,
                appPath,
                runnable_id,
                v,
                appTempRefs,
                previewModules(runnables, runnable_id),
                memoryId,
              );
              log.info(colors.gray(`[backendAsync] Job started: ${uuid}`));

              // Return job ID immediately
              respond("backendAsyncRes", uuid, false);

              // Wait for result in the background and send it when done
              waitForJob(workspaceId, uuid)
                .then((result) => {
                  respond("backendRes", result, false);
                })
                .catch((error: any) => {
                  respond(
                    "backendRes",
                    { message: error.message, stack: error.stack },
                    true,
                  );
                });
            } catch (error: any) {
              log.error(colors.red(`[backendAsync] Error: ${error.message}`));
              respond(
                "backendAsyncRes",
                { message: error.message, stack: error.stack },
                true,
              );
            }
            break;
          }

          case "waitJob": {
            // Wait for a job to complete and return its result
            log.info(colors.blue(`[waitJob] Waiting for job: ${jobId}`));
            try {
              const result = await waitForJob(workspaceId, jobId);
              respond("backendRes", result, false);
            } catch (error: any) {
              log.error(colors.red(`[waitJob] Error: ${error.message}`));
              respond(
                "backendRes",
                { message: error.message, stack: error.stack },
                true,
              );
            }
            break;
          }

          case "getJob": {
            // Get the current status/result of a job
            log.info(colors.blue(`[getJob] Getting job status: ${jobId}`));
            try {
              const result = await getJobStatus(workspaceId, jobId);
              respond("backendRes", result, false);
            } catch (error: any) {
              log.error(colors.red(`[getJob] Error: ${error.message}`));
              respond(
                "backendRes",
                { message: error.message, stack: error.stack },
                true,
              );
            }
            break;
          }

          case "streamJob": {
            // Stream job results using SSE
            log.info(colors.blue(`[streamJob] Streaming job: ${jobId}`));
            try {
              await streamJobWithSSE(
                workspaceId,
                jobId,
                reqId,
                ws,
                workspace.remote,
                workspace.token,
              );
            } catch (error: any) {
              log.error(colors.red(`[streamJob] Error: ${error.message}`));
              ws.send(
                JSON.stringify({
                  type: "streamJobRes",
                  reqId,
                  error: true,
                  result: { message: error.message, stack: error.stack },
                }),
              );
            }
            break;
          }

          case "applySqlMigration": {
            // Execute SQL migration against a datatable
            const { sql, datatable, fileName } = message;
            log.info(
              colors.blue(
                `[SQL Migration] Applying SQL from ${fileName} to datatable: ${datatable}`,
              ),
            );

            if (!datatable) {
              ws.send(
                JSON.stringify({
                  type: "sqlMigrationResult",
                  error: true,
                  message:
                    "No datatable configured. Set data.datatable in raw_app.yaml.",
                }),
              );
              break;
            }

            try {
              // Run SQL as a preview script against the datatable
              const uuid = await wmill.runScriptPreview({
                workspace: workspaceId,
                requestBody: {
                  language: "postgresql",
                  content: sql,
                  args: { database: `datatable://${datatable}` },
                },
              });

              log.info(
                colors.gray(`[SQL Migration] Job started: ${uuid}`),
              );

              // Wait for the result
              const result = await waitForJob(workspaceId, uuid);

              log.info(
                colors.green(`[SQL Migration] SQL applied successfully`),
              );
              ws.send(
                JSON.stringify({
                  type: "sqlMigrationResult",
                  error: false,
                  result,
                }),
              );

              // Delete the SQL file and process next in queue
              if (currentSqlFile) {
                await onSqlFileCompleted(currentSqlFile, true);
              }

              // Regenerate AGENTS.md and DATATABLES.md to reflect schema changes
              try {
                await regenerateAgentDocs(workspaceId, process.cwd(), true);
                log.info(
                  colors.gray(
                    `[SQL Migration] Refreshed AGENTS.md and DATATABLES.md`,
                  ),
                );
              } catch (regenError: any) {
                log.warn(
                  colors.yellow(
                    `[SQL Migration] Could not refresh docs: ${regenError.message}`,
                  ),
                );
              }
            } catch (error: any) {
              log.error(
                colors.red(`[SQL Migration] Error: ${error.message}`),
              );
              ws.send(
                JSON.stringify({
                  type: "sqlMigrationResult",
                  error: true,
                  message: error.message || String(error),
                }),
              );
              // Don't delete file on error, but clear current so user can retry
              currentSqlFile = null;
            }
            break;
          }

          case "skipSqlMigration": {
            // User chose to skip this SQL file
            const { fileName } = message;
            log.info(
              colors.yellow(`[SQL Migration] Skipped: ${fileName}`),
            );

            // Don't delete file, just move to next
            if (currentSqlFile) {
              await onSqlFileCompleted(currentSqlFile, false);
            }
            break;
          }

          default:
            log.warn(
              colors.yellow(`[WebSocket] Unknown message type: ${type}`),
            );
            respond(
              "error",
              { message: `Unknown message type: ${type}` },
              true,
            );
        }
      } catch (error: any) {
        log.error(
          colors.red(`[WebSocket] Failed to parse message: ${error.message}`),
        );
      }
    });

    ws.on("close", () => {
      log.info(colors.cyan("[WebSocket] Client disconnected"));
    });

    ws.on("error", (error: Error) => {
      log.error(colors.red(`[WebSocket] Error: ${error.message}`));
    });
  });

  // Watch sql_to_apply folder for SQL migration files
  let sqlWatcher: fs.FSWatcher | undefined;

  // Helper to scan for existing SQL files and add them to the queue
  async function scanExistingSqlFiles(): Promise<void> {
    if (!fs.existsSync(sqlToApplyPath)) {
      return;
    }

    try {
      const entries = fs.readdirSync(sqlToApplyPath);
      const sqlFiles = entries
        .filter((entry: string) => entry.endsWith(".sql"))
        .sort(); // Sort alphabetically to process in order

      if (sqlFiles.length === 0) {
        return;
      }

      log.info(
        colors.blue(
          `🔍 Found ${sqlFiles.length} SQL file(s) in sql_to_apply/`,
        ),
      );

      // Add each SQL file to the queue
      for (const sqlFile of sqlFiles) {
        const filePath = path.join(sqlToApplyPath, sqlFile);
        queueSqlFile(filePath);
      }

      // Start processing the queue
      await processNextSqlFile();
    } catch (error: any) {
      log.error(
        colors.red(`Error scanning sql_to_apply folder: ${error.message}`),
      );
    }
  }

  if (fs.existsSync(sqlToApplyPath)) {
    log.info(
      colors.blue(`🗃️  Watching sql_to_apply folder at: ${sqlToApplyPath}\n`),
    );
    sqlWatcher = fs.watch(sqlToApplyPath, { recursive: true });

    // Debounce timeout for SQL file changes
    const sqlDebounceTimeouts: Record<string, ReturnType<typeof setTimeout>> = {};
    const SQL_DEBOUNCE_MS = 300;

    // Handle SQL file changes via callback
    sqlWatcher.on("change", (_eventType, filename) => {
      if (!filename) return;
      const fileStr = typeof filename === "string" ? filename : filename.toString();
      const changedPath = path.join(sqlToApplyPath, fileStr);

      // Only handle .sql files
      if (!changedPath.endsWith(".sql")) {
        return;
      }

      const fileName = path.basename(changedPath);

      // Debounce per file
      if (sqlDebounceTimeouts[changedPath]) {
        clearTimeout(sqlDebounceTimeouts[changedPath]);
      }

      sqlDebounceTimeouts[changedPath] = setTimeout(async () => {
        delete sqlDebounceTimeouts[changedPath];

        log.info(colors.cyan(`📋 SQL file detected: ${fileName}`));

        // Add to queue and process
        queueSqlFile(changedPath);
        await processNextSqlFile();
      }, SQL_DEBOUNCE_MS);
    });

    sqlWatcher.on("error", (error: Error) => {
      log.error(
        colors.red(`Error watching sql_to_apply: ${error.message}`),
      );
    });

    // Scan for existing SQL files after a delay (to let WebSocket clients connect)
    setTimeout(() => {
      scanExistingSqlFiles();
    }, 2000);
  } else {
    log.info(
      colors.gray(
        "ℹ️  No sql_to_apply folder found (will not watch for SQL migrations)\n",
      ),
    );
  }

  server.listen(port, host, () => {
    const url = `http://${host}:${port}`;
    // The toolbar lives beside the app, not in front of it, so recording mode
    // is what the browser should land on.
    const openUrl = recordingEnabled ? `${url}${RECORDER_SHELL_PATH}` : url;
    log.info(colors.bold.green(`🚀 Dev server running at ${url}`));
    log.info(
      colors.cyan(`🔌 WebSocket server running at ws://${host}:${port}`),
    );
    log.info(colors.gray(`📦 Serving files from: ${process.cwd()}`));
    log.info(colors.gray(`🔄 Live reload enabled`));
    if (recordingEnabled) {
      log.info(
        colors.magenta(
          `🎬 Session recording at ${openUrl} : press Record in the toolbar. Recordings are saved to ${RECORDINGS_FOLDER}/`,
        ),
      );
    }
    log.info("");

    // Open browser if requested
    if (shouldOpen) {
      try {
        open
          .openApp(open.apps.browser, { arguments: [openUrl] })
          .catch((error: any) => {
            log.error(
              colors.yellow(
                `Failed to open browser automatically: ${error.message}`,
              ),
            );
          });
        log.info(colors.gray("Opened browser for you"));
      } catch (error: any) {
        log.error(colors.yellow(`Failed to open browser: ${error.message}`));
      }
    }
  });

  // Graceful shutdown
  process.on("SIGINT", async () => {
    log.info(colors.yellow("\n\n🛑 Shutting down..."));
    clients.forEach((client) => client.end());
    server.close();

    // Close runnables watcher if it exists
    if (runnablesWatcher) {
      runnablesWatcher.close();
    }

    // Close SQL watcher if it exists
    if (sqlWatcher) {
      sqlWatcher.close();
    }

    await ctx.dispose();
    process.exit(0);
  });
}

const command = new Command()
  .description(
    "Start a development server for building apps with live reload and hot module replacement",
  )
  .arguments("[app_folder:string]")
  .option(
    "--port <port:number>",
    "Port to run the dev server on (will find next available port if occupied)",
  )
  .option("--host <host:string>", "Host to bind the dev server to", {
    default: DEFAULT_HOST,
  })
  .option(
    "--entry <entry:string>",
    "Entry point file (default: index.ts for Svelte, index.tsx otherwise)",
  )
  .option("--no-open", "Don't automatically open the browser")
  .option(
    "--run-install-scripts",
    "Run the dependencies' lifecycle scripts when installing node_modules",
  )
  .option(
    "--recording",
    "Frame the app in a shell with a Record button, to capture a replayable session recording of the app under development",
  )
  .action(dev as any);

export default command;

/**
 * Generates wmill.d.ts with type definitions for runnables.
 * Loads runnables from separate YAML files in the backend folder (new format)
 * or falls back to raw_app.yaml (old format).
 * Merges in-memory inferred schemas with runnables.
 *
 * @param inlineSchemaOverrides - Inferred schemas for inline runnables (runnableId -> schema)
 * @param pathSchemaOverrides - Schemas fetched from the API for path-based runnables (runnableId -> schema)
 */
async function genRunnablesTs(
  inlineSchemaOverrides: Record<string, any> = {},
  pathSchemaOverrides: Record<string, any> = {},
) {
  log.info(colors.blue("🔄 Generating wmill.d.ts..."));

  const localPath = process.cwd();
  const backendPath = path.join(localPath, APP_BACKEND_FOLDER);

  // Load runnables from separate files (new format) or fall back to raw_app.yaml (old format)
  let runnables = await loadRunnablesFromBackend(backendPath, defaultTs);

  if (Object.keys(runnables).length === 0) {
    // Fall back to old format
    try {
      const rawApp = (await yamlParseFile(
        path.join(localPath, "raw_app.yaml"),
      )) as any;
      runnables = rawApp?.["runnables"] ?? {};
    } catch {
      runnables = {};
    }
  }

  try {
    const newWmillTs = buildWmillTs(
      runnables,
      inlineSchemaOverrides,
      pathSchemaOverrides,
    );
    writeFileSync(path.join(process.cwd(), "wmill.d.ts"), newWmillTs);
  } catch (error: any) {
    log.error(colors.red(`Failed to generate wmill.d.ts: ${error.message}`));
  }
}

/**
 * Merges inline + path schema overrides into the runnables map and renders the
 * wmill.d.ts source via shared-utils. Exported so unit tests can exercise the
 * exact pipeline without touching disk.
 */
export function buildWmillTs(
  runnables: Record<string, any>,
  inlineSchemaOverrides: Record<string, any> = {},
  pathSchemaOverrides: Record<string, any> = {},
): string {
  // Apply inline schema overrides (inferred locally from script content)
  for (const [runnableId, schema] of Object.entries(inlineSchemaOverrides)) {
    if (runnables[runnableId]?.inlineScript) {
      runnables[runnableId].inlineScript.schema = schema;
      runnables[runnableId].type = "inline";
    }
  }

  // Apply path-based runnable schemas (fetched from the API)
  for (const [runnableId, schema] of Object.entries(pathSchemaOverrides)) {
    const runnable = runnables[runnableId];
    if (runnable?.type === "path" && schema) {
      runnable.schema = schema;
    }
  }

  // Defensive: shared-utils' genWmillTs crashes on path runnables with an
  // undefined schema (it calls removeStaticFields(undefined, ...)). Stamp an
  // empty schema so the generated d.ts falls back cleanly to `args: {}`.
  for (const runnable of Object.values(runnables)) {
    if (runnable?.type === "path" && !runnable.schema) {
      runnable.schema = {};
    }
  }

  return windmillUtils.genWmillTs(runnables);
}

/**
 * The inputs of an agent runnable, after the agent's memory (see the frontend's
 * `agentRunnableSchema`): `previous_messages` when it keeps no memory. The conversation of one
 * that does is `backendAsync`'s `memoryId` option, not an input.
 */
function agentRunnableSchema(memory: any) {
  const managed =
    memory?.kind === "compaction" ||
    ((memory?.kind === "window" || memory?.kind === "auto") &&
      Boolean(memory.context_length));
  const legacy = memory?.kind === "manual";
  const history: Record<string, any> = {};
  if (!managed && !legacy) {
    history.previous_messages = {
      type: "array",
      description:
        "The history to answer from, as chat messages: this agent keeps no memory",
      items: { type: "object" },
    };
  }
  return {
    $schema: "https://json-schema.org/draft/2020-12/schema",
    type: "object",
    properties: {
      user_message: { type: "string", description: "The message to answer" },
      ...history,
      user_attachments: {
        type: "array",
        description: "Files the message carries, as object storage references",
        items: { type: "object", resourceType: "s3object" },
      },
    },
    required: ["user_message"],
    order: ["user_message", ...Object.keys(history), "user_attachments"],
  };
}

/**
 * Fetches schemas from the Windmill API for path-based runnables (script / flow).
 * Returns a map of runnableId -> schema. Path-based runnables don't store their
 * schema locally (the script or flow at the path is the source of truth), so we
 * fetch them once at dev start to type the args in wmill.d.ts.
 *
 * Failures (network, missing script) are logged but never thrown - the
 * corresponding runnable will fall back to `args: {}` in the generated types.
 *
 * Exported for testing.
 */
export async function fetchPathRunnableSchemas(
  workspaceId: string,
  runnables: Record<string, any>,
): Promise<Record<string, any>> {
  const schemas: Record<string, any> = {};
  for (const [runnableId, runnable] of Object.entries(runnables)) {
    if (runnable?.type !== "path" || !runnable.path) continue;
    if (runnable.schema) {
      // Already populated locally - keep it (e.g. fixture / offline mode)
      schemas[runnableId] = runnable.schema;
      continue;
    }
    try {
      if (runnable.runType === "script") {
        const script = await wmill.getScriptByPath({
          workspace: workspaceId,
          path: runnable.path,
        });
        if (script.schema) schemas[runnableId] = script.schema;
      } else if (runnable.runType === "agent") {
        const agent = await wmill.getResource({
          workspace: workspaceId,
          path: runnable.path,
        });
        schemas[runnableId] = agentRunnableSchema((agent.value as any)?.memory);
      } else if (runnable.runType === "flow") {
        const flow = await wmill.getFlowByPath({
          workspace: workspaceId,
          path: runnable.path,
        });
        const flowSchema = (flow as any)?.value?.schema ?? (flow as any)?.schema;
        if (flowSchema) schemas[runnableId] = flowSchema;
      }
      // hubscript schemas are not fetched (no scoped API); falls back to {}
    } catch (err: any) {
      log.warn(
        colors.yellow(
          `Failed to fetch schema for ${runnable.runType} ${runnable.path}: ${err.message}`,
        ),
      );
    }
  }
  return schemas;
}

/**
 * Convert runnables from file format to API format.
 * File format uses type: "script"|"hubscript"|"flow" for path-based runnables.
 * API format uses type: "path" with runType: "script"|"hubscript"|"flow".
 */
function convertRunnablesToApiFormat(runnables: Record<string, any>): void {
  for (const [runnableId, runnable] of Object.entries(runnables)) {
    if (
      runnable?.type === "script" ||
      runnable?.type === "hubscript" ||
      runnable?.type === "flow" ||
      runnable?.type === "agent"
    ) {
      // Convert from file format to API format
      // { type: "script" } -> { type: "path", runType: "script" }
      const originalType = runnable.type;
      runnable.runType = originalType;
      runnable.type = "path";
      log.debug(
        `Converted runnable '${runnableId}' from type='${originalType}' to type='path', runType='${originalType}'`,
      );
    }
  }
}

async function loadRunnables(): Promise<Record<string, Runnable>> {
  try {
    const localPath = process.cwd();
    const backendPath = path.join(localPath, APP_BACKEND_FOLDER);

    // Load runnables from separate files (new format) or fall back to raw_app.yaml (old format)
    let runnables = await loadRunnablesFromBackend(backendPath, defaultTs);

    if (Object.keys(runnables).length === 0) {
      // Fall back to old format
      const rawApp = (await yamlParseFile(
        path.join(localPath, "raw_app.yaml"),
      )) as any;
      runnables = rawApp?.runnables ?? {};
    }

    // Always convert path-based runnables from file format to API format
    // This handles both backend folder runnables and raw_app.yaml runnables
    convertRunnablesToApiFormat(runnables);

    replaceInlineScripts(runnables, backendPath + SEP, true);
    repopulateFields(runnables);

    return runnables;
  } catch (error: any) {
    log.error(colors.red(`Failed to load runnables: ${error.message}`));
    return {};
  }
}

function moduleExtension(language: string | undefined): string | undefined {
  if (language === "bun" || language === "bunnative") return "ts";
  if (language === "python3") return "py";
  return undefined;
}

/** Ids of the sibling runnables `content` imports as `./<id>` (TS) or `.<id>` (Python). */
function siblingImports(content: string, ext: string): string[] {
  const pattern = ext === "ts"
    ? /(?:from|import)\s*['"]\.\/([^'"/]+?)(?:\.ts)?['"]/g
    : /^\s*from\s+\.([A-Za-z_]\w*)\s+import\b/gm;
  return Array.from(content.matchAll(pattern), (m) => m[1]);
}

/**
 * The app's other inline runnables that `runnableId` imports, directly or through one
 * another, as the modules its preview ships with so those imports resolve to the local
 * files. Deploy stores the same set on the runnable.
 */
function previewModules(
  runnables: Record<string, Runnable>,
  runnableId: string,
): Record<string, { content: string; language: string }> | undefined {
  const inlineScriptOf = (r: Runnable | undefined) =>
    r && "inlineScript" in r ? r.inlineScript : undefined;
  const own = inlineScriptOf(runnables[runnableId]);
  const ext = moduleExtension(own?.language);
  if (!own || !ext) return undefined;
  const modules: Record<string, { content: string; language: string }> = {};
  const queue = siblingImports(own.content, ext);
  while (queue.length > 0) {
    const id = queue.pop()!;
    const key = `${id}.${ext}`;
    const inlineScript = inlineScriptOf(runnables[id]);
    // `main.ts` is the Bun entrypoint's own file, so no module may take that name. The
    // runnable itself is kept when a cycle reaches it: the entrypoint is not under its id.
    if (key in modules || key === "main.ts") continue;
    if (!inlineScript || moduleExtension(inlineScript.language) !== ext) {
      continue;
    }
    modules[key] = {
      content: inlineScript.content,
      language: inlineScript.language,
    };
    queue.push(...siblingImports(inlineScript.content, ext));
  }
  return Object.keys(modules).length > 0 ? modules : undefined;
}

async function executeRunnable(
  runnable: Runnable,
  workspace: string,
  appPath: string,
  runnableId: string,
  args: any,
  tempScriptRefs?: Record<string, string>,
  modules?: Record<string, { content: string; language: string }>,
  memoryId?: string,
): Promise<string> {
  const requestBody: any = {
    component: runnableId,
    args: args ?? {},
    ...(memoryId ? { run_query_params: { memory_id: memoryId } } : {}),
    force_viewer_static_fields: {},
    force_viewer_one_of_fields: {},
    force_viewer_allow_user_resources: [],
  };

  // Handle fields (static, ctx, user)
  if (runnable.fields) {
    for (const [key, field] of Object.entries(runnable.fields)) {
      if (field?.type === "static") {
        requestBody.force_viewer_static_fields[key] = field.value;
      } else if (field?.type === "ctx" && field?.ctx) {
        // Convert ctx fields to $ctx:property format for backend resolution
        requestBody.args[key] = `$ctx:${field.ctx}`;
      }
      if (field?.type === "user" && field?.allowUserResources) {
        requestBody.force_viewer_allow_user_resources.push(key);
      }
    }
  }

  if (
    (runnable.type === "inline" || runnable.type === "runnableByName") &&
    runnable.inlineScript
  ) {
    const inlineScript = runnable.inlineScript;
    if (inlineScript.id !== undefined) {
      requestBody.id = inlineScript.id;
    }
    // A lock is not regenerated when only an imported runnable is edited, so with
    // modules the preview resolves dependencies afresh.
    const previewMods = inlineScript.id === undefined ? modules : undefined;
    requestBody.raw_code = {
      content: inlineScript.id === undefined ? inlineScript.content : "",
      language: inlineScript.language ?? "",
      path: `${appPath}/${runnableId}`,
      lock: inlineScript.id === undefined && !previewMods
        ? inlineScript.lock
        : undefined,
      cache_ttl: inlineScript.cache_ttl,
      ...(previewMods ? { modules: previewMods } : {}),
    };
    if (inlineScript.id === undefined && tempScriptRefs) {
      requestBody.temp_script_refs = tempScriptRefs;
    }
  } else if (
    (runnable.type === "path" || runnable.type === "runnableByPath") &&
    runnable.runType &&
    runnable.path
  ) {
    // Path-based runnables have type: "path" (or legacy "runnableByPath") and runType: "script"|"hubscript"|"flow"
    const prefix = runnable.runType;
    requestBody.path = prefix !== "hubscript"
      ? `${prefix}/${runnable.path}`
      : `script/${runnable.path}`;
    // The preview runs the version in the request, not the policy's: send the lock so the dev
    // server runs the version the deployed app runs.
    if (runnable.runType === "script" && runnable.hash) {
      requestBody.hash = runnable.hash;
    }
  } else {
    // Neither inline script nor valid path-based runnable
    const debugInfo =
      `type=${(runnable as any).type}, runType=${(runnable as any).runType}, ` +
      `path=${(runnable as any).path}, hasInlineScript=${!!(runnable as any)
        .inlineScript}`;
    log.error(
      colors.red(
        `[executeRunnable] Invalid runnable configuration for '${runnableId}': ${debugInfo}`,
      ),
    );
    throw new Error(
      `Invalid runnable '${runnableId}': ${debugInfo}. ` +
        `Must have either inlineScript (for inline type) or type="path" with runType and path fields`,
    );
  }

  const uuid = await wmill.executeComponent({
    workspace,
    path: appPath,
    requestBody,
  });

  return uuid;
}

const ITERATIONS_BEFORE_SLOW_REFRESH = 10;
const ITERATIONS_BEFORE_SUPER_SLOW_REFRESH = 100;
const QUEUE_LOG_INTERVAL_MS = 5000;

async function waitForJob(workspace: string, jobId: string): Promise<any> {
  if (!jobId) {
    throw new Error("Job ID is required");
  }

  let syncIteration = 0;
  let lastQueueLogAt = Date.now();

  return new Promise((resolve, reject) => {
    async function checkJob() {
      try {
        const maybeJob = await wmill.getCompletedJobResultMaybe({
          workspace,
          id: jobId,
          getStarted: false,
        });

        if (maybeJob.completed) {
          if (
            !maybeJob.success &&
            typeof maybeJob.result === "object" &&
            maybeJob.result !== null &&
            "error" in maybeJob.result
          ) {
            reject((maybeJob.result as any).error);
          } else {
            resolve(maybeJob.result);
          }
          return;
        }
      } catch (err: any) {
        log.error(colors.red(`Error checking job ${jobId}: ${err.message}`));
      }

      if (Date.now() - lastQueueLogAt >= QUEUE_LOG_INTERVAL_MS) {
        lastQueueLogAt = Date.now();
        await logQueueStatus(workspace, jobId);
      }

      syncIteration++;

      let nextIteration = 50;
      if (syncIteration > ITERATIONS_BEFORE_SUPER_SLOW_REFRESH) {
        nextIteration = 2000;
      } else if (syncIteration > ITERATIONS_BEFORE_SLOW_REFRESH) {
        nextIteration = 500;
      }

      setTimeout(checkJob, nextIteration);
    }

    checkJob();
  });
}

async function getJobStatus(workspace: string, jobId: string): Promise<any> {
  return await wmill.getJob({
    workspace,
    id: jobId,
  });
}

async function streamJobWithSSE(
  workspace: string,
  jobId: string,
  reqId: string,
  ws: WebSocket,
  baseUrl: string,
  token: string,
  streamOffset?: number,
): Promise<void> {
  const sseUrl =
    `${baseUrl}api/w/${workspace}/jobs_u/getupdate_sse/${jobId}?fast=true` +
    (streamOffset !== undefined ? `&stream_offset=${streamOffset}` : "");

  const extraHeaders = getHeaders();
  const response = await fetch(sseUrl, {
    headers: {
      Accept: "text/event-stream",
      Authorization: `Bearer ${token}`,
      ...extraHeaders,
    },
  });

  await detectAuthGatewayChallenge(response, sseUrl);

  if (!response.ok) {
    throw new Error(
      `SSE request failed: ${response.status} ${response.statusText}`,
    );
  }

  const reader = response.body?.getReader();
  if (!reader) {
    throw new Error("No response body for SSE stream");
  }

  const decoder = new TextDecoder();
  let buffer = "";
  let lastOffset = streamOffset;

  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;

      buffer += decoder.decode(value, { stream: true });
      const lines = buffer.split("\n");
      buffer = lines.pop() || "";

      for (const line of lines) {
        if (line.startsWith("data: ")) {
          const data = line.slice(6);
          try {
            const update = JSON.parse(data);
            const type = update.type;

            if (type === "ping" || type === "timeout") {
              if (type === "timeout") {
                // The server ends every stream after a while; the job goes on, so it is resumed.
                reader.cancel();
                return streamJobWithSSE(
                  workspace,
                  jobId,
                  reqId,
                  ws,
                  baseUrl,
                  token,
                  lastOffset,
                );
              }
              continue;
            }

            if (type === "error") {
              ws.send(
                JSON.stringify({
                  type: "streamJobRes",
                  reqId,
                  error: true,
                  result: { message: update.error || "SSE error" },
                }),
              );
              reader.cancel();
              return;
            }

            if (type === "not_found") {
              ws.send(
                JSON.stringify({
                  type: "streamJobRes",
                  reqId,
                  error: true,
                  result: { message: "Job not found" },
                }),
              );
              reader.cancel();
              return;
            }

            if (update.stream_offset !== undefined) {
              lastOffset = update.stream_offset;
            }
            // Send stream update if there's new stream data
            if (update.new_result_stream !== undefined) {
              ws.send(
                JSON.stringify({
                  type: "streamJobUpdate",
                  reqId,
                  new_result_stream: update.new_result_stream,
                  stream_offset: update.stream_offset,
                }),
              );
            }

            // Check if job is completed
            if (update.completed) {
              ws.send(
                JSON.stringify({
                  type: "streamJobRes",
                  reqId,
                  error: false,
                  result: update.only_result,
                }),
              );
              reader.cancel();
              return;
            }
          } catch (parseErr) {
            log.warn(`Failed to parse SSE data: ${parseErr}`);
          }
        }
      }
    }
  } finally {
    reader.releaseLock();
  }
}
