// Import only the services actually used in this file (not re-exported)
// This enables tree-shaking - importing setClient won't pull in all services
import {
  ResourceService,
  VariableService,
  JobService,
  HelpersService,
  AppService,
  MetricsService,
  OidcService,
  UserService,
  KafkaTriggerService,
} from "./services.gen";
import type { Retry } from "./types.gen";
import { OpenAPI } from "./core/OpenAPI";
import { isSuspendSignal, stepErrorMarker, taskErrorFromMarker } from "./wacError";
import { getParamNames } from "./taskParams";
import {
  aiProviderConnection,
  aiSettingsConnection,
  langchainConnection,
  vercelConnection,
  type AiConnection,
  type AiProvider,
  type AiSettingsProvider,
  type AnthropicConnection,
  type LangchainAnthropicConnection,
  type LangchainOpenAiConnection,
  type OpenAiConnection,
  type VercelAnthropicConnection,
  type VercelOpenAiConnection,
} from "./aiSettings";
// import type { DenoS3LightClientSettings } from "./index";
import {
  DenoS3LightClientSettings,
  S3ObjectRecord,
  parseS3Object,
  type S3Object,
} from "./s3Types";

export type {
  AiConnection,
  AiProvider,
  AiSettingsProvider,
  AnthropicConnection,
  AnthropicKeyConnection,
  LangchainAnthropicConnection,
  LangchainOpenAiConnection,
  OpenAiConnection,
  VercelAnthropicConnection,
  VercelOpenAiConnection,
} from "./aiSettings";

export {
  parseS3Object,
  type S3Object,
  type S3ObjectRecord,
  type S3ObjectURI,
} from "./s3Types";
export {
  datatable,
  ducklake,
  upsertPartition,
  appendPartition,
  type SqlTemplateFunction,
  type DatatableSqlTemplateFunction,
  type DucklakeMaterializeOptions,
  type SqlStatement,
} from "./sqlUtils";

// Services are NOT re-exported here to enable tree-shaking
// Import services directly from "windmill-client" or use the default export

export type Sql = string;
export type Email = string;
export type Base64 = string;
export type Resource<S extends string> = any;

export const SHARED_FOLDER = "/shared";

let mockedApi: MockedApi | undefined = undefined;

export function workerHasInternalServer(): boolean {
  return /^https?:\/\/(localhost|127\.0\.0\.1)(:|\/|$)/.test(OpenAPI.BASE ?? "");
}

/**
 * Initialize the Windmill client with authentication token and base URL
 * @param token - Authentication token (defaults to WM_TOKEN env variable)
 * @param baseUrl - API base URL (defaults to BASE_INTERNAL_URL or BASE_URL env variable)
 */
export function setClient(token?: string, baseUrl?: string) {
  if (baseUrl === undefined) {
    baseUrl =
      getEnv("BASE_INTERNAL_URL") ??
      getEnv("BASE_URL") ??
      "http://localhost:8000";
  }
  if (token === undefined) {
    token = getEnv("WM_TOKEN") ?? "no_token";
  }
  // Windmill's raw app wrapper sets WM_RAW_APP. A sandboxed one calls the API
  // from an opaque origin, and the API answers `Access-Control-Allow-Origin: *`,
  // which a credentialed request can never pair with.
  OpenAPI.WITH_CREDENTIALS = !getEnv("WM_RAW_APP");
  OpenAPI.TOKEN = token;
  OpenAPI.BASE = baseUrl + "/api";
}

function getPublicBaseUrl(): string {
  return getEnv("WM_BASE_URL") ?? "http://localhost:3000";
}

export const getEnv = (key: string) => {
  if (typeof window === "undefined") {
    // `process` may be undeclared entirely (web worker, browser-like runtimes
    // without a node shim), where `process?.env` still throws a ReferenceError.
    if (typeof process !== "undefined") {
      return process?.env?.[key];
    }
    return globalThis?.process?.env?.[key];
  }
  // browser
  return window?.process?.env?.[key];
};

/**
 * Create a client configuration from env variables
 * @returns client configuration
 */
export function getWorkspace(): string {
  return getEnv("WM_WORKSPACE") ?? "no_workspace";
}

/**
 * Get a resource value by path
 * @param path path of the resource,  default to internal state path
 * @param undefinedIfEmpty if the resource does not exist, return undefined instead of throwing an error
 * @returns resource value
 */
export async function getResource(
  path?: string,
  undefinedIfEmpty?: boolean
): Promise<any> {
  path = parseResourceSyntax(path) ?? path ?? getStatePath();
  const mockedApi = await getMockedApi();
  if (mockedApi) {
    if (mockedApi.resources[path]) {
      return mockedApi.resources[path];
    } else {
      console.log(
        `MockedAPI present, but resource not found at ${path}, falling back to real API`
      );
    }
  }

  const workspace = getWorkspace();

  try {
    return await ResourceService.getResourceValueInterpolated({
      workspace,
      path,
    });
  } catch (e: any) {
    if (undefinedIfEmpty && e.status === 404) {
      return undefined;
    } else {
      throw Error(
        e.status === undefined
          ? `Could not reach the Windmill API to get resource ${path}: ${e.message ?? e}`
          : `Resource not found at ${path} or not visible to you: ${e.body}`
      );
    }
  }
}

/**
 * Get the true root job id
 * @param jobId job id to get the root job id from (default to current job)
 * @returns root job id
 */
export async function getRootJobId(jobId?: string): Promise<string> {
  const workspace = getWorkspace();
  jobId = jobId ?? getEnv("WM_JOB_ID");
  if (jobId === undefined) {
    throw Error("Job ID not set");
  }
  return await JobService.getRootJobId({ workspace, id: jobId });
}

/**
 * @deprecated Use runScriptByPath or runScriptByHash instead
 */
export async function runScript(
  path: string | null = null,
  hash_: string | null = null,
  args: Record<string, any> | null = null,
  verbose: boolean = false,
  tag: string | null = null
): Promise<any> {
  console.warn(
    "runScript is deprecated. Use runScriptByPath or runScriptByHash instead."
  );
  if (path && hash_) {
    throw new Error("path and hash_ are mutually exclusive");
  }
  return _runScriptInternal(path, hash_, args, verbose, tag);
}

async function _runScriptInternal(
  path: string | null = null,
  hash_: string | null = null,
  args: Record<string, any> | null = null,
  verbose: boolean = false,
  tag: string | null = null
): Promise<any> {
  args = args || {};

  if (verbose) {
    if (path) {
      console.info(`running \`${path}\` synchronously with args:`, args);
    } else if (hash_) {
      console.info(
        `running script with hash \`${hash_}\` synchronously with args:`,
        args
      );
    }
  }

  const jobId = await _runScriptAsyncInternal(path, hash_, args, null, tag);
  return await waitJob(jobId, verbose);
}

/**
 * Run a script synchronously by its path and wait for the result
 * @param path - Script path in Windmill
 * @param args - Arguments to pass to the script
 * @param verbose - Enable verbose logging
 * @param tag - Override the worker tag the job runs on
 * @returns Script execution result
 */
export async function runScriptByPath(
  path: string,
  args: Record<string, any> | null = null,
  verbose: boolean = false,
  tag: string | null = null
): Promise<any> {
  return _runScriptInternal(path, null, args, verbose, tag);
}

/**
 * Run a script synchronously by its hash and wait for the result
 * @param hash_ - Script hash in Windmill
 * @param args - Arguments to pass to the script
 * @param verbose - Enable verbose logging
 * @param tag - Override the worker tag the job runs on
 * @returns Script execution result
 */
export async function runScriptByHash(
  hash_: string,
  args: Record<string, any> | null = null,
  verbose: boolean = false,
  tag: string | null = null
): Promise<any> {
  return _runScriptInternal(null, hash_, args, verbose, tag);
}

/**
 * Append a text to the result stream
 * @param text text to append to the result stream
 */
export function appendToResultStream(text: string) {
  console.log("WM_STREAM: " + text.replace(/\n/g, "\\n"));
}

/**
 * Stream to the result stream
 * @param stream stream to stream to the result stream
 */
export async function streamResult(stream: AsyncIterable<string>) {
  for await (const text of stream) {
    appendToResultStream(text);
  }
}

/**
 * Run a flow synchronously by its path and wait for the result
 * @param path - Flow path in Windmill
 * @param args - Arguments to pass to the flow
 * @param verbose - Enable verbose logging
 * @param tag - Override the worker tag the job runs on
 * @returns Flow execution result
 */
export async function runFlow(
  path: string | null = null,
  args: Record<string, any> | null = null,
  verbose: boolean = false,
  tag: string | null = null
): Promise<any> {
  args = args || {};

  if (verbose) {
    console.info(`running \`${path}\` synchronously with args:`, args);
  }

  const jobId = await runFlowAsync(path, args, null, false, tag);
  return await waitJob(jobId, verbose);
}

/**
 * Wait for a job to complete and return its result
 * @param jobId - ID of the job to wait for
 * @param verbose - Enable verbose logging
 * @returns Job result when completed
 */
export async function waitJob(
  jobId: string,
  verbose: boolean = false
): Promise<any> {
  while (true) {
    // `waitForChild` tells the server this job is blocked on `jobId`, so a child that can never
    // start (every worker of its tag held by such a waiting job) fails the wait instead of hanging.
    const resultRes: any = await JobService.getCompletedJobResultMaybe({
      workspace: getWorkspace(),
      id: jobId,
      waitForChild: true,
    });

    const started = resultRes.started;
    const completed = resultRes.completed;
    const success = resultRes.success;

    if (!started && verbose) {
      console.info(`job ${jobId} has not started yet`);
    }

    if (completed) {
      const result = resultRes.result;
      if (success) {
        return result;
      } else {
        const error = result.error;
        throw new Error(
          `Job ${jobId} was not successful: ${JSON.stringify(error)}`
        );
      }
    }

    if (verbose) {
      console.info(`sleeping 0.5 seconds for jobId: ${jobId}`);
    }

    await new Promise((resolve) => setTimeout(resolve, 500));
  }
}

/**
 * Get the result of a completed job
 * @param jobId - ID of the completed job
 * @returns Job result
 */
export async function getResult(jobId: string): Promise<any> {
  const workspace = getWorkspace();
  return await JobService.getCompletedJobResult({ workspace, id: jobId });
}

/**
 * Get the result of a job if completed, or its current status
 * @param jobId - ID of the job
 * @returns Object with started, completed, success, and result properties
 */
export async function getResultMaybe(jobId: string): Promise<any> {
  const workspace = getWorkspace();
  return await JobService.getCompletedJobResultMaybe({ workspace, id: jobId });
}

/**
 * Cancel a queued or running job by ID.
 * @param jobId - UUID of the job to cancel
 * @param reason - Optional reason for cancellation
 * @returns Response message from the cancel endpoint
 */
export async function cancelJob(
  jobId: string,
  reason: string | undefined = undefined
): Promise<string> {
  const workspace = getWorkspace();
  return await JobService.cancelQueuedJob({
    workspace,
    id: jobId,
    requestBody: {
      reason: reason ?? "cancelled via cancelJob method",
    },
  });
}

/**
 * @deprecated Use runScriptByPathAsync or runScriptByHashAsync instead
 */
export async function runScriptAsync(
  path: string | null,
  hash_: string | null,
  args: Record<string, any> | null,
  scheduledInSeconds: number | null = null,
  tag: string | null = null
): Promise<string> {
  console.warn(
    "runScriptAsync is deprecated. Use runScriptByPathAsync or runScriptByHashAsync instead."
  );
  // Create a script job and return its job id.
  if (path && hash_) {
    throw new Error("path and hash_ are mutually exclusive");
  }
  return _runScriptAsyncInternal(path, hash_, args, scheduledInSeconds, tag);
}

/** Options for {@link runScriptByPathAsync} and {@link runScriptByHashAsync}, passed in
 *  place of `scheduledInSeconds`; a positional `tag` is then ignored. */
export interface RunScriptAsyncOptions {
  /** Schedule execution for a future time (in seconds) */
  scheduledInSeconds?: number;
  /** Override the worker tag the job runs on */
  tag?: string;
  /** Re-run the job when it fails, with the same policy a schedule takes, e.g.
   *  `{ constant: { attempts: 3, seconds: 10 } }`. The returned id is the first
   *  attempt's; each retry is a job of its own, recorded as a child of it. */
  retry?: Retry;
}

