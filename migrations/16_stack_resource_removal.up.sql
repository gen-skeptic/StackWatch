CREATE FUNCTION app.remove_stack_item(target_stack uuid, target_item uuid) RETURNS boolean
    LANGUAGE sql SECURITY DEFINER
    SET search_path = pg_catalog, app, pg_temp
    AS $$
        WITH removed AS (
            UPDATE app.stack_item AS item SET removed_at = pg_catalog.now()
             WHERE app.can_edit_stack(target_stack) AND item.stack_id = target_stack
               AND item.id = target_item AND item.removed_at IS NULL
            RETURNING item.id
        )
        SELECT EXISTS (SELECT 1 FROM removed);
    $$;
REVOKE EXECUTE ON FUNCTION app.remove_stack_item(uuid, uuid) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION app.remove_stack_item(uuid, uuid) TO sw_web;

CREATE POLICY site_web_delete ON app.site FOR DELETE TO sw_web
    USING (app.can_edit_stack(stack_id));
GRANT DELETE ON app.site TO sw_web;
