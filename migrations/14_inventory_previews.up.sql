CREATE TABLE sessions.inventory_preview (
    session_id bytea NOT NULL REFERENCES sessions.session_owner (session_id) ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('import', 'catalog')),
    stack_id uuid NOT NULL REFERENCES app.stack (id) ON DELETE CASCADE,
    token_hash bytea NOT NULL CHECK (pg_catalog.octet_length(token_hash) = 32),
    snapshot bytea NOT NULL CHECK (pg_catalog.octet_length(snapshot) = 32),
    payload jsonb NOT NULL CHECK (pg_catalog.jsonb_typeof(payload) = 'object'),
    expires_at timestamptz NOT NULL,
    PRIMARY KEY (session_id, kind)
);
CREATE INDEX inventory_preview_stack ON sessions.inventory_preview (stack_id);
CREATE INDEX inventory_preview_expiry ON sessions.inventory_preview (expires_at);

ALTER TABLE sessions.inventory_preview ENABLE ROW LEVEL SECURITY;
ALTER TABLE sessions.inventory_preview FORCE ROW LEVEL SECURITY;
CREATE POLICY inventory_preview_owner ON sessions.inventory_preview TO sw_web
    USING (session_id IN (
        SELECT owner.session_id FROM sessions.session_owner AS owner
        WHERE owner.user_id = NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid
    ));
GRANT SELECT, INSERT, UPDATE, DELETE ON sessions.inventory_preview TO sw_web;

CREATE FUNCTION sessions.purge_inventory_previews() RETURNS void
    LANGUAGE sql SECURITY DEFINER
    SET search_path = pg_catalog, sessions, pg_temp
    AS $$
        DELETE FROM sessions.inventory_preview WHERE expires_at <= pg_catalog.now();
    $$;
REVOKE EXECUTE ON FUNCTION sessions.purge_inventory_previews() FROM PUBLIC;
GRANT EXECUTE ON FUNCTION sessions.purge_inventory_previews() TO sw_web;
