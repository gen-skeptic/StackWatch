CREATE TABLE ops.finding_explanation (
    id uuid NOT NULL UNIQUE,
    user_id uuid NOT NULL REFERENCES app.app_user (id) ON DELETE CASCADE,
    finding_id uuid NOT NULL REFERENCES app.finding (id) ON DELETE CASCADE,
    model text NOT NULL CHECK (pg_catalog.octet_length(model) BETWEEN 3 AND 128),
    status text NOT NULL CHECK (status IN ('queued', 'running', 'succeeded', 'failed', 'expired')),
    facts jsonb CHECK (pg_catalog.jsonb_typeof(facts) = 'object' AND pg_catalog.octet_length(facts::text) <= 1024),
    key_envelope bytea CHECK (pg_catalog.octet_length(key_envelope) BETWEEN 48 AND 284),
    result text CHECK (pg_catalog.octet_length(result) BETWEEN 1 AND 6000),
    failure text CHECK (failure IN ('key', 'balance', 'rate', 'model', 'provider')),
    created_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    PRIMARY KEY (user_id, finding_id),
    CHECK ((status = 'queued') = (facts IS NOT NULL)),
    CHECK ((status = 'queued') = (key_envelope IS NOT NULL)),
    CHECK ((status = 'succeeded') = (result IS NOT NULL)),
    CHECK ((status = 'failed') = (failure IS NOT NULL))
);
CREATE UNIQUE INDEX finding_explanation_in_flight ON ops.finding_explanation (user_id)
    WHERE status IN ('queued', 'running');
CREATE INDEX finding_explanation_queue ON ops.finding_explanation (created_at, id)
    WHERE status = 'queued';
CREATE INDEX finding_explanation_expiration ON ops.finding_explanation (expires_at)
    WHERE status IN ('queued', 'running');
CREATE INDEX finding_explanation_finding ON ops.finding_explanation (finding_id);

ALTER TABLE ops.finding_explanation ENABLE ROW LEVEL SECURITY;
ALTER TABLE ops.finding_explanation FORCE ROW LEVEL SECURITY;
CREATE POLICY finding_explanation_owner ON ops.finding_explanation FOR SELECT TO sw_web
    USING (user_id = NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid
           AND finding_id IN (SELECT id FROM app.finding));
GRANT SELECT (finding_id, model, status, result, failure, expires_at) ON ops.finding_explanation TO sw_web;

-- Private helper for the two entry points. A retired item or lost membership
-- must prevent a queued request from incurring a provider charge.
CREATE FUNCTION ops.can_explain_finding(member_id uuid, target_id uuid) RETURNS boolean
    LANGUAGE sql STABLE
    SET search_path = pg_catalog, app, ops, pg_temp
    AS $$
        SELECT EXISTS (
            SELECT 1 FROM app.finding AS finding
            JOIN app.stack_item AS item ON item.id = finding.stack_item_id
            JOIN app.stack AS stack ON stack.id = item.stack_id
            JOIN app.team_member AS member ON member.team_id = stack.team_id
            WHERE finding.id = target_id AND member.user_id = member_id AND item.removed_at IS NULL
        );
    $$;

