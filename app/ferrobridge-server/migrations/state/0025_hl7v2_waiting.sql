-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- The HL7 v2 messages that wait for their patient (docs/architecture.md
-- section 7, "The failures queue").
--
-- hl7v2_waiting holds a message whose patient is not registered yet, beside
-- its failure, which is what a person sees. The message and the number of the
-- patient are sealed under a [state.seal] key. patient is a keyed digest of
-- the number with its identifier system: it groups the messages of one
-- patient, which are taken up in the order they were made. A row is deleted
-- once its message is stored, dismissed or out of time (GDPR Art 5(1)(c) and
-- (e)); the failure stays.
--
-- No specification governs what a receiver keeps: our own design.

CREATE TABLE hl7v2_waiting (
    failure_id bigint PRIMARY KEY REFERENCES failure ON DELETE CASCADE,
    patient bytea NOT NULL CONSTRAINT hl7v2_waiting_patient_check CHECK (octet_length(patient) = 32),
    -- The sealed number with its system, the sealed message, and their key.
    number bytea NOT NULL,
    body bytea NOT NULL,
    key_id text NOT NULL,
    -- The address the message came from, for its audit record.
    peer text,
    -- MSH-7, or the arrival of a message that names no instant.
    made_at timestamptz NOT NULL,
    received_at timestamptz NOT NULL DEFAULT now(),
    attempts integer NOT NULL DEFAULT 0 CONSTRAINT hl7v2_waiting_attempts_check CHECK (attempts >= 0),
    next_at timestamptz NOT NULL,
    -- Refused for another reason than its patient: a person decides, and the
    -- later messages of the patient go on.
    parked boolean NOT NULL DEFAULT false,
    -- The replica taking it up, and until when; both null otherwise.
    holder uuid,
    leased_until timestamptz,
    CONSTRAINT hl7v2_waiting_held_check CHECK ((holder IS NULL) = (leased_until IS NULL))
);

CREATE INDEX hl7v2_waiting_due ON hl7v2_waiting (next_at) WHERE NOT parked;
CREATE INDEX hl7v2_waiting_order ON hl7v2_waiting (patient, made_at, received_at, failure_id)
    WHERE NOT parked;
CREATE INDEX hl7v2_waiting_received ON hl7v2_waiting (received_at);

COMMENT ON TABLE hl7v2_waiting IS 'The sealed HL7 v2 messages whose patient is not registered yet, claimed with SKIP LOCKED under a lease, one patient''s in the order they were made. Our own design.';
