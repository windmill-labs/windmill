-- Fixture for the single-job read authorization regression test
-- (see tests/jobs_read_auth.rs).
--
-- Users available from `base`:
--   test-user   (admin,     token SECRET_TOKEN)
--   test-user-2 (User,      token SECRET_TOKEN_2)  -- owner of the secret script
--   test-user-3 (User,      token SECRET_TOKEN_3)  -- the unprivileged "viewer"
--
-- test-user-3 is NOT a member of any folder/group granting access to
-- `u/test-user-2/...`, so under the same RLS as `jobs/list` they cannot see any
-- of these jobs unless they created them.

-- A tag-scoped token for test-user-2 (who can read both VICTIM (tag 'deno') and
-- the flow (tag 'flow')). The `if_jobs:filter_tags:deno` modifier restricts it to
-- the 'deno' tag, so it must NOT be able to mint a share token for the 'flow' job.
INSERT INTO token(token_hash, token_prefix, token, email, label, super_admin, scopes) VALUES (
    encode(sha256('SCOPED_DENO_TOKEN'::bytea), 'hex'), 'SCOPED_DEN', 'SCOPED_DENO_TOKEN',
    'test2@windmill.dev', 'scoped deno token', false,
    ARRAY['jobs:read', 'if_jobs:filter_tags:deno']
);

-- A path-scoped run token for test-user-2, as the trigger UI mints per runnable for a
-- webhook caller. test-user-2 created every job this token is asserted against, so the
-- `created_by` grant would otherwise hand it all of them; it must reach only jobs of
-- `f/shared/flow1`.
INSERT INTO token(token_hash, token_prefix, token, email, label, super_admin, scopes) VALUES (
    encode(sha256('RUN_SCOPED_TOKEN'::bytea), 'hex'), 'RUN_SCOPE', 'RUN_SCOPED_TOKEN',
    'test2@windmill.dev', 'flow webhook token', false,
    ARRAY['jobs:run:flows:f/shared/flow1']
);

-- A path-scoped read token for test-user-2: it reads the runs of `f/shared/flow1` only.
INSERT INTO token(token_hash, token_prefix, token, email, label, super_admin, scopes) VALUES (
    encode(sha256('READ_SCOPED_TOKEN'::bytea), 'hex'), 'READ_SCOP', 'READ_SCOPED_TOKEN',
    'test2@windmill.dev', 'flow history token', false,
    ARRAY['jobs:read:f/shared/flow1']
);

-- Same, scoped to a script. The two jobs below both run through a `singlestepflow`
-- wrapper (native retry / scheduled runs produce these) — one wrapping a script, one
-- wrapping a flow — so the confinement has to project each onto the runnable it wraps
-- rather than onto the wrapper's own `kind`.
INSERT INTO token(token_hash, token_prefix, token, email, label, super_admin, scopes) VALUES (
    encode(sha256('RUN_SCOPED_SCRIPT_TOKEN'::bytea), 'hex'), 'RUN_SCRIP', 'RUN_SCOPED_SCRIPT_TOKEN',
    'test2@windmill.dev', 'script webhook token', false,
    ARRAY['jobs:run:scripts:u/test-user-2/wrapped_script']
);

INSERT INTO public.v2_job (
    id, workspace_id, created_by, created_at, permissioned_as, permissioned_as_email,
    kind, script_lang, runnable_path, tag, visible_to_owner, raw_flow
) VALUES (
    '14141414-1414-1414-1414-141414141414', 'test-workspace', 'test-user-2',
    '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
    'singlestepflow', 'deno', 'u/test-user-2/wrapped_script', 'deno', true,
    '{"modules": [{"id": "a", "value": {"type": "script", "path": "u/test-user-2/wrapped_script"}}]}'
);
INSERT INTO public.v2_job_completed (id, workspace_id, duration_ms, status, result) VALUES
    ('14141414-1414-1414-1414-141414141414', 'test-workspace', 1000, 'success'::job_status,
     '{"wrapped": "WRAPPED_RESULT"}');

