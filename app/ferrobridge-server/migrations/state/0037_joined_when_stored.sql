-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- Whether two patients were one when a composition was stored (docs/architecture.md section 9,
-- "After an undone merge").
--
-- A number names another person after a merge was undone, and also after it was given to the next
-- patient. Only the first leaves something in the record of the wrong person.
--
-- No specification governs the storage: our own design.

-- The digest of each pseudonym the patient had in the patient index when the composition was
-- stored, the current one and those merged into it. NULL when the index told of no merge, and
-- for a composition an earlier release stored.
ALTER TABLE composition_number ADD COLUMN joined bytea[];

-- An erased record takes its pseudonym out of these.
CREATE INDEX composition_number_joined ON composition_number USING gin (joined)
    WHERE joined IS NOT NULL;
