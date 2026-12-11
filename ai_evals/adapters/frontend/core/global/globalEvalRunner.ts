import type { ChatCompletionMessageParam } from "openai/resources/chat/completions.mjs";
import type { AIProvider, OperatorSettings } from "$lib/gen/types.gen";
import {
  globalToolsFor,
  prepareGlobalUserMessage,
} from "../../../../../frontend/src/lib/components/copilot/chat/global/core";
import { createCodeSelection } from "../../../../../frontend/src/lib/components/copilot/chat/context";
import { assembleGlobalSystemMessage } from "../../../../../frontend/src/lib/components/copilot/chat/global/globalAssembly";
import {
  canBuild,
  USE_MODE_ACCESS,
} from "../../../../../frontend/src/lib/components/copilot/chat/sessionCapabilities";
import {
  FULL_CAPABILITIES,
  legacyOperatorCapabilities,
} from "../../../../../frontend/src/lib/roleCapabilities";
import {
  clearGlobalDrafts,
  getGlobalDraft,
  listGlobalDrafts,
} from "../../../../../frontend/src/lib/components/copilot/chat/global/userDraftAdapter";
import { capabilitiesForRole } from "../../../../../frontend/src/lib/components/copilot/chat/global/sessionAccess";
import { filterSessionTools } from "../../../../../frontend/src/lib/components/copilot/chat/global/sessionToolset";
import { usersWorkspaceStore } from "../../../../../frontend/src/lib/stores";
import { resolveResourceTypeSync } from "../../../../../frontend/src/lib/components/copilot/chat/script/core";
import { appendPlanModeInstructions } from "../../../../../frontend/src/lib/components/copilot/chat/planMode";
import type {
  Tool as ProductionTool,
  ToolCallbacks,
} from "../../../../../frontend/src/lib/components/copilot/chat/shared";
import {
  saveSecretRequest,
  secretFieldsOf,
} from "../../../../../frontend/src/lib/components/copilot/chat/secretRequest";
import { createEvalPlanTools } from "./planModeTools";
import { createEvalPipelineEditors } from "./evalPipelineEditors";
import { pipelineTools } from "../../../../../frontend/src/lib/components/copilot/chat/pipeline/core";
import { UserDraft } from "../../../../../frontend/src/lib/userDraft.svelte";
import { DraftService } from "$lib/gen";
import {
  createEvalArtifactHelpers,
  type SeededArtifact,
} from "./evalArtifactStore";
import {
  createEvalPreviewPanel,
  type EvalPreviewPanel,
  type EvalPreviewTabFixture,
} from "./evalPreviewTabs";
import type {
  EvalCaseCodeSelection,
  EvalCaseProfile,
  EvalSecretRequestAnswer,
  ModeRunContext,
  PipelineRunSpec,
} from "../../../../core/types";
import type { GlobalDraftState } from "../../../../core/validators";
import type { WindmillBackendSettings } from "../../../../core/windmillBackendSettings";
import {
  registerBenchmarkAiModels,
  unregisterBenchmarkWorkspaceRunnables,
  type BenchmarkWorkspaceRunnables,
} from "../../mockBackend";
import { createRealWorkspace } from "./realWorkspace";
import { runEval } from "../shared";
import type { TokenUsage, ToolCallDetail } from "../shared/types";

const MUTATING_GLOBAL_TOOLS = new Set([
  "deploy_workspace_item",
  "delete_workspace_item",
]);
const DISABLE_ACTIVE_EDITOR_CONTEXT_ENV =
  "WMILL_AI_EVAL_DISABLE_ACTIVE_EDITOR_CONTEXT";
// A/B gate for the search_app read tool: set to "1" to run the baseline arm
// (toolset without search_app) so its token cost can be compared against the arm
// that offers it.
const DISABLE_SEARCH_APP_ENV = "WMILL_AI_EVAL_DISABLE_SEARCH_APP";

const LIVE_EDITOR_ITEM_KINDS = {
  script: "script",
  flow: "flow",
  app: "raw_app",
} as const;