INSERT INTO public.v2_job (
    id, workspace_id, created_by, created_at, permissioned_as, permissioned_as_email,
    kind, script_lang, runnable_path, tag, visible_to_owner, raw_flow
) VALUES (
    '15151515-1515-1515-1515-151515151515', 'test-workspace', 'test-user-2',
    '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
    'singlestepflow', 'deno', 'f/shared/flow1', 'flow', true,
    '{"modules": [{"id": "a", "value": {"type": "flow", "path": "f/shared/flow1"}}]}'
);
INSERT INTO public.v2_job_completed (id, workspace_id, duration_ms, status, result) VALUES
    ('15151515-1515-1515-1515-151515151515', 'test-workspace', 1000, 'success'::job_status,
     '{"wrapped": "WRAPPED_FLOW_RESULT"}');

-- Scoped to an agent. An agent run is a preview of the one-step flow the run endpoint builds
-- (step `__wm_agent_root`), filed under the agent's path, or `<path>.chat` for a chat turn.
INSERT INTO token(token_hash, token_prefix, token, email, label, super_admin, scopes) VALUES (
    encode(sha256('RUN_SCOPED_AGENT_TOKEN'::bytea), 'hex'), 'RUN_AGENT', 'RUN_SCOPED_AGENT_TOKEN',
    'test2@windmill.dev', 'agent token', false,
    ARRAY['jobs:run:agents:f/shared/agent1']
);

INSERT INTO public.v2_job (
    id, workspace_id, created_by, created_at, permissioned_as, permissioned_as_email,
    kind, script_lang, runnable_path, tag, visible_to_owner, raw_flow
) VALUES
    ('17171717-1717-1717-1717-171717171717', 'test-workspace', 'test-user-2',
     '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
     'flowpreview', 'deno', 'f/shared/agent1', 'flow', true,
     '{"modules": [{"id": "__wm_agent_root", "value": {"type": "aiagent", "tools": []}}]}'),
    ('18181818-1818-1818-1818-181818181818', 'test-workspace', 'test-user-2',
     '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
     'flowpreview', 'deno', 'f/shared/agent1.chat', 'flow', true,
     '{"modules": [{"id": "__wm_agent_root", "value": {"type": "aiagent", "tools": []}}]}');
INSERT INTO public.v2_job_completed (id, workspace_id, duration_ms, status, result) VALUES
    ('17171717-1717-1717-1717-171717171717', 'test-workspace', 1000, 'success'::job_status,
     '{"agent": "AGENT_RESULT"}'),
    ('18181818-1818-1818-1818-181818181818', 'test-workspace', 1000, 'success'::job_status,
     '{"agent": "AGENT_CHAT_RESULT"}');

-- A lock job for flow `f/shared/flow1`, as `wmill generate-metadata` queues it, and the
-- token CI would lock with.
INSERT INTO token(token_hash, token_prefix, token, email, label, super_admin, scopes) VALUES (
    encode(sha256('RUN_SCOPED_DEPS_TOKEN'::bytea), 'hex'), 'RUN_DEPS_', 'RUN_SCOPED_DEPS_TOKEN',
    'test2@windmill.dev', 'lock token', false,
    ARRAY['jobs:run:dependencies:f/shared/*']
);
INSERT INTO public.v2_job (
    id, workspace_id, created_by, created_at, permissioned_as, permissioned_as_email,
    kind, runnable_path, tag, visible_to_owner
) VALUES (
    '19191919-1919-1919-1919-191919191919', 'test-workspace', 'test-user-2',
    '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
    'flowdependencies', 'f/shared/flow1', 'dependency', true
), (
    -- Queued by a broader token with `*` as its path, which the request body allows.
    '20202020-2020-2020-2020-202020202020', 'test-workspace', 'test-user-2',
    '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
    'dependencies', '*', 'dependency', true
);
INSERT INTO public.v2_job_completed (id, workspace_id, duration_ms, status, result) VALUES
    ('19191919-1919-1919-1919-191919191919', 'test-workspace', 1000, 'success'::job_status,
     '{"lock": "DEPS_RESULT"}'),
    ('20202020-2020-2020-2020-202020202020', 'test-workspace', 1000, 'success'::job_status,
     '{"lock": "WILDCARD_DEPS_RESULT"}');

