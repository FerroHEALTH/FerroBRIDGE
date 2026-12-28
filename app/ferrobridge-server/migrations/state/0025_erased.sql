-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- What finds the rows of an erased composition, EHR or patient
-- (docs/architecture.md section 9, "The patient's number").
--
-- placed_names says for each kind of placed which ids a row names: the resources
-- it was stored as, and the EHRs a claim began to commit in. Every kind is listed: an
-- erasure finds no row of a kind that is not. A registration names nothing: it holds a
-- number of its own for a create, and nothing of the patient. A death names nothing, since it is
-- known of the patient and goes when the patient index deletes them.
--
-- No specification governs the storage: our own design (GDPR Art 17).

CREATE FUNCTION placed_names(kind text, state jsonb) RETURNS text[]
    LANGUAGE sql IMMUTABLE PARALLEL SAFE
    RETURN CASE kind
        WHEN 'visit' THEN array_remove(ARRAY[state ->> 'encounter'], NULL)
        WHEN 'death' THEN '{}'::text[]
        WHEN 'document' THEN ARRAY(SELECT one #>> '{}'
            FROM jsonb_path_query(state, '$.documents[*].reference') AS one)
        WHEN 'result' THEN ARRAY(SELECT one #>> '{}'
            FROM jsonb_path_query(state, '$.*[*].id') AS one)
        WHEN 'vaccinations' THEN ARRAY(SELECT one #>> '{}'
            FROM jsonb_path_query(state, '$.doses[*].immunization') AS one)
        WHEN 'allergies' THEN ARRAY(SELECT one #>> '{}'
            FROM jsonb_path_query(state, '$.allergies[*].resource ? (@ != null)') AS one)
        WHEN 'underway' THEN ARRAY(SELECT one #>> '{}'
            FROM jsonb_path_query(state, '$.by.ehrs[*]') AS one
            UNION SELECT one #>> '{}'
            FROM jsonb_path_query(state, '$.let_go[*].ehrs[*]') AS one)
        WHEN 'registering' THEN '{}'::text[]
        ELSE '{}'::text[]
    END;

COMMENT ON FUNCTION placed_names IS 'The ids a row of placed names, by which an erasure finds it. Our own design.';

CREATE INDEX placed_named ON placed USING gin (placed_names(kind, state));

CREATE INDEX composition_binding_container ON composition_binding
    ((binding ->> 'versioned_object_uid'));
CREATE INDEX composition_binding_ehr ON composition_binding ((binding ->> 'ehr_id'));
CREATE INDEX external_internal_internal ON external_internal (resource_type, internal_id);
CREATE INDEX resource_identifier_internal ON resource_identifier (resource_type, internal_id);
CREATE INDEX consumed_source_container ON consumed_source (versioned_object_uid);
CREATE INDEX consumed_source_ehr ON consumed_source (ehr_id);
CREATE INDEX committed_source_ehr ON committed_source (ehr_id);
CREATE INDEX person_ehr_ehr ON person_ehr (ehr_id);
CREATE INDEX inbound_event_entity ON inbound_event (source_id, tenant, entity_key);