export interface GlobalLiveEditorDraftFixture {
  type: keyof typeof LIVE_EDITOR_ITEM_KINDS;
  storagePath?: string;
  effectivePath?: string;
  value?: unknown;
}

// Identity the global system prompt builds paths from. Production reads
// `userStore` (whoami) to fill `u/{username}/...`; the eval harness never logs
// in, so without this the prompt sees an empty username (`u//...`) and no
// path-selection case is meaningful. Seeded per-case via the initial fixture and
// passed straight to `prepareGlobalSystemMessage` (no global-store mutation).
export interface GlobalUserFixture {
  username: string;
  is_admin?: boolean;
  /** Folders the user can write to (the writable set whoami returns). */
  folders?: string[];
  /** Folders the user can read; read-only folders = folders_read \ folders. */
  folders_read?: string[];
}

/**
 * Flatten every assistant turn's text. Tool calls are excluded — only what the
 * user would actually read counts as having been said to them.
 */
function assistantTextOf(messages: ChatCompletionMessageParam[]): string {
  const parts: string[] = [];
  for (const message of messages) {
    if (message.role !== "assistant") continue;
    const content = message.content;
    if (typeof content === "string") {
      parts.push(content);
    } else if (Array.isArray(content)) {
      for (const part of content) {
        if (part && typeof part === "object" && "text" in part) {
          parts.push(String((part as { text?: unknown }).text ?? ""));
        }
      }
    }
  }
  return parts.join("\n");
}

export interface GlobalEvalResult {
  success: boolean;
  state: GlobalDraftState;
  error?: string;
  assistantMessageCount: number;
  /** Everything the assistant said to the user, for `assistantExpect` checks. */
  assistantText: string;
  toolCallCount: number;
  toolsUsed: string[];
  toolCallDetails: ToolCallDetail[];
  tokenUsage: TokenUsage;
  finalContextTokens: number | null;
}

export interface GlobalEvalOptions {
  workspaceFixtures?: BenchmarkWorkspaceRunnables;
  liveEditorDrafts?: GlobalLiveEditorDraftFixture[];
  user?: GlobalUserFixture;
  // Emulate a session chat (preview tools + session prompt); default false = standalone baseline.
  sessionChat?: boolean;
  // Start in plan mode: the gate refuses every tool without `planModeSafe`, and the two plan
  // tools are offered. Needs sessionChat, which is what plan mode is gated on in production.
  planMode?: boolean;
  codeSelections?: EvalCaseCodeSelection[];
  // The user's rights, resolved as a session resolves them; unset keeps full access.
  profile?: EvalCaseProfile;
  // Run the pipeline the chat drafted once it is over (`validate.pipelineRun`).
  pipelineRun?: PipelineRunSpec;
  model?: string;
  maxIterations?: number;
  userAnswers?: string[];
  secretRequests?: EvalSecretRequestAnswer[];
  provider?: AIProvider;
  backend: WindmillBackendSettings;
  // Artifacts the session already holds when the run starts.
  artifacts?: SeededArtifact[];
  /** Tabs already open in the side panel, including any artifact version the reader pinned. */
  previewTabs?: EvalPreviewTabFixture[];
  runContext?: ModeRunContext;
}

/** The user's side of the secret card: an answer saves through the card's own save, with a
 * placeholder for each secret, or dismisses it; a card past the last answer is dismissed. */
function scriptedSecretCard(
  answers: EvalSecretRequestAnswer[],
): NonNullable<ToolCallbacks["requestSecret"]> {
  const pending = [...answers];
  return async (_toolId, request) => {
    const answer = pending.shift();
    if (!answer || answer.action === "dismiss") return undefined;
    const outcome = await saveSecretRequest(
      request,
      {
        path: request.path,
        replace: request.replace ?? false,
        secrets: Object.fromEntries(
          secretFieldsOf(request).map((f) => [
            f.field,
            `eval-secret-${f.field || "value"}`,
          ]),
        ),
        fields: request.resource && {
          ...request.resource.value,
          ...answer.fields,
        },
      },
      new Set(),
    );
    return answer.check ? { ...outcome, check: answer.check } : outcome;
  };
}

