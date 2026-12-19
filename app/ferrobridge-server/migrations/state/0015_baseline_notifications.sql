-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- What the notifier sent (docs/architecture.md section 7).
--
-- notification_sent keys each message every destination took by its event
-- and what it reports: a failure's id, an ETL run's id, a connection's
-- name, or the hour of a refusal count. The replica that leads the notifier
-- lane reads it before it sends, so a message goes out once whichever
-- replica leads. A row names no clinical value. The grants of 0012 reach it
-- through its default privileges.
--
-- No specification governs notifications: our own design.

CREATE TABLE notification_sent (
    event text NOT NULL CONSTRAINT notification_sent_event_check CHECK (event IN
        ('mapping-refusals', 'parked', 'run-refusals', 'connection-down')),
    key text NOT NULL CONSTRAINT notification_sent_key_check CHECK (key <> ''),
    sent_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (event, key)
);

COMMENT ON TABLE notification_sent IS 'Each notification every destination took, by event and what it reports. Our own design.';
