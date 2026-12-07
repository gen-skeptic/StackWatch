CREATE TABLE catalog.source_state (
    source text PRIMARY KEY,
    status text NOT NULL CHECK (status IN ('waiting', 'ready', 'unavailable')),
    last_success_at timestamptz,
    last_full_at timestamptz,
    watermark timestamptz,
    etag text,
    last_modified text,
    record_count integer NOT NULL DEFAULT 0 CHECK (record_count >= 0),
    last_error_at timestamptz,
    changed_at timestamptz NOT NULL DEFAULT pg_catalog.now()
);

INSERT INTO catalog.source_state (source, status)
VALUES ('osv-npm', 'waiting'), ('osv-pypi', 'waiting'), ('osv-go', 'waiting'),
       ('osv-crates', 'waiting'), ('kev', 'waiting'), ('eol', 'waiting');

CREATE TABLE catalog.package (
    ecosystem text NOT NULL,
    package_key text NOT NULL,
    name text NOT NULL,
    PRIMARY KEY (ecosystem, package_key)
);

CREATE TABLE catalog.product (
    id uuid PRIMARY KEY DEFAULT pg_catalog.gen_random_uuid(),
    key text NOT NULL UNIQUE,
    name text NOT NULL
);

CREATE TABLE catalog.product_identifier (
    product_id uuid NOT NULL REFERENCES catalog.product (id) ON DELETE CASCADE,
    scheme text NOT NULL,
    namespace text NOT NULL,
    value text NOT NULL,
    confidence text NOT NULL CHECK (confidence IN ('curated', 'declared')),
    PRIMARY KEY (product_id, scheme, namespace, value)
);
CREATE INDEX catalog_identifier_lookup
    ON catalog.product_identifier (scheme, namespace, value);

CREATE VIEW catalog.product_docker WITH (security_invoker = true) AS
    SELECT value AS repository, (pg_catalog.array_agg(DISTINCT product_id))[1] AS product_id
      FROM catalog.product_identifier
     WHERE scheme = 'purl' AND namespace = 'docker'
     GROUP BY value
    HAVING count(DISTINCT product_id) = 1;

CREATE TABLE catalog.source_run (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    source text NOT NULL REFERENCES catalog.source_state (source),
    kind text NOT NULL CHECK (kind IN ('bootstrap', 'incremental', 'reconcile')),
    started_at timestamptz NOT NULL,
    finished_at timestamptz NOT NULL DEFAULT pg_catalog.now(),
    outcome text NOT NULL CHECK (outcome IN ('success', 'unchanged', 'failed')),
    records integer NOT NULL DEFAULT 0 CHECK (records >= 0),
    missing_records integer NOT NULL DEFAULT 0 CHECK (missing_records >= 0)
);
CREATE INDEX catalog_source_run_age ON catalog.source_run (finished_at);

CREATE TABLE catalog.osv_advisory (
    source text NOT NULL REFERENCES catalog.source_state (source),
    id text NOT NULL,
    modified timestamptz NOT NULL,
    published timestamptz,
    withdrawn timestamptz,
    title text NOT NULL,
    aliases text[] NOT NULL,
    license text NOT NULL,
    introduced_by_run bigint REFERENCES catalog.source_run (id) ON DELETE SET NULL,
    introduced_at timestamptz NOT NULL DEFAULT pg_catalog.now(),
    missing_since timestamptz,
    -- Baseline provenance survives the bounded retention period of source runs.
    bootstrap boolean NOT NULL,
    PRIMARY KEY (source, id)
);

CREATE TABLE catalog.osv_affected (
    source text NOT NULL,
    advisory_id text NOT NULL,
    ecosystem text NOT NULL,
    package_key text NOT NULL,
    conditions jsonb NOT NULL,
    PRIMARY KEY (source, advisory_id, ecosystem, package_key),
    FOREIGN KEY (source, advisory_id) REFERENCES catalog.osv_advisory (source, id) ON DELETE CASCADE
);
CREATE INDEX catalog_osv_affected_package
    ON catalog.osv_affected (ecosystem, package_key);

CREATE TABLE catalog.vuln_group_member (
    alias text PRIMARY KEY,
    group_key text NOT NULL
);
CREATE INDEX catalog_vuln_group_members ON catalog.vuln_group_member (group_key);

CREATE TABLE catalog.kev_entry (
    cve_id text PRIMARY KEY,
    vendor text NOT NULL,
    product text NOT NULL,
    title text NOT NULL,
    added_on date NOT NULL,
    removed_at timestamptz,
    introduced_by_run bigint REFERENCES catalog.source_run (id) ON DELETE SET NULL,
    introduced_at timestamptz NOT NULL DEFAULT pg_catalog.now(),
    bootstrap boolean NOT NULL
);

CREATE TABLE catalog.kev_product (
    vendor text NOT NULL,
    product text NOT NULL,
    product_key text NOT NULL,
    PRIMARY KEY (vendor, product)
);

