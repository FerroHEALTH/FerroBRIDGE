// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The times openEHR requires of a composition and a resource may not state.
//!
//! One that nobody stated is filled, named as filled and read back as none. The
//! composer is too, so what a reader requires of an author is told here as well.
//! A report that states none takes the one of its results.
//!
//! The results of a `DiagnosticReport` stand in one event of an openEHR
//! `OBSERVATION`, and that event has one time. A report without `effective[x]`
//! takes it from its results, and each of them then reads back with it. R4
//! has `Observation.effective[x]` 0..1, so a result may state none; the event
//! would give it the time of the result beside it, so the run refuses. No
//! specification governs the refusal: our own design.

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::composition::RmPosition;
use openehr_mapping_core::composition::audit::words_of;
use openehr_mapping_core::index::ResolvedNode;
use openehr_mapping_core::index::paths::FlatId;

use crate::engine::absent::DATA_ABSENT_REASON;
use crate::engine::absent::TIME_NOT_STATED;
use crate::engine::arrival::Arrival;
use crate::engine::outcome::Location;
use crate::engine::outcome::Loss;
use crate::engine::outcome::Outcome;
use crate::engine::outcome::Warning;
use crate::engine::traverse::Binding;
use crate::engine::traverse::Run;
use crate::engine::traverse::error::EngineError;
use crate::resolve::program::mapping::Mapping;
use crate::resolve::program::target::OpenehrTarget;
use crate::tree::Occurrence;
use crate::tree::element::Field;
use crate::tree::element::Move;
use crate::tree::element::Table;

/// The resource whose results share one event.
const REPORT: &str = "DiagnosticReport";

/// The element of a result that states its time.
const TIME: &str = "Observation.effective";

/// The elements of a result, a member of a panel included.
const MEMBER: &str = "Observation.";

/// Checks that no result of the report `document` is given the time of
/// another: `arrived` was stored, and so was `displaced` until another value
/// took its place.
///
/// # Errors
///
/// Returns [`EngineError::TimeOfAnother`] for the first result that states no
/// time the record can hold while another one gave the event its time.
pub(super) fn own(
    document: &Value,
    arrived: &[Arrival],
    displaced: &[Arrival],
) -> Result<(), EngineError> {
    let Value::Object(report) = document else {
        return Ok(());
    };
    if report.get("resourceType").and_then(Value::as_str) != Some(REPORT)
        || report.keys().any(|name| name.starts_with("effective"))
    {
        return Ok(());
    }
    let results: Vec<(usize, &str)> = report
        .get("result")
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .enumerate()
        .filter_map(|(index, result)| Some((index, result.get("reference")?.as_str()?)))
        .collect();
    let arrivals = || arrived.iter().chain(displaced);
    let states_time = |arrival: &Arrival| {
        arrival
            .location()
            .fhir()
            .is_some_and(|path| path.starts_with(TIME))
    };
    if !arrivals().any(states_time) {
        return Ok(());
    }
    let stored = |literal: &str| arrivals().any(|arrival| arrival.reference() == Some(literal));
    let timed = |literal: &str| {
        arrivals().any(|arrival| arrival.reference() == Some(literal) && states_time(arrival))
    };
    // A result that left nothing in the record is given no time either.
    let refuse = |result: String| Err(EngineError::TimeOfAnother { result });
    if let Some((index, _)) = results
        .iter()
        .find(|(_, literal)| stored(literal) && !timed(literal))
    {
        return refuse(format!("{REPORT}.result[{index}]"));
    }
    // A member of a panel stands in the same event, and the report does not name it itself.
    let member = arrivals().any(|arrival| {
        arrival
            .location()
            .fhir()
            .is_some_and(|path| path.starts_with(MEMBER))
            && arrival.reference().is_some_and(|literal| {
                !timed(literal) && !results.iter().any(|(_, result)| *result == literal)
            })
    });
    if member {
        return refuse(format!("{REPORT}.result.resolve().hasMember"));
    }
    Ok(())
}

/// What a resource lacks when nobody stated it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lacks {
    /// The time of what it describes, held in a member of its own.
    Time,
    /// Its author, a `Reference`.
    Author,
    /// Its authors, a list of `Reference`s.
    Authors,
}

/// A resource whose time or author a reader requires.
struct Expected {
    /// What it lacks.
    lacks: Lacks,
    /// The resource type.
    kind: &'static str,
    /// The profile that requires the element, where the type alone does not.
    profile: Option<&'static str>,
    /// The start of the name of the element.
    element: &'static str,
    /// The member that holds an extension of the element.
    member: &'static str,
}

