# Auth surface: facts that are easy to get wrong

Symbols, not line numbers, are cited: they drift less.

- **Credential precedence** (`windmill-api-auth/src/auth.rs` `extract_token`): `Authorization: Bearer`
  → `token` cookie → `?token=` query param. A URL with `?token=` is a credential on every route, but
  an existing cookie wins over it, except on a GET from another site or one the browser sent
  without the user or a script choosing it, and on any request starting a job that
  `job_cookie_refusal` refuses (`query_token_outranks_cookie` in `request_site.rs`): there
  `?token=` is used and the cookie ignored, so an embedded or linked `?token=` URL works for a
  signed-in viewer and a junk one fails instead of acting as the viewer.
- **The cookie counts only on requests from the instance's own origin**
  (`windmill-api-auth/src/request_site.rs`). On a non-GET/HEAD/OPTIONS request `extract_token`
  sets the cookie aside unless `Sec-Fetch-Site` is `same-origin` or `none`; without that header
  (plain http, old Safari), `Origin`, then `Referer`, must name the request's `Host`,
  `X-Forwarded-Host` or `BASE_URL` host (ports ignored); with none of the three the request is
  not from a browser page and keeps the cookie. A set-aside request authenticates as if it had
  no cookie: on its `?token=` if any, else anonymously on optional-auth routes, else 403.
  `SameSite=Lax` sends the cookie to every sibling subdomain, so `same-site` counts as foreign.
  `SESSION_COOKIE_TRUSTED_ORIGINS` (comma-separated hosts or origins, `*` for all) admits named
  sites for every check here.
- **A job starts on the cookie only from a script of the instance's own page**
  (`run_request_guard` in `windmill-api/src/csrf.rs`, on the routes `is_job_start_path` names:
  `run*`, `restart`, `add_batch_jobs`, every method but OPTIONS). With Fetch Metadata present the
  request must have mode `cors` or `same-origin` and `Sec-Fetch-Dest: empty` or no destination
  at all (browsers send both headers; Node's `fetch`, which installed CLIs run on, sends
  `Sec-Fetch-Mode: cors` alone). A GET opened as a
  page instead gets a "Run from link" page whose Run button reloads the URL with `wm_confirm`, a
  60 s HMAC bound to the session and the URL, which the guard accepts on a page load and strips
  before the handler. A form POST gets a refusal page, a frame a framable one naming `?token=`,
  and anything else a JSON 403. Without Fetch Metadata the request passes, but a non-GET body must
  be JSON. Bearer and `?token=` requests are not judged here.
- **Other GETs that act** go through `CrossSiteGetGuard`, which refuses a cookie GET the browser
  sent without the user or a script choosing it (`intent_refusal`): only mode `cors`/`same-origin`
  with `Sec-Fetch-Dest: empty` or no destination, or a `document` navigation with `Sec-Fetch-User: ?1` or
  `Sec-Fetch-Site: none`, passes. The signed approval links (`jobs_u/resume|cancel` GET) take
  only this check: their signature authorizes them, the cookie only names a default approver.
