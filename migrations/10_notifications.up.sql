CREATE TABLE app.alert (
    id uuid PRIMARY KEY DEFAULT pg_catalog.gen_random_uuid(),
    finding_id uuid REFERENCES app.finding(id) ON DELETE CASCADE,
    stack_id uuid NOT NULL REFERENCES app.stack(id) ON DELETE CASCADE,
    dedupe_key text NOT NULL UNIQUE,
    event text NOT NULL,
    rank smallint NOT NULL CHECK (rank BETWEEN 1 AND 5),
    finding_count integer NOT NULL CHECK (finding_count > 0),
    created_at timestamptz NOT NULL DEFAULT pg_catalog.now()
);

CREATE TABLE app.alert_baseline_finding (
    alert_id uuid NOT NULL REFERENCES app.alert(id) ON DELETE CASCADE,
    finding_id uuid NOT NULL REFERENCES app.finding(id) ON DELETE CASCADE,
    PRIMARY KEY (alert_id, finding_id)
);
CREATE INDEX alert_baseline_by_finding ON app.alert_baseline_finding (finding_id);

CREATE TABLE app.notification (
    id uuid PRIMARY KEY DEFAULT pg_catalog.gen_random_uuid(),
    user_id uuid NOT NULL REFERENCES app.app_user(id) ON DELETE CASCADE,
    alert_id uuid REFERENCES app.alert(id) ON DELETE CASCADE,
    recipient text NOT NULL CHECK (pg_catalog.octet_length(recipient) BETWEEN 3 AND 320),
    verification_token text,
    kind text NOT NULL CHECK (kind IN ('verify', 'immediate', 'digest')),
    status text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'sending', 'sent', 'failed', 'cancelled')),
    attempts integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    next_attempt_at timestamptz NOT NULL DEFAULT pg_catalog.now(),
    created_at timestamptz NOT NULL DEFAULT pg_catalog.now(),
    sent_at timestamptz,
    lease_until timestamptz,
    CHECK (kind = 'verify' OR verification_token IS NULL),
    UNIQUE (alert_id, user_id)
);
CREATE UNIQUE INDEX notification_verification_owner ON app.notification (user_id) WHERE kind = 'verify';
CREATE INDEX notification_due ON app.notification (next_attempt_at) WHERE status IN ('pending', 'sending');
CREATE INDEX notification_owner ON app.notification (user_id, created_at);

CREATE FUNCTION ops.enqueue_email_verification(requested_user uuid, requested_address text, raw_token text) RETURNS void
    LANGUAGE plpgsql STRICT SECURITY DEFINER
    SET search_path = pg_catalog, app, pg_temp
    AS $$
    BEGIN
        IF NOT EXISTS (
            SELECT 1 FROM app.email_address AS email
             WHERE email.user_id OPERATOR(pg_catalog.=) $1
               AND email.user_id OPERATOR(pg_catalog.=)
                   NULLIF(pg_catalog.current_setting('app.user_id', true), '')::pg_catalog.uuid
               AND email.address OPERATOR(pg_catalog.=) $2
               AND email.verified_at IS NULL
               AND email.token_hash OPERATOR(pg_catalog.=) pg_catalog.sha256(pg_catalog.convert_to($3, 'UTF8'))
               AND email.token_expires_at > pg_catalog.now()
        ) OR pg_catalog.octet_length($3) NOT BETWEEN 20 AND 128 THEN
            RAISE EXCEPTION 'verification request unavailable' USING ERRCODE = '42501';
        END IF;
        INSERT INTO app.notification (user_id, recipient, verification_token, kind)
        VALUES ($1, $2, $3, 'verify')
        ON CONFLICT (user_id) WHERE kind = 'verify'
        DO UPDATE SET recipient = EXCLUDED.recipient,
                      verification_token = EXCLUDED.verification_token,
                      status = 'pending', attempts = 0,
                      next_attempt_at = pg_catalog.now(), created_at = pg_catalog.now(),
                      sent_at = NULL, lease_until = NULL;
    END
    $$;
REVOKE EXECUTE ON FUNCTION ops.enqueue_email_verification(uuid, text, text) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION ops.enqueue_email_verification(uuid, text, text) TO sw_web;

