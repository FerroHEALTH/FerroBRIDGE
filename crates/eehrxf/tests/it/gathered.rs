// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The entries of a patient summary gathered from every composition of a
//! record, whatever its template: where each is placed, what is named and
//! not listed, and when two are one (no specification governs the gathering:
//! our own design).

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::error::Error;

use eehrxf::crosswalk::patient_summary::SOURCES;
use eehrxf::mapping::Mapping;
use eehrxf::mappings::ANNEX_X;
use eehrxf::record::{Gathered, Why, gather, lines};
use serde_json::{Value, json};

use super::eps_devices::summary_of;
use super::eps_mapped::{
    IMMUNISATIONS, IMMUNIZATIONS, administered, call, composition, order, run, section,
    section_entries, settings, summary, template,
};
use super::eps_sections::{
    ALLERGIES_CODE, APPENDECTOMY, DEVICES_CODE, HYPERTENSION, PACEMAKER, PAST_PROBLEMS_CODE,
    PENICILLIN, PNEUMONIA, PROBLEM_LIST, PROBLEMS_CODE, PROCEDURES, PROCEDURES_CODE, allergy,
    device, problem, procedure,
};
use super::problem_status::{List, SIDES, cases, on_the_wrist, unnamed};
use super::procedure_steps::at_step;

/// A composition of another template, named "Consultation", whose content
/// is `content`.
fn consultation(content: &[Value]) -> Result<Value, Box<dyn Error>> {
    let mut whole: Value = serde_json::from_str(&composition(&[]))?;
    whole["name"]["value"] = json!("Consultation");
    whole["archetype_node_id"] = json!("openEHR-EHR-COMPOSITION.encounter.v1");
    whole["archetype_details"]["archetype_id"]["value"] =
        json!("openEHR-EHR-COMPOSITION.encounter.v1");
    whole["archetype_details"]["template_id"]["value"] = json!("synthetic_consultation.v1");
    whole["uid"]["value"] = json!("5a1c3e20-0000-4000-8000-000000003106::ferrobridge.example::1");
    whole["content"] = json!(content);
    Ok(whole)
}

/// The patient summary composition holding `entry` in its problem list.
fn own(entry: &Value) -> Result<Value, Box<dyn Error>> {
    Ok(serde_json::from_str(&composition(&[section(
        PROBLEM_LIST,
        &[entry.to_string()],
    )]))?)
}

/// `entry` as JSON.
fn parsed(entry: &str) -> Result<Value, Box<dyn Error>> {
    Ok(serde_json::from_str(entry)?)
}

/// The JSON of each entry the one run of `gathered` lists under the LOINC
/// code `code`.
fn listed(gathered: &Gathered, code: &str) -> Result<Vec<Value>, Box<dyn Error>> {
    listed_by(&summary()?, gathered, code)
}

/// [`listed`] by `mapping`, the EPS project compiled once for several cases.
fn listed_by(
    mapping: &Mapping,
    gathered: &Gathered,
    code: &str,
) -> Result<Vec<Value>, Box<dyn Error>> {
    let [held] = gathered.runs.as_slice() else {
        return Err(format!("{} runs", gathered.runs.len()).into());
    };
    let resources = run(
        mapping,
        &held.composition(),
        call("Patient/synthetic-subject", "Device/gateway"),
    )?;
    section_entries(&resources, code)?
        .into_iter()
        .map(|entry| Ok(serde_json::to_value(entry)?))
        .collect()
}

/// What `gathered` names and does not list, by section and reason.
fn named(gathered: &Gathered) -> Vec<(&'static str, Why)> {
    gathered
        .unplaced
        .iter()
        .map(|held| (held.slice, held.why))
        .collect()
}

/// Gives every action below `value` the time `time`.
fn timed(value: &mut Value, time: &Value) {
    match value {
        Value::Object(members) => {
            if members.get("_type") == Some(&json!("ACTION")) {
                members.insert(String::from("time"), time.clone());
            }
            members.values_mut().for_each(|member| timed(member, time));
        }
        Value::Array(items) => items.iter_mut().for_each(|item| timed(item, time)),
        _ => {}
    }
}

/// `composition` with each time in it filled at one reading of the clock, as
/// FerroBRIDGE 0.0.43 stored it: the start alone is named.
fn filled_throughout(mut composition: Value) -> Value {
    let filled = json!({"_type": "DV_DATE_TIME", "value": "2026-12-26T09:15:42.318204517Z"});
    timed(&mut composition["content"], &filled);
    composition["context"]["start_time"] = filled;
    composition["feeder_audit"] = json!({
        "_type": "FEEDER_AUDIT",
        "originating_system_audit": {"_type": "FEEDER_AUDIT_DETAILS", "system_id": "bridge"},
        "feeder_system_item_ids": [{
            "_type": "DV_IDENTIFIER", "issuer": "bridge", "id": "/context/start_time",
            "type": "defaulted"
        }],
        "feeder_system_audit": {"_type": "FEEDER_AUDIT_DETAILS", "system_id": "bridge"}
    });
    composition
}

