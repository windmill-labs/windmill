import { describe, expect, test } from "bun:test";
import {
  comparableItems,
  isUpToDate, pushEffects,
  SYNCED_FIELDS,
  type SyncedKind,
  syncedKindOf,
  withResets,
} from "../src/core/synced_fields.ts";
import { deepEqual } from "../src/utils/utils.ts";

const listed = (kind: SyncedKind, local: any, remote: any) =>
  !deepEqual(...comparableItems(kind, local, remote));

const KINDS = Object.keys(SYNCED_FIELDS) as SyncedKind[];
const PERMS = "extra_perms";

function otherThan(fallback: unknown): unknown {
  if (typeof fallback === "boolean") return !fallback;
  if (Array.isArray(fallback)) return ["x"];
  if (fallback && typeof fallback === "object") return { x: 1 };
  return "other";
}

describe.each(KINDS)("%s", (kind) => {
  const { defaults, keptIfOmitted } = SYNCED_FIELDS[kind];

  test("stating the defaults, null or nothing is the same", () => {
    const nulls = Object.fromEntries(Object.keys(defaults).map((k) => [k, null]));
    for (const local of [{}, nulls, defaults]) {
      expect(listed(kind, local, defaults)).toBe(false);
      expect(listed(kind, local, {})).toBe(false);
      expect(isUpToDate(kind, local, defaults)).toBe(true);
    }
  });

  test("a field removed from the file is listed, reset, then settled", () => {
    for (const [key, fallback] of Object.entries(defaults)) {
      // Neither runs without the limit it belongs to, nor is a limit a word.
      if (["timeout", "concurrent_limit", "concurrency_time_window_s", "has_preprocessor"].includes(key)) continue;
      const remote = { [key]: otherThan(fallback) };
      expect([key, listed(kind, {}, remote)]).toEqual([key, true]);
      if (key === PERMS) continue; // applied through its own endpoint
      expect([key, isUpToDate(kind, {}, remote)]).toEqual([key, false]);
      const body = withResets(kind, {}, remote);
      expect(body).toHaveProperty(key);
      expect(isUpToDate(kind, {}, { ...remote, ...body })).toBe(true);
    }
  });

  test("a field a push leaves alone is not listed, and an update cannot erase it", () => {
    for (const key of keptIfOmitted) {
      const remote = { [key]: "deployed" };
      expect([key, listed(kind, {}, remote)]).toEqual([key, false]);
      // Updating one of these replaces its whole row.
      const replaced = kind === "schedule" || kind.endsWith("_trigger");
      const serverKeeps = key === "mode" || key === "enabled";
      expect(withResets(kind, {}, remote)[key as never]).toBe(
        (replaced && !serverKeeps ? "deployed" : undefined) as never,
      );
      expect([key, listed(kind, { [key]: "stated" }, remote)]).toEqual([key, true]);
    }
  });
});

test("an old trigger's `enabled` and `is_async` are read as `mode` and `request_type`", () => {
  const remote = { mode: "disabled", request_type: "async" };
  expect(listed("http_trigger", { enabled: false, is_async: true }, remote)).toBe(false);
  expect(listed("http_trigger", { enabled: true, is_async: true }, remote)).toBe(true);
});

test("a file cannot give an item a run-as identity with the bare marker, but omitting it drops one", () => {
  expect(listed("flow", { has_on_behalf_of: true }, {})).toBe(false);
  expect(listed("flow", {}, { has_on_behalf_of: true })).toBe(true);
  expect(isUpToDate("flow", {}, { on_behalf_of_email: "a@b.c" })).toBe(false);
  expect(
    isUpToDate("flow", { has_on_behalf_of: true }, { on_behalf_of_email: "a@b.c" }),
  ).toBe(true);
});

test("leaving out the GCP resource is an edit, and a blank one is not the same", () => {
  const remote = { gcp_resource_path: "f/a/r" };
  expect(listed("gcp_trigger", {}, remote)).toBe(true);
  expect(withResets("gcp_trigger", { gcp_resource_path: "" }, remote).gcp_resource_path).toBe("");
});

