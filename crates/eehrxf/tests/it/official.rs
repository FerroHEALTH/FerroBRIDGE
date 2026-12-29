// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Every official example document of the vendored HL7 Europe guides, into the
//! record and back.
//!
//! `fixtures/official_documents.tsv` holds one line per document, stored or
//! refused with its reason, and one per element that does not come back: its path
//! without places, how many values are lost, and `told` when the answer names it or
//! the issue that is open for it. The list only shrinks: a new line, a higher count
//! and a line that no longer holds all fail, and the failure prints the list as it
//! is. No specification governs the list: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::error::Error;
use std::io::Read as _;
use std::path::PathBuf;

use eehrxf::mapping::Mapping;
use eehrxf::receive::ReceivedDocument;
use eehrxf::receive::openehr::ReceivedComposition;
use fhir_types::r4::reference::Reference;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::traverse::defaults::Defaults;
use fhirconnect::operations::run::Settings;
use flate2::read::GzDecoder;
use serde_json::Value;

use crate::support::{eps_package, hdr_package, imaging_package, lab_package};

/// The list this case holds.
const LIST: &str = include_str!("../fixtures/official_documents.tsv");

/// What the Caesarean section of the discharge example states.
const SECTIO: [&str; 3] = [
    "11466000",
    "2025-02-10T10:03:00+02:00",
    "2025-02-10T11:48:00+02:00",
];

/// The time every run is stamped with.
const NOW: &str = "2026-12-28T09:00:00Z";

/// The members that name or describe a resource and say nothing of the patient's
/// care: ids, references between entries, profiles and the narrative.
const PASSED_OVER: [&str; 6] = ["id", "meta", "text", "reference", "resourceType", "fullUrl"];

/// The resources the way back adds itself.
const ADDED: [&str; 2] = ["Provenance", "OperationOutcome"];

/// Every example document of the package at `package`, by its file name.
pub(crate) fn documents(package: PathBuf) -> Result<Vec<(String, String)>, Box<dyn Error>> {
    let mut found = Vec::new();
    for (name, text) in examples(package, "Bundle-")? {
        let bundle: Value = serde_json::from_str(&text)?;
        if bundle["type"] == "document" {
            found.push((name, text));
        }
    }
    Ok(found)
}

/// Every example of the package at `package` whose file name starts with `prefix`, by that name.
pub(crate) fn examples(
    package: PathBuf,
    prefix: &str,
) -> Result<Vec<(String, String)>, Box<dyn Error>> {
    let mut archive = tar::Archive::new(GzDecoder::new(std::fs::File::open(package)?));
    let mut found = Vec::new();
    for entry in archive.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.to_string_lossy().into_owned();
        let name = ["package/example/", "package/examples/"]
            .iter()
            .find_map(|directory| path.strip_prefix(directory))
            .filter(|name| name.starts_with(prefix));
        let Some(name) = name else {
            continue;
        };
        let mut text = String::new();
        entry.read_to_string(&mut text)?;
        found.push((String::from(name), text));
    }
    found.sort();
    Ok(found)
}

/// `path` without the places in its lists.
fn plain(path: &str) -> String {
    path.split('[')
        .map(|part| part.split_once(']').map_or(part, |(_, rest)| rest))
        .collect()
}

/// Counts each value below `value` under its path.
fn leaves(value: &Value, path: &str, found: &mut BTreeMap<(String, String), usize>) {
    match *value {
        Value::Object(ref members) => {
            for (name, member) in members {
                if !PASSED_OVER.contains(&name.as_str()) || (name == "text" && member.is_string()) {
                    leaves(member, &format!("{path}.{name}"), found);
                }
            }
        }
        Value::Array(ref entries) => {
            for entry in entries {
                leaves(entry, path, found);
            }
        }
        ref leaf => {
            let count = found
                .entry((String::from(path), leaf.to_string()))
                .or_default();
            *count = count.saturating_add(1);
        }
    }
}

