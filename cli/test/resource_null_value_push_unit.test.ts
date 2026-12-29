import { expect, test } from "bun:test";
import { mockServices } from "./mock_services.ts";

const updates: any[] = [];
mockServices({
  getResource: async () => ({
    path: "f/a/r",
    value: null,
    description: "before",
    resource_type: "any",
  }),
  updateResource: async (a: unknown) => {
    updates.push(a);
  },
});

const { pushResource } = await import("../src/commands/resource/resource.ts");

test("clearing the description of a resource holding null", async () => {
  await pushResource(
    "w",
    "f/a/r.resource.yaml",
    undefined,
    { value: null, resource_type: "any" } as any,
    "f/a/r.resource.yaml",
  );
  expect(updates.map((u) => u.requestBody)).toEqual([
    expect.objectContaining({ value: null, description: "" }),
  ]);
});
