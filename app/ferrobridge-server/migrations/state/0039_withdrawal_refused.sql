-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- notification_sent takes the event withdrawal-refused: a message was refused after which a result
-- that its laboratory withdrew can still stand in the record. No specification governs
-- notifications: our own design.

ALTER TABLE notification_sent DROP CONSTRAINT notification_sent_event_check;
ALTER TABLE notification_sent ADD CONSTRAINT notification_sent_event_check CHECK (event IN
    ('mapping-refusals', 'parked', 'run-refusals', 'connection-down', 'withdrawal-refused'));
