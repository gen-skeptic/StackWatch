-- Personal and shared teams use the same tenant boundary, with one owner or
-- more on every shared team. Only the functions below change membership.
CREATE TABLE app.invite (
    id uuid PRIMARY KEY DEFAULT pg_catalog.gen_random_uuid(),
    team_id uuid NOT NULL REFERENCES app.team (id) ON DELETE CASCADE,
    role text NOT NULL CHECK (role IN ('editor', 'viewer')),
    token_hash bytea UNIQUE NOT NULL CHECK (pg_catalog.octet_length(token_hash) = 32),
    expires_at timestamptz NOT NULL,
    created_by uuid REFERENCES app.app_user (id) ON DELETE SET NULL,
    accepted_by uuid REFERENCES app.app_user (id) ON DELETE SET NULL,
    accepted_at timestamptz,
    revoked_at timestamptz
);
CREATE INDEX invite_team ON app.invite (team_id, expires_at);

CREATE TABLE app.email_address (
    id uuid PRIMARY KEY DEFAULT pg_catalog.gen_random_uuid(),
    user_id uuid UNIQUE NOT NULL REFERENCES app.app_user (id) ON DELETE CASCADE,
    address text NOT NULL CHECK (pg_catalog.octet_length(address) BETWEEN 3 AND 254),
    verified_at timestamptz,
    token_hash bytea CHECK (pg_catalog.octet_length(token_hash) = 32),
    token_expires_at timestamptz,
    last_requested_at timestamptz NOT NULL DEFAULT pg_catalog.now(),
    CHECK ((token_hash IS NULL) = (token_expires_at IS NULL))
);

CREATE TABLE app.alert_preference (
    user_id uuid PRIMARY KEY REFERENCES app.app_user (id) ON DELETE CASCADE,
    kinds text[] NOT NULL DEFAULT ARRAY['malware', 'kev', 'vuln', 'eol']
        CHECK (kinds <@ ARRAY['malware', 'kev', 'vuln', 'eol'] AND pg_catalog.array_position(kinds, NULL) IS NULL),
    eol_lead_days integer NOT NULL DEFAULT 90 CHECK (eol_lead_days BETWEEN 0 AND 365),
    delivery text NOT NULL DEFAULT 'immediate' CHECK (delivery IN ('immediate', 'digest'))
);

ALTER TABLE sessions.oidc_login_attempt
    ADD COLUMN step_up_user uuid REFERENCES app.app_user (id) ON DELETE CASCADE;

CREATE TABLE app.audit_event (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    at timestamptz NOT NULL DEFAULT pg_catalog.now(),
    actor text,
    team_id uuid,
    action text NOT NULL,
    target text,
    details jsonb NOT NULL DEFAULT '{}'::jsonb,
    purge_after timestamptz
);
CREATE INDEX audit_event_purge ON app.audit_event (purge_after) WHERE purge_after IS NOT NULL;

ALTER TABLE app.invite ENABLE ROW LEVEL SECURITY;
ALTER TABLE app.invite FORCE ROW LEVEL SECURITY;
ALTER TABLE app.email_address ENABLE ROW LEVEL SECURITY;
ALTER TABLE app.email_address FORCE ROW LEVEL SECURITY;
ALTER TABLE app.alert_preference ENABLE ROW LEVEL SECURITY;
ALTER TABLE app.alert_preference FORCE ROW LEVEL SECURITY;
ALTER TABLE app.audit_event ENABLE ROW LEVEL SECURITY;
ALTER TABLE app.audit_event FORCE ROW LEVEL SECURITY;

CREATE POLICY email_owner ON app.email_address FOR SELECT TO sw_web
    USING (user_id = NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid);
CREATE POLICY alert_preference_owner ON app.alert_preference TO sw_web
    USING (user_id = NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid);

