import { describe, expect, test } from "bun:test";
import { aiSettingsConnection } from "../aiSettings";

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
