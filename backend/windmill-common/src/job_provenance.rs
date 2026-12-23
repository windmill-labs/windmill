use serde_json::Value;
use uuid::Uuid;

use crate::{db::DB, error::Result, item_digest, jobs::JobKind, scripts::ScriptHash};

/// Where a job's code comes from, as far as its chain of parents can prove it.
pub struct JobProvenance {
    /// True only when the job and every ancestor run code at a path taken from a
    /// deployed version, never from the request that created the job. A chain rooted at a
    /// hub script is never deployed.
    pub deployed: bool,
    /// Deployed, and every script and flow in the chain runs the version its path
    /// currently resolves to. Any past version still counts as deployed, and a run started
    /// before a redeploy stops being latest once the redeploy lands. App runs never count:
    /// app scripts are not tied to an app version.
    pub latest: bool,
    /// The job's own script hash (hex) or flow version id; `None` for other kinds.
    pub version: Option<String>,
    /// The chain reached a parent it cannot read (other workspace, depth cap), so
    /// nothing above that point is known.
    pub unproven_ancestry: bool,
    /// The item paths the chain took from a request, top-most first: for the job to act as
    /// them, its identity must be one that could have deployed there. A job whose code
    /// and path both derive from a claimed parent adds no claim of its own.
    pub claimed_paths: Vec<ClaimedPath>,
    /// The identity the job runs as.
    pub permissioned_as: String,
    pub parent_path: Option<String>,
    pub root_id: Uuid,
    pub root_path: Option<String>,
    pub root_kind: JobKind,
    pub root_trigger_kind: Option<String>,
    /// What triggered the root job, as recorded in `v2_job.trigger`.
    pub root_trigger: Option<String>,
    pub root_version: Option<String>,
    /// See [`item_digest`]. Only scripts, flows and flow steps' inline scripts have one.
    pub digest: Option<String>,
    pub root_digest: Option<String>,
    /// The job's worker tag.
    pub tag: String,
    /// The group of the worker running the job, if it is running.
    pub worker_group: Option<String>,
    pub run_as_type: RunAsType,
}

/// What `permissioned_as` names.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum RunAsType {
    User,
    ServiceAccount,
    Group,
    /// No member of the workspace: a superadmin outside it, a built-in identity
    /// (`superadmin_secret@windmill.dev`, ...) or a user since removed.
    NonMember,
}

