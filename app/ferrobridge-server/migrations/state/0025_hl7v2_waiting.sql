-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- The HL7 v2 messages that wait for their patient (docs/architecture.md
-- section 7, "The failures queue").
--
-- hl7v2_waiting holds a message whose patient the index does not know, beside
-- its failure, which is what a person sees. The message and the number of the
-- patient are sealed under a [state.seal] key. Everything a message is found by
-- is a keyed digest, so a later message is held against it unopened. A row is
-- deleted once its message is stored, taken out, dismissed or out of time
-- (GDPR Art 5(1)(c) and (e)); the failure stays.
--
-- No specification governs what a receiver keeps: our own design.

CREATE TABLE hl7v2_waiting (
    failure_id bigint PRIMARY KEY REFERENCES failure ON DELETE CASCADE,
    -- The sending application and facility, as the route names them.
    sender text NOT NULL,
    -- The digest of the number the index is asked for, as patient_number has it.
    patient bytea NOT NULL CONSTRAINT hl7v2_waiting_patient_check CHECK (octet_length(patient) = 32),
    -- The digests of the patient numbers as the message writes them, of its order,
    -- document and vaccination numbers, and of each result, document or
    -- vaccination under such a number; whether each of these has a number.
    persons bytea[] NOT NULL,
    numbers bytea[] NOT NULL,
    things bytea[] NOT NULL,
    is_numbered boolean NOT NULL,
    -- The sealed number with its system, the sealed message, and their key.
    number bytea NOT NULL,
    body bytea NOT NULL,
    key_id text NOT NULL,
    -- The address the message came from, for its audit record.
    peer text,
    -- MSH-7, or the arrival of a message that names no instant.
    made_at timestamptz NOT NULL,
    received_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL,
    attempts integer NOT NULL DEFAULT 0 CONSTRAINT hl7v2_waiting_attempts_check CHECK (attempts >= 0),
    next_at timestamptz NOT NULL,
    -- Why a person decides, null while the message waits.
    held_for text CONSTRAINT hl7v2_waiting_held_for_check CHECK (held_for IN ('person', 'refused', 'changed')),
    -- A person said that the patient the index knows is the one of the message.
    is_confirmed boolean NOT NULL DEFAULT false,
    -- The replica taking it up, and until when; both null otherwise.
    holder uuid,
    leased_until timestamptz,
    CONSTRAINT hl7v2_waiting_held_check CHECK ((holder IS NULL) = (leased_until IS NULL))
);

CREATE INDEX hl7v2_waiting_due ON hl7v2_waiting (next_at) WHERE held_for IS NULL;
CREATE INDEX hl7v2_waiting_patient ON hl7v2_waiting (patient);
CREATE INDEX hl7v2_waiting_expires ON hl7v2_waiting (expires_at);

COMMENT ON TABLE hl7v2_waiting IS 'The sealed HL7 v2 messages whose patient the index does not know, claimed with SKIP LOCKED under a lease. Our own design.';
