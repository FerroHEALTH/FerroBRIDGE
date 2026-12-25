-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- failure_order serves the failures queue in the order it is shown: a death
-- that is not known, or may not be true, first, then the newest
-- (docs/architecture.md section 7, "The failures queue"). It takes the place
-- of failure_seen, which ordered by time alone. No specification governs the
-- queue: our own design.

CREATE INDEX failure_order
    ON failure ((reason_code IN ('death-not-in-index', 'visit-death-unclear')) DESC, last_seen DESC, id DESC);

DROP INDEX failure_seen;
