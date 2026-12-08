DROP VIEW catalog.arch_repository_current;
DROP TABLE catalog.arch_repository_package;
REVOKE SELECT (watermark) ON catalog.source_state FROM sw_web;
DELETE FROM catalog.source_state WHERE source = 'arch-repositories';
