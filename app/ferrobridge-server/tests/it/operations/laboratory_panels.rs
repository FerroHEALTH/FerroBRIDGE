// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The panels of a laboratory report (#3402): what is stored of one, what is told
//! of it and what is refused, for the report alone and for a document that
//! holds it, with the sets `laboratory` and `annex-x`.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use serde_json::Value;

use super::laboratory::{code_every_text_only_name, each_way, events_of, example};

#[test]
fn a_culture_whose_members_have_members_is_refused_by_name() -> Result<(), Box<dyn Error>> {
    // The culture and susceptibility report: two panels, whose isolates carry
    // a value and members of their own, one of them a susceptibility panel. The
    // template has no place for a member's member, and an organism stored without
    // its antibiotics would look whole. Its panel and member names are text alone,
    // which the template cannot carry either, so the test codes them first.
    let mut bundle = example("Bundle-BundleLabResultMicroCultureSusc.json")?;
    assert!(
        code_every_text_only_name(&mut bundle)? > 0,
        "the example names some by text"
    );
    for (lane, refused) in each_way(&bundle)? {
        let error = refused.err().ok_or("the culture is refused")?;
        let told = ferrohealth_server::run::chain(&error);
        for said in [
            // Which element, why, and the shape that is stored.
            "Observation.hasMember[0] of Observation/",
            "may not list results of its own",
            "nothing of the report is stored",
            "each organism or panel in DiagnosticReport.result",
        ] {
            assert!(told.contains(said), "{lane}: {said} in {told}");
        }
        for ours in ["function", "noNestedResults", "memberReference"] {
            assert!(!told.contains(ours), "{lane}: {ours} in {told}");
        }
    }
    Ok(())
}

/// The organism `value` with the one antibiotic result `interpretation`, as two
/// entries of a Bundle under `id` and `<id>-s`.
fn organism(id: &str, value: &str, interpretation: &str) -> [Value; 2] {
    let observation = |id: String, code: &str| {
        serde_json::json!({
            "fullUrl": format!("https://example.org/fhir/Observation/{id}"),
            "resource": {
                "resourceType": "Observation",
                "id": id,
                "status": "final",
                "code": { "coding": [{
                    "system": "http://example.org/fhir/CodeSystem/synthetic-tests",
                    "code": code,
                    "display": code
                }] },
                "effectiveDateTime": "2026-03-01T08:00:00+01:00"
            }
        })
    };
    let coded = |code: &str| {
        serde_json::json!({ "coding": [{
            "system": "http://example.org/fhir/CodeSystem/synthetic-values",
            "code": code,
            "display": code
        }] })
    };
    let member = format!("{id}-s");
    let mut culture = observation(id.to_owned(), "organism");
    culture["resource"]["valueCodeableConcept"] = coded(value);
    culture["resource"]["hasMember"] = serde_json::json!([{ "reference": format!("https://example.org/fhir/Observation/{member}") }]);
    let mut antibiotic = observation(member, "levofloxacin");
    antibiotic["resource"]["valueCodeableConcept"] = coded(interpretation);
    [culture, antibiotic]
}

/// The codes of the values each event of `composition` holds, sorted per event.
fn values_of_events(composition: &Value) -> Vec<Vec<String>> {
    fn collect(value: &Value, found: &mut Vec<String>) {
        match value {
            Value::Object(members) => {
                if let Some(code) = members
                    .get("defining_code")
                    .filter(|code| {
                        code["terminology_id"]["value"]
                            .as_str()
                            .is_some_and(|system| system.ends_with("synthetic-values"))
                    })
                    .and_then(|code| code["code_string"].as_str())
                {
                    found.push(code.to_owned());
                }
                members.values().for_each(|member| collect(member, found));
            }
            Value::Array(items) => items.iter().for_each(|item| collect(item, found)),
            _ => {}
        }
    }
    composition
        .pointer("/content/0/data/events")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|event| {
            let mut found = Vec::new();
            collect(event, &mut found);
            found.sort();
            found
        })
        .collect()
}