-- A token pairing an app scope with a run scope, as someone driving an app's components
-- programmatically would build. `APP_INLINE_JOB` is an inline-script component run: no
-- `jobs:run` scope can name its kind, so only the `apps:run` half puts it in reach.
INSERT INTO token(token_hash, token_prefix, token, email, label, super_admin, scopes) VALUES (
    encode(sha256('APP_RUNNER_TOKEN'::bytea), 'hex'), 'APP_RUNNE', 'APP_RUNNER_TOKEN',
    'test2@windmill.dev', 'app runner token', false,
    ARRAY['apps:run:u/test-user-2/dash', 'jobs:run:scripts:u/test-user-2/wrapped_script']
);

-- An inline-script component run of app `u/test-user-2/dash`, stamped with the
-- app provenance `execute_component` sets (`trigger_kind = 'app'`).
INSERT INTO public.v2_job (
    id, workspace_id, created_by, created_at, permissioned_as, permissioned_as_email,
    kind, script_lang, runnable_path, tag, visible_to_owner, trigger_kind, trigger, args
) VALUES (
    '16161616-1616-1616-1616-161616161616', 'test-workspace', 'test-user-2',
    '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
    'appscript', 'deno', NULL, 'deno', false, 'app', 'u/test-user-2/dash',
    '{"component": "arg"}'
);
INSERT INTO public.v2_job_completed (id, workspace_id, duration_ms, status, result) VALUES
    ('16161616-1616-1616-1616-161616161616', 'test-workspace', 1000, 'success'::job_status,
     '{"inline": "APP_INLINE_RESULT"}');

-- App embed token for the admin viewer (test-user). Mirrors a minted sandboxed
-- low-code app token: carries the `app_embed` sentinel plus the embed scope set.
-- Used to assert the token is confined to jobs the viewer LAUNCHED, not every job
-- the (admin) viewer could otherwise read.
INSERT INTO token(token_hash, token_prefix, token, email, label, super_admin, scopes) VALUES (
    encode(sha256('EMBED_APP_TOKEN'::bytea), 'hex'), 'EMBED_APP_', 'EMBED_APP_TOKEN',
    'test@windmill.dev', 'app embed token', false,
    ARRAY['apps:run', 'jobs:read', 'app_embed', 'resources:run', 'users:read', 'folders:read']
);

-- A completed app-component job LAUNCHED BY the admin viewer (created_by =
-- test-user), running as the app owner. The embed token must keep reading its own
-- launched job (the `created_by == viewer` fast path).
INSERT INTO public.v2_job (
    id, workspace_id, created_by, created_at, permissioned_as, permissioned_as_email,
    kind, script_lang, runnable_path, tag, visible_to_owner, args
) VALUES (
    '12121212-1212-1212-1212-121212121212', 'test-workspace', 'test-user',
    '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
    'script', 'deno', 'u/test-user-2/app_component', 'deno', false,
    '{"own": "arg"}'
);
INSERT INTO public.v2_job_completed (id, workspace_id, duration_ms, status, result) VALUES
    ('12121212-1212-1212-1212-121212121212', 'test-workspace', 1000, 'success'::job_status,
     '{"own": "EMBED_OWN_RESULT"}');

-- A QUEUED job launched by the admin embed viewer (created_by = test-user). The
-- embed token may cancel its own launched job; it must NOT cancel another user's.
INSERT INTO public.v2_job (
    id, workspace_id, created_by, created_at, permissioned_as, permissioned_as_email,
    kind, script_lang, runnable_path, tag, visible_to_owner
) VALUES (
    '13131313-1313-1313-1313-131313131313', 'test-workspace', 'test-user',
    '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
    'script', 'deno', 'u/test-user-2/app_component', 'deno', false
);
INSERT INTO public.v2_job_queue (id, workspace_id, scheduled_for, running, tag) VALUES
    ('13131313-1313-1313-1313-131313131313', 'test-workspace', '2023-01-01 00:00:00', false, 'deno');

