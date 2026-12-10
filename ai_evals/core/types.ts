export const EVAL_MODES = ["cli", "flow", "script", "app", "global"] as const;

export type EvalMode = (typeof EVAL_MODES)[number];

export interface EvalCaseRuntimeBackendPreview {
  args?: Record<string, unknown>;
  timeoutSeconds?: number;
}

export type EvalCaseRuntimeAppAdditionalContext =
  | {
      type: "frontend";
      path: string;
    }
  | {
      type: "backend";
      key: string;
    }
  | {
      type: "datatable";
      datatableName: string;
      schema: string;
      table: string;
    };

export interface EvalCaseRuntimeAppContextSpec {
  additional?: EvalCaseRuntimeAppAdditionalContext[];
}

export interface EvalCaseRuntimeSpec {
  maxTurns?: number;
  // Global mode: scripted answers to askUserQuestion, one per question in order; a question
  // past the last one is dismissed, so `[]` dismisses them all. Unset, the question tool
  // reports that it cannot ask.
  userAnswers?: string[];
  // Global mode: the user's side of each request_secret card, in the order the cards open; a
  // card past the last one is dismissed. Unset, the tool reports that it cannot show the card.
  secretRequests?: EvalSecretRequestAnswer[];
  backendPreview?: EvalCaseRuntimeBackendPreview;
  appContext?: EvalCaseRuntimeAppContextSpec;
  // Global mode: code the user selected in an editor and attached to the prompt.
  codeSelections?: EvalCaseCodeSelection[];
  // Global mode: run as a session chat (preview tools + session prompt) vs the standalone chat.
  sessionChat?: boolean;
  // Global session chats: start the case in plan mode, so the workspace-changing tools are
  // refused until the model hands over a plan with exit_plan_mode.
  planMode?: boolean;
  // Global session chats: the user's rights in the workspace, as production resolves them for
  // a session from a non-admin role. Unset means full access. A role that builds nothing holds
  // the session in Use, with the read-only toolset and the session section that says why.
  profile?: EvalCaseProfile;
}

/** What the user does on a request_secret card. `save` goes through the card's own save, so
 * the secret variables and the resource land in the workspace as production writes them, with
 * placeholder secret values. */
export interface EvalSecretRequestAnswer {
  action: "save" | "dismiss";
  /** Non-secret fields the user fills or corrects on the card, over what the model prepared. */
  fields?: Record<string, unknown>;
  /** The saved resource's connection test as the card reports it; unset for a type with none. */
  check?: { ok: true } | { ok: false; error: string };
}

export interface EvalCaseCodeSelection {
  source: { kind: "script" | "flow" | "raw_app" | "agent"; path: string; part?: string };
  lang: "bun" | "python3" | "bash" | "postgresql";
  startLine: number;
  endLine: number;
  content: string;
}

export interface EvalCaseProfile {
  operator: boolean;
  operatorSettings?: {
    builder_flows?: boolean;
    builder_apps?: boolean;
    manage_schedules?: boolean;
    manage_triggers?: boolean;
  };
  /** The operator role's Hub setting: `"all"` or `{ <integration>: "none" | "read" | "write" }`. */
  hub?: "all" | Record<string, "none" | "read" | "write">;
}

export interface FlowValidationSpec {
  schemaRequiredPaths?: string[];
  schemaAnyOf?: Array<{
    requiredPaths: string[];
  }>;
  exactTopLevelStepIds?: string[];
  topLevelStepIds?: string[];
  topLevelStepOrder?: string[];
  topLevelStepTypeCountsAtLeast?: Array<{
    type: string;
    count: number;
  }>;
  topLevelStepTypes?: Array<{
    id: string;
    type: string | string[];
  }>;
  moduleRules?: Array<{
    id: string;
    hasStopAfterIf?: boolean;
    hasStopAfterAllItersIf?: boolean;
    immediateChildStepIds?: string[];
    exactImmediateChildStepIds?: string[];
    immediateChildStepTypes?: Array<{
      id: string;
      type: string;
    }>;
    requiredInputTransforms?: Array<{
      type?: string;
      expr?: string;
      exprAnyOf?: string[];
      value?: string | number | boolean | null;
    }>;
  }>;
  moduleFieldRules?: Array<{
    id: string;
    path: string;
    equals: string | number | boolean | null;
  }>;
  resolveResultsRefs?: boolean;
  requireSpecialModules?: Array<"preprocessor_module" | "failure_module">;
  requireSuspendSteps?: Array<{
    id: string;
    requiredEvents?: number;
    resumeRequiredStringFieldAnyOf?: string[];
  }>;
}

