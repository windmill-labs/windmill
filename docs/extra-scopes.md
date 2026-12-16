# Extra scopes on job tokens

A job token can carry **extra scopes**: `job_perms.extra_scopes`, minted into the JWT's
`extra_scopes` claim and read back as `ApiAuthed::extra_scopes`. They limit the token on top of
what its user can, and on top of its `scopes`: a request must pass both.

Entries use the scope grammar (`domain:action[:paths]`, see `windmill-common/src/scopes.rs`),
plus two forms of their own:

- `<domain>:none` names a domain and grants nothing in it.
- `confined` is a reserved entry, described below.

**A domain the entries name is limited to what they grant there. A domain they do not name is
not affected.** That is the difference from `scopes`, which refuse every domain they leave out.
Only the server writes extra scopes; no API takes them from a caller.

## Who sets them

A deployed dynamic select helper runs its author's code with the viewer's identity, often as a
form loads, without the viewer choosing to run it. `run/dynamic_select` and the flow helper route
(`run_dynamic_select` in `windmill-api/src/jobs.rs`) push it with `confined_extra_scopes`:

| Entry | Why |
|---|---|
| `confined` | See below |
| `variables:none`, `resources:none` | Name both domains, so nothing else in them is reachable |
| `variables:read:<folder>/*`, `resources:read:<folder>/*` | The runnable's folder, which its author controls |
| `resources:read:<path>` per picked resource | See below |

**Rule for secret reads: a helper reads the variables and resources of its runnable's folder,
and the resource held by each input the deployed schema declares as a resource of a type
(`format: resource-<type>`) when that resource has that type, with the variables that
resource's value references; no other value of the request names anything it may read.** `picked_resources` and `resources_of_type` in
`windmill-api-jobs/src/execution.rs` build the list. The run form fills inputs from the link's
fragment, the schema's defaults and stored args, so the browser sends a helper only the `$res:`
values the viewer picked in a resource input on that page (`pickedResources.ts`); a seeded one is
left out until picked.

An inline helper runs the caller's own code and gets none.

A confined identity has no admin rights and no `wm_deployers` group (`Authed::
drop_confined_authority`, applied in `push` and when the token is read): those let a run name
any `on_behalf_of`. Its other groups and folders stay, as they are what it may see.
`workspace_protection_rule.bypass_groups` only matter for deploys, which it cannot do.

## How they travel

`push` takes a `ScopeCeiling`: the `job_token_scopes` and `extra_scopes` of the job the push acts
for. Whatever identity `push` resolves for the new job (the caller, an `on_behalf_of`, one it
re-reads from the database because no caller was passed), its `job_perms.extra_scopes` are what
both that identity and the ceiling allow (`intersect_extra_scopes`), and a confined result drops
admin and `wm_deployers`. So the confinement follows every job a confined token causes:

| Pushed by | Ceiling from |
|---|---|
| Every API route that pushes on a token's request | `caller_scope_ceiling`, read from the job's `job_perms` |
| Flow steps, branches, loops, subflows, failure modules, on-behalf-of steps | The root job's `job_perms` (`push_next_flow_job`) |
| AI agent tools | The agent job's `job_perms` |
| Workflow-as-code tasks (v1 through the API, v2 from the worker) | The workflow job's `job_perms` |
| Native retries, perpetual restarts | The original job's `job_perms` (`requeue_ceiling`) |

Pushes with no ceiling run as an identity the helper did not choose: schedules and triggers
(written by someone else, a confined token cannot write one), workspace and script error,
recovery and success handlers (an admin-configured handler identity), deploy-time dependency
jobs and every route a confined token is refused. Every JWT minted from the token carries the
extra scopes, and a `token` row cannot, so `tokens/create` refuses a token that has them
(`create_token_internal`).

## Where they are enforced

| Layer | Function | Checks |
|---|---|---|
| Route | `check_extra_scopes_for_route` (in `check_route_layer`) | Domain and action, path aside, like `scopes`; and `confined_policy` |
| Handler | `check_scopes` → `check_extra_scopes` | Domain, action and path |
| Listings | `build_scope_path_predicate`, `build_scope_path_filter` | Drop paths the entries do not grant |
| Stored values | `get_value_internal`, `get_resource_value_interpolated_internal` | The item, and every `$var:` a resource interpolates (`check_interpolation_scope`). A resource's own linked secret (`<path>_<field>`) is exempt. The resource cache is skipped. |
| Data tables | `get_datatable_resource_from_db` | `confined` only, see below |

