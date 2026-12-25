// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A received document whose composition would say something else than it does
//! (feature `openehr`).
//!
//! `$toopenehr` refuses a resource with a status the composition has no place
//! for, since R4 lets no receiver ignore a modifier
//! (<https://hl7.org/fhir/R4/conformance-rules.html#isModifier>). A document
//! holds many resources, and one cancelled medicine must not keep the others
//! out of the record. So the entry it is of is left out and named, and the
//! document is refused only when it is the resource the composition is made of.
//!
//! A status that says a thing is what a reader takes it for without one, such
//! as an `active` medicine or a `final` result, is named and its resource
//! stays. No specification governs either rule: our own design.

use std::cmp::Reverse;

use fhir_types::r4::bundle::Bundle;
use fhir_types::r4::composition::CompositionSection;
use fhir_types::r4::operation_outcome::OperationOutcomeIssue;
use fhir_types::r4::primitives;
use fhir_types::r4::reference::Reference;
use fhir_types::r4::resource::Resource;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::kept::bundled::Lost;
use fhirconnect::engine::seam::Seams;
use fhirconnect::operations::contract::ToOpenehrRequest;
use fhirconnect::operations::contract::ToOpenehrResponse;
use fhirconnect::operations::error::OperationError;
use fhirconnect::operations::issues::WARNING;
use fhirconnect::operations::issues::issue;
use fhirconnect::operations::programs::ProgramSet;
use fhirconnect::operations::run;
use fhirconnect::operations::run::Settings;
use fhirconnect::operations::run::Transformed;
use fhirconnect::resolve::program::binding::TemplateId;

/// The statuses a reader takes a resource to have when it states none, each
/// with the element it is the value of.
const ORDINARY: [(&str, &str); 19] = [
    ("AllergyIntolerance.clinicalStatus", "active"),
    ("AllergyIntolerance.verificationStatus", "confirmed"),
    ("CarePlan.status", "active"),
    ("Condition.clinicalStatus", "active"),
    ("Condition.verificationStatus", "confirmed"),
    ("Consent.status", "active"),
    ("DeviceUseStatement.status", "active"),
    ("DiagnosticReport.status", "final"),
    ("Encounter.status", "finished"),
    ("Flag.status", "active"),
    ("Immunization.status", "completed"),
    ("MedicationAdministration.status", "completed"),
    ("MedicationDispense.status", "completed"),
    ("MedicationRequest.intent", "order"),
    ("MedicationRequest.status", "active"),
    ("MedicationStatement.status", "active"),
    ("Observation.status", "final"),
    ("Procedure.status", "completed"),
    ("ServiceRequest.status", "active"),
];

/// The status that says no more than none does.
const UNKNOWN: &str = "unknown";

/// The `IssueType` code of an element the composition does not carry
/// (<https://hl7.org/fhir/R4/valueset-issue-type.html>).
const INCOMPLETE: &str = "incomplete";

/// A run over a received Bundle.
pub(super) struct Run {
    /// What it answered.
    pub(super) transformed: Transformed<ToOpenehrResponse>,
    /// One issue for each entry that was left out, at its place in the Bundle.
    pub(super) left_out: Vec<OperationOutcomeIssue>,
}

/// Whether `lost` says no more than a reader takes for granted.
pub(super) fn is_ordinary(lost: &Lost) -> bool {
    let missing = lost.missing();
    ORDINARY.iter().any(|(path, code)| {
        missing.path() == *path
            && missing
                .code()
                .is_some_and(|said| said == *code || said == UNKNOWN)
    })
}