export interface AppValidationSpec {
  requiredFrontendPaths?: string[];
  requiredFrontendFileContent?: Array<{
    path: string;
    includes: string[];
  }>;
  requiredBackendRunnableKeys?: string[];
  requiredBackendRunnableTypes?: Array<{
    key: string;
    type: string;
  }>;
  requiredBackendRunnableContent?: Array<{
    key: string;
    includes: string[];
  }>;
  backendRunnableCountAtLeast?: number;
  datatableCountAtLeast?: number;
  datatableTableCountAtLeast?: number;
  datatableTableCountExactly?: number;
  requiredDatatables?: Array<{
    schema: string;
    table: string;
    datatableName?: string;
  }>;
  requiredToolsUsed?: string[];
  forbiddenAppContent?: string[];
}

export interface GlobalDraftRequirement {
  type: string;
  path?: string;
  pathIncludes?: string[];
  pathStartsWith?: string;
  triggerKind?: string;
  language?: string;
  summaryIncludes?: string[];
  valueIncludes?: string[];
  valueExcludes?: string[];
}

export interface GlobalValidationSpec {
  draftCountAtLeast?: number;
  draftCountExactly?: number;
  requiredDrafts?: GlobalDraftRequirement[];
  forbiddenDrafts?: Array<{
    type: string;
    path: string;
    triggerKind?: string;
  }>;
  /**
   * Deploy the pipeline nodes drafted under `f/<folder>/` to the case's workspace once the chat
   * is over, run the ones nothing upstream feeds, let the asset triggers run the rest, then
   * query the DuckLake. Needs `objectStorage` in the fixture and an eval backend that runs
   * DuckDB jobs; without `WMILL_AI_EVAL_S3_ENDPOINT` the run is skipped (README).
   */
  pipelineRun?: PipelineRunSpec;
}

export interface PipelineRunSpec {
  folder: string;
  /**
   * How many nodes the pipeline may start from. A node no recorded read or trigger ties to
   * an upstream one is started directly, and so passes whatever its `on` says; capping the
   * roots fails that, e.g. a read the asset parser records under another path.
   */
  maxRoots?: number;
  timeoutSeconds?: number;
  queries?: PipelineRunQuery[];
}

/**
 * A DuckDB query run with the lake attached as `dl` (`SELECT … FROM dl.<table>`). Name the
 * tables in the prompt, as a user would; column names are the model's to choose, so the
 * expectations look at values, not at columns.
 */
export interface PipelineRunQuery {
  name: string;
  sql: string;
  ducklake?: string;
  rowCount?: number;
  /** Every value appears in some cell of the result: numbers within 0.01, strings by prefix. */
  includesValues?: Array<string | number>;
}

export interface PipelineRunResult {
  /** Why the run did not happen; nothing was asserted. */
  skipped?: string;
  error?: string;
  roots?: string[];
  nodes: Array<{
    path: string;
    deployError?: string;
    ran?: boolean;
    success?: boolean;
    /** `created_by` of the node's last run: `asset-<producer>` when a trigger ran it. */
    triggeredBy?: string;
    error?: string;
  }>;
  queries: Array<{ name: string; rows?: unknown[]; error?: string }>;
}

