import { deepEqual } from "../utils/utils.ts";

/**
 * What each optional field of a synced file means when the file does not state it. The diff
 * and the pushes both read it here: a field one of them treats differently is listed on every
 * push without ever being applied.
 */
interface SyncedFields {
  /** Omitting one resets it to this value, which is also what the server stores for it. */
  defaults: Record<string, unknown>;
  /** Omitting one leaves the deployed value alone: identity, access, or operational state. */
  keptIfOmitted: string[];
  /** Written by older exports or by the server itself, or never exported: not compared. */
  neverApplied: string[];
}

const SERVER_FIELDS = [
  "workspace_id",
  "path",
  "created_by",
  "created_at",
  "edited_by",
  "edited_at",
  "error",
  "is_draft",
  "draft_only",
  "inherited_labels",
  "starred",
];

const RUN_AS_FIELDS = ["email", "has_permissioned_as"];

const trigger = (
  defaults: Record<string, unknown>,
  required: string[],
  neverApplied: string[] = [],
): SyncedFields => ({
  defaults: {
    labels: [],
    error_handler_path: null,
    error_handler_args: null,
    retry: null,
    ...defaults,
  },
  keptIfOmitted: ["mode", "script_path", "is_flow", ...required],
  neverApplied: [
    ...SERVER_FIELDS,
    ...RUN_AS_FIELDS,
    "extra_perms",
    "server_id",
    "last_server_ping",
    ...neverApplied,
  ],
});

const MESSAGE_FILTERS = {
  filters: [],
  filter_logic: "and",
  run_on_filter_error: false,
};

/** Settings of a flow's `value`, which the server discards at the top level of the file. */
const FLOW_VALUE_SETTINGS = [
  "timeout",
  "priority",
  "cache_ttl",
  "concurrent_limit",
  "concurrency_time_window_s",
  "concurrency_key",
];

export function misplacedFlowSettings(flow: any): string[] {
  return FLOW_VALUE_SETTINGS.filter((key) => flow?.[key] != null);
}

