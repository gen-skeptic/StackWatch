DROP FUNCTION ops.prepare_notifications();
DROP FUNCTION ops.discard_unavailable_notifications();
DROP FUNCTION ops.notification_alert_summary(uuid, uuid);
DROP FUNCTION ops.enqueue_email_verification(uuid, text, text);
DROP TABLE app.notification;
DROP TABLE app.alert_baseline_finding;
DROP TABLE app.alert;
