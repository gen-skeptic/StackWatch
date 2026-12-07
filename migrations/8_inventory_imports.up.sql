CREATE TABLE app.stack_import (
    id uuid PRIMARY KEY DEFAULT pg_catalog.gen_random_uuid(),
    stack_id uuid NOT NULL REFERENCES app.stack (id) ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('package', 'lockfile', 'compose', 'kubernetes')),
    source_key text NOT NULL CHECK (pg_catalog.char_length(source_key) BETWEEN 1 AND 80),
    baseline boolean NOT NULL,
    input_sha256 bytea NOT NULL CHECK (pg_catalog.octet_length(input_sha256) = 32),
    confirmation_hash bytea NOT NULL CHECK (pg_catalog.octet_length(confirmation_hash) = 32),
    added integer NOT NULL CHECK (added >= 0),
    updated integer NOT NULL CHECK (updated >= 0),
    removed integer NOT NULL CHECK (removed >= 0),
    unchanged integer NOT NULL CHECK (unchanged >= 0),
    warnings integer NOT NULL CHECK (warnings >= 0),
    created_by uuid REFERENCES app.app_user (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT pg_catalog.now(),
    UNIQUE (id, stack_id),
    UNIQUE (stack_id, confirmation_hash)
);
CREATE INDEX stack_import_stack_source_idx ON app.stack_import (stack_id, source_key);
CREATE INDEX stack_import_creator_idx ON app.stack_import (created_by);

ALTER TABLE app.stack_item
    DROP CONSTRAINT stack_item_raw_name_check,
    DROP CONSTRAINT stack_item_version_spec_check,
    ADD CONSTRAINT stack_item_raw_name_check CHECK (pg_catalog.char_length(raw_name) BETWEEN 1 AND 255),
    ADD CONSTRAINT stack_item_version_spec_check CHECK (pg_catalog.char_length(version_spec) BETWEEN 1 AND 128),
    ADD COLUMN kind text NOT NULL DEFAULT 'product' CHECK (kind IN ('package', 'product')),
    ADD COLUMN ecosystem text NOT NULL DEFAULT '' CHECK (pg_catalog.char_length(ecosystem) <= 32),
    ADD COLUMN package_key text CHECK (pg_catalog.char_length(package_key) BETWEEN 1 AND 480),
    ADD COLUMN product_id uuid REFERENCES catalog.product (id),
    ADD COLUMN version_resolved text CHECK (pg_catalog.char_length(version_resolved) BETWEEN 1 AND 128),
    ADD COLUMN version_key text GENERATED ALWAYS AS (
        CASE WHEN kind = 'product' THEN version_spec ELSE COALESCE(version_resolved, version_spec) END
    ) STORED,
    ADD COLUMN resolution text NOT NULL DEFAULT 'unknown'
        CHECK (resolution IN ('pinned', 'locked', 'range', 'unknown')),
    ADD COLUMN scope text NOT NULL DEFAULT '' CHECK (pg_catalog.char_length(scope) <= 32),
    ADD COLUMN source_key text NOT NULL DEFAULT 'manual'
        CHECK (pg_catalog.char_length(source_key) BETWEEN 1 AND 80),
    ADD COLUMN import_id uuid,
    ADD COLUMN removed_at timestamptz,
    ADD COLUMN first_evaluated_at timestamptz,
    ADD COLUMN evaluated_with integer,
    ADD CONSTRAINT stack_item_import_fk FOREIGN KEY (import_id, stack_id)
        REFERENCES app.stack_import (id, stack_id) ON DELETE SET NULL (import_id),
    ADD CONSTRAINT stack_item_typed_identity CHECK (
        (kind = 'product' AND ecosystem = '' AND package_key IS NULL)
        OR (kind = 'package' AND ecosystem <> '' AND package_key IS NOT NULL AND product_id IS NULL)
    ),
    ADD CONSTRAINT stack_item_resolved_version CHECK (
        (resolution IN ('pinned', 'locked')) = (version_resolved IS NOT NULL)
    ),
    DROP CONSTRAINT stack_item_stack_id_item_key_version_spec_key;

