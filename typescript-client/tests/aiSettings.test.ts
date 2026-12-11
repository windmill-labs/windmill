import { describe, expect, test } from "bun:test";
import { aiSettingsConnection, langchainConnection, vercelConnection } from "../aiSettings";

const API = "https://wm.example/api";
const HEADERS = { "X-Provider": "", "x-windmill-ai-settings": "true" };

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

describe("framework layouts", () => {
  const openai = aiSettingsConnection(API, "ws", "tok", "openai");
  const anthropic = aiSettingsConnection(API, "ws", "tok", "anthropic");

  test("vercel takes the headers as `headers`", () => {
    expect(vercelConnection(openai)).toEqual({
      baseURL: openai.baseURL,
      apiKey: "tok",
      headers: openai.defaultHeaders,
    });
    expect(vercelConnection(anthropic)).toEqual({
      baseURL: anthropic.baseURL,
      authToken: "tok",
      headers: anthropic.defaultHeaders,
    });
  });

  test("langchain anthropic carries the token as a bearer header", () => {
    expect(langchainConnection(anthropic)).toEqual({
      anthropicApiUrl: anthropic.baseURL,
      apiKey: "tok",
      clientOptions: {
        defaultHeaders: { ...anthropic.defaultHeaders, Authorization: "Bearer tok" },
      },
    });
    expect(langchainConnection(openai)).toEqual({ apiKey: "tok", configuration: openai });
  });
});
