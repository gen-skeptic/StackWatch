DROP TABLE ops.job_run;
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_catalog.pg_roles WHERE rolname = 'sw_orphan') THEN
        REVOKE USAGE ON SCHEMA ops FROM sw_orphan;
    END IF;
END
$$;
