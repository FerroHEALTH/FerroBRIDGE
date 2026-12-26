-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- placed holds what an earlier HL7 v2 message told of, by the number its sender
-- gave it, so a later message changes the one composition
-- (docs/architecture.md section 7, "The HL7 v2 face"). The kind says what the
-- number names, such as the visit of a visit number (PV1-19). The number is stored
-- as its HMAC-SHA-256 under the [state.seal] lookup key, framed with who issued
-- it. The state names the resource it was stored as, whose binding names the
-- composition by its versioned_object_uid, and holds digests and times: when
-- messages were made and, for a visit, when they say it began, moved and ended. For
-- the death of a patient it holds who states it (the digest of a visit, or another
-- message), when, the time of the death, the death the patient index was last given,
-- and the names of the details that index was given. It holds no number, no name, no
-- birth date and no sex.
--
-- No specification governs the storage: our own design.

CREATE TABLE placed (
    kind text NOT NULL,
    number_hmac bytea NOT NULL CONSTRAINT placed_number_hmac_check
        CHECK (octet_length(number_hmac) = 32),
    -- Moved on by every write, which names the revision it read.
    revision bigint NOT NULL CONSTRAINT placed_revision_check CHECK (revision > 0),
    state jsonb NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (kind, number_hmac)
);

COMMENT ON TABLE placed IS 'What each number of a sender was stored as and which message last set it, keyed by the HMAC of the number and its issuer. No specification governs the storage: our own design.';