-- A deliberately small exact mapping. Free-text names never create findings.
INSERT INTO catalog.kev_product (vendor, product, product_key)
VALUES ('Apache', 'Tomcat', 'tomcat'),
       ('Apache', 'HTTP Server', 'apache-http-server'),
       ('Jenkins', 'Jenkins', 'jenkins');

CREATE TABLE catalog.eol_release (
    product_id uuid NOT NULL REFERENCES catalog.product (id) ON DELETE CASCADE,
    cycle text NOT NULL,
    eol_from date,
    is_eol boolean,
    released_on date,
    introduced_by_run bigint REFERENCES catalog.source_run (id) ON DELETE SET NULL,
    introduced_at timestamptz NOT NULL DEFAULT pg_catalog.now(),
    bootstrap boolean NOT NULL,
    PRIMARY KEY (product_id, cycle)
);

CREATE TABLE app.finding (
    id uuid PRIMARY KEY DEFAULT pg_catalog.gen_random_uuid(),
    stack_item_id uuid NOT NULL REFERENCES app.stack_item (id) ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('malware', 'kev', 'vuln', 'eol')),
    subject_key text NOT NULL,
    state text NOT NULL DEFAULT 'open' CHECK (state IN ('open', 'acknowledged', 'resolved')),
    confidence text NOT NULL CHECK (confidence IN ('version_matched', 'product_only')),
    evidence jsonb NOT NULL,
    baseline boolean NOT NULL,
    summarised_at timestamptz,
    first_seen_at timestamptz NOT NULL DEFAULT pg_catalog.now(),
    resolved_at timestamptz,
    resolved_reason text,
    ack_note text CHECK (pg_catalog.char_length(ack_note) <= 1000),
    ack_by uuid REFERENCES app.app_user (id) ON DELETE SET NULL,
    revision bigint NOT NULL DEFAULT 1 CHECK (revision >= 1),
    UNIQUE (stack_item_id, kind, subject_key)
);

CREATE TABLE app.finding_event (
    finding_id uuid NOT NULL REFERENCES app.finding (id) ON DELETE CASCADE,
    revision bigint NOT NULL,
    event text NOT NULL CHECK (event IN ('opened', 'reopened', 'escalated_to_kev', 'eol_soon', 'eol_reached', 'resolved')),
    created_at timestamptz NOT NULL DEFAULT pg_catalog.now(),
    PRIMARY KEY (finding_id, revision)
);
CREATE INDEX finding_event_created ON app.finding_event (created_at);

CREATE TABLE app.item_check (
    stack_item_id uuid PRIMARY KEY REFERENCES app.stack_item (id) ON DELETE CASCADE,
    checked_at timestamptz NOT NULL,
    status text NOT NULL CHECK (status IN ('checked', 'partly_checked', 'not_matched')),
    version text NOT NULL,
    evaluator integer NOT NULL CHECK (evaluator >= 1)
);

ALTER TABLE app.stack_item ADD COLUMN created_at timestamptz NOT NULL DEFAULT pg_catalog.now();
CREATE POLICY stack_item_worker_read ON app.stack_item FOR SELECT TO sw_worker USING (true);
CREATE POLICY stack_item_worker_evaluate ON app.stack_item FOR UPDATE TO sw_worker
    USING (true) WITH CHECK (true);
GRANT SELECT ON app.stack_item TO sw_worker;

ALTER TABLE app.finding ENABLE ROW LEVEL SECURITY;
ALTER TABLE app.finding FORCE ROW LEVEL SECURITY;
CREATE POLICY finding_worker ON app.finding TO sw_worker USING (true) WITH CHECK (true);
CREATE POLICY finding_web_read ON app.finding FOR SELECT TO sw_web
    USING (stack_item_id IN (SELECT id FROM app.stack_item));
CREATE POLICY finding_web_update ON app.finding FOR UPDATE TO sw_web
    USING (
        state IN ('open', 'acknowledged') AND stack_item_id IN (
            SELECT item.id FROM app.stack_item AS item
            JOIN app.stack AS stack ON stack.id = item.stack_id
            JOIN app.team_member AS member ON member.team_id = stack.team_id
            WHERE member.user_id = NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid
              AND member.role IN ('owner', 'editor')
        )
    )
    WITH CHECK (
        state IN ('open', 'acknowledged') AND
        (ack_by IS NULL OR ack_by = NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid) AND
        stack_item_id IN (
            SELECT item.id FROM app.stack_item AS item
            JOIN app.stack AS stack ON stack.id = item.stack_id
            JOIN app.team_member AS member ON member.team_id = stack.team_id
            WHERE member.user_id = NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid
              AND member.role IN ('owner', 'editor')
        )
    );

ALTER TABLE app.item_check ENABLE ROW LEVEL SECURITY;
ALTER TABLE app.item_check FORCE ROW LEVEL SECURITY;
CREATE POLICY item_check_worker ON app.item_check TO sw_worker USING (true) WITH CHECK (true);
CREATE POLICY item_check_web ON app.item_check FOR SELECT TO sw_web
    USING (stack_item_id IN (SELECT id FROM app.stack_item));

