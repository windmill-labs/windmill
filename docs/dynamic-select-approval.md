# Dynamic select approval

A dynamic select input's options come from functions in the runnable's own code
(`DynSelect_<name>`), run with the identity of whoever has the form open. For a deployed script or
flow those functions are the author's code. Running `main` is something the viewer chooses by
pressing Run; loading a form's options is not, since the form loads them as it opens, and a link
is enough to open it.

So a viewer approves each deployed version before its dynamic select functions run as them:

- `GET /w/{workspace}/jobs/dynamic_select_approval` returns whether the caller approved the current
  version, its author, and the code that would run. Anyone who may run the runnable reads it,
  operators included: approving runs that code as them.
- `POST` the same route with the version read records the approval. A version deployed since is
  refused with 409, so what was approved is what was read. Only a sign-in session, or the
  external JWT a page was opened with, records one: code running as the viewer holds a job token,
  or a token it minted, and neither is either.
- `run/dynamic_select` on a deployed runnable answers 428 until then.

## Who is exempt

One function decides it for dynamic selects and for Viewer-mode apps
(`run_approval::needs_approval` in `windmill-api`). No approval is asked when:

- the viewer deployed the version, or
- a workspace admin deployed it, or
- for a dynamic select, its helper is a Hub script (an app is approved as a whole, so this does
  not arise for one).
- the viewer has no account in the workspace: they hold an external JWT, whose issuer chose what
  to embed (the render prompts skip them for the same reason), or are a superadmin. An external
  JWT carrying a member's email is that member, asked as they are and approving with that JWT.

Both deployer tests are made on the account, not on the username stamped on the version: the
deployer is the enabled user of the workspace who held that username when the version was created
(`created_at` no later than the version's), as `version_trust` resolves it, and whether they are an
admin is read at the time of the check. An admin demoted since is no longer exempt, so viewers are
asked again; a username freed and taken by someone else later never matches.

The admin exemption holds because this code runs as a job with a token bound to the workspace, and
a workspace admin can already do in that workspace anything such a job could. It covers only code
that runs as a job there. The render prompts (`version_trust`, `get_app_editor_trust`,
`AppRenderTrustGate.svelte`) gate code that runs in the viewer's browser with their session, which
reaches past the workspace, and keep asking whoever deployed it.

Viewer-mode apps use the same table and exemptions: `docs/viewer-mode-app-approval.md`.

Approvals live in `dynamic_select_approval`, one row per user and runnable: approving a newer
version replaces the older one, so every deploy of the runnable asks again. A deploy of a script
it imports does not: imports resolve at run time, as they do when the viewer presses Run, so the
approval trusts the author for them. The run is pinned to the approved version, the script hash
through `RunJobQuery::approved_script_hash` and a flow's code read with its version, so a deploy
between the check and the push is refused rather than run. `DynamicInput.svelte` grays the select,
offers the code and the approval, and reloads every input of the same runnable on the page once
one is approved.

Two limits hold whatever was approved:

- A dynamic select job runs without the caller's admin rights (`job_authed` in
  `windmill-api-jobs/src/execution.rs`).
- An inline helper, whose code comes from the editor and can be seeded from a link, runs only once
  the viewer opens the dropdown. Running inline code needs a role that can code.
