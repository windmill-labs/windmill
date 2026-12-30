-- Batches of deploys whose CI tests the server queues once their locks are generated.
CREATE TABLE ci_test_batch (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    workspace_id VARCHAR(50) NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
    items JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    claimed_at TIMESTAMPTZ
);

GRANT ALL ON ci_test_batch TO windmill_user;
GRANT ALL ON ci_test_batch TO windmill_admin;