impl Expected {
    /// Returns whether `resource` is one of these.
    fn is(&self, resource: &Object) -> bool {
        let claims = |profile: &str| {
            resource
                .get("meta")
                .and_then(|meta| meta.get("profile")?.as_array())
                .is_some_and(|claimed| claimed.iter().any(|one| one.as_str() == Some(profile)))
        };
        resource.get("resourceType").and_then(Value::as_str) == Some(self.kind)
            && self.profile.is_none_or(claims)
    }
}

/// The profile of a laboratory result.
const RESULT: &str =
    "http://hl7.eu/fhir/laboratory/StructureDefinition/Observation-resultslab-eu-lab";

/// The profile of a prescription.
const PRESCRIPTION: &str = "http://hl7.eu/fhir/mpd/StructureDefinition/MedicationRequest-eu-mpd";

/// The profile of a medicine a discharge report lists.
const DISCHARGE_MEDICINE: &str =
    "http://hl7.eu/fhir/base/StructureDefinition/medicationRequest-eu-core";

/// Each resource whose time or author a reader requires.
///
/// R4 has `Composition.date`, `Immunization.occurrence[x]` and
/// `MedicationAdministration.effective[x]` 1..1, and the International Patient
/// Summary 2.0.1 has `Procedure.performed[x]` 1..1 (`Procedure-uv-ips`). HL7
/// Europe Laboratory Report 2.1.0 has `Observation.effective[x]` 1..1 of a
/// result ([`RESULT`]), and R4 itself 0..1. R4 has `Composition.author` 1..*,
/// and HL7 Europe Medication Prescription and Dispense 1.0.0 has
/// `MedicationRequest.requester` 1..1 ([`PRESCRIPTION`]).
/// The discharge report writes [`DISCHARGE_MEDICINE`], and MyHealth@EU Hospital
/// Discharge Report 9.2.0 has its `requester` 1..1
/// (`medicationRequest-hdr-myhealtheu`).
const EXPECTED: [Expected; 8] = [
    Expected {
        lacks: Lacks::Authors,
        kind: "Composition",
        profile: None,
        element: "author",
        member: "author",
    },
    Expected {
        lacks: Lacks::Author,
        kind: "MedicationRequest",
        profile: Some(PRESCRIPTION),
        element: "requester",
        member: "requester",
    },
    Expected {
        lacks: Lacks::Author,
        kind: "MedicationRequest",
        profile: Some(DISCHARGE_MEDICINE),
        element: "requester",
        member: "requester",
    },
    Expected {
        lacks: Lacks::Time,
        kind: "Composition",
        profile: None,
        element: "date",
        member: "_date",
    },
    Expected {
        lacks: Lacks::Time,
        kind: "Immunization",
        profile: None,
        element: "occurrence",
        member: "_occurrenceDateTime",
    },
    Expected {
        lacks: Lacks::Time,
        kind: "MedicationAdministration",
        profile: None,
        element: "effective",
        member: "_effectiveDateTime",
    },
    Expected {
        lacks: Lacks::Time,
        kind: "Observation",
        profile: Some(RESULT),
        element: "effective",
        member: "_effectiveDateTime",
    },
    Expected {
        lacks: Lacks::Time,
        kind: "Procedure",
        profile: None,
        element: "performed",
        member: "_performedDateTime",
    },
];

/// Says in each resource of `outcome`, the answer for `composition`, that its
/// time or its author is not known where it lacks one of [`EXPECTED`] and nobody
/// stated that of the composition.
///
/// "unknown" is "The value is expected to exist but is not known"
/// (<https://hl7.org/fhir/R4/valueset-data-absent-reason.html>).
pub(super) fn unknown(outcome: &mut Outcome<Value>, composition: &CanonicalComposition) {
    for resource in outcome.resources_mut() {
        let Value::Object(resource) = resource else {
            continue;
        };
        for expected in &EXPECTED {
            let holds = |name: &str| name.trim_start_matches('_').starts_with(expected.element);
            if !expected.is(resource) || resource.keys().any(|name| holds(name)) {
                continue;
            }
            let unstated = match expected.lacks {
                Lacks::Time => composition.shown().lacks_a_time(),
                Lacks::Author | Lacks::Authors => composition.has_no_stated_composer(),
            };
            if unstated {
                let absent = match expected.lacks {
                    Lacks::Time | Lacks::Author => absent(),
                    Lacks::Authors => Value::Array(vec![absent()]),
                };
                resource.insert(String::from(expected.member), absent);
            }
        }
    }
}