async function _runScriptAsyncInternal(
  path: string | null = null,
  hash_: string | null = null,
  args: Record<string, any> | null = null,
  scheduledInSeconds: number | null = null,
  tag: string | null = null,
  retry: Retry | null = null
): Promise<string> {
  // Create a script job and return its job id.
  args = args || {};
  const params: Record<string, any> = {};

  if (scheduledInSeconds) {
    params["scheduled_in_secs"] = scheduledInSeconds;
  }

  if (tag) {
    params["tag"] = tag;
  }

  if (retry) {
    params["retry"] = JSON.stringify(retry);
  }

  let parentJobId = getEnv("WM_JOB_ID");
  if (parentJobId !== undefined) {
    params["parent_job"] = parentJobId;
  }

  let rootJobId = getEnv("WM_ROOT_FLOW_JOB_ID");
  if (rootJobId != undefined && rootJobId != "") {
    params["root_job"] = rootJobId;
  }

  let endpoint: string;
  if (path) {
    endpoint = `/w/${getWorkspace()}/jobs/run/p/${path}`;
  } else if (hash_) {
    endpoint = `/w/${getWorkspace()}/jobs/run/h/${hash_}`;
  } else {
    throw new Error("path or hash_ must be provided");
  }

  let url = new URL(OpenAPI.BASE + endpoint);
  url.search = new URLSearchParams(params).toString();

  return fetch(url, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${OpenAPI.TOKEN}`,
    },
    body: JSON.stringify(args),
  }).then((res) => res.text());
}

/**
 * Run a script asynchronously by its path
 * @param path - Script path in Windmill
 * @param args - Arguments to pass to the script
 * @param scheduledInSeconds - Schedule execution for a future time (in seconds), or {@link RunScriptAsyncOptions}
 *   `{ scheduledInSeconds?, tag?, retry? }`, e.g. `{ retry: { constant: { attempts: 3, seconds: 10 } } }`
 * @param tag - Override the worker tag the job runs on
 * @returns Job ID of the created job
 */
export async function runScriptByPathAsync(
  path: string,
  args: Record<string, any> | null = null,
  scheduledInSeconds: number | null | RunScriptAsyncOptions = null,
  tag: string | null = null
): Promise<string> {
  const o = asyncRunOptions(scheduledInSeconds, tag);
  return _runScriptAsyncInternal(path, null, args, o.scheduledInSeconds, o.tag, o.retry);
}

/**
 * Run a script asynchronously by its hash
 * @param hash_ - Script hash in Windmill
 * @param args - Arguments to pass to the script
 * @param scheduledInSeconds - Schedule execution for a future time (in seconds), or {@link RunScriptAsyncOptions}
 *   `{ scheduledInSeconds?, tag?, retry? }`, e.g. `{ retry: { constant: { attempts: 3, seconds: 10 } } }`
 * @param tag - Override the worker tag the job runs on
 * @returns Job ID of the created job
 */
export async function runScriptByHashAsync(
  hash_: string,
  args: Record<string, any> | null = null,
  scheduledInSeconds: number | null | RunScriptAsyncOptions = null,
  tag: string | null = null
): Promise<string> {
  const o = asyncRunOptions(scheduledInSeconds, tag);
  return _runScriptAsyncInternal(null, hash_, args, o.scheduledInSeconds, o.tag, o.retry);
}

function asyncRunOptions(
  scheduledInSeconds: number | null | RunScriptAsyncOptions,
  tag: string | null
): RunScriptAsyncOptions {
  return typeof scheduledInSeconds === "object" && scheduledInSeconds !== null
    ? scheduledInSeconds
    : { scheduledInSeconds: scheduledInSeconds ?? undefined, tag: tag ?? undefined };
}

/**
 * Run a flow asynchronously by its path
 * @param path - Flow path in Windmill
 * @param args - Arguments to pass to the flow
 * @param scheduledInSeconds - Schedule execution for a future time (in seconds)
 * @param doNotTrackInParent - If false, tracks state in parent job (only use when fully awaiting the job)
 * @param tag - Override the worker tag the job runs on
 * @returns Job ID of the created job
 */
export async function runFlowAsync(
  path: string | null,
  args: Record<string, any> | null,
  scheduledInSeconds: number | null = null,
  // can only be set to false if this the job will be fully await and not concurrent with any other job
  // as otherwise the child flow and its own child will store their state in the parent job which will
  // lead to incorrectness and failures
  doNotTrackInParent: boolean = true,
  tag: string | null = null
): Promise<string> {
  // Create a script job and return its job id.

  args = args || {};
  const params: Record<string, any> = {};

  if (scheduledInSeconds) {
    params["scheduled_in_secs"] = scheduledInSeconds;
  }

  if (tag) {
    params["tag"] = tag;
  }

  if (!doNotTrackInParent) {
    let parentJobId = getEnv("WM_JOB_ID");
    if (parentJobId !== undefined) {
      params["parent_job"] = parentJobId;
    }
    let rootJobId = getEnv("WM_ROOT_FLOW_JOB_ID");
    if (rootJobId != undefined && rootJobId != "") {
      params["root_job"] = rootJobId;
    }
  }

  let endpoint: string;
  if (path) {
    endpoint = `/w/${getWorkspace()}/jobs/run/f/${path}`;
  } else {
    throw new Error("path must be provided");
  }
  let url = new URL(OpenAPI.BASE + endpoint);
  url.search = new URLSearchParams(params).toString();

  return fetch(url, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${OpenAPI.TOKEN}`,
    },
    body: JSON.stringify(args),
  }).then((res) => res.text());
}

/**
 * Run the deployed flow at `path` with some of its steps overridden, wait for it and return
 * its result. Meant for test scripts.
 *
 * Each entry of `steps` maps a step id to either:
 * - a value: the step is skipped and returns that value, or
 * - a function exported from the calling script's own file: the step runs that function
 *   instead of its own code, with the step's inputs as arguments (matched by name).
 *
 * A step inside a subflow is named by the path of step ids to it, `"sub:inner"` for step `inner`
 * of the subflow that step `sub` calls. It applies to every call of that subflow made by the
 * tested flow and by the subflows it overrides; a subflow left as is still calls the deployed
 * one. Those subflows, and each one on the way to an override, run as you rather than as their
 * on-behalf-of identity. Result caching is off for the whole test run.
 *
 * The flow's preprocessor does not run: `args` are what the flow receives after it. A subflow
 * never runs its own preprocessor, in a test or not. AI agent
 * tools cannot be overridden; override the agent step instead.
 *
 * @example
 * export function fakeFetch(url: string) { return { status: 200 } }
 * export async function main() {
 *   const result = await wmill.testFlow("f/flows/sync", { user: "a" }, {
 *     fetch_users: fakeFetch,   // replaced logic
 *     send_email: "sent",       // mocked result
 *   });
 * }
 * @param path - Flow path in Windmill
 * @param args - Arguments to pass to the flow
 * @param steps - Step id to mocked result, or to the function replacing the step
 * @param verbose - Enable verbose logging
 * @returns Flow execution result
 */
export async function testFlow(
  path: string,
  args: Record<string, any> | null = null,
  steps: Record<string, any> = {},
  verbose: boolean = false
): Promise<any> {
  const jobId = await testFlowAsync(path, args, steps);
  return await waitJob(jobId, verbose);
}

/**
 * Like {@link testFlow}, but returns the job id without waiting for the flow to complete.
 */
export async function testFlowAsync(
  path: string,
  args: Record<string, any> | null = null,
  steps: Record<string, any> = {}
): Promise<string> {
  const stepOverrides: Record<string, any> = {};
  let usesFunction = false;
  for (const [id, o] of Object.entries(steps)) {
    if (typeof o === "function") {
      if (!o.name) {
        throw new Error(
          `step \`${id}\`: the replacing function must be a named function exported from this file`
        );
      }
      stepOverrides[id] = { function: o.name };
      usesFunction = true;
    } else {
      stepOverrides[id] = { return_value: o === undefined ? null : o };
    }
  }
  const body: Record<string, any> = { args: args ?? {}, steps: stepOverrides };
  if (usesFunction) {
    const callerJobId = getEnv("WM_JOB_ID");
    if (!callerJobId) {
      throw new Error(
        "replacing a step with a function only works from a script running in Windmill"
      );
    }
    body.caller_job_id = callerJobId;
  }
  const res = await fetch(
    `${OpenAPI.BASE}/w/${getWorkspace()}/jobs/run/flow_test/${path}`,
    {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Authorization: `Bearer ${OpenAPI.TOKEN}`,
      },
      body: JSON.stringify(body),
    }
  );
  const text = await res.text();
  if (!res.ok) {
    throw new Error(`testFlow failed (${res.status}): ${text}`);
  }
  return text;
}

/**
 * Resolve a resource value in case the default value was picked because the input payload was undefined
 * @param obj resource value or path of the resource under the format `$res:path`
 * @returns resource value
 */
export async function resolveDefaultResource(obj: any): Promise<any> {
  if (typeof obj === "string" && obj.startsWith("$res:")) {
    return await getResource(obj.substring(5), true);
  } else {
    return obj;
  }
}

/**
 * Get the state file path from environment variables
 * @returns State path string
 */
export function getStatePath(): string {
  const state_path = getEnv("WM_STATE_PATH_NEW") ?? getEnv("WM_STATE_PATH");
  if (state_path === undefined) {
    throw Error("State path not set");
  }
  return state_path;
}

/**
 * Set a resource value by path
 * @param path path of the resource to set, default to state path
 * @param value new value of the resource to set
 * @param initializeToTypeIfNotExist if the resource does not exist, initialize it with this type
 */
export async function setResource(
  value: any,
  path?: string,
  initializeToTypeIfNotExist?: string
): Promise<void> {
  path = parseResourceSyntax(path) ?? path ?? getStatePath();
  const mockedApi = await getMockedApi();
  if (mockedApi) {
    mockedApi.resources[path] = value;
    return;
  }
  const workspace = getWorkspace();
  if (await ResourceService.existsResource({ workspace, path })) {
    await ResourceService.updateResourceValue({
      workspace,
      path,
      requestBody: { value },
    });
  } else if (initializeToTypeIfNotExist) {
    await ResourceService.createResource({
      workspace,
      requestBody: { path, value, resource_type: initializeToTypeIfNotExist },
    });
  } else {
    throw Error(
      `Resource at path ${path} does not exist and no type was provided to initialize it`
    );
  }
}

/**
 * Set the state
 * @param state state to set
 * @deprecated use setState instead
 */
export async function setInternalState(state: any): Promise<void> {
  await setResource(state, undefined, "state");
}

/**
 * Set the state
 * @param state state to set
 * @param path Optional state resource path override. Defaults to `getStatePath()`.
 */
export async function setState(state: any, path?: string): Promise<void> {
  await setResource(state, path ?? getStatePath(), "state");
}

/**
 * Set the progress
 * Progress cannot go back and limited to 0% to 99% range
 * @param percent Progress to set in %
 * @param jobId? Job to set progress for
 */
export async function setProgress(percent: number, jobId?: any): Promise<void> {
  const workspace = getWorkspace();
  let flowId = getEnv("WM_FLOW_JOB_ID");

  // If jobId specified we need to find if there is a parent/flow
  if (jobId) {
    const job = await JobService.getJob({
      id: jobId ?? "NO_JOB_ID",
      workspace,
      noLogs: true,
    });

    // Could be actual flowId or undefined
    flowId = job.parent_job;
  }

  await MetricsService.setJobProgress({
    id: jobId ?? getEnv("WM_JOB_ID") ?? "NO_JOB_ID",
    workspace,
    requestBody: {
      // In case user inputs float, it should be converted to int
      percent: Math.floor(percent),
      flow_job_id: flowId == "" ? undefined : flowId,
    },
  });
}

/**
 * Get the progress
 * @param jobId? Job to get progress from
 * @returns Optional clamped between 0 and 100 progress value
 */
export async function getProgress(jobId?: any): Promise<number | null> {
  // TODO: Delete or set to 100 completed job metrics
  return await MetricsService.getJobProgress({
    id: jobId ?? getEnv("WM_JOB_ID") ?? "NO_JOB_ID",
    workspace: getWorkspace(),
  });
}

/**
 * Whether the worker running this job has received its shutdown signal.
 * A draining worker waits for its current job to finish before exiting, so a
 * long-running script can poll this and return early to let the worker be replaced.
 * @param jobId? Job to check, defaults to the current job
 */
export async function workerIsDraining(jobId?: string): Promise<boolean> {
  return await JobService.workerIsDraining({
    id: jobId ?? getEnv("WM_JOB_ID") ?? "NO_JOB_ID",
    workspace: getWorkspace(),
  });
}

/**
 * Set a flow user state
 * @param key key of the state
 * @param value value of the state

 */
