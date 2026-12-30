import process from "node:process";

import { colors } from "@cliffy/ansi/colors";
import * as log from "../../core/log.ts";
import { ProtectionRuleEntry } from "./types.ts";
import {
  ProtectionRulesConverter,
  ProtectionRulesPlan,
  splitBypassers,
} from "./converter.ts";

export function outputResult(
  opts: { jsonOutput?: boolean },
  result: {
    success: boolean;
    message?: string;
    error?: string;
    [key: string]: any;
  },
): void {
  if (opts.jsonOutput) {
    console.log(JSON.stringify(result));
  } else if (result.success && result.message) {
    log.info(colors.green(result.message));
  } else if (!result.success && result.error) {
    log.error(colors.red(result.error));
  }
}

// Report a genuine failure and exit non-zero so CI / scripted callers detect
// it. outputResult alone only logs, which would let a failed (possibly
// partial) reconcile hide behind exit code 0.
export function fail(
  opts: { jsonOutput?: boolean },
  result: { error: string; [key: string]: any },
): never {
  outputResult(opts, { ...result, success: false });
  process.exit(1);
}

function describeEntry(entry: ProtectionRuleEntry): string {
  const n = ProtectionRulesConverter.normalizeEntry(entry);
  const parts = [`rules=[${n.rules.join(", ")}]`];
  const { groups, users, byKind } = splitBypassers(n);
  if (groups.length > 0) parts.push(`bypass_groups=[${groups.join(", ")}]`);
  if (users.length > 0) parts.push(`bypass_users=[${users.join(", ")}]`);
  if (n.fork_role_mapping) {
    const pairs = Object.entries(n.fork_role_mapping).map(([f, t]) => `${f}->${t}`);
    parts.push(`fork_role_mapping=[${pairs.join(", ")}]`);
  }
  for (const b of byKind) {
    const who = [
      ...b.groups.map((g) => `g/${g}`),
      ...b.users.map((u) => `u/${u}`),
    ];
    parts.push(`bypassers(${b.kinds.join(", ")})=[${who.join(", ")}]`);
  }
  return parts.join(" ");
}

// Render a reconciliation plan with a per-workspace heading.
export function displayPlan(ws: string, plan: ProtectionRulesPlan): void {
  log.info(colors.bold(`workspace ${ws}:`));
  for (const e of plan.toCreate) {
    log.info(colors.green(`  + ${e.name}  (${describeEntry(e)})`));
  }
  for (const e of plan.toUpdate) {
    log.info(colors.yellow(`  ~ ${e.name}  (${describeEntry(e)})`));
  }
  for (const name of plan.toDelete) {
    log.info(colors.red(`  - ${name}`));
  }
  if (!ProtectionRulesConverter.planHasChanges(plan)) {
    log.info(colors.green("  in sync"));
  }
}

export function structuredPlan(plan: ProtectionRulesPlan) {
  return {
    create: plan.toCreate.map((e) => e.name),
    update: plan.toUpdate.map((e) => e.name),
    delete: plan.toDelete,
    unchanged: plan.unchanged,
  };
}
