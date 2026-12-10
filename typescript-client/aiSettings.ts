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
    "x-windmill-ai-settings": "true",
  };
  if (library === "anthropic") {
    // `authToken` is sent as `Authorization: Bearer`, which Windmill authenticates;
    // a null `apiKey` keeps ANTHROPIC_API_KEY from adding an `x-api-key`.
    return { baseURL, authToken: token, apiKey: null, defaultHeaders };
  }
  return { baseURL, apiKey: token, defaultHeaders };
}
