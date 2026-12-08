-- Keep the widened check when saved provenance needs it. Otherwise a later
-- account deletion could fail when its foreign key clears created_by.
LOCK TABLE app.stack_import IN ACCESS EXCLUSIVE MODE;
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM app.stack_import WHERE kind = 'sbom') THEN
        ALTER TABLE app.stack_import
            DROP CONSTRAINT stack_import_kind_check,
            ADD CONSTRAINT stack_import_kind_check
                CHECK (kind IN ('package', 'lockfile', 'compose', 'kubernetes', 'device'));
    END IF;
END;
$$;