GRANT SELECT (user_id, address, verified_at) ON app.email_address TO sw_web;
GRANT SELECT, INSERT (user_id, kinds, eol_lead_days, delivery),
    UPDATE (kinds, eol_lead_days, delivery) ON app.alert_preference TO sw_web;

CREATE FUNCTION app.can_edit_team(team_to_check uuid) RETURNS boolean
    LANGUAGE sql STABLE SECURITY DEFINER
    SET search_path = pg_catalog, app, pg_temp
    AS $$
        SELECT EXISTS (
            SELECT 1 FROM app.team_member AS member
             WHERE member.team_id = team_to_check
               AND member.user_id = NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid
               AND member.role IN ('owner', 'editor')
        )
    $$;

CREATE FUNCTION app.can_edit_stack(stack_to_check uuid) RETURNS boolean
    LANGUAGE sql STABLE SECURITY DEFINER
    SET search_path = pg_catalog, app, pg_temp
    AS $$
        SELECT EXISTS (
            SELECT 1 FROM app.stack AS stack
             WHERE stack.id = stack_to_check AND app.can_edit_team(stack.team_id)
        )
    $$;

DROP POLICY stack_create ON app.stack;
CREATE POLICY stack_create ON app.stack FOR INSERT TO sw_web
    WITH CHECK (app.can_edit_team(team_id));

DROP POLICY stack_item_personal ON app.stack_item;
CREATE POLICY stack_item_visible ON app.stack_item FOR SELECT TO sw_web
    USING (stack_id IN (SELECT stack.id FROM app.stack AS stack));

CREATE POLICY stack_item_edit ON app.stack_item TO sw_web
    USING (app.can_edit_stack(stack_id))
    WITH CHECK (app.can_edit_stack(stack_id));

-- Keep retired inventory hidden even for Web binaries that predate imports.
CREATE POLICY stack_item_active ON app.stack_item AS RESTRICTIVE FOR SELECT TO sw_web
    USING (removed_at IS NULL);

REVOKE UPDATE (removed_at) ON app.stack_item FROM sw_web;
CREATE FUNCTION app.retire_import_items(target_stack uuid, item_ids uuid[]) RETURNS void
    LANGUAGE sql SECURITY DEFINER
    SET search_path = pg_catalog, app, pg_temp
    AS $$
        UPDATE app.stack_item AS item SET removed_at = pg_catalog.now()
         WHERE app.can_edit_stack(target_stack) AND item.stack_id = target_stack
           AND item.id = ANY (item_ids) AND item.removed_at IS NULL AND item.source_key <> 'manual'
           AND NOT EXISTS (SELECT 1 FROM app.stack_item_source AS link WHERE link.item_id = item.id);
    $$;
REVOKE EXECUTE ON FUNCTION app.retire_import_items(uuid, uuid[]) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION app.retire_import_items(uuid, uuid[]) TO sw_web;

CREATE FUNCTION app.create_shared_team(team_name text) RETURNS uuid
    LANGUAGE plpgsql SECURITY DEFINER
    SET search_path = pg_catalog, app, pg_temp
    AS $$
    DECLARE
        actor_id uuid := NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid;
        result uuid;
    BEGIN
        IF actor_id IS NULL OR pg_catalog.char_length(team_name) NOT BETWEEN 1 AND 80 THEN
            RETURN NULL;
        END IF;
        PERFORM 1 FROM app.app_user WHERE id = actor_id FOR UPDATE;
        IF NOT FOUND OR
           (SELECT count(*) FROM app.team_member AS m JOIN app.team AS t ON t.id = m.team_id
              WHERE m.user_id = actor_id AND t.kind = 'shared') >= 20
        THEN
            RETURN NULL;
        END IF;
        INSERT INTO app.team (kind, name) VALUES ('shared', team_name) RETURNING id INTO result;
        INSERT INTO app.team_member (team_id, user_id, role) VALUES (result, actor_id, 'owner');
        INSERT INTO app.audit_event (actor, team_id, action)
            VALUES (actor_id::text, result, 'team_created');
        RETURN result;
    END
    $$;

