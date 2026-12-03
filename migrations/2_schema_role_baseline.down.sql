-- For an empty rehearsal database only. Application rollback retains the expanded schema.
DROP SCHEMA app, catalog, ops, sessions, agents RESTRICT;

REVOKE SELECT (version, success) ON TABLE public._sqlx_migrations FROM sw_web, sw_worker, sw_agents;
REVOKE USAGE ON SCHEMA public FROM sw_web, sw_worker, sw_agents;
GRANT USAGE ON SCHEMA public TO PUBLIC;

ALTER DEFAULT PRIVILEGES FOR ROLE sw_migrator GRANT EXECUTE ON FUNCTIONS TO PUBLIC;

DO $$
BEGIN
    EXECUTE format('GRANT TEMPORARY ON DATABASE %I TO PUBLIC', current_database());
END
$$;
