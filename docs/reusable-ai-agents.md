# Reusable AI Agents

An AI agent flow step can be saved as a **reusable agent** — a resource of the built-in
`ai_agent` resource type that bundles the agent's brain (provider/model, system prompt,
temperature, output schema, memory…) and its tool set. Other flows can link to the same
agent, and edits to the agent propagate to every linked step.

The `ai_agent` resource type is defined in the hub (windmill-integrations) and synced into
every workspace via the standard cached-resource-type sync, like other built-in types.

## Running an agent on its own

A saved agent also runs without any flow of the author's: from its deployed page, through
`POST /w/{workspace}/jobs/run/agent/{path}` (scope `jobs:run:agents:<path>`), from a Slack channel
it is shared in, from a full-code app, and from the AI session's run tools. All of them go through
`windmill-api/src/agent_runs.rs`, which reads the agent and runs it as a **one-step flow**
(`agent_step_flow`, step id `__wm_agent_root`). Every run drops the agent's saved `memory_id` and
`previous_messages` step inputs: the message, attachments and any `previous_messages` come from
the run's input. A run with a `memory_id` is a turn of a conversation, filed under `<path>.chat`
and run with chat input enabled. The agent editor's chat is different: it previews the draft as a
flow preview of the same one step (`agentChatFlow`), not through `agent_runs.rs`.

Since the run is a flow, everything written for flow runs and chat flows applies to it as well:
conversations, the running-turn check, approvals and questions. A change to one of those paths
must keep working for this one-step shape, and can be tested from the agent's deployed page as
well as from a flow.

## Rigid linking

`FlowModuleValue::AIAgent` has an optional `agent` field holding the resource path, plus a
`tool_inputs` map (per-tool host-flow input overrides). When `agent` is set:

- The brain config and tools are resolved at runtime from the resource
  (`windmill-worker/src/ai_executor.rs`): the brain is interpolated, so a nested provider `$res:`
  credential resolves automatically.
- The step keeps only the flow-local inputs (`user_message`, `user_attachments`, `enabled_tools`,
  and the history inputs `memory_id` and `previous_messages`) in its own `input_transforms`; the
  brain and tools stay in the resource (read-only in the step). `enabled_tools` says which of the
  roster this step may call, narrowing one use of a shared agent without touching the agent: an
  absent field carries every tool, a list carries the ones it names, and an empty list carries
  none.
- The agent carries its tools' default input bindings verbatim as authored (static, AI-filled,
  or flow expressions), so saving round-trips losslessly. Each host flow overrides what it
  needs: `tool_inputs` stores per-tool overrides (a diff from the resource tool's own
  transforms) that overlay onto the matching tools at runtime. Editing on a linked step edits
  the flow's use of the agent; editing in the agent editor edits the agent itself.

In the flow editor, the AI agent step's **Step Input** tab shows a single read-only card
(*linked to <path>*, with the inherited brain + tools and an explanatory tooltip) plus
*Edit*, which opens the agent editor over the flow, and *Unlink* (fork the resolved config —
including any `tool_inputs` — back into the step as a one-off).
A linked agent's tools appear as display-only graph tool nodes (clicking one selects the
agent step); below the step's inputs, each tool gets a section with the standard schema-aware
input editors (prop picker included) and a read-only view of its code — edits persist into
`tool_inputs`.

## Memory

Memory is split between three owners, so a saved agent carries whether it remembers and never
which memory it is:

- **Agent: managed memory.** `memory` is a brain key, so it moves with a saved agent.
  `{ kind: window, context_length }` has Windmill store the conversation and replay its last N
  messages; `{ kind: compaction }` replays all of it and summarizes the older part as it fills the
  model's context window (see below); `{ kind: off }` keeps none. An absent `memory` means off, the
  default: the editor turns it on when chat input is enabled, as compaction, since a chat has no
  end. `auto` and `manual` are the older spellings and are still read.
- **Run: memory id.** `flow_status.memory_id`, set when the run is queued: the chat conversation
  id, an app chat session id, or the `memory_id` run parameter. Any string is accepted, and one
  that is not a uuid is hashed to a v5 uuid scoped to the workspace and the flow the run started
  from (`memory_key` in `windmill-common/src/flow_conversations.rs`), so the same key in two flows
  names two memories. A uuid is used as is. Nothing is generated at save time, so schedules,
  webhooks, evals and plain runs pass no id and run stateless.