export const SYNCED_FIELDS = {
  schedule: {
    defaults: {
      args: {},
      summary: null,
      description: null,
      labels: [],
      tag: null,
      retry: null,
      paused_until: null,
      dynamic_skip: null,
      on_failure: null,
      on_failure_times: null,
      on_failure_exact: null,
      on_failure_extra_args: null,
      on_recovery: null,
      on_recovery_times: null,
      on_recovery_extra_args: null,
      on_success: null,
      on_success_extra_args: null,
      ws_error_handler_muted: false,
      no_flow_overlap: false,
    },
    keptIfOmitted: [
      "schedule",
      "timezone",
      "enabled",
      "script_path",
      "is_flow",
      // The server keeps the stored one too: a schedule must not change cron dialect silently.
      "cron_version",
    ],
    neverApplied: [...SERVER_FIELDS, ...RUN_AS_FIELDS, "extra_perms"],
  },
  http_trigger: trigger(
    {
      summary: null,
      description: null,
      request_type: "sync",
      static_asset_config: null,
      allowed_origins: null,
      is_static_website: false,
      workspaced_route: false,
      wrap_body: false,
      raw_string: false,
    },
    // Dropping a line must not open a route to the public.
    [
      "route_path",
      "http_method",
      "authentication_method",
      "authentication_resource_path",
    ],
    ["route_path_key"],
  ),
  websocket_trigger: trigger(
    {
      ...MESSAGE_FILTERS,
      initial_messages: [],
      url_runnable_args: null,
      can_return_message: false,
      can_return_error_result: false,
      heartbeat: null,
    },
    ["url"],
  ),
  kafka_trigger: trigger(
    { ...MESSAGE_FILTERS, auto_offset_reset: "latest", auto_commit: true },
    ["kafka_resource_path", "group_id", "topics"],
  ),
  nats_trigger: trigger(
    { stream_name: null, consumer_name: null, use_jetstream: false },
    ["nats_resource_path", "subjects"],
  ),
  postgres_trigger: trigger(
    {},
    // `publication` is applied but never exported, so a file stating it is pushed every time:
    // whether it matches the source database cannot be told here.
    ["postgres_resource_path", "publication_name", "replication_slot_name", "publication"],
    ["basic_mode"],
  ),
  mqtt_trigger: trigger(
    { client_id: null, client_version: "v5", v3_config: null, v5_config: null },
    ["mqtt_resource_path", "subscribe_topics"],
  ),
  amqp_trigger: trigger({ exchange: null, options: null }, [
    "amqp_resource_path",
    "queue_name",
  ]),
  sqs_trigger: trigger({ message_attributes: [] }, [
    "queue_url",
    "aws_resource_path",
    "aws_auth_resource_type",
  ]),
  gcp_trigger: trigger(
    {
      // Without one the trigger authenticates as the instance, so omitting it is an edit.
      gcp_resource_path: null,
      auto_acknowledge_msg: true,
      ack_deadline: null,
    },
    [
      "project_id",
      "topic_id",
      "subscription_id",
      "subscription_mode",
      "delivery_type",
      "delivery_config",
    ],
    ["base_endpoint"],
  ),
  azure_trigger: trigger(
    { event_type_filters: [] },
    [
      "azure_resource_path",
      "azure_mode",
      "scope_resource_id",
      "topic_name",
      "subscription_name",
    ],
    ["base_endpoint"],
  ),
  email_trigger: trigger({ workspaced_local_part: false }, ["local_part"]),
  resource: {
    defaults: { description: "", labels: [], extra_perms: {} },
    keptIfOmitted: ["value", "resource_type"],
    neverApplied: [
      ...SERVER_FIELDS,
      "is_oauth",
      "is_linked",
      "is_refreshed",
      "is_expired",
      "account",
      "ws_specific",
    ],
  },
  variable: {
    defaults: {
      description: "",
      labels: [],
      value_valid_until: null,
      extra_perms: {},
    },
    keptIfOmitted: ["value", "is_secret"],
    neverApplied: [
      ...SERVER_FIELDS,
      "is_oauth",
      "is_linked",
      "is_refreshed",
      "is_expired",
      "account",
      "expires_at",
      "ws_specific",
    ],
  },
  "resource-type": {
    defaults: { description: "", is_fileset: false, format_extension: null },
    // The hub sets the last two, and the server keeps them for a push that omits them.
    keptIfOmitted: ["schema", "display_name", "deprecated"],
    neverApplied: [...SERVER_FIELDS, "name"],
  },
  folder: {
    defaults: { summary: "", labels: [] },
    keptIfOmitted: [
      "display_name",
      "owners",
      "extra_perms",
      "default_permissioned_as",
    ],
    neverApplied: [...SERVER_FIELDS, "name", "is_owner"],
  },
  user: {
    defaults: {},
    keptIfOmitted: ["username", "role", "disabled"],
    neverApplied: [],
  },
  group: {
    defaults: { summary: "", members: [], admins: [] },
    keptIfOmitted: [],
    neverApplied: ["name"],
  },
  flow: {
    defaults: {
      archived: false,
      summary: "",
      description: "",
      labels: [],
      schema: null,
      tag: null,
      dedicated_worker: false,
      ws_error_handler_muted: false,
      visible_to_runner_only: false,
      job_token_scopes: null,
      extra_perms: {},
    },
    keptIfOmitted: ["value"],
    neverApplied: [
      ...SERVER_FIELDS,
      "delete_after_use",
      "version_id",
      "lock_error_logs",
      ...FLOW_VALUE_SETTINGS,
    ],
  },
  app: {
    defaults: {
      summary: "",
      labels: [],
      public: false,
      guests: false,
      extra_perms: {},
    },
    keptIfOmitted: ["value", "icon", "sandbox"],
    neverApplied: [
      ...SERVER_FIELDS,
      "id",
      "versions",
      "raw_app",
      "bundle_secret",
      "execution_mode",
    ],
  },
  script: {
    defaults: {
      archived: false,
      deleted: false,
      summary: "",
      description: "",
      lock: null,
      kind: "script",
      envs: [],
      labels: [],
      tag: null,
      timeout: null,
      priority: null,
      cache_ttl: null,
      cache_ignore_s3_path: false,
      dedicated_worker: false,
      ws_error_handler_muted: false,
      restart_unless_cancelled: false,
      visible_to_runner_only: false,
      has_preprocessor: false,
      delete_after_secs: null,
      concurrent_limit: null,
      concurrency_time_window_s: null,
      concurrency_key: null,
      on_concurrency_limit: "queue",
      debounce_key: null,
      debounce_delay_s: null,
      debounce_args_to_accumulate: [],
      max_total_debouncing_time: null,
      max_total_debounces_amount: null,
      job_token_scopes: null,
      extra_perms: {},
    },
    // The server infers one from the code when the file has none.
    keptIfOmitted: ["schema"],
    neverApplied: [
      ...SERVER_FIELDS,
      "delete_after_use",
      "is_template",
      "no_main_func",
      "auto_kind",
      "language",
      "assets",
      "lock_error_logs",
      "parent_hashes",
      "hash",
      "parent_hash",
    ],
  },
} satisfies Record<string, SyncedFields>;