GRANT SELECT ON catalog.package, catalog.product, catalog.product_identifier TO sw_web;
GRANT SELECT ON catalog.product_docker TO sw_web, sw_worker;
GRANT SELECT (source, status, last_success_at) ON catalog.source_state TO sw_web;
GRANT SELECT, INSERT, UPDATE, DELETE ON catalog.package, catalog.product,
    catalog.product_identifier, catalog.source_state, catalog.source_run,
    catalog.osv_advisory, catalog.osv_affected, catalog.vuln_group_member,
    catalog.kev_entry, catalog.eol_release TO sw_worker;
GRANT SELECT ON catalog.kev_product TO sw_worker;
GRANT SELECT, INSERT, UPDATE, DELETE ON app.finding, app.finding_event, app.item_check TO sw_worker;
GRANT SELECT ON app.finding, app.item_check TO sw_web;
GRANT UPDATE (state, ack_note, ack_by) ON app.finding TO sw_web;

CREATE TABLE ops.match_job (
    subject_kind text NOT NULL CHECK (subject_kind IN ('package', 'product', 'item')),
    subject_key text NOT NULL,
    generation bigint NOT NULL DEFAULT 1 CHECK (generation >= 1),
    enqueued_at timestamptz NOT NULL DEFAULT pg_catalog.now(),
    attempts integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    PRIMARY KEY (subject_kind, subject_key)
);
CREATE INDEX match_job_queue ON ops.match_job (enqueued_at);
GRANT SELECT, INSERT, UPDATE, DELETE ON ops.match_job TO sw_worker;

CREATE TABLE ops.evaluator_run (
    evaluator integer PRIMARY KEY CHECK (evaluator > 0),
    started_at timestamptz NOT NULL DEFAULT pg_catalog.now()
);
GRANT SELECT, INSERT (evaluator) ON ops.evaluator_run TO sw_worker;

CREATE FUNCTION ops.enqueue_match(kind text, key text) RETURNS void
    LANGUAGE sql VOLATILE SECURITY DEFINER
    SET search_path = pg_catalog, ops, pg_temp
    AS $$
        INSERT INTO ops.match_job (subject_kind, subject_key)
        VALUES (kind, key)
        ON CONFLICT (subject_kind, subject_key) DO UPDATE SET
            generation = ops.match_job.generation OPERATOR(pg_catalog.+) 1,
            enqueued_at = pg_catalog.now(), attempts = 0
    $$;
REVOKE EXECUTE ON FUNCTION ops.enqueue_match(text, text) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION ops.enqueue_match(text, text) TO sw_worker;

CREATE FUNCTION ops.enqueue_stack_item_match() RETURNS trigger
    LANGUAGE plpgsql SECURITY DEFINER
    SET search_path = pg_catalog, ops, pg_temp
    AS $$
    DECLARE
        item jsonb := pg_catalog.to_jsonb(NEW);
        prior jsonb;
        ecosystem text := item OPERATOR(pg_catalog.->>) 'ecosystem';
        package_key text := item OPERATOR(pg_catalog.->>) 'package_key';
        product_id text := item OPERATOR(pg_catalog.->>) 'product_id';
    BEGIN
        IF TG_OP OPERATOR(pg_catalog.=) 'UPDATE' THEN
            prior := pg_catalog.to_jsonb(OLD);
            IF prior OPERATOR(pg_catalog.-) ARRAY['first_evaluated_at', 'evaluated_with']
               IS NOT DISTINCT FROM
               item OPERATOR(pg_catalog.-) ARRAY['first_evaluated_at', 'evaluated_with'] THEN
                RETURN NEW;
            END IF;
        END IF;
        IF (item OPERATOR(pg_catalog.->>) 'removed_at') IS NOT NULL THEN
            PERFORM ops.enqueue_match('item', NEW.id::pg_catalog.text);
        ELSEIF ecosystem IS NOT NULL
            AND ecosystem OPERATOR(pg_catalog.<>) '' AND package_key IS NOT NULL THEN
            PERFORM ops.enqueue_match('package', ecosystem OPERATOR(pg_catalog.||) ':' OPERATOR(pg_catalog.||) package_key);
        ELSEIF product_id IS NOT NULL THEN
            PERFORM ops.enqueue_match('product', product_id);
        ELSE
            PERFORM ops.enqueue_match('item', NEW.id::pg_catalog.text);
        END IF;
        RETURN NEW;
    END
    $$;
REVOKE EXECUTE ON FUNCTION ops.enqueue_stack_item_match() FROM PUBLIC;
CREATE TRIGGER enqueue_stack_item_match
    AFTER INSERT OR UPDATE ON app.stack_item
    FOR EACH ROW EXECUTE FUNCTION ops.enqueue_stack_item_match();

-- Existing inventory is kept and classified on the first worker evaluation.
INSERT INTO ops.match_job (subject_kind, subject_key)
SELECT 'item', id::text FROM app.stack_item;
