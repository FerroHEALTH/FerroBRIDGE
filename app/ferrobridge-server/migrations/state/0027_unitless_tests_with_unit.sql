-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- How often each test of unitless_test came with a unit
-- (docs/architecture.md section 7, "The state store").
--
-- A test that nearly always comes with one has a unit, so somebody forgot it
-- once, and it does not belong in tests_without_unit.
--
-- No specification governs this: our own design.

ALTER TABLE unitless_test ADD COLUMN with_unit bigint NOT NULL DEFAULT 0;

COMMENT ON COLUMN unitless_test.with_unit IS 'The messages in which the test came with a unit since the bridge counts them.';