-- The caller does not need any read privilege on the token digests. Locking
-- the team serializes invitation creation, acceptance, and owner changes.
CREATE FUNCTION app.create_invite(team_to_change uuid, invite_role text, digest bytea) RETURNS boolean
    LANGUAGE plpgsql SECURITY DEFINER
    SET search_path = pg_catalog, app, pg_temp
    AS $$
    DECLARE actor_id uuid := NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid;
    BEGIN
        PERFORM 1 FROM app.team WHERE id = team_to_change AND kind = 'shared' FOR UPDATE;
        IF NOT FOUND OR invite_role NOT IN ('editor', 'viewer') OR
           NOT EXISTS (SELECT 1 FROM app.team_member WHERE team_id = team_to_change
                       AND user_id = actor_id AND role = 'owner')
        THEN
            RETURN false;
        END IF;
        IF (SELECT count(*) FROM app.invite WHERE team_id = team_to_change
            AND expires_at > pg_catalog.now() AND accepted_at IS NULL AND revoked_at IS NULL) >= 20
        THEN
            RETURN false;
        END IF;
        INSERT INTO app.invite (team_id, role, token_hash, expires_at, created_by)
            VALUES (team_to_change, invite_role, digest, pg_catalog.now() + interval '7 days', actor_id);
        INSERT INTO app.audit_event (actor, team_id, action)
            VALUES (actor_id::text, team_to_change, 'invite_created');
        RETURN true;
    END
    $$;

CREATE FUNCTION app.accept_invite(digest bytea) RETURNS uuid
    LANGUAGE plpgsql SECURITY DEFINER
    SET search_path = pg_catalog, app, pg_temp
    AS $$
    DECLARE
        actor_id uuid := NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid;
        invited_team uuid;
        invite_role text;
    BEGIN
        IF actor_id IS NULL THEN RETURN NULL; END IF;
        SELECT team_id INTO invited_team FROM app.invite WHERE token_hash = digest;
        IF invited_team IS NULL THEN RETURN NULL; END IF;
        PERFORM 1 FROM app.team WHERE id = invited_team AND kind = 'shared' FOR UPDATE;
        IF NOT FOUND OR
           EXISTS (SELECT 1 FROM app.team_member WHERE team_id = invited_team AND user_id = actor_id)
           OR (SELECT count(*) FROM app.team_member WHERE team_id = invited_team) >= 100
        THEN
            RETURN NULL;
        END IF;
        UPDATE app.invite
           SET accepted_by = actor_id, accepted_at = pg_catalog.now()
         WHERE token_hash = digest AND team_id = invited_team AND expires_at > pg_catalog.now()
           AND accepted_at IS NULL AND revoked_at IS NULL
         RETURNING role INTO invite_role;
        IF NOT FOUND THEN RETURN NULL; END IF;
        INSERT INTO app.team_member (team_id, user_id, role) VALUES (invited_team, actor_id, invite_role);
        INSERT INTO app.audit_event (actor, team_id, action, target)
            VALUES (actor_id::text, invited_team, 'invite_accepted', actor_id::text);
        RETURN invited_team;
    END
    $$;

CREATE FUNCTION app.revoke_team_invites(team_to_change uuid) RETURNS boolean
    LANGUAGE plpgsql SECURITY DEFINER
    SET search_path = pg_catalog, app, pg_temp
    AS $$
    DECLARE actor_id uuid := NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid;
    BEGIN
        PERFORM 1 FROM app.team WHERE id = team_to_change AND kind = 'shared' FOR UPDATE;
        IF NOT FOUND OR
           NOT EXISTS (SELECT 1 FROM app.team_member WHERE team_id = team_to_change
                       AND user_id = actor_id AND role = 'owner')
        THEN
            RETURN false;
        END IF;
        UPDATE app.invite SET revoked_at = pg_catalog.now()
           WHERE team_id = team_to_change AND accepted_at IS NULL AND revoked_at IS NULL;
        INSERT INTO app.audit_event (actor, team_id, action)
            VALUES (actor_id::text, team_to_change, 'invites_revoked');
        RETURN true;
    END
    $$;