export type SyncedKind = keyof typeof SYNCED_FIELDS;

/** The kind whose fields the file states, or undefined for content and unlisted kinds. */
export function syncedKindOf(filePath: string): SyncedKind | undefined {
  const name = filePath.split(/[\\/]/).pop()!;
  if (/^(raw_)?app\.(yaml|json)$/.test(name)) return "app";
  if (/^flow\.(yaml|json)$/.test(name)) return "flow";
  if (/^folder\.meta\.(yaml|json)$/.test(name)) return "folder";
  if (/^script\.(yaml|json)$/.test(name)) return "script";
  const kind = name.match(/\.([\w-]+)\.(?:yaml|json)$/)?.[1];
  return kind && kind !== "app" && kind !== "flow" && kind !== "folder" &&
      Object.hasOwn(SYNCED_FIELDS, kind)
    ? (kind as SyncedKind)
    : undefined;
}

const withoutNulls = (x: object) =>
  Object.fromEntries(Object.entries(x).filter(([, v]) => v != null));

/** A script file stating no schema: the server infers one from the code. */
export function isEmptySchema(schema: any): boolean {
  return schema == null ||
    (typeof schema === "object" && Object.keys(schema).length === 0);
}

/** An empty string in a field with no default is that field left unset. */
function isUnset(key: string, value: unknown, fallback: unknown): boolean {
  // The server refuses a blank one rather than reading it as the instance's own credentials.
  if (key === "gcp_resource_path") return value == null;
  return value == null || (value === "" && fallback === null);
}

/** Rewrites the deprecated spelling of a trigger's fields, which exports no longer use. */
export function modernizeTrigger(file: any) {
  if (!file || typeof file !== "object") return;
  if (typeof file.enabled === "boolean") {
    file.mode ??= file.enabled ? "enabled" : "disabled";
  }
  delete file.enabled;
  if (typeof file.is_async === "boolean") {
    file.request_type ??= file.is_async ? "async" : "sync";
  }
  delete file.is_async;
}

/**
 * No owners and no grants, as `folder new` writes, state nothing. Beside grants an empty
 * `owners` is stated: the server makes whoever creates a folder its owner, and grants sent
 * without `owners` would leave that owner without one, which the server refuses.
 */
export function dropEmptyFolderAccess(folder: any) {
  if (folder.extra_perms && Object.keys(folder.extra_perms).length > 0) return;
  delete folder.extra_perms;
  if (folder.owners?.length === 0) delete folder.owners;
}

/** The file without the fields a push never applies. */
export function withoutIgnoredFields<T extends object>(
  kind: SyncedKind,
  local: T,
): T {
  const out: any = { ...local };
  for (const key of SYNCED_FIELDS[kind].neverApplied) delete out[key];
  return out;
}

