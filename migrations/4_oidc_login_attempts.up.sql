CREATE TABLE sessions.oidc_login_attempt (
    browser_key bytea PRIMARY KEY CHECK (pg_catalog.octet_length(browser_key) = 32),
    state_key bytea NOT NULL CHECK (pg_catalog.octet_length(state_key) = 32),
    nonce text NOT NULL,
    verifier text NOT NULL,
    expires_at timestamptz NOT NULL
);
CREATE INDEX oidc_login_attempt_expires_at ON sessions.oidc_login_attempt (expires_at);

GRANT SELECT, INSERT, DELETE ON sessions.oidc_login_attempt TO sw_web;