test("a script inherits the inferred preprocessor flag unless it states one", () => {
  const remote = { has_preprocessor: true };
  expect(listed("script", {}, remote)).toBe(false);
  expect(listed("script", { has_preprocessor: false }, remote)).toBe(true);
});

test("null clears a display name or an icon, once", () => {
  for (const [kind, key] of [["resource-type", "display_name"], ["app", "icon"]] as const) {
    expect(listed(kind, { [key]: null }, { [key]: "deployed" })).toBe(true);
    expect(listed(kind, { [key]: null }, {})).toBe(false);
  }
});

test("a resource can hold null", () => {
  expect(listed("resource", { value: null }, { value: { a: 1 } })).toBe(true);
  expect(isUpToDate("resource", { value: null }, { value: null })).toBe(true);
});

test("an unknown field stays listed", () => {
  expect(listed("schedule", { sumary: "typo" }, {})).toBe(true);
});

test("only metadata files are read as items", () => {
  expect(syncedKindOf("f/a/x.schedule.yaml")).toBe("schedule");
  expect(syncedKindOf("f/a/x.flow/flow.yaml")).toBe("flow");
  expect(syncedKindOf("f/a/x.raw_app/raw_app.yaml")).toBe("app");
  expect(syncedKindOf("f/a/x.flow/play.yaml")).toBeUndefined();
  expect(syncedKindOf("settings.yaml")).toBeUndefined();
});

test("a push says when it starts, retargets or clears something", () => {
  const remote = { mode: "disabled", script_path: "f/a/x", is_flow: false, labels: ["l"], url: "u" };
  const local = { mode: "enabled", script_path: "f/a/y", is_flow: true, url: "v" };
  expect(pushEffects("websocket_trigger", local, remote)).toEqual([
    "disabled in the workspace, the file says enabled",
    "runs script f/a/x, the file says flow f/a/y",
    "clears labels, not in the file",
  ]);
  expect(pushEffects("websocket_trigger", { mode: "enabled", labels: ["l"] }, remote, true)).toEqual([]);
  expect(pushEffects("websocket_trigger", { url: "v", labels: ["m"] }, remote)).toEqual([]);
});

test("a timestamp compares by the time it names", () => {
  const remote = { paused_until: "2030-01-01T00:00:00Z" };
  expect(listed("schedule", { paused_until: "2030-01-01" }, remote)).toBe(false);
  expect(listed("schedule", { paused_until: "2030-01-02" }, remote)).toBe(true);
});

test("a GCP subscription may be named without its project", () => {
  const remote = { subscription_id: "projects/p/subscriptions/s" };
  expect(listed("gcp_trigger", { subscription_id: "s" }, remote)).toBe(false);
  expect(listed("gcp_trigger", { subscription_id: "other" }, remote)).toBe(true);
  expect(listed("gcp_trigger", { subscription_id: "projects/q/subscriptions/s" }, remote)).toBe(true);
});

test("a Postgres trigger stating its publication is pushed, as the export cannot tell it changed", () => {
  expect(listed("postgres_trigger", { publication: { transaction_to_track: ["insert"] } }, {})).toBe(true);
  expect(listed("postgres_trigger", { basic_mode: false }, {})).toBe(false);
});

test("a folder stating no owners beside its grants drops the owner its creation added", () => {
  const file = { owners: [], extra_perms: { "g/all": true } };
  const created = { owners: ["u/me"], extra_perms: { "g/all": true, "u/me": true } };
  expect(listed("folder", file, created)).toBe(true);
  const body = withResets("folder", file, created);
  expect(body).toMatchObject(file);
  expect(listed("folder", file, { ...created, ...body })).toBe(false);
});

test("a folder stating neither owners nor grants leaves the deployed ones alone", () => {
  const template = { owners: [], extra_perms: {} };
  const created = { owners: ["u/me"], extra_perms: { "u/me": true } };
  expect(listed("folder", template, created)).toBe(false);
});
