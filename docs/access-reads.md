# What an item reads, and who reads it

`POST /w/{workspace}/access/reads` (`backend/windmill-api-groups/src/access_reads/`) returns
what a script, flow or app reads when it runs, with each read credited to the identity the
runtime performs it as. With `check`, it also says whether that identity holds the access each
read takes.

## Who performs each read

The scan mirrors the runtime. A change to who a step, a runnable or a task runs as must change
`tag` in `access_reads/tag.rs` too.

| Code that reads | Reads as |
|---|---|
| A script or flow with no `on_behalf_of` | whoever starts it |
| A script or flow with `on_behalf_of` | that account |
| A flow's inline step, and the JavaScript of its input transforms (`variable('…')`) | the flow's runner |
| What the flow runner evaluates around steps: `skip_if`, `stop_after_if`, `retry_if`, a loop's iterator, a branch's condition, `sleep`, `timeout`, approval groups, the flow's `skip_expr` and `flow_env` | the flow's runner |
| A static `$res:`/`$var:` argument | the job that receives it: the flow's runner for an inline step, the step's own runner for a path step |
| A flow step calling a script or flow by path | the target's `on_behalf_of` if set, else the flow's runner; the step needs no read on its target |
| A workflow-as-code `taskScript`/`taskFlow`, an AI agent's tool | like a flow step |
| An AI agent's MCP server and its linked `agent` resource | the agent step's job |
| A linked agent step's `tool_inputs`, bound onto the agent's tools by tool id | the tool, as its own input |
| An SDK `runScriptByPath`/`runFlow` call | the calling job, which needs read on the target; the target then runs as its own `on_behalf_of` if set |
| An app runnable in `publisher`, `guest` or `anonymous` mode, inline or by path | the policy's `on_behalf_of`; a called script's own `on_behalf_of` is dropped |
| An app runnable in `viewer` mode | whoever opens the app |
| A full-code app's frontend files (`value.files`) | whoever opens the app, in every mode |
| A `$res:`/`$var:` link inside a resource's value | whoever reads the resource |

A step's `mock` is not read: the mocked value stands in for the step's result and is never
resolved.

An app in `publisher`, `guest` or `anonymous` mode whose policy has no `on_behalf_of` fails every
run until it is redeployed. The response's `runs_as` then has no principal, and `errors` says so.

## Whether they hold it

With `check`, each reference gets a `performer` and a `held`:

- `performer` is the principal who performs the read: an account's own principal, the item's
  `on_behalf_of` for a read by its runner, and `check.run_by` for a read by an item that runs as
  its caller or by an app's viewer. It is missing when no one is named.
- `held` says whether the performer holds the access, read in the performer's own RLS session
  with the query `/access/get` lists their items with (`items_query` in `access.rs`). An admin
  holds every item that exists.
- A performer is checked only when the caller may view their access, as for `/access/get`:
  admins may view anyone, other members themselves and their groups. Otherwise `errors` names the
  performer and their reads carry no `held`. The same goes for a user with no enabled membership
  in the workspace (`target_email` in `access.rs`), a superadmin outside it included, although
  the runtime runs that superadmin's jobs as an admin.

## How it reads

- The scan fetches every item under the caller's RLS and token scopes, in `user_db`
  transactions, so the answer never shows more than the caller can open. An item that is missing
  and one the caller cannot read give the same error line. Only the check reads the plain pool,
  to build the performer's identity as `/access/get` does.
- What a script, flow or app version reads depends on its content alone, so it is cached in
  memory by version (`READS` in `access_reads/graph.rs`). A repeat scan reads which versions are
  current, under RLS, and parses only the versions no scan has read yet. A resource has no
  version and is read on every scan.
- A script called by path is read at the version a run starts: its newest version with a lock,
  else its newest. A step pinned to a hash reads that hash.
- A flow is read through the runtime's typed `FlowValue`, so a new step type fails to compile in
  `Node::step` until the scan reads it. An agent's tools are bound with the worker's
  `overlay_tool_inputs`, and an app's mode is read with the runtime's `ExecutionMode`. An app's
  inline scripts are found by `traverse_app_inline_scripts`, as deploy finds them to lock.
- Code is parsed by the parsers the deploy-time asset inference uses
  (`windmill-api-scripts/src/body_parse.rs`), which return the item references beside the assets.
  A language with no parser, and code that fails to parse, is scanned lexically for literal SDK
  calls.
- A resource asset's access type describes the data behind the resource, and reaching that data
  takes read on the resource either way. A write comes only from `setResource`/`setVariable`.
- Assets that are not workspace items, such as data tables and object storage files, are listed
  under `others`: item grants do not cover them.
- Not found: a path built while the item runs, passed through a helper, or read in a module the
  item imports.
- Limits: 4 levels of steps, SDK runs and agents (resource links add none), 500 items, and 1 MiB
  of code parsed per file; past that, code is scanned lexically.
