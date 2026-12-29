-- SPDX-FileCopyrightText: Cadasto B.V.
-- SPDX-License-Identifier: BUSL-1.1

-- What a person is asked of an allergy that came in words, and the two answers
-- (docs/architecture.md section 7, "The failures queue").
--
-- The question and its answer stand on the allergy of the patient (placed). An
-- entry of the failures queue keeps no list of the patients it asks about:
-- allergies_in_words reads them from there, so a patient who came while the entry
-- was closed is on it, and one who was erased or whose allergy changed is not.
-- The words stay in the CDR and enter no table.
--
-- No specification governs a failures queue: our own design.

ALTER TABLE failure_history DROP CONSTRAINT failure_history_kind_check;
ALTER TABLE failure_history ADD CONSTRAINT failure_history_kind_check CHECK (kind IN
    ('refused', 'retry-requested', 'resolved', 'assigned', 'dismissed', 'noted', 'not-seen',
     'names-an-allergen', 'says-there-is-none'));

CREATE INDEX placed_allergies ON placed USING gin (state jsonb_path_ops) WHERE kind = 'allergies';

CREATE FUNCTION allergies_in_words(entry text)
    RETURNS TABLE (resource text, composition text, ehr text, sender text, allergen text,
        says text, stated_at timestamptz)
    LANGUAGE sql STABLE PARALLEL SAFE
    BEGIN ATOMIC
        SELECT b.internal_id, b.binding ->> 'versioned_object_uid', b.binding ->> 'ehr_id',
            one.allergy ->> 'sender', one.allergy ->> 'allergen', one.allergy ->> 'answered',
            p.updated_at
        FROM (SELECT CASE
                WHEN entry LIKE 'allergy/%/allergy-stored-in-words' THEN jsonb_build_object(
                    'sender', split_part(entry, '/', 2), 'allergen', split_part(entry, '/', 3))
                WHEN entry LIKE 'allergy/%/allergy-in-words-beside-another' THEN
                    jsonb_build_object('resource', split_part(entry, '/', 2))
            END) AS meant (allergy)
        JOIN placed p ON p.kind = 'allergies'
            AND p.state @> jsonb_build_object('allergies', jsonb_build_array(meant.allergy))
        CROSS JOIN LATERAL jsonb_array_elements(p.state -> 'allergies') AS one (allergy)
        JOIN composition_binding b ON b.resource_type = 'AllergyIntolerance'
            AND b.internal_id = one.allergy ->> 'resource'
        WHERE one.allergy @> meant.allergy
            AND NOT COALESCE((one.allergy ->> 'is_known')::boolean, false);
    END;

COMMENT ON FUNCTION allergies_in_words IS 'The allergies in words an entry of the failures queue asks about, by its record_key, each with what a person said of it. Our own design.';

-- An entry on the words of a sender named one patient and told to dismiss it.
UPDATE failure SET composition = NULL,
    reason = split_part(reason, ': this is stored as an allergy', 1)
        || ': this is stored as an allergy, and its allergen is in words: read it in the application that shows the record, and answer in the console what it says'
    WHERE lane = 'hl7v2' AND reason_code = 'allergy-stored-in-words';

-- An entry on one patient with several allergies in words becomes one for each.
WITH asked AS (
    INSERT INTO failure (lane, record_key, record, reason_code, reason, mapping, composition,
        first_seen, last_seen, tries, state, assignee)
    SELECT DISTINCT ON (b.internal_id) f.lane,
        'allergy/' || b.internal_id || '/allergy-in-words-beside-another', f.record,
        f.reason_code, split_part(f.reason, ', and its allergen is in words', 1)
            || ', and its allergen is in words: read it in the application that shows the record, and answer in the console what it says',
        f.mapping, named.composition, f.first_seen, f.last_seen, f.tries, f.state, f.assignee
    FROM failure f
    CROSS JOIN LATERAL regexp_split_to_table(
        split_part(f.reason, 'each of these compositions: ', 2), ', ') AS named (composition)
    JOIN composition_binding b ON b.binding ->> 'versioned_object_uid' = named.composition
        AND b.resource_type = 'AllergyIntolerance'
    WHERE f.lane = 'hl7v2' AND f.reason_code = 'allergy-in-words-beside-another'
        AND f.state NOT IN ('resolved', 'dismissed')
    ORDER BY b.internal_id, f.last_seen DESC
    RETURNING id, reason)
INSERT INTO failure_history (failure_id, kind, detail) SELECT id, 'refused', reason FROM asked;

DELETE FROM failure WHERE lane = 'hl7v2' AND reason_code = 'allergy-in-words-beside-another'
    AND state NOT IN ('resolved', 'dismissed')
    AND strpos(reason, 'each of these compositions: ') > 0;

-- One whose allergies were all deleted, changed or erased asks nothing any more. The words of a
-- sender are over only where the rows say so by themselves, not where the function above finds
-- nothing: another allergy of the same sender reads, so the key is spelled as the rows are, and
-- each one with these words was deleted by its sender or has a code that is known. An entry
-- nothing is sure of stays open.
WITH told AS MATERIALIZED (
    SELECT one.allergy ->> 'sender' AS sender, one.allergy ->> 'allergen' AS allergen,
        bool_and(one.allergy @> '{"resource": null}' OR one.allergy @> '{"is_known": true}')
            AS is_over
    FROM placed p CROSS JOIN LATERAL jsonb_array_elements(p.state -> 'allergies') AS one (allergy)
    WHERE p.kind = 'allergies'
    GROUP BY 1, 2),
done AS (
    UPDATE failure f SET state = 'resolved'
    WHERE f.lane = 'hl7v2' AND f.reason_code = 'allergy-stored-in-words'
        AND f.state NOT IN ('resolved', 'dismissed')
        AND EXISTS (SELECT 1 FROM told WHERE told.sender = split_part(f.record_key, '/', 2)
            AND told.allergen IS NOT NULL)
        AND NOT EXISTS (SELECT 1 FROM told WHERE told.sender = split_part(f.record_key, '/', 2)
            AND told.allergen = split_part(f.record_key, '/', 3) AND told.is_over IS NOT TRUE)
        AND NOT EXISTS (SELECT 1 FROM allergies_in_words(f.record_key))
    RETURNING f.id)
INSERT INTO failure_history (failure_id, kind, detail)
SELECT id, 'resolved', 'no patient has these words any more' FROM done;