- **`AUTH_CACHE`** caches a token's identity for 120 s. Deleting a token row purges it only for
  some rows: the delete trigger (`notify_token_invalidation`, last replaced in
  `migrations/20261106141303_mcp_oauth_token_delete_revokes_grant.up.sql`) notifies every
  instance for `session` and `mcp-oauth-*` rows, within the notify poll (≤10 s), and
  `delete_token` also evicts at once on the instance serving it. Other labels deleted by other
  paths stay cached until the TTL, which ignores the token's own expiration. Deleting a workspace
  drops every entry under its id (and `API_AUTHED_CACHE`'s), at once on the instance serving it
  and elsewhere through `notify_workspace_auth_reset` within the poll, since the id can be created
  again. A rename frees no id: the old one stays archived until deleted.
- **Deleting a live MCP OAuth access token revokes its refresh grant**, by whatever path: the same
  trigger marks the `mcp_oauth_refresh_token` row issued with it (`access_token_hash`) revoked, so
  only that client's connection ends. A token past its expiration keeps its grant, since the
  expiry sweep deletes it and its client must still refresh. A client idle past its access
  token's 7 days therefore has no row left to delete: what ends a user's access calls
  `revoke_mcp_oauth_grants` (`windmill-api-users`), which also deletes grants without a live
  token and codes not yet exchanged — a password change or reset, disabling or deleting the
  account, leaving the instance, offboarding, SCIM deactivation and removal, and (for the
  grants bound to that workspace) removal from a workspace. The grant lock
  (`lock_mcp_oauth_grants`) is the user's `password` row, shared while issuing a grant and exclusive while revoking, because every path
  that changes a user locks that row before their tokens: a refresh takes it, then its
  access-token row, then its grant, the order the trigger also follows. A new path that writes a
  user's tokens and may revoke must lock that row first too. `leave_workspace` deletes no tokens
  and revokes nothing; `leave_instance` deletes every token of the account, as `delete_user` does.
- **Deleting one's own account** (`POST /users/delete_account`, `users.rs`) is cloud-only, needs
  unrestricted credentials and refuses a superadmin or devops account. `leave_instance` keeps the
  `usr` rows; this one removes each membership through `delete_workspace_user_internal`, without
  the git sync commit `delete_workspace_user` also makes. It deletes no workspace: the client deletes the picked ones first, one `workspaces/delete` each, so a failure
  leaves an account to retry from. It refuses while the account is the only admin of a workspace on
  a paid plan, whose billing settings nobody could reach afterwards.
- **Two-factor (TOTP) guards `POST /auth/login` only** (`windmill-api-users/src/totp_ee.rs`,
  with a stub in `totp_oss.rs`; a build without `enterprise` allows it for one user). The
  password is checked first, so "Two-factor code required" tells only someone who knows the
  password that a code is needed. Every other way into a session skips it on purpose: OAuth and
  SAML (the provider owns the second factor), login links (minted by a superadmin, who can reset
  the second factor anyway, and never for a superadmin or devops account), and `GET /users/refresh_token` (a session already exists).
  Authenticator codes are single-use (`totp_last_step`), and so are the ten recovery codes, stored
  as salted argon2 hashes (a code carries about 52 bits, too few for a plain digest) and are
  accepted wherever a code is. Wrong codes are capped per account at 5 a minute on the
  `password` row, so the cap holds across servers; the caller commits the count even when it
  refuses the code. Without that cap, a known password leaves a 6-digit code as the only barrier.
  Enrolling (`setup`) asks for the password again, so a stolen session cannot add its own
  authenticator and lock the owner out of password login. A superadmin removes a lost second
  factor with `POST /users/totp/reset/{user}`. The secret is
  encrypted under the `admins` workspace key, and rotating that key re-encrypts it
  (`set_encryption_key`); a secret left under an old key locks its user out. The global user
  export leaves it out, as its files end up in git: an overwrite keeps the second factor of every
  account it reinstates, and a push to another instance arrives without one.
  The `require_totp` instance setting (enterprise only, `totp::required`) makes a password login
  without a second factor answer "Two-factor setup required" once the password matched. The
  account then enrolls before it has any session, through `POST /auth/login/totp/setup` and
  `/auth/login/totp/enable`, which take the password again on each call; `enable` turns the
  factor on and mints the session in one transaction, so no session exists without it. While
  required, `disable` is refused; a superadmin `reset` is not, and sends the user back through
  enrollment. Sessions minted before the setting was turned on stay valid until they expire,
  but `refresh_token` no longer renews one for an account without a second factor, so it ends
  within `MAX_SESSION_VALIDITY_SECONDS` and the next login goes through the setup. The app
  warns in its last 30 minutes, and enrolling from the settings restores renewal.
  Until an account enrolls, its password is its only factor: whoever logs in with it first
  enrolls their own authenticator, so a password already stolen is not protected, and the owner
  needs a superadmin `reset` to recover. Turning the factor on (in settings or at login), off,
  regenerating its recovery codes and a superadmin `reset` each email the account's owner when
  SMTP is set up (`totp_ee::notify`), after the change has committed, so a change made with a
  stolen password or session reaches the owner.
- **Sessions** are `token` rows with `label='session'` plus the HttpOnly `token` cookie, minted only
  by `create_session_token` (`windmill-api-users/src/users.rs`). `GET /api/users/refresh_token`
  mints one for any non-job token but returns plain text, no redirect.
- **The readable `wm_session` cookie** is a hint of the session (a salted hash of the token, so it
  grants nothing), mirrored onto every response that sets or clears `token`, by middleware
  (`windmill-api/src/session_hint.rs`) rather than at each cookie site, so a new site gets it
  for free. The frontend renders a reload as the user `whoami` last confirmed only while the
  hint still matches the one stored with them (`frontend/src/lib/lastSession.ts`): logout,
  expiry or another login changes or drops it. A session revoked server-side keeps its hint,
  so until `whoami` answers that browser still renders as its own last user.
- **`tokens/impersonate`** (superadmin) returns a multi-use token and sets no cookie.
- **Token path scopes are applied by each handler.** The route-level check
  (`windmill-api-auth/src/scopes.rs` `scope_grants_access`) matches a scope's domain and action
  only, so `folders:write:f/a` passes every `folders` write route. A handler that acts on a path
  or name from the request calls `check_scopes(&authed, || format!("<domain>:<action>:<path>"))`
  (folders and groups as `f/<name>` and `g/<name>`), on both paths of a move, and a listing filters
  with `build_scope_path_predicate` or `build_scope_path_filter`. This holds for domains the token
  forms offer without a path too (`acls`, `drafts`, `capture`): the API stores a path written there.
- **Token risk flags** (rights the token was minted with and no scope narrows, not bound to a
  workspace, no expiration, unused 90 days) are computed once, by the `token_risk` view, which also
  marks the tokens the server expires or renews on its own (`self_managed`, no flags). The user's
  `tokens/list` and `tokens/risk_counts` and the superadmin review read it: its counts
  (`tokens/risk_counts_as_super_admin`) in CE, its list (`tokens/list_as_super_admin`, cursor-paged
  on `(last_used_at, token_prefix)`) and `tokens/delete_as_super_admin/{email}/{prefix}` in EE
  (`users_ee.rs`); `frontend/src/lib/components/settings/tokenRisks.ts` only words the flags.
- **`GET /api/tokens/introspect`** describes the credential presenting it, never one named in
  the request, and resolves it in the handler rather than through `ApiAuthed`: the route layer
  would refuse a scoped token there, and a workspace-bound one does not resolve there. Its
  route verdict is `check_route_layer` (`windmill-api-auth/src/auth.rs`), the function the auth
  extractor runs, plus the runnable scope of the run-by-path endpoints (`run_by_path_scope`); a
  handler that checks a scope of its own and is missing there gets an over-reported "allowed".
- **Instance rights come from the account, never from `is_admin`.** `is_instance_admin` and
  `require_instance_admin` (`windmill-api-auth/src/lib.rs`) are superadmin checks by email, as
  `require_super_admin` is; `ApiAuthed::is_admin` is a claim about a workspace. Both JWT arms
  (`jwt_` in `auth.rs`, `jwt_ext_` in `ee.rs`) therefore clear `is_admin` on a route that names no
  workspace, and a JWT whose claims name workspaces (every one the server signs, and an external
  one with `workspace_id`/`workspace_ids`) is held there to
  `check_workspace_bound_token_for_global_route` (`scopes.rs`): the job-token list plus
  `workspaces/users` and `workers/list`, which the session and MCP tools read, and `DELETE
  workspaces/delete/{id}` for a workspace the token names (`delete_fork`, whose
  `only_delete_forks` keeps it to the fork's owner or a superadmin: the cloud also lets a workspace
  admin delete, under unrestricted credentials only). `jwt_workspace_binding`
  (`auth.rs`) reads the binding by stripping prefixes exactly as the auth arms do, repeats
  included, and holds a payload it cannot read as bound: a mismatch would let a token past the
  list. A workspace-bound
  `token` row resolves on no global route, except the version routes (`/api/version`,
  `/api/openapi.{yaml,json}`), where `token_resolution_workspace` (`auth.rs`) resolves it in its own
  workspace so that it reads the exact version. `route_classes_tests.rs`
  (`no_route_without_a_workspace_reads_the_admin_claim`) reads every router mounted outside
  `/w/{workspace}` and fails when a handler reads the claim.
- **`max_token_expiration_days`** caps `POST /users/tokens/create` and `tokens/impersonate`, by
  shortening the stored expiration (`cap_token_expiration`), never by refusing: `wmill user
  create-token` and the editor's language-server token pick a lifetime without reading the
  setting, and CLIs already installed never will. The CLI authorization page (`/user/cli`) reads
  it only to offer the lifetimes that would be kept (30 days by default). The CLI signs in again
  on its own when its token expires, which is why the authorization page labels it
  `cli-login:<username>` (kept out of `is_user_token` so its expiry does not email the user) and
  creates it with `unbounded_mint_expiry` by default (see the next item).
  `wmill workspace login` replaces a profile's token before it expires, and revokes the previous
  one only when that label shows the browser login minted it. A token
  owned by a service account is exempt: one in the workspace the token names, or in any workspace
  for a workspace-less token (for `tokens/impersonate`, the impersonated account). Any workspace
  admin can therefore create and impersonate a service account to hold an uncapped token, so the
  ceiling bounds personal tokens only. Only the stored expiration is capped: the auth lookup never
  reads the setting, so tokens that exist when it is turned on or lowered keep theirs, including
  none. Deliberately outside it: server-side mints (`create_token_internal` callers such as native
  trigger webhook tokens, which never expire for GitHub and Nextcloud), and tokens with their own
  fixed lifetime that outlive a short ceiling: sessions (`MAX_SESSION_VALIDITY_SECONDS`, 3 days, and
  re-mintable through `GET /users/refresh_token`) and MCP OAuth access tokens (7 days, with a
  rotating 30-day refresh token). Any logged-in user can read the setting through `GET
  /settings/global/{key}`, which the token form uses to offer only expirations within it. The
  settings API and config sync reject any value `parse_max_token_expiration_days` cannot read, since
  the token routes would read it as no ceiling; `parseMaxTokenExpirationDays` in the frontend must
  accept exactly the same values.
- **A token's own tokens expire no later than it does** (`minted_token_expiry_limit`), in
  `tokens/create` and when a token's expiration is changed. Exempt: a browser session, and a token
  carrying `unbounded_mint_expiry`, which only a session can set (`create_token` refuses it from
  any other caller, and `create_token_internal` drops it) and which is never passed on. It is the
  `unbounded_mint_expiry` risk in `token_risk`, reported even on a `self_managed` token, and the
  `users.token.create` audit entry records it. Past that ceiling an expiration the request names
  is refused with a 400 when the caller is a token a person holds; a job token or an
  `impersonation:` token is shortened instead, since the SDK's `create_token` in a job and the
  editor's language-server token ask for a fixed lifetime longer than theirs. The stored expiration
  comes back in the `x-windmill-token-expiration` header. The expiry sweep audits each user token it
  deletes as `users.token.expire`, under `global`.
- **A token's label decides whether its expiry raises alerts.** When `delete_expired_items` removes
  an expired `token` row, the monitor emails the owner and raises a critical alert (if enabled);
  rows registered by `register_token_expiry_notification` also get an "expiring soon" warning first,
  except a token whose whole lifetime fits in `TOKEN_EXPIRY_WARNING_DAYS` (7), which gets no row
  since the warning would arrive minutes after it was created. Neither happens when `is_user_token`
  (`windmill-common/src/auth.rs`) reserves the label, so a token the system mints for itself,
  whether from the backend or from the frontend through `tokens/create`, needs a reserved label. An
  `ephemeral-` prefix needs no other change (keep it clear of `is_server_minted_label` if minted
  through `tokens/create`); a new prefix also goes into the SQL and Svelte mirrors that function's
  doc lists.
- **A token carries its owner's superadmin and workspace admin rights only when minted with
  them** (`token.super_admin`, `token.admin`). `super_admin` lets a token into a workspace its
  owner is not a member of and makes a workspace-less MCP token list every workspace; on any row
  but a session it also decides the superadmin routes, which otherwise key off the account's
  email: the auth lookup sets `ApiAuthed::super_admin_withheld`, read by `require_super_admin`,
  `is_super_admin_authed` and `require_devops_role`, and `admin = false` caps `is_admin` there
  (`admin_withheld`, also read by the cross-workspace `usr.is_admin` checks). `POST
  /users/tokens/create` and `tokens/impersonate` withhold both unless the request sets them;
  `create_token_internal` called directly (server-side mints) inherits them from the owner,
  except for an MCP token's superadmin. Either way a token never gets rights the minting
  credential withholds, and `GET /users/refresh_token` refuses one that withholds rights the
  account holds, since a session carries them all. A job started by such a token runs with its
  capped `is_admin` (and a `$WM_TOKEN` cannot reach `tokens/create`); but what the token deploys
  or schedules runs later as its owner (`fetch_authed_from_permissioned_as`), with every right of
  the account but superadmin, as with scoped tokens. **A stored run identity is never a superadmin
  acting**, whoever it names: triggers, apps and captures rebuild it with
  `fetch_api_authed_from_permissioned_as`, which sets `super_admin_withheld`, and schedules, flow
  steps and tasks lift custom tag restrictions only for the reserved internal identities
  (`run_identity_lifts_tag_restrictions`). So where the custom tags are checked, only a superadmin
  starting a job directly, from their session or a token minted with superadmin, may use a tag
  reserved for other workspaces. A job whose tag was stored with a runnable (a deployed app's
  components, a relock, a restart, handlers, asset subscribers, CI tests) goes through
  `check_tag_reserved_for_push`, which judges only tags a workspace-restricted custom tag
  covers; script and app deploys refuse such a tag up front. Every call of `push` either checks
  or is listed, with its reason, in `windmill-queue/src/push_tag_sites_tests.rs`. Losing
  superadmin follows the owner without help from the caller: the deferred trigger `password_superadmin_demote_tokens` clears the column on every
  token of an address that, at commit, no longer has a superadmin `password` row (demotion,
  deletion, an import's delete-and-reinsert), and evicts each through `notify_token_invalidation`.
  An email change does not fire it, since SCIM's rename leaves the tokens under the old address.
  A promotion grants it to no existing token. The MCP OAuth approve
  stores the `super_admin` and `admin` requests on its code and refresh rows, and each exchange
  re-checks `password`; `admin` is off unless the consent page's "Workspace admin rights" is on
  (rows approved before the column existed keep it on). A new path minting a token must ask the same questions, or it reaches a different
  set of workspaces than the others. What withholding admin costs is reported, not enforced,
  in `windmill-api/src/admin_reliance.rs`: `POST /tokens/admin_reliance` lists what a token of
  given scopes reaches only through the caller's admin role (the token forms and the inspector
  show it), and `hint_withheld_admin` appends a hint to a workspace route's refusal when the
  credential withholds admin its owner holds there. A new admin-only action belongs in its
  `ADMIN_ONLY` list.
- **Editing a token widens it only as far as the caller could mint it**
  (`tokens/update_scopes`, `tokens/update_limits` for expiration and `allowed_ips`). Narrowing is
  always allowed; a change that widens any of them (scopes outside the stored ones, a later or
  removed expiration, networks outside the stored list or none) must leave a token
  `ensure_grant_within_caller` accepts: scopes within the caller's, no superadmin unless the caller
  is unscoped and carries it, no admin the caller withholds, networks within the caller's. A later
  expiration goes through `cap_token_expiration` and, unless the caller is a session, is refused
  past the caller's own (`caller_credential_expiry`); changing it re-registers the expiry warning.
  Scopes edited on an MCP OAuth sign-in are carried to its refresh grant, unless they leave the
  token unrestricted.
  Only user tokens (`is_user_token`) take limit edits, and only they or an MCP OAuth sign-in widen
  scopes: a system token is minted narrow for wherever it is handed. Every job token is refused,
  since `$WM_TOKEN` is unscoped and narrowing breaks whatever holds the token.
- **A token's history replays from the audit log.** `users.token.create` and `users.impersonate`
  record everything the row holds (`TokenAuditGrant`), and each edit records its fields before and
  after (`update_limits` also which fields were asked for, and the requested expiration when the
  ceiling shortened it). A new token path or column must keep both, or the chain breaks. Not
  audited: the superadmin-demotion trigger, the expired-token sweep, and refused edits.
- **Every superadmin route refuses a job token**: `require_super_admin`
  (`windmill-api-auth/src/lib.rs`) errors on `authed.job_id.is_some()`. A script that needs
  `users/create`, `tokens/impersonate`, `set_login_type`, … must use a dedicated superadmin user
  token stored as a secret, never `$WM_TOKEN`. Token scopes cannot narrow superadmin routes,
  except `users:provision` (`windmill-api-auth/src/scopes.rs`): a superadmin token carrying it
  reaches only an exact list of `/api/users/*` routes (exists, create, delete, login links,
  onboarding profile, trial offer, the user list), whatever its other scopes, and creating,
  deleting or linking a superadmin or devops account is refused, as is creating an address an
  instance group would promote. A login link is a session as its account, so the token acts
  as any ordinary account through one. Dropping the scope from a token counts as widening it.
- **A job token lasts as long as its job**: the `jwt_` arm (`job_token_job_live`) accepts one
  only while its `job_id`, or a job up its `parent_job` chain, is in `v2_job_queue`, read through
  a 30 s cache, so it stops working within about a minute of the job ending. The ancestors are
  load-bearing: the worker keeps a finished step's token to fetch earlier results for the next
  steps' inputs, up through every enclosing flow. Checking only the root is not enough: an error
  or success handler flow is a child of the job it handles, which has already ended. A test
  minting a job token needs a queued job (`queued_job_id`).
- **A dynamic select's job token is never admin**: `run/dynamic_select` runs the runnable's
  helper as the viewer, often as a form loads, so it pushes with `is_admin` false
  (`job_authed` in `windmill-api-jobs`), which `job_perms` and the minted token keep. A script
  deployed to run as its owner keeps the owner's rights.
- **Write access to a folder steers its readers' AI chat.** An `ai_instruction` resource's body is
  delivered to the global chat of everyone who can read the resource, with no opt-in, whenever the
  chat touches a path under its folder (`copilot/chat/folderInstructions.ts`); the chat then acts
  with that reader's permissions, outside the folder too. `ai_skill` bodies are likewise in play
  for every reader until turned off. An `ai_review_instruction` steers the AI review of every
  deployment request touching its folder, for anyone who can read it in the parent workspace
  (`deploymentRequest/aiReview.ts`); a fork's own copy is never read. The prompt tells the model to
  keep reporting secrets and unintended deletions whatever they say, but that is a request to the
  model, not enforcement: an instruction body can still talk it out of them. The resource ACL is the only
  control, so granting write on a folder grants that influence.
- **Restricted job tokens** (`job_token_scopes` on scripts and flows): a job's effective scopes
  are stored on its `job_perms` row at push and minted into its token
  (`create_token_for_owner`); an empty set is minted as `NO_API_ACCESS_SCOPE`, since
  `scopes: Some([])` reads as unscoped. Every `push` takes a `scope_ceiling`, and the job gets the
  ceiling ∩ the target's own setting: flow steps take their flow job's, agent tools their agent's,
  WAC children their parent's, retries the run they replace, and API pushes the calling job's
  (`caller_scope_ceiling`) — a scoped user or webhook token caps nothing; a fork's post-fork
  script is such a push, under the forking request's ceiling. The row is swept once a
  job leaves the queue, so a restart of a completed flow takes the flow's current setting. Schedules,
  triggers and error/success handlers start from the target's own setting. A restricted token
  keeps only the runtime routes about its own job (`is_own_job_runtime_route`) and the reads of
  its own flow run (`flow_run_read_route_job`, checked against its lineage: the orchestrator
  evaluates a step's `results.x` with the token of the step that just finished). That lineage is
  trusted, so a restricted job token, even an admin's, can only place a job it starts in its own
  run (`unclaimable_run_lineage`); a route that
  authenticates a token itself instead of through the route layer must call
  `check_job_token_scope`. A restricted job never runs on a dedicated worker, which shares its
  process between jobs. `$var:`/`$res:` args are resolved through the API with the job's
  own token, so they need read scopes. An AI agent or AI decision step on `$ai_settings`, or a script
  using the SDK's AI settings connection, calls the AI proxy with the job's token on every model
  call, so it needs `ai:write`; it is deliberately not an own-job
  route, since it spends the workspace's AI budget. A deploy that omits the setting keeps the deployed value
  and `null` clears it, so an unaware client cannot drop a restriction; setting one is refused
  until every worker supports it, since an older worker mints without it. The OIDC
  `job_token_scopes` claim is the presented token's scopes, not the runnable's setting, so a
  verifier sees what the job could reach and a token minted without the restriction shows as
  unrestricted. The setting belongs to
  the deployed version: an older script hash run by hash runs with that version's setting (a
  restricted caller still caps it). Write scopes on scripts, flows, schedules or triggers let a
  job escape its restriction.
- **A dedicated worker's process runs code outside `main` with a workspace admin token** (a JWT
  for the `dedicated_worker` identity, never super admin, scoped to `scripts:read`,
  `resources:read` and `variables:read`: the imports it fetches and what its start-up code
  reads); each job then gets its own job token.
  So only admins deploy a script or flow with `dedicated_worker`. The scripts it imports and a
  flow's steps run there too, but anyone who can write them may still deploy them, as for any
  script an admin runs: the editor warns that they should live where only admins write. A flow
  without the flag gets no dedicated process even when a worker group names it. Squashed loops
  start with the flow caller's own job token instead.