/// Returns an element that holds the reason alone that its value is not known.
fn absent() -> Value {
    let text = |value: &str| Value::String(String::from(value));
    let mut extension = Object::new();
    extension.insert(String::from("url"), text(DATA_ABSENT_REASON));
    extension.insert(String::from("valueCode"), text("unknown"));
    let mut absent = Object::new();
    absent.insert(
        String::from("extension"),
        Value::Array(vec![Value::Object(extension)]),
    );
    Value::Object(absent)
}

/// Each profile that requires the time its element states (`min` 1), of the
/// elements whose openEHR time is mandatory too.
///
/// R4 itself has `Immunization.occurrence[x]` 1..1, so the definition of that type
/// stands for every profile of it.
const REQUIRED: [(&str, &str); 7] = [
    (
        "http://hl7.eu/fhir/mpd/StructureDefinition/MedicationRequest-eu-mpd",
        "MedicationRequest.authoredOn",
    ),
    (
        "http://hl7.eu/fhir/base/StructureDefinition/procedure-eu-core",
        "Procedure.performed[x]",
    ),
    (
        "http://hl7.eu/fhir/hdr/StructureDefinition/medicationAdministration-eu-hdr",
        "MedicationAdministration.effective[x]",
    ),
    (RESULT, "Observation.effective[x]"),
    (
        "http://hl7.org/fhir/uv/ips/StructureDefinition/Observation-pregnancy-status-uv-ips",
        "Observation.effective[x]",
    ),
    (
        "http://hl7.org/fhir/StructureDefinition/bodyweight",
        "Observation.effective[x]",
    ),
    (IMMUNIZATION, "Immunization.occurrence[x]"),
];

/// The definition of a vaccination.
const IMMUNIZATION: &str = "http://hl7.org/fhir/StructureDefinition/Immunization";

/// The profiles of a stay that is sent as a resource of its own: that of a
/// stay, and that of the visit HL7 v2 messages tell of.
///
/// A stay a discharge report holds is mapped as part of that report, which is
/// stored without the start, since a refusal would lose the letter.
const STAYS: [&str; 2] = [
    "http://hl7.eu/fhir/hdr/StructureDefinition/encounter-eu-hdr",
    "https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-visit",
];

/// Checks that `document` states the time the `profile` it is mapped as
/// requires, and that a stay with an end has a start.
///
/// The element is there when it has a value or an extension, so a sender that
/// says why it has no time (R4 data-absent-reason) meets the profile. An empty
/// list of extensions says nothing, so it does not.
///
/// # Errors
///
/// Returns [`EngineError::NoTime`] naming the element that is missing, and
/// [`EngineError::EndWithoutStart`] for a stay ([`STAYS`]) whose start would be
/// filled with a time after its end.
pub(super) fn required(profile: &str, document: &Value) -> Result<(), EngineError> {
    let Value::Object(members) = document else {
        return Ok(());
    };
    if STAYS.contains(&profile)
        && members
            .get("period")
            .is_some_and(|period| period.get("end").is_some() && period.get("start").is_none())
    {
        return Err(EngineError::EndWithoutStart);
    }
    for (_, element) in REQUIRED
        .iter()
        .filter(|(url, _)| *url == profile || *url == IMMUNIZATION)
    {
        let Some((kind, name)) = element.split_once('.') else {
            continue;
        };
        let name = name.trim_end_matches("[x]");
        let states = |(key, value): (&String, &Value)| match key.strip_prefix('_') {
            Some(key) => {
                let extensions = value.get("extension").and_then(Value::as_array);
                key.starts_with(name) && extensions.is_some_and(|held| !held.is_empty())
            }
            None => key.starts_with(name),
        };
        if members.get("resourceType").and_then(Value::as_str) == Some(kind)
            && !members.iter().any(states)
        {
            return Err(EngineError::NoTime {
                element: (*element).to_owned(),
                profile: profile.to_owned(),
            });
        }
    }
    Ok(())
}

