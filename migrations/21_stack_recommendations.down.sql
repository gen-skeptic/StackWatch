CREATE OR REPLACE FUNCTION ops.claim_finding_explanation()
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

DROP FUNCTION ops.claim_openrouter_request(boolean);
DROP FUNCTION app.enqueue_stack_recommendation(uuid, uuid, text, jsonb, bytea);
DROP FUNCTION app.enqueue_match_review(uuid, uuid, text, jsonb, bytea);
DROP FUNCTION ops.enqueue_inventory_advice(uuid, uuid, uuid, text, jsonb, bytea);
DROP FUNCTION ops.can_recommend_stack(uuid, uuid);
DROP FUNCTION ops.match_item_signature(uuid, uuid);

-- Downgrading removes stack recommendation rows and leaves existing findings intact.
DELETE FROM ops.finding_explanation WHERE stack_id IS NOT NULL OR review_item_id IS NOT NULL;
ALTER POLICY finding_explanation_owner ON ops.finding_explanation
    USING (user_id = NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid
           AND finding_id IN (SELECT id FROM app.finding));
ALTER TABLE ops.finding_explanation
    DROP CONSTRAINT finding_explanation_pkey,
    DROP CONSTRAINT finding_explanation_member_finding,
    DROP CONSTRAINT finding_explanation_member_stack,
    DROP CONSTRAINT finding_explanation_member_item,
    DROP CONSTRAINT finding_explanation_subject,
    DROP CONSTRAINT finding_explanation_review_input,
    DROP COLUMN stack_id,
    DROP COLUMN review_item_id,
    DROP COLUMN review_signature,
    ALTER COLUMN finding_id SET NOT NULL,
    ADD CONSTRAINT finding_explanation_id_key UNIQUE (id),
    ADD CONSTRAINT finding_explanation_pkey PRIMARY KEY (user_id, finding_id);
REVOKE SELECT (product_id, cycle) ON catalog.eol_release FROM sw_web;
