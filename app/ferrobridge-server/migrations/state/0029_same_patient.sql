-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- An operator says that a number which names another person is of one patient
-- (docs/architecture.md section 7, "The failures queue"). What is said of a message
-- is kept with the patient event it hands on.
--
-- No specification governs a failures queue: our own design.

ALTER TABLE failure_history DROP CONSTRAINT failure_history_kind_check;
ALTER TABLE failure_history ADD CONSTRAINT failure_history_kind_check CHECK (kind IN
    ('refused', 'retry-requested', 'resolved', 'assigned', 'dismissed', 'noted', 'not-seen',
     'names-an-allergen', 'says-there-is-none', 'same-patient'));

ALTER TABLE inbound_event ADD COLUMN same_patient boolean NOT NULL DEFAULT false;

-- The keyed digest of the number and the two people a refused message is about, so the same
-- question is known when its sender makes the message anew.
ALTER TABLE failure ADD COLUMN people text;
-- When a message that was not this one was taken by what was said of this one.
ALTER TABLE failure ADD COLUMN people_used_at timestamptz;
CREATE INDEX failure_people ON failure (people) WHERE people IS NOT NULL;
