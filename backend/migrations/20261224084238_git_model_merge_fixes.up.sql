-- A merge records its row before the host merges (`merging`, no merge commit yet), and a revert
-- claims its row before it calls the host (`reverting`); a revert merged on the host but not
-- recorded is `revert_failed`, which Revert finishes. `state_at` dates the latest transition, so
-- a row left mid-way by a stopped server is found and reconciled.
ALTER TABLE git_deploy ALTER COLUMN merge_sha DROP NOT NULL;
ALTER TABLE git_deploy DROP CONSTRAINT IF EXISTS git_deploy_state_check;
ALTER TABLE git_deploy ADD CONSTRAINT git_deploy_state_check CHECK (state IN (
    'merging', 'merged', 'deploying', 'deployed', 'failed', 'reverting', 'revert_failed', 'reverted'));
ALTER TABLE git_deploy ADD COLUMN IF NOT EXISTS state_at TIMESTAMPTZ NOT NULL DEFAULT now();

-- A person's write of a resource in a Git model fork, with the value it left: a merge carries a
-- resource only through these rows, so a job's write (`setResource`) never reaches live.
CREATE TABLE IF NOT EXISTS git_fork_person_edit (
    id BIGSERIAL PRIMARY KEY,
    workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    edited_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    edited_by TEXT NOT NULL,
    deleted BOOLEAN NOT NULL DEFAULT false,
    value JSONB,
    description TEXT,
    resource_type TEXT
);

CREATE INDEX IF NOT EXISTS git_fork_person_edit_path_idx
    ON git_fork_person_edit (workspace_id, path, id DESC);

-- Written in the session of the person's request, under the user roles.
GRANT ALL ON git_fork_person_edit TO windmill_user;
GRANT ALL ON git_fork_person_edit TO windmill_admin;
GRANT ALL ON SEQUENCE git_fork_person_edit_id_seq TO windmill_user;
GRANT ALL ON SEQUENCE git_fork_person_edit_id_seq TO windmill_admin;
GRANT SELECT ON git_fork TO windmill_user;
GRANT SELECT ON git_fork TO windmill_admin;
GRANT SELECT ON git_deploy TO windmill_user;
GRANT SELECT ON git_deploy TO windmill_admin;

-- A deploy in a fork whose review is being merged would be neither in the merge nor in a later
-- review: it is refused until the merge has deployed or failed.
CREATE OR REPLACE FUNCTION git_fork_refuse_deploy_while_merging() RETURNS trigger AS $$
DECLARE
    w TEXT;
BEGIN
    IF TG_TABLE_NAME = 'app_version' THEN
        SELECT workspace_id INTO w FROM app WHERE id = NEW.app_id;
    ELSE
        w := NEW.workspace_id;
    END IF;
    IF EXISTS (SELECT 1 FROM git_deploy
               WHERE fork_workspace_id = w AND state IN ('merging', 'merged', 'deploying')) THEN
        RAISE EXCEPTION 'This fork''s review is being merged: deploy again once the merge is done';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS git_fork_merging_script ON script;
CREATE TRIGGER git_fork_merging_script
    BEFORE INSERT OR UPDATE OF archived ON script
    FOR EACH ROW EXECUTE FUNCTION git_fork_refuse_deploy_while_merging();

DROP TRIGGER IF EXISTS git_fork_merging_flow_version ON flow_version;
CREATE TRIGGER git_fork_merging_flow_version
    BEFORE INSERT ON flow_version
    FOR EACH ROW EXECUTE FUNCTION git_fork_refuse_deploy_while_merging();

DROP TRIGGER IF EXISTS git_fork_merging_flow ON flow;
CREATE TRIGGER git_fork_merging_flow
    BEFORE UPDATE OF archived ON flow
    FOR EACH ROW EXECUTE FUNCTION git_fork_refuse_deploy_while_merging();

DROP TRIGGER IF EXISTS git_fork_merging_app_version ON app_version;
CREATE TRIGGER git_fork_merging_app_version
    BEFORE INSERT ON app_version
    FOR EACH ROW EXECUTE FUNCTION git_fork_refuse_deploy_while_merging();