-- RUNNING job: queued (no completed row) and owned by test-user-2. Used to check
-- that `completed/get_result_maybe?get_started=true` authorizes before disclosing
-- running-state to a non-reader.
INSERT INTO public.v2_job (
    id, workspace_id, created_by, created_at, permissioned_as, permissioned_as_email,
    kind, script_lang, runnable_path, tag, visible_to_owner
) VALUES (
    '77777777-7777-7777-7777-777777777777', 'test-workspace', 'test-user-2',
    '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
    'script', 'deno', 'u/test-user-2/running_secret', 'deno', true
);
INSERT INTO public.v2_job_queue (id, workspace_id, scheduled_for, running, tag) VALUES
    ('77777777-7777-7777-7777-777777777777', 'test-workspace', '2023-01-01 00:00:00', true, 'deno');

-- 1. VICTIM job: a completed run of test-user-2's private script, e.g. produced
--    by a public HTTP trigger. `created_by` is the route identity (test-user-2),
--    NOT the viewer; `permissioned_as`/`runnable_path` sit in test-user-2's
--    namespace; `visible_to_owner` is true. Its args + result carry secrets.
--    Pre-fix, test-user-3 could read all of these by UUID.
INSERT INTO public.v2_job (
    id, workspace_id, created_by, created_at, permissioned_as, permissioned_as_email,
    kind, script_lang, runnable_path, tag, visible_to_owner, args
) VALUES (
    'aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa', 'test-workspace', 'test-user-2',
    '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
    'script', 'deno', 'u/test-user-2/secret_script', 'deno', true,
    '{"secret": "LEAK_TEST_ARGS"}'
);
INSERT INTO public.v2_job_completed (
    id, workspace_id, duration_ms, status, result
) VALUES (
    'aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa', 'test-workspace', 1000,
    'success'::job_status, '{"secret": "RESULT_SECRET"}'
);
INSERT INTO public.job_logs (job_id, workspace_id, logs) VALUES
    ('aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa', 'test-workspace', 'secret logs LEAK_TEST_LOGS');

-- 2. APP-style job: run by the viewer (test-user-3) on behalf of an app whose
--    policy executes as test-user-2. `created_by` is the launching viewer, but
--    `permissioned_as`/`runnable_path` are the app owner's and
--    `visible_to_owner` is false (apps hide their component runs from the runs
--    list). This is the case that must KEEP working after the fix: the viewer
--    polls their own component result by UUID.
INSERT INTO public.v2_job (
    id, workspace_id, created_by, created_at, permissioned_as, permissioned_as_email,
    kind, script_lang, runnable_path, tag, visible_to_owner, args
) VALUES (
    'bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb', 'test-workspace', 'test-user-3',
    '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
    'script', 'deno', 'u/test-user-2/app_component', 'deno', false,
    '{"app_arg": "ok"}'
);
INSERT INTO public.v2_job_completed (
    id, workspace_id, duration_ms, status, result
) VALUES (
    'bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb', 'test-workspace', 1000,
    'success'::job_status, '{"app_result": "visible_to_launcher"}'
);

-- 3. ANONYMOUS job: a public-trigger run whose creator is `anonymous`. Reading
--    it without authentication must keep working (unchanged behavior).
INSERT INTO public.v2_job (
    id, workspace_id, created_by, created_at, permissioned_as, permissioned_as_email,
    kind, script_lang, runnable_path, tag, visible_to_owner, args
) VALUES (
    'cccccccc-cccc-cccc-cccc-cccccccccccc', 'test-workspace', 'anonymous',
    '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
    'script', 'deno', 'u/test-user-2/public_trigger', 'deno', true,
    '{"public": "arg"}'
);
INSERT INTO public.v2_job_completed (
    id, workspace_id, duration_ms, status, result
) VALUES (
    'cccccccc-cccc-cccc-cccc-cccccccccccc', 'test-workspace', 1000,
    'success'::job_status, '{"public": "result"}'
);

-- 4. FLOW + STEP: test-user-3 has *read* access to folder `shared` (extra_perms),
--    so they can see flow `f/shared/flow1` (run by test-user-2) even though they
--    did not launch it. The flow's STEP job runs the inner script
--    `u/test-user-2/inner_secret` (test-user-3 has NO direct ACL on it) and is
--    not in their list. Visibility must be INHERITED from the flow root: being
--    able to see the flow means being able to inspect its steps (the flow-run UI
--    fetches each step by id). This guards against the fix over-blocking.
INSERT INTO public.folder (workspace_id, name, display_name, owners, extra_perms, created_by)
VALUES ('test-workspace', 'shared', 'Shared Folder', '{"u/test-user-2"}',
        '{"u/test-user-3": false}', 'test-user-2');