-- Recompute the actual recipient's summary at enqueue and claim. Alert rows
-- keep the event history; email only includes active, eligible findings.
CREATE FUNCTION ops.notification_alert_summary(requested_alert uuid, requested_user uuid)
RETURNS TABLE (finding_count integer, rank smallint)
    LANGUAGE sql STABLE STRICT SECURITY DEFINER
    SET search_path = pg_catalog, app, pg_temp
    AS $$
        WITH selected AS (
            SELECT alert.finding_id, alert.rank
              FROM app.alert AS alert
             WHERE alert.id = requested_alert AND alert.finding_id IS NOT NULL
            UNION ALL
            SELECT edge.finding_id, alert.rank
              FROM app.alert AS alert JOIN app.alert_baseline_finding AS edge ON edge.alert_id = alert.id
             WHERE alert.id = requested_alert
        ), eligible AS (
            SELECT CASE finding.kind WHEN 'malware' THEN 1 WHEN 'kev' THEN 2 WHEN 'vuln' THEN 3
                       ELSE CASE WHEN selected.rank = 5 THEN 5 ELSE 4 END END AS priority
              FROM selected
              JOIN app.finding AS finding ON finding.id = selected.finding_id
              JOIN app.stack_item AS item ON item.id = finding.stack_item_id
              JOIN app.stack AS stack ON stack.id = item.stack_id
              JOIN app.team_member AS member ON member.team_id = stack.team_id AND member.user_id = requested_user
              LEFT JOIN app.alert_preference AS preference ON preference.user_id = requested_user
             WHERE item.removed_at IS NULL AND finding.state <> 'resolved'
               AND (preference.kinds IS NULL OR finding.kind = ANY (preference.kinds))
               AND (selected.rank <> 5 OR (
                   finding.evidence->>'status' = 'eol_soon'
                   AND CASE WHEN pg_catalog.pg_input_is_valid(finding.evidence->>'eol_date', 'date')
                       THEN (finding.evidence->>'eol_date')::date BETWEEN
                           (pg_catalog.now() AT TIME ZONE 'UTC')::date + 1 AND
                           (pg_catalog.now() AT TIME ZONE 'UTC')::date + COALESCE(preference.eol_lead_days, 90)
                       ELSE false END
               ))
        )
        SELECT pg_catalog.count(*)::integer, pg_catalog.min(priority)::smallint FROM eligible
    $$;
REVOKE EXECUTE ON FUNCTION ops.notification_alert_summary(uuid, uuid) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION ops.notification_alert_summary(uuid, uuid) TO sw_worker;

CREATE FUNCTION ops.discard_unavailable_notifications() RETURNS void
    LANGUAGE sql SECURITY DEFINER
    SET search_path = pg_catalog, app, pg_temp
    AS $$
        UPDATE app.notification AS notice
           SET status = 'cancelled', verification_token = NULL, lease_until = NULL
         WHERE notice.status IN ('pending', 'sending')
           AND (
             NOT EXISTS (
                SELECT 1 FROM app.email_address AS email
                 WHERE email.user_id OPERATOR(pg_catalog.=) notice.user_id
                   AND email.address OPERATOR(pg_catalog.=) notice.recipient
                   AND ((notice.kind = 'verify' AND email.verified_at IS NULL
                         AND email.token_expires_at > pg_catalog.now()
                         AND email.token_hash = pg_catalog.sha256(pg_catalog.convert_to(notice.verification_token,'UTF8')))
                     OR (notice.kind <> 'verify' AND email.verified_at IS NOT NULL))
             ) OR (notice.kind <> 'verify' AND (
                 SELECT summary.finding_count = 0
                   FROM ops.notification_alert_summary(notice.alert_id, notice.user_id) AS summary
             ))
           );
    $$;
REVOKE EXECUTE ON FUNCTION ops.discard_unavailable_notifications() FROM PUBLIC;
GRANT EXECUTE ON FUNCTION ops.discard_unavailable_notifications() TO sw_worker;

