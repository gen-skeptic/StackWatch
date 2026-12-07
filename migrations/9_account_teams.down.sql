ALTER TABLE sessions.oidc_login_attempt DROP COLUMN step_up_user;
DROP VIEW app.v_identity_subjects;
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_catalog.pg_roles WHERE rolname = 'sw_orphan') THEN
        REVOKE USAGE ON SCHEMA app FROM sw_orphan;
    END IF;
END
$$;
DROP FUNCTION app.retire_import_items(uuid, uuid[]);
GRANT UPDATE (removed_at) ON app.stack_item TO sw_web;
DROP POLICY stack_item_active ON app.stack_item;
DROP POLICY stack_item_edit ON app.stack_item;
DROP POLICY stack_item_visible ON app.stack_item;
CREATE POLICY stack_item_personal ON app.stack_item TO sw_web
    USING (stack_id IN (
        SELECT stack.id FROM app.stack AS stack JOIN app.team AS team ON team.id = stack.team_id
         WHERE team.kind = 'personal'
           AND team.personal_owner_id = NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid
    ));
DROP POLICY stack_create ON app.stack;
CREATE POLICY stack_create ON app.stack FOR INSERT TO sw_web
    WITH CHECK (team_id IN (SELECT app.my_team_ids()));
DROP FUNCTION app.can_edit_stack(uuid);
DROP FUNCTION app.can_edit_team(uuid);
DROP FUNCTION app.create_shared_team(text);
DROP FUNCTION app.create_invite(uuid, text, bytea);
DROP FUNCTION app.accept_invite(bytea);
DROP FUNCTION app.revoke_team_invites(uuid);
DROP FUNCTION app.set_team_role(uuid, uuid, text);
DROP FUNCTION app.delete_shared_team(uuid);
DROP FUNCTION app.move_stack(uuid, uuid);
DROP FUNCTION app.request_alert_email(text, bytea);
DROP FUNCTION app.verify_email(bytea);
DROP FUNCTION app.delete_account(text);
DROP FUNCTION ops.purge_anonymized_audit();
DROP TABLE app.audit_event, app.alert_preference, app.email_address, app.invite;