CREATE UNIQUE INDEX stack_item_active_identity_idx ON app.stack_item (
    stack_id, kind, ecosystem, item_key, scope, version_key
) WHERE removed_at IS NULL;
CREATE INDEX stack_item_package_idx ON app.stack_item (ecosystem, package_key)
    WHERE removed_at IS NULL AND package_key IS NOT NULL;
CREATE INDEX stack_item_product_idx ON app.stack_item (product_id)
    WHERE removed_at IS NULL AND product_id IS NOT NULL;
CREATE INDEX stack_item_import_idx ON app.stack_item (import_id, stack_id)
    WHERE import_id IS NOT NULL;
CREATE INDEX stack_item_stack_id_idx ON app.stack_item (stack_id);

-- One active item can occur in more than one input. Record each association
-- so replacing one source never removes an item another source still lists.
CREATE TABLE app.stack_item_source (
    item_id uuid NOT NULL REFERENCES app.stack_item (id) ON DELETE CASCADE,
    source_key text NOT NULL CHECK (pg_catalog.char_length(source_key) BETWEEN 1 AND 80),
    PRIMARY KEY (item_id, source_key)
);

ALTER TABLE app.stack_import ENABLE ROW LEVEL SECURITY;
ALTER TABLE app.stack_import FORCE ROW LEVEL SECURITY;
ALTER TABLE app.stack_item_source ENABLE ROW LEVEL SECURITY;
ALTER TABLE app.stack_item_source FORCE ROW LEVEL SECURITY;

CREATE POLICY stack_import_read ON app.stack_import FOR SELECT TO sw_web
    USING (stack_id IN (SELECT id FROM app.stack));
CREATE POLICY stack_import_worker_read ON app.stack_import FOR SELECT TO sw_worker USING (true);
CREATE POLICY stack_import_write ON app.stack_import FOR INSERT TO sw_web
    WITH CHECK (
        created_by = NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid
        AND stack_id IN (
            SELECT stack.id FROM app.stack AS stack
            JOIN app.team_member AS member ON member.team_id = stack.team_id
            WHERE member.user_id = NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid
              AND member.role IN ('owner', 'editor')
        )
    );
CREATE POLICY stack_item_source_read ON app.stack_item_source FOR SELECT TO sw_web
    USING (item_id IN (SELECT id FROM app.stack_item));
CREATE POLICY stack_item_source_add ON app.stack_item_source FOR INSERT TO sw_web
    WITH CHECK (item_id IN (
        SELECT item.id FROM app.stack_item AS item
        JOIN app.stack AS stack ON stack.id = item.stack_id
        JOIN app.team_member AS member ON member.team_id = stack.team_id
        WHERE member.user_id = NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid
          AND member.role IN ('owner', 'editor')
    ));
CREATE POLICY stack_item_source_remove ON app.stack_item_source FOR DELETE TO sw_web
    USING (item_id IN (
        SELECT item.id FROM app.stack_item AS item
        JOIN app.stack AS stack ON stack.id = item.stack_id
        JOIN app.team_member AS member ON member.team_id = stack.team_id
        WHERE member.user_id = NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid
          AND member.role IN ('owner', 'editor')
    ));

GRANT SELECT ON app.stack_import TO sw_web;
GRANT SELECT (id, baseline) ON app.stack_import TO sw_worker;
GRANT INSERT (stack_id, kind, source_key, baseline, input_sha256, confirmation_hash, added, updated, removed,
              unchanged, warnings, created_by) ON app.stack_import TO sw_web;
GRANT SELECT, DELETE ON app.stack_item_source TO sw_web;
GRANT INSERT (item_id, source_key) ON app.stack_item_source TO sw_web;
GRANT INSERT (kind, ecosystem, package_key, product_id, version_resolved, resolution,
              scope, source_key, import_id) ON app.stack_item TO sw_web;
GRANT UPDATE (raw_name, version_spec, version_resolved, resolution, import_id, removed_at)
    ON app.stack_item TO sw_web;
GRANT UPDATE (first_evaluated_at, evaluated_with) ON app.stack_item TO sw_worker;
