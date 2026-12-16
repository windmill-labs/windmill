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
  refused with 409, so what was approved is what was read.
- `run/dynamic_select` on a deployed runnable answers 428 until then. The caller who deployed the
  version, and Hub scripts, need no approval.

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