- **Step: history inputs.** Flow-local, so they stay on a linked step. Each is read in one memory
  state only, and the editor offers it only there, the memory id behind a *Custom* toggle that
  writes the key only once it is on. With managed memory on, `memory_id` overrides the run's id,
  hashed the same way: a fixed value is one memory shared by every run, an expression such as
  `flow_input.customer_id` one memory per key, and an expression that evaluates to nothing runs
  stateless rather than falling back to the run's id. With memory off, `previous_messages` supplies
  the history itself. An older `auto` or `manual` memory reads neither, so the editor offers them
  only once the step is moved to the current settings, which the alert's button does. The editor
  never seeds a placeholder for either, because a present key is the step's choice, and a static
  empty value reads as unset.

The worker reconciles them once per agent invocation, nested agent tools included, in
`resolve_history_source` (`windmill-worker/src/ai_executor.rs`):

1. A legacy `auto` or `manual` memory: read as the editor that wrote it ran it. `manual` replays
   its list; `auto` uses the run's memory id, else the id baked into it, else runs stateless.
   Neither history input is read. An `auto` without a count, or with 0, is off and read as such.
2. Managed memory, `window` or `compaction`: the memory id is the step's, else the run's. With no
   memory id the agent runs stateless, and a step `previous_messages` is ignored. Compaction still
   bounds a stateless run's own loop, which is where a long tool sequence overflows.
3. Memory off: the history is `previous_messages`, else nothing. Memory is neither read nor
   written, and a step `memory_id` is ignored.

Each ignored input and each stateless fallback is written to the job log.

### Compaction

`{ kind: compaction }` keeps the whole conversation and lets a summary, rather than a message count,
decide what leaves the prompt.

The window it plans against comes from the model, through `MODEL_CONTEXT_WINDOWS` in
`windmill-ai/src/model_context.rs`, falling back to 128000 for an id the table does not list. That
table mirrors the one the AI session's own compaction reads
(`frontend/src/lib/components/copilot/modelConfig.ts`) and the two have to be updated together. The
step's `context_window` overrides it, for a Custom AI deployment or a model the table cannot name;
setting it too large never trips the trigger and the provider raises the context error itself.
Workspace AI chat `context_window_per_model` overrides are separate and are not inherited by
agent steps; configure a custom deployment's size on the step itself.

`windmill-worker/src/ai/compaction.rs` keeps two histories: model context, which can be compacted,
and the execution record, which retains the loaded history and every message produced by the run.
Returned results and max-iteration partial results use the execution record. Compaction cannot remove or
reorder the action messages the flow viewer indexes, or the MCP results it finds by call ID.

Before each provider request, including the first, the worker checks the projected context size.
It reserves the larger of 20% of the model window and the configured maximum output tokens.
At the remaining input budget it summarizes an older prefix, retaining up to 20K estimated tokens
of recent complete exchanges (at most half the input budget on smaller models).
The newest exchange is always retained. A user prompt stays with its
first response; later tool rounds can be compacted within a single turn, but a call and its results
are never split. A prefix containing only an earlier summary is not summarized again.

The summarization request carries no tools; its tool exchanges are rendered as text because
Bedrock rejects tool blocks without definitions. A dedicated system instruction asks for a factual
handoff from a labelled transcript, keeping the compaction instruction outside that transcript;
media parts remain available. Its output cap matches the reserved summary budget,
and its temperature and reasoning settings are independent of the step's answer settings.
A replacement is built separately and installed only if it reduces projected context and fits
the estimated input budget. An empty, oversized or failed summary leaves the context and its
usage measurement untouched; compaction never evicts messages. Three consecutive failed attempts
disable summary requests for the run. Estimates schedule compaction but do not reject model calls.

