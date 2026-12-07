-- The verified OIDC issuer and subject are the only keys used for account bootstrap.
CREATE FUNCTION app.upsert_login(issuer text, subject text) RETURNS uuid
    LANGUAGE plpgsql STRICT SECURITY DEFINER
    SET search_path = pg_catalog, app, pg_temp
    AS $$
    DECLARE
        login_user_id uuid;
    BEGIN
        IF pg_catalog.octet_length(issuer) NOT BETWEEN 1 AND 1024
            OR pg_catalog.octet_length(subject) NOT BETWEEN 1 AND 255 THEN
            RAISE EXCEPTION 'invalid login identity' USING ERRCODE = '22023';
        END IF;

        INSERT INTO app.app_user (idp_issuer, idp_subject)
        VALUES (issuer, subject)
        ON CONFLICT (idp_issuer, idp_subject)
            DO UPDATE SET last_login_at = GREATEST(app.app_user.last_login_at,
                                                   pg_catalog.statement_timestamp())
        RETURNING id INTO login_user_id;

        INSERT INTO app.team (name, kind, personal_owner_id)
        VALUES ('Personal', 'personal', login_user_id)
        ON CONFLICT (personal_owner_id) DO NOTHING;

        INSERT INTO app.team_member (team_id, user_id, role)
        SELECT team.id, login_user_id, 'owner'
          FROM app.team AS team
         WHERE team.personal_owner_id OPERATOR(pg_catalog.=) login_user_id
        ON CONFLICT (team_id, user_id) DO NOTHING;

        RETURN login_user_id;
    END
    $$;
REVOKE EXECUTE ON FUNCTION app.upsert_login(text, text) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION app.upsert_login(text, text) TO sw_web;

-- Delete via the owner row. User removal, logout and expiry all cascade into
-- the stored payload even when no web process is running.
CREATE TABLE sessions.session_owner (
    session_id bytea PRIMARY KEY CHECK (pg_catalog.octet_length(session_id) = 32),
    user_id uuid NOT NULL REFERENCES app.app_user (id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT pg_catalog.statement_timestamp()
);
CREATE INDEX session_owner_user ON sessions.session_owner (user_id);

CREATE TABLE sessions.session (
    id bytea PRIMARY KEY REFERENCES sessions.session_owner (session_id) ON DELETE CASCADE,
    data jsonb NOT NULL CHECK (pg_catalog.jsonb_typeof(data) = 'object'),
    expiry_date timestamptz NOT NULL
);
CREATE INDEX session_expiry_date ON sessions.session (expiry_date);

GRANT SELECT, DELETE ON sessions.session_owner TO sw_web;
GRANT INSERT (session_id, user_id) ON sessions.session_owner TO sw_web;
GRANT SELECT, INSERT ON sessions.session TO sw_web;
GRANT UPDATE (data, expiry_date) ON sessions.session TO sw_web;

CREATE FUNCTION app.end_my_sessions() RETURNS void
    LANGUAGE sql SECURITY DEFINER
    SET search_path = pg_catalog, app, pg_temp
    AS $$
        DELETE FROM sessions.session_owner AS owner
         WHERE owner.user_id OPERATOR(pg_catalog.=)
               NULLIF(pg_catalog.current_setting('app.user_id', true), '')::pg_catalog.uuid
    $$;
REVOKE EXECUTE ON FUNCTION app.end_my_sessions() FROM PUBLIC;
GRANT EXECUTE ON FUNCTION app.end_my_sessions() TO sw_web;
