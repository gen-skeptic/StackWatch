-- Empty-database rehearsal only. Application rollback retains the schema.
DROP TABLE app.stack, app.team_member, app.team, app.app_user;
DROP FUNCTION app.my_team_ids();