#[test]
fn an_old_diagnosis_sent_without_a_date_shows_none() -> Result<(), Box<dyn Error>> {
    let composition = consultation(&[parsed(&problem(HYPERTENSION))?])?;
    for (held, line) in [
        (
            composition.clone(),
            "1 entry from: Consultation, 2026-10-01.",
        ),
        (
            filled_throughout(composition),
            "1 entry from: Consultation, with no date.",
        ),
    ] {
        let gathered = gather(&[held]);
        let [run] = gathered.runs.as_slice() else {
            return Err(format!("{} runs", gathered.runs.len()).into());
        };
        assert_eq!(line, run.source_line(1));
    }
    Ok(())
}

/// A vaccination and a procedure of an earlier release whose time was filled
/// stay on the list, and each says that its time is not known.
#[test]
fn an_entry_whose_time_nobody_stated_is_listed_without_it() -> Result<(), Box<dyn Error>> {
    let vaccinated = composition(&[section(IMMUNISATIONS, &[administered("836398006")])]);
    for (held, code, element) in [
        (parsed(&vaccinated)?, IMMUNIZATIONS, "occurrenceDateTime"),
        (
            consultation(&[parsed(&procedure(APPENDECTOMY))?])?,
            PROCEDURES_CODE,
            "performedDateTime",
        ),
    ] {
        let entries = listed(&gather(&[filled_throughout(held)]), code)?;
        let [resource] = entries.as_slice() else {
            return Err(format!("{} entries under {code}", entries.len()).into());
        };
        assert!(resource.get(element).is_none(), "{resource}");
        assert_eq!(
            resource[format!("_{element}")]["extension"][0]["valueCode"],
            "unknown",
            "{resource}"
        );
    }
    Ok(())
}

#[test]
fn an_entry_under_no_section_of_another_template_is_listed() -> Result<(), Box<dyn Error>> {
    for (entry, code, kind) in [
        (problem(HYPERTENSION), PROBLEMS_CODE, "Condition"),
        (allergy(PENICILLIN), ALLERGIES_CODE, "AllergyIntolerance"),
        (order("N02BE01"), "10160-0", "MedicationStatement"),
        (procedure(APPENDECTOMY), PROCEDURES_CODE, "Procedure"),
        (device(PACEMAKER), DEVICES_CODE, "DeviceUseStatement"),
    ] {
        let gathered = gather(&[consultation(&[parsed(&entry)?])?]);
        assert!(gathered.unplaced.is_empty(), "{kind}: {gathered:?}");
        let entries = listed(&gathered, code)?;
        let [entry] = entries.as_slice() else {
            return Err(format!("{} {kind} entries", entries.len()).into());
        };
        assert_eq!(entry["resourceType"], kind);
    }
    Ok(())
}

#[test]
fn an_entry_under_a_section_of_its_own_template_is_listed() -> Result<(), Box<dyn Error>> {
    let nested = json!({
        "_type": "SECTION",
        "name": { "_type": "DV_TEXT", "value": "Assessment" },
        "archetype_node_id": "openEHR-EHR-SECTION.soap.v0",
        "items": [{
            "_type": "SECTION",
            "name": { "_type": "DV_TEXT", "value": "Diagnoses" },
            "archetype_node_id": "openEHR-EHR-SECTION.adhoc.v1",
            "items": [parsed(&problem(HYPERTENSION))?]
        }]
    });
    let entries = listed(&gather(&[consultation(&[nested])?]), PROBLEMS_CODE)?;
    let [entry] = entries.as_slice() else {
        return Err(format!("{} entries", entries.len()).into());
    };
    assert_eq!(entry["code"]["coding"][0]["code"], HYPERTENSION);
    Ok(())
}

#[test]
fn a_problem_with_a_date_of_resolution_is_a_past_problem() -> Result<(), Box<dyn Error>> {
    let mut resolved = parsed(&problem(PNEUMONIA))?;
    resolved["data"]["items"]
        .as_array_mut()
        .ok_or("the items")?
        .push(json!({
            "_type": "ELEMENT",
            "name": { "_type": "DV_TEXT", "value": "Date/time of resolution" },
            "archetype_node_id": "at0030",
            "value": { "_type": "DV_DATE_TIME", "value": "2021-04-01T00:00:00Z" }
        }));
    let gathered = gather(&[consultation(&[resolved])?]);
    assert_eq!(1, listed(&gathered, PAST_PROBLEMS_CODE)?.len());
    assert_eq!(0, listed(&gathered, PROBLEMS_CODE)?.len());
    Ok(())
}