The projection uses normalized `TokenUsage::input_tokens` from the last request plus a `bytes/4`
estimate of appended messages. Without usage, or after rewriting context, it estimates the whole
prompt including tools. S3 descriptors get a nominal attachment allowance; actual attachment costs
and tokenizer differences remain approximate. Provider parsing owns usage normalization: Anthropic
and Bedrock report cached input separately, while OpenAI-shaped providers include it in input tokens.
If a provider explicitly rejects the context size, the worker summarizes all older complete
exchanges and retries that request once if a usable replacement was produced. This also recovers
from undercounted attachments loaded from a previous run, without provider-specific tokenizers.
Unrelated errors are not retried this way. The newest exchange is still retained, so a request
that cannot fit even after recovery fails; estimates do not guarantee every first request fits.

If recovery fails or the retry is rejected, the provider error is returned without saving changed
memory. A successful checkpoint uses the same execution record as before compaction.

Memory is stored per (memory id, step id), in `ai_agent_memory` or S3 at
`memory/{workspace}/{memory id}/{step}.json`. The chat transcript (`flow_conversation_message`)
always follows the run's id, even when a step sets its own. Persistence independently checks
serialized memory against the database's 100KB limit (`MAX_MEMORY_SIZE_BYTES`),
when `memory_storage_capacity_bytes` reports one. System messages and tool definitions are not
stored, so they do not count towards this byte limit. If oversized, it requests one checkpoint
of all older exchanges, then measures bytes again. If memory still cannot fit, persistence saves
the largest suffix of complete exchanges that fits and starts with a user message, dropping
older exchanges and logging that loss. This selection changes neither model context nor the
returned execution record.
If no user-starting suffix fits, the write is skipped and the flow log explains that the
next run will load the previous saved memory. The completed answer succeeds in either case.
If object storage fails and falls back to the database, an oversized compaction write is
rejected without changing existing memory; the flow log reports the failed save.
There is no model-window compaction after the final answer unless storage needs
it. Persistence reads model context independently of the execution record returned by the step.
Nothing expires stored memory: deleting a chat conversation deletes its memory, and a memory named
by a string id stays until it is overwritten.

Compatibility runs one way. New workers read every older shape. The editor rewrites a legacy step
only when the author changes it, so a flow nobody edits keeps running on older workers, while a
step saved with `window`, `compaction` or a history input needs a worker that knows them. An id an
older editor baked into `memory` stays a fallback behind the run's id until the author chooses
*Keep as memory id* or *Use the run's memory id*. In a chat flow it is dropped on save, since the
conversation id always took precedence there.

## One running turn per memory id

Two runs with the same memory id would each read the memory at start and the last to finish would
overwrite the other's turn, so a run is refused while another one is working on its id.

- **Claim.** `set_flow_memory_id` claims `ai_memory_turn (workspace_id, memory_id) -> job_id` in
  the push transaction, for every run that carries a run memory id, chat or not. A claim whose job
  is still in `v2_job_queue` refuses the push with a 409 whose body names the running turn; one
  whose job left the queue is taken over, and the monitor deletes it. For a chat flow the
  conversation check runs first, since its refusal carries the `user_seq` the chat follows. The
  claim covers the run memory id only: a step's own `memory_id` is evaluated on the worker, after
  the push, and stays unguarded.
- **A parked run hands it over.** A holder whose agent parked (answered while its background jobs
  run, or waiting on an approval or a question) as the run's last top-level step, where the run
  is at, is not refused against: the new run takes the conversation (`hand_over_parked_turn`).
  After that step the run ends, so nothing of it can write the memory or the chat beside the new
  turn; a step after the agent, or one in a parallel branch, would, so such a run is refused as a
  working one, its 409 saying why, and `take_over` stays the way through. Under the parked agent's queue row lock, its `suspend` is
  zeroed and its checkpoint marked `handed_over`, which keeps the monitor's wake and an answer from
  resuming it too. Its background jobs move onto the claim row (`handed_jobs`, by flow step id) and
  the new run's agent of that step adopts them when it starts. The parked agent wakes, refuses an
  open approval or skips a question without a chat row, and ends with the answer it had, writing
  no memory: it saved its memory when it parked, with the open request's calls already reading as
  left unanswered. The flow chat's own running-turn check lets a parked turn through the same way.
