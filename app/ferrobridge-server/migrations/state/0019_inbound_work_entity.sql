-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- inbound_work_entity finds the registration of a patient by the identifier
-- alone, whichever source it came from: the HL7 v2 face asks for it when the
-- identity source does not know a patient yet (docs/architecture.md section 7,
-- "The HL7 v2 face"). No specification governs the storage: our own design.

CREATE INDEX inbound_work_entity ON inbound_work (entity_key);
