// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a received document's sender and the reader of the record are told of what the composition
//! does not hold (feature `openehr`).
//!
//! [`Telling`] is the one owner of both. [`crate::mapping::Mapping::to_openehr`] tells through
//! it, and so does a server that runs `$toopenehr` itself.

use fhir_types::codec::Value;
use fhir_types::r4::operation_outcome::OperationOutcome;
use fhir_types::r4::operation_outcome::OperationOutcomeIssue;
use fhirconnect::engine::outcome::Location;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Warning;
use fhirconnect::operations::contract::ToOpenehrResponse;
use fhirconnect::operations::issues;
use fhirconnect::operations::run::Transformed;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_rm::v1_2::composition::composition::Composition;

use crate::mapping::comment_in;
use crate::mappings::Note;
use crate::receive::accounted;
use crate::receive::accounted::NotCarried;
use crate::receive::comment::comment;
use crate::receive::comment::commented;
use crate::receive::left_out::LeftOut;
use crate::receive::openehr;
use crate::receive::openehr::DOCUMENT_STATUS;
use crate::receive::openehr::ReceiveMappingError;
use crate::receive::openehr::ReceivedComposition;
use crate::receive::openehr::keep;

/// The status of a report.
const REPORT_STATUS: &str = "DiagnosticReport.status";

/// Where the sender finds what the composition does not carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Original {
    /// The composition holds the whole document as its original content.
    Kept,
    /// The answer holds the document nowhere, as a flat composition has no place for it.
    Nowhere,
}

impl Original {
    /// Returns what an issue says of the place.
    pub(super) const fn words(self) -> &'static str {
        match self {
            Self::Kept => "the composition's original content keeps it",
            Self::Nowhere => {
                "the composition does not hold the original: keep the document yourself"
            }
        }
    }
}

/// What a run did not take of a received Bundle, as its sender and the reader of the record are
/// told: the one owner of both, whoever ran the mapping.
#[derive(Debug, Clone)]
pub struct Telling {
    received: Value,
    left_out: Vec<LeftOut>,
    not_carried: Vec<NotCarried>,
    /// The path of each thing the composition does not carry, once.
    lost: Vec<String>,
    outcome: Option<OperationOutcome>,
    note: Option<Note>,
}

impl Telling {
    /// Returns what the run `transformed` did not take of the Bundle `received`.
    ///
    /// `index` is the template the composition is of: when the shipped project that has the
    /// context of the run declares a comment and the template holds it, the comment is written
    /// ([`Telling::written`]). Each element another one took the place of is named too. `original`
    /// says where the sender finds what is not carried.
    #[must_use]
    pub fn of(
        transformed: &Transformed<ToOpenehrResponse>,
        received: Value,
        index: Option<&WebTemplateIndex>,
        original: Original,
    ) -> Self {
        let note = index.and_then(|index| comment_in(transformed.context(), index));
        Self::beside(transformed, received, Vec::new(), (note, original))
    }

    /// Returns what the run did not take of `received` beside the entries `left_out`, which it
    /// did not see.
    pub(super) fn beside(
        transformed: &Transformed<ToOpenehrResponse>,
        received: Value,
        left_out: Vec<LeftOut>,
        (note, original): (Option<Note>, Original),
    ) -> Self {
        let warnings = transformed.warnings();
        let no_place = openehr::left_out(warnings);
        let named: Vec<String> = (left_out.iter().map(LeftOut::at))
            .chain(no_place.iter().cloned())
            .collect();
        let mut not_carried = accounted::not_carried(&received, transformed.reads(), &named);
        not_carried.extend(
            (transformed.displaced().iter())
                .filter_map(Location::fhir)
                .map(NotCarried::displaced),
        );
        let of_the_patient = accounted::of_the_patient(&received, transformed.reads(), original);
        let overruled = overruled(warnings);
        if overruled.iter().any(|path| path == REPORT_STATUS) {
            // The record holds the status of the document, and not the one of its report.
            not_carried.retain(|one| one.path != DOCUMENT_STATUS);
        }
        let mut lost: Vec<String> = Vec::new();
        for path in (no_place.into_iter())
            .chain(left_out.iter().map(LeftOut::at))
            .chain(not_carried.iter().map(|one| one.path.clone()))
            .chain(overruled)
        {
            if !lost.contains(&path) {
                lost.push(path);
            }
        }
        // A mapping that names the other direction loses nothing: what it does not take is named
        // like every other element.
        let of_the_run: Vec<Warning> = (warnings.iter())
            .filter(|warning| !warning.loss().is_one_way())
            .cloned()
            .collect();
        let issue: Vec<OperationOutcomeIssue> = (left_out.iter())
            .map(|one| one.issue(note.is_some(), original))
            .chain(not_carried.iter().map(|one| one.issue(original)))
            .chain(of_the_patient)
            .chain((of_the_run.iter()).map(issues::of_warning))
            .collect();
        let outcome = (!issue.is_empty()).then(|| OperationOutcome {
            issue,
            ..OperationOutcome::default()
        });
        Self {
            received,
            left_out,
            not_carried,
            lost,
            outcome,
            note,
        }
    }

    /// Returns the answer to the sender: every issue of the run and of what it did not take,
    /// allergies, medicines and implants first. It holds paths and no value of the document.
    #[must_use]
    pub const fn outcome(&self) -> Option<&OperationOutcome> {
        self.outcome.as_ref()
    }

    /// Whether the composition carries the whole document.
    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.lost.is_empty()
    }

    /// Returns `composition`, canonical JSON, with `original` as its original content, each thing
    /// it does not carry named beside it in the audit of `system`, and the comment that names
    /// them in words to the reader of the record.
    ///
    /// # Errors
    ///
    /// The errors of [`crate::mapping::Mapping::to_openehr`] but those of the run.
    pub fn written(
        self,
        composition: &str,
        original: &str,
        system: &str,
    ) -> Result<ReceivedComposition, ReceiveMappingError> {
        let mut composition: Composition = serde_json::from_str(composition)
            .map_err(|source| ReceiveMappingError::Composition { source })?;
        let template_id = composition
            .archetype_details
            .as_ref()
            .and_then(|details| details.template_id.as_ref())
            .map(|template| template.value.clone())
            .ok_or(ReceiveMappingError::Untemplated)?;
        keep(&mut composition, original, &self.lost, system)?;
        if let Some(note) = self.note.filter(|_| !self.lost.is_empty()) {
            let text = commented(
                &self.left_out,
                &self.not_carried,
                &self.lost,
                &self.received,
            );
            comment(&mut composition, &note, &text)?;
        }
        let canonical = serde_json::to_string(&composition)
            .map_err(|source| ReceiveMappingError::Encode { source })?;
        Ok(ReceivedComposition {
            model: composition,
            composition: canonical,
            template_id,
            outcome: self.outcome,
            not_carried: self.lost,
        })
    }
}

/// Returns each status that `warnings` say the record does not hold: the one of a document
/// that is not finished, and one of a document and a report whose two contradict each other. The
/// words of a reference that say something else than the name of its resource are named too.
/// The run told its sender of it, and the record has to name it too.
fn overruled(warnings: &[Warning]) -> Vec<String> {
    warnings
        .iter()
        .filter_map(|warning| {
            let path = warning.location().fhir()?;
            let is_status = match *warning.loss() {
                Loss::Contradicted | Loss::OtherWords => true,
                Loss::NotStored => path == DOCUMENT_STATUS,
                _ => false,
            };
            is_status.then(|| path.to_owned())
        })
        .collect()
}