export async function setFlowUserState(
  key: string,
  value: any,
  errorIfNotPossible?: boolean
): Promise<void> {
  if (value === undefined) {
    value = null;
  }
  const workspace = getWorkspace();
  try {
    await JobService.setFlowUserState({
      workspace,
      id: await getRootJobId(),
      key,
      requestBody: value,
    });
  } catch (e: any) {
    if (errorIfNotPossible) {
      throw Error(`Error setting flow user state at ${key}: ${e.body}`);
    } else {
      console.error(`Error setting flow user state at ${key}: ${e.body}`);
    }
  }
}

/**
 * Get a flow user state
 * @param path path of the variable

 */
export async function getFlowUserState(
  key: string,
  errorIfNotPossible?: boolean
): Promise<any> {
  const workspace = getWorkspace();
  try {
    return await JobService.getFlowUserState({
      workspace,
      id: await getRootJobId(),
      key,
    });
  } catch (e: any) {
    if (errorIfNotPossible) {
      throw Error(`Error setting flow user state at ${key}: ${e.body}`);
    } else {
      console.error(`Error setting flow user state at ${key}: ${e.body}`);
    }
  }
}

/**
 * Get the internal state
 * @deprecated use getState instead
 */
export async function getInternalState(): Promise<any> {
  return await getResource(getStatePath(), true);
}

/**
 * Get the state shared across executions
 * @param path Optional state resource path override. Defaults to `getStatePath()`.
 */
export async function getState(path?: string): Promise<any> {
  return await getResource(path ?? getStatePath(), true);
}

/**
 * Get a variable by path
 * @param path path of the variable
 * @returns variable value
 */
export async function getVariable(path: string): Promise<string> {
  path = parseVariableSyntax(path) ?? path;
  const mockedApi = await getMockedApi();
  if (mockedApi) {
    if (mockedApi.variables[path]) {
      return mockedApi.variables[path];
    } else {
      console.log(
        `MockedAPI present, but variable not found at ${path}, falling back to real API`
      );
    }
  }
  const workspace = getWorkspace();
  try {
    return await VariableService.getVariableValue({ workspace, path });
  } catch (e: any) {
    throw Error(
      e.status === undefined
        ? `Could not reach the Windmill API to get variable ${path}: ${e.message ?? e}`
        : `Variable not found at ${path} or not visible to you: ${e.body}`
    );
  }
}

/**
 * Set a variable by path, create if not exist
 * @param path path of the variable
 * @param value value of the variable
 * @param isSecretIfNotExist if the variable does not exist, create it as secret or not (default: false)
 * @param descriptionIfNotExist if the variable does not exist, create it with this description (default: "")
 */
export async function setVariable(
  path: string,
  value: string,
  isSecretIfNotExist?: boolean,
  descriptionIfNotExist?: string
): Promise<void> {
  path = parseVariableSyntax(path) ?? path;
  const mockedApi = await getMockedApi();
  if (mockedApi) {
    mockedApi.variables[path] = value;
    return;
  }
  const workspace = getWorkspace();
  if (await VariableService.existsVariable({ workspace, path })) {
    await VariableService.updateVariable({
      workspace,
      path,
      requestBody: { value },
    });
  } else {
    await VariableService.createVariable({
      workspace,
      requestBody: {
        path,
        value,
        is_secret: isSecretIfNotExist ?? false,
        description: descriptionIfNotExist ?? "",
      },
    });
  }
}

/**
 * Build a PostgreSQL connection URL from a database resource
 * @param path - Path to the database resource
 * @returns PostgreSQL connection URL string
 */
export async function databaseUrlFromResource(path: string): Promise<string> {
  const resource = await getResource(path);
  const options = resource.options
    ? `&options=${encodeURIComponent(resource.options)}`
    : "";
  return `postgresql://${resource.user}:${resource.password}@${resource.host}:${resource.port}/${resource.dbname}?sslmode=${resource.sslmode}${options}`;
}

// TODO(gb): need to investigate more how Polars and DuckDB work in TS
// export async function polarsConnectionSettings(s3_resource_path: string | undefined): Promise<any> {
//   const workspace = getWorkspace();
//   return await HelpersService.polarsConnectionSettingsV2({
//     workspace: workspace,
// 		requestBody: {
// 			s3_resource_path: s3_resource_path
// 		}
//   });
// }

// export async function duckdbConnectionSettings(s3_resource_path: string | undefined): Promise<any> {
//   const workspace = getWorkspace();
//   return await HelpersService.duckdbConnectionSettingsV2({
//     workspace: workspace,
// 		requestBody: {
// 			s3_resource_path: s3_resource_path
// 		}
//   });
// }

/**
 * Get S3 client settings from a resource or workspace default
 * @param s3_resource_path - Path to S3 resource (uses workspace default if undefined)
 * @param workspace - Workspace to read from (defaults to the `WM_WORKSPACE` env var)
 * @returns S3 client configuration settings
 */
export async function denoS3LightClientSettings(
  s3_resource_path: string | undefined,
  workspace: string | undefined = undefined
): Promise<DenoS3LightClientSettings> {
  const s3Resource = await HelpersService.s3ResourceInfo({
    workspace: workspace ?? getWorkspace(),
    requestBody: {
      s3_resource_path:
        parseResourceSyntax(s3_resource_path) ?? s3_resource_path,
    },
  });
  let settings: DenoS3LightClientSettings = {
    ...s3Resource,
  };
  return settings;
}

/**
 * Load the content of a file stored in S3. If the s3ResourcePath is undefined, it will default to the workspace S3 resource.
 *
 * ```typescript
 * let fileContent = await wmill.loadS3FileContent(inputFile)
 * // if the file is a raw text file, it can be decoded and printed directly:
 * const text = new TextDecoder().decode(fileContentStream)
 * console.log(text);
 * ```
 *
 * @param workspace - Workspace to read from (defaults to the `WM_WORKSPACE` env var)
 */
export async function loadS3File(
  s3object: S3Object,
  s3ResourcePath: string | undefined = undefined,
  workspace: string | undefined = undefined
): Promise<Uint8Array | undefined> {
  const fileContentBlob = await loadS3FileStream(
    s3object,
    s3ResourcePath,
    workspace
  );
  if (fileContentBlob === undefined) {
    return undefined;
  }

  // we read the stream until completion and put the content in an Uint8Array
  const reader = fileContentBlob.stream().getReader();
  const chunks: Uint8Array[] = [];
  while (true) {
    const { value: chunk, done } = await reader.read();
    if (done) {
      break;
    }
    chunks.push(chunk);
  }
  let fileContentLength = 0;
  chunks.forEach((item) => {
    fileContentLength += item.length;
  });
  let fileContent = new Uint8Array(fileContentLength);
  let offset = 0;
  chunks.forEach((chunk) => {
    fileContent.set(chunk, offset);
    offset += chunk.length;
  });
  return fileContent;
}

/**
 * Load the content of a file stored in S3 as a stream. If the s3ResourcePath is undefined, it will default to the workspace S3 resource.
 *
 * ```typescript
 * let fileContentBlob = await wmill.loadS3FileStream(inputFile)
 * // if the content is plain text, the blob can be read directly:
 * console.log(await fileContentBlob.text());
 * ```
 *
 * @param workspace - Workspace to read from (defaults to the `WM_WORKSPACE` env var)
 */
export async function loadS3FileStream(
  s3object: S3Object,
  s3ResourcePath: string | undefined = undefined,
  workspace: string | undefined = undefined
): Promise<Blob | undefined> {
  let s3Obj = s3object && parseS3Object(s3object);
  let params: Record<string, string> = {};
  params["file_key"] = s3Obj.s3;
  if (s3ResourcePath !== undefined) {
    params["s3_resource_path"] = s3ResourcePath;
  }
  if (s3Obj.storage !== undefined) {
    params["storage"] = s3Obj.storage;
  }
  const queryParams = new URLSearchParams(params);
  const w = workspace ?? getWorkspace();

  // We use raw fetch here b/c OpenAPI generated client doesn't handle Blobs nicely
  const response = await fetch(
    `${OpenAPI.BASE}/w/${w}/job_helpers/download_s3_file?${queryParams}`,
    {
      method: "GET",
      headers: {
        Authorization: `Bearer ${OpenAPI.TOKEN}`,
      },
    }
  );

  // Check if the response was successful
  if (!response.ok) {
    const errorText = await response.text();
    throw new Error(
      `Failed to load S3 file: ${response.status} ${response.statusText} - ${errorText}`
    );
  }

  return response.blob();
}

/**
 * Persist a file to the S3 bucket. If the s3ResourcePath is undefined, it will default to the workspace S3 resource.
 *
 * ```typescript
 * const s3object = await writeS3File(s3Object, "Hello Windmill!")
 * const fileContentAsUtf8Str = (await s3object.toArray()).toString('utf-8')
 * console.log(fileContentAsUtf8Str)
 * ```
 *
 * @param workspace - Workspace to write to (defaults to the `WM_WORKSPACE` env var)
 */
export async function writeS3File(
  s3object: S3Object | undefined,
  fileContent: string | Blob,
  s3ResourcePath: string | undefined = undefined,
  contentType: string | undefined = undefined,
  contentDisposition: string | undefined = undefined,
  workspace: string | undefined = undefined
): Promise<S3Object> {
  let fileContentBlob: Blob;
  if (typeof fileContent === "string") {
    fileContentBlob = new Blob([fileContent as string], {
      type: "text/plain",
    });
  } else {
    fileContentBlob = fileContent as Blob;
  }

  let s3Obj = s3object && parseS3Object(s3object);

  const response = await HelpersService.fileUpload({
    workspace: workspace ?? getWorkspace(),
    fileKey: s3Obj?.s3,
    fileExtension: undefined,
    s3ResourcePath: s3ResourcePath,
    requestBody: fileContentBlob,
    storage: s3Obj?.storage,
    contentType,
    contentDisposition,
  });
  return {
    s3: response.file_key,
    ...(s3Obj?.storage && { storage: s3Obj?.storage }),
  };
}

/**
 * Permanently delete a file from S3 by key.
 *
 * ```typescript
 * await wmill.deleteS3File({ s3: "path/to/file.txt" })
 * ```
 *
 * @param s3object - S3 object identifying the file to delete (must have `s3` set)
 * @param workspace - Workspace to delete from (defaults to the `WM_WORKSPACE` env var)
 */
export async function deleteS3File(
  s3object: S3Object,
  workspace: string | undefined = undefined
): Promise<void> {
  const s3Obj = parseS3Object(s3object);
  if (!s3Obj.s3) {
    throw new Error("deleteS3File: s3 key is required");
  }
  await HelpersService.deleteS3File({
    workspace: workspace ?? getWorkspace(),
    fileKey: s3Obj.s3,
    storage: s3Obj.storage,
  });
}

/**
 * Sign S3 objects to be used by anonymous users in public apps
 * @param s3objects s3 objects to sign
 * @param expirySecs how long the signature stays valid, in seconds (default 43200 = 12h, clamped to [60, 604800])
 * @returns signed s3 objects
 */
export async function signS3Objects(
  s3objects: S3Object[],
  { expirySecs }: { expirySecs?: number } = {}
): Promise<S3Object[]> {
  const signedKeys = await AppService.signS3Objects({
    workspace: getWorkspace(),
    requestBody: {
      s3_objects: s3objects.map(parseS3Object),
      expiry_secs: expirySecs,
    },
  });
  return signedKeys;
}
/**
 * Sign S3 object to be used by anonymous users in public apps
 * @param s3object s3 object to sign
 * @param expirySecs how long the signature stays valid, in seconds (default 43200 = 12h, clamped to [60, 604800])
 * @returns signed s3 object
 */
export async function signS3Object(
  s3object: S3Object,
  { expirySecs }: { expirySecs?: number } = {}
): Promise<S3Object> {
  const [signedObject] = await signS3Objects([s3object], { expirySecs });
  return signedObject;
}

/**
 * Generate a presigned public URL for an array of S3 objects.
 * If an S3 object is not signed yet, it will be signed first.
 * @param s3Objects s3 objects to sign
 * @param expirySecs how long the signature stays valid, in seconds (default 43200 = 12h, clamped to [60, 604800])
 * @returns list of signed public URLs
 */
