-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- An operator who retries a merge that is compared with nobody says that they compared its two
-- numbers, as its entry showed them (docs/architecture.md section 7).
--
-- No specification governs an inbound intake: our own design.

-- How often something about the patient of this item was applied, or one who differs was sent to
-- the patient index. A confirmation given for an earlier count does not hold.
ALTER TABLE inbound_work ADD COLUMN changes bigint NOT NULL DEFAULT 0;

-- Whether the patient that a merge goes into is compared with the patient index: its message names
-- them by a given name and a birth date, and the index offers a patient search. False for what an
-- earlier release stored, so an operator is asked.
ALTER TABLE inbound_event ADD COLUMN is_compared boolean NOT NULL DEFAULT false;