/// The resources of `bundle` with their `fullUrl`.
fn resources(bundle: &Value) -> Vec<(&str, &Value)> {
    bundle["entry"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| {
            (
                entry["fullUrl"].as_str().unwrap_or_default(),
                &entry["resource"],
            )
        })
        .filter(|(_, resource)| {
            resource["resourceType"]
                .as_str()
                .is_some_and(|kind| !ADDED.contains(&kind))
        })
        .collect()
}

/// Why `failed`, with each cause.
fn reason(failed: &dyn Error) -> String {
    let mut reason = failed.to_string();
    let mut cause = failed.source();
    while let Some(error) = cause {
        reason = format!("{reason}: {error}");
        cause = error.source();
    }
    reason
}

/// Every element an issue of the answer is about, with the place of the entry that holds it
/// when the issue names one: such an issue says nothing of another entry.
fn told(received: &ReceivedComposition) -> Vec<Told> {
    received
        .outcome()
        .into_iter()
        .flat_map(|outcome| &outcome.issue)
        .flat_map(|issue| {
            let place = issue.diagnostics.as_ref().and_then(|at| at.value.clone());
            // The engine names in words what more a person states: "and does not hold PractitionerRole.code".
            let text = issue
                .details
                .as_ref()
                .and_then(|details| details.text.as_ref()?.value.as_deref());
            // Only what is itself left out whole says that everything below it is.
            let whole = text.is_some_and(|text| {
                [
                    "carried into no structured element",
                    "taken into no element of the composition",
                    "the record does not hold this element",
                    "left out of the composition",
                    "holds no resource",
                ]
                .iter()
                .any(|said| text.contains(said))
            });
            let words = (issue.details.iter())
                .filter_map(|details| details.text.as_ref()?.value.as_deref())
                .filter_map(|text| Some(text.split_once(" of this party, and does not hold ")?.1))
                .flat_map(|parts| {
                    parts.split(", ").map(|part| Told {
                        place: None,
                        path: String::from(part),
                        whole: true,
                    })
                });
            let paths = (issue.expression.iter()).filter_map(|path| path.value.clone());
            let paths = paths.map(move |path| Told {
                place: place.clone(),
                path,
                whole,
            });
            words.chain(paths).collect::<Vec<_>>()
        })
        .collect()
}

/// An element an issue of the answer is about.
#[derive(Debug)]
struct Told {
    /// The place of the entry that holds it, when the issue names one.
    place: Option<String>,
    path: String,
    /// Whether the issue says that the whole of it is left out.
    whole: bool,
}

/// The text of `composition` without what it says of the document: the original content, the
/// names of what is not stored, and the comment.
fn structured(composition: &Value) -> String {
    let mut held = composition.clone();
    held["feeder_audit"] = Value::Null;
    held["context"]["other_context"] = Value::Null;
    held.to_string()
}

/// Whether `path` is the name or an identifier of a party or an order, which the record holds
/// under another element than it came in: an author, a doctor, the hospital or the ward of the
/// stay, or the number of an order.
fn is_held_elsewhere(path: &str) -> bool {
    const HOLDERS: [&str; 5] = [
        "Organization",
        "Practitioner",
        "Device",
        "ServiceRequest",
        "Location",
    ];
    path == "PractitionerRole.practitioner.display"
        || path.split_once('.').is_some_and(|(kind, element)| {
            HOLDERS.contains(&kind)
                && ["name", "deviceName", "identifier"]
                    .iter()
                    .any(|one| element == *one || element.starts_with(&format!("{one}.")))
        })
}