- **A remote deploy token is a credential for another instance**, held per account and workspace
  (`remote_deploy_token`, encrypted under the workspace key, re-keyed by `set_encryption_key`).
  Its `email` references `password(email)` with `ON DELETE/UPDATE CASCADE`, so whatever deletes or
  renames an account takes the token along and a recycled address cannot inherit it; removal from
  a workspace deletes it explicitly (`delete_workspace_user_internal`, both `leave_workspace`). The
  row records the target it was granted for, and
  `remote_deploy::proxy` only sends it to a target still matching the workspace setting, so
  re-pointing the setting cannot redirect anyone's token to a URL of the admin's choosing.
  `require_own_credentials` refuses job, scoped and read-only tokens (on `set_target` too): the
  stored token carries none of their restrictions. The proxy turns the local session into a remote
  bearer credential, so every ambient-cookie vector becomes one on the remote: its URL carries the
  row's random `proxy_key` (a link riding the `SameSite=Lax` cookie cannot know it; a header would
  do, but the frontend's only per-call hook is the global `OpenAPI.HEADERS`, whose mere presence
  switches every download to in-memory blobs). The key is served `no-store`, withheld from the
  credentials `require_own_credentials` refuses, and masked in this instance's own request logs
  (`RedactedUri`, used by the request span and the log context); a reverse proxy in front still
  writes the full path to its access log. `connect` names the target the token was obtained for
  and is refused, before the token is sent anywhere, if the workspace now points elsewhere; the
  token only ever goes to that target. It takes no lock against what clears these rows (a removal
  from the workspace, a target change, a key rotation): their writers take the account, membership,
  key and settings rows in every order, so any lock held there could close a deadlock. A row can
  therefore land after one of them ran, however long its remote call took, and every read
  (`load_connection`) voids it instead, by identity rather than by comparing times: the connect
  records, before its remote call, the target setting's version (`remote_deploy_target_changed_at`)
  and the `created_at` of the owner's membership, and the row counts only while both are still
  the same (or the owner is a superadmin) and it decrypts. So a target set A → B → A, or a
  removal and re-add, voids it whatever the clocks say. A superadmin with no membership is bound
  through the credential making the request instead: the insert requires its `token` row to
  still exist, and `delete_user`, `leave_instance`, offboarding and SCIM removal delete an
  account's tokens, so an address deleted that way and re-created during the call does not
  inherit the connection (a JWT, having no row, cannot connect a workspace its owner is not a
  member of). A member's connect across an account re-creation is not covered: an address is not expected to pass
  to another person. A disconnect empties and stamps the row
  (inserting one if needed) rather than deleting it, `connected_at` is when a connect started,
  and the connect's upsert leaves a row stamped after that alone, so an older connect cannot undo
  a disconnect or a newer connect. Connecting by redirect: the remote's
  `/user/remote_deploy_authorize` page
  mints a token bound to the one remote workspace (`remote-deploy:<source host>`, a label
  reserved in `is_user_token` so its expiry emails nobody) only on an
  explicit Authorize, only for a callback whose path is `/remote_deploy/callback`, and refuses to
  render inside a frame; the token travels in the fragment, and the callback checks a single-use
  `state` the drawer stored, so no other page can plant a token as the user's. The proxy also refuses a path the URL parser would rewrite,
  serves every response under `CSP: sandbox` + `nosniff`, forwards only the method, query, body,
  content-type and accept — never this instance's cookie or token — and turns the target's 401
  into a 502, because the browser logs the user out of *this* instance on an unhandled 401.
