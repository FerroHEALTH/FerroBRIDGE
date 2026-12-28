// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The results of a report that the composition would hold as good     // An observation that is mapped by itself has no report that could speak for its status.
    found.contained = !asked.is_empty()
        && contained(document).iter().all(|one| {s.
//!
//! An archetype such as the one of an electrocardiogram holds the values of a
//! report in one event, with one time and no status of each value. A result that
//! was withdrawn, that is of another time than its report, or that nobody verified
//! while a person concluded the report, would read back as a value like the others.
//! [`unfit`] names each one. A result whose status the composition holds, as a
//! laboratory result does, stands for itself and is never named. Neither is a value
//! stored without the note that came with it, which may say that a drug was given
//! before or that two leads were exchanged. Nor are two numbers of one code whose notes
//! differ: the event has one comment, so a volume before a drug would read as one after
//! it. A panel with no value of its own is an event of its own and is not asked. Neither
//! is a result with an archetype of its own inside the event, such as each analyte of a
//! laboratory test: that one has a place for its status, and its mapping answers for it. No
//! specification governs this: our own design.

use std::collections::BTreeSet;

use fhir_types::codec::Value;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_rm::v1_2::paths::RmPath;
use openehr_rm::v1_2::paths::is_archetype_root_node_id;

use super::Missing;
use super::Weight;
use super::contained;
use super::covers;
use super::local;
use super::paths_of;
use super::settled::agree;
use super::settled::member;
use super::turned::Turned;
use super::turned::is_panel;
use crate::engine::arrival::Arrival;
use crate::engine::outcome::Location;
use crate::engine::seam::ReferenceSource;
use crate::resolve::program::binding::ResourceType;

/// The resource whose results share one event.
const REPORT: &str = "DiagnosticReport";

/// The start of the path of what a person concluded in a report, in words or in codes.
const CONCLUSION: &str = "DiagnosticReport.conclusion";

/// The element that says whether a result stands.
const STATUS: &str = "Observation.status";

/// The elements of a result that say what was measured, and how much.
const MEASURED: [&str; 2] = ["Observation.code", "Observation.value"];

/// The element that holds the remarks on a result.
const NOTE: &str = "Observation.note";

/// The statuses of a report that takes its results back (R4 diagnostic-report-status).
const TAKEN_BACK: [&str; 2] = ["cancelled", "entered-in-error"];

/// The statuses of a result that a person verified (R4 observation-status).
const VERIFIED: [&str; 3] = ["final", "amended", "corrected"];

/// The status of a result that nobody verified yet.
const PRELIMINARY: &str = "preliminary";

/// What was found of the results that stand in the event of their report.
#[derive(Debug, Default)]
pub struct Judged {
    /// The element that makes a result unfit, of each that is.
    unfit: Vec<Turned>,
    /// The places in the Bundle of the results that were asked.
    entries: BTreeSet<usize>,
    /// Whether the mapped resource contains stored results and each of them was asked.
    contained: bool,
}

impl Judged {
    /// Returns `turned`, less what it says of the status of a result that was asked,
    /// with each result that is unfit.
    ///
    /// [`super::turned::turned`] asks of one resource alone, to which an early value is
    /// no result yet. Here its report has said whether it reads back as an early one.
    #[must_use]
    pub fn settle(self, mut turned: Vec<Turned>) -> Vec<Turned> {
        turned.retain(|one| {
            let asked = one
                .entry()
                .map_or(self.contained, |place| self.entries.contains(&place));
            !(asked && one.path() == STATUS)
        });
        for one in self.unfit {
            if !turned.contains(&one) {
                turned.push(one);
            }
        }
        turned
    }

    /// Names the element at `path` of the result at `place`, once.
    fn name(&mut self, place: Option<usize>, path: String) {
        let one = Turned::new(place, path);
        if !self.unfit.contains(&one) {
            self.unfit.push(one);
        }
    }
}

/// Returns the element that makes each such result unfit for the event of its report.
///
/// It asks of `document`, the resource the run mapped, and of each entry of the
/// Bundle the run reached: `entry` answers it, with its place, for a literal
/// reference. `arrived` is what the composition holds and `reads` what a mapping
/// read, which a status its mapping always gives back is among. `index` is the template
/// of the composition.
#[must_use]
pub fn unfit<'a>(
    document: &'a Value,
    entry: &dyn Fn(&str) -> Option<(usize, &'a Value)>,
    (arrived, reads): (&[Arrival], &[Location]),
    index: &WebTemplateIndex,
) -> Judged {
    let mut reports: Vec<(Option<&str>, &Value)> = vec![(None, document)];
    for literal in arrived.iter().filter_map(Arrival::reference) {
        if reports.iter().all(|(held, _)| *held != Some(literal))
            && let Some((_, resource)) = entry(literal)
        {
            reports.push((Some(literal), resource));
        }
    }
    let mut found = Judged::default();
    let mut asked: BTreeSet<&str> = BTreeSet::new();
    for (reference, report) in reports {
        if text(report, "resourceType") != Some(REPORT) {
            continue;
        }
        let concluded = paths_of(arrived, reference)
            .iter()
            .any(|path| path.starts_with(CONCLUSION));
        let mut standing: Vec<(Option<usize>, &Value)> = Vec::new();
        for literal in results_of(report) {
            let held = paths_of(arrived, Some(literal));
            if held.is_empty()
                || held.contains(&STATUS)
                || has_own_archetype(arrived, literal, index)
            {
                continue;
            }
            let (place, result) = match entry(literal) {
                Some((place, result)) => (Some(place), result),
                None => match contained(report)
                    .iter()
                    .find(|one| local(one).as_deref() == Some(literal))
                {
                    Some(result) => (None, result),
                    None => continue,
                },
            };
            found.entries.extend(place);
            if place.is_none() && reference.is_none() {
                asked.insert(literal);
            }
            // A mapping stores such a panel as an event with its own time, and its members say
            // themselves whether they stand.
            if matches!(result, Value::Object(members) if is_panel(members)) {
                continue;
            }
            let verified_alone = concluded && !gives_back(result, literal, reads);
            let path = against(result, report, verified_alone)
                .or_else(|| is_bare(result, &held).then(|| String::from(NOTE)));
            match path {
                Some(path) => found.name(place, path),
                None => standing.push((place, result)),
            }
        }
        for &(place, result) in &standing {
            if standing
                .iter()
                .any(|&(_, other)| differ_in_notes(result, other))
            {
                found.name(place, String::from(NOTE));
            }
        }
    }
    found.contained = contained(document).iter().all(|one| {
        local(one).is_none_or(|literal| {
            text(one, "resourceType") != Some("Observation")
                || paths_of(arrived, Some(&literal)).is_empty()
                || asked.contains(literal.as_str())
        })
    });
    found
}

/// Returns what [`unfit`] names of `document`, a resource that is written by itself, each
/// as an element whose loss changes what the resource says.
///
/// `references` answers a result that `document` does not contain. The status of the
/// report, and the status and the time of a result it contains, are left to
/// [`super::missing`], which weighs them already.
#[must_use]
pub fn unfit_alone(
    document: &Value,
    references: &dyn ReferenceSource,
    taken: (&[Arrival], &[Location]),
    index: &WebTemplateIndex,
) -> Vec<Missing> {
    let kind = ResourceType::new("Observation");
    let results: Vec<(&str, Value)> = results_of(document)
        .filter(|literal| !literal.starts_with('#'))
        // NOTE: no specification governs this: our own design; the run read each result it stored from this
        // source, so one it does not answer left nothing in the composition.
        .filter_map(|literal| Some((literal, references.fetch(literal, &kind).ok().flatten()?)))
        .collect();
    let entry = |literal: &str| {
        results
            .iter()
            .enumerate()
            .find(|(_, (held, _))| *held == literal)
            .map(|(place, (_, result))| (place, result))
    };
    let mut found: Vec<Missing> = unfit(document, &entry, taken, index)
        .unfit
        .into_iter()
        .filter(|one| {
            one.path() == NOTE || one.entry().is_some() && !one.path().starts_with(REPORT)
        })
        .map(|one| Missing {
            weight: Weight::Meaning,
            path: one.path().to_owned(),
            code: None,
            excluded: false,
        })
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

/// Returns the literal reference to each result `report` lists.
fn results_of(report: &Value) -> impl Iterator<Item = &str> {
    let results = report.get("result").and_then(Value::as_array);
    results
        .into_iter()
        .flatten()
        .filter_map(|result| text(result, "reference"))
}

/// Whether what was measured by the result `literal` stands in an archetype of its own
/// inside the entry, as an analyte of a laboratory test does.
fn has_own_archetype(arrived: &[Arrival], literal: &str, index: &WebTemplateIndex) -> bool {
    arrived
        .iter()
        .filter(|arrival| {
            arrival.reference() == Some(literal)
                && arrival
                    .location()
                    .fhir()
                    .is_some_and(|path| MEASURED.iter().any(|outer| covers(outer, path)))
        })
        .flat_map(Arrival::places)
        // NOTE: no specification governs this: our own design; the run wrote each place by this index, so
        // one the index does not know is of no archetype.
        .filter_map(|place| index.node_by_flat_id(place.node()).ok())
        .any(|node| is_in_a_cluster(node.rm_path()))
}

/// Whether the innermost archetype that `path` leads through is a `CLUSTER`.
fn is_in_a_cluster(path: &RmPath) -> bool {
    path.segments
        .iter()
        .rev()
        .filter_map(|segment| segment.predicate.archetype_node_id.as_deref())
        .find(|id| is_archetype_root_node_id(id))
        .and_then(|id| id.split('.').next())
        .is_some_and(|class| class.ends_with("-CLUSTER"))
}

/// Whether `result` and `other` have a code in common and different notes, as a volume
/// before a drug and one after it do.
///
/// A result in words, such as a finding, says itself what it is, so it is never one of
/// the two.
fn differ_in_notes(result: &Value, other: &Value) -> bool {
    let in_words = |one: &Value| {
        member(one, "value")
            .is_some_and(|(key, _)| ["valueString", "valueCodeableConcept"].contains(&key))
    };
    !in_words(result)
        && !in_words(other)
        && !names_of(result).is_disjoint(&names_of(other))
        && remarks_of(result) != remarks_of(other)
}

/// Returns each code of `result` and the text of its code, by one of which a mapping
/// tells what was measured.
fn names_of(result: &Value) -> BTreeSet<&str> {
    let Some(code) = result.get("code") else {
        return BTreeSet::new();
    };
    let codings = code.get("coding").and_then(Value::as_array);
    codings
        .into_iter()
        .flatten()
        .filter_map(|coding| text(coding, "code"))
        .chain(text(code, "text"))
        .collect()
}

/// Returns the words of each note of `result`, `None` for a note that has none.
fn remarks_of(result: &Value) -> BTreeSet<Option<&str>> {
    let notes = result.get("note").and_then(Value::as_array);
    notes
        .into_iter()
        .flatten()
        .map(|note| text(note, "text").map(str::trim))
        .collect()
}

/// Whether `result` says something in a note of which `held`, the elements of it that
/// the composition holds, has nothing.
fn is_bare(result: &Value, held: &[&str]) -> bool {
    result.get("note").is_some() && !held.iter().any(|path| covers(NOTE, path))
}

/// Returns the element that speaks against storing `result` as a value of `report`.
///
/// `verified_alone` says that the values of the report are read as verified ones. A
/// result that states no time has the one of its report.
fn against(result: &Value, report: &Value, verified_alone: bool) -> Option<String> {
    if text(report, "status").is_some_and(|status| TAKEN_BACK.contains(&status)) {
        return Some(format!("{REPORT}.status"));
    }
    let stands = text(result, "status").is_none_or(|status| {
        VERIFIED.contains(&status) || status == PRELIMINARY && !verified_alone
    });
    if !stands {
        return Some(String::from(STATUS));
    }
    (member(result, "effective").is_some() && !agree(result, report, "effective"))
        .then(|| String::from("Observation.effective"))
}

/// Whether a mapping read the status of `result`, which the report names as `literal`,
/// so that the composition reads back with it.
fn gives_back(result: &Value, literal: &str, reads: &[Location]) -> bool {
    let named = text(result, "id").map(|id| format!("Observation/{id}"));
    reads
        .iter()
        .filter(|read| read.fhir() == Some(STATUS))
        .any(|read| match named.as_deref() {
            Some(named) => read.resource() == Some(named),
            None => read.reference() == Some(literal),
        })
}

/// Returns the string `resource` holds under `name`.
fn text<'a>(resource: &'a Value, name: &str) -> Option<&'a str> {
    resource.get(name).and_then(Value::as_str)
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Value;

    use super::Judged;
    use super::Turned;
    use super::against;
    use super::differ_in_notes;
    use super::is_bare;
    use super::is_in_a_cluster;
    use super::is_panel;

    fn read(text: &str) -> Value {
        serde_json::from_str(text).expect("the resource should be JSON")
    }

    /// What speaks against a result of `status` at `time` in a report of 08:30.
    fn says(status: &str, time: &str, verified_alone: bool) -> Option<String> {
        let report = read(
            r#"{"resourceType":"DiagnosticReport","status":"final",
                "effectiveDateTime":"2026-11-20T08:30:00Z"}"#,
        );
        let result = read(&format!(
            r#"{{"resourceType":"Observation","status":"{status}",{time}
                "valueQuantity":{{"value":520,"unit":"ms"}}}}"#
        ));
        against(&result, &report, verified_alone)
    }

    #[test]
    fn a_result_that_does_not_stand_is_named_by_its_status() {
        for status in ["registered", "cancelled", "entered-in-error", "unknown"] {
            for verified_alone in [true, false] {
                assert_eq!(
                    says(status, "", verified_alone).as_deref(),
                    Some("Observation.status"),
                    "{status}"
                );
            }
        }
        for status in ["final", "amended", "corrected"] {
            assert_eq!(says(status, "", true), None, "{status}");
        }
    }

    #[test]
    fn an_early_result_stands_until_a_person_concluded_the_report() {
        assert_eq!(says("preliminary", "", false), None);
        assert_eq!(
            says("preliminary", "", true).as_deref(),
            Some("Observation.status")
        );
    }

    #[test]
    fn a_result_of_another_time_is_named_by_its_time() {
        for (time, named) in [
            (r#""effectiveDateTime":"2026-11-20T08:30:00Z","#, None),
            (r#""effectiveDateTime":"2026-11-20T09:30:00+01:00","#, None),
            (
                r#""effectiveDateTime":"2026-11-20T09:30:00Z","#,
                Some("Observation.effective"),
            ),
            (
                r#""effectivePeriod":{"start":"2026-11-20T08:30:00Z"},"#,
                Some("Observation.effective"),
            ),
        ] {
            assert_eq!(says("final", time, true).as_deref(), named, "{time}");
        }
    }

    #[test]
    fn a_value_whose_note_the_composition_does_not_hold_is_named() {
        let noted = read(r#"{"resourceType":"Observation","note":[{"text":"synthetic"}]}"#);
        assert!(is_bare(&noted, &["Observation.value"]));
        assert!(!is_bare(
            &noted,
            &["Observation.value", "Observation.note[0].text"]
        ));
        let plain = read(r#"{"resourceType":"Observation"}"#);
        assert!(!is_bare(&plain, &["Observation.value"]));
    }

    #[test]
    fn an_analyte_has_an_archetype_of_its_own_and_a_volume_has_none() {
        let test = "/content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/data[at0001]\
                    /events[at0002]/data[at0003]\
                    /items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]/items[at0001]/value";
        let volume = "/content[openEHR-EHR-OBSERVATION.spirometry_result.v2]/data[at0001]\
                      /events[at0002]/data[at0003]/items[at0052]/items[at0053]/value";
        for (path, own) in [(test, true), (volume, false)] {
            let path = path.parse().expect("the path should be one");
            assert_eq!(is_in_a_cluster(&path), own, "{path}");
        }
    }

    #[test]
    fn a_panel_is_a_group_of_results_with_no_value() {
        let members = r#""hasMember":[{"reference":"Observation/one"}]"#;
        for (more, panel) in [
            (members.to_owned(), true),
            (format!(r#"{members},"valueInteger":3"#), false),
            (String::from(r#""valueInteger":3"#), false),
            (String::from(r#""status":"final""#), false),
        ] {
            let result = read(&format!(r#"{{"resourceType":"Observation",{more}}}"#));
            let found = matches!(&result, Value::Object(members) if is_panel(members));
            assert_eq!(found, panel, "{more}");
        }
    }

    #[test]
    fn two_numbers_of_one_code_are_told_apart_by_their_notes_alone() {
        let result = |code: &str, value: &str, note: &str| {
            read(&format!(
                r#"{{"resourceType":"Observation","code":{{{code}}},{value}{note}}}"#
            ))
        };
        let loinc = r#""coding":[{"system":"http://loinc.org","code":"20150-9"}]"#;
        let named = r#""coding":[{"code":"20150-9"}],"text":"FEV1""#;
        let number = r#""valueQuantity":{"value":2.1,"unit":"L"}"#;
        let words = r#""valueCodeableConcept":{"text":"synthetic finding"}"#;
        let after = r#","note":[{"text":"Post bronchodilator"}]"#;
        let before = r#","note":[{"text":"Baseline"}]"#;
        let plain = result(loinc, number, "");
        for other in [after, before] {
            let other = result(named, number, other);
            assert!(differ_in_notes(&plain, &other), "{other:?}");
            assert!(differ_in_notes(&other, &plain), "{other:?}");
        }
        assert!(differ_in_notes(
            &result(loinc, number, before),
            &result(loinc, number, after)
        ));
        for (why, one, other) in [
            ("no note at all", plain.clone(), plain.clone()),
            (
                "the same note",
                result(loinc, number, after),
                result(named, number, after),
            ),
            (
                "another code",
                plain.clone(),
                result(r#""text":"FVC""#, number, after),
            ),
            (
                "findings",
                result(loinc, words, ""),
                result(loinc, words, after),
            ),
        ] {
            assert!(!differ_in_notes(&one, &other), "{why}");
        }
    }

    // A judge of one resource alone names each early result, since the record holds no
    // status of it; the report says which of them reads back as an early one.
    #[test]
    fn an_early_result_of_a_report_is_not_lost_to_the_judge_of_one_resource() {
        let status = |place| Turned::new(place, String::from("Observation.status"));
        let judged = |unfit: Vec<Turned>, contained: bool| Judged {
            unfit,
            entries: [1, 2].into(),
            contained,
        };
        assert!(
            judged(Vec::new(), true)
                .settle(vec![status(Some(1)), status(Some(2)), status(None)])
                .is_empty(),
            "each was asked and stands"
        );
        assert_eq!(
            judged(vec![status(Some(2))], false).settle(vec![
                status(Some(1)),
                status(Some(2)),
                status(None)
            ]),
            [status(None), status(Some(2))],
            "one was not asked, and one is unfit"
        );
        let medicine = Turned::new(Some(1), String::from("MedicationRequest.status"));
        let other = status(Some(3));
        assert_eq!(
            judged(Vec::new(), true).settle(vec![medicine.clone(), other.clone()]),
            [medicine, other],
            "what is no result of the report stays"
        );
    }

    #[test]
    fn no_result_of_a_report_that_was_taken_back_stands() {
        for status in ["cancelled", "entered-in-error"] {
            let report = read(&format!(
                r#"{{"resourceType":"DiagnosticReport","status":"{status}"}}"#
            ));
            let result = read(r#"{"resourceType":"Observation","status":"final"}"#);
            assert_eq!(
                against(&result, &report, false).as_deref(),
                Some("DiagnosticReport.status"),
                "{status}"
            );
        }
    }
}