-- An owner may change/remove another member, and any shared member may
-- leave. Refuse an operation that would strand a shared team without an owner.
CREATE FUNCTION app.set_team_role(team_to_change uuid, member_to_change uuid, new_role text) RETURNS boolean
    LANGUAGE plpgsql SECURITY DEFINER
    SET search_path = pg_catalog, app, pg_temp
    AS $$
    DECLARE
        actor_id uuid := NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid;
        old_role text;
    BEGIN
        PERFORM 1 FROM app.team WHERE id = team_to_change AND kind = 'shared' FOR UPDATE;
        IF NOT FOUND OR (new_role IS NOT NULL AND new_role NOT IN ('owner', 'editor', 'viewer'))
           OR (NOT (member_to_change = actor_id AND new_role IS NULL) AND
               NOT EXISTS (SELECT 1 FROM app.team_member WHERE team_id = team_to_change
                           AND user_id = actor_id AND role = 'owner'))
        THEN
            RETURN false;
        END IF;
        IF actor_id IS NULL THEN RETURN false; END IF;
        SELECT role INTO old_role FROM app.team_member
           WHERE team_id = team_to_change AND user_id = member_to_change;
        IF NOT FOUND OR (old_role = 'owner' AND new_role IS DISTINCT FROM 'owner' AND
            (SELECT count(*) FROM app.team_member WHERE team_id = team_to_change AND role = 'owner') = 1)
        THEN
            RETURN false;
        END IF;
        IF new_role IS NULL THEN
            DELETE FROM app.team_member WHERE team_id = team_to_change AND user_id = member_to_change;
        ELSE
            UPDATE app.team_member SET role = new_role
                WHERE team_id = team_to_change AND user_id = member_to_change;
        END IF;
        INSERT INTO app.audit_event (actor, team_id, action, target, details)
            VALUES (actor_id::text, team_to_change, 'team_role_changed', member_to_change::text,
                    pg_catalog.jsonb_build_object('previous', old_role, 'role', new_role));
        RETURN true;
    END
    $$;

CREATE FUNCTION app.delete_shared_team(team_to_delete uuid) RETURNS boolean
    LANGUAGE plpgsql SECURITY DEFINER
    SET search_path = pg_catalog, app, pg_temp
    AS $$
    DECLARE actor_id uuid := NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid;
    BEGIN
        PERFORM 1 FROM app.team WHERE id = team_to_delete AND kind = 'shared' FOR UPDATE;
        IF NOT FOUND OR
           NOT EXISTS (SELECT 1 FROM app.team_member WHERE team_id = team_to_delete
                       AND user_id = actor_id AND role = 'owner')
        THEN
            RETURN false;
        END IF;
        DELETE FROM app.team WHERE id = team_to_delete;
        INSERT INTO app.audit_event (actor, team_id, action)
            VALUES (actor_id::text, team_to_delete, 'team_deleted');
        RETURN true;
    END
    $$;