/// The profile of the reports whose results a later message finds again by their
/// time, so one is refused when it has neither a time nor the extension
/// [`TIME_NOT_STATED`]. An HL7 v2 message without a time has the extension: it
/// is stored, and its times are named as filled.
///
/// HL7 v2.5.1 §7.4.1.7 makes OBR-7 the time of the observation. No specification
/// governs the refusal: our own design.
const FOUND_BY_TIME: &str =
    "https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-laboratory-report";

/// The latest time a report whose time nobody states can be of.
pub(super) struct Latest<'a> {
    /// The place of the extension that holds it.
    pub(super) index: usize,
    /// The time.
    pub(super) time: &'a str,
}

/// Returns the latest time `document`, mapped as `profile`, can be of when it
/// is a report ([`FOUND_BY_TIME`]) that states none. Every mandatory time of
/// its composition is filled with it.
///
/// # Errors
///
/// Returns [`EngineError::NoTime`] for such a report without the extension.
pub(super) fn latest<'a>(
    profile: &str,
    document: &'a Value,
) -> Result<Option<Latest<'a>>, EngineError> {
    let Value::Object(report) = document else {
        return Ok(None);
    };
    if profile != FOUND_BY_TIME || report.keys().any(|name| name.starts_with("effective")) {
        return Ok(None);
    }
    report
        .get("extension")
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .enumerate()
        .filter(|(_, one)| one.get("url").and_then(Value::as_str) == Some(TIME_NOT_STATED))
        .find_map(|(index, one)| {
            let time = one.get("valueDateTime")?.as_str()?;
            Some(Some(Latest { index, time }))
        })
        .ok_or_else(|| EngineError::NoTime {
            element: format!("{REPORT}.effective[x]"),
            profile: profile.to_owned(),
        })
}

/// The element that ends a period.
const PERIOD_END: &str = "Period.end";

/// The path of the start of a composition, whose context has no audit of its own.
const CONTEXT_START: &str = "/context/start_time";

/// A mandatory time the document states in words.
pub(super) struct Worded {
    /// The node of the time.
    pub(super) flat_id: FlatId,
    /// Its instance.
    pub(super) positions: Vec<RmPosition>,
    /// The words.
    pub(super) words: String,
    /// The element that holds them.
    location: Location,
}

/// The time of an action that is over, whose end the document leaves out.
pub(super) struct Begun {
    /// The node of the time.
    pub(super) flat_id: FlatId,
    /// Its instance.
    pub(super) positions: Vec<RmPosition>,
    /// The start the document states, which the time is filled with.
    pub(super) start: String,
}

/// Returns whether `node` is `ACTION.time`.
fn is_of_action(node: &ResolvedNode) -> bool {
    node.aql_path()
        .as_str()
        .strip_suffix("/time")
        .and_then(|entry| entry.rsplit('/').next())
        .is_some_and(|entry| entry.contains("-ACTION."))
}

/// Returns the member that holds the choice `element` is a part of in words,
/// such as `occurrenceString`.
fn in_words(element: &Field) -> Option<&str> {
    element
        .rivals()
        .iter()
        .map(String::as_str)
        .find(|rival| rival.ends_with("String"))
}

/// Returns whether `node` is a time the RM makes mandatory: the start of a
/// composition, the origin of a history, or the time of an event or an action.
pub(super) fn is_mandatory(node: &ResolvedNode) -> bool {
    let path = node.aql_path().as_str();
    ["/time", "/origin", "/start_time"]
        .iter()
        .any(|attribute| path.ends_with(attribute))
}