/** The field, of those kept when omitted, that a `null` sets: it holds one or is cleared by it. */
const NULL_IS_STATED: Partial<Record<SyncedKind, string>> = {
  resource: "value",
  "resource-type": "display_name",
  app: "icon",
};

function normalize(kind: SyncedKind, item: any): any {
  const fields: SyncedFields = SYNCED_FIELDS[kind];
  const out = { ...item };
  if (kind.endsWith("_trigger")) {
    modernizeTrigger(out);
    // The server fills in the unset options of these objects.
    for (const key of ["v3_config", "v5_config", "options"]) {
      if (out[key]) out[key] = withoutNulls(out[key]);
      if (out[key] && Object.keys(out[key]).length === 0) delete out[key];
    }
  }
  if (kind === "script") {
    if (isEmptySchema(out.schema)) delete out.schema;
    // Neither limit means "zero": the server stores them unset, and no window without a limit.
    if (!(out.timeout > 0)) delete out.timeout;
    if (!(out.concurrent_limit > 0)) {
      delete out.concurrent_limit;
      delete out.concurrency_time_window_s;
    }
  }
  if (kind === "group") {
    // An admin is a member; exports list each person once, in no particular order.
    const admins = [...(out.admins ?? [])].sort();
    out.admins = admins;
    out.members = (out.members ?? [])
      .filter((m: string) => !admins.includes(m))
      .sort();
  }
  if (kind === "folder") dropEmptyFolderAccess(out);
  for (const key of fields.neverApplied) delete out[key];
  for (const key of ["paused_until", "value_valid_until"]) {
    const time = out[key] ? new Date(out[key]).getTime() : NaN;
    if (!Number.isNaN(time)) out[key] = new Date(time).toISOString();
  }
  for (const key of Object.keys(out)) {
    if (out[key] == null && NULL_IS_STATED[kind] !== key) {
      delete out[key];
    }
  }
  for (const [key, fallback] of Object.entries(fields.defaults)) {
    if (isUnset(key, out[key], fallback) || deepEqual(out[key], fallback)) {
      delete out[key];
    }
  }
  return out;
}

/** Both sides as a push would see them, equal when it has nothing to apply. */
export function comparableItems(
  kind: SyncedKind,
  local: any,
  remote: any,
): [any, any] {
  const a = normalize(kind, local);
  const b = normalize(kind, remote);
  for (const key of SYNCED_FIELDS[kind].keptIfOmitted) {
    if (a[key] === undefined) delete b[key];
    else if (a[key] === null) b[key] ??= null;
  }
  // The server stores a subscription named without its project under its full name.
  if (
    kind === "gcp_trigger" && a.subscription_id && !a.subscription_id.includes("/") &&
    b.subscription_id?.endsWith(`/subscriptions/${a.subscription_id}`)
  ) {
    a.subscription_id = b.subscription_id;
  }
  if (kind === "folder" && a.default_permissioned_as?.length === 0) {
    b.default_permissioned_as ??= [];
  }
  // The server infers it from the code when the file does not say.
  if (kind === "script" && local?.has_preprocessor == null) {
    delete b.has_preprocessor;
  }
  if (kind === "app" && a.sandbox === undefined) delete b.frontend_api;
  if (kind === "script" || kind === "flow") reconcileRunAs(a, b);
  return [a, b];
}

/**
 * A push carries the deployed run-as identity over rather than the file's, so a file only
 * says whether there is one, and the bare marker cannot introduce one.
 */
function reconcileRunAs(local: any, remote: any) {
  const runsAs = (x: any) => x.has_on_behalf_of ?? !!x.on_behalf_of_email;
  const [stated, deployed] = [runsAs(local), runsAs(remote)];
  const introduces = stated && local.on_behalf_of_email !== undefined;
  for (const side of [local, remote]) {
    delete side.on_behalf_of_email;
    delete side.has_on_behalf_of;
  }
  if (stated !== deployed && (deployed || introduces)) {
    local.has_on_behalf_of = stated;
    remote.has_on_behalf_of = deployed;
  }
}

