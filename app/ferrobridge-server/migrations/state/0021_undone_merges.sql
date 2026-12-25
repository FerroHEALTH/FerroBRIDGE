-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- What a person decides after two patients were separated again
-- (docs/architecture.md section 9, "After an undone merge").
--
-- The failures queue takes the lane patient-record, a composition that stands
-- in the record of another person, and the state needs-decision. Such a
-- failure names the composition and its EHR by id, never a patient number.
--
-- composition_move holds a move from the moment it may reach the CDR until it
-- is finished, so one that stops halfway goes on where it stopped. The
-- contribution uid is chosen before the copy is sent, so a copy whose answer
-- was lost is found again and never made twice.
--
-- No specification governs either: our own design.

ALTER TABLE failure DROP CONSTRAINT failure_lane_check;
ALTER TABLE failure ADD CONSTRAINT failure_lane_check CHECK (lane IN
    ('omop-etl', 'fhir-facade', 'hl7v2', 'change-feed', 'inbound', 'patient-record'));
ALTER TABLE failure DROP CONSTRAINT failure_state_check;
ALTER TABLE failure ADD CONSTRAINT failure_state_check CHECK (state IN
    ('needs-mapping-change', 'waiting-to-retry', 'parked', 'needs-decision', 'resolved',
     'dismissed'));

CREATE INDEX failure_composition ON failure (composition)
    WHERE lane = 'patient-record' AND state NOT IN ('resolved', 'dismissed');

CREATE TABLE composition_move (
    -- The version container the composition leaves.
    versioned_object_uid text PRIMARY KEY,
    from_ehr_id text NOT NULL,
    to_ehr_id text NOT NULL,
    -- The CONTRIBUTION the copy is committed in.
    contribution_uid text NOT NULL,
    -- The version that was copied.
    copied_version text NOT NULL,
    -- The version the copy has, once the CDR holds it.
    moved_version text,
    started_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT composition_move_ehrs_check CHECK (from_ehr_id <> to_ehr_id)
);

COMMENT ON TABLE composition_move IS 'Each composition that is on its way to the record of the person it belongs to, until the move is finished. No specification governs the storage: our own design.';
