DROP TABLE app.stack_item_source;
DROP INDEX app.stack_item_stack_id_idx;
ALTER TABLE app.stack_item
    DROP COLUMN evaluated_with,
    DROP COLUMN first_evaluated_at,
    DROP COLUMN removed_at,
    DROP COLUMN import_id,
    DROP COLUMN source_key,
    DROP COLUMN scope,
    DROP COLUMN resolution,
    DROP COLUMN version_key,
    DROP COLUMN version_resolved,
    DROP COLUMN product_id,
    DROP COLUMN package_key,
    DROP COLUMN ecosystem,
    DROP COLUMN kind,
    DROP CONSTRAINT stack_item_raw_name_check,
    DROP CONSTRAINT stack_item_version_spec_check,
    ADD CONSTRAINT stack_item_raw_name_check CHECK (pg_catalog.char_length(raw_name) BETWEEN 1 AND 160),
    ADD CONSTRAINT stack_item_version_spec_check CHECK (pg_catalog.char_length(version_spec) BETWEEN 1 AND 80),
    ADD CONSTRAINT stack_item_stack_id_item_key_version_spec_key UNIQUE (stack_id, item_key, version_spec);
REVOKE UPDATE (raw_name, version_spec) ON app.stack_item FROM sw_web;
DROP TABLE app.stack_import;
