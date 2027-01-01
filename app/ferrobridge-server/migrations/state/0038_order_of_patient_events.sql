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
