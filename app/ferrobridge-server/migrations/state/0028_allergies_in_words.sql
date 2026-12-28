-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- What a person answers about an allergy that came in words
-- (docs/architecture.md section 7, "The failures queue").
--
-- failure.asked holds the compositions an entry on such words asks about, one
-- for each patient who had them since the entry opened. failure_history takes
-- the two answers. The words stay in the CDR and enter no table.
--
-- No specification governs a failures queue: our own design.

ALTER TABLE failure ADD COLUMN asked text[] NOT NULL DEFAULT '{}';

COMMENT ON COLUMN failure.asked IS 'The compositions an entry on an allergy in words asks about, by id.';

ALTER TABLE failure_history DROP CONSTRAINT failure_history_kind_check;
ALTER TABLE failure_history ADD CONSTRAINT failure_history_kind_check CHECK (kind IN
    ('refused', 'retry-requested', 'resolved', 'assigned', 'dismissed', 'noted', 'not-seen',
     'names-an-allergen', 'says-there-is-none'));