- **`login_type`** (`password` table) is a free-form `VARCHAR(50)`. Password login and password
  reset require `login_type = 'password'`; `set_password` also accepts `pending_oauth` and turns
  the account into a `password` one in the same statement (an account created ahead of its owner
  gets its first credential that way, or through the OAuth claim below).
- **Choosing the account's own password takes a credential holding all of the account**
  (`require_unrestricted_credentials` in `windmill-api-auth`): `POST /users/setpassword`, and
  `set_password_of/{user}` naming the caller, refuse a job, read-only, scoped or `allowed_ips`
  token, and one withholding admin or superadmin rights the account holds, since a login with the
  new password is a session with none of those limits. It takes no current password: a session or
  an unrestricted token already acts as the account, and a `pending_oauth` account has none.
- **`RequireSso` protection rule** (workspace-level, `check_new_member_sso` /
  `check_password_login_allowed` in `windmill-common/src/workspaces.rs`): a `password` account
  held by it (not a service account, not a bypasser by username or group, admins included) cannot
  join the workspace, and no member it holds can become a `password` account. It gates both
  transitions, never sign-in: password members already in the workspace keep logging in, which only
  the instance's `disable_password_login` stops. A new path that seats a member or writes
  `login_type = 'password'` (or a password on a `pending_oauth` account) must call the matching
  check in the transaction that writes. The two checks take no lock, so a join and a password
  switch of the same account at the same instant can both pass; the automatic joins (domain auto-add and auto-invite,
  instance groups) skip the user instead of failing, and a git sync pull into a fork fails rather
  than seat a held sync identity. The
  superadmin instance import (`POST /users/overwrite`) restores accounts as given, unchecked.
