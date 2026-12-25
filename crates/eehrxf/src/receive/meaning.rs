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
use fhirconnect::engine::traverse::error::EngineError;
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

/// The codes a reader takes a resource to have when it states none, each
/// with the element it is the value of.
///
/// `unknown` says no more than no status does, so it stands here for each type
/// whose value set holds it but for `MedicationAdministration`,
/// `MedicationDispense` and `Procedure`: openEHR stores each of those as a step
/// that was carried out. An amended, corrected or appended result is the one
/// that counts, as a final one is
/// (<https://hl7.org/fhir/R4/valueset-observation-status.html>).
const ORDINARY: [(&str, &[&str]); 21] = [
    ("AllergyIntolerance.clinicalStatus", &["active"]),
    ("AllergyIntolerance.verificationStatus", &["confirmed"]),
    ("CarePlan.intent", &["plan"]),
    ("CarePlan.status", &["active", "unknown"]),
    ("Condition.clinicalStatus", &["active"]),
    ("Condition.verificationStatus", &["confirmed"]),
    ("Consent.status", &["active"]),
    ("DeviceUseStatement.status", &["active"]),
    (
        "DiagnosticReport.status",
        &["final", "amended", "corrected", "appended", "unknown"],
    ),
    ("Encounter.status", &["finished", "unknown"]),
    ("Flag.status", &["active"]),
    ("Immunization.status", &["completed"]),
    ("MedicationAdministration.status", &["completed"]),
    ("MedicationDispense.status", &["completed"]),
    ("MedicationRequest.intent", &["order", "original-order"]),
    ("MedicationRequest.status", &["active", "unknown"]),
    ("MedicationStatement.status", &["active", "unknown"]),
    (
        "Observation.status",
        &["final", "amended", "corrected", "unknown"],
    ),
    ("Procedure.status", &["completed"]),
    ("ServiceRequest.intent", &["order", "original-order"]),
    ("ServiceRequest.status", &["active", "unknown"]),
];

/// The `IssueType` code of an element the composition does not carry
/// (<https://hl7.org/fhir/R4/valueset-issue-type.html>).
const INCOMPLETE: &str = "incomplete";

/// A run over a received Bundle.
pub(super) struct Run {
    /// What it answered.
    pub(super) transformed: Transformed<ToOpenehrResponse>,
    /// Each entry that was left out.
    pub(super) left_out: Vec<LeftOut>,
}

/// An entry of a received Bundle that was left out of the composition.
#[derive(Debug)]
pub(super) struct LeftOut {
    /// Its place in the Bundle.
    place: usize,
    /// The element it was left out for, its path starting at the type of the
    /// resource.
    element: String,
    /// Whether the entry states that element.
    stated: bool,
}

impl LeftOut {
    /// Returns the issue that names it by its place.
    ///
    /// It names the element and never its value.
    pub(super) fn issue(&self) -> OperationOutcomeIssue {
        let text = if self.stated {
            format!(
                "the resource is left out of the composition, which has no place for its {} and \
                 would say something else without it; the composition's original content keeps it",
                self.element
            )
        } else {
            format!(
                "the resource is left out of the composition, which requires a value for its {}, \
                 and it states none; the composition's original content keeps it",
                self.element
            )
        };
        let mut declared = issue(WARNING, INCOMPLETE, &text);
        declared.expression = vec![primitives::String::from(self.at())];
        declared
    }

    /// Returns the FHIRPath of its place, `Bundle.entry[7]`.
    pub(super) fn at(&self) -> String {
        format!("Bundle.entry[{}]", self.place)
    }

    /// Returns what the comment of the composition tells its reader of it:
    /// `MedicationRequest left out for its status (Bundle.entry[7])`.
    pub(super) fn words(&self) -> String {
        let (kind, element) = self
            .element
            .split_once('.')
            .unwrap_or((self.element.as_str(), "content"));
        if self.stated {
            format!("{kind} left out for its {element} ({})", self.at())
        } else {
            format!(
                "{kind} left out because it has no {element} ({})",
                self.at()
            )
        }
    }
}

/// Whether `lost` says no more than a reader takes for granted.
pub(super) fn is_ordinary(lost: &Lost) -> bool {
    let missing = lost.missing();
    ORDINARY.iter().any(|(path, codes)| {
        missing.path() == *path && missing.code().is_some_and(|said| codes.contains(&said))
    })
}

/// Runs `$toopenehr` over `bundle`, leaving out each entry that would be stored
/// as something else than it says.
///
/// An entry without a value the template requires is left out as well: an order
/// of a medicine with no name says nothing a reader can use. An entry that needs
/// one left out, such as an order without its medicine, is left out with it on
/// the next run.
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
        let built = match run::build(programs, &SCHEMAS, seams, settings, &request) {
            Ok(built) => built,
            Err(refused) => {
                let Some((at, element)) = nameless(&bundle, &refused) else {
                    return Err(refused);
                };
                unlisted(&mut bundle, at);
                bundle.entry.remove(at);
                left_out.push(LeftOut {
                    place: places.remove(at),
                    element,
                    stated: false,
                });
                continue;
            }
        };
        let back = if built.asks_back() {
            built.back(&SCHEMAS, seams)?
        } else {
            None
        };
        let lost = match built.checked(back.as_ref(), &is_ordinary) {
            Ok(transformed) => {
                left_out.sort_unstable_by_key(|one: &LeftOut| one.place);
                return Ok(Run {
                    transformed,
                    left_out,
                });
            }
            Err(OperationError::Meaning { lost }) => lost,
            Err(refused) => return Err(refused),
        };
        let mut found: Vec<(usize, &Lost)> = Vec::new();
        for one in &lost {
            let at = one.entry().and_then(|literal| place_of(&bundle, literal));
            let Some(at) = at else {
                return Err(OperationError::Meaning { lost });
            };
            // An entry with no place at all misses each element, and its status says why.
            match found.iter_mut().find(|(known, _)| *known == at) {
                None => found.push((at, one)),
                Some((_, held)) if held.missing().code().is_none() => *held = one,
                Some(_) => {}
            }
        }
        found.sort_unstable_by_key(|(at, _)| Reverse(*at));
        for (at, one) in found {
            unlisted(&mut bundle, at);
            bundle.entry.remove(at);
            left_out.push(LeftOut {
                place: places.remove(at),
                element: one.missing().path().to_owned(),
                stated: true,
            });
        }
    }
}

/// Returns the place in `bundle` of the entry `refused` is about, and the
/// element of it that has no value while the template requires one, such as the
/// code of a `Medication` that names its ingredients alone.
///
/// Nothing for any other refusal, and for one about the resource the
/// composition is made of.
fn nameless(bundle: &Bundle, refused: &OperationError) -> Option<(usize, String)> {
    let OperationError::Mapping { source } = refused else {
        return None;
    };
    let EngineError::MissingRequired {
        element: Some(element),
        reference: Some(reference),
        ..
    } = source.as_ref()
    else {
        return None;
    };
    Some((place_of(bundle, reference)?, element.clone()))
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