impl RunAsType {
    pub fn as_str(&self) -> &'static str {
        match self {
            RunAsType::User => "user",
            RunAsType::ServiceAccount => "service_account",
            RunAsType::Group => "group",
            RunAsType::NonMember => "non_member",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ClaimedPath {
    /// The deployable item the claim stands for: an app script's claim is its app.
    pub path: String,
    pub item: ClaimedItem,
    /// The identity of the job that made the claim: a deployed child can run as another
    /// identity (`on_behalf_of`) than the preview it runs under.
    pub permissioned_as: String,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum ClaimedItem {
    Script,
    /// A preview without a parent at `<app>/<component>`: deploying the app runs its
    /// inline script at that path with the same identity, so writing the app suffices.
    ScriptOrAppComponent,
    Flow,
    App,
}

struct LineageJob {
    id: Uuid,
    parent_job: Option<Uuid>,
    kind: JobKind,
    runnable_path: Option<String>,
    runnable_id: Option<i64>,
    trigger_kind: Option<String>,
    trigger: Option<String>,
    tag: String,
    permissioned_as: String,
    origin_verified: bool,
    current_version: bool,
    /// A parentless preview running a deployed flow's dynamic select code, unaltered.
    dyn_select: bool,
    restarted: bool,
    /// The job a restart rebuilt this one from.
    restarted_from: Option<String>,
    app_stamped: bool,
    args_modules: bool,
    worker_group: Option<String>,
    run_as_type: Option<String>,
    /// What the digest hashes, for the job and the root only.
    digest_source: Option<Value>,
}

/// Reads any job of `w_id` regardless of the caller: authorize access to `job_id` first.
pub async fn job_provenance(db: &DB, job_id: &Uuid, w_id: &str) -> Result<Option<JobProvenance>> {
    let lineage = sqlx::query_as!(
        LineageJob,
        r#"WITH RECURSIVE lineage AS (
            SELECT id, parent_job, kind, runnable_path, runnable_id, trigger_kind, trigger,
                tag, permissioned_as, args, 0 AS depth
            FROM v2_job WHERE id = $1 AND workspace_id = $2
          UNION ALL
            SELECT p.id, p.parent_job, p.kind, p.runnable_path, p.runnable_id, p.trigger_kind,
                p.trigger, p.tag, p.permissioned_as, p.args, l.depth + 1
            FROM v2_job p JOIN lineage l ON p.id = l.parent_job
            WHERE p.workspace_id = $2 AND l.depth < 100
        )
        SELECT id AS "id!", parent_job, kind AS "kind!: JobKind", runnable_path, runnable_id,
            trigger_kind::text AS trigger_kind, trigger, tag AS "tag!",
            permissioned_as::text AS "permissioned_as!",
            -- A restart takes its flow version from the request, so a trusted flow path
            -- can carry another flow's code: the version must belong to that path.
            CASE kind
                WHEN 'flow' THEN EXISTS (SELECT 1 FROM flow_version fv
                    WHERE fv.id = runnable_id AND fv.path = runnable_path AND fv.workspace_id = $2)
                WHEN 'script' THEN EXISTS (SELECT 1 FROM script s
                    WHERE s.hash = runnable_id AND s.path = runnable_path AND s.workspace_id = $2
                        AND NOT s.deleted)
                ELSE true
            END AS "origin_verified!",
            -- What `run/f` and `run/p` resolve the path to now; for scripts the predicate of
            -- `get_latest_deployed_script_hash`.
            COALESCE(CASE kind
                WHEN 'flow' THEN runnable_id = (SELECT f.versions[array_upper(f.versions, 1)]
                    FROM flow f WHERE f.path = runnable_path AND f.workspace_id = $2)
                WHEN 'script' THEN runnable_id = (SELECT s.hash FROM script s
                    WHERE s.path = runnable_path AND s.workspace_id = $2 AND NOT s.deleted
                        AND s.lock IS NOT NULL AND s.lock_error_logs IS NULL
                    ORDER BY s.created_at DESC LIMIT 1)
                WHEN 'preview' THEN dyn_select.version = (SELECT f.versions[array_upper(f.versions, 1)]
                    FROM flow f WHERE f.path = runnable_path AND f.workspace_id = $2)
            END, false) AS "current_version!",
            dyn_select.version IS NOT NULL AS "dyn_select!",
            EXISTS (SELECT 1 FROM v2_job_status st WHERE st.id = lineage.id
                    AND jsonb_typeof(st.flow_status->'restarted_from') = 'object')
                OR EXISTS (SELECT 1 FROM v2_job_completed c WHERE c.id = lineage.id
                    AND jsonb_typeof(c.flow_status->'restarted_from') = 'object')
                AS "restarted!",
            COALESCE(
                (SELECT st.flow_status->'restarted_from'->>'flow_job_id' FROM v2_job_status st
                    WHERE st.id = lineage.id),
                (SELECT c.flow_status->'restarted_from'->>'flow_job_id' FROM v2_job_completed c
                    WHERE c.id = lineage.id)
            ) AS restarted_from,
            -- Only deployed-app runs are stamped with their app; an app editor preview
            -- runs app code at an app path it does not have to own.
            COALESCE(trigger_kind = 'app' AND starts_with(runnable_path, trigger || '/'), false)
                AS "app_stamped!",
            -- A preview's modules come from its args, which its parent may have taken from
            -- the caller.
            COALESCE(jsonb_typeof(args->'_MODULES') = 'object', false) AS "args_modules!",
            CASE WHEN depth = 0 THEN (SELECT wp.worker_group FROM v2_job_queue q
                JOIN worker_ping wp ON wp.worker = q.worker WHERE q.id = lineage.id)
            END AS worker_group,
            CASE WHEN depth = 0 THEN CASE
                WHEN starts_with(permissioned_as, 'g/') THEN 'group'
                ELSE (SELECT CASE WHEN u.is_service_account THEN 'service_account' ELSE 'user' END
                    FROM usr u WHERE starts_with(permissioned_as, 'u/')
                        AND u.username = substr(permissioned_as, 3) AND u.workspace_id = $2)
            END END AS run_as_type,
            -- The canonical item `item_digest` hashes, null members included.
            CASE WHEN depth = 0 OR depth = max(depth) OVER () THEN CASE kind
                WHEN 'script' THEN (SELECT jsonb_build_object('content', s.content,
                        'lock', s.lock, 'codebase', s.codebase,
                        'modules', (SELECT jsonb_object_agg(m.key, m.value - 'language')
                            FROM jsonb_each(s.modules) m))
                    FROM script s WHERE s.hash = runnable_id AND s.workspace_id = $2
                        AND NOT s.deleted)
                WHEN 'flow' THEN (SELECT fv.value FROM flow_version fv
                    WHERE fv.id = runnable_id AND fv.workspace_id = $2)
                WHEN 'flowscript' THEN (SELECT jsonb_build_object('content', n.code,
                        'lock', n.lock)
                    FROM flow_node n WHERE n.id = runnable_id AND n.workspace_id = $2)
            END END AS digest_source
        FROM lineage
        -- A deployed flow's dynamic select runs the code its schema stores as a parentless
        -- preview at the flow's path. `run/preview` takes the same shape from the caller, so
        -- only content equal to a version's, with nothing else that changes what runs, counts:
        -- a hash runs that script instead, as does a dedicated worker (a `<ws>:` tag, or a long one
        -- hashed by `dedicated_worker_tag` past its first 33 chars), and a lock, modules or temp
        -- script refs alter it.
        LEFT JOIN LATERAL (
            SELECT max(fv.id) AS version FROM v2_job j JOIN flow_version fv
                ON fv.workspace_id = $2 AND fv.path = j.runnable_path
                    AND fv.schema->>'x-windmill-dyn-select-code' = j.raw_code
                    -- `push` reconciles bun and bunnative from the code's `//native`.
                    AND replace(fv.schema->>'x-windmill-dyn-select-lang', 'bunnative', 'bun')
                        = replace(j.script_lang::text, 'bunnative', 'bun')
            WHERE j.id = lineage.id AND j.runnable_id IS NULL AND j.raw_lock IS NULL
                AND NOT starts_with(j.tag, left($2 || ':', 33))
                AND jsonb_typeof(j.args->'_MODULES') IS NULL
                AND jsonb_typeof(j.args->'_TEMP_SCRIPT_REFS') IS NULL
                -- Its token's `sub` is that of a script at the path, or of an app's inline
                -- script when the path is `<app>/<component>`: a flow may share that path, and
                -- only a writer of the script or app can then mint it.
                AND NOT EXISTS (SELECT 1 FROM script s
                    WHERE s.workspace_id = $2 AND s.path = j.runnable_path)
                AND NOT EXISTS (SELECT 1 FROM app a WHERE a.workspace_id = $2
                    AND a.path = regexp_replace(j.runnable_path, '/[^/]*$', ''))
        ) dyn_select ON lineage.kind = 'preview' AND lineage.parent_job IS NULL
        ORDER BY depth"#,
        job_id,
        w_id
    )
    .fetch_all(db)
    .await?;

    let Some(root) = lineage.last() else {
        return Ok(None);
    };
    // An ancestor missing from v2_job (other workspace, depth cap) leaves the chain unproven.
    let unproven_ancestry = root.parent_job.is_some();

    // Walk from the root down: whether a job runs stored code can depend on its parent.
    let mut claimed_paths = vec![];
    let mut all_stored = true;
    let mut all_current = true;
    let mut restart_origins = vec![];
    let mut parent: Option<(&LineageJob, bool)> = None;
    for job in lineage.iter().rev() {
        // A restart rebuilds a job from a past run, under a current flow or with nothing
        // above it, so it runs that run's code: a flow's own version can still be checked,
        // anything else is current only if the run it was rebuilt from is.
        if job.restarted && job.kind != JobKind::Flow {
            match job.restarted_from.as_deref().map(Uuid::parse_str) {
                Some(Ok(origin)) => restart_origins.push(origin),
                _ => all_current = false,
            }
        } else {
            all_current &= runs_current_version(job);
        }
        let stored = runs_stored_code(job, parent);
        if !stored {
            all_stored = false;
            if !derives_from_claimed_parent(job, parent) {
                if let Some(claim) = claimed_path(job, parent.is_none()) {
                    claimed_paths.push(claim);
                }
            }
        }
        parent = Some((job, stored));
    }

    // Hub code counts as stored for the jobs under it, but a chain rooted at a hub script was
    // never deployed here: any member may start one, with whatever arguments they choose.
    let hub_root = root.kind == JobKind::Script_Hub
        || root
            .runnable_path
            .as_deref()
            .is_some_and(|p| p.starts_with("hub/"));
    let deployed = !unproven_ancestry && all_stored && !hub_root;
    if deployed && all_current {
        for origin in restart_origins {
            if !restart_origin_is_current(db, &origin, w_id).await? {
                all_current = false;
                break;
            }
        }
    }
    let job = &lineage[0];
    let digest = item_digest_of(job);
    let root_digest = item_digest_of(root);
    let run_as_type = match job.run_as_type.as_deref() {
        Some("group") => RunAsType::Group,
        Some("service_account") => RunAsType::ServiceAccount,
        Some("user") => RunAsType::User,
        _ => RunAsType::NonMember,
    };
    Ok(Some(JobProvenance {
        deployed,
        latest: deployed && all_current,
        version: version(&lineage[0]),
        unproven_ancestry,
        claimed_paths,
        permissioned_as: lineage[0].permissioned_as.clone(),
        parent_path: lineage.get(1).and_then(|j| j.runnable_path.clone()),
        root_id: root.id,
        root_path: root.runnable_path.clone(),
        root_kind: root.kind,
        root_trigger_kind: root.trigger_kind.clone(),
        root_trigger: root.trigger.clone(),
        root_version: version(root),
        digest,
        root_digest,
        tag: job.tag.clone(),
        worker_group: job.worker_group.clone(),
        run_as_type,
    }))
}

/// Whether the completed job a restart rebuilt a job from ran current code: its nearest
/// flow ancestor runs the current version of its path, and nothing between them was itself
/// rebuilt by a restart (which would carry an older run's code again).
async fn restart_origin_is_current(db: &DB, origin: &Uuid, w_id: &str) -> Result<bool> {
    let current = sqlx::query_scalar!(
        r#"WITH RECURSIVE up AS (
            SELECT id, parent_job, kind, runnable_id, runnable_path, 0 AS depth
            FROM v2_job WHERE id = $1 AND workspace_id = $2
          UNION ALL
            SELECT p.id, p.parent_job, p.kind, p.runnable_id, p.runnable_path, u.depth + 1
            FROM v2_job p JOIN up u ON p.id = u.parent_job
            WHERE p.workspace_id = $2 AND u.kind <> 'flow' AND u.depth < 100
        )
        SELECT EXISTS (SELECT 1 FROM up WHERE kind = 'flow'
                AND runnable_id = (SELECT f.versions[array_upper(f.versions, 1)]
                    FROM flow f WHERE f.path = up.runnable_path AND f.workspace_id = $2))
            AND NOT EXISTS (SELECT 1 FROM up WHERE kind <> 'flow' AND (
                EXISTS (SELECT 1 FROM v2_job_completed c WHERE c.id = up.id
                    AND jsonb_typeof(c.flow_status->'restarted_from') = 'object')
                OR EXISTS (SELECT 1 FROM v2_job_status st WHERE st.id = up.id
                    AND jsonb_typeof(st.flow_status->'restarted_from') = 'object')))
            AS "current!""#,
        origin,
        w_id
    )
    .fetch_one(db)
    .await?;
    Ok(current)
}

fn item_digest_of(job: &LineageJob) -> Option<String> {
    let source = job.digest_source.as_ref()?;
    if job.kind == JobKind::Flow && item_digest::references_flow_nodes(source) {
        return None;
    }
    Some(item_digest::digest(source))
}

fn version(job: &LineageJob) -> Option<String> {
    match job.kind {
        JobKind::Script => job.runnable_id.map(|h| ScriptHash(h).to_string()),
        JobKind::Flow => job.runnable_id.map(|v| v.to_string()),
        _ => None,
    }
}

/// Only meaningful under `deployed`, which already excludes every kind that runs
/// request-supplied code.
fn runs_current_version(job: &LineageJob) -> bool {
    match job.kind {
        JobKind::Script | JobKind::Flow => job.current_version,
        // A flow node is a loop or branch body taken from the version of the flow above
        // it, which is checked itself.
        JobKind::FlowNode => job.parent_job.is_some(),
        // An app script is keyed by its content, not by an app version, so a past
        // deployment's script cannot be told apart from the current one's.
        JobKind::AppScript => false,
        JobKind::Preview if job.app_stamped => false,
        JobKind::Preview if job.dyn_select => job.current_version,
        // They run no code of their own beyond what checked jobs above them define, or
        // (hub) the path names the version.
        JobKind::Script_Hub
        | JobKind::SingleStepFlow
        | JobKind::FlowScript
        | JobKind::AIAgent
        | JobKind::Preview
        | JobKind::FlowPreview
        | JobKind::Dependencies
        | JobKind::FlowDependencies
        | JobKind::AppDependencies
        | JobKind::Identity
        | JobKind::Noop
        | JobKind::DeploymentCallback
        | JobKind::UnassignedScript
        | JobKind::UnassignedFlow
        | JobKind::UnassignedSinglestepFlow => true,
    }
}

/// Whether the job's code and its path are both fixed by what was deployed (or, for a
/// hub script, published), rather than supplied by the request that created the job.
/// `parent` is the job's parent and whether it runs stored code.
fn runs_stored_code(job: &LineageJob, parent: Option<(&LineageJob, bool)>) -> bool {
    match job.kind {
        JobKind::Script
        | JobKind::Script_Hub
        | JobKind::Flow
        | JobKind::SingleStepFlow
        | JobKind::FlowScript
        | JobKind::FlowNode
        | JobKind::AIAgent => job.origin_verified,
        JobKind::AppScript => job.app_stamped,
        // A deployed app without `app_script` entries runs its inline scripts as previews
        // of the content its policy pins; a deployed flow runs its dynamic select code as one.
        JobKind::Preview if job.app_stamped || job.dyn_select => true,
        // No API route takes a preview's code together with a parent (`restart_flow` drops
        // the parent of a restarted flow preview): a preview with a parent runs its parent's
        // own definition (a flow step, loop or branch body, agent tool, workflow-as-code
        // task or module). A flow deployed before flow nodes, or run with
        // `DISABLE_FLOW_SCRIPT`, runs its inline steps this way.
        JobKind::Preview | JobKind::FlowPreview => {
            !job.args_modules
                && parent.is_some_and(|(p, p_stored)| p_stored && path_within(job, p))
        }
        JobKind::Dependencies
        | JobKind::FlowDependencies
        | JobKind::AppDependencies
        | JobKind::Identity
        | JobKind::Noop
        | JobKind::DeploymentCallback
        | JobKind::UnassignedScript
        | JobKind::UnassignedFlow
        | JobKind::UnassignedSinglestepFlow => false,
    }
}

/// A job pushed by a worker running a request-supplied parent, at or under that
/// parent's path, claims nothing the parent did not already claim. The parent's claim
/// covers it only if the parent's path names an item, so that its claim is checked.
fn derives_from_claimed_parent(job: &LineageJob, parent: Option<(&LineageJob, bool)>) -> bool {
    parent.is_some_and(|(p, p_stored)| {
        !p_stored && p.runnable_path.as_deref().is_some_and(names_an_item) && path_within(job, p)
    })
}

/// Items only live under these namespaces (a preview without a path runs at `tmp/main`):
/// a path outside them cannot be an item's path in a `sub`, so claiming it claims nothing.
fn names_an_item(path: &str) -> bool {
    ["u/", "f/", "g/", "hub/"]
        .iter()
        .any(|ns| path.starts_with(ns))
}

fn path_within(job: &LineageJob, parent: &LineageJob) -> bool {
    match (
        job.runnable_path.as_deref(),
        parent.runnable_path.as_deref(),
    ) {
        (Some(path), Some(parent_path)) if !parent_path.is_empty() => {
            path == parent_path
                || path
                    .strip_prefix(parent_path)
                    .is_some_and(|rest| rest.starts_with('/'))
        }
        _ => false,
    }
}

fn claimed_path(job: &LineageJob, top_level: bool) -> Option<ClaimedPath> {
    let path = job.runnable_path.as_deref().filter(|p| names_an_item(p))?;
    let (path, item) = match job.kind {
        // The server derives an app script's path as `<app path>/<component>`, with the
        // component a single segment.
        JobKind::AppScript => (
            path.rsplit_once('/').map_or(path, |(app, _)| app),
            ClaimedItem::App,
        ),
        JobKind::AppDependencies => (path, ClaimedItem::App),
        JobKind::Preview if top_level => (path, ClaimedItem::ScriptOrAppComponent),
        JobKind::Flow
        | JobKind::FlowPreview
        | JobKind::FlowDependencies
        | JobKind::FlowNode
        | JobKind::FlowScript
        | JobKind::SingleStepFlow
        | JobKind::AIAgent
        | JobKind::UnassignedFlow
        | JobKind::UnassignedSinglestepFlow => (path, ClaimedItem::Flow),
        JobKind::Script
        | JobKind::Script_Hub
        | JobKind::Preview
        | JobKind::Dependencies
        | JobKind::Identity
        | JobKind::Noop
        | JobKind::DeploymentCallback
        | JobKind::UnassignedScript => (path, ClaimedItem::Script),
    };
    Some(ClaimedPath {
        path: path.to_string(),
        item,
        permissioned_as: job.permissioned_as.clone(),
    })
}
