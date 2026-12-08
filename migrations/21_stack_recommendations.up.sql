-- Both actions share the existing member-wide lock and in-flight limit.
ALTER TABLE ops.finding_explanation
    ADD COLUMN stack_id uuid REFERENCES app.stack (id) ON DELETE CASCADE,
    ADD COLUMN review_item_id uuid REFERENCES app.stack_item (id) ON DELETE CASCADE,
    ADD COLUMN review_signature bytea,
    DROP CONSTRAINT finding_explanation_pkey,
    DROP CONSTRAINT finding_explanation_id_key,
    ALTER COLUMN finding_id DROP NOT NULL,
    ADD CONSTRAINT finding_explanation_pkey PRIMARY KEY (id),
    ADD CONSTRAINT finding_explanation_subject CHECK (pg_catalog.num_nonnulls(finding_id, stack_id, review_item_id) = 1),
    ADD CONSTRAINT finding_explanation_review_input CHECK (
        (review_item_id IS NULL AND review_signature IS NULL) OR
        (review_item_id IS NOT NULL AND review_signature IS NOT NULL AND pg_catalog.octet_length(review_signature) = 32)
    ),
    ADD CONSTRAINT finding_explanation_member_finding UNIQUE (user_id, finding_id),
    ADD CONSTRAINT finding_explanation_member_stack UNIQUE (user_id, stack_id),
    ADD CONSTRAINT finding_explanation_member_item UNIQUE (user_id, review_item_id);

CREATE INDEX finding_explanation_stack ON ops.finding_explanation (stack_id)
    WHERE stack_id IS NOT NULL;
CREATE INDEX finding_explanation_review_item ON ops.finding_explanation (review_item_id)
    WHERE review_item_id IS NOT NULL;

ALTER POLICY finding_explanation_owner ON ops.finding_explanation
    USING (user_id = NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid
           AND (finding_id IN (SELECT id FROM app.finding)
                OR stack_id IN (SELECT id FROM app.stack)
                OR EXISTS (
                     SELECT 1 FROM app.stack_item AS item
                     WHERE item.id = review_item_id AND item.removed_at IS NULL
                       AND pg_catalog.sha256(pg_catalog.convert_to(
                             item.raw_name || pg_catalog.chr(31) || item.version_spec, 'UTF8'
                           )) = review_signature
                )));
GRANT SELECT (stack_id, review_item_id) ON ops.finding_explanation TO sw_web;

CREATE FUNCTION ops.can_recommend_stack(member_id uuid, target_id uuid) RETURNS boolean
    LANGUAGE sql STABLE
    SET search_path = pg_catalog, app, pg_temp
    AS $$
        SELECT EXISTS (
            SELECT 1 FROM app.stack AS stack
            JOIN app.team_member AS member ON member.team_id = stack.team_id
            WHERE stack.id = target_id AND member.user_id = member_id
        );
    $$;

CREATE FUNCTION ops.match_item_signature(member_id uuid, target_id uuid) RETURNS bytea
    LANGUAGE sql STABLE
    SET search_path = pg_catalog, app, pg_temp
    AS $$
        SELECT pg_catalog.sha256(pg_catalog.convert_to(
                 item.raw_name || pg_catalog.chr(31) || item.version_spec, 'UTF8'
               ))
          FROM app.stack_item AS item
          JOIN app.stack AS stack ON stack.id = item.stack_id
          JOIN app.team_member AS member ON member.team_id = stack.team_id
         WHERE item.id = target_id AND item.removed_at IS NULL AND member.user_id = member_id;
    $$;

CREATE FUNCTION ops.enqueue_inventory_advice(
    request_id uuid, target_stack uuid, target_item uuid, model_slug text, advice_facts jsonb, envelope bytea
) RETURNS text
    LANGUAGE plpgsql
    SET search_path = pg_catalog, app, ops, pg_temp
    AS $$
    DECLARE
        actor uuid := NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid;
        requested_at timestamptz;
        submitted bytea;
    BEGIN
        IF target_stack IS NOT NULL THEN
            IF NOT ops.can_recommend_stack(actor, target_stack) THEN
                RETURN 'forbidden';
            END IF;
        ELSE
            submitted := pg_catalog.sha256(pg_catalog.convert_to(
                (advice_facts->>'name') || pg_catalog.chr(31) || (advice_facts->>'reported_version'), 'UTF8'
            ));
            IF submitted IS NULL OR ops.match_item_signature(actor, target_item) IS DISTINCT FROM submitted THEN
                RETURN 'forbidden';
            END IF;
        END IF;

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

        DELETE FROM ops.finding_explanation
         WHERE user_id = actor AND (stack_id = target_stack OR review_item_id = target_item);
        INSERT INTO ops.finding_explanation
            (id, user_id, stack_id, review_item_id, review_signature,
             model, status, facts, key_envelope, created_at, expires_at)
        VALUES
            (request_id, actor, target_stack, target_item, submitted,
             model_slug, 'queued', advice_facts, envelope, requested_at, requested_at + interval '5 minutes');
        RETURN 'queued';
    END;
    $$;