export async function getPresignedS3PublicUrls(
  s3Objects: S3Object[],
  { baseUrl, expirySecs }: { baseUrl?: string; expirySecs?: number } = {}
): Promise<string[]> {
  baseUrl ??= getPublicBaseUrl();

  const s3Objs = s3Objects.map(parseS3Object);

  // Sign all S3 objects that need to be signed in one go
  const s3ObjsToSign: (readonly [S3ObjectRecord, number])[] = s3Objs
    .map((s3Obj, index) => [s3Obj, index] as const)
    .filter(([s3Obj, _]) => s3Obj.presigned === undefined);
  if (s3ObjsToSign.length > 0) {
    const signedS3Objs = await signS3Objects(
      s3ObjsToSign.map(([s3Obj, _]) => s3Obj),
      { expirySecs }
    );
    for (let i = 0; i < s3ObjsToSign.length; i++) {
      const [_, originalIndex] = s3ObjsToSign[i];
      s3Objs[originalIndex] = parseS3Object(signedS3Objs[i]);
    }
  }

  const signedUrls: string[] = [];
  for (const s3Obj of s3Objs) {
    const { s3, presigned, storage = "_default_" } = s3Obj;
    const signedUrl = `${baseUrl}/api/w/${getWorkspace()}/s3_proxy/${storage}/${s3}?${presigned}`;
    signedUrls.push(signedUrl);
  }
  return signedUrls;
}

/**
 * Generate a presigned public URL for an S3 object. If the S3 object is not signed yet, it will be signed first.
 * @param s3Object s3 object to sign
 * @param expirySecs how long the signature stays valid, in seconds (default 43200 = 12h, clamped to [60, 604800])
 * @returns signed public URL
 */
export async function getPresignedS3PublicUrl(
  s3Objects: S3Object,
  { baseUrl, expirySecs }: { baseUrl?: string; expirySecs?: number } = {}
): Promise<string> {
  const [s3Object] = await getPresignedS3PublicUrls([s3Objects], {
    baseUrl,
    expirySecs,
  });
  return s3Object;
}

/**
 * Get URLs needed for resuming a flow after this step
 *
 * Send `approvalPage` to people who approve: the approval page enforces the step's
 * approval conditions (sign-in required, required groups, self-approval disabled).
 * `resume` and `cancel` are standalone capability URLs for programmatic use: whoever
 * holds one can resume or cancel the step, and the approval conditions are not checked.
 *
 * @param approver approver name
 * @param flowLevel if true, generate resume URLs for the parent flow instead of the specific step.
 *                  This allows pre-approvals that can be consumed by any later suspend step in the same flow.
 * @returns approval page UI URL (enforces approval conditions), resume and cancel API URLs
 *          (bypass approval conditions)
 */
export async function getResumeUrls(
  approver?: string,
  flowLevel?: boolean
): Promise<{
  approvalPage: string;
  resume: string;
  cancel: string;
}> {
  const nonce = Math.floor(Math.random() * 4294967295);
  const workspace = getWorkspace();
  return await JobService.getResumeUrls({
    workspace,
    resumeId: nonce,
    approver,
    flowLevel,
    id: getEnv("WM_JOB_ID") ?? "NO_JOB_ID",
  });
}

/**
 * @deprecated use getResumeUrls instead
 */
export function getResumeEndpoints(approver?: string): Promise<{
  approvalPage: string;
  resume: string;
  cancel: string;
}> {
  return getResumeUrls(approver);
}

/**
 * Get an OIDC jwt token for auth to external services (e.g: Vault, AWS) (ee only)
 * @param audience audience of the token
 * @param expiresIn Optional number of seconds until the token expires
 * @returns jwt token
 */
export async function getIdToken(
  audience: string,
  expiresIn?: number
): Promise<string> {
  const workspace = getWorkspace();
  return await OidcService.getOidcToken({
    workspace,
    audience,
    expiresIn,
  });
}

/**
 * Options for a provider's own client library that send its calls through the models
 * enabled in the workspace AI settings, with their limits, instead of an AI resource.
 * `anthropic` gives options for `@anthropic-ai/sdk`, every other provider for `openai`;
 * `library` overrides that, for Claude models on `azure_foundry`.
 * Google AI and AWS Bedrock are not served.
 * @example
 * const openai = new OpenAI(wmill.getAiSettingsConnection("openai"));
 * const anthropic = new Anthropic(wmill.getAiSettingsConnection("anthropic"));
 * const foundryClaude = new Anthropic(wmill.getAiSettingsConnection("azure_foundry", "anthropic"));
 */
export function getAiSettingsConnection<
  P extends AiSettingsProvider,
  L extends "openai" | "anthropic" = P extends "anthropic" ? "anthropic" : "openai"
>(
  provider: P,
  library?: L
): L extends "anthropic" ? AnthropicConnection : OpenAiConnection {
  return aiSettingsConnection(
    OpenAPI.BASE,
    getWorkspace(),
    `${OpenAPI.TOKEN}`,
    provider,
    library
  ) as any;
}

/**
 * The client library and options for an `AiProvider` input, whatever the runner picked: the
 * workspace models (through the AI settings, with their limits) or one of their AI resources
 * (straight to the provider). `api` is `anthropic` for Anthropic and for Claude on Azure
 * Foundry, `openai` for every other provider, so a script handles both.
 * @example
 * export async function main(llm: wmill.AiProvider, question: string) {
 *   const conn = wmill.getAiConnection(llm);
 *   if (conn.api === "anthropic") {
 *     const msg = await new Anthropic(conn.options).messages.create({
 *       model: conn.model, max_tokens: 1024, messages: [{ role: "user", content: question }],
 *     });
 *     return msg.content;
 *   }
 *   const res = await new OpenAI(conn.options).chat.completions.create({
 *     model: conn.model, messages: [{ role: "user", content: question }],
 *   });
 *   return res.choices[0].message.content;
 * }
 */
export function getAiConnection(llm: AiProvider): AiConnection {
  return aiProviderConnection(OpenAPI.BASE, getWorkspace(), `${OpenAPI.TOKEN}`, llm);
}

/**
 * `getAiSettingsConnection` laid out for the Vercel AI SDK: `@ai-sdk/anthropic` for
 * `anthropic`, `@ai-sdk/openai` for every other provider; `library` overrides that.
 * @example
 * const openai = createOpenAI(wmill.getVercelAiSettingsConnection("openai"));
 * const anthropic = createAnthropic(wmill.getVercelAiSettingsConnection("anthropic"));
 */
export function getVercelAiSettingsConnection<
  P extends AiSettingsProvider,
  L extends "openai" | "anthropic" = P extends "anthropic" ? "anthropic" : "openai"
>(
  provider: P,
  library?: L
): L extends "anthropic" ? VercelAnthropicConnection : VercelOpenAiConnection {
  return vercelConnection(getAiSettingsConnection(provider, library)) as any;
}

/**
 * `getAiSettingsConnection` laid out for LangChain: fields for `ChatAnthropic` from
 * `@langchain/anthropic` for `anthropic`, `ChatOpenAI` from `@langchain/openai` for every
 * other provider; `library` overrides that.
 * @example
 * const gpt = new ChatOpenAI({ model: "gpt-5", ...wmill.getLangchainAiSettingsConnection("openai") });
 * const claude = new ChatAnthropic({ model: "claude-sonnet-4-5", ...wmill.getLangchainAiSettingsConnection("anthropic") });
 */
export function getLangchainAiSettingsConnection<
  P extends AiSettingsProvider,
  L extends "openai" | "anthropic" = P extends "anthropic" ? "anthropic" : "openai"
>(
  provider: P,
  library?: L
): L extends "anthropic" ? LangchainAnthropicConnection : LangchainOpenAiConnection {
  return langchainConnection(getAiSettingsConnection(provider, library)) as any;
}

/**
 * Convert a base64-encoded string to Uint8Array
 * @param data - Base64-encoded string
 * @returns Decoded Uint8Array
 */
export function base64ToUint8Array(data: string): Uint8Array {
  return Uint8Array.from(atob(data), (c) => c.charCodeAt(0));
}

/**
 * Convert a Uint8Array to base64-encoded string
 * @param arrayBuffer - Uint8Array to encode
 * @returns Base64-encoded string
 */
export function uint8ArrayToBase64(arrayBuffer: Uint8Array): string {
  let base64 = "";
  const encodings =
    "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

  const bytes = new Uint8Array(arrayBuffer);
  const byteLength = bytes.byteLength;
  const byteRemainder = byteLength % 3;
  const mainLength = byteLength - byteRemainder;

  let a, b, c, d;
  let chunk;

  // Main loop deals with bytes in chunks of 3
  for (let i = 0; i < mainLength; i = i + 3) {
    // Combine the three bytes into a single integer
    chunk = (bytes[i] << 16) | (bytes[i + 1] << 8) | bytes[i + 2];

    // Use bitmasks to extract 6-bit segments from the triplet
    a = (chunk & 16515072) >> 18; // 16515072 = (2^6 - 1) << 18
    b = (chunk & 258048) >> 12; // 258048   = (2^6 - 1) << 12
    c = (chunk & 4032) >> 6; // 4032     = (2^6 - 1) << 6
    d = chunk & 63; // 63       = 2^6 - 1

    // Convert the raw binary segments to the appropriate ASCII encoding
    base64 += encodings[a] + encodings[b] + encodings[c] + encodings[d];
  }

  // Deal with the remaining bytes and padding
  if (byteRemainder == 1) {
    chunk = bytes[mainLength];

    a = (chunk & 252) >> 2; // 252 = (2^6 - 1) << 2

    // Set the 4 least significant bits to zero
    b = (chunk & 3) << 4; // 3   = 2^2 - 1

    base64 += encodings[a] + encodings[b] + "==";
  } else if (byteRemainder == 2) {
    chunk = (bytes[mainLength] << 8) | bytes[mainLength + 1];

    a = (chunk & 64512) >> 10; // 64512 = (2^6 - 1) << 10
    b = (chunk & 1008) >> 4; // 1008  = (2^6 - 1) << 4

    // Set the 2 least significant bits to zero
    c = (chunk & 15) << 2; // 15    = 2^4 - 1

    base64 += encodings[a] + encodings[b] + encodings[c] + "=";
  }

  return base64;
}

/**
 * Get email from workspace username
 * @deprecated Read the contextual variables instead: `process.env.WM_END_USER_EMAIL || process.env.WM_EMAIL`.
 * WM_END_USER_EMAIL is the email of whoever triggered the run when it came from an app, so the fallback
 * yields the app viewer inside an app and the executing user everywhere else - without an extra API call,
 * and unlike this function it also resolves viewers who are not workspace members. An app viewed
 * anonymously has no identity to report: the variable is then empty and the fallback yields the publisher.
 * @param username
 * @returns email address
 */
export async function usernameToEmail(username: string): Promise<string> {
  const workspace = getWorkspace();
  return await UserService.usernameToEmail({ username, workspace });
}

interface SlackApprovalOptions {
  slackResourcePath: string;
  channelId: string;
  message?: string;
  approver?: string;
  defaultArgsJson?: Record<string, any>;
  dynamicEnumsJson?: Record<string, any>;
  resumeButtonText?: string;
  cancelButtonText?: string;
}

interface TeamsApprovalOptions {
  teamName: string;
  channelName: string;
  message?: string;
  approver?: string;
  defaultArgsJson?: Record<string, any>;
  dynamicEnumsJson?: Record<string, any>;
}

/**
 * Sends an interactive approval request via Slack, allowing optional customization of the message, approver, and form fields.
 *
 * **[Enterprise Edition Only]** To include form fields in the Slack approval request, go to **Advanced -> Suspend -> Form**
 * and define a form. Learn more at [Windmill Documentation](https://www.windmill.dev/docs/flows/flow_approval#form).
 *
 * @param {Object} options - The configuration options for the Slack approval request.
 * @param {string} options.slackResourcePath - The path to the Slack resource in Windmill.
 * @param {string} options.channelId - The Slack channel ID where the approval request will be sent.
 * @param {string} [options.message] - Optional custom message to include in the Slack approval request.
 * @param {string} [options.approver] - Optional user ID or name of the approver for the request.
 * @param {DefaultArgs} [options.defaultArgsJson] - Optional object defining or overriding the default arguments to a form field.
 * @param {Enums} [options.dynamicEnumsJson] - Optional object overriding the enum default values of an enum form field.
 * @param {string} [options.resumeButtonText] - Optional text for the resume button.
 * @param {string} [options.cancelButtonText] - Optional text for the cancel button.
 *
 * @returns {Promise<void>} Resolves when the Slack approval request is successfully sent.
 *
 * @throws {Error} If the function is not called within a flow or flow preview.
 * @throws {Error} If the `JobService.getSlackApprovalPayload` call fails.
 *
 * **Usage Example:**
 * ```typescript
 * await requestInteractiveSlackApproval({
 *   slackResourcePath: "/u/alex/my_slack_resource",
 *   channelId: "admins-slack-channel",
 *   message: "Please approve this request",
 *   approver: "approver123",
 *   defaultArgsJson: { key1: "value1", key2: 42 },
 *   dynamicEnumsJson: { foo: ["choice1", "choice2"], bar: ["optionA", "optionB"] },
 *   resumeButtonText: "Resume",
 *   cancelButtonText: "Cancel",
 * });
 * ```
 *
 * **Note:** This function requires execution within a Windmill flow or flow preview.
 */
