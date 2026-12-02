ALTER TABLE job_perms ADD COLUMN IF NOT EXISTS via_ext_jwt BOOLEAN NOT NULL DEFAULT false;

-- Runs already started through an external JWT, whose identity holds no membership here.
UPDATE job_perms p SET via_ext_jwt = true
WHERE NOT EXISTS (SELECT 1 FROM usr u WHERE u.workspace_id = p.workspace_id AND u.email = p.email)
  AND EXISTS (SELECT 1 FROM unique_ext_jwt_token t WHERE t.email = p.email);