#[test]
fn a_medication_action_outside_the_known_sections_is_named_in_both() -> Result<(), Box<dyn Error>> {
    let gathered = gather(&[consultation(&[parsed(&administered("836398006"))?])?]);
    assert!(gathered.runs.is_empty(), "nothing says what it is");
    assert_eq!(
        vec![
            ("sectionMedications", Why::MedicineOrVaccine),
            ("sectionImmunizations", Why::MedicineOrVaccine)
        ],
        named(&gathered)
    );
    Ok(())
}

#[test]
fn a_medication_action_of_the_vaccination_template_is_an_immunisation() -> Result<(), Box<dyn Error>>
{
    let mut received = consultation(&[parsed(&administered("836398006"))?])?;
    received["archetype_details"]["template_id"]["value"] = json!("ferrobridge_vaccination.v1.0.0");
    let gathered = gather(&[received]);
    assert!(gathered.unplaced.is_empty(), "{gathered:?}");
    assert_eq!(1, listed(&gathered, "11369-6")?.len());
    Ok(())
}

#[test]
fn a_medication_action_under_a_vaccination_list_is_an_immunisation() -> Result<(), Box<dyn Error>> {
    let section = json!({
        "_type": "SECTION",
        "name": { "_type": "DV_TEXT", "value": "Vaccinations" },
        "archetype_node_id": "openEHR-EHR-SECTION.immunisation_list.v0",
        "items": [parsed(&administered("836398006"))?]
    });
    let gathered = gather(&[consultation(&[section])?]);
    assert!(gathered.unplaced.is_empty(), "{gathered:?}");
    assert_eq!(1, listed(&gathered, "11369-6")?.len());
    Ok(())
}

#[test]
fn another_version_and_a_specialisation_are_named_by_archetype() -> Result<(), Box<dyn Error>> {
    let mut older = parsed(&allergy(PENICILLIN))?;
    older["archetype_node_id"] = json!("openEHR-EHR-EVALUATION.adverse_reaction_risk.v1");
    let mut special = parsed(&problem(HYPERTENSION))?;
    special["archetype_node_id"] = json!("openEHR-EHR-EVALUATION.problem_diagnosis-synthetic.v1");
    let gathered = gather(&[consultation(&[older, special])?]);
    assert!(gathered.runs.is_empty(), "no mapping reads either");
    assert_eq!(
        vec![
            ("sectionAllergies", Why::Unmapped),
            ("sectionProblems", Why::Unmapped)
        ],
        named(&gathered)
    );
    let allergies: Vec<_> = gathered.unplaced.iter().take(1).cloned().collect();
    assert_eq!(
        vec![
            "1 more entry is in the record and not in this summary: 1 of \
             openEHR-EHR-EVALUATION.adverse_reaction_risk.v1."
        ],
        lines(&allergies)
    );
    Ok(())
}

// NOTE: RM Release-1.1.0 ENTRY.subject: the "id of human subject of this ENTRY", such as a relative.
#[test]
fn an_entry_about_another_person_is_named_and_not_listed() -> Result<(), Box<dyn Error>> {
    let mut relative = parsed(&problem(HYPERTENSION))?;
    relative["subject"] = json!({
        "_type": "PARTY_RELATED",
        "relationship": { "_type": "DV_CODED_TEXT", "value": "mother", "defining_code": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
            "code_string": "10"
        } }
    });
    let gathered = gather(&[consultation(&[relative])?]);
    assert!(gathered.runs.is_empty(), "the patient does not have it");
    assert_eq!(
        vec![("sectionProblems", Why::OtherSubject)],
        named(&gathered)
    );
    Ok(())
}

// NOTE: RM Release-1.1.0 Common, §Version Lifecycle: an `incomplete` version is "either partial
// and/or unreviewed".
#[test]
fn an_entry_only_a_draft_holds_is_named_and_not_listed() -> Result<(), Box<dyn Error>> {
    let entry = parsed(&problem(HYPERTENSION))?;
    let mut gathered = gather(&[]);
    gathered.leave_out(
        &[consultation(std::slice::from_ref(&entry))?, own(&entry)?],
        Why::Draft,
    );
    assert!(gathered.runs.is_empty(), "no draft is mapped");
    assert_eq!(
        vec![
            ("sectionProblems", Why::Draft),
            ("sectionProblems", Why::Draft)
        ],
        named(&gathered)
    );
    assert_eq!(
        vec!["2 entries are in a draft its author has not finished, and not in this summary."],
        lines(&gathered.unplaced)
    );
    Ok(())
}