INSERT INTO public.v2_job (
    id, workspace_id, created_by, created_at, permissioned_as, permissioned_as_email,
    kind, script_lang, runnable_path, tag, visible_to_owner
) VALUES (
    'dddddddd-dddd-dddd-dddd-dddddddddddd', 'test-workspace', 'test-user-2',
    '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
    'flow', 'deno', 'f/shared/flow1', 'flow', true
);
INSERT INTO public.v2_job_completed (
    id, workspace_id, duration_ms, status, result
) VALUES (
    'dddddddd-dddd-dddd-dddd-dddddddddddd', 'test-workspace', 1000,
    'success'::job_status, '{"flow": "done"}'
);

INSERT INTO public.v2_job (
    id, workspace_id, created_by, created_at, permissioned_as, permissioned_as_email,
    kind, script_lang, runnable_path, tag, visible_to_owner,
    parent_job, root_job, flow_innermost_root_job, args
) VALUES (
    'eeeeeeee-eeee-eeee-eeee-eeeeeeeeeeee', 'test-workspace', 'test-user-2',
    '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
    'script', 'deno', 'u/test-user-2/inner_secret', 'deno', true,
    'dddddddd-dddd-dddd-dddd-dddddddddddd', 'dddddddd-dddd-dddd-dddd-dddddddddddd',
    'dddddddd-dddd-dddd-dddd-dddddddddddd', '{"step_arg": "x"}'
);
INSERT INTO public.v2_job_completed (
    id, workspace_id, duration_ms, status, result
) VALUES (
    'eeeeeeee-eeee-eeee-eeee-eeeeeeeeeeee', 'test-workspace', 1000,
    'success'::job_status, '{"step": "STEP_RESULT_INHERITED"}'
);

-- 5. DEEP NESTING / MIDDLE-LAYER VISIBILITY: top flow `f/secret/top` is NOT
--    visible to test-user-3; it has a sub-flow step `f/shared/mid` that IS visible
--    (folder `shared`); and that sub-flow has its own leaf step running
--    `u/test-user-2/deep_secret` (not visible). The leaf's `root_job` points at the
--    *outermost* top (not visible), so visibility must come from the *intermediate*
--    sub-flow the user can see — which requires walking the full parent chain, not
--    just [self, root].
INSERT INTO public.folder (workspace_id, name, display_name, owners, extra_perms, created_by)
VALUES ('test-workspace', 'secret', 'Secret Folder', '{"u/test-user-2"}', '{}', 'test-user-2');

-- top flow (not visible to test-user-3)
INSERT INTO public.v2_job (
    id, workspace_id, created_by, created_at, permissioned_as, permissioned_as_email,
    kind, script_lang, runnable_path, tag, visible_to_owner
) VALUES (
    'ffffffff-ffff-ffff-ffff-ffffffffffff', 'test-workspace', 'test-user-2',
    '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
    'flow', 'deno', 'f/secret/top', 'flow', true
);
-- intermediate sub-flow (visible via folder `shared`), child of top
INSERT INTO public.v2_job (
    id, workspace_id, created_by, created_at, permissioned_as, permissioned_as_email,
    kind, script_lang, runnable_path, tag, visible_to_owner,
    parent_job, root_job, flow_innermost_root_job
) VALUES (
    '99999999-9999-9999-9999-999999999999', 'test-workspace', 'test-user-2',
    '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
    'flow', 'deno', 'f/shared/mid', 'flow', true,
    'ffffffff-ffff-ffff-ffff-ffffffffffff', 'ffffffff-ffff-ffff-ffff-ffffffffffff',
    'ffffffff-ffff-ffff-ffff-ffffffffffff'
);
-- leaf step of the sub-flow; runnable not visible, root_job = outermost top (not visible)
INSERT INTO public.v2_job (
    id, workspace_id, created_by, created_at, permissioned_as, permissioned_as_email,
    kind, script_lang, runnable_path, tag, visible_to_owner,
    parent_job, root_job, flow_innermost_root_job
) VALUES (
    '88888888-8888-8888-8888-888888888888', 'test-workspace', 'test-user-2',
    '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
    'script', 'deno', 'u/test-user-2/deep_secret', 'deno', true,
    '99999999-9999-9999-9999-999999999999', 'ffffffff-ffff-ffff-ffff-ffffffffffff',
    '99999999-9999-9999-9999-999999999999'
);
INSERT INTO public.v2_job_completed (id, workspace_id, duration_ms, status, result) VALUES
    ('ffffffff-ffff-ffff-ffff-ffffffffffff', 'test-workspace', 1000, 'success'::job_status,
     '{"top": "TOP_SECRET_RESULT"}'),
    ('99999999-9999-9999-9999-999999999999', 'test-workspace', 1000, 'success'::job_status,
     '{"mid": "MID_RESULT"}'),
    ('88888888-8888-8888-8888-888888888888', 'test-workspace', 1000, 'success'::job_status,
     '{"deep": "DEEP_STEP_INHERITED"}');