export interface CliValidationSpec {
  requiredSkills?: string[];
  forbiddenSkills?: string[];
  requiredSkillsBeforeFirstMutation?: string[];
  requiredAssistantMentions?: string[];
  forbiddenAssistantMentions?: string[];
  orderedAssistantMentions?: string[];
  requiredProposedCommands?: string[];
  forbiddenProposedCommands?: string[];
  orderedProposedCommands?: string[];
  forbiddenExecutedCommands?: string[];
  workspaceUnchanged?: boolean;
}

export interface ToolCallDetail {
  name: string;
  arguments: unknown;
}

export interface ToolCallArgumentRule {
  tool: string;
  field: string;
  stringStartsWithAnyOf?: string[];
  stringMustNotStartWithAnyOf?: string[];
  /**
   * Universal over calls: every recorded call to `tool` must carry `field` as
   * exactly one of these strings. Use when a near-miss would still satisfy a
   * prefix — a resource reference like `$res:f/a/b` shares its prefix with the
   * wrong `$res:f/a/b_backup`, and the mock never resolves it to catch that.
   */
  stringEqualsAnyOf?: string[];
  /**
   * Case-insensitive "contains", existential over calls: at least one recorded
   * call to `tool` must have `field` containing one of these substrings. Other
   * calls to the same tool may do anything. Use instead of `stringStartsWithAnyOf`
   * (which is universal over calls) when the meaningful token can appear anywhere
   * in the value and the model may make additional, unrelated calls to the same
   * tool — e.g. SQL where a mutation is mixed with verification SELECTs.
   */
  stringIncludesAnyOf?: string[];
  /**
   * Universal over calls: every recorded call to `tool` must carry `field` as a
   * non-blank string. Use for a required argument whose value is free text, where
   * the point is that the model filled it in at all rather than what it said.
   */
  nonEmpty?: boolean;
  /**
   * Existential over calls: at least this many recorded calls to `tool` carry the
   * same non-blank string in `field`. Use when calls have to share an identifier —
   * e.g. test runs that continue one conversation — while a retry with a rejected
   * value in between is still acceptable.
   */
  sharedByAtLeast?: number;
  /**
   * Universal over calls: no recorded call to `tool` may pass `field` at all.
   * For partial-update tools, where supplying a field the model could not have
   * read is itself the failure — e.g. `write_variable.value` on a secret.
   */
  fieldMustBeAbsent?: boolean;
}

/**
 * Several field constraints that must hold on the *same* call, where separate
 * calls each satisfying one of them would not be the requested behavior — e.g.
 * opening one Runs page filtered by both a label and a worker, rather than two
 * pages each carrying one filter.
 */
export interface ToolCallSameCallRule {
  tool: string;
  args: { field: string; stringIncludesAnyOf: string[] }[];
}

export interface ToolValidationSpec {
  requiredToolsUsed?: string[];
  /**
   * Each inner array is an alternatives group: the check passes when at least
   * one tool in the group was used. Use when several tools satisfy the same
   * intent so a model that picks any valid path passes — e.g. inspecting an
   * app's files via either `read_app_file` or `search_app`.
   */
  requiredToolsAnyOf?: string[][];
  forbiddenToolsUsed?: string[];
  toolCallArgs?: ToolCallArgumentRule[];
  toolCallArgsSameCall?: ToolCallSameCallRule[];
}

export type EvalValidationSpec =
  | FlowValidationSpec
  | AppValidationSpec
  | GlobalValidationSpec;

/**
 * Expectations on what the assistant SAID, for cases where the deliverable is
 * partly a warning to the user. The `global` judge only ever sees the resulting
 * drafts, so "tells the user X" is invisible to it and has to be checked here.
 * Needs a mode whose runner reports `assistantText`.
 */
export interface AssistantValidationSpec {
  /** Each entry: at least one of its phrases appears somewhere in the assistant's text. */
  requiredMentionsAnyOf?: string[][];
  /**
   * Plain case-insensitive substring test, so it cannot see negation: a phrase the correct
   * answer might use in the negative ("you don't need to deploy the app") is not a valid
   * entry. Use it for tokens that never legitimately appear, and leave nuanced "did the
   * assistant say the right thing" expectations to the judge checklist.
   */
  forbiddenMentions?: string[];
  /**
   * `required`: the reply holds at least one ```wm-display block, and every one validates
   * against the chat's display catalog (what the chat renders as a chart or table).
   * `forbidden`: the reply holds none.
   */
  displayBlocks?: "required" | "forbidden";
}