impl<T: Table + ?Sized> Run<'_, T> {
    /// Notes that the times the run fills come from the extension `latest` was
    /// read from, so the extension is in the record.
    pub(super) fn note_latest(&mut self, latest: &Latest<'_>) {
        let path = format!("{REPORT}.extension[{}]", latest.index);
        let location = Location::default().with_fhir(path);
        self.reads.push(location.clone());
        self.arrivals
            .begin("latest", (&Occurrence::default(), &[]), None, location);
        self.arrivals.keep(None);
        self.arrivals.end();
    }

    /// Notes the mandatory time `mapping` writes when the document states it in
    /// another type than the one the mapping reads, such as a `Period` for a
    /// `dateTime`: somebody stated that time, so it is none to fill.
    ///
    /// One stated in words, such as `Immunization.occurrenceString`, is kept in the
    /// audit of its node beside what it is filled with
    /// ([`openehr_mapping_core::composition::audit`]).
    ///
    /// The time of an action the mapping reads from the end of a period is
    /// filled with the start of one that states no end. Nobody stated when the
    /// step was reached, and the time of the run would show a procedure of years
    /// ago as one of today to a reader that does not ask the audit.
    pub(super) fn note_unread_time(&mut self, mapping: &Mapping, parent: &Binding) {
        let (Some(fhir), Some(openehr)) = (mapping.fhir(), mapping.openehr()) else {
            return;
        };
        if !is_mandatory(openehr.node()) {
            return;
        }
        let Some(Move::Member(element)) = fhir.resolved().moves().first() else {
            return;
        };
        let document = self.document_for(fhir);
        if fhir.resolved().leaf() == PERIOD_END
            && is_of_action(openehr.node())
            && let Some(start) = document
                .get(element.key())
                .and_then(|period| period.get("start")?.as_str())
                .map(String::from)
        {
            self.begun_times.push(Begun {
                flat_id: openehr.node().flat_id().clone(),
                positions: self.bound_positions(openehr, parent),
                start,
            });
            return;
        }
        if !element
            .rivals()
            .iter()
            .any(|rival| document.get(rival).is_some())
        {
            return;
        }
        let words = in_words(element)
            .filter(|_| openehr.node().aql_path().as_str() != CONTEXT_START)
            .and_then(|member| document.get(member)?.as_str())
            .map(String::from);
        self.unread_times.push(openehr.node().flat_id().clone());
        if let Some(words) = words {
            let location = self.locate(mapping, &parent.fhir);
            self.arrives(mapping.name(), Some(fhir), (&parent.fhir, &[]));
            self.arrivals.keep(None);
            self.arrivals.end();
            self.reads.push(location.clone());
            self.worded_times.push(Worded {
                flat_id: openehr.node().flat_id().clone(),
                positions: self.bound_positions(openehr, parent),
                words,
                location,
            });
        }
    }

    /// Names each time the document states in words as lost, for a composition
    /// that has no audit to keep them in.
    pub(super) fn lose_worded_times(&mut self) {
        for worded in core::mem::take(&mut self.worded_times) {
            self.warnings
                .push(Warning::new(Loss::NotStored, worded.location));
        }
    }

    /// Writes the words the mandatory time `mapping` reads was stated in, when the
    /// composition holds them in its place.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::Template`] when the template cannot answer for the
    /// node of the time.
    pub(super) fn write_worded_time(
        &mut self,
        mapping: &Mapping,
        parent: &Binding,
    ) -> Result<(), EngineError> {
        let (Some(fhir), Some(openehr), Some(composition)) =
            (mapping.fhir(), mapping.openehr(), self.composition)
        else {
            return Ok(());
        };
        let [Move::Member(element)] = fhir.resolved().moves() else {
            return Ok(());
        };
        let Some(member) = in_words(element).filter(|_| is_mandatory(openehr.node())) else {
            return Ok(());
        };
        let positions = self.bound_positions(openehr, parent);
        let words = self
            .index
            .entry_pointer(composition, openehr.node(), &positions)
            .map_err(|source| EngineError::Template {
                mapping: String::from(mapping.name()),
                node: String::from(openehr.node().aql_path().as_str()),
                source: Box::new(source),
            })?
            .and_then(|pointer| words_of(composition.document(), &pointer).map(String::from));
        if let (Some(words), Value::Object(resource)) = (words, self.document_for_mut(fhir)) {
            resource.insert(String::from(member), Value::String(words));
        }
        Ok(())
    }

    /// Returns whether `target`, which no mapping wrote, is a mandatory time
    /// nobody stated, which the run fills and names as filled.
    pub(super) fn is_left_to_fill(&self, target: &OpenehrTarget) -> bool {
        is_mandatory(target.node()) && !self.unread_times.contains(target.node().flat_id())
    }
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Value;

    use super::FOUND_BY_TIME;
    use super::REQUIRED;
    use super::STAYS;
    use super::TIME_NOT_STATED;
    use super::latest;
    use super::required;
    use crate::engine::traverse::error::EngineError;

    /// The prescription profile, which has `authoredOn` 1..1.
    const PRESCRIPTION: &str = REQUIRED[0].0;

    fn check(profile: &str, members: &str) -> Result<(), EngineError> {
        let document = format!(r#"{{"resourceType":"MedicationRequest"{members}}}"#);
        let document: Value = serde_json::from_str(&document).expect("the document parses");
        required(profile, &document)
    }

    #[test]
    fn a_prescription_without_its_date_is_refused_by_name() {
        let refused = check(PRESCRIPTION, "").expect_err("the date is required");
        assert!(refused.to_string().contains("MedicationRequest.authoredOn"));
    }

    #[test]
    fn a_date_and_the_reason_it_is_missing_both_meet_the_profile() {
        for members in [
            r#","authoredOn":"2019-03-01""#,
            r#","_authoredOn":{"extension":[{"url":"http://hl7.org/fhir/StructureDefinition/data-absent-reason","valueCode":"unknown"}]}"#,
        ] {
            assert!(check(PRESCRIPTION, members).is_ok(), "{members}");
        }
    }

    #[test]
    fn a_vaccination_states_its_date_or_why_it_has_none_in_every_profile() {
        let sent = |members: &str| {
            let document = format!(r#"{{"resourceType":"Immunization"{members}}}"#);
            let document: Value = serde_json::from_str(&document).expect("the document parses");
            required("https://example.org/fhir/dose", &document)
        };
        for members in [
            "",
            r#","_occurrenceDateTime":{"extension":[]}"#,
            r#","_occurrenceDateTime":{"id":"when"}"#,
        ] {
            let refused = sent(members).expect_err("R4 requires the date");
            assert!(
                refused.to_string().contains("Immunization.occurrence[x]"),
                "{members}"
            );
        }
        for members in [
            r#","occurrenceDateTime":"2019-03-01""#,
            r#","occurrenceString":"as a child""#,
            r#","_occurrenceDateTime":{"extension":[{"url":"http://hl7.org/fhir/StructureDefinition/data-absent-reason","valueCode":"unknown"}]}"#,
        ] {
            assert!(sent(members).is_ok(), "{members}");
        }
    }

    /// The latest time a report of `profile` with `members` can be of.
    fn latest_of(profile: &str, members: &str) -> Result<Option<String>, EngineError> {
        let document = format!(r#"{{"resourceType":"DiagnosticReport"{members}}}"#);
        let document: Value = serde_json::from_str(&document).expect("the document parses");
        Ok(latest(profile, &document)?.map(|latest| latest.time.to_owned()))
    }

    #[test]
    fn a_report_found_by_its_time_is_refused_with_neither_a_time_nor_the_extension() {
        let empty = format!(r#","extension":[{{"url":"{TIME_NOT_STATED}"}}]"#);
        for members in ["", r#","_effectiveDateTime":{"extension":[]}"#, &empty] {
            let refused = latest_of(FOUND_BY_TIME, members).expect_err("it has no time");
            assert!(
                refused
                    .to_string()
                    .contains("DiagnosticReport.effective[x]"),
                "{members}: {refused}"
            );
        }
        let other = "http://hl7.org/fhir/StructureDefinition/DiagnosticReport";
        assert_eq!(latest_of(other, "").expect("another profile"), None);
    }

    #[test]
    fn the_latest_time_counts_only_where_the_report_states_none() {
        let extension =
            format!(r#","extension":[{{"url":"{TIME_NOT_STATED}","valueDateTime":"2026-09-30"}}]"#);
        assert_eq!(
            latest_of(FOUND_BY_TIME, &extension).expect("it is stored"),
            Some(String::from("2026-09-30"))
        );
        let stated = format!(r#"{extension},"effectiveDateTime":"2026-09-29""#);
        assert_eq!(
            latest_of(FOUND_BY_TIME, &stated).expect("it is stored"),
            None
        );
    }

    #[test]
    fn a_profile_that_leaves_the_date_open_refuses_nothing() {
        assert!(
            check(
                "http://hl7.org/fhir/StructureDefinition/MedicationRequest",
                ""
            )
            .is_ok()
        );
    }

    #[test]
    fn a_stay_with_an_end_and_no_start_is_refused_under_each_of_its_profiles() {
        let end = r#","period":{"end":"2026-03-05T10:00:00+01:00"}"#;
        let why = r#","period":{"end":"2026-03-05T10:00:00+01:00","_start":{"extension":[{
            "url":"http://hl7.org/fhir/StructureDefinition/data-absent-reason",
            "valueCode":"unknown"}]}}"#;
        for profile in STAYS {
            for period in [end, why] {
                let refused = check(profile, period).expect_err("the start is missing");
                assert!(
                    refused.to_string().contains("Encounter.period.start"),
                    "{profile}"
                );
            }
        }
    }
}
