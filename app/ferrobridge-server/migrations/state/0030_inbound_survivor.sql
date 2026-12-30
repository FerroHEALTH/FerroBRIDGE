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
-- No specification governs the storage: our own design.

ALTER TABLE inbound_event ADD COLUMN survivor text;

CREATE INDEX inbound_event_survivor ON inbound_event (tenant, survivor)
    WHERE survivor IS NOT NULL;
CREATE INDEX inbound_event_waiting ON inbound_event (source_id, tenant, entity_key, id)
    WHERE body IS NOT NULL;
-- A merge that waits for an answer about a number is woken by it.
CREATE INDEX inbound_work_in_question ON inbound_work (source_id)
    WHERE state = 'pending' AND park_reason = 'merge-number-in-question';
