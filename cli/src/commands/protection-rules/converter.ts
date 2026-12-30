import { BypassersEntry, ProtectionRuleEntry } from "./types.ts";
import { ProtectionRuleset } from "../../../gen/types.gen.ts";

// Reconciliation plan produced by diffing the local protection rules
// against the backend list. `toDelete` holds names present on the backend but
// absent from wmill.yaml (full-reconcile semantics).
export interface ProtectionRulesPlan {
  toCreate: ProtectionRuleEntry[];
  toUpdate: ProtectionRuleEntry[];
  toDelete: string[];
  unchanged: string[];
}

function sortedUnique(arr: readonly string[]): string[] {
  return [...new Set(arr)].sort();
}

// Absent when empty, so a file written before the field existed stays in sync.
function sortedMapping(
  m: Record<string, string> | undefined,
): Record<string, string> | undefined {
  const keys = Object.keys(m ?? {}).sort();
  return keys.length > 0
    ? Object.fromEntries(keys.map((k) => [k, m![k]]))
    : undefined;
}

type FullBypassers = { groups: string[]; users: string[] };

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

// Split an entry's bypassers into who bypasses every kind of item and the rows limited to
// some kinds. A row whose `kinds` is misspelt, blank or empty is refused: read as absent, it
// would exempt from everything.
export function splitBypassers(entry: ProtectionRuleEntry): FullBypassers & {
  byKind: Required<BypassersEntry>[];
} {
  const legacy = {
    groups: sortedUnique(entry.bypass_groups ?? []),
    users: sortedUnique(entry.bypass_users ?? []),
  };
  if (!entry.bypassers) return { ...legacy, byKind: [] };

  const invalid = (msg: string) =>
    new Error(`Protection rule '${entry.name}': ${msg}`);
  const full: FullBypassers = { groups: [], users: [] };
  const byKind = new Map<string, Required<BypassersEntry>>();
  for (const row of entry.bypassers) {
    const { groups, users, kinds, ...unknown } = row;
    const extra = Object.keys(unknown)[0];
    if (extra) throw invalid(`unknown field '${extra}' in bypassers`);
    if ("kinds" in row && !kinds?.length) {
      throw invalid(
        "a bypassers row has an empty 'kinds', omit it to bypass every kind",
      );
    }
    if (!kinds) {
      full.groups.push(...(groups ?? []));
      full.users.push(...(users ?? []));
    } else if (groups?.length || users?.length) {
      const sorted = {
        groups: sortedUnique(groups ?? []),
        users: sortedUnique(users ?? []),
        kinds: sortedUnique(kinds),
      };
      byKind.set(JSON.stringify(sorted), sorted);
    }
  }
  const all = {
    groups: sortedUnique(full.groups),
    users: sortedUnique(full.users),
  };
  if (
    (entry.bypass_groups && !same(legacy.groups, all.groups)) ||
    (entry.bypass_users && !same(legacy.users, all.users))
  ) {
    throw invalid(
      "bypass_groups or bypass_users disagree with bypassers: move them to a bypassers row without 'kinds'",
    );
  }
  return {
    ...all,
    byKind: [...byKind.keys()].sort().map((k) => byKind.get(k)!),
  };
}

// Every bypasser as one list. An empty side is left out of the file.
export function listBypassers(entry: ProtectionRuleEntry): BypassersEntry[] {
  const { groups, users, byKind } = splitBypassers(entry);
  return [{ groups, users }, ...byKind]
    .filter((b) => b.groups.length > 0 || b.users.length > 0)
    .map((b) => ({
      ...(b.groups.length > 0 ? { groups: b.groups } : {}),
      ...(b.users.length > 0 ? { users: b.users } : {}),
      ...("kinds" in b ? { kinds: b.kinds as string[] } : {}),
    }));
}