// NOTE: RM development Common, 6.3.1.2: inactive content is "informationally valid with respect to
// the real world activities it represents".
#[test]
fn an_entry_of_an_inactive_document_is_counted_apart_from_a_draft() -> Result<(), Box<dyn Error>> {
    let entry = parsed(&problem(HYPERTENSION))?;
    let document = consultation(std::slice::from_ref(&entry))?;
    let mut gathered = gather(&[]);
    gathered.leave_out(std::slice::from_ref(&document), Why::Draft);
    gathered.leave_out(&[document], Why::Inactive);
    assert!(gathered.runs.is_empty(), "neither is mapped");
    let said = lines(&gathered.unplaced);
    let [draft, inactive] = said.as_slice() else {
        return Err(format!("one line for each: {said:?}").into());
    };
    assert!(draft.starts_with("1 entry is in a draft"), "{draft}");
    assert!(
        inactive.starts_with("1 entry is in a document marked as no longer valid for use"),
        "{inactive}"
    );
    assert!(inactive.contains("look in the record itself"), "{inactive}");
    Ok(())
}

#[test]
fn an_entry_with_one_uid_in_a_summary_and_its_source_is_listed_once() -> Result<(), Box<dyn Error>>
{
    let mut entry = parsed(&problem(HYPERTENSION))?;
    entry["uid"] =
        json!({ "_type": "HIER_OBJECT_ID", "value": "5a1c3e20-0000-4000-8000-00000000e001" });
    let gathered = gather(&[consultation(std::slice::from_ref(&entry))?, own(&entry)?]);
    let [held] = gathered.runs.as_slice() else {
        return Err(format!("{} runs", gathered.runs.len()).into());
    };
    assert!(held.is_own(), "the summary's own entry is the one listed");
    Ok(())
}

// NOTE: RM Release-1.1.0 FEEDER_AUDIT.originating_system_item_ids: "Identifiers used for the item in the
// originating system".
#[test]
fn an_entry_with_one_identifier_of_its_system_is_listed_once() -> Result<(), Box<dyn Error>> {
    let from = |system: &str| -> Result<Value, Box<dyn Error>> {
        let mut entry = parsed(&problem(HYPERTENSION))?;
        entry["feeder_audit"] = json!({
            "_type": "FEEDER_AUDIT",
            "originating_system_audit": { "_type": "FEEDER_AUDIT_DETAILS", "system_id": system },
            "originating_system_item_ids": [
                { "_type": "DV_IDENTIFIER", "issuer": "synthetic", "id": "SYN-ITEM-1", "type": "problem" }
            ]
        });
        Ok(entry)
    };
    let one = gather(&[
        own(&from("synthetic.a")?)?,
        consultation(&[from("synthetic.a")?])?,
    ]);
    assert_eq!(1, one.runs.len());
    let two = gather(&[
        own(&from("synthetic.a")?)?,
        consultation(&[from("synthetic.b")?])?,
    ]);
    assert_eq!(
        2,
        two.runs.len(),
        "another system's identifier proves nothing"
    );
    Ok(())
}

#[test]
fn an_entry_nothing_proves_to_be_the_same_is_listed_twice() -> Result<(), Box<dyn Error>> {
    let entry = parsed(&problem(HYPERTENSION))?;
    let alike = gather(&[own(&entry)?, consultation(std::slice::from_ref(&entry))?]);
    assert_eq!(2, alike.runs.len(), "neither carries an identity");
    let mut first = entry;
    first["uid"] =
        json!({ "_type": "HIER_OBJECT_ID", "value": "5a1c3e20-0000-4000-8000-00000000e001" });
    let mut changed = first.clone();
    changed["data"]["items"][1]["value"]["value"] = json!("2021-03-01T00:00:00Z");
    let other = gather(&[own(&first)?, consultation(&[changed])?]);
    assert_eq!(
        2,
        other.runs.len(),
        "one uid with other content is shown as both"
    );
    Ok(())
}

/// A global exclusion of what the code `code` of its name says.
fn exclusion(code: &str) -> Result<Value, Box<dyn Error>> {
    let mut entry = parsed(&allergy(PENICILLIN))?;
    entry["archetype_node_id"] = json!("openEHR-EHR-EVALUATION.exclusion_global.v1");
    entry["data"]["items"] = json!([{
        "_type": "ELEMENT",
        "name": { "_type": "DV_CODED_TEXT", "value": "Global exclusion", "defining_code": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
            "code_string": code
        } },
        "archetype_node_id": "at0002",
        "value": { "_type": "DV_TEXT", "value": "No known history of adverse reactions" }
    }]);
    Ok(entry)
}

#[test]
fn a_global_exclusion_is_read_for_its_own_section() -> Result<(), Box<dyn Error>> {
    let gathered = gather(&[consultation(&[exclusion("at0007")?])?]);
    let [stated] = gathered.exclusions.as_slice() else {
        return Err(format!("{} statements", gathered.exclusions.len()).into());
    };
    assert_eq!("sectionAllergies", stated.slice);
    assert_eq!(
        "The record states: \u{201c}No known history of adverse reactions\u{201d} (Consultation, \
         2026-10-01).",
        stated.line()
    );
    assert_eq!(0, gathered.unplaced.len());
    let family = gather(&[consultation(&[exclusion("at0004")?])?]);
    assert!(family.exclusions.is_empty() && family.unplaced.is_empty());
    let unread = gather(&[consultation(&[exclusion("at9999")?])?]);
    assert_eq!(0, unread.exclusions.len());
    assert_eq!(
        4,
        unread.unplaced.len(),
        "named in every section it can be about"
    );
    Ok(())
}