- **Take over.** `take_over=true` on a run cancels the run holding the id, then waits up to 40s
  for it to leave the queue before pushing (`take_over_memory_turn`). Only who started that run, or
  an admin, can do it, and a restricted token only with an unconfined `jobs:cancel` scope, since a
  uuid memory id is not confined to the flow being run. The holder is stopped before the new run is
  validated, so a new run refused for another reason leaves the memory id with no turn. App runs
  refuse `take_over`.
- **History on stop.** A cancelled agent writes its managed memory before it returns, so the next
  turn starts from what this one reached. Every place it stops at has each tool call answered; one
  stopped before its first reply keeps the unanswered message, and the next turn's message follows
  it. No compaction runs there, since it would call the model inside the cancel's
  grace period. An agent cancelled while parked is completed without running, and saves nothing.

## Approval and questions

Two things park the agent rather than run: a call of a tool with `requires_approval` (flow module
and MCP tools), and a call of the built-in `question` tool, which the model sees as `ask_question`.
Both live in `windmill-worker/src/ai/pause.rs`.

- **Park.** In a turn that calls such tools, every other call runs right away. The calls that
  require approval are gathered into one request, answered together; a question is its own request,
  so a turn that also asks for approval has its question refused, as is a second question. The
  worker stores the conversation, actions, usage, accumulated stream, next iteration and the
  waiting calls in `ai_agent_checkpoint`, then parks the agent's own queue row with
  `suspend_wac_parent`: `suspend = 1`, `suspend_until` at the timeout (1800s for an approval, the
  question tool's `timeout` otherwise). The job is not completed, its worker is free, and the flow
  stays on the step.
- **Answer.** `resume_suspended` with the agent job's id already treats a self-suspended job like a
  WAC approval: it inserts the `resume_job` row and decrements, or zeroes on a rejection, the
  agent's own `suspend`. The run page offers the form from the pending `approval` or `question`
  agent action (Approve/Reject with the calls and their arguments, or the question with its
  `choices` and a text answer, sent as a list when `multi_select`), and so does a chat flow's chat,
  on the waiting call's tool card while the turn's top-level agent step waits (it polls the turn's
  flow job only when a top-level agent step has such a tool or links a saved agent, read off the
  flow rather than the stream, which a non-streaming agent leaves empty: the card is then added at
  the end of the turn). Both send that request's `call_id` in the payload. There are no signed resume URLs, Slack or Teams messages,
  approval page or approver conditions for it: whoever can answer a suspended step without
  conditions can answer it.
- **Resume.** The suspended pull takes the row back and `run_agent` finds the checkpoint. In one
  transaction it zeroes `suspend`, so `resume_suspended` refuses answers while the agent runs, and
  reads the unread `resume_job` rows. The first one naming the parked request (or naming none)
  answers it; one naming an earlier request, from a page left open, is read and ignored, and the
  agent parks again for the time left. Approved calls then run as any call would; rejected ones,
  and those still unanswered at the timeout, are answered as not run, with the approver's comment.
  A call whose tool left the roster while parked is answered as no longer available. The agent
  then skips memory and the prompt and continues the loop. The step's stream continues at the
  offset the first segment reached. Resolution is live here too: a linked agent edited while
  parked resumes with its new definition.
- **Cleanup.** The checkpoint row stays while the job is queued, so a job restarted after its
  worker died resumes from it, and reads the same answer again: approved calls that ran before
  the worker died run again. The monitor deletes rows whose job left the queue; the table has no
  foreign key, since one would lock `v2_job_queue` on every write.
- **Limits.** A nested agent tool is never offered the question tool or a tool that requires
  approval: it writes no flow status, and its parent holds a worker while it runs. The banner at the
  top of the run page shows only a request from a top-level step, as does the chat; one from a step
  inside a loop or branch is answered from its graph node. The chat transcript of a chat flow
  records neither the request nor its answer.

## Background tools

A `flowmodule` tool with `background: true` is answered as soon as its job is queued ("started in
the background as job X"), and the agent keeps working. The job's result reaches the model later as
a user message tagged with the call's `tool_call` action, since the call itself was already
answered. Its outcome in `agent_actions_success` is `null` until then, set in place by position.

With `background_after_secs: N` instead, the call is waited on like a foreground one, and still
unfinished N seconds after it was queued it is answered the same way ("not finished after Ns") and
continues in the background. Such a job never runs in the agent's own process, which could not release the worker
while it ran, so it needs another worker free: with none, it only starts once the agent parks.

- **Parking.** The loop checks for finished jobs before each model call. When the model answers
  with jobs still running, the agent parks like it does for an approval (`suspend = 1`, the same
  checkpoint table) instead of ending, with the jobs in the checkpoint row's `waiting_on`. The park
  first checks, under its queue row lock, whether one already finished, and delivers it instead.
- **Waking.** Every monitor pass zeroes the `suspend` of a parked agent with a completed job in
  `waiting_on`, so a result waits at most one pass (10s by default) once its job ends. Not
  `record_child_completion`, although tool jobs are the agent's children: when it wakes a parent it
  clears all of its pending ids, which fits a workflow-as-code round but would drop the agent's
  other background jobs.
- **Iterations.** The model call that follows a background result reuses the iteration of the
  answer it revisits, so waiting never runs an agent out of iterations. An agent that does run out
  cancels the jobs still running. With structured output, an earlier structured answer stands unless
  the model gives another.
- **With an approval.** While an approval is open, `waiting_on` is empty: results wait for the
  answer. An answer the row accepts while the agent waits on background jobs only is marked read on
  resume, so it cannot answer a later request.
- **Limits.** A nested agent runs its background tools in the foreground, since it cannot park. The
  job is never reserved for the agent's own worker. Like a foreground tool, a job that never
  finishes (a tag no worker serves) keeps the agent waiting, here parked and re-checked hourly.

## Drafts

The agent editor edits the resource through a **per-user resource draft** (`draft` table,
`item_kind = 'resource'`), autosaved by `useAgentDraft` and deployed by the editor's own Deploy
button. It is the same draft row the resource editor's *Edit as JSON* view writes and the Review &
Deploy page lists, so an agent can be deployed from any of them. `/drafts/list` reports a resource
draft's `resource_type` (the deployed row's, which a deploy keeps, else the one the draft names), so
a listing tells an agent's draft apart without reading it; for an agent it also reports the
description as the summary and the path the draft names as `draft_path`.

Agent drafts are private to their author, like every resource draft: a resource draft can hold a
credential, and sharing is decided by draft kind (`shares_drafts_across_users`).

The agent editor carries the same draft controls as the script and flow editors: the autosave
indicator (save state, *Reset to deployed*, the auto-save toggle), a *Diff* button, Ctrl/Cmd+S, and
the draft prompts (`DraftEditorModals`: a refused save, a draft older than the last deploy). With
auto-save off, closing the dialog or leaving the page asks before dropping edits that were never
saved. A session's tab has nothing that could ask, so there the agent saves every edit whatever the
toggle says, and its indicator leaves the toggle out.

A draft never carries the identity the agent runs as, so every write of one restates the deployed
agent's `on_behalf_of` with `preserve_on_behalf_of`: a draft deploy, the session's
`deploy_workspace_item` and *Edit as JSON*'s Save. The server keeps it for a caller allowed to keep
another identity; anyone else's write makes it theirs.

A flow does not wait for that deploy to see the draft:

- Testing the flow, or a single linked step, runs the draft. `runFlowPreview` and `ModuleTest`
  substitute each linked step for the standalone step the draft would run as
  (`linkedAgentDrafts.ts`): `agent` cleared, the draft's brain as static input transforms, the
  draft's tools on the step, and the step's own flow-local inputs kept on top —
  the same overlay order `ai_executor.rs` applies to a linked step. `tool_inputs` is untouched,
  since the worker overlays it in both branches.
- The step's linked card and the graph's tool nodes show the draft, with a *Draft* badge, so the
  editor describes what a test would run. Read-only surfaces (the deployed flow page, the run
  viewer) stay on the deployed agent: they resolve tools through `publishLinkedAgentTools` without
  the draft flag.
- Deploying the flow lists every linked agent that has a draft in the confirmation dialog, beside
  the draft triggers. Deploying one writes the resource and drops the draft; leaving one out keeps
  its draft untouched, and the flow runs the agent as currently deployed. That is the one place
  the two kinds differ: an undeployed draft trigger is deleted, because it belongs to the flow,
  while an agent draft belongs to a resource other flows also use.

Because a draft is per-user, a flow test can behave differently for two people looking at the same
flow. That is the same contract as a flow draft, and deploying the agent is what makes it shared.

Inlining has a consequence worth knowing: a preview job's `raw_flow` then carries the agent's
config, where a linked step used to carry only the path and leave the resolution to the worker. So
an agent's prompt and tool set are readable by whoever can read that preview job, which is a wider
set than whoever can read the resource when the agent sits in a more restricted folder than the
flow. No credential travels with it — the provider stays a `$res:` reference, resolved at run time
as the runner. The agent editor's own test pane has inlined the same way since drafts existed;
closing the gap would mean the preview carrying a draft *reference* the worker resolves, rather
than the config.

Sharing works through standard resource folder permissions (save agents under `f/...`).

Only the agent's brain is interpolated when the step runs. A tool's own `$res:`/`$var:` defaults are
left alone and resolved when that tool executes, so a host flow can override a default pointing at a
resource it cannot read — and an unused tool whose default is inaccessible never fails the agent.

## Resolution is live, not pinned

A linked step resolves its agent resource when the step runs — that is what makes an edit propagate
to every linked flow. It also means a run is not a snapshot: editing the agent while a flow is
in-flight affects steps that have not started yet. The same applies one level down, where the effect
is sharper: a *nested* agent tool of a linked agent runs as its own job and looks its definition up
in the resource again by tool id, so an edit landing between the LLM selecting that tool and the
tool starting can run the changed definition, or fail if the tool was removed. Pinning would require
carrying the resolved definition into the child job rather than its id. Inline (unlinked) agents are
unaffected: their tools live in the flow value, which is snapshotted with the run.

## Version history

Editing a resource appends a row to `resource_version` (all types except `state` and `cache`,
which the platform rewrites on every job), so an agent's prompt, model and tool set can be
diffed and restored from the resource editor's History drawer. Restoring writes the old value
forward as a new version rather than rewinding, keeping the history append-only.

History captures the resource, not its transitive closure. A `$var:`/`$res:` reference is stored
as the reference, so two versions can be byte-identical while the agent behaves differently
because the referenced variable changed underneath them. Anything comparing agent runs across
versions has to account for that.

An eval run records the version its agent was at when the run was enqueued, which is what makes a
result attributable to a prompt state — see `docs/ai-agent-evals.md`.

A superseded value is retained for up to 100 versions. Values written through the UI keep their
secrets in linked variables, but one pushed by `wmill` or written by `setResource` can hold an
inline credential, and overwriting it no longer removes it from the database — anyone who can
read the resource can read it from the history. Rotating such a credential therefore does not
erase the old one on its own — follow the rotation with **Clear past versions** in the History
drawer, which drops every version but the current value for that one resource. Secret *variables*
are deliberately not versioned at all for the same reason.

A fork starts with the current version of each resource only, under the number, author and date it
has in the parent, or as v1 when the parent recorded no version for the current value. **Clear past
versions** reaches one workspace, so a fork holding the older values too would keep a cleared
credential readable. When creating the fork changes a value (the identity an agent runs as, the
database of a copied data table), that is a further version by the fork's creator.

## Dependencies and locks

A linked step carries `tools: []`, and no dependency job ever visits the `ai_agent` resource, so the
tool scripts inside it are outside the lockfile and dependency-map pipelines: `lock_modules` has
nothing to lock on the step, and `FlowValue::traverse_leafs` sees no leaf for them. Consequences:

- Raw-script tools saved into an agent keep whatever `lock` they had on the authoring step (`null`
  if that step was never deployed), and every linked flow resolves their dependencies at job time.
- Script tools referenced by path are invisible to redeploy cascades — republishing such a script
  does not re-lock the flows that link the agent.

Deploying a linked flow to another workspace pulls the `ai_agent` resource in as a dependency, and
from there its provider resource and its tools' scripts, flows, MCP resources and nested agents.