/// Runs `$toopenehr` over `bundle`, leaving out each entry that would be stored
/// as something else than it says.
///
/// An entry that needs one left out, such as an order without its medicine, is
/// left out with it on the next run, or refused when its reference then names
/// nothing.
///
/// # Errors
///
/// Returns the refusal of the run, and [`OperationError::Meaning`] when the
/// element is of the resource the composition is made of, or of an entry that
/// is not found in the Bundle.
pub(super) fn run(
    programs: &ProgramSet,
    seams: &Seams<'_>,
    settings: &Settings,
    bundle: &Bundle,
    template: &TemplateId,
) -> Result<Run, OperationError> {
    let mut bundle = bundle.clone();
    let mut places: Vec<usize> = (0..bundle.entry.len()).collect();
    let mut left_out = Vec::new();
    loop {
        let request = ToOpenehrRequest::new(bundle.clone()).with_template_id(template.clone());
        let built = run::build(programs, &SCHEMAS, seams, settings, &request)?;
        let back = if built.asks_back() {
            built.back(&SCHEMAS, seams)?
        } else {
            None
        };
        let lost = match built.checked(back.as_ref(), &is_ordinary) {
            Ok(transformed) => {
                return Ok(Run {
                    transformed,
                    left_out,
                });
            }
            Err(OperationError::Meaning { lost }) => lost,
            Err(refused) => return Err(refused),
        };
        let mut found: Vec<(usize, &str)> = Vec::new();
        for one in &lost {
            let at = one.entry().and_then(|literal| place_of(&bundle, literal));
            let Some(at) = at else {
                return Err(OperationError::Meaning { lost });
            };
            if !found.iter().any(|(known, _)| *known == at) {
                found.push((at, one.missing().path()));
            }
        }
        found.sort_unstable_by_key(|(at, _)| Reverse(*at));
        for (at, path) in found {
            unlisted(&mut bundle, at);
            bundle.entry.remove(at);
            left_out.push(named(places.remove(at), path));
        }
    }
}

/// Returns the place in `bundle` of the one entry the literal reference
/// `literal` names, or nothing when none or several answer it.
fn place_of(bundle: &Bundle, literal: &str) -> Option<usize> {
    let below = format!("/{literal}");
    let mut places = bundle.entry.iter().enumerate().filter(|(_, entry)| {
        entry
            .full_url
            .as_ref()
            .and_then(|url| url.value.as_deref())
            .is_some_and(|url| url == literal || url.ends_with(&below))
    });
    let (at, _) = places.next()?;
    places.next().is_none().then_some(at)
}

/// Takes the entry at `at` out of what lists it: the sections of the document
/// and the results of a report.
///
/// Any other reference to it stays, so a resource that needs it is not stored
/// as if it had never named it.
fn unlisted(bundle: &mut Bundle, at: usize) {
    let Some(url) = bundle
        .entry
        .get(at)
        .and_then(|entry| entry.full_url.as_ref())
        .and_then(|url| url.value.clone())
    else {
        return;
    };
    let names = |reference: &Reference| {
        reference
            .reference
            .as_ref()
            .and_then(|literal| literal.value.as_deref())
            .is_some_and(|literal| url == literal || url.ends_with(&format!("/{literal}")))
    };
    for entry in &mut bundle.entry {
        match entry.resource.as_mut() {
            Some(Resource::Composition(composition)) => {
                for section in &mut composition.section {
                    unlisted_in(section, &names);
                }
            }
            Some(Resource::DiagnosticReport(report)) => {
                report.result.retain(|result| !names(result));
            }
            _ => {}
        }
    }
}

/// Takes the references `names` knows out of `section` and the sections in it.
fn unlisted_in(section: &mut CompositionSection, names: &impl Fn(&Reference) -> bool) {
    section.entry.retain(|entry| !names(entry));
    for inner in &mut section.section {
        unlisted_in(inner, names);
    }
}

/// Returns the issue that names the entry at `place` of the received Bundle,
/// left out because the composition has no place for its element at `path`.
///
/// It names the element and never its value.
fn named(place: usize, path: &str) -> OperationOutcomeIssue {
    let mut declared = issue(
        WARNING,
        INCOMPLETE,
        &format!(
            "the resource is left out of the composition, which has no place for its {path} and \
             would say something else without it; the composition's original content keeps it"
        ),
    );
    declared.expression = vec![primitives::String::from(format!("Bundle.entry[{place}]"))];
    declared
}