export async function runGlobalEval(
  userPrompt: string,
  apiKey: string,
  options: GlobalEvalOptions,
): Promise<GlobalEvalResult> {
  const realWorkspace = await createRealWorkspace({
    settings: options.backend,
    caseId: options.runContext?.caseId ?? "global",
    attempt: options.runContext?.attempt ?? 1,
    fixtures: options.workspaceFixtures ?? {},
    user: options.user,
    profile: options.profile,
  });
  const workspaceRoot = realWorkspace.id;

  clearGlobalDrafts(workspaceRoot);
  registerBenchmarkAiModels(
    workspaceRoot,
    options.workspaceFixtures?.aiProviders ?? [],
  );
  // The eval workspace has no deploy rules, so they always pass.
  const roleAccess =
    options.profile &&
    capabilitiesForRole({
      isAdmin: false,
      deployRulesPass: true,
      capabilities: options.profile.operator
        ? legacyOperatorCapabilities(
            options.profile.operatorSettings as OperatorSettings,
          )
        : FULL_CAPABILITIES,
      hub: options.profile.hub,
    });
  // A session whose role builds nothing is held in Use, as the chat manager holds it: the
  // read-only toolset, and the session section that names the role as the reason.
  const heldInUse =
    !!options.sessionChat && !!roleAccess && !canBuild(roleAccess);
  const access = heldInUse ? USE_MODE_ACCESS : roleAccess;
  seedOperatorSettings(workspaceRoot, options.profile);
  // Declared out here only so `finally` can reach it; a malformed fixture throws while
  // building it, and everything seeded above still has to be torn down.
  let panel: EvalPreviewPanel | undefined;

  try {
    await seedLiveEditorDrafts(workspaceRoot, options.liveEditorDrafts ?? []);
    const evalArtifacts = createEvalArtifactHelpers(options.artifacts);
    // Only a session chat has a side panel, so only it gets one here. Seeded tabs would
    // otherwise vanish without a word, and the case would measure an empty panel.
    if (!options.sessionChat && options.previewTabs?.length) {
      throw new Error(
        "This fixture seeds previewTabs, which only a session chat has — set runtime.sessionChat: true on the case.",
      );
    }
    // Production resolves a profile for session chats only; elsewhere every tool ships.
    if (!options.sessionChat && roleAccess) {
      throw new Error(
        "This case sets runtime.profile, which only a session chat applies — set runtime.sessionChat: true on the case.",
      );
    }
    const pipelineEditors = options.sessionChat
      ? createEvalPipelineEditors(workspaceRoot)
      : undefined;
    if (options.sessionChat) {
      panel = createEvalPreviewPanel({
        sessionId: evalArtifacts.sessionId,
        tabs: options.previewTabs ?? [],
        artifactIds: evalArtifacts.seededIds,
        openPipeline: pipelineEditors!.open,
      });
    }
    const model = options.model ?? "claude-haiku-4-5-20251001";
    const injectActiveEditorContext =
      process.env[DISABLE_ACTIVE_EDITOR_CONTEXT_ENV] !== "1";
    const planMode = options.planMode
      ? createEvalPlanTools({
          create: evalArtifacts.helpers.artifacts.create,
          sessionId: evalArtifacts.helpers.sessionId,
          chatId: evalArtifacts.helpers.getChatId(),
        })
      : undefined;
    // Pass the seeded identity straight to the prompt builder rather than mutating
    // the process-global `userStore`, so concurrent cases never race on it.
    // Production adds the pipeline section and tools once a pipeline editor is open.
    const assembleSystemMessage = () =>
      assembleGlobalSystemMessage(undefined, {
        user: options.user,
        previewTools: options.sessionChat ?? false,
        access,
        ...(heldInUse && {
          sessionContext: { workspaceId: workspaceRoot, useMode: "role" as const },
        }),
        pipelineFolders: pipelineEditors?.folders(),
      });
    const baseSystemMessage = assembleSystemMessage();
    const codeSelections = (options.codeSelections ?? []).map(({ source, ...selection }) =>
      createCodeSelection(source, selection),
    );
    const helpers = {
      ...evalArtifacts.helpers,
      // A standalone chat has no session: the tools that behave differently in one (a pipeline
      // node is built into the pipeline draft there, not written as a script) read this.
      sessionId: options.sessionChat ? evalArtifacts.helpers.sessionId : undefined,
      access,
      ...(panel && { openArtifact: panel.openArtifact }),
      ...pipelineEditors?.toolHelpers,
    };
    const pipelineToolNames = new Set(pipelineTools.map((t) => t.def.function.name));
    const rawResult = await runEval({
      userPrompt,
      systemMessage: baseSystemMessage,
      // Re-derived per request, as production's getter is: the instructions have to leave
      // the prompt when the plan is approved, or the model is still told it may not build
      // while the gate has already opened.
      getSystemMessage:
        planMode || pipelineEditors
          ? () => {
              const message = assembleSystemMessage();
              return planMode?.isPlanModeActive()
                ? appendPlanModeInstructions(message, 0)
                : message;
            }
          : undefined,
      isPlanModeActive: planMode?.isPlanModeActive,
      requestSecret:
        options.secretRequests && scriptedSecretCard(options.secretRequests),
      isToolAvailable: (name) =>
        (!pipelineToolNames.has(name) || (pipelineEditors?.folders().length ?? 0) > 0) &&
        (planMode?.isToolAvailable?.(name) ?? true),
      userMessage: prepareGlobalUserMessage(userPrompt, codeSelections, {
        ...(injectActiveEditorContext ? { workspace: workspaceRoot } : {}),
        activePreview: panel?.activePreview(),
        resourceTypeSync: await resolveResourceTypeSync(workspaceRoot, []),
      }),
      tools: [
        ...filterSessionTools(
          getGlobalEvalTools(options.sessionChat ?? false),
          access,
        ),
        ...(pipelineEditors
          ? filterSessionTools(pipelineTools as ProductionTool<{}>[], access)
          : []),
        ...(planMode?.tools ?? []),
      ],
      helpers,
      apiKey,
      getOutput: async () => {
        const state = await collectGlobalDraftState(workspaceRoot);
        return {
          drafts: [...state.drafts, ...(pipelineEditors?.drafts() ?? [])],
          artifacts: evalArtifacts.snapshot(),
        };
      },
      onAssistantMessageStart: options.runContext?.onAssistantMessageStart,
      onAssistantToken: options.runContext?.onAssistantChunk,
      onAssistantMessageEnd: options.runContext?.onAssistantMessageEnd,
      onToolCall: options.runContext?.onToolCall,
      options: {
        maxIterations: options.maxIterations,
        userAnswers: options.userAnswers,
        model,
        workspace: workspaceRoot,
        provider: options.provider,
        backend: realWorkspace.backend,
        caseId: options.runContext?.caseId,
        attempt: options.runContext?.attempt,
      },
    });

    const state: GlobalDraftState = options.pipelineRun
      ? {
          ...rawResult.output,
          pipelineRun: await realWorkspace.runPipeline(
            options.pipelineRun,
            rawResult.output.drafts,
          ),
        }
      : rawResult.output;
    if (state.pipelineRun?.skipped) {
      console.warn(`[ai_evals] pipeline run skipped: ${state.pipelineRun.skipped}`);
    }

    return {
      state,
      success: rawResult.success,
      error: rawResult.error,
      assistantMessageCount: rawResult.iterations,
      assistantText: assistantTextOf(rawResult.messages),
      toolCallCount: rawResult.toolCallsCount,
      toolsUsed: rawResult.toolsCalled,
      toolCallDetails: rawResult.toolCallDetails,
      tokenUsage: rawResult.tokenUsage,
      finalContextTokens: rawResult.finalContextTokens,
    };
  } finally {
    panel?.dispose();
    clearGlobalDrafts(workspaceRoot);
    clearLiveEditorDrafts(workspaceRoot, options.liveEditorDrafts ?? []);
    seedOperatorSettings(workspaceRoot, undefined);
    unregisterBenchmarkWorkspaceRunnables(workspaceRoot);
    await realWorkspace.dispose();
  }
}

