CREATE TABLE ops.stack_check_request (
    stack_id uuid PRIMARY KEY REFERENCES app.stack(id) ON DELETE CASCADE,
    requested_at timestamptz NOT NULL
);

CREATE FUNCTION app.request_stack_check(target_stack uuid) RETURNS text
    LANGUAGE sql VOLATILE SECURITY DEFINER
    SET search_path = pg_catalog, app, ops, pg_temp
    AS $$
        WITH permission AS MATERIALIZED (
            SELECT app.can_edit_stack(target_stack) AS allowed
        ), active_items AS MATERIALIZED (
            SELECT item.id FROM app.stack_item AS item, permission
             WHERE permission.allowed AND item.stack_id = target_stack AND item.removed_at IS NULL
        ), claimed AS (
            INSERT INTO ops.stack_check_request (stack_id, requested_at)
            SELECT target_stack, pg_catalog.statement_timestamp()
             WHERE EXISTS (SELECT 1 FROM active_items)
            ON CONFLICT (stack_id) DO UPDATE SET requested_at = EXCLUDED.requested_at
                WHERE ops.stack_check_request.requested_at <= EXCLUDED.requested_at - interval '5 minutes'
            RETURNING stack_id
        ), enqueued AS (
            INSERT INTO ops.match_job (subject_kind, subject_key)
            SELECT 'item', item.id::text FROM active_items AS item, claimed
            ORDER BY item.id
            ON CONFLICT (subject_kind, subject_key) DO NOTHING
        )
        SELECT CASE
            WHEN NOT (SELECT allowed FROM permission) THEN 'forbidden'
            WHEN NOT EXISTS (SELECT 1 FROM active_items) THEN 'empty'
            WHEN EXISTS (SELECT 1 FROM claimed) THEN 'queued'
            ELSE 'cooling_down'
        END;
    $$;
REVOKE EXECUTE ON FUNCTION app.request_stack_check(uuid) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION app.request_stack_check(uuid) TO sw_web;

CREATE FUNCTION app.stack_check_pending(target_stack uuid) RETURNS boolean
    LANGUAGE sql STABLE SECURITY DEFINER
    SET search_path = pg_catalog, app, ops, pg_temp
    AS $$
        SELECT app.can_edit_stack(target_stack) AND EXISTS (
            SELECT 1 FROM ops.stack_check_request AS request
            JOIN app.stack_item AS item ON item.stack_id = request.stack_id
            JOIN ops.match_job AS job ON job.subject_kind = 'item' AND job.subject_key = item.id::text
            WHERE request.stack_id = target_stack AND item.removed_at IS NULL
        );
    $$;
REVOKE EXECUTE ON FUNCTION app.stack_check_pending(uuid) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION app.stack_check_pending(uuid) TO sw_web;
