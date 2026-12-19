-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- The failures queue (docs/architecture.md section 7, "The failures queue").
--
-- failure holds one row per record a lane could not map or deliver, once per
-- lane and record_key, the lane's own name for the record. A lane writes it
-- in the transaction that parks or settles its own row, so the queue and the
-- lane never disagree. A change-feed failure points at its dead letter and
-- an inbound one at its work item, and goes with them. failure_history keeps
-- each step: a refusal, an operator's retry, assignment, dismissal or note,
-- and the resolution. The rows name records by id alone and never carry a
-- clinical value. The grants of 0012 reach both tables through its default
-- privileges.
--
-- No specification governs a failures queue: our own design.

CREATE TABLE failure (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    lane text NOT NULL CONSTRAINT failure_lane_check
        CHECK (lane IN ('omop-etl', 'fhir-facade', 'hl7v2', 'change-feed', 'inbound')),
    record_key text NOT NULL CONSTRAINT failure_record_key_check CHECK (record_key <> ''),
    -- The record by id, as the console shows it.
    record text NOT NULL,
    -- A fixed code of the kind of failure, and the lane's words.
    reason_code text NOT NULL,
    reason text NOT NULL,
    mapping text,
    -- Where it failed, as far as the lane knows.
    cdm_table text,
    cdm_column text,
    element text,
    composition text,
    -- The OMOP ETL run that refused the record last.
    run text,
    dead_letter_id bigint REFERENCES dead_letter ON DELETE CASCADE,
    inbound_source uuid,
    inbound_tenant text,
    inbound_entity text,
    first_seen timestamptz NOT NULL DEFAULT now(),
    last_seen timestamptz NOT NULL DEFAULT now(),
    tries integer NOT NULL DEFAULT 1 CONSTRAINT failure_tries_check CHECK (tries > 0),
    state text NOT NULL CONSTRAINT failure_state_check CHECK (state IN
        ('needs-mapping-change', 'waiting-to-retry', 'parked', 'resolved', 'dismissed')),
    -- The subject of the operator's token the failure is assigned to.
    assignee text,
    CONSTRAINT failure_record_key UNIQUE (lane, record_key),
    CONSTRAINT failure_dead_letter_key UNIQUE (dead_letter_id),
    CONSTRAINT failure_inbound_fkey FOREIGN KEY (inbound_source, inbound_tenant, inbound_entity)
        REFERENCES inbound_work ON DELETE CASCADE,
    CONSTRAINT failure_link_check CHECK (
        (lane = 'change-feed') = (dead_letter_id IS NOT NULL)
        AND (lane = 'inbound') = (inbound_source IS NOT NULL)
        AND (inbound_source IS NULL) = (inbound_tenant IS NULL)
        AND (inbound_source IS NULL) = (inbound_entity IS NULL)
    )
);

CREATE INDEX failure_seen ON failure (last_seen DESC, id DESC);
CREATE INDEX failure_open ON failure (lane, reason) WHERE state NOT IN ('resolved', 'dismissed');

COMMENT ON TABLE failure IS 'One row per record a lane could not map or deliver, written with the lane''s own row. Our own design.';

CREATE TABLE failure_history (
    failure_id bigint REFERENCES failure ON DELETE CASCADE,
    seq bigint GENERATED ALWAYS AS IDENTITY,
    at timestamptz NOT NULL DEFAULT now(),
    kind text NOT NULL CONSTRAINT failure_history_kind_check CHECK (kind IN
        ('refused', 'retry-requested', 'resolved', 'assigned', 'dismissed', 'noted')),
    -- The subject of the operator's token, for an operator's step.
    actor text,
    -- The reason, the note or the assignee.
    detail text,
    PRIMARY KEY (failure_id, seq)
);

COMMENT ON TABLE failure_history IS 'Each step of a failure: a refusal, an operator''s action and the resolution. Our own design.';