CREATE FUNCTION ops.prepare_notifications() RETURNS void
    LANGUAGE plpgsql SECURITY DEFINER
    SET search_path = pg_catalog, app, pg_temp
    AS $$
    BEGIN
        IF NOT pg_catalog.pg_try_advisory_xact_lock(731296105161915) THEN RETURN; END IF;
        PERFORM ops.discard_unavailable_notifications();

        INSERT INTO app.alert (finding_id, stack_id, dedupe_key, event, rank, finding_count, created_at)
        SELECT finding.id, item.stack_id,
               finding.id::text || ':' || change.revision::text, change.event,
               CASE finding.kind WHEN 'malware' THEN 1 WHEN 'kev' THEN 2
                   WHEN 'vuln' THEN 3 WHEN 'eol' THEN
                       CASE WHEN change.event = 'eol_soon' OR
                            (change.event = 'reopened' AND finding.evidence->>'status' = 'eol_soon')
                            THEN 5 ELSE 4 END
               END, 1, change.created_at
          FROM app.finding_event AS change
          JOIN app.finding AS finding ON finding.id OPERATOR(pg_catalog.=) change.finding_id
          JOIN app.stack_item AS item ON item.id OPERATOR(pg_catalog.=) finding.stack_item_id
         WHERE (NOT finding.baseline OR (change.revision > 1 AND
                change.event IN ('reopened', 'escalated_to_kev', 'eol_reached')))
           AND finding.state OPERATOR(pg_catalog.<>) 'resolved'
           AND item.removed_at IS NULL
           AND change.event IN ('opened', 'reopened', 'escalated_to_kev', 'eol_reached', 'eol_soon')
         ORDER BY change.created_at
        ON CONFLICT (dedupe_key) DO NOTHING;

        -- Initial EOL reminders share a summary by stack and date, so each
        -- member can receive it within their own lead window.
        WITH due AS MATERIALIZED (
            SELECT finding.id, item.stack_id,
                   CASE finding.kind WHEN 'malware' THEN 1 WHEN 'kev' THEN 2 WHEN 'vuln' THEN 3
                       ELSE CASE WHEN finding.evidence->>'status' = 'eol_soon' THEN 5 ELSE 4 END END AS rank,
                   CASE WHEN finding.evidence->>'status' = 'eol_soon'
                       THEN finding.evidence->>'eol_date' END AS lead_date
              FROM app.finding AS finding
              JOIN app.stack_item AS item ON item.id = finding.stack_item_id
             WHERE finding.baseline AND finding.summarised_at IS NULL
               AND finding.state <> 'resolved' AND item.removed_at IS NULL
               AND finding.first_seen_at < pg_catalog.now() - interval '10 minutes'
             ORDER BY finding.id
             FOR UPDATE OF finding
        ), summarized AS (
            UPDATE app.finding AS finding SET summarised_at = pg_catalog.now()
              FROM due WHERE finding.id = due.id
            RETURNING finding.id, due.stack_id, due.rank, due.lead_date
        ), buckets AS MATERIALIZED (
            SELECT stack_id, lead_date, pg_catalog.gen_random_uuid() AS id,
                   pg_catalog.min(rank) AS rank, pg_catalog.count(*)::integer AS finding_count
              FROM summarized GROUP BY stack_id, lead_date
        ), alerts AS (
            INSERT INTO app.alert (id, stack_id, dedupe_key, event, rank, finding_count)
            SELECT id, stack_id, 'baseline:' || id::text, 'baseline_summary', rank, finding_count FROM buckets
            RETURNING id
        )
        INSERT INTO app.alert_baseline_finding (alert_id, finding_id)
        SELECT alert.id, finding.id
          FROM alerts AS alert JOIN buckets AS bucket ON bucket.id = alert.id
          JOIN summarized AS finding ON finding.stack_id = bucket.stack_id
               AND finding.lead_date IS NOT DISTINCT FROM bucket.lead_date;

        WITH pending AS (
            SELECT email.user_id, email.address, alert.id, alert.created_at,
                   COALESCE(preference.delivery, 'immediate') AS delivery,
                   pg_catalog.row_number() OVER (
                       PARTITION BY email.user_id ORDER BY alert.created_at, alert.id
                   ) + (
                       SELECT pg_catalog.count(*) FROM app.notification AS prior
                        WHERE prior.user_id OPERATOR(pg_catalog.=) email.user_id
                          AND prior.kind OPERATOR(pg_catalog.=) 'immediate'
                          AND prior.created_at >= pg_catalog.date_trunc('day', pg_catalog.now(), 'UTC')
                   ) AS today
              FROM app.alert AS alert
              JOIN app.stack AS stack ON stack.id OPERATOR(pg_catalog.=) alert.stack_id
              JOIN app.team_member AS member ON member.team_id OPERATOR(pg_catalog.=) stack.team_id
              JOIN app.email_address AS email ON email.user_id OPERATOR(pg_catalog.=) member.user_id
              LEFT JOIN app.alert_preference AS preference ON preference.user_id OPERATOR(pg_catalog.=) email.user_id
              JOIN LATERAL ops.notification_alert_summary(alert.id, email.user_id) AS summary
                ON summary.finding_count > 0
             WHERE email.verified_at IS NOT NULL
               AND (alert.rank = 5 OR (email.verified_at <= alert.created_at
                       AND alert.created_at > pg_catalog.now() - interval '2 days'))
               AND NOT EXISTS (
                   SELECT 1 FROM app.notification AS notice
                    WHERE notice.alert_id = alert.id AND notice.user_id = email.user_id
                      AND notice.status <> 'cancelled'
               )
        ), bucketed AS (
            SELECT *, delivery OPERATOR(pg_catalog.=) 'immediate' AND today <= 20 AS immediate,
                   pg_catalog.date_trunc('day', pg_catalog.now(), 'UTC') + interval '13 hours' AS digest_at
              FROM pending
        )
        INSERT INTO app.notification (user_id, recipient, alert_id, kind, next_attempt_at)
        SELECT user_id, address, id,
               CASE WHEN immediate THEN 'immediate' ELSE 'digest' END,
               CASE WHEN immediate THEN pg_catalog.now()
                    WHEN digest_at > pg_catalog.now() THEN digest_at
                    ELSE digest_at + interval '1 day' END
          FROM bucketed
        ON CONFLICT (alert_id, user_id) DO UPDATE
            SET recipient = EXCLUDED.recipient, kind = EXCLUDED.kind, status = 'pending',
                attempts = 0, next_attempt_at = EXCLUDED.next_attempt_at, created_at = EXCLUDED.created_at
          WHERE app.notification.status = 'cancelled';
    END
    $$;
REVOKE EXECUTE ON FUNCTION ops.prepare_notifications() FROM PUBLIC;
GRANT EXECUTE ON FUNCTION ops.prepare_notifications() TO sw_worker;
GRANT SELECT ON app.alert TO sw_worker;
GRANT SELECT, UPDATE (attempts, status, next_attempt_at, sent_at, lease_until, verification_token)
  ON app.notification TO sw_worker;
