import { describe, expect, it } from "bun:test";
import { loadCases } from "./cases";

describe("loadCases", () => {
  it("loads CLI behavior expectations for deploy-guidance cases", async () => {
    const cliCases = await loadCases("cli");
    const caseEntry = cliCases.find((entry) => entry.id === "bun-hello-script");

    expect(caseEntry?.cliExpect).toEqual({
      requiredSkills: ["write-script-bun"],
      requiredSkillsBeforeFirstMutation: ["write-script-bun"],
      forbiddenSkills: ["write-script-python3", "write-flow"],
      forbiddenExecutedCommands: ["^wmill generate-metadata", "^wmill sync push"],
    });
  });

  it("loads global draft validation and forbidden tool expectations", async () => {
    const globalCases = await loadCases("global");
    const caseEntry = globalCases.find((entry) => entry.id === "global-test1-script-create");

    expect(caseEntry?.validate).toMatchObject({
      draftCountExactly: 1,
      requiredDrafts: [
        {
          type: "script",
          path: "f/evals/global/greet_user",
          language: "bun",
        },
      ],
    });
    expect(caseEntry?.initialPath).toContain(
      "ai_evals/fixtures/frontend/global/initial/user_admin_evals_folder.json"
    );
    expect(caseEntry?.toolExpect).toMatchObject({
      requiredToolsUsed: ["write_script"],
      forbiddenToolsUsed: ["deploy_workspace_item", "delete_workspace_item"],
    });
  });

  it("loads global active-editor eval cases", async () => {
    const globalCases = await loadCases("global");
    const scriptCase = globalCases.find(
      (entry) => entry.id === "global-test12-current-live-script-edit"
    );
    const flowCase = globalCases.find(
      (entry) => entry.id === "global-test13-current-live-flow-edit"
    );

    expect(scriptCase?.initialPath).toContain(
      "ai_evals/fixtures/frontend/global/initial/current_greeting_live_script.json"
    );
    expect(scriptCase?.toolExpect).toMatchObject({
      requiredToolsUsed: ["read_workspace_item"],
    });
    expect(flowCase?.initialPath).toContain(
      "ai_evals/fixtures/frontend/global/initial/current_invoice_live_flow.json"
    );
    expect(flowCase?.validate).toMatchObject({
      requiredDrafts: [
        {
          type: "flow",
          path: "f/evals/global/current_invoice_flow",
        },
      ],
    });
  });

  it("loads global docs-search cases as tool-use checks", async () => {
    const globalCases = await loadCases("global");
    const docsCases = globalCases.filter((entry) =>
      entry.id.startsWith("global-docs-"),
    );
    expect(docsCases.length).toBeGreaterThanOrEqual(3);

    // Each docs case verifies the assistant reaches for search_docs and does not
    // draft anything; with no draft, the global judge is skipped.
    for (const entry of docsCases) {
      expect(entry.skipJudge).toBe(true);
      expect(entry.toolExpect?.requiredToolsUsed).toContain("search_docs");
    }
  });
});
