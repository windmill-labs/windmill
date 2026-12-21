import { describe, expect, test } from "bun:test";
import { aiProviderConnection, aiSettingsConnection, langchainConnection } from "../aiSettings";

const API = "https://wm.example/api";
const HEADERS = { "X-Provider": "", "x-windmill-ai-settings": "sdk" };

describe("aiSettingsConnection", () => {
  test("openai takes the token as its API key", () => {
    expect(aiSettingsConnection(API, "ws", "tok", "openai")).toEqual({
      baseURL: "https://wm.example/api/w/ws/ai/proxy",
      apiKey: "tok",
      defaultHeaders: { ...HEADERS, "X-Provider": "openai" },
    });
  });

  test.each([
    ["anthropic", undefined],
    ["azure_foundry", "anthropic"],
  ] as const)("%s (library %s) sends the token as a bearer and no x-api-key", (p, lib) => {
    // Anthropic's library sends `apiKey` as `x-api-key`, which Windmill does not
    // authenticate, and reads ANTHROPIC_API_KEY when `apiKey` is left undefined.
    expect(aiSettingsConnection(API, "ws", "tok", p, lib)).toEqual({
      baseURL: "https://wm.example/api/w/ws/ai/proxy",
      authToken: "tok",
      apiKey: null,
      defaultHeaders: { ...HEADERS, "X-Provider": p },
    });
  });

  test.each(["googleai", "aws_bedrock", "typesafe"])("%s is refused", (p) => {
    expect(() => aiSettingsConnection(API, "ws", "tok", p as any)).toThrow(
      `${p} can't be used through the AI settings`
    );
  });
});

test("langchain anthropic carries the token as a bearer header", () => {
  const anthropic = aiSettingsConnection(API, "ws", "tok", "anthropic");
  expect(langchainConnection(anthropic)).toEqual({
    anthropicApiUrl: anthropic.baseURL,
    apiKey: "tok",
    clientOptions: {
      defaultHeaders: { ...anthropic.defaultHeaders, Authorization: "Bearer tok" },
    },
  });
});

describe("aiProviderConnection", () => {
  const res = (kind: string, resource: Record<string, any>, model = "m") =>
    aiProviderConnection(API, "ws", "tok", { kind, resource, model });

  test("workspace models go through the proxy, Claude on Foundry with the Anthropic library", () => {
    const settings = (kind: string, model: string) =>
      aiProviderConnection(API, "ws", "tok", { kind, resource: "$ai_settings", model });
    expect(settings("openai", "gpt-5").api).toBe("openai");
    const foundry = settings("azure_foundry", "claude-sonnet-4-5");
    expect(foundry.api).toBe("anthropic");
    expect(foundry.options.baseURL).toBe("https://wm.example/api/w/ws/ai/proxy");
    expect(foundry.options.defaultHeaders["x-windmill-ai-settings"]).toBe("sdk-input");
    expect(foundry.model).toBe("claude-sonnet-4-5");
  });

  test.each([
    ["openai", {}, "openai", "https://api.openai.com/v1"],
    ["anthropic", { base_url: "https://gw.example/v1/" }, "anthropic", "https://gw.example"],
    ["googleai", {}, "openai", "https://generativelanguage.googleapis.com/v1beta/openai"],
    ["azure_openai", { base_url: "https://x.openai.azure.com" }, "openai", "https://x.openai.azure.com/openai/v1"],
    ["azure_openai", { base_url: "https://x.openai.azure.com/openai/deployments/d" }, "openai", "https://x.openai.azure.com/openai/v1"],
    ["openai", { base_url: "https://proxy.corp/openai/deployments/d" }, "openai", "https://proxy.corp/openai/v1"],
    ["customai", { base_url: "https://llm.corp/v1" }, "openai", "https://llm.corp/v1"],
  ])("%s %j speaks %s at %s", (kind, extra, api, baseURL) => {
    const conn = res(kind, { api_key: "k", ...extra });
    expect(conn.api).toBe(api as any);
    expect(conn.options.baseURL).toBe(baseURL);
  });

  test("camel-cased hub resource types (anthropic, azure_openai) are read too", () => {
    expect(res("anthropic", { apiKey: "k" }).options).toMatchObject({ baseURL: "https://api.anthropic.com", apiKey: "k" });
    expect(res("azure_openai", { apiKey: "k", baseUrl: "https://x.openai.azure.com" }).options).toMatchObject({
      baseURL: "https://x.openai.azure.com/openai/v1",
      apiKey: "k",
    });
  });

  test("an OpenAI resource's organization goes along", () => {
    expect(res("openai", { api_key: "k", organization_id: "org-1" }).options.defaultHeaders).toEqual({
      "OpenAI-Organization": "org-1",
    });
  });

  test("Azure sends the key once, as the bearer; a resource's headers go along", () => {
    const conn = res("azure_openai", { api_key: "k", base_url: "https://x.openai.azure.com", headers: { "X-A": "1" } });
    expect(conn.options).toMatchObject({ apiKey: "k", defaultHeaders: { "X-A": "1" } });
    expect(conn.options.defaultHeaders).not.toHaveProperty("api-key");
  });

  test("Claude on Foundry goes to the Anthropic surface of the resource root", () => {
    const conn = res("azure_foundry", { api_key: "k", base_url: "https://x.services.ai.azure.com/openai/v1" }, "claude-opus-4");
    expect(conn).toEqual({
      api: "anthropic",
      options: { baseURL: "https://x.services.ai.azure.com/anthropic", apiKey: "k", defaultHeaders: {} },
      model: "claude-opus-4",
    });
  });

  test.each([
    [{}, "has no API key"],
    [{ api_key: "k", base_url: "https://llm.corp", request_overrides: { "*": {} } }, "rewrites requests"],
  ])("a customai resource %j is refused: %s", (resource, message) => {
    expect(() => res("customai", resource)).toThrow(message);
  });

  test("a workload identity resource is refused", () => {
    expect(() => res("azure_openai", { apiKey: " ms_entraid\n", baseUrl: "https://x.openai.azure.com" })).toThrow(
      "Azure workload identity"
    );
  });

  test("an unresolved resource says so", () => {
    expect(() => aiProviderConnection(API, "ws", "tok", { kind: "openai", resource: "not resolved: u/x", model: "m" })).toThrow(
      "not resolved: u/x"
    );
  });
});