// An allergy has no coded clinical status here, so the summary quotes it (R4 `ait-1`).
#[test]
fn every_source_archetype_is_gathered() -> Result<(), Box<dyn Error>> {
    for source in SOURCES {
        let mut entry = parsed(&problem(HYPERTENSION))?;
        entry["archetype_node_id"] = json!(source.archetype);
        let gathered = gather(&[consultation(&[entry])?]);
        assert!(
            !gathered.runs.is_empty()
                || !gathered.quoted.is_empty()
                || !gathered.unplaced.is_empty(),
            "{} is listed, quoted or named",
            source.archetype
        );
    }
    Ok(())
}

#[test]
fn a_planned_procedure_is_counted_and_one_performed_is_listed() -> Result<(), Box<dyn Error>> {
    let planned = at_step(
        &procedure(APPENDECTOMY),
        ("at0036", "529", "Procedure scheduled"),
        &[],
    )?;
    let performed = at_step(
        &procedure(APPENDECTOMY),
        ("at0047", "245", "Procedure performed"),
        &[],
    )?;
    let own = serde_json::from_str(&composition(&[section(
        PROCEDURES,
        &[planned.to_string(), performed.to_string()],
    )]))?;
    for held in [own, consultation(&[planned.clone(), performed.clone()])?] {
        let gathered = gather(&[held]);
        assert_eq!(
            vec![("sectionProceduresHx", Why::Planned)],
            named(&gathered)
        );
        assert_eq!(
            vec![
                "1 procedure is in the record as planned and not as performed, and not in this summary."
            ],
            lines(&gathered.unplaced)
        );
        let entries = listed(&gathered, PROCEDURES_CODE)?;
        let [entry] = entries.as_slice() else {
            return Err(format!("{} entries", entries.len()).into());
        };
        assert_eq!(entry["status"], "completed");
    }
    Ok(())
}

#[test]
fn a_problem_stands_where_its_status_says_and_tells_it_once() -> Result<(), Box<dyn Error>> {
    let summary = summary()?;
    for case in cases() {
        let entry = case.recorded(parsed(&problem(HYPERTENSION))?)?;
        let gathered = gather(&[consultation(std::slice::from_ref(&entry))?]);
        let Some(list) = case.list else {
            assert!(gathered.runs.is_empty(), "{case:?}");
            assert_eq!(vec![("sectionProblems", Why::Refuted)], named(&gathered));
            continue;
        };
        let (code, other) = match list {
            List::Current => (PROBLEMS_CODE, PAST_PROBLEMS_CODE),
            List::Past => (PAST_PROBLEMS_CODE, PROBLEMS_CODE),
        };
        assert_eq!(0, listed_by(&summary, &gathered, other)?.len(), "{case:?}");
        let entries = listed_by(&summary, &gathered, code)?;
        let [condition] = entries.as_slice() else {
            return Err(format!("{} entries: {case:?}", entries.len()).into());
        };
        case.told(condition);
    }
    Ok(())
}

#[test]
fn a_device_type_never_had_is_quoted_and_says_nothing_of_other_devices()
-> Result<(), Box<dyn Error>> {
    let never = summary_of(("at0003", "Never"), &[])?;
    let gathered = gather(&[consultation(&[never])?]);
    assert!(gathered.runs.is_empty(), "{gathered:?}");
    assert!(gathered.unplaced.is_empty(), "{gathered:?}");
    let [stated] = gathered.exclusions.as_slice() else {
        return Err(format!("{} statements", gathered.exclusions.len()).into());
    };
    assert_eq!("sectionMedicalDevices", stated.slice);
    assert!(!stated.is_of_all(), "it is about pacemakers alone");
    assert!(
        stated.line().contains("Cardiac pacemaker: Never"),
        "{}",
        stated.line()
    );
    Ok(())
}

#[test]
fn a_refuted_problem_of_the_summary_template_is_counted_and_not_listed()
-> Result<(), Box<dyn Error>> {
    let case = cases().find(|case| case.list.is_none()).ok_or("a case")?;
    let refuted = case.recorded(parsed(&problem(PNEUMONIA))?)?;
    let held = serde_json::from_str(&composition(&[section(
        PROBLEM_LIST,
        &[refuted.to_string(), problem(HYPERTENSION)],
    )]))?;
    let gathered = gather(&[held]);
    let entries = listed(&gathered, PROBLEMS_CODE)?;
    let [entry] = entries.as_slice() else {
        return Err(format!("{} entries", entries.len()).into());
    };
    assert_eq!(entry["code"]["coding"][0]["code"], HYPERTENSION);
    assert_eq!(
        vec!["1 problem is in the record marked as refuted, and not in this summary."],
        lines(&gathered.unplaced)
    );
    Ok(())
}

