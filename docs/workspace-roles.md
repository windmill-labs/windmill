# Workspace roles

What a non-admin member may author, manage and see is its **role**. `developer` and `operator` are
the default roles; a licensed EE instance defines its own list in the `workspace_roles` global
setting (at least one role), and any workspace may override a role's capabilities in
`workspace_settings.role_overrides`, or, when licensed, add roles of its own there. A lapsed
license freezes them rather than dropping them (`custom_roles_enabled`): the stored list and the
workspace-only roles keep applying, writes that change them are refused, and resetting the list to
the defaults or removing a workspace-only role stays open. Falling back to the defaults instead
would hand a restricted `developer` everything. Workspace admin is not a
role: it is the `is_admin` flag on top of whichever role a member holds, and holds everything. The
code is `windmill_common::roles`.

## Capabilities

| Capability | Values | Enforced |
|---|---|---|
| `code` | bool | yes: scripts, previews, dependency jobs, dynamic selects, resolving jobs, data table migrations, eval datasets, loading secret values |
| `flows` | `none` / `compose` / `full` | yes; also AI agents, whose tools are checked as composed steps |
| `apps` | `none` / `compose` / `full` | yes; low-code apps and worker-built apps need `full` |
| `manage_schedules`, `manage_triggers` | bool | yes, see `docs/operator-write-rights.md` |
| `run` | bool | yes, see [Runs](#runs) |
| `fork` | bool | yes, at both fork routes; unset by every layer, it is granted exactly to an unrestricted role |
| `fork_data` | bool | yes, at the fork routes' data table copy (`authorize_copies`); see [Forks](#forks) |
| `visibility.*` | bool per page | no, UI only |

Without `code`, no variable, resource or export route returns a secret's plaintext to the member's
own credential, and the AI proxy and MCP resource routes do not send one to an address they chose;
their runs' job tokens still read it. It is not a guarantee that such a member never sees one: a
role that composes flows can pass a secret to a script it picks, and the trigger routes (testing a
connection, or a trigger the member saves) connect to the host its resource names.

`compose` is the former operator builder right: the composition-only checks of
`docs/operator-builder-rights.md` run for it and are skipped only at `full`. `full` flows or apps
without `code` is refused at write, since both carry inline code.

Stored values are **patches**: an unset key falls through to the layer below, so a key added later
reads as "never configured". The layers, top first: the workspace override, the instance
definition, then `RoleCapabilities::base_for` (`FULL` for `developer`, the legacy operator for any
other name). A role name no longer defined resolves to `NONE`, so deleting a role fails closed;
deleting one that a member, invite, auto-invite or instance group mapping still names is refused,
and so is deleting an instance role that a workspace still overrides (the override would fall onto
`base_for` instead of the definition it was written against).

## Hub scripts

A role without `code` may not name a Hub script or flow (`check_can_name_runnable`), except the
Hub scripts its role allows (`EffectiveRole::hub_allowance`). A role carries a setting beside its
capabilities, `hub`: `"all"` (every integration at `write`, those the Hub adds later included) or
a list `{ <integration>: none | read | write }`, the integration being the script's `app`. The
`*` key is the level of every integration the list does not name, those the Hub adds later
included, so `"all"` is `{"*": "write"}`, and `none` excludes one under it. Layered like
the MCP setting: a workspace override's list replaces the instance definition's as a
whole, and is not license-gated (a workspace-only role's, like the role, is frozen without one).
Keys are lowercased on read, since the Hub has both `Slack` and `slack`, and one containing `/` is
refused, as `<integration>/<ask_id>` is reserved for per-script entries. Forks get it with the
role overrides.

What the role allows, when it lacks `code`:

- nothing unless it picks scripts (`RoleCapabilities::picks_scripts`: composes flows or apps, or
  manages schedules or triggers). A list on any other role is kept but never applies, and the
  settings do not show it;
- what it sets, `{}` allowing nothing;
- nothing when no layer sets anything. Absence is closed on purpose: a role stored, applied from a
  settings file or reconciled from an instance config written before the setting existed carries
  none, and must not gain the Hub from that. The role editors write `"all"` when a role gains a
  capability that picks scripts with nothing set, which is how a new role switched to Compose gets
  every integration.

In the editors, an integration picked by hand is stored even at the `*` level, so a later change
of the default leaves it where it was; only its reset (or the bulk "Use default") drops the key so
it follows `*` again. A list that is only `{"*": "write"}` is saved as `"all"`.

The rule reads it through `caller_hub_allowance`, from the role caches. It is not a capability:
only this rule reads it.

When the role allows anything, naming `hub/<id>/…` asks the Hub (`hub_script_meta`, `GET
{hub}/scripts/access_meta`, cached 5 minutes per version, with the private Hub's fallback to the
public one for ids below `PRIVATE_HUB_MIN_VERSION`), and allows it when the version's `app` (from
the Hub, never the path) is allowed at `write`, or at `read` and the script is read-only, and the
script is approved and this version was ever approved. An approver marks the whole script read-only,
and the Hub reports it on each of its versions; a script with no flag can write. Refused
otherwise, saying which: integration not allowed, script can write but is allowed at read,
version not approved or not on the Hub, or the Hub unreachable or too old to answer. A role that
allows nothing refuses without asking. Hub flows stay code-only. The UI offers less than the server
allows: the flow step "+" menu, trigger script, error handler, AI agent tool, "Use pre-made …
script", app runnable and schedule pickers offer the Hub scripts the role allows
(`frontend/src/lib/hubPicks.ts`), while the pickers that copy a script's code still follow `code`
alone. Those pickers send the
role's list as `allowed` to both sources they list from, which apply it before cutting their
results, so scripts the role cannot use never push out the ones it can. A list longer than its inverse
over the Hub's integrations (`*` at write, the others at their own level) is sent inverted
(`shorterAllowed`), since pinning hundreds of integrations passes a common proxy's 8 KB URL limit. Every Hub
gets the list as sent. A private Hub must be updated to windmillhub#250 for it: an older one reads
`*` as an integration's name, so lists too little, and refuses a list holding `none`, which leaves
the picker empty. Typed search reads Windmill's copy
of the Hub's search index, pulled at startup and then every `HUB_EMBEDDINGS_PULLING_INTERVAL_SECS`
(a day by default), so it trails the Hub: it can offer a script the Hub no longer flags
read-only, which the save then refuses, and it lists nothing in an integration allowed at Read
until a pull brings the flags.

The AI chat and the MCP server's `search_hub_scripts`, and the example scripts of
`get_hub_integration`, also return only the scripts the role allows (with `HubAllowance::allows` on
the server), and their instructions tell such a
role it may add those: the MCP access profile carries one bit for "allowed some integration", never
the list. The server's browse of one integration sends the Hub only that integration's entry, so it
needs no inversion; its typed search sends the list as set to Windmill's copy of the index.

A save resolves the rule before opening its transaction (`HubNaming::resolve`: the caller's role,
what it allows and the Hub's answer for every Hub path the save may name) and only decides inside it
(`HubNaming::check`), so an open transaction never waits on the Hub. A trigger or schedule edit
decides on the paths it adds, which it knows only once it has locked its row. The check runs when
a path is chosen, never when something saved fires, so a
saved flow, trigger or schedule keeps running after an integration is withdrawn or a script unapproved.

## Runs

`run` withdrawn makes a role view-only: its members see what folder and item rights grant,
runs, logs and results included, and start nothing. `gate_role_runs` sits on the jobs router and
refuses every path under `run/`, `run_wait_result/`, `run_and_stream/`, `run_inline/`, `restart/`
and `add_batch_jobs/` (GET included, which starts runs there), so a run route added under those
prefixes is gated for free. It lets through the dependency-lock and dynamic-select routes, which
`code` gates, and `run/workflow_as_code`, a step of a run already started. A dynamic select of a
deployed script or flow runs that runnable's code as the caller, so its handler checks `run`.
The three script
preview routes (`run/preview`, `run_inline/preview`, `run_wait_result/preview`) check `run` in
their handlers instead, after the exemption that lets a running job's SDK send a data table query
there, since jobs a view-only member owns still run as them. Callers that push
without the router check `check_role_can_run` themselves: the MCP per-runnable tools (which
`tools/list` also omits for such a role, along with the run endpoint tools), eval
experiment runs, members-only Slack agent shares (which run as the asking member), app component
previews, the websocket trigger test's URL runnable and email to a runnable's default address
(which runs as the owner of the token in the address). An MCP session token and the in-app AI session hold such a member to read-only, so neither offers a run tool. Resuming or approving a suspended step is not a run. Schedules and triggers keep
their own rights, apps run their runnables on the app's policy and are not gated, and a job
started by a schedule or trigger acts as its owner, so from inside it a view-only owner cannot
start further runs through the API either.

Unlike `fork`, withdrawing `run` makes a role restricted: it is an enforced gate on hot routes,
and the fast path is what spares every unrestricted caller a role lookup on each run. It does not
change seats: a role is a full seat by what it authors, not by whether it runs.

## MCP access

A role may carry an MCP setting beside its capabilities (`McpRoleSetting`), with the same edition
rules: Community sets it on a workspace's override of a default role, Enterprise on instance and
workspace-only roles too. A lapsed license freezes it where it freezes capabilities: on the
instance's role definitions and on workspace-only roles, while a workspace's override of an
instance role stays editable. The setting is one of `follow_role`, `read_run`, `read_only`, `runnables` (listed
scripts and flows as tools, nothing else) or `off`.
`runnables` is refused on an instance role, since the paths are a workspace's. The role editor lists it
only where it is stored: a defined MCP server shared with the members, over `off`, gives the same. The setting
is a maximum for every MCP connection of the role's members but those to a defined MCP server, whatever the token and whenever it was
made, and never widens one; the in-app chat does not read it. Layers fall through as capabilities
do, so `follow_role` is stored by a workspace lifting the instance's limit. It is not a capability:
it must not restrict a role, cost a seat or reach an authoring gate.

- Workspace admins are held to the setting of the role they carry, as `DisableDirectDeployment`
  holds them. A superadmin who is no member carries no role.
- `caller_mcp_limit` reads the member's role only where some role carries a limit. An error or a
  role no longer defined refuses, unlike `can_run`, which fails open.
- A connection to one workspace is served by the role, not the URL (`served_under_limit`):
  `runnables` gets the tools server whatever the token, and an `mcp:all` token under another limit
  the session toolset, since endpoint tools are never served under one. Where a connection covers
  several workspaces the list is one for all, so the limit refuses at call time.
- The connect page and the MCP tab of the home page read `workspace_access`, the same computation
  as `list_workspaces`, so a user is shown what they get rather than what they ask for.
- A selection intersects with the token's own (`McpScopeConfig::limited_by`).
- A defined MCP server (`/api/mcp/w/{workspace}/mcp/{path}`) is outside the setting, `off` included:
  its sharing decides who may use it, and `check_role_can_run` still refuses a role that cannot run.
- `runnables` may carry `instructions`, which the tools server appends to its own on `initialize`
  and `discover` for a connection bound to that workspace, whichever MCP URL it uses: only a
  connection spanning several workspaces gets none. Capped at 2000
  characters because clients truncate server instructions (Claude Code at 4096). Other access
  settings refuse `instructions`, since a session connection already reads the workspace's AI
  instructions, and the tools server does not.
- A lapsed license freezes it where it freezes capabilities, on workspace-only roles: it keeps
  applying and can be removed, not changed. An instance role's override stays editable.

## Forks

A member's role carries into a fork: the forker, and every member `copy_members` or
`add_admins_and_developers_to_forks` brings, joins the fork with the role they hold in the parent,
and the fork gets the parent's `role_overrides` so the name means the same there. A protection
ruleset's `fork_role_mapping` (`{ role here: role in the fork }`) replaces that role; where several
rulesets map one role, the first by name wins. A role named by a mapping cannot be deleted. A
fork's non-admin creator may add a parent member only when the mapping makes them a developer, so
re-adding cannot undo a mapping that restricts.

`fork`, like `visibility`, does not make a role restricted: withdrawing it from `developer` must not
turn every developer into an operator for the raw `is_operator` checks. So the fork routes read it
from the member's role (`caller_can_fork`), never through `caller_capabilities`' fast path.

`fork_data` lets a fork copy a data table's rows, not only its schema. The copy is a dump made with
Windmill's own login, so a role holding it gets every row of the data table in a workspace it may
then write code in, whatever it could read in the parent: it is withheld from every role,
`developer` included, until a layer sets it, and an admin always holds it (`RoleCapabilities::ADMIN`
in the role listings). It never covers a data table under roles, whose rows stay an admin's to copy,
since the copy would bypass the grants. It is read like `fork` (`caller_can_fork_data`) and does
not make a role restricted. The DB manager's import (`import_pg_database`) is not a fork and keeps
rows to admins.

## Who is restricted

`ApiAuthed::is_operator` means "this member's role is restricted", computed at authentication from
the role, never from `usr.operator` alone. Every gate fast-paths on it (`caller_capabilities`
returns `FULL` for an unrestricted or admin caller without reading the role), so it must stay
derived from the role: a stale flag lets a restricted member through. The authentication cache
holds it for up to 120s.

`ApiAuthed::capabilities` is the role itself, read for each request before its handler runs, so a
capability check inside a save's transaction, the Hub rule included, never needs a second
connection. It is read from the role caches and never stored with the cached login: storing it
there would need every role change to clear the login on every server, running jobs' tokens
included. An identity built outside a request has none, and `caller_capabilities` reads the role.

`usr.operator` is kept as "this role cannot write code", which is what clients that predate roles
read it as. A member's role is `usr.workspace_role`, or, while that is NULL, `operator` /
`developer` from `usr.operator`: rows written by paths that know nothing of roles stay meaningful.
The old `usr.role` column is unrelated and holds legacy display strings.

## Seats

A role that writes or composes anything costs a full seat; anything else half. Billing SQL cannot
merge capability patches, so `role_seat` materializes the author flag per role
(`workspace_id = ''` for the instance, a row per workspace override), rewritten by
`sync_role_seats` after every write to either setting. Every count reads it through
`AUTHOR_SEAT_SQL`, and usage telemetry reports builders (authors anywhere) against non-builders the
same way. A change that adds seats under an offline license is priced inside the transaction that
writes it, by `check_seat_cap_for_role_change`.

## Legacy `operator_settings`

`/operator_settings` still works: it is applied as an override of the `operator` role, dropping any
key equal to what the instance gives that role, and the payload is mirrored into the
`operator_settings` column for git sync and older servers. The migration moved every key a
workspace had changed from its default into `role_overrides.operator` the same way. The workspace
list still returns an `operator_settings` object for a restricted member, synthesized from its
role, alongside `role` and `capabilities`.

## In the settings document

`role_overrides` in the settings document (export `settings.json`, `settings.yaml`, git sync) is
the stored map, except that the entry of a role the instance does not define carries
`workspace_only: true`. The stored map cannot tell an override of instance role X from adding role
X, and the target of a promotion may lack X. So the apply refuses the whole document, dry run
included, before writing anything, if:

- an unmarked entry names a role the target instance does not define, unless the target workspace
  already has it as a workspace-only role (a file pulled before the marker existed), or
- a marked entry names a role the target instance defines.

The marker is never stored. Roles are written before every other setting, so an instance group
mapping in the same file can name a role it adds. A workspace-only role the file removes is kept
until a final write, after whatever named it has been rewritten, so the in-use check passes.

The document's `operator_settings` is derived from the effective `operator` role, not read from
the column: only the legacy endpoint rewrites the column, so after a role edit it holds stale
flags. A document that states `role_overrides` never applies `operator_settings`, and warns when
it was edited to disagree with the operator role. A document without `role_overrides` (pulled
before roles existed) applies it as before, diffed against the column.
