-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- The tests each MLLP source sent a number of without a unit
-- (docs/architecture.md section 7, "The state store").
--
-- A person names those that have no unit in the source's document
-- (tests_without_unit), and this is where they find them. A row holds the code
-- and the coding system of OBX-3, never a name, a value or a patient. The
-- bridge keeps the 500 tests of a source it saw last.
--
-- No specification governs this: our own design.

CREATE TABLE unitless_test (
    source_id uuid REFERENCES inbound_source ON DELETE CASCADE,
    -- OBX-3.3, empty when the sender writes none.
    system text CONSTRAINT unitless_test_system_check CHECK (char_length(system) <= 200),
    code text CONSTRAINT unitless_test_code_check CHECK (char_length(code) BETWEEN 1 AND 200),
    messages bigint NOT NULL DEFAULT 1,
    first_seen timestamptz NOT NULL DEFAULT now(),
    last_seen timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (source_id, system, code)
);

COMMENT ON TABLE unitless_test IS 'The tests each MLLP source sent a number of without a unit, by code and coding system. Our own design.';
