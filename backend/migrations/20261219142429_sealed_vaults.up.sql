-- The vault of a folder (`f/<name>`) or a user's namespace (`u/<name>`): the sealed values under
-- that scope are encrypted to its public key. Its private key is held only as `sealed_vault_member`
-- copies. A new key version replaces the key pair and every sealed value of the scope at once.
CREATE TABLE sealed_vault (
    workspace_id VARCHAR(50) NOT NULL,
    scope VARCHAR(255) NOT NULL,
    vault_id UUID NOT NULL,
    key_version INT NOT NULL,
    public_key BYTEA NOT NULL,
    created_by VARCHAR(255) NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id, scope)
);

-- The vault's private key, encrypted in a member's browser to `email`'s public key. It goes with
-- the member's keys when they are reset: a copy encrypted to a key that no longer exists opens
-- nothing.
CREATE TABLE sealed_vault_member (
    workspace_id VARCHAR(50) NOT NULL,
    scope VARCHAR(255) NOT NULL,
    email VARCHAR(255) NOT NULL REFERENCES user_encryption_key(email) ON DELETE CASCADE ON UPDATE CASCADE,
    key_version INT NOT NULL,
    wrapped_key BYTEA NOT NULL,
    added_by VARCHAR(255) NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id, scope, email),
    FOREIGN KEY (workspace_id, scope) REFERENCES sealed_vault(workspace_id, scope) ON DELETE CASCADE ON UPDATE CASCADE
);

CREATE INDEX sealed_vault_member_email_idx ON sealed_vault_member (email);

GRANT ALL ON sealed_vault TO windmill_user;
GRANT ALL ON sealed_vault TO windmill_admin;
GRANT ALL ON sealed_vault_member TO windmill_user;
GRANT ALL ON sealed_vault_member TO windmill_admin;
