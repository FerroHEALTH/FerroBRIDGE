// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! How a [`Document`] writes its form's type, categories, authors and report
//! (no specification governs the split: our own design, each rule citing the
//! profile it follows).

use fhir_types::codec::Json;
use fhir_types::r4::codeable_concept::CodeableConcept;
use fhir_types::r4::composition::Composition;
use fhir_types::r4::diagnostic_report::DiagnosticReport;
use fhir_types::r4::extension::{Extension, ExtensionValue};
use fhir_types::r4::identifier::Identifier;
use fhir_types::r4::meta::Meta;
use fhir_types::r4::reference::Reference;
use fhir_types::r4::resource::Resource;

use crate::document::form::{Authorship, Companion, Kind, ReasonSystem, SectionRule};
use crate::document::section::{Emptied, NOTED_RULE};
use crate::document::{
    Document, DocumentError, REPORT_ID, URN_SYSTEM, codec, coding, reference, text,
};

impl Document {
    /// Writes the form's type, categories and authors on `composition`, with
    /// `report`, the report the form holds, when it has one.
    ///
    /// The report's categories are the composition's too
    /// (`Bundle-eu-lab` `dr-comp-category`). Under
    /// [`Authorship::ReportPerformers`] the composition's `Organization`
    /// authors are the report's performing organizations
    /// (`BundleReportEuImaging` `dr-comp-author-org`), and the first given
    /// `Organization` author is the custodian when the document names none
    /// ([`Document::with_custodian`]).
    pub(super) fn arrange(&self, composition: &mut Composition, report: Option<&DiagnosticReport>) {
        composition.r#type.coding = match (self.form.kind, report) {
            (Kind::Fixed(kind), _) => vec![coding(kind)],
            (Kind::Report { .. }, Some(report)) if !report.code.coding.is_empty() => {
                report.code.coding.clone()
            }
            (Kind::Report { fallback, .. }, _) => vec![coding(fallback)],
        };
        if let Kind::Report { beside, .. } = self.form.kind {
            for code in beside {
                let held = composition.r#type.coding.iter().any(|written| {
                    written
                        .system
                        .as_ref()
                        .and_then(|system| system.value.as_deref())
                        == Some(code.system)
                        && written
                            .code
                            .as_ref()
                            .and_then(|value| value.value.as_deref())
                            == Some(code.code)
                });
                if !held {
                    composition.r#type.coding.push(coding(*code));
                }
            }
        }
        composition.category = match report {
            Some(report) => report.category.clone(),
            None => self
                .form
                .categories
                .iter()
                .map(|codes| CodeableConcept {
                    coding: codes.iter().copied().map(coding).collect(),
                    ..CodeableConcept::default()
                })
                .collect(),
        };
        if self.form.authorship == Authorship::ReportPerformers {
            let (organizations, others): (Vec<Reference>, Vec<Reference>) =
                composition.author.drain(..).partition(names_organization);
            composition.custodian = organizations.into_iter().next();
            composition.author = others;
            composition.author.extend(
                report
                    .into_iter()
                    .flat_map(|report| report.performer.iter())
                    .filter(|performer| names_organization(performer))
                    .cloned(),
            );
        }
        if let Some(custodian) = &self.custodian {
            composition.custodian = Some(reference(custodian));
        }
    }

    /// Holds the document's sections to the rules of its form: a section a
    /// [`SectionRule::Reasoned`] rule names that holds no entry carries an
    /// empty reason, every slice of a [`SectionRule::Required`] rule names a
    /// section, and a [`SectionRule::OneOf`] rule's slices name one of the
    /// sections. A section's empty reason, when the document writes it, is
    /// a code of the form's [`ReasonSystem`].
    pub(super) fn hold_section_rules(&self) -> Result<(), DocumentError> {
        self.hold_reason_systems()?;
        for rule in self.form.rules {
            match *rule {
                SectionRule::Reasoned { rule, slices } => {
                    if let Some(section) = self.sections.iter().find(|section| {
                        slices.contains(&section.slot.slice)
                            && section.entries.is_empty()
                            && section.empty.is_none()
                            && !(rule == NOTED_RULE && section.is_noted())
                    }) {
                        return Err(DocumentError::Unreasoned {
                            slice: section.slot.slice,
                            rule,
                        });
                    }
                }
                SectionRule::Required { slices } => {
                    if let Some(slice) = slices.iter().find(|slice| {
                        !self
                            .sections
                            .iter()
                            .any(|section| section.slot.slice == **slice)
                    }) {
                        return Err(DocumentError::Lacking { slice });
                    }
                }
                SectionRule::Entered { entry, slice } => {
                    if !self
                        .sections
                        .iter()
                        .any(|section| section.slot.slice == slice && !section.entries.is_empty())
                    {
                        return Err(DocumentError::Unentered { entry, slice });
                    }
                }
                SectionRule::OneOf { invariant, slices } => {
                    if !self
                        .sections
                        .iter()
                        .any(|section| slices.contains(&section.slot.slice))
                    {
                        return Err(DocumentError::Absent { slices, invariant });
                    }
                }
            }
        }
        Ok(())
    }

    /// Holds the empty reason of every section with no entry to the form's
    /// [`ReasonSystem`]: a caller's code is of that system, and so is one
    /// coding of a mapping run's reason under
    /// [`ReasonSystem::DataAbsentReason`], the binding draft `EEHRxF` Annex IV
    /// gives; under [`ReasonSystem::ListEmptyReason`], a `preferred` binding,
    /// a run's reason is kept whole.
    fn hold_reason_systems(&self) -> Result<(), DocumentError> {
        let system = self.form.reasons.system();
        for section in &self.sections {
            if !section.entries.is_empty() {
                continue;
            }
            let held = match (&section.empty, self.form.reasons) {
                (None, _)
                | (Some(Emptied::Coded(_) | Emptied::Mapped(_)), ReasonSystem::ListEmptyReason)
                | (Some(Emptied::Absent(_)), ReasonSystem::DataAbsentReason) => true,
                (Some(Emptied::Coded(_)), ReasonSystem::DataAbsentReason)
                | (Some(Emptied::Absent(_)), ReasonSystem::ListEmptyReason) => false,
                (Some(Emptied::Mapped(reason)), ReasonSystem::DataAbsentReason) => {
                    reason.coding.iter().any(|coding| {
                        coding.system.as_ref().and_then(|uri| uri.value.as_deref()) == Some(system)
                    })
                }
            };
            if !held {
                return Err(DocumentError::ReasonSystem {
                    slice: section.slot.slice,
                    system,
                });
            }
        }
        Ok(())
    }

    /// Holds every entry to the elements the form's entry profiles require
    /// of its resource type ([`crate::document::form::EntryRule`]), before
    /// any metadata fills one, so an element the record does not give
    /// refuses the document.
    pub(super) fn hold_entry_rules(&self) -> Result<(), DocumentError> {
        if self.form.entries.is_empty() {
            return Ok(());
        }
        for (_, resource) in &self.entries {
            let object = Json::to_json(resource).map_err(codec)?;
            let kind = text(&object, "resourceType");
            for rule in self.form.entries {
                if kind != Some(rule.resource) {
                    continue;
                }
                if let Some(element) = rule
                    .elements
                    .iter()
                    .copied()
                    .find(|element| !object.contains_key(*element))
                {
                    return Err(DocumentError::EntryElement {
                        resource: rule.resource,
                        element,
                        profile: rule.profile,
                    });
                }
            }
        }
        Ok(())
    }

    /// Holds the document to the parts its form requires: the authors, the
    /// encounter, the language and the legal authentication.
    pub(super) fn hold_parts(&self) -> Result<(), DocumentError> {
        if self.form.encounter.is_some() && self.encounter.is_none() {
            return Err(DocumentError::Missing { part: "encounter" });
        }
        if self.form.authorship == Authorship::Record {
            self.hold_recorded_authors()?;
        }
        if self.form.language.required && self.language.is_none() {
            return Err(DocumentError::Missing { part: "language" });
        }
        if self.form.legal_authentication && !self.legally_authenticated() {
            return Err(DocumentError::MissingMetadata {
                element: "legalAuthentication",
            });
        }
        Ok(())
    }

    /// Holds the authors of a form whose authors are the record's
    /// ([`Authorship::Record`]): at least one, and each a `Practitioner`,
    /// `PractitionerRole` or `Organization`.
    fn hold_recorded_authors(&self) -> Result<(), DocumentError> {
        if self.authors.is_empty() {
            return Err(DocumentError::Unauthored);
        }
        for author in &self.authors {
            let recorded = self.entries.iter().any(|(full_url, resource)| {
                full_url == author
                    && matches!(
                        resource,
                        Resource::Practitioner(_)
                            | Resource::PractitionerRole(_)
                            | Resource::Organization(_)
                    )
            });
            if !recorded {
                return Err(DocumentError::Author {
                    full_url: author.clone(),
                });
            }
        }
        Ok(())
    }

    /// The report entry of a form that holds one, about `subject` and
    /// naming the composition at `composition_url`.
    pub(super) fn report_written(
        &mut self,
        subject: &str,
        composition_url: &str,
    ) -> Result<Option<(String, DiagnosticReport)>, DocumentError> {
        match (self.form.report, self.report.take()) {
            (Some(companion), Some(mut report)) => {
                self.categorise_report(&mut report);
                Ok(Some(self.report_entry(
                    companion,
                    report,
                    subject,
                    composition_url,
                )))
            }
            (None, None) => Ok(None),
            (Some(_), None) => Err(DocumentError::Report {
                expected: "requires",
            }),
            (None, Some(_)) => Err(DocumentError::Report {
                expected: "holds no",
            }),
        }
    }

    /// The `fullUrl` and the content of the report entry: `report` with the
    /// profile of `companion`, the document's identifier, its type among the
    /// codings, `subject`, and the extension naming the composition at
    /// `composition_url`.
    fn report_entry(
        &self,
        companion: Companion,
        mut report: DiagnosticReport,
        subject: &str,
        composition_url: &str,
    ) -> (String, DiagnosticReport) {
        let id = report.id.clone().unwrap_or_else(|| String::from(REPORT_ID));
        report.id = Some(id.clone());
        let profiles = &mut report.meta.get_or_insert_with(Meta::default).profile;
        if !profiles
            .iter()
            .any(|claimed| claimed.value.as_deref() == Some(companion.profile))
        {
            profiles.push(companion.profile.into());
        }
        let identifier = Identifier {
            system: Some(URN_SYSTEM.into()),
            value: Some(self.identifier.as_str().into()),
            ..Identifier::default()
        };
        if !report.identifier.contains(&identifier) {
            report.identifier.push(identifier);
        }
        match self.form.kind {
            Kind::Fixed(kind) => {
                let kind = coding(kind);
                if !report.code.coding.contains(&kind) {
                    report.code.coding.push(kind);
                }
            }
            Kind::Report { fallback, .. } => {
                if report.code.coding.is_empty() {
                    report.code.coding.push(coding(fallback));
                }
            }
        }
        for codes in self.form.categories {
            let wanted: Vec<_> = codes.iter().copied().map(coding).collect();
            match report
                .category
                .iter_mut()
                .find(|held| wanted.iter().any(|coding| held.coding.contains(coding)))
            {
                Some(held) => {
                    for coding in wanted {
                        if !held.coding.contains(&coding) {
                            held.coding.push(coding);
                        }
                    }
                }
                None => report.category.push(CodeableConcept {
                    coding: wanted,
                    ..CodeableConcept::default()
                }),
            }
        }
        report.subject = Some(reference(subject));
        report.encounter = self.encounter.as_deref().map(reference);
        report
            .extension
            .retain(|extension| extension.url != companion.back);
        report.extension.push(Extension {
            url: companion.back.into(),
            value: Some(ExtensionValue::Reference(Box::new(reference(
                composition_url,
            )))),
            ..Extension::default()
        });
        (self.full_url("DiagnosticReport", &id), report)
    }
}

/// Whether `reference` names an `Organization`, by its literal `Type/id` or
/// `{base}/Type/id` form (FHIR R4 `references.html`).
fn names_organization(reference: &Reference) -> bool {
    reference
        .reference
        .as_ref()
        .and_then(|text| text.value.as_deref())
        .is_some_and(|text| text.starts_with("Organization/") || text.contains("/Organization/"))
}
