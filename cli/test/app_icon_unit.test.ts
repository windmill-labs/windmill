import { expect, test } from "bun:test";
import { iconForUpdate, iconUpToDate } from "../src/commands/app/app.ts";

// An app file with no icon (written before icons existed, or not pulled since one was set
// in the UI) must not clear the deployed icon on push.
test("an app file without an icon keeps the deployed one", () => {
  const deployed = { icon: { kind: "lucide", name: "rocket", color: "#ff0000" } as any };
  expect(iconForUpdate(undefined)).toBeUndefined();
  expect(iconUpToDate(undefined, deployed)).toBe(true);

  const local = { kind: "lucide", name: "star", color: "#00ff00" } as any;
  expect(iconForUpdate(local)).toEqual(local);
  expect(iconUpToDate(local, deployed)).toBe(false);
  expect(iconUpToDate(local, undefined)).toBe(false);
});
