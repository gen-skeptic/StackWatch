CREATE TABLE ops.job_run (
    id uuid PRIMARY KEY DEFAULT pg_catalog.gen_random_uuid(),
    job text NOT NULL,
    started_at timestamptz NOT NULL DEFAULT pg_catalog.now(),
    finished_at timestamptz NOT NULL DEFAULT pg_catalog.clock_timestamp(),
    outcome text NOT NULL CHECK (outcome IN ('complete', 'dry-run', 'aborted')),
    details jsonb NOT NULL
);

CREATE INDEX job_run_latest ON ops.job_run (job, finished_at DESC);
ALTER TABLE ops.job_run ENABLE ROW LEVEL SECURITY;
ALTER TABLE ops.job_run FORCE ROW LEVEL SECURITY;

GRANT SELECT (job, outcome, finished_at) ON ops.job_run TO sw_worker;
CREATE POLICY worker_job_outcome ON ops.job_run FOR SELECT TO sw_worker
    USING (job = 'orphan-check');

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_catalog.pg_roles WHERE rolname = 'sw_orphan') THEN
        GRANT USAGE ON SCHEMA ops TO sw_orphan;
        GRANT SELECT, INSERT (job, started_at, outcome, details) ON ops.job_run TO sw_orphan;
        CREATE POLICY orphan_own_runs ON ops.job_run TO sw_orphan
            USING (job = 'orphan-check');
    END IF;
END
$$;