// Build the harness output from the DB-backed drafts. `listGlobalDrafts` returns
// metadata-only rows for backend drafts (the model's `write_script` etc. persist
// straight to the backend with no in-tab editor cell), so re-read each such row
// with `getGlobalDraft` to attach the full value the validators assert on. A row
// that already carries a value (the production in-tab cell overlay) is kept as-is.
async function collectGlobalDraftState(
  workspace: string,
): Promise<GlobalDraftState> {
  const items = await listGlobalDrafts(workspace);
  const drafts = await Promise.all(
    items.map(async (item) => {
      if (item.value !== undefined) {
        return item;
      }
      const full = await getGlobalDraft(
        workspace,
        item.type,
        item.path,
        item.triggerKind,
      );
      return full ?? item;
    }),
  );
  return { drafts: drafts as GlobalDraftState["drafts"] };
}

async function seedLiveEditorDrafts(
  workspace: string,
  fixtures: GlobalLiveEditorDraftFixture[],
): Promise<void> {
  for (const fixture of fixtures) {
    const itemKind = LIVE_EDITOR_ITEM_KINDS[fixture.type];
    const storagePath = fixture.storagePath ?? fixture.effectivePath ?? "";
    if (fixture.value !== undefined) {
      // Seed as a backend draft row, not an in-tab cell: a cell would shadow the
      // model's DB-backed edit when the output is read back via listGlobalDrafts.
      await DraftService.updateDraft({
        workspace,
        kind: itemKind,
        path: storagePath,
        requestBody: { value: fixture.value, force: true },
      });
    }
    UserDraft.setLiveEditorDraft({
      workspace,
      itemKind,
      storagePath,
      effectivePath: fixture.effectivePath ?? fixture.storagePath,
    });
  }
}

