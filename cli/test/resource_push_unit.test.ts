import { afterEach, expect, test } from "bun:test";
import { OpenAPI } from "../gen/index.ts";
import { pushResource } from "../src/commands/resource/resource.ts";

const realFetch = globalThis.fetch;
const realBase = OpenAPI.BASE;
afterEach(() => {
  globalThis.fetch = realFetch;
  OpenAPI.BASE = realBase;
});

test.each([[false, 1], [true, 0]])(
  "a permissions-only push of a workspace-specific resource deployed with ws_specific=%p sends %p update(s)",
  async (deployedFlag, updates) => {
    const bodies: any[] = [];
    OpenAPI.BASE = "http://windmill.test/api";
    globalThis.fetch = (async (input: any, init?: any) => {
      const url = String(input?.url ?? input);
      if (url.includes("/resources/update/")) bodies.push(JSON.parse(init.body));
      return url.includes("/resources/get/")
        ? Response.json({
          path: "f/a/r",
          value: { host: "h" },
          resource_type: "any",
          extra_perms: { "g/all": true },
          ws_specific: deployedFlag,
        })
        : new Response("ok");
    }) as typeof fetch;

    await pushResource(
      "w",
      "f/a/r.resource.yaml",
      undefined,
      { value: { host: "h" }, resource_type: "any", extra_perms: { "g/all": false } },
      undefined,
      true,
    );

    expect(bodies.length).toBe(updates);
    for (const body of bodies) {
      expect(body.ws_specific).toBe(true);
      expect(body).not.toHaveProperty("extra_perms");
    }
  },
);