#[test]
fn a_problem_keeps_the_side_of_its_body_site() -> Result<(), Box<dyn Error>> {
    for side in SIDES {
        let entry = on_the_wrist(parsed(&problem(HYPERTENSION))?, side)?;
        let gathered = gather(&[consultation(std::slice::from_ref(&entry))?]);
        let entries = listed(&gathered, PROBLEMS_CODE)?;
        let condition = entries.first().ok_or("the problem")?;
        assert_eq!(
            json!([{ "text": format!("Wrist, {}", side.1) }]),
            condition["bodySite"],
            "{condition}"
        );
    }
    Ok(())
}

/// The `Condition`s `mapping` writes of the patient summary composition that
/// holds `entry` in its problem list.
fn conditions(mapping: &Mapping, entry: &Value) -> Result<Vec<Value>, Box<dyn Error>> {
    let (answer, _losses) = mapping.to_fhir_with_warnings(
        &own(entry)?.to_string(),
        &settings(),
        call("Patient/synthetic-subject", "Device/gateway"),
    )?;
    let resources = answer
        .bundle()
        .entry
        .iter()
        .filter_map(|entry| entry.resource.as_ref())
        .map(serde_json::to_value)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(resources
        .into_iter()
        .filter(|resource| resource["resourceType"] == "Condition")
        .collect())
}

/// A refuted problem leaves as a single resource alone, so the reader sees
/// that it was withdrawn; a name that is not known changes nothing of it.
#[test]
fn a_single_condition_tells_its_status_with_and_without_a_name() -> Result<(), Box<dyn Error>> {
    let single = Mapping::compile_project(
        &template()?,
        &ANNEX_X.with_context("ferrobridge_ehds_condition.context")?,
    )?;
    for case in cases() {
        let named = case.recorded(parsed(&problem(HYPERTENSION))?)?;
        for entry in [unnamed(named.clone())?, named] {
            let found = conditions(&single, &entry)?;
            let [condition] = found.as_slice() else {
                return Err(format!("{} conditions: {case:?}", found.len()).into());
            };
            case.told(condition);
        }
    }
    Ok(())
}

#[test]
fn a_problem_of_the_summary_without_a_name_tells_its_status_alike() -> Result<(), Box<dyn Error>> {
    let summary = summary()?;
    for case in cases() {
        let entry = unnamed(case.recorded(parsed(&problem(HYPERTENSION))?)?)?;
        let found = conditions(&summary, &entry)?;
        match (case.list, found.as_slice()) {
            (None, []) => {}
            (Some(_), [condition]) => case.told(condition),
            _ => return Err(format!("{} conditions: {case:?}", found.len()).into()),
        }
    }
    Ok(())
}

/// `entry` with the element `node` holding `value` in place of what it held.
fn holding(mut entry: Value, node: &str, value: &Value) -> Result<Value, Box<dyn Error>> {
    let items = entry["data"]["items"].as_array_mut().ok_or("the items")?;
    items.retain(|item| item["archetype_node_id"] != node);
    items.push(json!({
        "_type": "ELEMENT",
        "name": { "_type": "DV_TEXT", "value": "Element" },
        "archetype_node_id": node,
        "value": value
    }));
    Ok(entry)
}

/// A text of the record.
fn words(text: &str) -> Value {
    json!({ "_type": "DV_TEXT", "value": text })
}

// NOTE: FHIR R4 invariant `ait-1` asks for a clinicalStatus and binds it as required.
#[test]
fn an_allergy_with_no_coded_clinical_status_is_quoted_and_the_others_are_listed()
-> Result<(), Box<dyn Error>> {
    let plain = parsed(&allergy(PENICILLIN))?;
    let worded = holding(plain.clone(), "at0130", &words("Resolved"))?;
    let worded = holding(worded, "at0063", &words("Refuted"))?;
    let gathered = gather(&[consultation(&[worded, plain])?]);
    assert_eq!(1, listed(&gathered, ALLERGIES_CODE)?.len());
    assert!(gathered.unplaced.is_empty(), "{gathered:?}");
    let [quoted] = gathered.quoted.as_slice() else {
        return Err(format!("{} quoted", gathered.quoted.len()).into());
    };
    assert_eq!("sectionAllergies", quoted.slice);
    let line = quoted.line();
    for said in ["Penicillin", "Resolved", "Refuted", "Consultation"] {
        assert!(line.contains(said), "{said}: {line}");
    }
    assert!(!format!("{quoted:?}").contains("Penicillin"));
    Ok(())
}

