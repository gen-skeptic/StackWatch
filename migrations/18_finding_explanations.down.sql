DROP FUNCTION ops.finish_finding_explanation(uuid, text, text);
DROP FUNCTION ops.claim_finding_explanation();
DROP FUNCTION ops.expire_finding_explanations();
DROP FUNCTION app.enqueue_finding_explanation(uuid, uuid, text, jsonb, bytea);
DROP FUNCTION ops.can_explain_finding(uuid, uuid);
DROP TABLE ops.finding_explanation;