-- 6. QUEUED nesting for force-cancel: a hidden top flow (`f/secret/qtop`) whose
--    step is a sub-flow in the visible `shared` folder (`f/shared/qmid`). Force
--    cancel walks up to the highest queued ancestor, so force-cancelling the
--    sub-flow test-user-3 CAN see would kill the top flow they cannot.
INSERT INTO public.v2_job (
    id, workspace_id, created_by, created_at, permissioned_as, permissioned_as_email,
    kind, script_lang, runnable_path, tag, visible_to_owner
) VALUES (
    '66666666-6666-6666-6666-666666666666', 'test-workspace', 'test-user-2',
    '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
    'flow', 'deno', 'f/secret/qtop', 'flow', true
);
INSERT INTO public.v2_job (
    id, workspace_id, created_by, created_at, permissioned_as, permissioned_as_email,
    kind, script_lang, runnable_path, tag, visible_to_owner,
    parent_job, root_job, flow_innermost_root_job
) VALUES (
    '55555555-5555-5555-5555-555555555555', 'test-workspace', 'test-user-2',
    '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
    'flow', 'deno', 'f/shared/qmid', 'flow', true,
    '66666666-6666-6666-6666-666666666666', '66666666-6666-6666-6666-666666666666',
    '66666666-6666-6666-6666-666666666666'
);
INSERT INTO public.v2_job_queue (id, workspace_id, scheduled_for, running, tag) VALUES
    ('66666666-6666-6666-6666-666666666666', 'test-workspace', '2023-01-01 00:00:00', true, 'flow'),
    ('55555555-5555-5555-5555-555555555555', 'test-workspace', '2023-01-01 00:00:00', true, 'flow');

-- A run of test-user-2's flow waiting on an approval step that sets no conditions.
INSERT INTO public.v2_job (
    id, workspace_id, created_by, created_at, permissioned_as, permissioned_as_email,
    kind, runnable_path, tag, visible_to_owner, args
) VALUES (
    '9a9a9a9a-9a9a-9a9a-9a9a-9a9a9a9a9a9a', 'test-workspace', 'test-user-2',
    '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
    'flow', 'u/test-user-2/approval_flow', 'flow', true,
    '{"secret": "LEAK_TEST_ARGS"}'
);
INSERT INTO public.v2_job_queue (id, workspace_id, scheduled_for, running, tag, suspend) VALUES
    ('9a9a9a9a-9a9a-9a9a-9a9a-9a9a9a9a9a9a', 'test-workspace', '2023-01-01 00:00:00', true, 'flow', 1);
INSERT INTO public.v2_job_status (id, flow_status) VALUES (
    '9a9a9a9a-9a9a-9a9a-9a9a-9a9a9a9a9a9a',
    '{"step": 0, "modules": [{"type": "WaitingForEvents", "id": "a", "count": 1, "job": "9b9b9b9b-9b9b-9b9b-9b9b-9b9b9b9b9b9b"}], "failure_module": {"type": "WaitingForPriorSteps", "id": "failure", "parent_module": null}, "preprocessor_module": null}'
);

