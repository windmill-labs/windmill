# Viewer-mode app approval

An app in Viewer mode runs its backend runnables, its inline scripts and the scripts and flows it
names, as whoever has it open. They start as the app opens and as it is used, not only when the
viewer presses a button, so opening a link is enough to run them. A raw app's SDK token does the
same for its page code, in any execution mode.

So a viewer approves each deployed version before any of it runs as them, once per version.

## Rule

A Viewer-mode app runs code as a viewer only at what that viewer approved: the app's version, its
policy, and the version of each script, flow or AI agent the policy names by path. Each of those
needs no approval when the viewer or a current workspace admin deployed it (`run_approval::needs_approval`,
shared with dynamic selects: `docs/dynamic-select-approval.md`, "Who is exempt"). A policy changed
without a new version also counts its editor (`app.policy_edited_by`): both must be exempt. An
agent is a resource, which records no editor, so a named agent is always approved, and again
whenever its value changes.

## Routes

Every route that runs a Viewer-mode app's runnable as the viewer checks the approval in its handler:

- `apps_u/execute_component` in run mode (`viewer_runs_approved`). Preview mode runs code the
  request carries, needs a role that can code and run, and is gated in the editor by
  `AppRenderTrustGate`.
- the app's file routes in Viewer mode (`apps_u/upload_s3_file`, and `download_s3_file` and the
  file previews through `get_on_behalf_authed_from_app`), via `require_viewer_runs_approved`.
  `delete_s3_file` takes a token only such an upload issues.
- the raw app SDK token: `apps/embed_token` mints none until the version is approved, and names
  that version (`trust_version`), so the page renders that version only and asks again for another.

Approving means reading the app's code, so only a viewer who can read the app is asked. The public
routes hand an anonymous raw app to signed-in members who cannot; their SDK token waits for the
scope consent alone, as the page code is the app's to anyone with the link.

A refused run answers 428 with the route to approve it. Guests, whose identity exists only for that
app, are not asked. A Viewer-mode run also needs a role that can run (`check_role_can_run`).

- `GET /w/{workspace}/apps/run_approval/p/{path}` returns whether the caller approved the live
  version, who deployed it, the runnables (paths, or inline code), the SDK scopes, and what changed
  since the version they approved last.
- `POST` the same route with the `version` and `settings_digest` read records it. A version, a
  policy or a named runnable changed since is refused with 409. Only a sign-in session, or the
  external JWT the page was opened with, records one (`require_interactive`): code running as the
  viewer holds a job, embed or SDK token, or a token one of those minted, and none of those is
  either.

## Pinning

The approval is kept in `dynamic_select_approval` with `runnable_kind` `app` and `version` the
`app_version` id. The policy is on the `app` row and changes without a new version, so the row also
holds a digest of the policy approved (`settings_digest`), and the version of each script and flow
the policy declares, and a digest of each agent's value (`runnable_versions`,
`declared_runnables`, keyed as a run resolves the path): what the prompt lists by path is
what a run may name without being the viewer's own run. A run reads the policy, the inline scripts
and the context inputs from the same version it checked, and a declared runnable must push the
hash or flow version approved (`named_runnable_run_approved`), so a deploy between the check and
the run is refused rather than run. A new version evicts the cached policy as a policy change does
(`app_policy_change_trigger`), since the inline scripts are read from the version it was read with.

A script runnable locked to a version (a `hash` on its triggerable) runs that version, not the
latest, so it is keyed `script/<path>@<hash>` and approved at that hash: keyed by path alone, the
approval would hold the latest version and the pinned run could never match it, and two runnables
pinning one path differently would share a key.

A path the app's page names that the policy does not declare runs as the viewer's own run, through
their own read access and token scopes, as `/jobs/run/p` would. What an inline script or a named
script imports resolves at run time, as it does when the viewer presses Run, so the approval
trusts the deployers of those imports, as dynamic selects do.

## Prompt

`PublicAppFrame.svelte` asks before anything renders (`AppRunApprovalPrompt.svelte`): who deployed
it, that its backend scripts run with the viewer's access, the runnables with links or their code,
and what changed since the last approval. "Run it" records the approval, and with it the render
trust answer and the SDK consent when the same page would ask them; "Leave" runs nothing. A
reload of an approved version does not ask.