/// An allergy of an HL7 v2 IAM states its status and its severity in the comment.
#[test]
fn an_allergy_with_no_clinical_status_is_quoted_with_its_comment_and_its_reactions()
-> Result<(), Box<dyn Error>> {
    let comment =
        "Severity as sent (IAM-4): SV, Severe. Clinical status as sent (IAM-17): S, suspect";
    let mut entry = holding(parsed(&allergy(PENICILLIN))?, "at0006", &words(comment))?;
    let reactions = ["Rash", "Itch"].map(|reaction| {
        json!({
            "_type": "ELEMENT",
            "name": { "_type": "DV_TEXT", "value": "Manifestation" },
            "archetype_node_id": "at0006",
            "value": words(reaction)
        })
    });
    let items = entry["data"]["items"].as_array_mut().ok_or("the items")?;
    items.retain(|item| item["archetype_node_id"] != "at0130");
    items.push(json!({
        "_type": "CLUSTER",
        "name": { "_type": "DV_TEXT", "value": "Reaction event" },
        "archetype_node_id": "openEHR-EHR-CLUSTER.adverse_reaction_event.v1",
        "items": reactions
    }));
    let gathered = gather(&[consultation(&[entry])?]);
    let [quoted] = gathered.quoted.as_slice() else {
        return Err(format!("{} quoted", gathered.quoted.len()).into());
    };
    let line = quoted.line();
    for said in ["Penicillin", "no clinical status", comment, "Rash", "Itch"] {
        assert!(line.contains(said), "{said}: {line}");
    }
    Ok(())
}

// NOTE: CKM problem_diagnosis.v1 at0073 and problem_qualifier.v2 at0004 each take a text beside
// their codes, and each may say "refuted".
#[test]
fn no_diagnosis_is_confirmed_beside_a_part_that_no_code_says() -> Result<(), Box<dyn Error>> {
    let mapping = summary()?;
    let coded = |code: &str, text: &str| {
        json!({
            "_type": "DV_CODED_TEXT", "value": text,
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
                "code_string": code
            }
        })
    };
    let certainty = "diagnostic certainty in the record: ";
    let status = "diagnostic status in the record: ";
    for (sure, stage, code, quoted) in [
        (
            Some(coded("at0076", "Confirmed")),
            Some(words("Refuted")),
            None,
            vec![format!("{certainty}Confirmed"), format!("{status}Refuted")],
        ),
        (
            Some(words("Refuted")),
            Some(coded("at0018", "Established")),
            None,
            vec![
                format!("{certainty}Refuted"),
                format!("{status}Established"),
            ],
        ),
        (
            Some(words("Refuted")),
            None,
            None,
            vec![format!("{certainty}Refuted")],
        ),
        (
            None,
            Some(words("Refuted")),
            None,
            vec![format!("{status}Refuted")],
        ),
        (
            Some(coded("at0076", "Confirmed")),
            Some(coded("at0018", "Established")),
            Some("confirmed"),
            vec![],
        ),
    ] {
        let mut entry = parsed(&problem(HYPERTENSION))?;
        if let Some(sure) = &sure {
            entry = holding(entry, "at0073", sure)?;
        }
        if let Some(stage) = &stage {
            let qualifier = "openEHR-EHR-CLUSTER.problem_qualifier.v2";
            entry["data"]["items"]
                .as_array_mut()
                .ok_or("the items")?
                .push(json!({
                    "_type": "CLUSTER", "name": words("Status"),
                    "archetype_node_id": qualifier,
                    "archetype_details": {
                        "_type": "ARCHETYPED",
                        "archetype_id": { "_type": "ARCHETYPE_ID", "value": qualifier },
                        "rm_version": "1.1.0"
                    },
                    "items": [{
                        "_type": "ELEMENT", "name": words("Diagnostic status"),
                        "archetype_node_id": "at0004", "value": stage
                    }]
                }));
        }
        let entries = listed_by(&mapping, &gather(&[consultation(&[entry])?]), PROBLEMS_CODE)?;
        let [condition] = entries.as_slice() else {
            return Err(format!("{} conditions", entries.len()).into());
        };
        let told = &condition["verificationStatus"];
        assert_eq!(
            code,
            told["coding"][0]["code"].as_str(),
            "{sure:?} {stage:?}: {condition}"
        );
        assert!(told["text"].is_null(), "{condition}");
        let notes: Vec<&str> = condition["note"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|note| note["text"].as_str())
            .collect();
        assert_eq!(quoted, notes, "{condition}");
    }
    Ok(())
}

