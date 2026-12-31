-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- A merge that names nobody in full is not applied by itself once somebody else can have the
-- number it goes into (docs/architecture.md section 7).
--
-- No specification governs an inbound intake: our own design.

-- The newest event sent to the patient index that differed from who had the number in the given
-- name or the birth date, and when it was sent. NULL for none, and for one that an earlier
-- release sent.
ALTER TABLE inbound_work
    ADD COLUMN holder_changed_event_id uuid,
    ADD COLUMN holder_changed_at timestamptz;

-- When an operator last retried this event itself. A retry of a message before it says nothing of
-- the merge that waits behind.
ALTER TABLE inbound_event ADD COLUMN retried_at timestamptz;

-- The patient domain and the number that the merge a worker applies now goes into. The merge writes
-- them before it reads what changed there, and a registration that differs reads them after it wrote
-- that, so one of the two always sees the other. Cleared when the worker gives the item back.
ALTER TABLE inbound_work
    ADD COLUMN merges_in text,
    ADD COLUMN merges_into text;
