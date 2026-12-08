-- Campaign attribution of an account created on the managed cloud: the first-touch `wm_attr`
-- cookie (utm parameters, landing path, referrer host) www.windmill.dev set before the signup,
-- as sent with the request that created the account. Written once at account creation and read
-- by internal reporting only. Never written on self-hosted instances. The cascade follows the
-- account out on deletion and rename.
CREATE TABLE signup_attribution (
    email VARCHAR(255) PRIMARY KEY REFERENCES password(email) ON DELETE CASCADE ON UPDATE CASCADE,
    attribution JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
