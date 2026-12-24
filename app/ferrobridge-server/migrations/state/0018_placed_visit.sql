-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- placed_visit holds which Encounter a visit number of an HL7 v2 sender was
-- stored as, so a later message about the visit changes the one composition
-- (docs/architecture.md section 7, "The HL7 v2 face"). The visit number is
-- stored as its HMAC-SHA-256 under the [state.seal] lookup key, framed with
-- who issued it. The state holds the times messages were recorded at and no
-- number, no patient, no place and no other value of a message.
--
-- No specification governs the storage: our own design.

CREATE TABLE placed_visit (
    visit_hmac bytea PRIMARY KEY CONSTRAINT placed_visit_visit_hmac_check
        CHECK (octet_length(visit_hmac) = 32),
    -- Moved on by every write, which names the revision it read.
    revision bigint NOT NULL CONSTRAINT placed_visit_revision_check CHECK (revision > 0),
    state jsonb NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now()
);

COMMENT ON TABLE placed_visit IS 'The Encounter each visit number was stored as and which message last set each part of it, keyed by the HMAC of the number and its issuer. No specification governs the storage: our own design.';