/// Whether `path` is the role of the doctors of the stay `resource`, and `composition` holds each
/// of them as the function of a participation (openEHR RM 1.1.0, `PARTICIPATION.function`).
fn is_a_function(path: &str, resource: &Value, composition: &Value) -> bool {
    const FUNCTIONS: [(&str, &str); 4] = [
        ("ATND", "attender"),
        ("ADM", "admitter"),
        ("DIS", "discharger"),
        ("REF", "referrer"),
    ];
    let list = |held: &Value| held.as_array().cloned().unwrap_or_default();
    let held: Vec<Value> = (list(&composition["context"]["participations"]).iter())
        .map(|part| part["function"]["value"].clone())
        .collect();
    path.starts_with("Encounter.participant.type.")
        && (list(&resource["participant"]).iter()).all(|doctor| {
            let types = list(&doctor["type"]);
            types.len() == 1
                && FUNCTIONS.iter().any(|(code, function)| {
                    types[0]["coding"][0]["code"] == *code && held.iter().any(|one| one == function)
                })
        })
}

/// `path` with its choice element named without its type: `Condition.onsetDateTime` is
/// `Condition.onset` (R4 json.html, Choice of data types).
fn unchosen(path: &str) -> String {
    const CHOICES: [&str; 7] = [
        "abatement",
        "effective",
        "medication",
        "multipleBirth",
        "onset",
        "performed",
        "value",
    ];
    let mut steps = path.splitn(3, '.');
    let (Some(kind), Some(element)) = (steps.next(), steps.next()) else {
        return String::from(path);
    };
    let is_typed = |name: &&&str| {
        element
            .strip_prefix(**name)
            .is_some_and(|rest| rest.starts_with(|first: char| first.is_ascii_uppercase()))
    };
    let element = CHOICES.iter().find(is_typed).map_or(element, |name| *name);
    let rest = steps.next().map(|rest| format!(".{rest}"));
    format!("{kind}.{element}{}", rest.unwrap_or_default())
}

/// What `document` loses on its way through `mapping`, one line each.
fn lines(name: &str, text: &str, mapping: &Mapping) -> Result<Vec<String>, Box<dyn Error>> {
    let settings = Settings::new("Device/ferrobridge-test", NOW)
        .with_defaults(Defaults::at(NOW).with_language("en").with_territory("NL"));
    let received = match mapping.to_openehr(&ReceivedDocument::read(text)?, &settings) {
        Ok(received) => received,
        Err(refused) => {
            return Ok(vec![format!("{name}\t-\trefused\t{}", reason(&refused))]);
        }
    };
    let mut lines = vec![format!("{name}\t-\tstored\t-")];
    let mut composition: Value = serde_json::from_str(received.composition())?;
    composition["uid"] = serde_json::json!({
        "_type": "OBJECT_VERSION_ID",
        "value": "5b0c3f7e-0000-4000-8000-000000000208::ferrobridge.example::1"
    });
    let sent: Value = serde_json::from_str(text)?;
    let context = CallContext::new().with_patient(Reference {
        reference: sent["entry"][0]["resource"]["subject"]["reference"]
            .as_str()
            .map(Into::into),
        ..Reference::default()
    });
    let run = match mapping.to_fhir_with_warnings(&composition.to_string(), &settings, context) {
        Ok((run, _)) => run,
        Err(failed) => {
            lines.push(format!("{name}\t-\tnot read back\t{}", reason(&failed)));
            return Ok(lines);
        }
    };
    let back: Value = serde_json::to_value(run.bundle())?;
    let mut held = BTreeMap::new();
    for (_, resource) in resources(&back) {
        let kind = resource["resourceType"].as_str().unwrap_or_default();
        leaves(resource, kind, &mut held);
    }
    let told = told(&received);
    let stored = structured(&composition);
    let mut lost: BTreeMap<(String, bool), usize> = BTreeMap::new();
    for (place, entry) in sent["entry"].as_array().into_iter().flatten().enumerate() {
        let resource = &entry["resource"];
        let place = format!("Bundle.entry[{place}]");
        let kind = resource["resourceType"].as_str().unwrap_or_default();
        if ADDED.contains(&kind) {
            continue;
        }
        let whole = told.iter().any(|one| one.path == place && one.whole);
        let plainly: Vec<(String, bool)> = told
            .iter()
            .filter(|one| one.place.as_ref().is_none_or(|at| *at == place))
            .map(|one| (plain(&one.path), one.whole))
            .collect();
        let mut found = BTreeMap::new();
        leaves(resource, kind, &mut found);
        for ((path, value), count) in found {
            let kept = held.entry((path.clone(), value.clone())).or_default();
            let missing = count.saturating_sub(*kept);
            *kept = kept.saturating_sub(count);
            let word = value.trim_matches('"');
            let is_stored = !whole
                && (is_held_elsewhere(&path) && stored.contains(word)
                    || is_a_function(&path, resource, &composition));
            if missing > 0 && !is_stored {
                let is_told = whole
                    || plainly.iter().any(|(one, whole)| {
                        let path = &unchosen(&path);
                        path == one || (*whole && path.starts_with(&format!("{one}.")))
                    });
                let total = lost.entry((path, is_told)).or_default();
                *total = total.saturating_add(missing);
            }
        }
    }
    for ((path, is_told), count) in lost {
        let how = if is_told { "told" } else { "silent" };
        lines.push(format!("{name}\t{path}\t{count}\t{how}"));
    }
    Ok(lines)
}

