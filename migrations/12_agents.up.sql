CREATE TABLE agents.oidc_login_attempt (
    browser_key bytea PRIMARY KEY,
    state_key bytea NOT NULL,
    nonce text NOT NULL,
    verifier text NOT NULL,
    expires_at timestamptz NOT NULL,
    step_up_user uuid CHECK (step_up_user IS NULL)
);
CREATE INDEX agents_login_expiry ON agents.oidc_login_attempt (expires_at);
CREATE TABLE agents.admin_session (
    browser_key bytea PRIMARY KEY,
    user_id uuid NOT NULL,
    csrf text NOT NULL,
    idle_expires_at timestamptz NOT NULL,
    absolute_expires_at timestamptz NOT NULL
);
CREATE INDEX agents_session_expiry ON agents.admin_session (idle_expires_at);
CREATE TABLE agents.daily_usage (
    day date PRIMARY KEY,
    reserved_tokens bigint NOT NULL CHECK (reserved_tokens >= 0)
);
CREATE TABLE agents.agent_proposal (
    id uuid PRIMARY KEY DEFAULT pg_catalog.gen_random_uuid(),
    actor uuid NOT NULL,
    agent text NOT NULL,
    path text NOT NULL,
    patch text NOT NULL,
    digest bytea NOT NULL,
    created_at timestamptz NOT NULL DEFAULT pg_catalog.now()
);
CREATE TABLE agents.agent_audit (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    actor uuid NOT NULL,
    action text NOT NULL CHECK (action IN ('sign_in', 'sign_out', 'chat', 'proposal')),
    agent text,
    proposal_id uuid REFERENCES agents.agent_proposal(id) ON DELETE SET NULL,
    at timestamptz NOT NULL DEFAULT pg_catalog.now()
);
GRANT SELECT, INSERT, DELETE ON agents.oidc_login_attempt TO sw_agents;
GRANT SELECT, INSERT, DELETE, UPDATE (idle_expires_at) ON agents.admin_session TO sw_agents;
GRANT SELECT, INSERT, UPDATE ON agents.daily_usage TO sw_agents;
GRANT SELECT, INSERT ON agents.agent_proposal TO sw_agents;
GRANT INSERT ON agents.agent_audit TO sw_agents;

CREATE TABLE agents.source_head (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    commit_sha text NOT NULL CHECK (commit_sha ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    observed_at timestamptz NOT NULL DEFAULT pg_catalog.now()
);
CREATE TABLE agents.source_cache (
    commit_sha text NOT NULL CHECK (commit_sha ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    path text NOT NULL CHECK (pg_catalog.char_length(path) BETWEEN 1 AND 400),
    contents text NOT NULL CHECK (pg_catalog.octet_length(contents) <= 32768),
    cached_at timestamptz NOT NULL DEFAULT pg_catalog.now(),
    PRIMARY KEY (commit_sha, path)
);
GRANT SELECT, INSERT, UPDATE (commit_sha, observed_at) ON agents.source_head TO sw_agents;
GRANT SELECT, INSERT, DELETE ON agents.source_cache TO sw_agents;
