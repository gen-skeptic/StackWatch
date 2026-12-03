-- Load once in the disposable integration-test cluster using psql as its superuser.
\getenv fixture_password STACKWATCH_TEST_ROLE_PASSWORD

WITH roles (name, row_security) AS (
    VALUES ('sw_migrator', 'BYPASSRLS'),
           ('sw_web', 'NOBYPASSRLS'),
           ('sw_worker', 'NOBYPASSRLS'),
           ('sw_agents', 'NOBYPASSRLS'),
           ('sw_orphan', 'NOBYPASSRLS')
)
SELECT format(
    'CREATE ROLE %I LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE %s PASSWORD %L',
    name, row_security, :'fixture_password' || '-' || name
)
FROM roles
\gexec
