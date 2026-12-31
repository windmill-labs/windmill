import { ProtectionRuleKind } from "../../../gen/types.gen.ts";

export type { ProtectionRuleKind };

// Groups and users exempt from a rule: for every kind of item or, given `kinds`
// (`schedule`, `http`, ...), from its deploy rules for those kinds only.
export interface BypassersEntry {
  groups?: string[];
  users?: string[];
  kinds?: string[];
}

// A single workspace protection ruleset as stored in protection-rules.yaml.
// Mirrors the backend ProtectionRuleset shape minus workspace_id (the workspace
// is the map key).
export interface ProtectionRuleEntry {
  name: string;
  rules: ProtectionRuleKind[];
  // Who bypasses the rule for every kind of item. Superseded by `bypassers`, which the
  // file uses only when a row is limited to some kinds.
  bypass_groups?: string[];
  bypass_users?: string[];
  bypassers?: BypassersEntry[];
  // Role a member gets in a fork of the workspace, keyed by the role it holds there.
  fork_role_mapping?: Record<string, string>;
}

// protection-rules.yaml is a flat map: workspace name -> its protection rules.
// Workspace names MUST match keys in wmill.yaml's `workspaces` block, which is
// where the backend workspaceId/remote is resolved from.
export type ProtectionRulesFile = Record<string, ProtectionRuleEntry[]>;