export async function requestInteractiveSlackApproval({
  slackResourcePath,
  channelId,
  message,
  approver,
  defaultArgsJson,
  dynamicEnumsJson,
  resumeButtonText,
  cancelButtonText,
}: SlackApprovalOptions): Promise<void> {
  const workspace = getWorkspace();
  const flowJobId = getEnv("WM_FLOW_JOB_ID");

  if (!flowJobId) {
    throw new Error(
      "You can't use this function in a standalone script or flow step preview. Please use it in a flow or a flow preview."
    );
  }

  const flowStepId = getEnv("WM_FLOW_STEP_ID");
  if (!flowStepId) {
    throw new Error("This function can only be called as a flow step");
  }

  // Only include non-empty parameters
  const params: {
    approver?: string;
    message?: string;
    slackResourcePath: string;
    channelId: string;
    flowStepId: string;
    defaultArgsJson?: string;
    dynamicEnumsJson?: string;
    resumeButtonText?: string;
    cancelButtonText?: string;
  } = {
    slackResourcePath,
    channelId,
    flowStepId,
  };

  if (message) {
    params.message = message;
  }
  if (approver) {
    params.approver = approver;
  }

  if (defaultArgsJson) {
    params.defaultArgsJson = JSON.stringify(defaultArgsJson);
  }

  if (dynamicEnumsJson) {
    params.dynamicEnumsJson = JSON.stringify(dynamicEnumsJson);
  }

  if (resumeButtonText) {
    params.resumeButtonText = resumeButtonText;
  }
  if (cancelButtonText) {
    params.cancelButtonText = cancelButtonText;
  }

  await JobService.getSlackApprovalPayload({
    workspace,
    ...params,
    id: getEnv("WM_JOB_ID") ?? "NO_JOB_ID",
  });
}

/**
 * Sends an interactive approval request via Teams, allowing optional customization of the message, approver, and form fields.
 *
 * **[Enterprise Edition Only]** To include form fields in the Teams approval request, go to **Advanced -> Suspend -> Form**
 * and define a form. Learn more at [Windmill Documentation](https://www.windmill.dev/docs/flows/flow_approval#form).
 *
 * @param {Object} options - The configuration options for the Teams approval request.
 * @param {string} options.teamName - The Teams team name where the approval request will be sent.
 * @param {string} options.channelName - The Teams channel name where the approval request will be sent.
 * @param {string} [options.message] - Optional custom message to include in the Teams approval request.
 * @param {string} [options.approver] - Optional user ID or name of the approver for the request.
 * @param {DefaultArgs} [options.defaultArgsJson] - Optional object defining or overriding the default arguments to a form field.
 * @param {Enums} [options.dynamicEnumsJson] - Optional object overriding the enum default values of an enum form field.
 *
 * @returns {Promise<void>} Resolves when the Teams approval request is successfully sent.
 *
 * @throws {Error} If the function is not called within a flow or flow preview.
 * @throws {Error} If the `JobService.getTeamsApprovalPayload` call fails.
 *
 * **Usage Example:**
 * ```typescript
 * await requestInteractiveTeamsApproval({
 *   teamName: "admins-teams",
 *   channelName: "admins-teams-channel",
 *   message: "Please approve this request",
 *   approver: "approver123",
 *   defaultArgsJson: { key1: "value1", key2: 42 },
 *   dynamicEnumsJson: { foo: ["choice1", "choice2"], bar: ["optionA", "optionB"] },
 * });
 * ```
 *
 * **Note:** This function requires execution within a Windmill flow or flow preview.
 */
export async function requestInteractiveTeamsApproval({
  teamName,
  channelName,
  message,
  approver,
  defaultArgsJson,
  dynamicEnumsJson,
}: TeamsApprovalOptions): Promise<void> {
  const workspace = getWorkspace();
  const flowJobId = getEnv("WM_FLOW_JOB_ID");

  if (!flowJobId) {
    throw new Error(
      "You can't use this function in a standalone script or flow step preview. Please use it in a flow or a flow preview."
    );
  }

  const flowStepId = getEnv("WM_FLOW_STEP_ID");
  if (!flowStepId) {
    throw new Error("This function can only be called as a flow step");
  }

  // Only include non-empty parameters
  const params: {
    approver?: string;
    message?: string;
    teamName: string;
    channelName: string;
    flowStepId: string;
    defaultArgsJson?: string;
    dynamicEnumsJson?: string;
  } = {
    teamName,
    channelName,
    flowStepId,
  };

  if (message) {
    params.message = message;
  }
  if (approver) {
    params.approver = approver;
  }

  if (defaultArgsJson) {
    params.defaultArgsJson = JSON.stringify(defaultArgsJson);
  }

  if (dynamicEnumsJson) {
    params.dynamicEnumsJson = JSON.stringify(dynamicEnumsJson);
  }

  await JobService.getTeamsApprovalPayload({
    workspace,
    ...params,
    id: getEnv("WM_JOB_ID") ?? "NO_JOB_ID",
  });
}

async function getMockedApi(): Promise<MockedApi | undefined> {
  if (mockedApi) {
    return mockedApi;
  }

  const mockedPath = getEnv("WM_MOCKED_API_FILE");

  if (mockedPath) {
    console.info("Using mocked API from", mockedPath);
  } else {
    return undefined;
  }

  try {
    const fs = await import("node:fs/promises");
    const file = await fs.readFile(mockedPath, "utf-8");
    try {
      mockedApi = JSON.parse(file) as MockedApi;
      if (!mockedApi.variables) {
        mockedApi.variables = {};
      }
      if (!mockedApi.resources) {
        mockedApi.resources = {};
      }
      return mockedApi;
    } catch {
      console.warn("Error parsing mocked API file at path", mockedPath);
    }
  } catch {
    console.warn("Error reading mocked API file at path", mockedPath);
  }
  if (!mockedApi) {
    console.warn(
      "No mocked API file path provided at env variable WM_MOCKED_API_FILE. Using empty mocked API."
    );
    mockedApi = {
      variables: {},
      resources: {},
    };
    return mockedApi;
  }
}

interface MockedApi {
  variables: Record<string, string>;
  resources: Record<string, any>;
}

function parseResourceSyntax(s: string | undefined) {
  if (s?.startsWith("$res:")) return s.substring(5);
  if (s?.startsWith("res://")) return s.substring(6);
}

function parseVariableSyntax(s: string) {
  if (s.startsWith("var://")) return s.substring(6);
}

// ── Workflow-as-Code SDK ──────────────────────────────────────────────

export class StepSuspend extends Error {
  constructor(public dispatchInfo: Record<string, any>) {
    super("__step_suspend__");
    this.name = "StepSuspend";
  }
}

/** Values `JSON.stringify` cannot represent: it omits the property holding one.
 *  The type-level half of `checkpointableResult`, which nulls them at the top
 *  level, where there is no key to omit. */
type JsonDropped =
  | ((...args: any[]) => any)
  // A class is a function too, but its type has only a construct signature.
  | (abstract new (...args: any[]) => any)
  | symbol;

/**
 * What a value looks like after the JSON round trip a checkpoint performs:
 * `Date` → string, `Map`/`Set` → `{}`, `undefined` → null, methods gone.
 * `NaN` and the infinities decode as null too, deliberately still typed
 * `number`: `number | null` everywhere costs more than that case is worth.
 *
 * Mirrors `encodeCheckpointPayload` below — keep the two in step, or `step()`
 * starts describing a value it does not return.
 */
export type Jsonified<T> =
  // `any` in, `any` out: distributing over it yields a useless union.
  0 extends 1 & T
    ? any
    : // `unknown` is the idiomatic annotation for a JSON blob, and it matches
      // no branch below — without this it would reach `never`, which is
      // assignable to everything and so hides real mismatches.
      unknown extends T
      ? unknown
      : T extends string | number | boolean | null
        ? T
        : T extends undefined | void | symbol | ((...args: any[]) => any)
          ? null
          : T extends bigint
            ? string
            : T extends { toJSON(): infer R }
              ? Jsonified<R>
              : // Neither has own enumerable entries, so both serialize to `{}`.
                T extends ReadonlyMap<any, any> | ReadonlySet<any>
                ? Record<string, never>
                : // Arrays before objects, and without an `as` clause: key
                  // remapping would drop the array/tuple shape.
                  T extends readonly any[]
                  ? { [K in keyof T]: Jsonified<T[K]> }
                  : T extends object
                    ? JsonifiedObject<T>
                    : never;

/**
 * `JSON.stringify` keeps own enumerable string keys whose value it can
 * represent. A key that can only hold an unrepresentable value is gone; one
 * that merely might becomes optional, because it can come back missing —
 * `| undefined` alone would still demand the key be there.
 */
type JsonifiedObject<T> = Flatten<
  {
    [K in keyof T as K extends symbol
      ? never
      : [Exclude<T[K], JsonDropped>] extends [never]
        ? never
        : [T[K]] extends [Exclude<T[K], JsonDropped>]
          ? K
          : never]: Jsonified<T[K]>;
  } & {
    [K in keyof T as K extends symbol
      ? never
      : [Exclude<T[K], JsonDropped>] extends [never]
        ? never
        : [T[K]] extends [Exclude<T[K], JsonDropped>]
          ? never
          : K]?: Jsonified<Exclude<T[K], JsonDropped>>;
  }
>;

/** Collapse the two halves above into one object, so hovering `Jsonified` shows
 *  a shape rather than an intersection. */
type Flatten<T> = { [K in keyof T]: T[K] };

/** Encode a checkpoint payload the way the worker wrapper does on the suspend
 *  path, so both arms record the same value for the same step. `undefined` maps
 *  to null; a bigint to its digits, which the wrapper gets instead from the
 *  `BigInt.prototype.toJSON` it installs and the SDK cannot count on. */
function encodeCheckpointPayload(payload: Record<string, any>): string {
  return JSON.stringify(payload, (_key, value) =>
    typeof value === "undefined"
      ? null
      : typeof value === "bigint"
        ? value.toString()
        : value,
  );
}

/** A whole result that `JSON.stringify` drops the key for leaves a checkpoint
 *  with no `result`, which neither the endpoint nor `WacOutput` accepts. Only
 *  the top level: nested, a dropped key is what every other bun path does. */
function checkpointableResult(value: any): any {
  return typeof value === "function" || typeof value === "symbol" ? null : value;
}

/** Put a value through the checkpoint's encoding without checkpointing it, so
 *  the paths that never persist anything still hand back the shape the ones
 *  that do would. */
function jsonRoundTrip<T>(value: T): Jsonified<T> {
  return JSON.parse(encodeCheckpointPayload({ value: checkpointableResult(value) })).value;
}

/**
 * A task function as its callers see it. A task's result always crosses a JSON
 * boundary — the child job's result is read back from the checkpoint, and the
 * v1 path reads it back from the API — so only {@link Jsonified} of it survives.
 *
 * Rebuilding the signature costs some precision TypeScript cannot preserve: a
 * generic task's type parameters instantiate at their constraints, and an
 * overloaded one keeps only its last signature. Neither survives JSON anyway.
 */
export type JsonifiedFn<T extends (...args: any[]) => Promise<any>> = (
  ...args: Parameters<T>
) => Promise<Jsonified<Awaited<ReturnType<T>>>>;

/** Re-dispatch policy for a failed task.
 *
 * Every attempt is a step of its own (`fetch`, `fetch#2`, `fetch#3`), and the
 * wait between two of them is a durable sleep, so a retrying task holds no
 * worker while it backs off.
 *
 * A workflow sleeps once per round, so tasks backing off in the same fan-out
 * wait one after another rather than together: the delay before a fan-out
 * retries is the sum of every backoff pending in it, not the longest one, and
 * it grows with both the width of the fan-out and `attempts`. Retries with no
 * `delay` all go out in a single round.
 */
export interface TaskRetry {
  /** Attempts after the first failure: `2` runs the task at most 3 times.
   *  A whole number from 0 to 100; anything else is rejected where the policy
   *  is written. */
  attempts: number;
  /** Seconds to wait before the first retry. Default 0, retry immediately.
   *  Sub-second delays are dropped — a durable sleep resolves to the second. */
  delay?: number;
  /** Applied to the delay after each attempt: 1 (the default) keeps it
   *  constant, 2 doubles it. */
  multiplier?: number;
  /** Ceiling for the delay in seconds, for a `multiplier` above 1. */
  max_delay?: number;
}

