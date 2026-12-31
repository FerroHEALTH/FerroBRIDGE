-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- The patient index keeps a registration of another person for a data steward, and the bridge
-- sends it again until that is answered (docs/architecture.md section 7).
--
-- No specification governs an inbound intake: our own design.

-- Since when the patient index keeps the message that is next, NULL when it keeps none.
ALTER TABLE inbound_work ADD COLUMN index_asked_at timestamptz;
-- When a parked item is tried again by itself, NULL for never.
ALTER TABLE inbound_work ADD COLUMN looks_again_at timestamptz;
CREATE INDEX inbound_work_looks_again ON inbound_work (looks_again_at)
    WHERE looks_again_at IS NOT NULL;

-- Whether the message of the event was refused, and the event only has it asked whose the number is.
ALTER TABLE inbound_event ADD COLUMN asks_only boolean NOT NULL DEFAULT false;

-- Whether somebody is asked whose a number is.
CREATE INDEX failure_inbound_entity ON failure (inbound_entity)
    WHERE inbound_entity IS NOT NULL;
