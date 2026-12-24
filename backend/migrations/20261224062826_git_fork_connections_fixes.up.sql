-- The live path each resource and secret variable of a Git model fork was copied from, kept on the
-- fork's current path: the "In forks" rule follows the item through a rename in the fork. A fork
-- item with no row here was made by the fork.
CREATE TABLE IF NOT EXISTS git_fork_origin (
    workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('resource', 'variable')),
    path TEXT NOT NULL,
    live_path TEXT NOT NULL,
    PRIMARY KEY (workspace_id, kind, path)
);

INSERT INTO git_fork_origin (workspace_id, kind, path, live_path)
SELECT f.fork_workspace_id, 'resource', r.path, r.path
FROM git_fork f
JOIN resource r ON r.workspace_id = f.fork_workspace_id
WHERE EXISTS (SELECT 1 FROM resource p WHERE p.workspace_id = f.parent_workspace_id AND p.path = r.path)
ON CONFLICT DO NOTHING;

INSERT INTO git_fork_origin (workspace_id, kind, path, live_path)
SELECT f.fork_workspace_id, 'variable', v.path, v.path
FROM git_fork f
JOIN variable v ON v.workspace_id = f.fork_workspace_id AND v.is_secret
WHERE EXISTS (SELECT 1 FROM variable p WHERE p.workspace_id = f.parent_workspace_id AND p.path = v.path)
ON CONFLICT DO NOTHING;

-- The triggers below run in the session that renames or deletes an item, under the user roles.
GRANT ALL ON git_fork_origin TO windmill_user;
GRANT ALL ON git_fork_origin TO windmill_admin;
GRANT ALL ON git_fork_rule TO windmill_user;
GRANT ALL ON git_fork_rule TO windmill_admin;

-- One row per job, item and outcome, however often the job reads it.
DELETE FROM git_fork_access a
USING git_fork_access b
WHERE a.job_id = b.job_id AND a.kind = b.kind AND a.path = b.path AND a.outcome = b.outcome
  AND a.ctid > b.ctid;
CREATE UNIQUE INDEX IF NOT EXISTS git_fork_access_once
    ON git_fork_access (job_id, kind, path, outcome);
DROP INDEX IF EXISTS git_fork_access_job_idx;

-- A live item's rule follows it through a rename and goes with it when it is deleted; a fork
-- item's origin follows it through a rename and stays when it is deleted, so an item made again
-- at that path is still under live's rule.
CREATE OR REPLACE FUNCTION git_fork_follow_item() RETURNS trigger AS $$
DECLARE
    k TEXT := CASE TG_TABLE_NAME WHEN 'resource' THEN 'resource' ELSE 'variable' END;
BEGIN
    IF TG_OP = 'DELETE' THEN
        DELETE FROM git_fork_rule
        WHERE workspace_id = OLD.workspace_id AND kind = k AND path = OLD.path;
        RETURN OLD;
    END IF;
    IF NEW.path IS DISTINCT FROM OLD.path THEN
        DELETE FROM git_fork_rule
        WHERE workspace_id = NEW.workspace_id AND kind = k AND path = NEW.path;
        UPDATE git_fork_rule SET path = NEW.path
        WHERE workspace_id = OLD.workspace_id AND kind = k AND path = OLD.path;
        DELETE FROM git_fork_origin
        WHERE workspace_id = NEW.workspace_id AND kind = k AND path = NEW.path;
        UPDATE git_fork_origin SET path = NEW.path
        WHERE workspace_id = OLD.workspace_id AND kind = k AND path = OLD.path;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS git_fork_follow_resource ON resource;
CREATE TRIGGER git_fork_follow_resource
    AFTER UPDATE OF path OR DELETE ON resource
    FOR EACH ROW EXECUTE FUNCTION git_fork_follow_item();

DROP TRIGGER IF EXISTS git_fork_follow_variable ON variable;
CREATE TRIGGER git_fork_follow_variable
    AFTER UPDATE OF path OR DELETE ON variable
    FOR EACH ROW EXECUTE FUNCTION git_fork_follow_item();