/// A report of two organisms under one test code, each with a result of the same
/// antibiotic, resistant and susceptible.
pub(super) fn two_organisms() -> Result<Value, Box<dyn Error>> {
    let mut bundle = example("Bundle-BundleHepatitisPanel.json")?;
    let entries = bundle["entry"].as_array_mut().ok_or("the entries")?;
    entries.extend(organism("culture-a", "organism-a", "resistant"));
    entries.extend(organism("culture-b", "organism-b", "susceptible"));
    entries
        .iter_mut()
        .find(|entry| entry["resource"]["resourceType"] == "DiagnosticReport")
        .ok_or("the document carries its report")?["resource"]["result"] = serde_json::json!([
        { "reference": "https://example.org/fhir/Observation/culture-a" },
        { "reference": "https://example.org/fhir/Observation/culture-b" }
    ]);
    Ok(bundle)
}

#[test]
fn two_organisms_each_keep_their_own_antibiotic_result_in_one_event() -> Result<(), Box<dyn Error>>
{
    // Both organisms are told under one test code, so an antibiotic result in an
    // event without its organism could be either's.
    for (lane, mapped) in each_way(&two_organisms()?)? {
        let mapped = mapped.map_err(|error| ferrohealth_server::run::chain(&error))?;
        let held: Vec<Vec<String>> = values_of_events(&mapped.composition)
            .into_iter()
            .filter(|values| !values.is_empty())
            .collect();
        assert_eq!(
            vec![
                vec![String::from("organism-a"), String::from("resistant")],
                vec![String::from("organism-b"), String::from("susceptible")],
            ],
            held,
            "{lane}: each event holds an organism with its own result"
        );
    }
    Ok(())
}

