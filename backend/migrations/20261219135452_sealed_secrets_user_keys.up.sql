-- A member's sealed-secret identity: an X25519 public key, and the matching private key
-- encrypted in the browser. The server never sees the private key in clear: each copy here is
-- encrypted under a key only the member can derive, from a passkey's PRF output or from the
-- recovery code shown once at setup. The account key cascades so a later account with the same
-- address cannot inherit them.
CREATE TABLE user_encryption_key (
    email VARCHAR(255) PRIMARY KEY REFERENCES password(email) ON DELETE CASCADE ON UPDATE CASCADE,
    public_key BYTEA NOT NULL,
    recovery_wrapped_private_key BYTEA NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- A passkey that unlocks the private key through the WebAuthn PRF extension, evaluated with
-- `prf_salt`. `public_key` (SPKI) and `algorithm` (COSE) verify its assertions.
CREATE TABLE user_passkey (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    email VARCHAR(255) NOT NULL REFERENCES user_encryption_key(email) ON DELETE CASCADE ON UPDATE CASCADE,
    credential_id BYTEA NOT NULL UNIQUE,
    public_key BYTEA NOT NULL,
    algorithm INT NOT NULL,
    prf_salt BYTEA NOT NULL,
    wrapped_private_key BYTEA NOT NULL,
    name VARCHAR(255) NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_used_at TIMESTAMPTZ
);

CREATE INDEX user_passkey_email_idx ON user_passkey (email);

GRANT ALL ON user_encryption_key TO windmill_user;
GRANT ALL ON user_encryption_key TO windmill_admin;
GRANT ALL ON user_passkey TO windmill_user;
GRANT ALL ON user_passkey TO windmill_admin;
