-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- The operator action record (docs/architecture.md section 7, "The operator
-- action record").
--
-- operator_action holds one row per change an operator made through the
-- operator API and per console sign-in: when, the subject of the operator's
-- token, the action, what it acted on as the fields of its audit line, the
-- reason the operator gave, and the status it was answered with. The row is
-- written where the action is taken, beside the audit line the hospital's
-- audit repository receives. It names objects by id alone and never carries
-- a clinical value or a token. The grants of 0012 reach it through its
-- default privileges.
--
-- No specification governs the record: our own design.

CREATE TABLE operator_action (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    at timestamptz NOT NULL DEFAULT now(),
    actor text NOT NULL CONSTRAINT operator_action_actor_check CHECK (actor <> ''),
    action text NOT NULL CONSTRAINT operator_action_action_check CHECK (action <> ''),
    object text NOT NULL,
    reason text,
    status integer NOT NULL CONSTRAINT operator_action_status_check
        CHECK (status BETWEEN 100 AND 599)
);

CREATE INDEX operator_action_at ON operator_action (at);

COMMENT ON TABLE operator_action IS 'Every operator change and console sign-in, newest first by id. Our own design.';

-- operator_seen holds one row per operator who signed in to the console:
-- the subject of the token, the name it carries, the roles its issuer
-- granted (the FerroSMART groups) and the last sign-in. The console's
-- Settings list who has access from it; the roles are the issuer's, never
-- set here.

CREATE TABLE operator_seen (
    subject text PRIMARY KEY CONSTRAINT operator_seen_subject_check CHECK (subject <> ''),
    name text,
    roles text[] NOT NULL DEFAULT '{}',
    last_sign_in timestamptz NOT NULL DEFAULT now()
);

COMMENT ON TABLE operator_seen IS 'Each operator who signed in to the console, with the roles of the last token. Our own design.';