export interface TaskOptions {
  timeout?: number;
  tag?: string;
  /** Seconds during which a previous result of this task is served instead of
   *  running it again. A task written inline in the workflow is keyed on its
   *  step key (its name and call order) and the workflow's input, not on the
   *  arguments it is called with, so cache one only when whether it runs, and
   *  what it receives, follow from the workflow's input alone. A `taskScript`
   *  target is keyed on the arguments it is called with. It has no effect on a
   *  `taskFlow` target, which keeps its flow's own cache policy. */
  cache_ttl?: number;
  priority?: number;
  concurrency_limit?: number;
  concurrency_key?: string;
  concurrency_time_window_s?: number;
  retry?: TaskRetry;
}

/** The worker deserializes a sleep into a `u32` of seconds and fails the whole
 *  job on anything wider, so a delay a multiplier has run away with has to be
 *  capped here rather than sent. */
const MAX_SLEEP_SECONDS = 0xffffffff;

/** Every attempt claims its keys before the first one is dispatched, so an
 *  unbounded `attempts` is a workflow that hangs allocating rather than a very
 *  patient one. */
const MAX_RETRY_ATTEMPTS = 100;

/** Rejected where the policy is written, so a workflow fails at its first line
 *  rather than mid-run on a replay. */
function assertUsableRetry(retry: TaskRetry | undefined): void {
  if (retry === undefined) return;
  const { attempts } = retry;
  if (!Number.isInteger(attempts) || attempts < 0 || attempts > MAX_RETRY_ATTEMPTS) {
    throw new Error(
      `retry.attempts must be a whole number between 0 and ${MAX_RETRY_ATTEMPTS}, got ${attempts}`,
    );
  }
}

/** How many retries the policy asks for, defended against a value that reached
 *  `_nextStep` without going through `assertUsableRetry`. */
function retryAttempts(retry: TaskRetry | undefined): number {
  const attempts = Math.trunc(retry?.attempts ?? 0) || 0;
  return Math.min(Math.max(attempts, 0), MAX_RETRY_ATTEMPTS);
}

/** Seconds to wait before retry number `attempt` (0 is the first retry). */
function retryDelaySeconds(retry: TaskRetry, attempt: number): number {
  const base = retry.delay ?? 0;
  if (!(base > 0)) return 0;
  const grown = base * Math.pow(retry.multiplier ?? 1, attempt);
  // Clamping against the ceiling also absorbs the `Infinity` an aggressive
  // multiplier reaches within a few attempts. Floor, rather than round, so
  // sub-second delays drop the same way they do in the python client.
  const seconds = Math.floor(Math.min(retry.max_delay ?? grown, grown, MAX_SLEEP_SECONDS));
  return seconds > 0 ? seconds : 0;
}

/** A step key travels as one path segment when its URLs are minted, so it must be
 *  non-empty and free of `/` and dot segments — otherwise `waitForApproval` would
 *  accept a key `getApprovalUrls` can never address. */
function assertUsableStepKey(key: string, what: string): void {
  const k = key.trim();
  if (k === "" || k === "." || k === ".." || key.includes("/") || key.includes("\\")) {
    throw new Error(`${what} must be a non-empty step name without \`/\` or dot segments`);
  }
}

export let _workflowCtx: WorkflowCtx | null = null;
export function setWorkflowCtx(ctx: WorkflowCtx | null) {
  _workflowCtx = ctx;
  Reflect.set(globalThis, "__wmill_wf_ctx", ctx);
}

type TaskBodyScope = { run<R>(store: true, fn: () => R): R; getStore(): true | undefined };

/** Marks the async context of a task body running in its child job. A flag on
 *  the ctx cannot stand in: the workflow body keeps replaying beside the task
 *  body (`Promise.all([a(), b()])`), and its calls must still park rather than
 *  run a sibling task's body in this job. Kept on `globalThis`, like the ctx,
 *  so a bundle holding two copies of this module shares one scope. Resolved
 *  through `process.getBuiltinModule` because a `node:` import would break
 *  browser bundles of this package. */
function taskBodyScope(): TaskBodyScope | null {
  const existing = Reflect.get(globalThis, "__wmill_wf_task_body");
  if (existing !== undefined) return existing;
  let scope: TaskBodyScope | null = null;
  try {
    const AsyncLocalStorage = (globalThis as any).process?.getBuiltinModule?.("node:async_hooks")?.AsyncLocalStorage;
    if (AsyncLocalStorage) scope = new AsyncLocalStorage();
  } catch {}
  Reflect.set(globalThis, "__wmill_wf_task_body", scope);
  return scope;
}

function runTaskBody<R>(fn: () => R): R {
  const scope = taskBodyScope();
  return scope ? scope.run(true, fn) : fn();
}

function insideTaskBody(): boolean {
  return taskBodyScope()?.getStore() === true;
}

/** The ctx SDK calls dispatch through, or null where they run in place: outside
 *  a workflow, and inside a task body, which is one job and has no rounds of its
 *  own to dispatch or checkpoint a step in. */
function dispatchCtx(): WorkflowCtx | null {
  if (insideTaskBody()) return null;
  return _workflowCtx ?? Reflect.get(globalThis, "__wmill_wf_ctx");
}

function assertNotInsideTaskBody(what: string): void {
  if (insideTaskBody()) {
    throw new Error(
      `${what} cannot be called from inside a task: a task runs as a single job and cannot suspend or dispatch steps. Call it from the workflow() body instead.`,
    );
  }
}


export class WorkflowCtx {
  private completed: Record<string, any>;
  /** Null-prototype: step keys are caller-supplied, and a plain object would
   *  resolve `toString`/`constructor`/`__proto__` off `Object.prototype`. */
  private counters: Record<string, number> = Object.create(null);
  /** Every key handed out by `_allocKey`, so distinct names can't alias one key. */
  private _usedKeys = new Set<string>();
  private pending: Array<{
    name: string;
    script: string;
    args: Record<string, any>;
    key: string;
    dispatch_type: string;
    [k: string]: any;
  }> = [];
  private _suspended = false;
  /** The last suspend this ctx raised. `StepSuspend` is an `Error`, so any
   *  `catch` in the workflow body swallows it and the run would report a
   *  `complete` whose step never reached `completed_steps`. Python is immune:
   *  `_StepSuspend` derives from `BaseException`. */
  private _pendingSuspend: StepSuspend | null = null;
  /** The failure raised by the step this child round is executing. That exception
   *  *is* the round's result, so a `catch` in the body must not be able to turn it
   *  into a `complete` — the parent would then record the caught branch's value as
   *  a successful step. Boxed: the thrown value may be any falsy value. */
  private _pendingStepFailure: { error: unknown } | null = null;
  /** Failed tasks whose rejection nothing has consumed, by step key. An unawaited
   *  task is still dispatched and still fails, but nothing drives the rejecting
   *  thenable it returned. The first `.then()` on that thenable drops the entry,
   *  so what remains is only what the body never looked at. */
  private _unobservedTaskFailures = new Map<string, Error>();
  /** When set, the task matching this key executes its inner function directly */
  _executingKey: string | null;
  /** Serializes fast-path POSTs across concurrent step() calls within one
   *  workflow invocation. Wraps only the HTTP call, not fn() — so
   *  `Promise.all([step("a", fn_a), step("b", fn_b)])` still runs the two
   *  fn() bodies in parallel, only the API requests are ordered. This
   *  closes the first-write race window against `SELECT FOR UPDATE` on a
   *  not-yet-created `v2_job_status` row: two concurrent POSTs would both
   *  see None and overwrite each other's checkpoint because the helper
   *  writes the whole serialized `_checkpoint` object, not a single
   *  `completed_steps[key]`. Initialized to a resolved promise. */
  private _inlineChain: Promise<void> = Promise.resolve();

  constructor(checkpoint: Record<string, any> = {}) {
    this.completed = Object.assign(Object.create(null), checkpoint?.completed_steps ?? {});
    this._executingKey = checkpoint?._executing_key ?? null;
  }

  /** Name-based key: `double` for first call, `double_2`, `double_3` for subsequent.
   *  Suffixing alone can alias — a second `step("x")` and a first `step("x_2")` both
   *  want `x_2` — so keep bumping past keys already handed out. Allocation order is
   *  fixed by the workflow body, so replays reproduce the same keys. */
  _allocKey(name: string): string {
    let n = (this.counters[name] ?? 0) + 1;
    let key = n === 1 ? name : `${name}_${n}`;
    while (this._usedKeys.has(key)) {
      n++;
      key = `${name}_${n}`;
    }
    this.counters[name] = n;
    this._usedKeys.add(key);
    return key;
  }

  _nextStep(
    name: string,
    script: string,
    args: Record<string, any> = {},
    dispatch_type: string = "inline",
    options?: TaskOptions,
  ): PromiseLike<any> {
    this._rethrowSwallowed();
    const stepName = name || script || "step";
    const maxRetries = retryAttempts(options?.retry);

    // Claimed up front, all of them, and named off the first attempt's key: one
    // allocated later would shift the keys of the steps beside it, and a
    // `step()` named `t#2` — names are arbitrary — could alias one. Whichever is
    // allocated second is the one renamed, identically in every round.
    const baseKey = this._allocKey(stepName);
    const attemptKeys = [baseKey];
    const backoffKeys: string[] = [];
    for (let i = 0; i < maxRetries; i++) {
      backoffKeys.push(this._allocKey(`${baseKey}#retry${i + 2}`));
      attemptKeys.push(this._allocKey(`${baseKey}#${i + 2}`));
    }

    // One pass per attempt. Every attempt the checkpoint already holds is
    // decided here — a failed one either retries (moving to the next key) or is
    // handed back to the body — so the loop always ends at the first attempt
    // that has yet to run.
    for (let attempt = 0; ; attempt++) {
      const key = attemptKeys[attempt];

      if (key in this.completed) {
        const value = this.completed[key];
        if (value && typeof value === "object" && (value as any).__wmill_error) {
          if (attempt < maxRetries) {
            this._retryBackoff(backoffKeys[attempt], baseKey, options!.retry!, attempt);
            continue;
          }
          const err = taskErrorFromMarker(value, `Task '${name}' failed`);
          this._unobservedTaskFailures.set(baseKey, err);
          return { then: (_resolve: any, reject?: any) => { this._unobservedTaskFailures.delete(baseKey); if (reject) reject(err); else throw err; } } as PromiseLike<any>;
        }
        return { then: (resolve: any) => resolve(value) };
      }

      // If this is a child job executing a specific step, return null to signal
      // that the task wrapper should run the inner function directly
      if (this._executingKey === key) {
        return { then: (resolve: any) => resolve(null), _execute_directly: true } as any;
      }

      // In child job mode (_executingKey is set), non-matching uncompleted steps
      // should never resolve or throw — the matching step will throw step_complete
      // which terminates the workflow. Returning a never-resolving thenable prevents
      // race conditions where a non-matching step's StepSuspend fires before step_complete.
      if (this._executingKey !== null) {
        return { then: () => new Promise(() => {}) };
      }

      const stepInfo: any = { name: name || key, script: script || key, args, key, dispatch_type };
      if (options) {
        if (options.timeout !== undefined) stepInfo.timeout = options.timeout;
        if (options.tag !== undefined) stepInfo.tag = options.tag;
        if (options.cache_ttl !== undefined) stepInfo.cache_ttl = options.cache_ttl;
        if (options.priority !== undefined) stepInfo.priority = options.priority;
        if (options.concurrency_limit !== undefined) stepInfo.concurrent_limit = options.concurrency_limit;
        if (options.concurrency_key !== undefined) stepInfo.concurrency_key = options.concurrency_key;
        if (options.concurrency_time_window_s !== undefined) stepInfo.concurrency_time_window_s = options.concurrency_time_window_s;
      }
      this.pending.push(stepInfo);
      return {
        then: (): never => {
          // Only the first .then() call throws with all accumulated steps.
          // Subsequent calls (e.g. from Promise.all resolving other thenables)
          // also throw (they'll be caught by the same handler).
          if (this._suspended) return new Promise(() => {}) as never;
          this._suspended = true;
          const steps = [...this.pending];
          this.pending = [];
          const names = steps.map(s => s.name).join(", ");
          console.log(`\n--- WAC: ${names} ---`);
          this._raiseSuspend({
            mode: steps.length > 1 ? "parallel" : "sequential",
            steps,
          });
        },
      };
    }
  }