#[test]
fn a_document_with_a_newer_draft_is_counted_where_either_holds_an_entry()
-> Result<(), Box<dyn Error>> {
    let finished = consultation(&[parsed(&problem(HYPERTENSION))?])?;
    let draft = consultation(&[parsed(&allergy(PENICILLIN))?])?;
    let mut gathered = gather(std::slice::from_ref(&finished));
    gathered.being_rewritten(&[vec![finished, draft]]);
    for slice in ["sectionProblems", "sectionAllergies"] {
        let line = gathered.rewritten_line(slice).ok_or(slice)?;
        assert!(line.starts_with("1 document of the record has"), "{line}");
    }
    assert_eq!(None, gathered.rewritten_line("sectionMedications"));
    Ok(())
}

/// A problem called "Resolved" in words stands among the current ones, so its
/// entry says it, and no code is made of it.
#[test]
fn how_an_illness_stands_in_words_is_quoted() -> Result<(), Box<dyn Error>> {
    let mapping = summary()?;
    let elsewhere = json!({
        "_type": "DV_CODED_TEXT", "value": "Gone",
        "defining_code": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "synthetic" },
            "code_string": "gone"
        }
    });
    for (node, about) in [
        ("at0083", "resolution phase"),
        ("at0089", "remission status"),
        ("at0001", "episodicity"),
        ("at0071", "occurrence"),
    ] {
        for (held, said) in [(words("Resolved"), "Resolved"), (elsewhere.clone(), "Gone")] {
            let qualifier = "openEHR-EHR-CLUSTER.problem_qualifier.v2";
            let mut entry = parsed(&problem(HYPERTENSION))?;
            entry["data"]["items"]
                .as_array_mut()
                .ok_or("the items")?
                .push(json!({
                    "_type": "CLUSTER", "name": words("Status"),
                    "archetype_node_id": qualifier,
                    "archetype_details": {
                        "_type": "ARCHETYPED",
                        "archetype_id": { "_type": "ARCHETYPE_ID", "value": qualifier },
                        "rm_version": "1.1.0"
                    },
                    "items": [{
                        "_type": "ELEMENT", "name": words("How it stands"),
                        "archetype_node_id": node, "value": held
                    }]
                }));
            let entries = listed_by(&mapping, &gather(&[consultation(&[entry])?]), PROBLEMS_CODE)?;
            let [condition] = entries.as_slice() else {
                return Err(format!("{node}: {} conditions", entries.len()).into());
            };
            assert!(condition["clinicalStatus"].is_null(), "{node}: {condition}");
            assert_eq!(
                json!([{ "text": format!("{about} in the record: {said}") }]),
                condition["note"],
                "{node}: {condition}"
            );
        }
    }
    Ok(())
}

/// An interval states the class of its bounds and not its own parameter
/// (openEHR ITS-JSON). An onset FHIR has no form for never takes the allergy with it.
#[test]
fn an_onset_goes_out_in_the_form_fhir_has_for_it_or_is_left_out() -> Result<(), Box<dyn Error>> {
    let mapping = summary()?;
    let interval = |class: &str, (lower, upper): (&str, &str), with_its_end: bool| {
        json!({
            "_type": "DV_INTERVAL",
            "lower": { "_type": class, "value": lower },
            "upper": { "_type": class, "value": upper },
            "lower_included": true, "upper_included": with_its_end,
            "lower_unbounded": false, "upper_unbounded": false
        })
    };
    let age = |value: &str| json!({ "_type": "DV_DURATION", "value": value });
    let (from, until) = ("2019-03-01T00:00:00Z", "2019-04-01T00:00:00Z");
    let ages = ("P3Y", "P5Y");
    // CKM adverse_reaction_risk.v2 at0133: a duration is an age or the time since.
    let either = "in the record, which does not say whether this is the age at the onset or the \
                  time since the onset";
    for (onset, member, told) in [
        (
            interval("DV_DATE_TIME", (from, until), true),
            "onsetPeriod",
            json!({ "start": from, "end": until }),
        ),
        (
            age("P5Y"),
            "onsetString",
            json!(format!("5 years {either}")),
        ),
        (
            age("P1Y10D"),
            "onsetString",
            json!(format!("1 year 10 days {either}")),
        ),
        // Up to a date and not with it, and an interval of ages.
        (
            interval("DV_DATE_TIME", (from, until), false),
            "",
            Value::Null,
        ),
        (interval("DV_DURATION", ages, true), "", Value::Null),
    ] {
        let entry = holding(parsed(&allergy(PENICILLIN))?, "at0133", &onset)?;
        let entries = listed_by(
            &mapping,
            &gather(&[consultation(&[entry])?]),
            ALLERGIES_CODE,
        )?;
        let [allergy] = entries.as_slice() else {
            return Err(format!("{onset}: {} allergies", entries.len()).into());
        };
        for one in [
            "onsetDateTime",
            "onsetPeriod",
            "onsetAge",
            "onsetRange",
            "onsetString",
        ] {
            let expected = if one == member { &told } else { &Value::Null };
            assert_eq!(expected, &allergy[one], "{one}: {allergy}");
        }
    }
    Ok(())
}
