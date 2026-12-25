-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- Under which patient number each composition came in (docs/architecture.md
-- section 9, "The patient's number").
--
-- After a merge of two persons in the patient index is undone, somebody has to
-- find the compositions that came in meanwhile under the other person's
-- number. patient_number holds each number once, sealed under a
-- [state.numbers] key, and composition_number names the ones a composition
-- came under. A row goes with its composition, and a number with its last
-- composition (GDPR Art 5(1)(c) and (e)).
--
-- No specification governs the storage: our own design.

CREATE TABLE patient_number (
    -- The assigning authority of the number, its Identifier.system.
    system text NOT NULL,
    number_hmac bytea NOT NULL,
    key_id text NOT NULL,
    number_sealed bytea NOT NULL,
    PRIMARY KEY (system, number_hmac)
);

CREATE TABLE composition_number (
    versioned_object_uid text NOT NULL,
    system text NOT NULL,
    number_hmac bytea NOT NULL,
    ehr_id text NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (versioned_object_uid, system, number_hmac),
    -- No cascade: a number goes only once no composition names it.
    CONSTRAINT composition_number_number_fkey FOREIGN KEY (system, number_hmac)
        REFERENCES patient_number
);

CREATE INDEX composition_number_number ON composition_number (system, number_hmac);
CREATE INDEX composition_number_ehr ON composition_number (ehr_id);

COMMENT ON TABLE patient_number IS 'Each patient number a composition came in under, sealed, found again by its HMAC. No specification governs the storage: our own design.';
COMMENT ON TABLE composition_number IS 'The patient numbers each composition came in under. No specification governs the storage: our own design.';