  /** Wait out the backoff between two attempts of a retried task, as a durable
   *  sleep, and return once there is nothing to wait for — no delay configured,
   *  or the sleep already in the checkpoint.
   *
   *  Raises where it stands, the way `_sleep` does, rather than handing back a
   *  thenable: a task call the body never awaits is still dispatched (the runner
   *  flushes `pending`), so a backoff that only fired when awaited would drop
   *  the retry and let the round report the workflow complete. */
  private _retryBackoff(key: string, baseKey: string, retry: TaskRetry, attempt: number): void {
    const seconds = retryDelaySeconds(retry, attempt);
    if (seconds < 1) return;
    if (key in this.completed) return;
    // Child mode never raises: the parent dispatched this child only after its
    // own round had slept, so the loop moves on to the attempt being executed.
    if (this._executingKey !== null) return;
    console.log(`\n--- WAC: sleep(${key}, ${seconds}s) before retrying ${baseKey} ---`);
    this._raiseSuspend({ mode: "sleep", key, seconds, steps: [] });
  }
  /** Return and clear any pending (unawaited) steps. */
  _flushPending(): Array<{ name: string; script: string; args: Record<string, any>; key: string; dispatch_type: string }> {
    const steps = [...this.pending];
    this.pending = [];
    return steps;
  }

  _waitForApproval(options?: {
    timeout?: number;
    form?: object;
    selfApproval?: boolean;
    key?: string;
    skin?: "detailed" | "minimal";
    description?: string | object;
  }): PromiseLike<{ value: any; approver: string; approved: boolean }> {
    this._rethrowSwallowed();
    if (options?.key !== undefined) assertUsableStepKey(options.key, "waitForApproval key");
    const key = this._allocKey(options?.key || "approval");

    // An explicit key is an identifier callers mint URLs against, so silently
    // renaming a duplicate to `<key>_2` would hand them a URL for the *first*
    // step — which then fails with "resume request already sent" and parks the
    // workflow until timeout. Unnamed approvals keep auto-numbering.
    if (options?.key && key !== options.key) {
      throw new Error(
        `WAC step key "${options.key}" is already used in this workflow. ` +
          `Give each waitForApproval() its own key so getApprovalUrls() can address it.`,
      );
    }

    if (key in this.completed) {
      const value = this.completed[key];
      return { then: (resolve: any) => resolve(value) };
    }

    // In child job mode, return never-resolving thenable (same as _nextStep)
    if (this._executingKey !== null) {
      return { then: () => new Promise(() => {}) };
    }

    // Throw immediately — approval is always a blocking step
    console.log(`\n--- WAC: approval(${key}) ---`);
    this._raiseSuspend({
      mode: "approval",
      key,
      timeout: options?.timeout ?? 1800,
      form: options?.form,
      self_approval_disabled: !(options?.selfApproval ?? true),
      skin: options?.skin,
      description: options?.description,
      steps: [],
    });
  }

  _sleep(seconds: number): PromiseLike<void> {
    this._rethrowSwallowed();
    const key = this._allocKey("sleep");

    if (key in this.completed) {
      return { then: (resolve: any) => resolve(undefined) };
    }

    if (this._executingKey !== null) {
      return { then: () => new Promise(() => {}) };
    }

    console.log(`\n--- WAC: sleep(${key}, ${seconds}s) ---`);
    this._raiseSuspend({
      mode: "sleep",
      key,
      seconds: Math.max(1, Math.round(seconds)),
      steps: [],
    });
  }

  async _runInlineStep<T>(name: string, fn: () => T | Promise<T>): Promise<T> {
    this._rethrowSwallowed();
    const key = this._allocKey(name || "step");

    if (key in this.completed) {
      const value = this.completed[key];
      if (value && typeof value === "object" && (value as any).__wmill_error) {
        throw taskErrorFromMarker(value, `Step '${name}' failed`);
      }
      return value as T;
    }

    if (this._executingKey !== null) {
      return new Promise(() => {});
    }

    console.log(`\n--- WAC: ${key} ---`);
    const startedAt = new Date().toISOString();
    console.log(`WM_WAC_STEP: ${JSON.stringify({ key, started_at: startedAt })}`);
    const t0 = Date.now();
    // A thrown step still has to reach `completed_steps`, or a replay with
    // `_executingKey` set finds nothing recorded and parks forever on the
    // never-resolving promise above. A nested StepSuspend is control flow,
    // not a step failure.
    let result: T;
    let errored = false;
    try {
      result = await fn();
    } catch (e) {
      if (isSuspendSignal(e, StepSuspend)) throw e;
      errored = true;
      result = stepErrorMarker(key, e) as any;
      // The failure is reported as a value from here on, so nothing else prints
      // the stack. Without this a step that throws and is never caught leaves a
      // job log whose deepest frame is inside this client.
      console.log(`--- WAC: ${key} failed ---`);
      // Only from the marker, which already coerced the thrown value once and
      // survived it. Reaching for `e` again here would re-run the coercion that
      // `stepErrorMarker` guards, and throw out of this catch before the failure
      // is ever checkpointed.
      console.log(
        (result as any)?.result?.error?.stack ?? (result as any)?.message ?? "step failed",
      );
    }
    const durationMs = Date.now() - t0;

    // Fast path: POST the delta to the new per-job API endpoint and return the
    // result directly so the workflow subprocess continues into the next step()
    // without unwinding. Concurrent step() calls (e.g. inside Promise.all) run
    // their fn() bodies in parallel, then serialize the API POSTs via a
    // per-ctx promise chain (`this._inlineChain`). Serializing the POSTs is
    // required because the backend helper writes the whole serialized
    // `_checkpoint` object per call, and two concurrent writes against a
    // not-yet-created `v2_job_status` row would both see None under
    // `SELECT FOR UPDATE` and overwrite each other.
    //
    // On any failure — network, auth, timeout, source-hash mismatch, old
    // backend without the endpoint — fall through to throwing StepSuspend so
    // the worker takes the legacy suspend-and-replay path. Gated by
    // WM_WAC_INLINE_FAST_PATH (default on) so the old behavior stays
    // reachable for A/B testing and rollback.
    const fastPathFlagRaw = (getEnv("WM_WAC_INLINE_FAST_PATH") ?? "1").trim().toLowerCase();
    const fastPathEnabled =
      fastPathFlagRaw !== "0" &&
      fastPathFlagRaw !== "false" &&
      fastPathFlagRaw !== "off" &&
      fastPathFlagRaw !== "no";
    const jobId = getEnv("WM_JOB_ID");
    const workspace = getEnv("WM_WORKSPACE");
    let payload: string | undefined;
    let checkpointed: any;
    if (fastPathEnabled && jobId && workspace && OpenAPI.BASE && OpenAPI.TOKEN) {
      try {
        payload = encodeCheckpointPayload({
          key,
          result: checkpointableResult(result),
          started_at: startedAt,
          duration_ms: durationMs,
        });
        checkpointed = JSON.parse(payload).result;
      } catch (e) {
        // Circular reference or a throwing toJSON. The wrapper on the suspend
        // path uses the same replacer and fails the same way, so falling
        // through keeps the failure where it was before the fast path existed.
        console.log(
          `WAC v2 inline fast path could not serialize key ${key}, falling back to suspend: ${e}`,
        );
      }
    }
    if (payload !== undefined) {
      const body = payload;
      const chainTail = this._inlineChain.then(async () => {
        const ctrl = new AbortController();
        const t = setTimeout(() => ctrl.abort(), 10_000);
        try {
          const resp = await fetch(
            `${OpenAPI.BASE}/w/${workspace}/jobs/wac/inline_checkpoint/${jobId}`,
            {
              method: "POST",
              headers: {
                "Content-Type": "application/json",
                Authorization: `Bearer ${OpenAPI.TOKEN}`,
              },
              body,
              signal: ctrl.signal,
            },
          );
          if (!resp.ok) {
            throw new Error(`inline_checkpoint API ${resp.status}`);
          }
          if (!errored) return undefined;
          // The backend normalizes the failure before storing it, and hands
          // back what it stored. Throwing from that, not from the marker posted
          // above, is what makes this round and every replay read the same
          // record even if the two sides ever disagree about how to build one.
          //
          // A backend predating the echo answers without a JSON body; the
          // caller then falls back to the round trip of what it posted. A JSON
          // body we cannot read is different: the normalized record may already
          // be committed and we do not know what it says, so let this reject
          // and take the suspend path, where the next round reads whatever the
          // backend actually stored.
          if (!(resp.headers.get("content-type") ?? "").includes("json")) {
            return undefined;
          }
          return (await resp.json())?.failure;
        } finally {
          clearTimeout(t);
        }
      });
      // Swallow chain errors so a past failure does not poison future awaits.
      this._inlineChain = chainTail.catch(() => {});
      let fastPathOk = false;
      let storedFailure: any;
      try {
        storedFailure = await chainTail;
        fastPathOk = true;
      } catch (e) {
        console.log(
          `WAC v2 inline fast path failed for key ${key}, falling back to suspend: ${e}`,
        );
        // fall through to the legacy suspend path below
      }
      if (fastPathOk) {
        // Throw what a replay would rebuild from the record, never the
        // original: a replay cannot reconstruct the original type, so throwing
        // it here would match `e instanceof TypeError` on this run and miss on
        // the next. Nothing is attached to `cause` for the same reason — the
        // stack a replay can still show is in `result.error.stack`.
        if (errored) {
          // `checkpointed`, not `result`: against a backend with no echo the
          // fallback still has to be what the checkpoint holds, or an `extra`
          // carrying a Date reads as a Date now and as its ISO string on every
          // replay — the divergence the success path below already avoids.
          throw taskErrorFromMarker(storedFailure ?? checkpointed, `Step '${name}' failed`);
        }
        // Return the round trip of what was checkpointed, never the in-memory
        // value: handing back the live object would let the round that ran the
        // body branch on a type — Date, Map — that no replay of it ever sees.
        return checkpointed as T;
      }
    }

    this._raiseSuspend({ mode: "inline_checkpoint", steps: [], key, result: checkpointableResult(result), started_at: startedAt, duration_ms: durationMs });
  }

  /** Raise a suspend, parking it so a body that catches it cannot make it
   *  vanish. Every suspend raised for this ctx must go through here. */
  _raiseSuspend(dispatchInfo: Record<string, any>): never {
    const suspend = new StepSuspend(dispatchInfo);
    this._pendingSuspend = suspend;
    throw suspend;
  }

  /** Park then raise the executing step's failure. Child mode only — in a parent
   *  round a task failure is an ordinary `TaskError` the body may handle. */
  _raiseStepFailure(error: unknown): never {
    this._pendingStepFailure = { error };
    throw error;
  }

  /** Re-throw a swallowed suspend or step failure at the next SDK call. It
   *  happened before whatever the body is doing now, so it wins: the run is
   *  unwinding either way and everything after it re-runs on the replay. Left
   *  set, so a body that catches in a loop can't swallow it a second time. */
  private _rethrowSwallowed(): void {
    if (this._pendingStepFailure) throw this._pendingStepFailure.error;
    if (this._pendingSuspend) throw this._pendingSuspend;
  }

  /** Hand the runner a suspend the workflow body caught and swallowed, so it is
   *  honoured instead of silently turning into a `complete`. Returns null when
   *  the suspend propagated normally. */
  _takePendingSuspend(): StepSuspend | null {
    const s = this._pendingSuspend;
    this._pendingSuspend = null;
    return s;
  }

  /** Same for the executing step's failure, so the runner can fail the child job. */
  _takePendingStepFailure(): { error: unknown } | null {
    const f = this._pendingStepFailure;
    this._pendingStepFailure = null;
    return f;
  }

  /** Report the task failures the body never looked at, and forget them. Which
   *  rounds may call this is the runner's constraint, stated where it is enforced. */
  _warnUnobservedTaskFailures(): void {
    // A child round replays the body just to reach one step, so the failures it
    // re-registers from the checkpoint are the parent round's to report.
    if (this._executingKey !== null) return;
    for (const [key, err] of this._unobservedTaskFailures) {
      // stdout, like every other `--- WAC:` marker: the two streams are merged
      // without preserving order, so a warning on stderr floats away from them.
      console.log(
        `\n--- WAC: task '${key}' failed but was never awaited, so the workflow result does not reflect it: ${err.message} ---`,
      );
    }
    this._unobservedTaskFailures.clear();
  }
}

export async function sleep(seconds: number): Promise<void> {
  const ctx = dispatchCtx();
  if (ctx) {
    return ctx._sleep(seconds) as Promise<void>;
  }
  // Outside a workflow, or inside a task body, just wait locally
  await new Promise((r) => setTimeout(r, seconds * 1000));
}

