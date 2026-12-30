-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- An operator says that a number which names another person is of one patient
-- (docs/architecture.md section 7, "The failures queue").
--
-- No specification governs a failures queue: our own design.

ALTER TABLE failure_history DROP CONSTRAINT failure_history_kind_check;
ALTER TABLE failure_history ADD CONSTRAINT failure_history_kind_check CHECK (kind IN
    ('refused', 'retry-requested', 'resolved', 'assigned', 'dismissed', 'noted', 'not-seen',
     'names-an-allergen', 'says-there-is-none', 'same-patient'));