CREATE FUNCTION app.move_stack(stack_to_move uuid, destination uuid) RETURNS boolean
    LANGUAGE plpgsql SECURITY DEFINER
    SET search_path = pg_catalog, app, pg_temp
    AS $$
    DECLARE
        actor_id uuid := NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid;
        source uuid;
        personal boolean;
        verified boolean;
        stack_cap integer;
    BEGIN
        SELECT team_id INTO source FROM app.stack WHERE id = stack_to_move;
        IF source IS NULL OR source = destination OR actor_id IS NULL THEN RETURN false; END IF;
        -- Match workspace quota lock, then lock both team rows in UUID order.
        PERFORM pg_catalog.pg_advisory_xact_lock(
            pg_catalog.hashtextextended('stackwatch:personal-team:' || id::text, 0))
            FROM app.team WHERE id IN (source, destination) ORDER BY id;
        PERFORM 1 FROM app.team WHERE id IN (source, destination) ORDER BY id FOR UPDATE;
        IF NOT EXISTS (SELECT 1 FROM app.team_member WHERE team_id = source
                       AND user_id = actor_id AND role = 'owner')
           OR NOT EXISTS (SELECT 1 FROM app.team_member WHERE team_id = destination
                          AND user_id = actor_id AND role = 'owner')
        THEN
            RETURN false;
        END IF;
        SELECT kind = 'personal' INTO personal FROM app.team WHERE id = destination;
        SELECT EXISTS (SELECT 1 FROM app.email_address WHERE user_id = actor_id AND verified_at IS NOT NULL)
          INTO verified;
        IF NOT personal AND NOT verified THEN RETURN false; END IF;
        stack_cap := CASE WHEN personal AND NOT verified THEN 1 ELSE 20 END;
        IF (SELECT count(*) FROM app.stack WHERE team_id = destination) >= stack_cap OR
           (personal AND NOT verified AND
            (SELECT count(*) FROM app.stack_item AS item JOIN app.stack AS stack ON stack.id = item.stack_id
              WHERE item.removed_at IS NULL AND (stack.team_id = destination OR item.stack_id = stack_to_move)) > 50)
        THEN
            RETURN false;
        END IF;
        BEGIN
            UPDATE app.stack SET team_id = destination WHERE id = stack_to_move AND team_id = source;
            IF NOT FOUND THEN RETURN false; END IF;
        EXCEPTION WHEN unique_violation THEN
            RETURN false;
        END;
        INSERT INTO app.audit_event (actor, team_id, action, target, details)
            VALUES (actor_id::text, destination, 'stack_moved', stack_to_move::text,
                    pg_catalog.jsonb_build_object('source_team', source));
        RETURN true;
    END
    $$;

CREATE FUNCTION app.request_alert_email(new_address text, digest bytea) RETURNS boolean
    LANGUAGE plpgsql SECURITY DEFINER
    SET search_path = pg_catalog, app, pg_temp
    AS $$
    DECLARE actor_id uuid := NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid;
    BEGIN
        IF actor_id IS NULL THEN RETURN false; END IF;
        INSERT INTO app.email_address (user_id, address, token_hash, token_expires_at)
            VALUES (actor_id, new_address, digest, pg_catalog.now() + interval '24 hours')
        ON CONFLICT (user_id) DO UPDATE
            SET address = EXCLUDED.address, token_hash = EXCLUDED.token_hash,
                token_expires_at = EXCLUDED.token_expires_at, verified_at = NULL,
                last_requested_at = pg_catalog.now()
          WHERE app.email_address.last_requested_at < pg_catalog.now() - interval '10 minutes'
            AND (app.email_address.verified_at IS NULL OR app.email_address.address <> EXCLUDED.address);
        RETURN FOUND;
    END
    $$;

CREATE FUNCTION app.verify_email(digest bytea) RETURNS boolean
    LANGUAGE plpgsql SECURITY DEFINER
    SET search_path = pg_catalog, app, pg_temp
    AS $$
    BEGIN
        UPDATE app.email_address SET verified_at = pg_catalog.now(), token_hash = NULL, token_expires_at = NULL
         WHERE user_id = NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid
           AND token_hash = digest AND token_expires_at > pg_catalog.now();
        RETURN FOUND;
    END
    $$;