/**
 * Execute `fn` inline and checkpoint the result. On replay the cached value is
 * returned without re-executing `fn`.
 *
 * `fn`'s result is encoded as JSON and decoded back before it is returned, so
 * the round that runs the body sees the same types every replay sees: a `Date`
 * comes back as a string, a `Map` as `{}`. {@link Jsonified} is that shape.
 *
 * Called from inside a task body, `fn` runs in place and nothing is
 * checkpointed: a task is a single job and is never replayed.
 */
export async function step<T>(
  name: string,
  fn: () => T | Promise<T>,
): Promise<Jsonified<Awaited<T>>> {
  const ctx = dispatchCtx();
  if (ctx) {
    return ctx._runInlineStep(name, fn) as Promise<Jsonified<Awaited<T>>>;
  }
  // Outside a workflow nothing is checkpointed, but round-trip anyway: running
  // the script locally must not hand back a shape a deployed run never sees.
  return jsonRoundTrip(await fn());
}

/**
 * Wrap an async function as a workflow task.
 *
 * @example
 * const extract_data = task(async (url: string) => { ... });
 * const run_external = task("f/external_script", async (x: number) => { ... });
 * const call_api = task(fetchOrders, { retry: { attempts: 3, delay: 30, multiplier: 2 } });
 *
 * Inside a `workflow()`, calling a task dispatches it as a step.
 * Outside a workflow, or called from inside another task, the function body
 * executes directly and {@link TaskOptions} — retry included — does not apply:
 * a task runs as a single job, so the tasks it calls run in that same job.
 *
 * A task runs as its own job, so its result is always encoded as JSON and
 * decoded back before the caller sees it: a `Date` comes back as a string, a
 * `Map` as `{}`. {@link JsonifiedFn} is that shape.
 */
export function task<T extends (...args: any[]) => Promise<any>>(
  fnOrPath: T | string,
  maybeFnOrOptions?: T | TaskOptions,
  maybeOptions?: TaskOptions,
): JsonifiedFn<T> {
  let fn: T;
  let taskPath: string | undefined;
  let taskOptions: TaskOptions | undefined;

  if (typeof fnOrPath === "string") {
    taskPath = fnOrPath;
    fn = maybeFnOrOptions as T;
    taskOptions = maybeOptions;
  } else {
    fn = fnOrPath;
    taskOptions = maybeFnOrOptions as TaskOptions | undefined;
  }

  assertUsableRetry(taskOptions?.retry);

  const taskName = fn.name || taskPath || "";

  // NOT async — in workflow context we return the thenable directly so that
  // unawaited task calls leave the step in ctx.pending (for _flushPending).
  // An async wrapper would auto-resolve the thenable in a microtask, calling
  // .then() which throws StepSuspend and empties pending before the caller
  // can flush.
  const wrapper = function (...args: any[]) {
    const ctx = dispatchCtx();
    if (ctx) {
      // Inside a workflow with checkpoint/replay context — dispatch as step
      const script = taskPath ?? taskName;
      const paramNames = getParamNames(fn);
      const kwargs: Record<string, any> = {};
      for (let i = 0; i < args.length; i++) {
        if (paramNames[i]) {
          kwargs[paramNames[i]] = args[i];
        } else {
          kwargs[`arg${i}`] = args[i];
        }
      }
      const stepResult = ctx._nextStep(taskName, script, kwargs, "inline", taskOptions);
      // If this step should execute directly (child job mode), run the inner function
      // and throw StepSuspend with mode "step_complete" to signal that we're done
      if ((stepResult as any)?._execute_directly) {
        return (async () => {
          let result: any;
          try {
            result = await runTaskBody(() => fn(...args));
          } catch (e) {
            if (isSuspendSignal(e, StepSuspend)) throw e;
            ctx._raiseStepFailure(e);
          }
          ctx._raiseSuspend({ mode: "step_complete", steps: [], result: checkpointableResult(result) });
        })();
      }
      return stepResult;
    } else if (!insideTaskBody() && getEnv("WM_JOB_ID") && !getEnv("WM_FLOW_JOB_ID")) {
      // Inside a Windmill root job without checkpoint context — v1 HTTP dispatch
      // WM_FLOW_JOB_ID is set on child jobs, so we skip dispatch for those
      return (async () => {
        const paramNames = getParamNames(fn);
        const kwargs: Record<string, any> = {};
        args.forEach((x, i) => (kwargs[paramNames[i] || `arg${i}`] = x));
        let req = await fetch(
          `${OpenAPI.BASE}/w/${getWorkspace()}/jobs/run/workflow_as_code/${getEnv(
            "WM_JOB_ID"
          )}/${taskName}`,
          {
            method: "POST",
            headers: {
              "Content-Type": "application/json",
              Authorization: `Bearer ${getEnv("WM_TOKEN")}`,
            },
            body: JSON.stringify({ args: kwargs }),
          }
        );
        let jobId = await req.text();
        console.log(`Started task ${taskName} as job ${jobId}`);
        let r = await waitJob(jobId);
        console.log(`Task ${taskName} (${jobId}) completed`);
        return r;
      })();
    } else {
      // Standalone — execute directly, but round-trip the result: a task's
      // value crosses JSON in every other path, so a local run must agree.
      return Promise.resolve(fn(...args)).then(jsonRoundTrip);
    }
  } as unknown as JsonifiedFn<T>;

  Object.defineProperty(wrapper, "name", { value: taskName });
  (wrapper as any)._is_task = true;
  (wrapper as any)._task_path = taskPath;
  return wrapper;
}

/**
 * Create a task that dispatches to a separate Windmill script.
 *
 * @example
 * const extract = taskScript("f/data/extract");
 * // inside workflow: await extract({ url: "https://..." })
 */
export function taskScript(path: string, options?: TaskOptions): (...args: any[]) => PromiseLike<any> {
  assertUsableRetry(options?.retry);
  const name = path.split("/").pop() || path;
  const wrapper = function (...args: any[]) {
    assertNotInsideTaskBody(`taskScript("${path}")`);
    const ctx = dispatchCtx();
    if (ctx) {
      const kwargs = args.length === 1 && typeof args[0] === "object" && args[0] !== null
        ? args[0]
        : args.reduce((acc, v, i) => { acc[`arg${i}`] = v; return acc; }, {} as Record<string, any>);
      return ctx._nextStep(name, path, kwargs, "script", options);
    }
    throw new Error(`taskScript("${path}") can only be called inside a workflow()`);
  };
  Object.defineProperty(wrapper, "name", { value: name });
  (wrapper as any)._is_task = true;
  (wrapper as any)._task_path = path;
  return wrapper;
}

/**
 * Create a task that dispatches to a separate Windmill flow.
 *
 * @example
 * const pipeline = taskFlow("f/etl/pipeline");
 * // inside workflow: await pipeline({ input: data })
 */
export function taskFlow(path: string, options?: TaskOptions): (...args: any[]) => PromiseLike<any> {
  assertUsableRetry(options?.retry);
  const name = path.split("/").pop() || path;
  const wrapper = function (...args: any[]) {
    assertNotInsideTaskBody(`taskFlow("${path}")`);
    const ctx = dispatchCtx();
    if (ctx) {
      const kwargs = args.length === 1 && typeof args[0] === "object" && args[0] !== null
        ? args[0]
        : args.reduce((acc, v, i) => { acc[`arg${i}`] = v; return acc; }, {} as Record<string, any>);
      return ctx._nextStep(name, path, kwargs, "flow", options);
    }
    throw new Error(`taskFlow("${path}") can only be called inside a workflow()`);
  };
  Object.defineProperty(wrapper, "name", { value: name });
  (wrapper as any)._is_task = true;
  (wrapper as any)._task_path = path;
  return wrapper;
}

/**
 * Mark an async function as a workflow-as-code entry point.
 *
 * The function must be **deterministic**: given the same inputs it must call
 * tasks in the same order on every replay. Branching on task results is fine
 * (results are replayed from checkpoint), but branching on external state
 * (current time, random values, external API calls) must use `step()` to
 * checkpoint the value so replays see the same result.
 */
export function workflow<T>(fn: (...args: any[]) => Promise<T>) {
  (fn as any)._is_workflow = true;
  return fn;
}

/**
 * Suspend the workflow and wait for an external approval.
 *
 * Pass `key` to name the step, then `getApprovalUrls(key)` yields the URLs that
 * resume exactly this approval — route them through your own channel. Without a
 * key the steps are named `approval`, `approval_2`, ...
 *
 * `skin: "minimal"` shows approvers only the request (form and approve/reject)
 * instead of the detailed page with the workflow's details. `description` is
 * shown above the form: a string, or a rich value such as `{ markdown: "..." }`.
 *
 * @example
 * const urls = await step("urls", () => getApprovalUrls("manager"));
 * await step("notify", () => sendEmail(urls.resume, urls.cancel));
 * const { value, approver } = await waitForApproval({ key: "manager", timeout: 3600 });
 */
export function waitForApproval(options?: {
  timeout?: number;
  form?: object;
  selfApproval?: boolean;
  key?: string;
  skin?: "detailed" | "minimal";
  description?: string | object;
}): PromiseLike<{ value: any; approver: string; approved: boolean }> {
  assertNotInsideTaskBody("waitForApproval()");
  const ctx = dispatchCtx();
  if (!ctx) {
    throw new Error("waitForApproval can only be called inside a workflow()");
  }
  return ctx._waitForApproval(options);
}

/**
 * Resume/cancel/approval-page URLs bound to one `waitForApproval` step.
 *
 * Unlike `getResumeUrls()`, which signs a random nonce, these address the very
 * `resume_job` record the step's built-in approval buttons use, so they are
 * stable across replays and safe to embed in a custom notification.
 *
 * `stepKey` must match the `key` given to `waitForApproval`. Keys must be unique
 * within a workflow; reusing one throws rather than silently renaming it. The URL
 * only resumes while that step is awaiting approval; used at any other moment it is
 * rejected rather than banking a row a different approval would consume. Send it
 * ahead of time — approvers just cannot act before the workflow reaches the step.
 *
 * `resume` and `cancel` are step-bound; `approvalPage` is not — it opens the job's
 * approval page, which acts on whichever approval is pending when it is used.
 *
 * Only `approvalPage` enforces the step's approval conditions (e.g. `selfApproval:
 * false`). `resume` and `cancel` are standalone capability URLs: whoever holds one
 * can resume or cancel the step. When the step sets approval conditions, send
 * `approvalPage` to approvers instead (the example below assumes none).
 *
 * @example
 * const urls = await step("urls", () => getApprovalUrls("manager"));
 * await step("notify", () => sendEmail(urls.resume, urls.cancel));
 * await waitForApproval({ key: "manager" });
 */
export async function getApprovalUrls(
  stepKey: string = "approval",
  approver?: string
): Promise<{
  approvalPage: string;
  resume: string;
  cancel: string;
}> {
  assertUsableStepKey(stepKey, "getApprovalUrls stepKey");
  const workspace = getWorkspace();
  return await JobService.getWacApprovalUrls({
    workspace,
    stepKey,
    approver,
    id: getEnv("WM_JOB_ID") ?? "NO_JOB_ID",
  });
}

/**
 * Process items in parallel with optional concurrency control.
 *
 * Each item is processed by calling `fn(item)`, which should be a task().
 * Items are dispatched in batches of `concurrency` (default: all at once).
 *
 * @example
 * const process = task(async (item: string) => { ... });
 * const results = await parallel(items, process, { concurrency: 5 });
 */
export async function parallel<T, R>(
  items: T[],
  fn: (item: T) => PromiseLike<R> | R,
  options?: { concurrency?: number },
): Promise<R[]> {
  const concurrency = options?.concurrency ?? items.length;
  if (concurrency <= 0 || items.length === 0) return [];
  const results: R[] = [];
  for (let i = 0; i < items.length; i += concurrency) {
    const batch = items.slice(i, i + concurrency);
    const batchResults = await Promise.all(batch.map((item) => fn(item)));
    results.push(...batchResults);
  }
  return results;
}

/**
 * Commit Kafka offsets for a trigger with auto_commit disabled.
 * @param triggerPath - Path to the Kafka trigger (from event.wm_trigger.trigger_path)
 * @param topic - Kafka topic name (from event.topic)
 * @param partition - Partition number (from event.partition)
 * @param offset - Message offset to commit (from event.offset)
 */
export async function commitKafkaOffsets(
  triggerPath: string,
  topic: string,
  partition: number,
  offset: number,
): Promise<void> {
  const workspace = getWorkspace();
  await KafkaTriggerService.commitKafkaOffsets({
    workspace,
    path: triggerPath,
    requestBody: { topic, partition, offset },
  });
}