## `confined`

A confined job runs code its caller did not write, with the caller's identity. Its other entries
keep it from reading the caller's secrets; `confined` keeps it from going around them. **What a
confined token may do, as an allow-list** (`check_extra_scopes_for_route`, `check_route_layer`):

- **Read** (`GET`, `HEAD`, `OPTIONS`) in any domain `confined_policy` marks `ReadOnly`, within its
  other extra scopes: what the caller can see, the variables and resources above, workspace
  object storage reads (`job_helpers`) under the caller's storage rules.
- **Follow its own run**: the routes about its own job (`is_own_job_runtime_route`: progress,
  root id, resume urls, a workflow-as-code checkpoint or task) and the by-id reads of a job of
  its own run (`confined_job_read_target`, `flow_run_read_route_job`: state, logs, args, result,
  flow user state).
- A workspace-less read a job token reaches at all (`check_job_token_for_global_route`).
- **List the resources the caller sees** (`resources/list`): paths and metadata only, without a
  filter on values, so a helper can offer "every resource of type X" whatever its folder.

Everything else is refused, with a message that says what was refused and why:

- **No write, run, resume, approval or cancel**, in any domain, `apps_u/execute_component`
  included. A write could store the caller's identity for later (a schedule, a trigger, an
  `ai_agent` resource, a deploy, a token); a run or approval acts as the caller now.
- **No job route that is not about its own run**: other jobs' runs, args and results.
- **No `ai`, `mcp` or `oidc` route.** The AI proxy resolves an AI resource's `$var:` credentials by
  RLS alone and sends them to the resource's `base_url`; an OIDC token is a credential of the
  caller that outlives the job.
- **No route whose domain is unknown**, and no method other than the standard ones.
- **No data table whose connection depends on who asks.** A data table under roles connects with
  the roles of the job's identity, which is the caller. One not under roles connects as `admin`
  for everyone and stays reachable.

### Loading with the form

A deployed helper loads its options as the form opens, without the viewer asking, only once
every worker runs `MIN_VERSION_SUPPORTS_CONFINED_HELPERS`: the form sends `load_on_mount`, and
below that version the server answers 412 and the form loads the options when the viewer opens
the input. The minimum version only sees workers: an API replica older than the release that
added `extra_scopes` ignores the claim, so roll servers before relying on it.

## Adding a domain

`confined_policy` matches every `ScopeDomain` with no wildcard arm, so a new domain does not
compile until it is placed there. To place it, answer:

1. **Can a write in it create something that later runs or authenticates as the caller?** It is
   `ReadOnly` at most, which refuses every write anyway. `OwnJob` is only for the job runtime.
2. **Can any request in it, of any method, resolve a secret or open a connection on the caller's
   behalf without the variables and resources checks?** Then `Refuse`, or route it through those
   checks.
3. **Does it list path-based items?** Filter the listing with `build_scope_path_predicate` or
   `build_scope_path_filter`, so extra scopes on that domain apply to it.

## Adding a route in an existing domain

The compiler does not see these, so check them by hand:

- A `GET` route is reachable by a confined token in a `ReadOnly` domain: it must not change state,
  start anything or resolve a secret outside the checks below. A route a helper needs about its
  own job goes in `is_own_job_runtime_route` or `confined_job_read_target`, keyed on the job id.
- A route that pushes a job passes `caller_scope_ceiling` to `push`.

- Resolve `$var:` and `$res:` with `get_value_internal` and
  `get_resource_value_interpolated_internal`. The `_past_extra_scopes` variants are `pub(crate)`
  to `windmill-store` for that reason.
- Open data table connections through `get_datatable_resource_from_db`.
- A handler taking an item path calls `check_scopes` with it.

## Known limits

- A worker older than `MIN_VERSION_SUPPORTS_CONFINED_HELPERS` does not carry the confinement to
  the jobs a helper causes on the worker; the form does not load helpers by itself until every
  worker has it.
- A confined helper gets 403 on `ai/*` (so the SDK's AI calls fail), on `oidc/*` (`getIdToken`),
  on `variables/list_contextual` and `resources/list_counts_by_type` (no path to check), on
  object storage writes and connection settings, on `setState` (a resource write) and on data
  tables under roles.
