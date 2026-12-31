-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- A registration that states the last day of its patient number, which is over, is one an
-- operator looks at (docs/architecture.md section 7, "Patients to look at"): a mistyped last day
-- parks nothing.
--
-- No specification governs this: our own design.

ALTER TABLE index_notice DROP CONSTRAINT index_notice_kind_check;
ALTER TABLE index_notice ADD CONSTRAINT index_notice_kind_check
    CHECK (kind IN ('given-name', 'birth-date', 'patient', 'number', 'link', 'last-day'));