/// The list line `found` stands for when `listed` holds it: the same document, path
/// and count, a silent loss under its issue.
fn is_listed(found: &str, listed: &BTreeSet<&str>) -> bool {
    match found.strip_suffix("\tsilent") {
        Some(loss) => listed.iter().any(|line| {
            line.strip_prefix(loss)
                .and_then(|rest| rest.strip_prefix("\t#"))
                .is_some_and(|issue| issue.chars().all(|digit| digit.is_ascii_digit()))
        }),
        None => listed.contains(found),
    }
}

#[test]
fn every_official_document_comes_back_or_its_loss_is_listed() -> Result<(), Box<dyn Error>> {
    let mut found = Vec::new();
    for (package, mapping) in [
        (eps_package(), crate::eps_mapped::summary()?),
        (hdr_package(), crate::discharge_mapped::mapping()?),
        (lab_package(), crate::lab_mapped::document_mapping()?),
        (imaging_package(), crate::imaging_mapped::mapping()?),
    ] {
        for (name, text) in documents(package)? {
            found.extend(lines(&name, &text, &mapping)?);
        }
    }
    let listed: BTreeSet<&str> = LIST
        .lines()
        .filter(|line| !line.starts_with('#') && !line.is_empty())
        .collect();
    let new: Vec<&String> = found
        .iter()
        .filter(|line| !is_listed(line, &listed))
        .collect();
    if new.is_empty() && listed.len() == found.len() {
        return Ok(());
    }
    Err(format!(
        "{} lines are not in fixtures/official_documents.tsv, which holds {}; the list as it is:\n{}",
        new.len(),
        listed.len(),
        found.join("\n")
    )
    .into())
}

/// The composition the document `name` of the package at `package` gives.
fn stored(package: PathBuf, name: &str, mapping: &Mapping) -> Result<Value, Box<dyn Error>> {
    let (_, text) = documents(package)?
        .into_iter()
        .find(|(file, _)| file == name)
        .ok_or("the package carries the document")?;
    let settings = Settings::new("Device/ferrobridge-test", NOW)
        .with_defaults(Defaults::at(NOW).with_language("en").with_territory("NL"));
    let received = mapping.to_openehr(&ReceivedDocument::read(&text)?, &settings)?;
    Ok(serde_json::from_str(received.composition())?)
}