CREATE FUNCTION app.delete_account(actor_hash text) RETURNS boolean
    LANGUAGE plpgsql SECURITY DEFINER
    SET search_path = pg_catalog, app, pg_temp
    AS $$
    DECLARE actor_id uuid := NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid;
    BEGIN
        IF actor_id IS NULL OR actor_hash IS NULL OR actor_hash !~ '^[0-9a-f]{64}$' THEN
            RETURN false;
        END IF;
        PERFORM 1 FROM app.team AS t JOIN app.team_member AS m ON m.team_id = t.id
            WHERE m.user_id = actor_id AND t.kind = 'shared'
            ORDER BY t.id FOR UPDATE OF t;
        IF EXISTS (SELECT 1 FROM app.team_member AS owner JOIN app.team AS team ON team.id = owner.team_id
                    JOIN app.team_member AS other ON other.team_id = team.id
                   WHERE owner.user_id = actor_id AND owner.role = 'owner' AND team.kind = 'shared'
                     AND other.user_id <> actor_id)
        THEN
            RETURN false;
        END IF;
        INSERT INTO app.audit_event (actor, action, purge_after)
            VALUES (actor_hash, 'account_deleted', pg_catalog.now() + interval '13 months');
        UPDATE app.audit_event
           SET actor = pg_catalog.replace(actor, actor_id::text, actor_hash),
               target = pg_catalog.replace(target, actor_id::text, actor_hash),
               details = pg_catalog.replace(details::text, actor_id::text, actor_hash)::jsonb,
               purge_after = LEAST(purge_after, pg_catalog.now() + interval '13 months')
         WHERE actor LIKE '%' || actor_id::text || '%' OR target LIKE '%' || actor_id::text || '%'
            OR details::text LIKE '%' || actor_id::text || '%';
        DELETE FROM app.team AS team USING app.team_member AS owner
         WHERE owner.team_id = team.id AND owner.user_id = actor_id AND owner.role = 'owner'
           AND team.kind = 'shared';
        DELETE FROM sessions.session_owner WHERE user_id = actor_id;
        DELETE FROM app.app_user WHERE id = actor_id;
        RETURN FOUND;
    END
    $$;

CREATE FUNCTION ops.purge_anonymized_audit() RETURNS void
    LANGUAGE sql SECURITY DEFINER
    SET search_path = pg_catalog, app, pg_temp
    AS $$
        DELETE FROM app.audit_event
         WHERE id IN (SELECT id FROM app.audit_event
             WHERE purge_after <= pg_catalog.now()
             ORDER BY purge_after LIMIT 1000)
    $$;
REVOKE EXECUTE ON FUNCTION ops.purge_anonymized_audit() FROM PUBLIC;
GRANT EXECUTE ON FUNCTION ops.purge_anonymized_audit() TO sw_worker;

-- This role is optional outside production. The view is the only app data
-- the dedicated orphan check can read.
CREATE VIEW app.v_identity_subjects AS
    SELECT idp_issuer, idp_subject, created_at FROM app.app_user;
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_catalog.pg_roles WHERE rolname = 'sw_orphan') THEN
        GRANT USAGE ON SCHEMA app TO sw_orphan;
        GRANT SELECT ON app.v_identity_subjects TO sw_orphan;
    END IF;
END
$$;

REVOKE EXECUTE ON FUNCTION app.can_edit_team(uuid), app.can_edit_stack(uuid),
    app.create_shared_team(text), app.create_invite(uuid, text, bytea), app.accept_invite(bytea),
    app.revoke_team_invites(uuid), app.set_team_role(uuid, uuid, text), app.delete_shared_team(uuid),
    app.move_stack(uuid, uuid), app.request_alert_email(text, bytea), app.verify_email(bytea),
    app.delete_account(text) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION app.can_edit_team(uuid), app.can_edit_stack(uuid),
    app.create_shared_team(text), app.create_invite(uuid, text, bytea), app.accept_invite(bytea),
    app.revoke_team_invites(uuid), app.set_team_role(uuid, uuid, text), app.delete_shared_team(uuid),
    app.move_stack(uuid, uuid), app.request_alert_email(text, bytea), app.verify_email(bytea),
    app.delete_account(text) TO sw_web;
