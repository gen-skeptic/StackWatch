-- CNPG provisions login roles and the dedicated database before the migrate Job.
CREATE SCHEMA app AUTHORIZATION sw_migrator;
CREATE SCHEMA catalog AUTHORIZATION sw_migrator;
CREATE SCHEMA ops AUTHORIZATION sw_migrator;
CREATE SCHEMA sessions AUTHORIZATION sw_migrator;
CREATE SCHEMA agents AUTHORIZATION sw_migrator;

-- Object grants and RLS policies belong with the migrations that create them.
GRANT USAGE ON SCHEMA app, catalog, ops TO sw_web, sw_worker;
GRANT USAGE ON SCHEMA sessions TO sw_web;
GRANT USAGE ON SCHEMA agents TO sw_agents;

DO $$
BEGIN
    EXECUTE format('REVOKE TEMPORARY ON DATABASE %I FROM PUBLIC', current_database());
END
$$;

-- PostgreSQL's default PUBLIC function EXECUTE must be revoked globally.
ALTER DEFAULT PRIVILEGES FOR ROLE sw_migrator REVOKE EXECUTE ON FUNCTIONS FROM PUBLIC;

-- SQLx has already created its ledger. Readiness needs just these two columns.
REVOKE USAGE ON SCHEMA public FROM PUBLIC;
GRANT USAGE ON SCHEMA public TO sw_web, sw_worker, sw_agents;
GRANT SELECT (version, success) ON TABLE public._sqlx_migrations TO sw_web, sw_worker, sw_agents;
