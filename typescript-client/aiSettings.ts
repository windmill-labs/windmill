// Google AI is left out: the proxy serves it on its own route, which retries on top of the
// library's retries and translates only `chat/completions`. Bedrock goes only through its
// own SDK. TypeSafe and Cloudflare serve decision models only.
const AI_SETTINGS_PROVIDERS = [
  "openai",
  "azure_openai",
  "azure_foundry",
  "anthropic",
  "mistral",
  "deepseek",
  "groq",
  "openrouter",
  "togetherai",
  "customai",
] as const;

/** Provider kinds a script can reach through the workspace AI settings. */
export type AiSettingsProvider = (typeof AI_SETTINGS_PROVIDERS)[number];

/** Options for the `openai` package's client (`new OpenAI(...)`). */
export type OpenAiConnection = {
  baseURL: string;
  apiKey: string;
  defaultHeaders: Record<string, string>;
};

/** Options for the `@anthropic-ai/sdk` package's client (`new Anthropic(...)`). */
export type AnthropicConnection = {
  baseURL: string;
  authToken: string;
  apiKey: null;
  defaultHeaders: Record<string, string>;
};

// A const rather than a function declaration keeps it out of the generated SDK reference,
// which lists every `export function` of this directory: scripts call `getAiSettingsConnection`.
export const aiSettingsConnection = (
  apiBase: string,
  workspace: string,
  token: string,
  provider: AiSettingsProvider,
  library: "openai" | "anthropic" = provider === "anthropic" ? "anthropic" : "openai"
): OpenAiConnection | AnthropicConnection => {
  if (!AI_SETTINGS_PROVIDERS.includes(provider)) {
    throw new Error(
      `${provider} can't be used through the AI settings: use one of ${AI_SETTINGS_PROVIDERS.join(", ")}, or an AI resource`
    );
  }
  const baseURL = `${apiBase}/w/${workspace}/ai/proxy`;
  const defaultHeaders = {
    "X-Provider": provider,
    "x-windmill-ai-settings": "sdk",
  };
  if (library === "anthropic") {
    // `authToken` is sent as `Authorization: Bearer`, which Windmill authenticates;
    // a null `apiKey` keeps ANTHROPIC_API_KEY from adding an `x-api-key`.
    return { baseURL, authToken: token, apiKey: null, defaultHeaders };
  }
  return { baseURL, apiKey: token, defaultHeaders };
}

/**
 * A script input filled with the AI provider picker: the runner picks a provider, the workspace
 * models or one of their AI resources, and a model.
 */
export type AiProvider = {
  kind: string;
  /** `"$ai_settings"` for the workspace models, else the picked AI resource's contents. */
  resource: string | Record<string, any>;
  model: string;
  reasoning_effort?: string;
};

/** Options for `new Anthropic(...)` that send an AI resource's own key. */
export type AnthropicKeyConnection = {
  baseURL: string;
  apiKey: string;
  defaultHeaders: Record<string, string>;
};

type ClientConnection =
  | { api: "openai"; options: OpenAiConnection }
  | { api: "anthropic"; options: AnthropicConnection | AnthropicKeyConnection };

/** Which client library the picked provider speaks, the options for it, and the picked model. */
export type AiConnection = ClientConnection & { model: string };

const PROVIDER_BASE_URLS: Record<string, string> = {
  openai: "https://api.openai.com/v1",
  anthropic: "https://api.anthropic.com",
  mistral: "https://api.mistral.ai/v1",
  deepseek: "https://api.deepseek.com/v1",
  groq: "https://api.groq.com/openai/v1",
  openrouter: "https://openrouter.ai/api/v1",
  togetherai: "https://api.together.xyz/v1",
  googleai: "https://generativelanguage.googleapis.com/v1beta",
};