-- Same, on a step that requires approvers to be logged in without naming groups.
INSERT INTO public.v2_job (
    id, workspace_id, created_by, created_at, permissioned_as, permissioned_as_email,
    kind, runnable_path, tag, visible_to_owner, args
) VALUES (
    '9c9c9c9c-9c9c-9c9c-9c9c-9c9c9c9c9c9c', 'test-workspace', 'test-user-2',
    '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
    'flow', 'u/test-user-2/approval_flow', 'flow', true,
    '{"secret": "LEAK_TEST_ARGS"}'
);
INSERT INTO public.v2_job_queue (id, workspace_id, scheduled_for, running, tag, suspend) VALUES
    ('9c9c9c9c-9c9c-9c9c-9c9c-9c9c9c9c9c9c', 'test-workspace', '2023-01-01 00:00:00', true, 'flow', 1);
INSERT INTO public.v2_job_status (id, flow_status) VALUES (
    '9c9c9c9c-9c9c-9c9c-9c9c-9c9c9c9c9c9c',
    '{"step": 0, "modules": [{"type": "WaitingForEvents", "id": "a", "count": 1, "job": "9d9d9d9d-9d9d-9d9d-9d9d-9d9d9d9d9d9d", "home": {}}], "failure_module": {"type": "WaitingForPriorSteps", "id": "failure", "parent_module": null}, "preprocessor_module": null, "approval_conditions": {"user_auth_required": true, "user_groups_required": [], "self_approval_disabled": false}}'
);

-- Same step, on a run test-user-3 launched through an app that runs test-user-2's flow: the
-- launcher is its `created_by`, while the flow and its identity stay test-user-2's.
INSERT INTO public.v2_job (
    id, workspace_id, created_by, created_at, permissioned_as, permissioned_as_email,
    kind, runnable_path, tag, visible_to_owner
) VALUES (
    '9e9e9e9e-9e9e-9e9e-9e9e-9e9e9e9e9e9e', 'test-workspace', 'test-user-3',
    '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
    'flow', 'u/test-user-2/approval_flow', 'flow', false
);
INSERT INTO public.v2_job_queue (id, workspace_id, scheduled_for, running, tag, suspend) VALUES
    ('9e9e9e9e-9e9e-9e9e-9e9e-9e9e9e9e9e9e', 'test-workspace', '2023-01-01 00:00:00', true, 'flow', 1);
INSERT INTO public.v2_job_status (id, flow_status) VALUES (
    '9e9e9e9e-9e9e-9e9e-9e9e-9e9e9e9e9e9e',
    '{"step": 0, "modules": [{"type": "WaitingForEvents", "id": "a", "count": 1, "job": "9f9f9f9f-9f9f-9f9f-9f9f-9f9f9f9f9f9f", "home": {}}], "failure_module": {"type": "WaitingForPriorSteps", "id": "failure", "parent_module": null}, "preprocessor_module": null, "approval_conditions": {"user_auth_required": true, "user_groups_required": [], "self_approval_disabled": false}}'
);

-- Same step, in a sub-flow of the visible `shared` folder under the hidden top flow
-- `f/secret/qtop`: test-user-3 reads the sub-flow, not its root.
INSERT INTO public.v2_job (
    id, workspace_id, created_by, created_at, permissioned_as, permissioned_as_email,
    kind, runnable_path, tag, visible_to_owner, parent_job, root_job, flow_innermost_root_job
) VALUES (
    '8e8e8e8e-8e8e-8e8e-8e8e-8e8e8e8e8e8e', 'test-workspace', 'test-user-2',
    '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
    'flow', 'f/shared/review', 'flow', true,
    '66666666-6666-6666-6666-666666666666', '66666666-6666-6666-6666-666666666666',
    '66666666-6666-6666-6666-666666666666'
);
INSERT INTO public.v2_job_queue (id, workspace_id, scheduled_for, running, tag, suspend) VALUES
    ('8e8e8e8e-8e8e-8e8e-8e8e-8e8e8e8e8e8e', 'test-workspace', '2023-01-01 00:00:00', true, 'flow', 1);
