-- A job's request to read a sealed secret: a vault member approves it in their browser by
-- sealing the value to the job's one-time public key. `response` is that ciphertext, which only
-- the waiting job can open; it is cleared once the job collects it.
CREATE TABLE sealed_secret_request (
    id UUID PRIMARY KEY,
    workspace_id VARCHAR(50) NOT NULL,
    path VARCHAR(255) NOT NULL,
    scope VARCHAR(255) NOT NULL,
    job_id UUID NOT NULL,
    ephemeral_public_key BYTEA NOT NULL,
    status VARCHAR(20) NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending', 'approved', 'denied', 'collected')),
    decided_by VARCHAR(255),
    response BYTEA,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL,
    decided_at TIMESTAMPTZ
);

CREATE INDEX sealed_secret_request_pending_idx
    ON sealed_secret_request (workspace_id, scope) WHERE status = 'pending';
CREATE INDEX sealed_secret_request_created_at_idx ON sealed_secret_request (created_at);

GRANT ALL ON sealed_secret_request TO windmill_user;
GRANT ALL ON sealed_secret_request TO windmill_admin;
