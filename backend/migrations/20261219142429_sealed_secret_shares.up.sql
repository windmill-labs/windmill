-- A sealed secret's data key, encrypted in a holder's browser to `email`'s public key. Shares
-- follow the variable through renames and go with it, and go with the member's keys when they
-- are reset: a share encrypted to a key that no longer exists opens nothing.
CREATE TABLE sealed_secret_share (
    workspace_id VARCHAR(50) NOT NULL,
    path VARCHAR(255) NOT NULL,
    email VARCHAR(255) NOT NULL REFERENCES user_encryption_key(email) ON DELETE CASCADE ON UPDATE CASCADE,
    key_version INT NOT NULL,
    wrapped_key BYTEA NOT NULL,
    shared_by VARCHAR(255) NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id, path, email),
    FOREIGN KEY (workspace_id, path) REFERENCES variable(workspace_id, path) ON DELETE CASCADE ON UPDATE CASCADE
);

CREATE INDEX sealed_secret_share_email_idx ON sealed_secret_share (email);

-- A reader of a sealed secret asking its holders for a share. Only a holder can make one, since
-- only a holder can decrypt the data key.
CREATE TABLE sealed_secret_join_request (
    workspace_id VARCHAR(50) NOT NULL,
    path VARCHAR(255) NOT NULL,
    email VARCHAR(255) NOT NULL REFERENCES user_encryption_key(email) ON DELETE CASCADE ON UPDATE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id, path, email),
    FOREIGN KEY (workspace_id, path) REFERENCES variable(workspace_id, path) ON DELETE CASCADE ON UPDATE CASCADE
);

GRANT ALL ON sealed_secret_share TO windmill_user;
GRANT ALL ON sealed_secret_share TO windmill_admin;
GRANT ALL ON sealed_secret_join_request TO windmill_user;
GRANT ALL ON sealed_secret_join_request TO windmill_admin;
