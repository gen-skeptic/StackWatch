INSERT INTO app.app_user (id, idp_issuer, idp_subject)
VALUES ('00000000-0000-0000-0000-000000000001', 'https://id.test', 'user-a'),
       ('00000000-0000-0000-0000-000000000002', 'https://id.test', 'user-b');

INSERT INTO app.team (id, name, kind, personal_owner_id)
VALUES ('00000000-0000-0000-0000-00000000000a', 'Personal', 'personal', '00000000-0000-0000-0000-000000000001'),
       ('00000000-0000-0000-0000-000000000014', 'Shared', 'shared', NULL);

INSERT INTO app.team_member (team_id, user_id, role)
VALUES ('00000000-0000-0000-0000-00000000000a', '00000000-0000-0000-0000-000000000001', 'owner'),
       ('00000000-0000-0000-0000-000000000014', '00000000-0000-0000-0000-000000000002', 'owner');

-- Identical names are allowed across teams.
INSERT INTO app.stack (id, team_id, name)
VALUES ('00000000-0000-0000-0000-000000000064', '00000000-0000-0000-0000-00000000000a', 'Tools'),
       ('00000000-0000-0000-0000-0000000000c8', '00000000-0000-0000-0000-000000000014', 'Tools');