CREATE FUNCTION app.enqueue_stack_recommendation(
    request_id uuid, target_id uuid, model_slug text, summary_counts jsonb, envelope bytea
) RETURNS text
    LANGUAGE sql SECURITY DEFINER
    SET search_path = pg_catalog, app, ops, pg_temp
    AS $$
        SELECT ops.enqueue_inventory_advice(request_id, target_id, NULL, model_slug, summary_counts, envelope);
    $$;

CREATE FUNCTION app.enqueue_match_review(
    request_id uuid, target_id uuid, model_slug text, review_facts jsonb, envelope bytea
) RETURNS text
    LANGUAGE sql SECURITY DEFINER
    SET search_path = pg_catalog, app, ops, pg_temp
    AS $$
        SELECT ops.enqueue_inventory_advice(request_id, NULL, target_id, model_slug, review_facts, envelope);
    $$;

CREATE FUNCTION ops.claim_openrouter_request(include_inventory boolean)
    RETURNS TABLE (id uuid, user_id uuid, finding_id uuid, stack_id uuid, review_item_id uuid,
                   model text, facts jsonb, key_envelope bytea)
    LANGUAGE sql SECURITY DEFINER
    SET search_path = pg_catalog, app, ops, pg_temp
    AS $$
        WITH candidate AS MATERIALIZED (
            SELECT request.*, CASE
                WHEN request.finding_id IS NOT NULL THEN ops.can_explain_finding(request.user_id, request.finding_id)
                WHEN request.stack_id IS NOT NULL THEN ops.can_recommend_stack(request.user_id, request.stack_id)
                ELSE ops.match_item_signature(request.user_id, request.review_item_id) = request.review_signature
                END AS allowed
              FROM ops.finding_explanation AS request
             WHERE request.status = 'queued' AND request.expires_at > pg_catalog.statement_timestamp()
               AND (include_inventory OR request.finding_id IS NOT NULL)
            ORDER BY request.created_at, request.id LIMIT 1 FOR UPDATE SKIP LOCKED
        ), claimed AS (
            UPDATE ops.finding_explanation AS request
               SET status = CASE WHEN candidate.allowed THEN 'running' ELSE 'expired' END,
                   facts = NULL, key_envelope = NULL,
                   expires_at = pg_catalog.statement_timestamp() + interval '90 seconds'
              FROM candidate WHERE request.id = candidate.id
            RETURNING candidate.id, candidate.user_id, candidate.finding_id, candidate.stack_id, candidate.review_item_id,
                      candidate.model, candidate.facts, candidate.key_envelope, candidate.allowed
        )
        SELECT claimed.id, claimed.user_id, claimed.finding_id, claimed.stack_id, claimed.review_item_id,
               claimed.model, claimed.facts, claimed.key_envelope
          FROM claimed WHERE claimed.allowed;
    $$;

-- Keep the old Worker from claiming a stack request during a rolling upgrade or rollback.
CREATE OR REPLACE FUNCTION ops.claim_finding_explanation()
    RETURNS TABLE (id uuid, user_id uuid, finding_id uuid, model text, facts jsonb, key_envelope bytea)
    LANGUAGE sql SECURITY DEFINER
    SET search_path = pg_catalog, app, ops, pg_temp
    AS $$
        SELECT request.id, request.user_id, request.finding_id, request.model, request.facts, request.key_envelope
          FROM ops.claim_openrouter_request(false) AS request;
    $$;

REVOKE EXECUTE ON FUNCTION ops.can_recommend_stack(uuid, uuid), ops.match_item_signature(uuid, uuid),
    ops.enqueue_inventory_advice(uuid, uuid, uuid, text, jsonb, bytea),
    app.enqueue_stack_recommendation(uuid, uuid, text, jsonb, bytea),
    app.enqueue_match_review(uuid, uuid, text, jsonb, bytea),
    ops.claim_openrouter_request(boolean) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION app.enqueue_stack_recommendation(uuid, uuid, text, jsonb, bytea) TO sw_web;
GRANT EXECUTE ON FUNCTION app.enqueue_match_review(uuid, uuid, text, jsonb, bytea) TO sw_web;
GRANT EXECUTE ON FUNCTION ops.claim_openrouter_request(boolean) TO sw_worker;
GRANT SELECT (product_id, cycle) ON catalog.eol_release TO sw_web;
