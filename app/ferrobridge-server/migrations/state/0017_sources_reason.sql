-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- inbound_source_version takes the reason its committer gave
-- (docs/architecture.md section 7, "The state store"). A version written
-- before reasons were asked for has none. No specification governs a bridge's
-- source registry: our own design.

ALTER TABLE inbound_source_version ADD COLUMN reason text
    CONSTRAINT inbound_source_version_reason_check CHECK (reason <> '');