- **Sign-in rate limits** key on the enforced client address (`ClientIp`), never the
  Cloudflare-attributed one: a `CF-Connecting-IP` the caller can set would give it a fresh key
  per request. Password login, its TOTP setup and login links use `login_rate_limit`
  (`LOGIN_RATE_LIMIT_*`, per address and per account active on cloud or when set);
  `request_password_reset`, `reset_password` and the OAuth/SAML sign-in starts and callbacks use
  `auth_rate_limit` (`AUTH_RATE_LIMIT_*_PER_IP`, `0` turns one off; the SSO one is active on
  cloud or when set, since an office behind one address signs in through it). Both count per
  wall-clock minute in each server's memory, so N servers admit N times a limit; every 429 there
  carries `Retry-After`, the rest of the current minute (a lower bound for the TOTP lockout,
  which runs a minute from its first failure). The one limit that holds across servers is a
  reset link per account per `PASSWORD_RESET_EMAIL_COOLDOWN_SECS` (300), decided under the account's `password` row lock
  from the `magic_link` row's age, so a repeat request neither mails again nor voids the link
  already sent. `request_password_reset` looks at the account only after replying, and a login
  naming no password account still verifies a hash, so neither tells which addresses have one.
- **Login links** (`login_link` table, `POST /users/login_links` superadmin-only,
  `GET /auth/login_link/{token}` unauthenticated): single-use, ≤15 min, a session cookie and a
  302 to a same-origin `rd`. `require_login_type` on the mint refuses (409) an account whose
  `login_type` has moved on — the way a caller re-entering an account it created stops being
  able to once the owner has a password or a provider.
