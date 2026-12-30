-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- What an operator looks at of a patient who was registered
-- (docs/architecture.md section 7, "Patients to look at").
--
-- One row for each patient event's patient and kind: the given name or the
-- birth date differs from what the identity source had, or the identity source
-- answered the feed with a warning. A row holds no value, and goes with its
-- work item, so with an erasure of the patient.
--
-- No specification governs this: our own design.

CREATE TABLE index_notice (
    source_id uuid,
    tenant text,
    entity_key text,
    kind text CONSTRAINT index_notice_kind_check
        CHECK (kind IN ('given-name', 'birth-date', 'patient', 'number', 'link')),
    -- When a change was last seen; for a number or a link, since when it is not kept.
    seen_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (source_id, tenant, entity_key, kind),
    FOREIGN KEY (source_id, tenant, entity_key) REFERENCES inbound_work ON DELETE CASCADE
);

CREATE INDEX index_notice_newest ON index_notice (kind, seen_at DESC);

COMMENT ON TABLE index_notice IS 'What an operator looks at of a registered patient, by kind and without a value. Our own design.';