// Mirrors `is_azure_endpoint`, `build_azure_openai_url` and `azure_foundry_root` in
// `backend/windmill-ai/src/ai_providers.rs`. Instance settings (the Azure base path, extra headers)
// aren't visible here, so a resource relying on them behaves differently than in an agent step.
const AZURE_HOST_SUFFIXES = [".azure.com", ".azure.us", ".azure.cn", ".azure-api.net", ".azure-api.us", ".azure-api.cn"];
const AZURE_DEPLOYMENTS = "/openai/deployments";

const isAzureEndpoint = (url: string): boolean => {
  let host = "";
  try {
    host = new URL(url).hostname.replace(/\.$/, "").toLowerCase();
  } catch {}
  return (
    AZURE_HOST_SUFFIXES.some((s) => host.endsWith(s)) ||
    url.toLowerCase().includes(AZURE_DEPLOYMENTS)
  );
};

const azureOpenAiBase = (url: string): string => {
  const base = url.replace(/\/+$/, "");
  const deployments = base.toLowerCase().indexOf(AZURE_DEPLOYMENTS);
  if (base.endsWith("/openai/v1")) return base;
  if (base.endsWith("/openai")) return `${base}/v1`;
  if (deployments !== -1) return `${base.slice(0, deployments)}/openai/v1`;
  if (!base.split("://").pop()!.includes("/")) return `${base}/openai/v1`;
  return base;
};

const azureFoundryRoot = (url: string): string => {
  const base = url.replace(/\/+$/, "");
  const deployments = base.toLowerCase().indexOf(AZURE_DEPLOYMENTS);
  if (deployments !== -1) return base.slice(0, deployments);
  for (const suffix of ["/openai/v1", "/anthropic/v1", "/openai", "/anthropic", "/models"]) {
    if (base.endsWith(suffix)) return base.slice(0, -suffix.length).replace(/\/+$/, "");
  }
  return base;
};

const isClaude = (model: string) => model.toLowerCase().startsWith("claude");

const resourceConnection = (kind: string, model: string, resource: Record<string, any>): ClientConnection => {
  // Some hub resource types (anthropic, mistral, azure_openai) camel-case these, as agent steps accept.
  const r: Record<string, any> = {
    ...resource,
    api_key: resource.api_key || resource.apiKey,
    base_url: resource.base_url || resource.baseUrl,
  };
  if (!r.api_key) {
    throw new Error(
      `This ${kind} resource has no API key: scripts can't use federated, OAuth or Bedrock resources, nor an endpoint without a key; use the workspace models or a resource with a key`
    );
  }
  if (kind.startsWith("azure_") && String(r.api_key).trim() === "ms_entraid") {
    throw new Error(
      `This ${kind} resource authenticates with an Azure workload identity, which scripts can't use: use the workspace models or a resource with a key`
    );
  }
  if (r.platform && r.platform !== "standard") {
    throw new Error(`Scripts can't use a ${kind} resource on ${r.platform}: use a resource on the provider's own API`);
  }
  if (r.request_overrides && Object.keys(r.request_overrides).length > 0) {
    throw new Error(
      "This resource rewrites requests (request_overrides), which scripts don't apply: use the workspace models or a resource without overrides"
    );
  }
  const apiKey: string = r.api_key;
  const headers: Record<string, string> = {
    ...(r.organization_id ? { "OpenAI-Organization": r.organization_id } : {}),
    ...(r.headers ?? {}),
  };
  const baseUrl: string | undefined = r.base_url || PROVIDER_BASE_URLS[kind];
  // Azure's `/openai/v1` takes the key as the library's bearer token, as Microsoft documents
  // for the plain OpenAI client: an `api-key` header would only send it twice.
  const openai = (baseURL: string): ClientConnection => ({
    api: "openai",
    options: { baseURL, apiKey, defaultHeaders: headers },
  });
  switch (kind) {
    case "anthropic":
      // The SDK adds `/v1`, which a resource may already carry.
      return {
        api: "anthropic",
        options: { baseURL: baseUrl!.replace(/\/+$/, "").replace(/\/v1$/, ""), apiKey, defaultHeaders: headers },
      };
    case "azure_foundry":
    case "azure_openai":
      if (!r.base_url) throw new Error(`A ${kind} resource needs a base URL`);
      if (kind === "azure_foundry" && isClaude(model)) {
        return {
          api: "anthropic",
          options: { baseURL: `${azureFoundryRoot(r.base_url)}/anthropic`, apiKey, defaultHeaders: headers },
        };
      }
      return openai(azureOpenAiBase(r.base_url));
    case "openai":
      return openai(isAzureEndpoint(baseUrl!) ? azureOpenAiBase(baseUrl!) : baseUrl!);
    case "googleai":
      return openai(`${baseUrl!.replace(/\/+$/, "")}/openai`);
    case "customai":
      if (!r.base_url) throw new Error("A customai resource needs a base URL");
      return openai(r.base_url);
    case "mistral":
    case "deepseek":
    case "groq":
    case "openrouter":
    case "togetherai":
      return openai(baseUrl!);
    default:
      throw new Error(`Scripts can't use ${kind} through an AI provider input`);
  }
};