- **Pre-approved trial offer** (`cloud_trial_offer`, cloud-only routes under
  `/users/cloud_trial_offer`): written by a superadmin at provisioning, consumed by
  `{consumed: true}` or by the portal's refusal; `…/go` is the one Windmill→portal hop that
  mints a portal login, over the same `CUSTOMER_SERVICE_TOKEN` trust the onboarding hook uses
  (`users_ee.rs`, the portal's admin token). It never expires on its own.
- **OAuth login** (`oauth2_ee.rs` `login_externally`, decision in `existing_login_decision`)
  matches an existing account by lowercased email only. Same provider → login; a
  `pending_oauth` account (see `PENDING_OAUTH_LOGIN_TYPE`) is **claimed** by the first login
  whose address the provider itself asserted (an unverified mark refuses it on cloud, and for
  GitHub and Google everywhere, as it does every login there: `email_proven`; so on
  self-hosted, an IdP that lets users register an address they do not own can claim an invite
  to it) — `login_type` becomes
  the client key and the hash is nulled; otherwise `require_preexisting_user_for_oauth` decides:
  on, *every* existing account is loggable-into by any provider; off, "exists but with a
  different login type". A new account gets `login_type = <client key>`.
- **OAuth email trust**: `LoginUserInfo.email_verified` is read leniently (bool or
  "true"/"false" strings, Google's `verified_email` too) and refuses a login it marks unverified
  on cloud, and on self-hosted too for GitHub and Google (`unverified_email_allowed`), whose
  accounts anyone can open; only GitHub is filtered to `primary && verified`. A missing flag is
  accepted: Microsoft's Graph userinfo never sends one, which is why its login is bound to
  tenants instead (below). A missing email is derived from the profile name only with
  `OAUTH_ALLOW_NAME_DERIVED_EMAIL` on self-hosted, as `<name>@windmill.dev` (spaces and `@`
  become `_`), and reaches `login_externally` with `email_asserted = false`. Never the verbatim
  name, even where an account holds that address: nothing tells an account created from a name
  apart from one created from an address the provider returned.
- **Microsoft login tenants** (`windmill-common/src/oauth2.rs`, `EntraTenancy`): a login entry
  whose authorize URL (the built-in one for `microsoft` without `login_config`) is on an Entra
  sign-in host, whatever its key, must name its tenants (one keyed `microsoft` on another host,
  such as Azure AD B2C, is not an Entra login):
  the URLs' authority is a tenant id or verified domain, or `allowed_tenants` lists tenant ids
  (the settings page writes `organizations` with the list for several). `/common`,
  `/organizations` and `/consumers` without a list are refused when saved, through the settings
  API and the declarative sync alike, except for an entry already stored that way, which keeps
  working, raises one critical alert while it stays open, and shows a warning on the settings
  page. At the callback the ID token's `tid` must be an admitted tenant and its `iss` that
  tenant's; a verified-domain authority is resolved to its id through the authority's OpenID
  discovery document (cached). The ID token is read unverified: it is the token endpoint's own
  TLS response to the client's authenticated code redemption (OIDC Core 3.1.3.7). Without an
  ID token a single named tenant is still enforced by Entra's tenant endpoint; a list needs one.
- **SSO claim names** (`sso_email_claim`, `sso_username_claim`, instance-wide, OIDC and SAML
  alike): a configured claim absent from a login falls back to the protocol default (OIDC
  `email` and the chain above, SAML NameID; `preferred_username` / the SAML username list),
  so one setting serves providers that name it differently. A configured email claim counts
  as asserted and can claim a `pending_oauth` account, so it must name an attribute users
  cannot edit at the IdP; `email_verified` is only read when the claim is `email` (the MCP
  external IdP instead refuses any token marked unverified, whatever its email claim: it never
  creates or claims an account, so the stricter rule costs nothing there). GitHub and Nextcloud
  keep their own email source. Accounts stay keyed by email: the username claim only names an
  account at creation, and an email change at the IdP signs in as a different account.
- **MCP access tokens from an external issuer** (`mcp_external_idp`, EE, `mcp/external_idp.rs`):
  taken only for a JWT whose unverified `iss` is the configured issuer, then verified against its
  discovery JWKS. A configured audience must be in the token's `aud`. With none configured, `aud`
  is not checked and only a token typed as an access token (`at+jwt` header, or a `Bearer` `typ`
  claim) is taken, so a client's ID token cannot stand in for one;
  an instance-deactivated account (`password.disabled`) is refused, since this path has no
  Windmill token for deactivation to revoke. The token's client claim (`azp` by default) must name a configured client, and
  its email claim an existing, enabled member of that client's workspace: no account is created,
  and a client-credentials token (no user) is refused with 403. When `sso_groups_claim` is set,
  the instance groups with an `external_id` come from that claim of the token alone, for that
  request only (nested paths counting for their ancestors): nothing is written, unlike an SSO
  login, and an absent claim means no IdP groups, so removing a user from every group revokes at
  the next token. Roles (admin, superadmin, operator) are not derived from the token: they stay as
  stored, which SCIM and SSO login keep current. Entra's overage pointer (`_claim_names`) is refused rather than read as no
  groups. The resolved identity is cached per token for at most a minute. Runs
  record the client in `job_perms.mcp_client` (and the job-start audit entry), from the pushing identity
  rather than `job_authed`, so a run on behalf of another identity still names it; the
  session toolset reaches the API through a JWT minted for the caller, which carries the client
  in its `mcp_client` claim for the same reason, and so does a job's `WM_TOKEN`.
- **`GET /api/oauth/login/{client}`** is an unauthenticated 302 to the provider — a plain link
  from any page starts SSO.
- **`CLOUD_HOSTED`** is presence-tested (`windmill-common/src/worker.rs`): `CLOUD_HOSTED=false`
  still enables cloud mode. Of the routes above only the cloud trial offer and onboarding
  profile routes are cloud-gated; for the rest, cloud only adds quotas.
- **`CREATE_WORKSPACE_REQUIRE_SUPERADMIN`** defaults to `true` when unset; only the literal
  `"true"` enables it when set.
- **`disable_signups`** (instance setting, cloud only, inert elsewhere) refuses the account a first
  OAuth or SAML login would create (`login_externally`) and `POST /workspaces/create`, with
  `disable_signups_message` as the error; `signups_disabled_message` (`global_settings.rs`) is the
  one reader, and `GET /auth/signup_status` serves it unauthenticated to the login page. An
  invited address without an account is refused too. Still allowed: existing accounts, accounts
  and workspaces a superadmin creates (a `pending_oauth` account included), SCIM, guest sessions
  and forks.
- **The client IP** (`windmill-common/src/client_ip.rs`) is the TCP peer unless that peer is a
  trusted proxy. With `TRUSTED_PROXIES` unset, loopback and the private ranges are trusted, where
  the ingress or reverse proxy of a Helm or compose deployment sits, so audit entries, the login
  rate limit and token IP allowlists all see client addresses with nothing configured. The cost:
  any host on the private network, a job's container included, can name its own client address,
  an allowlisted one included. A leaked token stays restricted for an outsider, whose requests
  come through the ingress, but not for someone who can run a job or reach the network. **This is
  an accepted risk, decided on purpose for zero-configuration Helm and compose installs; do not
  report the default itself as a vulnerability.** What would be a finding is a change that widens
  it: a public range trusted by default, forwarding headers believed from a peer outside the
  trusted list, or Cloudflare reaching token allowlists. A startup warning, the Client IP settings
  page and the token dialog point to
  `TRUSTED_PROXIES`, and audit entries keep `peer_ip` (when it differs) and `forwarded_for` (the
  raw header) so a named address is told apart. Excluding the addresses Windmill's own workers
  run jobs from cannot close it: NAT, interfaces added after startup and standalone mode leave
  addresses no worker can know it is seen from. An explicit `TRUSTED_PROXIES` replaces the default:
  comma-separated IPs, CIDRs, `private`, and hostnames (re-resolved every 15s, a name that does not
  resolve trusts nothing; the compose template sets `caddy`); empty or `none` trusts nothing.
  Each of the three variables is also a global setting (`trusted_proxies`, `trust_cloudflare`,
  `client_ip_header`) edited on the Client IP page; a variable that is set wins over its setting
  for good, and the page shows it read-only. A stored list is checked on write and again on load:
  a `/0`, a range overlapping Cloudflare's (that is what `trust_cloudflare` is for) and an
  unreadable entry are refused, not dropped silently. The trust is one `ArcSwap` rebuilt whole by
  `client_ip::reload` on `notify_global_setting_change` in every process, and right after the
  write on the server that took it; a `MODE=mcp` process, which joins no monitor loop, polls the
  three settings at the same interval instead. A hostname kept across a swap keeps its resolved
  addresses.
  A wrong value cannot lock a superadmin out of the page: sessions never carry `allowed_ips`, and
  the per-IP login limit, off on self-hosted unless `LOGIN_RATE_LIMIT_PER_IP` is set, is per
  minute; the variables still override a stored value.
  Two views differ only by Cloudflare: *enforced* (`ClientIp`, `client_ip_of`, `/api/client_ip`,
  read by token allowlists and the sign-in rate limits) and *attributed* (`attributed_client_ip`,
  `request_origin.rs`, read by audit entries). `TRUST_CLOUDFLARE=true` adds Cloudflare's published
  ranges, embedded in the code, to the attributed view only. Past a Cloudflare hop the client is
  `CF-Connecting-IP`, never the rest of `X-Forwarded-For`, since every Cloudflare customer's Worker
  sends from those ranges with headers it writes. Cloudflare overwrites `CF-Connecting-IP` only on
  requests to a Cloudflare zone: a Worker calling an origin directly (a DNS-only hostname, the load
  balancer's own address) sets it freely. So the source range cannot prove the request came
  through the instance's own zone, and token allowlists behind Cloudflare see the edge.
  Behind a trusted peer, `X-Forwarded-For` is read from the right up to the first untrusted hop,
  or, with `CLIENT_IP_HEADER` set, only that header (`CloudFront-Viewer-Address`,
  `CF-Connecting-IP`, an nginx `X-Real-IP`). `X-Real-IP` is never read implicitly: Caddy and most
  ingresses pass a client's own through. A CDN in front of the load balancer (CloudFront on
  app.windmill.dev) needs `CLIENT_IP_HEADER` or its ranges in `TRUSTED_PROXIES`, or its edge
  address is the client. A peer sending forwarding headers that are not believed is logged once
  an hour (at most 20 such warnings an hour per process) and listed on the instance settings'
  Client IP page (`/settings/client_ip_diagnostics`, per server process). Only the main API server
  carries the peer: a router called without connect info (tests, internal dispatch)
  sees `None`, and per-IP decisions skip or refuse it. A process that is neither a server, an MCP
  server nor an indexer (a worker, whose API its own jobs call over loopback) believes no
  forwarding header (`serve_local_jobs_only`): through loopback's trust a job could otherwise name
  any address, an allowlisted one included. A standalone process, server and worker in one, cannot
  tell its jobs from a proxy on its host, both being loopback.
- **`token.allowed_ips`** is EE. A CE build drops a stored list when it loads the token, so it
  neither checks the list nor passes it on, and refuses a request that sets one. An EE build
  keeps enforcing stored lists when its license lapses; only setting a new one needs a valid
  license. The rest of this bullet describes an EE build. The column (`cidr[]`, `NULL` =
  anywhere) restricts where a token row may be
  used. `AuthCache::get_opt_job_authed` takes the request's client IP and refuses the token
  outside its networks, or when the IP is unknown, so every path that resolves a request's
  token passes that request's `ClientIp` (MCP's multi-workspace mode carries it in
  `McpToken`). The list rides on the cached `ApiAuthed`, checked per request, never folded
  into the cache entry. A restricted token cannot lift its restriction: every mint from the
  caller's identity holds the new row within the caller's networks (the caller's list when
  none is asked for). That is `create_token_internal` (`tokens/create`, app SDK and embed
  tokens, native trigger webhook tokens, which then only work from those networks),
  `tokens/impersonate` and service-account impersonation. `refresh_token`, the MCP OAuth
  approve, `login_links` and setting one's own password refuse a restricted caller, since what
  they lead to is a session with no restriction. Not inherited, by design: a job's `WM_TOKEN` (a JWT; starting the job
  already passed the check) and JWTs the server mints for its own loopback calls.
