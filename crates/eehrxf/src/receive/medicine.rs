// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A received document with a medicine the composition would hold under the
//! opposite meaning (feature `openehr`).
//!
//! `$toopenehr` refuses such a medicine
//! ([`fhirconnect::engine::kept::medicine`]). A document holds many resources,
//! and one cancelled prescription must not keep the others out of the record,
//! so its entry is left out and named, and the original content keeps it. The
//! document is refused when it is the resource the composition is made of, or
//! one no single entry holds. No specification governs either rule: our own
//! design.

use std::collections::BTreeMap;

use fhir_types::r4::bundle::Bundle;
use fhir_types::r4::composition::CompositionSection;
use fhir_types::r4::operation_outcome::OperationOutcomeIssue;
use fhir_types::r4::primitives;
use fhir_types::r4::reference::Reference;
use fhir_types::r4::resource::Resource;
use fhirconnect::operations::error::OperationError;
use fhirconnect::operations::issues::WARNING;
use fhirconnect::operations::issues::issue;

/// The `IssueType` code of an element the composition does not carry
/// (<https://hl7.org/fhir/R4/valueset-issue-type.html>).
const INCOMPLETE: &str = "incomplete";

/// An entry of a received Bundle that was left out of the composition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LeftOut {
    /// Its place in the Bundle as it was received.
    place: usize,
    /// The element it was left out for, its path starting at the type of the
    /// resource.
    element: String,
}

impl LeftOut {
    /// Returns the FHIRPath of its place, `Bundle.entry[7]`.
    pub(super) fn at(&self) -> String {
        format!("Bundle.entry[{}]", self.place)
    }

    /// Returns the issue that names it, the element and never its value.
    pub(super) fn issue(&self) -> OperationOutcomeIssue {
        let mut declared = issue(
            WARNING,
            INCOMPLETE,
            &format!(
                "the medicine is left out of the composition, which has no place for its `{}` and \
                 would say the opposite without it; the composition's original content keeps it",
                self.element
            ),
        );
        declared.expression = vec![primitives::String::from(self.at())];
        declared
    }

    /// Returns what the comment of the composition tells its reader:
    /// `Bundle.entry[7] (left out whole for its MedicationRequest.doNotPerform)`.
    pub(super) fn words(&self) -> String {
        format!("{} (left out whole for its {})", self.at(), self.element)
    }
}

/// A received Bundle and what was left out of it.
#[derive(Debug)]
pub(super) struct Standing {
    /// The entries that are left.
    bundle: Bundle,
    /// The place each of them was received at.
    places: Vec<usize>,
    /// The entries that were left out, by their place.
    left_out: BTreeMap<usize, LeftOut>,
}

impl Standing {
    /// Returns the whole of `bundle`.
    pub(super) fn new(bundle: &Bundle) -> Self {
        Self {
            places: (0..bundle.entry.len()).collect(),
            bundle: bundle.clone(),
            left_out: BTreeMap::new(),
        }
    }

    /// Returns the entries that are left.
    pub(super) const fn bundle(&self) -> &Bundle {
        &self.bundle
    }

    /// Returns each entry that was left out, in the order they were received.
    pub(super) fn into_left_out(self) -> Vec<LeftOut> {
        self.left_out.into_values().collect()
    }

    /// Leaves out each entry `refused` names, so the rest can be run again.
    ///
    /// # Errors
    ///
    /// Returns `refused` when it is about anything else, about the resource the
    /// composition is made of, or about one that is in no entry of its own.
    pub(super) fn leave_out(&mut self, refused: OperationError) -> Result<(), OperationError> {
        let OperationError::Turned { ref turned } = refused else {
            return Err(refused);
        };
        // The run counts the entries that hold a resource.
        let holding: Vec<usize> = (0..self.bundle.entry.len())
            .filter(|&at| {
                self.bundle
                    .entry
                    .get(at)
                    .is_some_and(|entry| entry.resource.is_some())
            })
            .collect();
        let mut found: BTreeMap<usize, String> = BTreeMap::new();
        for one in turned {
            let Some(&at) = one.entry().and_then(|place| holding.get(place)) else {
                return Err(refused);
            };
            found.entry(at).or_insert_with(|| one.path().to_owned());
        }
        if found.is_empty() {
            return Err(refused);
        }
        for (at, element) in found.into_iter().rev() {
            self.unlist(at);
            self.bundle.entry.remove(at);
            let place = self.places.remove(at);
            self.left_out.insert(place, LeftOut { place, element });
        }
        Ok(())
    }

    /// Takes the entry at `at` out of the sections that list it.
    ///
    /// Any other reference to it stays, so a resource that needs it is not
    /// stored as if it had never named it.
    fn unlist(&mut self, at: usize) {
        let Some(url) = self
            .bundle
            .entry
            .get(at)
            .and_then(|entry| entry.full_url.as_ref())
            .and_then(|url| url.value.clone())
        else {
            return;
        };
        for entry in &mut self.bundle.entry {
            if let Some(Resource::Composition(composition)) = entry.resource.as_mut() {
                for section in &mut composition.section {
                    unlisted(section, &url);
                }
            }
        }
    }
}

/// Takes the references to the entry `url` out of `section` and the sections in
/// it.
fn unlisted(section: &mut CompositionSection, url: &str) {
    section.entry.retain(|entry| !names(entry, url));
    for inner in &mut section.section {
        unlisted(inner, url);
    }
}

/// Whether `reference` names the entry `url`, whole or by its type and id.
fn names(reference: &Reference, url: &str) -> bool {
    reference
        .reference
        .as_ref()
        .and_then(|literal| literal.value.as_deref())
        .is_some_and(|literal| url == literal || url.ends_with(&format!("/{literal}")))
}
