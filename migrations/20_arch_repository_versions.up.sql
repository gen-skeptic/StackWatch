INSERT INTO catalog.source_state (source, status) VALUES ('arch-repositories', 'waiting');

CREATE TABLE catalog.arch_repository_package (
    name text PRIMARY KEY CHECK (pg_catalog.octet_length(name) BETWEEN 1 AND 128),
    version text NOT NULL CHECK (pg_catalog.octet_length(version) BETWEEN 1 AND 128),
    repository text NOT NULL CHECK (repository IN ('core', 'extra', 'multilib'))
);

CREATE VIEW catalog.arch_repository_current WITH (security_invoker = true) AS
SELECT package.name, package.version, package.repository
FROM catalog.arch_repository_package AS package
JOIN catalog.source_state AS source ON source.source = 'arch-repositories'
WHERE source.status = 'ready'
  AND source.last_success_at > pg_catalog.now() - interval '3 hours'
  AND source.watermark > pg_catalog.now() - interval '24 hours';

GRANT SELECT ON catalog.arch_repository_package TO sw_web, sw_worker;
GRANT INSERT, UPDATE, DELETE ON catalog.arch_repository_package TO sw_worker;
GRANT SELECT (watermark) ON catalog.source_state TO sw_web;
GRANT SELECT ON catalog.arch_repository_current TO sw_web;