#[test]
fn what_a_panel_without_a_value_says_of_itself_is_told() -> Result<(), Box<dyn Error>> {
    let mut bundle = example("Bundle-BundleHepatitisPanel.json")?;
    let panel = bundle["entry"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .find(|entry| entry["resource"]["hasMember"].is_array())
        .ok_or("the example holds a panel")?;
    panel["resource"]["note"] = serde_json::json!([{ "text": "Synthetic note" }]);
    panel["resource"]["interpretation"] = serde_json::json!([{ "text": "Synthetic judgement" }]);
    for (lane, mapped) in each_way(&bundle)? {
        let told: Vec<String> = mapped
            .map_err(|error| ferrohealth_server::run::chain(&error))?
            .warnings
            .iter()
            .filter(|warning| {
                matches!(
                    warning.loss(),
                    fhirconnect::engine::outcome::Loss::NotStored
                )
            })
            .filter_map(|warning| warning.location().fhir().map(str::to_owned))
            .collect();
        for path in [
            "Observation.status",
            "Observation.interpretation[0]",
            "Observation.note[0]",
        ] {
            assert!(
                told.iter().any(|one| one == path),
                "{lane}: {path}: {told:?}"
            );
        }
    }
    Ok(())
}

/// Every element of a result, alone, a panel or a member of one, that the record has
/// no place for (#3505).
#[test]
fn what_the_record_does_not_take_of_a_result_is_told() -> Result<(), Box<dyn Error>> {
    let mut bundle = example("Bundle-BundleHepatitisPanel.json")?;
    let entries = bundle["entry"].as_array_mut().ok_or("the entries")?;
    let panel = entries
        .iter()
        .find(|entry| entry["resource"]["hasMember"].is_array())
        .map(|entry| entry["resource"].clone())
        .ok_or("the example holds a panel")?;
    let panel_id = panel["id"].as_str().ok_or("the panel's id")?.to_owned();
    let [_, mut alone] = organism("alone", "organism-a", "resistant");
    let alone_id = alone["resource"]["id"].as_str().ok_or("an id")?.to_owned();
    // The one time the report has is that of the panel and of the result beside it.
    alone["resource"]["effectiveDateTime"] = panel["effectiveDateTime"].clone();
    let reference = alone["fullUrl"].clone();
    entries.push(alone);
    entries
        .iter_mut()
        .find(|entry| entry["resource"]["resourceType"] == "DiagnosticReport")
        .and_then(|report| report["resource"]["result"].as_array_mut())
        .ok_or("the report names its results")?
        .push(serde_json::json!({ "reference": reference }));
    let mut member_id = None;
    for entry in entries.iter_mut() {
        let result = &mut entry["resource"];
        if result["resourceType"] != "Observation" {
            continue;
        }
        result["performer"] = serde_json::json!([{ "display": "Synthetic Laboratory" }]);
        result["specimen"] = serde_json::json!({ "display": "Synthetic specimen" });
        result["component"] = serde_json::json!([{
            "code": { "text": "Synthetic component" },
            "valueString": "synthetic"
        }]);
        let id = result["id"].as_str().ok_or("an id")?.to_owned();
        if id == panel_id {
            result["dataAbsentReason"] = serde_json::json!({ "text": "Synthetic reason" });
            result["method"] = serde_json::json!({ "text": "Synthetic method" });
            result["issued"] = Value::from("2026-03-02T08:00:00+01:00");
        } else if id != alone_id {
            member_id.get_or_insert(id);
        }
    }
    let member_id = member_id.ok_or("a member of the panel")?;
    let of_every = ["performer[0]", "specimen", "component[0]"];
    let of_panel = ["dataAbsentReason", "method", "issued"];
    for (lane, mapped) in each_way(&bundle)? {
        let mapped = mapped.map_err(|error| ferrohealth_server::run::chain(&error))?;
        let told: Vec<(Option<&str>, &str)> = mapped
            .warnings
            .iter()
            .filter(|warning| {
                matches!(
                    warning.loss(),
                    fhirconnect::engine::outcome::Loss::NotStored
                )
            })
            .filter_map(|warning| {
                let location = warning.location();
                Some((location.resource(), location.fhir()?))
            })
            .collect();
        let expected = [&alone_id, &member_id, &panel_id]
            .into_iter()
            .flat_map(|id| of_every.map(|element| (id, element)))
            .chain(of_panel.map(|element| (&panel_id, element)));
        for (id, element) in expected {
            let resource = format!("Observation/{id}");
            let path = format!("Observation.{element}");
            assert!(
                told.contains(&(Some(resource.as_str()), path.as_str())),
                "{lane}: {path} of {resource}: {told:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn several_panels_of_one_report_each_keep_their_members() -> Result<(), Box<dyn Error>> {
    // The panels are entries of one list, `DiagnosticReport.result`, and each is
    // an event of its own: a member of one beside a member of the other is no
    // mixture.
    let mut bundle = example("Bundle-BundleHepatitisPanel.json")?;
    let entries = bundle["entry"].as_array_mut().ok_or("the entries")?;
    let mut panel = entries
        .iter()
        .find(|entry| entry["resource"]["hasMember"].is_array())
        .cloned()
        .ok_or("the example holds a panel")?;
    let second = "urn:uuid:5b0c3f7e-0000-4000-8000-0000000033b2";
    panel["fullUrl"] = Value::from(second);
    panel["resource"]["id"] = Value::from("5b0c3f7e-0000-4000-8000-0000000033b2");
    entries.push(panel);
    entries
        .iter_mut()
        .find(|entry| entry["resource"]["resourceType"] == "DiagnosticReport")
        .and_then(|report| report["resource"]["result"].as_array_mut())
        .ok_or("the report names its results")?
        .push(serde_json::json!({ "reference": second }));
    for (lane, mapped) in each_way(&bundle)? {
        let mapped = mapped.map_err(|error| ferrohealth_server::run::chain(&error))?;
        let analytes: Vec<usize> = events_of(&mapped.composition)
            .iter()
            .map(|event| event.1)
            .collect();
        assert_eq!(
            vec![0, 5, 5],
            analytes,
            "{lane}: the report's event, then each panel's"
        );
    }
    Ok(())
}

/// The hepatitis panel of the guide, and with `valued` a report of one organism
/// that has a value and one antibiotic result, its panel stated as `panel` and
/// each of its results as `member` says.
fn withdrawn(
    valued: bool,
    panel: &str,
    member: impl Fn(usize) -> &'static str,
) -> Result<Value, Box<dyn Error>> {
    let mut bundle = example("Bundle-BundleHepatitisPanel.json")?;
    let entries = bundle["entry"].as_array_mut().ok_or("the entries")?;
    if valued {
        entries.extend(organism("culture", "organism-a", "resistant"));
        entries
            .iter_mut()
            .find(|entry| entry["resource"]["resourceType"] == "DiagnosticReport")
            .ok_or("the document carries its report")?["resource"]["result"] =
            serde_json::json!([{ "reference": "https://example.org/fhir/Observation/culture" }]);
    }
    let held = entries
        .iter_mut()
        .rfind(|entry| entry["resource"]["hasMember"].is_array())
        .ok_or("the panel")?;
    held["resource"]["status"] = panel.into();
    let members = held["resource"]["hasMember"].clone();
    for (place, reference) in members.as_array().into_iter().flatten().enumerate() {
        entries
            .iter_mut()
            .find(|entry| entry["fullUrl"] == reference["reference"])
            .ok_or("the member")?["resource"]["status"] = member(place).into();
    }
    Ok(bundle)
}

#[test]
fn a_withdrawn_panel_is_refused_while_a_result_of_it_reads_as_valid() -> Result<(), Box<dyn Error>>
{
    for valued in [false, true] {
        for status in ["entered-in-error", "cancelled"] {
            for (lane, mapped) in each_way(&withdrawn(valued, status, |_| "final")?)? {
                let error = mapped
                    .err()
                    .ok_or(format!("{lane}, {status}, {valued}: refused"))?;
                let told = ferrohealth_server::run::chain(&error);
                assert!(
                    told.contains("Observation.status of Observation/")
                        && told.contains(status)
                        && told.contains("Observation.hasMember[0]"),
                    "{lane}, {status}, {valued}: {told}"
                );
            }
        }
    }
    // One result that does not say so is enough.
    let one = withdrawn(false, "entered-in-error", |place| {
        if place == 3 {
            "final"
        } else {
            "entered-in-error"
        }
    })?;
    for (lane, mapped) in each_way(&one)? {
        let error = mapped.err().ok_or(format!("{lane}: refused"))?;
        let told = ferrohealth_server::run::chain(&error);
        assert!(told.contains("Observation.hasMember[3]"), "{lane}: {told}");
    }
    Ok(())
}

#[test]
fn a_panel_withdrawn_with_every_result_of_it_is_stored() -> Result<(), Box<dyn Error>> {
    // The codes of the archetype's result status (at0005) for the two.
    for (status, code) in [("entered-in-error", "at0022"), ("cancelled", "at0023")] {
        for (valued, analytes) in [(false, 5), (true, 2)] {
            let bundle = withdrawn(valued, status, |_| status)?;
            for (lane, mapped) in each_way(&bundle)? {
                let composition = mapped
                    .map_err(|error| ferrohealth_server::run::chain(&error))?
                    .composition;
                assert_eq!(
                    Some(analytes),
                    events_of(&composition).get(1).map(|event| event.1),
                    "{lane}, {status}"
                );
                assert_eq!(
                    analytes,
                    composition
                        .to_string()
                        .matches(&format!("\"code_string\":\"{code}\""))
                        .count(),
                    "{lane}, {status}: each result of the panel says so"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn a_panel_of_another_status_keeps_its_results() -> Result<(), Box<dyn Error>> {
    for status in ["preliminary", "amended", "corrected"] {
        for (lane, mapped) in each_way(&withdrawn(false, status, |_| "final")?)? {
            let mapped = mapped.map_err(|error| ferrohealth_server::run::chain(&error))?;
            assert!(
                mapped
                    .warnings
                    .iter()
                    .any(|warning| warning.location().fhir() == Some("Observation.status")),
                "{lane}, {status}: the status of the panel is told"
            );
        }
    }
    Ok(())
}

/// The archetype of a result has no status for `unknown`, so nobody could tell the
/// result from a final one.
#[test]
fn a_result_of_an_unknown_status_refuses_its_report() -> Result<(), Box<dyn Error>> {
    let one = |place: usize| if place == 0 { "unknown" } else { "final" };
    for (lane, mapped) in each_way(&withdrawn(false, "final", one)?)? {
        let error = mapped.err().ok_or(format!("{lane}: refused"))?;
        let told = ferrohealth_server::run::chain(&error);
        assert!(told.contains("`Observation.status`"), "{lane}: {told}");
    }
    Ok(())
}