export const aiProviderConnection = (
  apiBase: string,
  workspace: string,
  token: string,
  llm: AiProvider
): AiConnection => {
  if (!llm || typeof llm !== "object" || !llm.kind) {
    throw new Error("Not an AI provider: expected { kind, resource, model }");
  }
  const model = llm.model ?? "";
  if (llm.resource && typeof llm.resource === "object") {
    return { ...resourceConnection(llm.kind, model, llm.resource), model };
  }
  if (llm.resource !== "$ai_settings") {
    throw new Error(`The AI provider's resource was not resolved: ${llm.resource || "none picked"}`);
  }
  const api: "openai" | "anthropic" =
    llm.kind === "anthropic" || (llm.kind === "azure_foundry" && isClaude(model))
      ? "anthropic"
      : "openai";
  const options = aiSettingsConnection(apiBase, workspace, token, llm.kind as AiSettingsProvider, api);
  options.defaultHeaders["x-windmill-ai-settings"] = "sdk-input";
  return { api, options, model } as AiConnection;
};

/** Options for `createOpenAI` from `@ai-sdk/openai`. */
export type VercelOpenAiConnection = {
  baseURL: string;
  apiKey: string;
  headers: Record<string, string>;
};

/** Options for `createAnthropic` from `@ai-sdk/anthropic`. */
export type VercelAnthropicConnection = {
  baseURL: string;
  authToken: string;
  headers: Record<string, string>;
};

/** Fields for `new ChatOpenAI({ model, ...connection })` from `@langchain/openai`. */
export type LangchainOpenAiConnection = {
  apiKey: string;
  configuration: OpenAiConnection;
};

/** Fields for `new ChatAnthropic({ model, ...connection })` from `@langchain/anthropic`. */
export type LangchainAnthropicConnection = {
  anthropicApiUrl: string;
  apiKey: string;
  clientOptions: { defaultHeaders: Record<string, string> };
};

export const vercelConnection = (
  c: OpenAiConnection | AnthropicConnection
): VercelOpenAiConnection | VercelAnthropicConnection =>
  "authToken" in c
    ? { baseURL: c.baseURL, authToken: c.authToken, headers: c.defaultHeaders }
    : { baseURL: c.baseURL, apiKey: c.apiKey, headers: c.defaultHeaders };

export const langchainConnection = (
  c: OpenAiConnection | AnthropicConnection
): LangchainOpenAiConnection | LangchainAnthropicConnection =>
  "authToken" in c
    ? {
        // ChatAnthropic always sends its key as `x-api-key`, which Windmill does not
        // authenticate, and refuses an `authToken` next to it: the bearer goes in a header.
        anthropicApiUrl: c.baseURL,
        apiKey: c.authToken,
        clientOptions: {
          defaultHeaders: { ...c.defaultHeaders, Authorization: `Bearer ${c.authToken}` },
        },
      }
    : { apiKey: c.apiKey, configuration: c };