export interface EvalCase {
  id: string;
  prompt: string;
  initialPath?: string;
  expectedPath?: string;
  validate?: EvalValidationSpec;
  toolExpect?: ToolValidationSpec;
  cliExpect?: CliValidationSpec;
  assistantExpect?: AssistantValidationSpec;
  judgeChecklist?: string[];
  skipJudge?: boolean;
  /**
   * The judge also reads what the assistant said, for a case whose deliverable is the answer
   * itself: the `global` judge otherwise sees only the drafts. Needs a mode whose runner
   * reports `assistantText`.
   */
  judgeAssistantText?: boolean;
  runtime?: EvalCaseRuntimeSpec;
}

export interface BenchmarkCheck {
  name: string;
  passed: boolean;
  details?: string;
}

export interface JudgeResult {
  success: boolean;
  score: number;
  summary: string;
  error?: string;
}

export interface BenchmarkArtifactFile {
  path: string;
  content: string;
}

export interface BackendValidationResult {
  checks: BenchmarkCheck[];
  artifactFiles?: BenchmarkArtifactFile[];
}

export interface BenchmarkTokenUsage {
  prompt: number;
  completion: number;
  total: number;
}

export interface CliToolInvocation {
  tool: string;
  input: Record<string, unknown>;
  timestamp: number;
}

export interface CliWmillInvocation {
  argv: string[];
  cwd: string;
  timestamp: string;
}

export interface CliTrace {
  toolsUsed: CliToolInvocation[];
  skillsInvoked: string[];
  assistantMessageCount: number;
  bashCommands: string[];
  proposedCommands: string[];
  executedWmillCommands: string[];
  wmillInvocations: CliWmillInvocation[];
  firstMutationToolIndex: number | null;
}

export interface ModeRunOutput<TActual> {
  success: boolean;
  actual: TActual;
  error?: string;
  assistantMessageCount: number;
  toolCallCount: number;
  toolsUsed: string[];
  toolCallDetails?: ToolCallDetail[];
  skillsInvoked: string[];
  /** Concatenated assistant-visible text of the run, when the mode reports it. */
  assistantText?: string;
  tokenUsage?: BenchmarkTokenUsage | null;
  /**
   * Total input tokens occupying the context window on the LAST model request
   * of the agentic loop (input + cache-creation + cache-read). Complements the
   * cumulative `tokenUsage.prompt`, which sums every iteration's input.
   */
  finalContextTokens?: number | null;
}

export interface ModeRunContext {
  evalCase?: EvalCase;
  caseId: string;
  caseNumber: number;
  totalCases: number;
  attempt: number;
  runs: number;
  verbose: boolean;
  /** `--execution-only`: the run validates nothing on the backend, `pipelineRun` included. */
  executionOnly?: boolean;
  onAssistantMessageStart?: () => void;
  onAssistantChunk?: (chunk: string) => void;
  onAssistantMessageEnd?: () => void;
  onToolCall?: (input: { toolName: string; argumentsText: string }) => void;
}