/** Kinds whose granular permissions go through their own endpoint, never the item's body. */
const PERMS_SYNCED_APART: SyncedKind[] = ["script", "flow", "app", "variable", "resource"];

/**
 * Whether the item an API call returned already is what the file states. It may carry fields
 * no file has, so a remote-only field counts only when omitting it resets it.
 */
export function isUpToDate(kind: SyncedKind, local: any, remote: any): boolean {
  const [a, b] = comparableItems(kind, local, remote);
  if (PERMS_SYNCED_APART.includes(kind)) {
    delete a.extra_perms;
    delete b.extra_perms;
  }
  return (
    Object.keys(a).every((key) => deepEqual(a[key], b[key])) &&
    Object.keys(SYNCED_FIELDS[kind].defaults).every((key) =>
      deepEqual(a[key], b[key])
    )
  );
}

/**
 * What a push would do to a deployed item that is easy to miss in a diff: starting or stopping
 * it, pointing it elsewhere, or clearing what the file does not mention.
 */
export function pushEffects(
  kind: SyncedKind,
  local: any,
  remote: any,
  stateOwnedByParent = false,
): string[] {
  const [a, b] = comparableItems(kind, local, remote);
  const effects: string[] = [];
  const runs = kind === "schedule" || kind.endsWith("_trigger");
  if (runs && !stateOwnedByParent) {
    const state = (x: any) =>
      kind === "schedule" && typeof x.enabled === "boolean"
        ? x.enabled ? "enabled" : "disabled"
        : x.mode;
    if (state(a) !== undefined && state(a) !== state(b)) {
      effects.push(`${state(b)} in the workspace, the file says ${state(a)}`);
    }
  }
  if (
    runs && a.script_path !== undefined &&
    (a.script_path !== b.script_path ||
      (a.is_flow !== undefined && a.is_flow !== b.is_flow))
  ) {
    const target = (x: any) =>
      `${(x.is_flow ?? b.is_flow) ? "flow" : "script"} ${x.script_path}`;
    effects.push(`runs ${target(b)}, the file says ${target(a)}`);
  }
  const cleared = Object.keys(SYNCED_FIELDS[kind].defaults).filter((key) =>
    key !== "extra_perms" && local[key] == null && a[key] === undefined &&
    b[key] !== undefined
  );
  if (cleared.length > 0) {
    effects.push(`clears ${cleared.join(", ")}, not in the file`);
  }
  return effects;
}

/** Omitted fields the server refuses or fails to default. */
function isRequired(kind: SyncedKind, key: string, fallback: unknown): boolean {
  if (kind.endsWith("_trigger")) {
    return key === "filters" || typeof fallback === "boolean" ||
      typeof fallback === "string";
  }
  return (kind === "variable" && key === "description") ||
    ((kind === "flow" || kind === "app") && key === "summary");
}

/**
 * The file with its omitted fields spelled out where the server would not reset them by
 * itself: the ones deployed with another value, and the ones it requires. An update of a
 * trigger or schedule replaces the whole row, so the omitted fields it keeps are restated.
 */
export function withResets<T extends object>(
  kind: SyncedKind,
  local: T,
  remote?: any,
): T {
  const deployed = remote ? normalize(kind, remote) : {};
  const out: any = { ...local };
  for (const [key, fallback] of Object.entries(SYNCED_FIELDS[kind].defaults)) {
    if (!isUnset(key, out[key], fallback)) continue;
    if (key === "extra_perms") continue;
    if (isRequired(kind, key, fallback) || deployed[key] !== undefined) {
      out[key] = fallback;
    } else {
      delete out[key];
    }
  }
  if (remote && (kind === "schedule" || kind.endsWith("_trigger"))) {
    for (const key of SYNCED_FIELDS[kind].keptIfOmitted) {
      // The server keeps these itself, and a fork's are its own.
      if (key === "mode" || key === "enabled") continue;
      if (out[key] == null && remote[key] != null) out[key] = remote[key];
    }
  }
  return out;
}
