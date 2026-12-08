ALTER TABLE app.item_check DROP CONSTRAINT item_check_status_check;
ALTER TABLE app.item_check ADD CONSTRAINT item_check_status_check
    CHECK (status IN ('checked', 'partly_checked', 'not_matched', 'lifecycle_checked'));

GRANT SELECT (kind) ON app.stack_import TO sw_worker;
