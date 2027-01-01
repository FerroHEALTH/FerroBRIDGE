-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- The order of the events of a patient (docs/architecture.md section 7, "The inbound intake").
--
-- No specification governs an inbound intake: our own design.

-- Whether an operator dismissed a message that stood before this merge, about the number that
-- ends. The merge is then applied only when a person decides about it.
ALTER TABLE inbound_event ADD COLUMN is_behind_discarded boolean NOT NULL DEFAULT false;

-- When the bridge itself found that the patient changed, for an item that no event of its source
-- moved since. NULL for an item whose event says when it came, and for one of an earlier release.
ALTER TABLE inbound_work ADD COLUMN marked_at timestamptz;

-- When this update was applied while a person is asked about one that stands before it, NULL when
-- it was not. It keeps its record until that one is answered, and is applied again after it.
ALTER TABLE inbound_event ADD COLUMN passed_at timestamptz;

-- Whether the record says that the patient died, so that the entry and the notification can say
-- that a death waits. It stays when the record is cleared because it waited too long, until the entry
-- is settled. An event of an earlier release does not say so.
ALTER TABLE inbound_event ADD COLUMN says_death boolean NOT NULL DEFAULT false;

-- When the bridge cleared a message with which a person was asked whose the number is, and nobody had
-- said so yet. Nothing tells any more whom it was about, so no event closes that question: NULL again
-- once an operator dismissed it.
ALTER TABLE inbound_work ADD COLUMN question_cleared_at timestamptz;

-- When an operator dismissed the question whose the number is. The person it was about can still be
-- sent under the number, so what does not name its patient surely is held under it, until an operator
-- says that the number has one patient: NULL then. NULL for a question that an earlier release had
-- dismissed.
ALTER TABLE inbound_work ADD COLUMN told_apart_at timestamptz;
CREATE INDEX inbound_work_told_apart ON inbound_work (entity_key)
    WHERE told_apart_at IS NOT NULL;

-- An operator says that the number of a dismissed question has one patient.
ALTER TABLE failure_history DROP CONSTRAINT failure_history_kind_check;
ALTER TABLE failure_history ADD CONSTRAINT failure_history_kind_check CHECK (kind IN
    ('refused', 'retry-requested', 'resolved', 'assigned', 'dismissed', 'noted', 'not-seen',
     'names-an-allergen', 'says-there-is-none', 'same-patient', 'has-one-patient'));
