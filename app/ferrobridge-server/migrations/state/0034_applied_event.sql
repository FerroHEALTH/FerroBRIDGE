-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- The entry of a merge says when something about the number it goes into was applied after
-- the merge was sent, since that number can be somebody else's by then
-- (docs/architecture.md section 7).
--
-- No specification governs an inbound intake: our own design.

-- The newest event that was applied, NULL for none and for an item last applied by an
-- earlier release.
ALTER TABLE inbound_work ADD COLUMN applied_event_id uuid;
