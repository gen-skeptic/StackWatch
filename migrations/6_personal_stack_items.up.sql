CREATE TABLE app.stack_item (
    id uuid PRIMARY KEY DEFAULT pg_catalog.gen_random_uuid(),
    stack_id uuid NOT NULL REFERENCES app.stack (id) ON DELETE CASCADE,
    raw_name text NOT NULL CHECK (pg_catalog.char_length(raw_name) BETWEEN 1 AND 160),
    item_key text NOT NULL CHECK (pg_catalog.char_length(item_key) BETWEEN 1 AND 480),
    version_spec text NOT NULL CHECK (pg_catalog.char_length(version_spec) BETWEEN 1 AND 80),
    UNIQUE (stack_id, item_key, version_spec)
);

ALTER TABLE app.stack_item ENABLE ROW LEVEL SECURITY;
ALTER TABLE app.stack_item FORCE ROW LEVEL SECURITY;

-- This release stores hand-entered versions on personal stacks only.
-- The same ownership condition applies to reads and to the rows being inserted.
CREATE POLICY stack_item_personal ON app.stack_item TO sw_web
    USING (stack_id IN (
        SELECT stack.id
          FROM app.stack AS stack
          JOIN app.team AS team ON team.id = stack.team_id
         WHERE team.kind = 'personal'
           AND team.personal_owner_id =
               NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid
    ));

GRANT SELECT ON app.stack_item TO sw_web;
GRANT INSERT (stack_id, raw_name, item_key, version_spec) ON app.stack_item TO sw_web;