export interface ModeRunner<TInitial, TExpected, TActual> {
  mode: EvalMode;
  concurrency: number;
  judgeThreshold?: number;
  loadInitial(path?: string): Promise<TInitial | undefined>;
  loadExpected(path?: string): Promise<TExpected | undefined>;
  run(
    prompt: string,
    initial: TInitial | undefined,
    context: ModeRunContext,
  ): Promise<ModeRunOutput<TActual>>;
  validate(input: {
    evalCase: EvalCase;
    prompt: string;
    initial: TInitial | undefined;
    expected: TExpected | undefined;
    actual: TActual;
    run: ModeRunOutput<TActual>;
  }): BenchmarkCheck[];
  backendValidate?(input: {
    evalCase: EvalCase;
    prompt: string;
    initial: TInitial | undefined;
    expected: TExpected | undefined;
    actual: TActual;
    run: ModeRunOutput<TActual>;
    context: ModeRunContext;
  }): Promise<BackendValidationResult | null>;
  buildArtifacts?(actual: TActual): BenchmarkArtifactFile[];
  /**
   * Optional transform applied to `actual` before it is handed to the LLM judge.
   * Use it to strip fields the judge must stay blind to (e.g. which docs-tool
   * arm produced an answer). When omitted, the judge receives `actual` as-is.
   */
  prepareJudgeActual?(actual: TActual): unknown;
}

export interface BenchmarkAttemptResult {
  attempt: number;
  passed: boolean;
  durationMs: number;
  assistantMessageCount: number;
  toolCallCount: number;
  toolsUsed: string[];
  toolCallDetails?: ToolCallDetail[];
  skillsInvoked: string[];
  checks: BenchmarkCheck[];
  judgeScore: number | null;
  judgeSummary: string | null;
  error: string | null;
  tokenUsage?: BenchmarkTokenUsage | null;
  finalContextTokens?: number | null;
  artifactsPath?: string | null;
  artifactFiles?: BenchmarkArtifactFile[];
}

export interface BenchmarkCaseResult {
  id: string;
  prompt: string;
  initialPath?: string;
  expectedPath?: string;
  attempts: BenchmarkAttemptResult[];
}

export interface BenchmarkRunResult {
  version: 1;
  mode: EvalMode;
  createdAt: string;
  gitSha: string | null;
  runs: number;
  runModel: string | null;
  judgeModel: string | null;
  caseCount: number;
  attemptCount: number;
  passedAttempts: number;
  passRate: number;
  averageDurationMs: number;
  averagePassedDurationMs?: number | null;
  totalTokenUsage?: BenchmarkTokenUsage | null;
  totalPassedTokenUsage?: BenchmarkTokenUsage | null;
  averageTokenUsagePerAttempt?: BenchmarkTokenUsage | null;
  averageTokenUsagePerPassedAttempt?: BenchmarkTokenUsage | null;
  averageFinalContextTokensPassed?: number | null;
  maxFinalContextTokensPassed?: number | null;
  artifactsPath?: string | null;
  cases: BenchmarkCaseResult[];
}

export type FrontendBenchmarkProgressEvent =
  | {
      type: "run-start";
      surface: Exclude<EvalMode, "cli">;
      totalCases: number;
      runs: number;
      concurrency: number;
    }
  | {
      type: "attempt-start";
      surface: Exclude<EvalMode, "cli">;
      caseId: string;
      caseNumber: number;
      totalCases: number;
      attempt: number;
      runs: number;
    }
  | {
      type: "attempt-finish";
      surface: Exclude<EvalMode, "cli">;
      caseId: string;
      caseNumber: number;
      totalCases: number;
      attempt: number;
      runs: number;
      passed: boolean;
      durationMs: number;
      judgeScore: number | null;
      error: string | null;
    }
  | {
      type: "assistant-message-start";
      surface: Exclude<EvalMode, "cli">;
      caseId: string;
      caseNumber: number;
      totalCases: number;
      attempt: number;
      runs: number;
    }
  | {
      type: "assistant-chunk";
      surface: Exclude<EvalMode, "cli">;
      caseId: string;
      caseNumber: number;
      totalCases: number;
      attempt: number;
      runs: number;
      chunk: string;
    }
  | {
      type: "assistant-message-end";
      surface: Exclude<EvalMode, "cli">;
      caseId: string;
      caseNumber: number;
      totalCases: number;
      attempt: number;
      runs: number;
    }
  | {
      type: "tool-call";
      surface: Exclude<EvalMode, "cli">;
      caseId: string;
      caseNumber: number;
      totalCases: number;
      attempt: number;
      runs: number;
      toolName: string;
      argumentsText: string;
    };