// NOTE: R4 Composition.section.section: the example holds "Significant procedures" in a section of
// "Hx general Reported".
#[test]
fn a_procedure_in_a_section_inside_another_one_is_stored_with_its_period()
-> Result<(), Box<dyn Error>> {
    let composition = stored(
        hdr_package(),
        "Bundle-bundle-swart.json",
        &crate::discharge_mapped::mapping()?,
    )?;
    // NOTE: AM Release-2.3.0, Archetype Identification: an ADL 2 archetype id carries its full version.
    let is_procedure = |entry: &&Value| {
        entry["archetype_node_id"]
            .as_str()
            .and_then(|node| node.strip_prefix("openEHR-EHR-ACTION.procedure.v1"))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    };
    let procedures: Vec<&Value> = composition["content"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|section| section["items"].as_array().into_iter().flatten())
        .filter(is_procedure)
        .collect();
    let [procedure] = procedures.as_slice() else {
        return Err(format!(
            "{} procedures are stored: {}",
            procedures.len(),
            composition["content"]
        )
        .into());
    };
    let written = procedure.to_string();
    for stated in SECTIO {
        if !written.contains(stated) {
            return Err(format!("{stated} is not stored: {written}").into());
        }
    }
    Ok(())
}

/// The answer and the composition for the official discharge report with medicines in a
/// `Medication` of their own, an implant and results that belong to another one.
fn novak() -> Result<(Value, ReceivedComposition), Box<dyn Error>> {
    letter("Bundle-DischargeBundle-Novak-Petr-Subsections.json")
}

/// The official discharge report `name` with the answer and the composition for it.
fn letter(name: &str) -> Result<(Value, ReceivedComposition), Box<dyn Error>> {
    let (_, text) = documents(hdr_package())?
        .into_iter()
        .find(|(file, _)| file == name)
        .ok_or("the package carries the document")?;
    let settings = Settings::new("Device/ferrobridge-test", NOW)
        .with_defaults(Defaults::at(NOW).with_language("en").with_territory("NL"));
    let mapping = crate::discharge_mapped::mapping()?;
    let received = mapping.to_openehr(&ReceivedDocument::read(&text)?, &settings)?;
    Ok((serde_json::from_str(&text)?, received))
}

// HDR 1.0.0 sectionPharmacotherapy (LOINC 87232-5) is "Drug treatment discontinued before
// discharge", and this letter lists medicines there that go on: neither side is taken for the truth.
#[test]
fn each_medicine_device_and_result_that_is_not_stored_is_named() -> Result<(), Box<dyn Error>> {
    let (document, received) = novak()?;
    let told = told(&received);
    let composition: Value = serde_json::from_str(received.composition())?;
    let comment = composition["context"]["other_context"].to_string();
    let mut medicines = 0;
    for (place, entry) in (document["entry"].as_array().ok_or("the entries")?.iter()).enumerate() {
        let kind = entry["resource"]["resourceType"].as_str().ok_or("a type")?;
        if ["Medication", "Device", "Observation", "MedicationStatement"].contains(&kind) {
            let at = format!("Bundle.entry[{place}]");
            if !told.iter().any(|one| one.path == at) {
                return Err(format!("{at} ({kind}) is not named: {told:?}").into());
            }
        }
        if kind == "Medication" {
            medicines += 1;
            let name = entry["resource"]["code"]["text"].as_str().ok_or("a name")?;
            let opening = format!("a medicine the patient takes or took: {name}");
            let one = comment.split("\\n").find(|one| one.contains(&opening));
            let one = one.ok_or_else(|| format!("{opening}: {comment}"))?;
            for said in [
                ", status active, ",
                "Medikace",
                "LOINC 87232-5, for drug treatment discontinued before discharge",
                "while its own status is active: the two contradict each other, so ask",
            ] {
                if !one.contains(said) {
                    return Err(format!("{said} is not in: {one}").into());
                }
            }
        }
    }
    if comment.contains("stopped") {
        return Err(format!("nobody said that a medicine was stopped: {comment}").into());
    }
    let issues = &received.outcome().ok_or("the outcome")?.issue;
    let contradicted = (issues.iter())
        .filter_map(|issue| issue.details.as_ref()?.text.as_ref()?.value.as_deref())
        .filter(|text| text.contains("its own status is active: the two contradict each other"))
        .count();
    if contradicted != 3 {
        return Err(format!("{contradicted} medicines are told as contradicted").into());
    }
    if medicines != 3
        || composition["content"]
            .to_string()
            .contains("medication_order")
    {
        return Err(format!("{medicines} medicines: {}", composition["content"]).into());
    }
    Ok(())
}