CREATE FUNCTION app.enqueue_finding_explanation(
    request_id uuid, target_id uuid, model_slug text, public_facts jsonb, envelope bytea
) RETURNS text
    LANGUAGE plpgsql SECURITY DEFINER
    SET search_path = pg_catalog, app, ops, pg_temp
    AS $$
    DECLARE
        actor uuid := NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid;
        requested_at timestamptz;
    BEGIN
        IF NOT ops.can_explain_finding(actor, target_id) THEN
            RETURN 'forbidden';
        END IF;

        -- Take a member-scoped lock before checking the cooldown across findings.
        PERFORM pg_catalog.pg_advisory_xact_lock(
            pg_catalog.hashtextextended('stackwatch:finding-ai:' || actor::text, 0)
        );
        requested_at := pg_catalog.clock_timestamp();
        UPDATE ops.finding_explanation
           SET status = 'expired', facts = NULL, key_envelope = NULL
         WHERE user_id = actor AND status IN ('queued', 'running') AND expires_at <= requested_at;
        IF EXISTS (
            SELECT 1 FROM ops.finding_explanation
            WHERE user_id = actor
              AND (status IN ('queued', 'running') OR created_at > requested_at - interval '30 seconds')
        ) THEN
            RETURN 'busy';
        END IF;

        INSERT INTO ops.finding_explanation
            (id, user_id, finding_id, model, status, facts, key_envelope, created_at, expires_at)
        VALUES
            (request_id, actor, target_id, model_slug, 'queued', public_facts, envelope,
             requested_at, requested_at + interval '5 minutes')
        ON CONFLICT (user_id, finding_id) DO UPDATE SET
            id = EXCLUDED.id, model = EXCLUDED.model, status = EXCLUDED.status,
            facts = EXCLUDED.facts, key_envelope = EXCLUDED.key_envelope,
            created_at = EXCLUDED.created_at, expires_at = EXCLUDED.expires_at,
            result = NULL, failure = NULL;
        RETURN 'queued';
    END;
    $$;

CREATE FUNCTION ops.expire_finding_explanations() RETURNS void
    LANGUAGE sql SECURITY DEFINER
    SET search_path = pg_catalog, app, ops, pg_temp
    AS $$
        UPDATE ops.finding_explanation
           SET status = 'expired', facts = NULL, key_envelope = NULL
         WHERE status IN ('queued', 'running') AND expires_at <= pg_catalog.statement_timestamp();
    $$;

CREATE FUNCTION ops.claim_finding_explanation()
    RETURNS TABLE (id uuid, user_id uuid, finding_id uuid, model text, facts jsonb, key_envelope bytea)
    LANGUAGE sql SECURITY DEFINER
    SET search_path = pg_catalog, app, ops, pg_temp
    AS $$
        WITH candidate AS MATERIALIZED (
            SELECT request.*, ops.can_explain_finding(request.user_id, request.finding_id) AS allowed
              FROM ops.finding_explanation AS request
             WHERE request.status = 'queued' AND request.expires_at > pg_catalog.statement_timestamp()
            ORDER BY request.created_at, request.id LIMIT 1 FOR UPDATE SKIP LOCKED
        ), claimed AS (
            UPDATE ops.finding_explanation AS request
               SET status = CASE WHEN candidate.allowed THEN 'running' ELSE 'expired' END,
                   facts = NULL, key_envelope = NULL,
                   expires_at = pg_catalog.statement_timestamp() + interval '90 seconds'
              FROM candidate WHERE request.id = candidate.id
            RETURNING candidate.id, candidate.user_id, candidate.finding_id, candidate.model,
                      candidate.facts, candidate.key_envelope, candidate.allowed
        )
        SELECT claimed.id, claimed.user_id, claimed.finding_id, claimed.model, claimed.facts, claimed.key_envelope
          FROM claimed WHERE claimed.allowed;
    $$;

CREATE FUNCTION ops.finish_finding_explanation(request_id uuid, explanation text, failure_code text) RETURNS void
    LANGUAGE sql SECURITY DEFINER
    SET search_path = pg_catalog, app, ops, pg_temp
    AS $$
        UPDATE ops.finding_explanation
           SET status = CASE WHEN explanation IS NULL THEN 'failed' ELSE 'succeeded' END,
               result = explanation, failure = failure_code
         WHERE id = request_id AND status = 'running' AND expires_at > pg_catalog.statement_timestamp();
    $$;

REVOKE EXECUTE ON FUNCTION ops.can_explain_finding(uuid, uuid),
    app.enqueue_finding_explanation(uuid, uuid, text, jsonb, bytea),
    ops.expire_finding_explanations(), ops.claim_finding_explanation(),
    ops.finish_finding_explanation(uuid, text, text) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION app.enqueue_finding_explanation(uuid, uuid, text, jsonb, bytea) TO sw_web;
GRANT EXECUTE ON FUNCTION ops.expire_finding_explanations(), ops.claim_finding_explanation(),
    ops.finish_finding_explanation(uuid, text, text) TO sw_worker;
