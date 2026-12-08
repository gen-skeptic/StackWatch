UPDATE app.item_check SET status = 'partly_checked' WHERE status = 'lifecycle_checked';
ALTER TABLE app.item_check DROP CONSTRAINT item_check_status_check;
ALTER TABLE app.item_check ADD CONSTRAINT item_check_status_check
    CHECK (status IN ('checked', 'partly_checked', 'not_matched'));

REVOKE SELECT (kind) ON app.stack_import FROM sw_worker;
