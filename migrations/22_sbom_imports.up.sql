ALTER TABLE app.stack_import
    DROP CONSTRAINT stack_import_kind_check,
    ADD CONSTRAINT stack_import_kind_check
        CHECK (kind IN ('package', 'lockfile', 'compose', 'kubernetes', 'device', 'sbom'));
