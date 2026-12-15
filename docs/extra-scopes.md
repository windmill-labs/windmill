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
| `variables:read:<path>` per `$var:` / `$jsonvar:` argument | Items the viewer passed |
| `resources:read:<path>` per `$res:` argument | Items the viewer passed |

An inline helper runs the caller's own code and gets none.

## How they travel

They ride on the identity (`windmill_common::db::Authed`), so:

- every job the token starts, and every flow step pushed with the job's permissions, inherits
  them (`job_authed`, `push`);
- an agent set to run as the caller keeps them (`run_agent_as`);
- a run of another user's runnable (`on_behalf_of`) is re-resolved without them;
- every JWT minted from the token carries them, and a `token` row cannot, so `tokens/create`
  refuses a token that has them (`create_token_internal`).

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
keep it from reading the caller's secrets; `confined` keeps it from going around them:

- **No writes outside the job runtime.** `confined_policy` in
  `windmill-api-auth/src/scopes.rs` gives every domain `Allow` (only `jobs` and `job_helpers`),
  `ReadOnly` or `Refuse`. A write elsewhere could store the caller's identity for later, where
  no limit applies: a schedule, a trigger, an `ai_agent` resource, a runnable deployed to run as
  its deployer, a published app, a token, an OIDC token.
- **No `ai` or `mcp` route.** The AI proxy resolves an AI resource's `$var:` credentials by RLS
  alone and sends them to the resource's `base_url`.
- **No data table whose connection depends on who asks.** A data table under roles connects with
  the roles of the job's identity, which is the caller. One not under roles connects as `admin`
  for everyone and stays reachable.
- A route whose domain is unknown is read-only.

## Adding a domain

`confined_policy` matches every `ScopeDomain` with no wildcard arm, so a new domain does not
compile until it is placed there. To place it, answer:

1. **Can a write in it create something that later runs or authenticates as the caller?** Then it
   is `ReadOnly` at most. `Allow` is only for the job's own runtime, and a new route there must
   not persist an identity either.
2. **Can any request in it, of any method, resolve a secret or open a connection on the caller's
   behalf without the variables and resources checks?** Then `Refuse`, or route it through those
   checks.
3. **Does it list path-based items?** Filter the listing with `build_scope_path_predicate` or
   `build_scope_path_filter`, so extra scopes on that domain apply to it.

## Adding a route in an existing domain

The compiler does not see these, so check them by hand:

- Resolve `$var:` and `$res:` with `get_value_internal` and
  `get_resource_value_interpolated_internal`. The `_past_extra_scopes` variants are `pub(crate)`
  to `windmill-store` for that reason.
- Open data table connections through `get_datatable_resource_from_db`.
- A handler taking an item path calls `check_scopes` with it.

## Known limits

- A worker older than the release that added `job_perms.extra_scopes` mints tokens without them.
- `jobs` reads are not limited to the job's own tree: a confined helper can list and read the
  caller's other runs, their arguments and results included. Limiting them would mean confining
  every job read route to a job tree, which the jobs handlers do not support today.
- A confined helper gets 403 on `ai/*` (so the SDK's AI calls fail), on
  `variables/list_contextual` and `resources/list_counts_by_type` (no path to check), and on data
  tables under roles.
