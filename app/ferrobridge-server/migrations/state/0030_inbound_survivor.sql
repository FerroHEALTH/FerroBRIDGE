-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- Into whom a merge goes (docs/architecture.md section 7, "The inbound
-- intake").
--
-- The body of an event is sealed, so the number a merge goes into is kept
-- beside it while the event waits: a merge that ends a patient waits for the
-- earlier merges into that patient. It is cleared with the body.
--
-- No specification governs the storage: our own design.

ALTER TABLE inbound_event ADD COLUMN survivor text;

CREATE INDEX inbound_event_survivor ON inbound_event (tenant, survivor)
    WHERE survivor IS NOT NULL;
