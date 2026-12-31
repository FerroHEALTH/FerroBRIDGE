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
