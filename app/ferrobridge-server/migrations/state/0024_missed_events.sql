-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- What a reader of the reference CDR's feed missed (docs/architecture.md
-- section 7, "The state store").
--
-- The CDR removes old events, and tells a reader that had not read one of them
-- so with a 410. reader_handled holds the latest commit instant among the
-- events a reader finished in each outbox, from which the record is then read
-- again. feed_gap holds one row per 410 and how far making up for it came, so
-- a restart and another replica go on where it stopped: first the versions
-- committed since (read_to, finished), then the compositions the consumer
-- holds (held_after). The CDR is told to go on once both are done, and
-- closed_at says it was. Every write is fenced by the reader's lane lease.
--
-- No specification governs the change feed: our own design.

CREATE TABLE reader_handled (
    reader text NOT NULL,
    domain text NOT NULL CONSTRAINT reader_handled_domain_check
        CHECK (domain IN ('clinical', 'party')),
    committed_at timestamptz NOT NULL,
    PRIMARY KEY (reader, domain)
);

COMMENT ON TABLE reader_handled IS 'The latest commit instant among the events each reader of the reference CDR''s feed finished. Our own design.';

CREATE TABLE feed_gap (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    reader text NOT NULL,
    domain text NOT NULL CONSTRAINT feed_gap_domain_check
        CHECK (domain IN ('clinical', 'party')),
    -- The highest sequence number the CDR removed.
    pruned_through bigint NOT NULL CONSTRAINT feed_gap_pruned_check CHECK (pruned_through >= 0),
    -- The instant the record is read from, RFC 3339; NULL reads it whole.
    since text,
    found_at timestamptz NOT NULL DEFAULT now(),
    -- The last version read again: its commit instant as the CDR wrote it and
    -- the version uids finished at that instant.
    read_to text,
    finished text[] NOT NULL DEFAULT '{}',
    window_read boolean NOT NULL DEFAULT false,
    -- The last page of held compositions checked, in the consumer's own words.
    held_after text,
    held_read boolean NOT NULL DEFAULT false,
    closed_at timestamptz
);

CREATE UNIQUE INDEX feed_gap_open ON feed_gap (reader, domain) WHERE closed_at IS NULL;

COMMENT ON TABLE feed_gap IS 'Each time the reference CDR removed events a reader had not read, and how far making up for them came. Our own design.';