function clearLiveEditorDrafts(
  workspace: string,
  fixtures: GlobalLiveEditorDraftFixture[],
): void {
  for (const fixture of fixtures) {
    const itemKind = LIVE_EDITOR_ITEM_KINDS[fixture.type];
    const storagePath = fixture.storagePath ?? fixture.effectivePath ?? "";
    UserDraft.clearLiveEditorDraft(itemKind, { workspace, storagePath });
  }
}

// The app tools read the builder right from the workspace list, not from the profile: init_app
// for the starter it seeds, and every app draft save for the policy a builder's app is conformed
// to. Keyed by the case's own workspace, so concurrent cases do not see each other's rights.
function seedOperatorSettings(
  workspace: string,
  profile: EvalCaseProfile | undefined,
): void {
  const operatorSettings = profile?.operator && profile.operatorSettings;
  usersWorkspaceStore.update((list) => {
    const workspaces = (list?.workspaces ?? []).filter(
      (w) => w.id !== workspace,
    );
    if (operatorSettings) {
      workspaces.push({
        id: workspace,
        name: workspace,
        username: "",
        color: "",
        operator_settings: operatorSettings as OperatorSettings,
        role: "operator",
        capabilities: legacyOperatorCapabilities(
          operatorSettings as OperatorSettings,
        ),
        is_dev_workspace: false,
        disabled: false,
      });
    }
    // Back to unloaded once empty: code that tells "not loaded" from "no membership" must
    // see what it sees with no profile at all.
    return workspaces.length ? { email: "", workspaces } : undefined;
  });
}

// Gate session-preview tools on sessionChat, as production's globalToolsFor does.
function getGlobalEvalTools(sessionChat: boolean): ProductionTool<{}>[] {
  const disableSearchApp = process.env[DISABLE_SEARCH_APP_ENV] === "1";
  return (
    globalToolsFor({ sessionPreview: sessionChat }) as ProductionTool<{}>[]
  )
    .filter(
      (tool) => !(disableSearchApp && tool.def.function.name === "search_app"),
    )
    .map((tool) => {
      if (!MUTATING_GLOBAL_TOOLS.has(tool.def.function.name)) {
        return tool;
      }

      return {
        ...tool,
        requiresConfirmation: false,
        validateBeforeConfirmation: undefined,
        fn: async () =>
          JSON.stringify(
            {
              success: false,
              error:
                "This mutating workspace tool is disabled during ai_evals global mode.",
            },
            null,
            2,
          ),
      };
    });
}
