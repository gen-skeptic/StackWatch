CREATE OR REPLACE FUNCTION ops.claim_openrouter_request(include_inventory boolean)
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

UPDATE ops.finding_explanation
    SET status = 'failed', result = NULL, failure = 'provider'
    WHERE pg_catalog.octet_length(result) > 6000;
UPDATE ops.finding_explanation SET failure = 'provider'
    WHERE failure IN ('output_limit', 'timeout');
ALTER TABLE ops.finding_explanation
    DROP CONSTRAINT finding_explanation_result_check,
    ADD CONSTRAINT finding_explanation_result_check
        CHECK (pg_catalog.octet_length(result) BETWEEN 1 AND 6000),
    DROP CONSTRAINT finding_explanation_failure_check,
    ADD CONSTRAINT finding_explanation_failure_check
        CHECK (failure IN ('key', 'balance', 'rate', 'model', 'provider'));
