CREATE TABLE app.app_user (
    id uuid PRIMARY KEY DEFAULT pg_catalog.gen_random_uuid(),
    idp_issuer text NOT NULL,
    idp_subject text NOT NULL,
    display_name text,
    created_at timestamptz NOT NULL DEFAULT pg_catalog.now(),
    last_login_at timestamptz NOT NULL DEFAULT pg_catalog.now(),
    UNIQUE (idp_issuer, idp_subject)
);

CREATE TABLE app.team (
    id uuid PRIMARY KEY DEFAULT pg_catalog.gen_random_uuid(),
    name text NOT NULL,
    kind text NOT NULL CHECK (kind IN ('personal', 'shared')),
    personal_owner_id uuid UNIQUE REFERENCES app.app_user (id) ON DELETE CASCADE,
    CHECK ((kind = 'personal') = (personal_owner_id IS NOT NULL))
);

CREATE TABLE app.team_member (
    team_id uuid NOT NULL REFERENCES app.team (id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES app.app_user (id) ON DELETE CASCADE,
    role text NOT NULL CHECK (role IN ('owner', 'editor', 'viewer')),
    PRIMARY KEY (team_id, user_id)
);
CREATE INDEX team_member_user_team ON app.team_member (user_id, team_id);

CREATE TABLE app.stack (
    id uuid PRIMARY KEY DEFAULT pg_catalog.gen_random_uuid(),
    team_id uuid NOT NULL REFERENCES app.team (id) ON DELETE CASCADE,
    name text NOT NULL CHECK (pg_catalog.char_length(name) BETWEEN 1 AND 80),
    UNIQUE (team_id, name)
);

ALTER TABLE app.app_user ENABLE ROW LEVEL SECURITY;
ALTER TABLE app.app_user FORCE ROW LEVEL SECURITY;
ALTER TABLE app.team ENABLE ROW LEVEL SECURITY;
ALTER TABLE app.team FORCE ROW LEVEL SECURITY;
ALTER TABLE app.team_member ENABLE ROW LEVEL SECURITY;
ALTER TABLE app.team_member FORCE ROW LEVEL SECURITY;
ALTER TABLE app.stack ENABLE ROW LEVEL SECURITY;
ALTER TABLE app.stack FORCE ROW LEVEL SECURITY;

-- The migrator-owned helper reads membership without re-entering its policy.
-- It takes no user argument. The caller's transaction supplies the identity.
CREATE FUNCTION app.my_team_ids() RETURNS SETOF uuid
    LANGUAGE sql STABLE SECURITY DEFINER
    SET search_path = pg_catalog, app, pg_temp
    AS $$
        SELECT member.team_id
          FROM app.team_member AS member
         WHERE member.user_id OPERATOR(pg_catalog.=)
               NULLIF(pg_catalog.current_setting('app.user_id', true), '')::pg_catalog.uuid
    $$;
REVOKE EXECUTE ON FUNCTION app.my_team_ids() FROM PUBLIC;
GRANT EXECUTE ON FUNCTION app.my_team_ids() TO sw_web;

CREATE POLICY app_user_self ON app.app_user FOR SELECT TO sw_web
    USING (id = NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid);
CREATE POLICY team_read ON app.team FOR SELECT TO sw_web
    USING (id IN (SELECT app.my_team_ids()));
CREATE POLICY team_member_read ON app.team_member FOR SELECT TO sw_web
    USING (team_id IN (SELECT app.my_team_ids()));
CREATE POLICY stack_read ON app.stack FOR SELECT TO sw_web
    USING (team_id IN (SELECT app.my_team_ids()));
CREATE POLICY stack_create ON app.stack FOR INSERT TO sw_web
    WITH CHECK (team_id IN (SELECT app.my_team_ids()));

-- User, team and membership bootstrap uses the later named functions.
GRANT SELECT ON app.app_user, app.team, app.team_member, app.stack TO sw_web;
GRANT INSERT (team_id, name) ON app.stack TO sw_web;