export class ProtectionRulesConverter {
  // Canonicalize a single rule so comparisons are insensitive to array order
  // and duplicates.
  static normalizeEntry(entry: ProtectionRuleEntry): ProtectionRuleEntry {
    const { groups, users, byKind } = splitBypassers(entry);
    return {
      name: entry.name,
      rules: sortedUnique(entry.rules ?? []) as ProtectionRuleEntry["rules"],
      ...(byKind.length > 0
        ? { bypassers: listBypassers(entry) }
        : { bypass_groups: groups, bypass_users: users }),
      ...(sortedMapping(entry.fork_role_mapping)
        ? { fork_role_mapping: sortedMapping(entry.fork_role_mapping) }
        : {}),
    };
  }

  // Canonicalize and sort a list of rules by name.
  static normalizeList(
    entries: ProtectionRuleEntry[] | undefined,
  ): ProtectionRuleEntry[] {
    return (entries ?? [])
      .map((e) => ProtectionRulesConverter.normalizeEntry(e))
      .sort((a, b) => a.name.localeCompare(b.name));
  }

  // Convert a backend ProtectionRuleset response into the wmill.yaml shape
  // (drops workspace_id, which is implied by the synced workspace).
  static fromBackend(rulesets: ProtectionRuleset[]): ProtectionRuleEntry[] {
    return ProtectionRulesConverter.normalizeList(
      rulesets.map((r) => ({
        name: r.name,
        rules: [...(r.rules ?? [])],
        // A server that predates `bypassers` returns the two lists alone.
        ...(r.bypassers
          ? { bypassers: r.bypassers }
          : { bypass_groups: r.bypass_groups, bypass_users: r.bypass_users }),
        fork_role_mapping: { ...(r.fork_role_mapping ?? {}) },
      })),
    );
  }

  static entriesEqual(
    a: ProtectionRuleEntry,
    b: ProtectionRuleEntry,
  ): boolean {
    return same(
      ProtectionRulesConverter.normalizeEntry(a),
      ProtectionRulesConverter.normalizeEntry(b),
    );
  }

  static listsEqual(
    a: ProtectionRuleEntry[] | undefined,
    b: ProtectionRuleEntry[] | undefined,
  ): boolean {
    const na = ProtectionRulesConverter.normalizeList(a);
    const nb = ProtectionRulesConverter.normalizeList(b);
    if (na.length !== nb.length) return false;
    return na.every((entry, i) =>
      ProtectionRulesConverter.entriesEqual(entry, nb[i])
    );
  }

  // Compute the create/update/delete plan to make `backend` match `local`.
  static computePlan(
    local: ProtectionRuleEntry[] | undefined,
    backend: ProtectionRuleEntry[] | undefined,
  ): ProtectionRulesPlan {
    const localByName = new Map(
      ProtectionRulesConverter.normalizeList(local).map((e) => [e.name, e]),
    );
    const backendByName = new Map(
      ProtectionRulesConverter.normalizeList(backend).map((e) => [e.name, e]),
    );

    const plan: ProtectionRulesPlan = {
      toCreate: [],
      toUpdate: [],
      toDelete: [],
      unchanged: [],
    };

    for (const [name, entry] of localByName) {
      const existing = backendByName.get(name);
      if (!existing) {
        plan.toCreate.push(entry);
      } else if (!ProtectionRulesConverter.entriesEqual(entry, existing)) {
        plan.toUpdate.push(entry);
      } else {
        plan.unchanged.push(name);
      }
    }

    for (const name of backendByName.keys()) {
      if (!localByName.has(name)) {
        plan.toDelete.push(name);
      }
    }

    plan.toCreate.sort((a, b) => a.name.localeCompare(b.name));
    plan.toUpdate.sort((a, b) => a.name.localeCompare(b.name));
    plan.toDelete.sort();
    plan.unchanged.sort();

    return plan;
  }

  static planHasChanges(plan: ProtectionRulesPlan): boolean {
    return (
      plan.toCreate.length > 0 ||
      plan.toUpdate.length > 0 ||
      plan.toDelete.length > 0
    );
  }
}
