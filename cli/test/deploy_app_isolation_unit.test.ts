import { expect, test } from "bun:test";
import { deployItem } from "../windmill-utils-internal/src/deploy.ts";

// An app that may run without isolation in its own workspace keeps that right only where it
// already has it: copied where it is new, or where the copy runs isolated, it is deployed
// isolated with a notice rather than refused by the server.
function provider(target: { sandbox_optional?: boolean } | undefined, sent: any[]) {
  return {
    existsApp: async () => target !== undefined,
    getAppByPath: async (p: { workspace: string }) =>
      p.workspace === "src"
        ? {
            path: "f/x/a",
            summary: "",
            value: {},
            raw_app: false,
            sandbox_optional: true,
            policy: { execution_mode: "publisher", sandbox: false },
          }
        : { path: "f/x/a", ...target },
    createApp: async (p: any) => void sent.push(p.requestBody),
    updateApp: async (p: any) => void sent.push(p.requestBody),
  } as any;
}

test("deployItem: an unsandboxed app runs isolated where the target holds it so", async () => {
  for (const [target, sandbox, notice] of [
    [undefined, true, true],
    [{}, true, true],
    [{ sandbox_optional: true }, false, false],
  ] as const) {
    const sent: any[] = [];
    const result = await deployItem(provider(target, sent), "app", "f/x/a", "src", "dst");
    expect(result.success).toBe(true);
    expect(sent[0].policy.sandbox).toBe(sandbox);
    expect(sent[0].sandbox_optional).toBeUndefined();
    expect(result.notice !== undefined).toBe(notice);
  }
});