INSERT INTO public.v2_job_status (id, flow_status) VALUES (
    '8e8e8e8e-8e8e-8e8e-8e8e-8e8e8e8e8e8e',
    '{"step": 0, "modules": [{"type": "WaitingForEvents", "id": "a", "count": 1, "job": "8f8f8f8f-8f8f-8f8f-8f8f-8f8f8f8f8f8f", "home": {}}], "failure_module": {"type": "WaitingForPriorSteps", "id": "failure", "parent_module": null}, "preprocessor_module": null, "approval_conditions": {"user_auth_required": true, "user_groups_required": [], "self_approval_disabled": false}}'
);

-- A run of test-user-2's flow waiting on its third step, with a completed step of a script
-- test-user-3 cannot read and one in the `shared` folder they can.
INSERT INTO public.v2_job (
    id, workspace_id, created_by, created_at, permissioned_as, permissioned_as_email,
    kind, script_lang, runnable_path, tag, visible_to_owner,
    parent_job, root_job, flow_innermost_root_job
) VALUES
    ('a1a1a1a1-a1a1-a1a1-a1a1-a1a1a1a1a1a1', 'test-workspace', 'test-user-2',
     '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
     'flow', 'deno', 'f/secret/steps', 'flow', true, NULL, NULL, NULL),
    ('a2a2a2a2-a2a2-a2a2-a2a2-a2a2a2a2a2a2', 'test-workspace', 'test-user-2',
     '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
     'script', 'deno', 'u/test-user-2/hidden_step', 'deno', true,
     'a1a1a1a1-a1a1-a1a1-a1a1-a1a1a1a1a1a1', 'a1a1a1a1-a1a1-a1a1-a1a1-a1a1a1a1a1a1',
     'a1a1a1a1-a1a1-a1a1-a1a1-a1a1a1a1a1a1'),
    ('a3a3a3a3-a3a3-a3a3-a3a3-a3a3a3a3a3a3', 'test-workspace', 'test-user-2',
     '2023-01-01 00:00:00', 'u/test-user-2', 'test2@windmill.dev',
     'script', 'deno', 'f/shared/visible_step', 'deno', true,
     'a1a1a1a1-a1a1-a1a1-a1a1-a1a1a1a1a1a1', 'a1a1a1a1-a1a1-a1a1-a1a1-a1a1a1a1a1a1',
     'a1a1a1a1-a1a1-a1a1-a1a1-a1a1a1a1a1a1');
INSERT INTO public.v2_job_completed (id, workspace_id, duration_ms, status, result) VALUES
    ('a2a2a2a2-a2a2-a2a2-a2a2-a2a2a2a2a2a2', 'test-workspace', 1000, 'success'::job_status,
     '"HIDDEN_STEP_RESULT"'),
    ('a3a3a3a3-a3a3-a3a3-a3a3-a3a3a3a3a3a3', 'test-workspace', 1000, 'success'::job_status,
     '"SHARED_STEP_RESULT"');
INSERT INTO public.v2_job_queue (id, workspace_id, scheduled_for, running, tag, suspend) VALUES
    ('a1a1a1a1-a1a1-a1a1-a1a1-a1a1a1a1a1a1', 'test-workspace', '2023-01-01 00:00:00', true, 'flow', 1);
INSERT INTO public.v2_job_status (id, flow_status, flow_leaf_jobs) VALUES (
    'a1a1a1a1-a1a1-a1a1-a1a1-a1a1a1a1a1a1',
    '{"step": 2, "modules": [{"type": "Success", "id": "a", "job": "a2a2a2a2-a2a2-a2a2-a2a2-a2a2a2a2a2a2"}, {"type": "Success", "id": "b", "job": "a3a3a3a3-a3a3-a3a3-a3a3-a3a3a3a3a3a3"}, {"type": "WaitingForEvents", "id": "c", "count": 1, "job": "a4a4a4a4-a4a4-a4a4-a4a4-a4a4a4a4a4a4"}], "failure_module": {"type": "WaitingForPriorSteps", "id": "failure", "parent_module": null}, "preprocessor_module": null}',
    '{"a": {"SingleJob": "a2a2a2a2-a2a2-a2a2-a2a2-a2a2a2a2a2a2"}, "b": {"SingleJob": "a3a3a3a3-a3a3-a3a3-a3a3-a3a3a3a3a3a3"}}'
);