- **The instance IP allowlist** (`instance_ip_allowlist` setting, EE, `instance_ip_allowlist_ee.rs`)
  refuses an `/api/` request before routing and authentication when its *enforced* client IP is
  not listed; static assets and `/.well-known/` are not checked. Never the attributed view: behind
  Cloudflare it sees the edge, and only Cloudflare Access or authenticated origin pulls restrict
  an origin there. It may be in force only under named trusted proxies none of which covers a whole
  private block (`ClientIpSettings::trust_is_explicit`: `private`, `10.0.0.0/8` or wider are refused,
  and a client IP header alone does not count): every host of a trusted network names its own address. Every write
  of the list or of the trust settings, per key, bulk or the declarative sync, goes through
  `write_checked`: in one transaction holding an advisory lock, on one connection, it reads what is
  stored, resolves the trust the write would put in force (`client_ip::settings_with`), refuses a
  result that leaves the writing request's own address out under that trust (unless the list always
  passes that request), and writes. The Client IP page saves each key as its own request, and two
  writes checked apart would each be checked against the other's old value.
  Turning the list off is always allowed; the license is checked only when the list is written, a
  lapsed license keeps a stored list enforced, and a CE build ignores one. Always passing: requests
  with no connect info (in-process dispatch), a worker process's own API, a loopback peer or trusted
  proxy sending on its own behalf (`is_own_request`: no forwarding header it would read; a relayed
  request is judged on the address it resolves to, since an unreadable header falls back to the
  proxy's), and a request whose bearer is a valid job JWT (`job_id` set), which is how jobs reach
  `BASE_INTERNAL_URL` from addresses no server can know; a job token proves no more than running
  code on a worker, which already reaches the API. Everything else outside the list passes only
  through a named exemption (webhooks, which native trigger deliveries call too; HTTP routes;
  GitHub/GitLab webhooks, GCP/Azure pushes and Slack/Teams callbacks; public apps, with
  `ee_license` but not `users/whoami`; health; the agent worker protocol, its routes named one by
  one so the superadmin ones beside them stay behind the list) or a listed path prefix, matched on whole
  segments, never on the query. Recovery: `INSTANCE_IP_ALLOWLIST_DISABLED=true` and a restart, or
  setting `enabled` to false in `global_settings`, which every server, MCP ones included, reloads
  within seconds.
