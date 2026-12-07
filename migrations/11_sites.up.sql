CREATE TABLE app.site (
    id uuid PRIMARY KEY DEFAULT pg_catalog.gen_random_uuid(),
    stack_id uuid NOT NULL REFERENCES app.stack(id) ON DELETE CASCADE,
    hostname text NOT NULL CHECK (pg_catalog.octet_length(hostname) BETWEEN 4 AND 253),
    verify_token uuid NOT NULL DEFAULT pg_catalog.gen_random_uuid(),
    verified_at timestamptz,
    last_verified_check_at timestamptz,
    next_scan_at timestamptz,
    state text NOT NULL DEFAULT 'pending'
        CHECK (state IN ('pending', 'queued', 'checking', 'ready', 'lapsed', 'failed')),
    UNIQUE (stack_id, hostname)
);
CREATE INDEX site_scan_due ON app.site(next_scan_at) WHERE next_scan_at IS NOT NULL;

CREATE TABLE app.site_scan (
    id uuid PRIMARY KEY DEFAULT pg_catalog.gen_random_uuid(),
    site_id uuid NOT NULL REFERENCES app.site(id) ON DELETE CASCADE,
    scanned_at timestamptz NOT NULL DEFAULT pg_catalog.now(),
    algorithm_version smallint NOT NULL,
    grade text NOT NULL CHECK (grade IN ('A+', 'A', 'A-', 'B+', 'B', 'B-', 'C+', 'C', 'C-', 'D+', 'D', 'D-', 'E+', 'E', 'E-', 'F')),
    score integer NOT NULL CHECK (score BETWEEN 0 AND 200),
    tests_passed integer NOT NULL CHECK (tests_passed BETWEEN 0 AND 100),
    tests_failed integer NOT NULL CHECK (tests_failed BETWEEN 0 AND 100),
    details_url text NOT NULL
);
CREATE INDEX site_scan_latest ON app.site_scan (site_id, scanned_at DESC);

CREATE TABLE ops.site_scan_limit (
    hostname text PRIMARY KEY,
    reserved_at timestamptz NOT NULL
);

ALTER TABLE app.site ENABLE ROW LEVEL SECURITY;
ALTER TABLE app.site FORCE ROW LEVEL SECURITY;
ALTER TABLE app.site_scan ENABLE ROW LEVEL SECURITY;
ALTER TABLE app.site_scan FORCE ROW LEVEL SECURITY;

CREATE POLICY site_web_read ON app.site FOR SELECT TO sw_web
    USING (stack_id IN (SELECT id FROM app.stack));
CREATE POLICY site_web_create ON app.site FOR INSERT TO sw_web
    WITH CHECK (stack_id IN (
        SELECT stack.id FROM app.stack AS stack
        JOIN app.team_member AS member ON member.team_id = stack.team_id
        JOIN app.email_address AS email ON email.user_id = member.user_id
        WHERE member.user_id = NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid
          AND member.role IN ('owner', 'editor') AND email.verified_at IS NOT NULL
    ));
CREATE POLICY site_web_request ON app.site FOR UPDATE TO sw_web
    USING (stack_id IN (
        SELECT stack.id FROM app.stack AS stack
        JOIN app.team_member AS member ON member.team_id = stack.team_id
        JOIN app.email_address AS email ON email.user_id = member.user_id
        WHERE member.user_id = NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid
          AND member.role IN ('owner', 'editor') AND email.verified_at IS NOT NULL
    )) WITH CHECK (state = 'queued');
CREATE POLICY site_web_scans ON app.site_scan FOR SELECT TO sw_web
    USING (site_id IN (SELECT id FROM app.site));
CREATE POLICY site_worker ON app.site TO sw_worker USING (true) WITH CHECK (true);
CREATE POLICY site_scan_worker ON app.site_scan TO sw_worker USING (true) WITH CHECK (true);
GRANT SELECT ON app.site, app.site_scan TO sw_web;
GRANT INSERT (stack_id, hostname), UPDATE (state, next_scan_at) ON app.site TO sw_web;
GRANT SELECT, UPDATE (verified_at, last_verified_check_at, state, next_scan_at) ON app.site TO sw_worker;
GRANT SELECT, INSERT ON app.site_scan TO sw_worker;
GRANT SELECT, INSERT, UPDATE, DELETE ON ops.site_scan_limit TO sw_worker;