#[test]
fn what_a_document_states_of_its_patient_is_told_once_without_a_value() -> Result<(), Box<dyn Error>>
{
    let (_, received) = novak()?;
    let issues = &received.outcome().ok_or("the outcome")?.issue;
    let about: Vec<_> = (issues.iter())
        .filter(|issue| {
            (issue.expression.iter())
                .filter_map(|path| path.value.as_deref())
                .any(|path| path.starts_with("Patient."))
        })
        .collect();
    let [one] = about.as_slice() else {
        return Err(format!("{} issues are about the patient", about.len()).into());
    };
    let said = serde_json::to_string(one)?;
    if !said.contains("\"Patient.contact\"") || said.contains("Nov") {
        return Err(said.into());
    }
    Ok(())
}

// The section of the hospital course refers to the stay, whose times are stored; its words are not.
#[test]
fn the_words_of_the_hospital_course_are_told_when_its_stay_is_stored() -> Result<(), Box<dyn Error>>
{
    let (_, received) = novak()?;
    let text = String::from("Composition.section[6].text");
    if received.not_carried().contains(&text) {
        return Ok(());
    }
    Err(format!("{:?}", received.not_carried()).into())
}

/// The words of the answer and the lines of the comment about the medicines of the official letter
/// `name`.
fn medicines_of(name: &str) -> Result<(Vec<String>, Vec<String>), Box<dyn Error>> {
    let (_, received) = letter(name)?;
    let answer = (received.outcome().ok_or("the outcome")?.issue.iter())
        .filter_map(|issue| issue.details.as_ref()?.text.as_ref()?.value.clone())
        .filter(|text| text.contains("87232-5"))
        .collect();
    let composition: Value = serde_json::from_str(received.composition())?;
    let comment = composition["context"]["other_context"].to_string();
    let lines = (comment.split("\\n"))
        .filter(|line| line.contains("87232-5"))
        .map(str::to_owned)
        .collect();
    Ok((answer, lines))
}

#[test]
fn a_medicine_that_was_just_started_is_never_told_as_ended() -> Result<(), Box<dyn Error>> {
    let (answer, lines) = medicines_of("Bundle-HDR-Luigi-De-Luca-Example.json")?;
    let contradicts = |said: &&String| said.contains("in-progress: the two contradict each other");
    if answer.iter().any(|said| contradicts(&said)) && lines.iter().any(|said| contradicts(&said)) {
        return Ok(());
    }
    Err(format!("{answer:#?} {lines:#?}").into())
}

#[test]
fn a_medicine_whose_status_says_nothing_of_its_use_is_left_to_ask() -> Result<(), Box<dyn Error>> {
    let (answer, lines) = medicines_of("Bundle-HDR-Reijer-Wolff-Example.json")?;
    if answer.is_empty() || lines.is_empty() {
        return Err("the letter has medicines in the section".into());
    }
    if let Some(said) = (answer.iter().chain(&lines)).find(|said| said.contains("contradict")) {
        return Err(said.as_str().into());
    }
    // A dose before an operation is over by itself, and a question about it teaches nobody.
    let doses: Vec<&String> = (lines.iter())
        .filter(|line| line.contains("a medicine that was given"))
        .collect();
    match doses.iter().find(|line| line.contains("ask")) {
        None if !doses.is_empty() => Ok(()),
        _ => Err(format!("{lines:#?}").into()),
    }
}
