-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- The order of the events that wait (docs/architecture.md section 7, "The
-- inbound intake").
--
-- The body of an event is sealed, so the number a merge goes into is kept
-- beside it while the event waits: a merge that ends a patient waits for the
-- earlier merges into that patient. It is cleared with the body. The events
-- that wait are read for every item, so an index holds those alone.
--
-- An operator who dismisses the question whose a number is says nothing of what the
-- bridge received before. A merge into the number that names nobody waits for a
-- person then, and so does an update that leaves out the name or the birth date,
-- until an update of the number is applied.
--
-- No specification governs the storage: our own design.

ALTER TABLE inbound_event ADD COLUMN survivor text;
ALTER TABLE inbound_work ADD COLUMN question_dismissed_at timestamptz;
ALTER TABLE inbound_work ADD COLUMN is_in_doubt boolean NOT NULL DEFAULT false;

CREATE INDEX inbound_event_survivor ON inbound_event (tenant, survivor)
    WHERE survivor IS NOT NULL;
CREATE INDEX inbound_event_waiting ON inbound_event (source_id, tenant, entity_key, id)
    WHERE body IS NOT NULL;
-- A merge that waits for an answer about a number is woken by it.
CREATE INDEX inbound_work_in_question ON inbound_work (entity_key)
    WHERE state = 'pending' AND park_reason = 'merge-number-in-question';
CREATE INDEX inbound_work_dismissed ON inbound_work (entity_key)
    WHERE question_dismissed_at IS NOT NULL;
