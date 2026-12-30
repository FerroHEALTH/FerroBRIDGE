// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Why an operation refused, and the `OperationOutcome` it answers with.
//!
//! Every refusal carries the R4 issue type it renders as
//! (<https://hl7.org/fhir/R4/valueset-issue-type.html>) and its cause, so a
//! caller branches on the variant and a person reads the outcome.

use fhir_types::codec::DecodeError;
use fhir_types::operation::ParametersError;
use fhir_types::r4::operation_outcome::OperationOutcome;
use openehr_mapping_core::template::PathError;

use crate::engine::kept::turned::Turned;
use crate::engine::outcome::Warning;
use crate::engine::seam::ReferenceError;
use crate::engine::traverse::defaults::UncodedLanguage;
use crate::engine::traverse::error::EngineError;
use crate::operations::issues;
use crate::resolve::select::SelectError;

/// What the sender of a withdrawn resource has to do, which a refusal does not do for it.
const STILL_STANDS: &str = "; an earlier version that is in the record still stands, so take it \
                            back there";

/// The elements that say that a request is no order that stands.
const ORDER_STATUS: [&str; 2] = ["MedicationRequest.status", "RequestGroup.status"];

/// What the sender of an order that was cancelled, stopped or completed has to do, since a
/// refusal changes nothing of a version that is stored.
const STILL_ORDERED: &str = "; if the record holds an earlier version, it still shows this medicine \
                             as an order there: store a version without it over that one, or take \
                             that one back";

/// The element that says whether a request is an order.
const INTENT: &str = "MedicationRequest.intent";

/// What the sender of a request that is a part of a group has to do.
const SEND_THE_GROUP: &str = "; a request with the intent `option` is a part of a `RequestGroup` and \
                              no order by itself, so send it in one bundle with the group, and do \
                              not change its intent";

/// What the sender of an order without the name of its medicine has to do.
const SEND_THE_NAME: &str = "send the name in `medicationCodeableConcept`, in \
                             `Medication.code`, as the product name of the `Medication`, or in \
                             `medicationReference.display`";

/// Returns why a composition that would hold `turned` is refused: each order whose medicine has no
/// name by its place in the Bundle, and each other element by its path.
fn refused_for(turned: &[Turned]) -> String {
    let (nameless, others): (Vec<&Turned>, Vec<&Turned>) =
        turned.iter().partition(|one| one.is_nameless());
    let mut said = Vec::new();
    if !others.is_empty() {
        let paths: Vec<String> = (others.iter())
            .map(|one| format!("`{}`", one.path()))
            .collect();
        said.push(format!(
            "the composition has no place for {}, and without it would say something else than \
             what was sent, so nothing is stored{}",
            paths.join(", "),
            if others.iter().any(|one| one.is_withdrawn()) {
                STILL_STANDS
            } else if (others.iter()).any(|one| ORDER_STATUS.contains(&one.path())) {
                STILL_ORDERED
            } else if others.iter().any(|one| one.path() == INTENT) {
                SEND_THE_GROUP
            } else {
                ""
            }
        ));
    }
    if !nameless.is_empty() {
        let orders: Vec<String> = (nameless.iter())
            .map(|one| match one.entry() {
                Some(place) => format!("the order in Bundle.entry[{place}]"),
                None => String::from("an order that has no entry of its own"),
            })
            .collect();
        said.push(format!(
            "the name of the medicine is missing in {}, and an order is stored under that name, so \
             nothing is stored; {SEND_THE_NAME}",
            orders.join(", ")
        ));
    }
    said.join("; ")
}

/// Says why a bundle of `count` resources of the type `resource` is refused, and what to do.
///
/// No specification governs the advice: our own design.
fn several_of(resource: &str, count: usize) -> String {
    let mut said = format!(
        "the bundle carries {count} {resource} resources, and a composition is made of one, so \
         nothing is stored; send each in a bundle of its own"
    );
    if resource == "MedicationRequest" {
        said.push_str(
            " when it is a prescription by itself, or give the requests of one prescription the \
             same `groupIdentifier`",
        );
    }
    said
}

/// Why a prescription of several medicines is not stored.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PrescriptionError {
    /// A group names a request that is no entry of the bundle.
    #[error(
        "`{path}` names a request that the bundle does not hold, so a medicine would be missing \
         without a word; send every request of the prescription in one bundle"
    )]
    NotHeld {
        /// The element that names it.
        path: String,
    },
    /// Nothing tells a request from another one.
    #[error(
        "the MedicationRequest in Bundle.entry[{place}] has no `fullUrl` and no `id`, so what is \
         not stored of it could not be told from the others; send a `fullUrl`"
    )]
    Unnamed {
        /// Its place in `Bundle.entry`.
        place: usize,
    },
    /// The group and a request give the prescription another number.
    #[error(
        "`RequestGroup.groupIdentifier` is not the `MedicationRequest.groupIdentifier` in \
         Bundle.entry[{place}], and the record holds one number for the prescription; send the same \
         number in both"
    )]
    Numbered {
        /// The place of the request in `Bundle.entry`.
        place: usize,
    },
    /// The requests state another value for what the composition holds once.
    #[error(
        "its requests differ in {}, which a composition holds once for all of them; send the \
         requests that agree in a bundle of their own",
        differing.join(" and ")
    )]
    Differ {
        /// Each element they differ in.
        differing: Vec<String>,
    },
    /// One request is refused, and the prescription is not stored without it.
    #[error("the MedicationRequest in Bundle.entry[{place}] is refused")]
    Refused {
        /// Its place in `Bundle.entry`.
        place: usize,
        /// Why it is refused.
        #[source]
        source: Box<OperationError>,
    },
    /// The composition of one request does not read back.
    #[error("the composition of one of its requests does not read back")]
    Unreadable {
        /// The read failure.
        #[source]
        source: serde_json::Error,
    },
}

/// Why an operation did not answer.
#[derive(Debug, thiserror::Error)]
pub enum OperationError {
    /// The `Parameters` resource does not fit the declared parameter set.
    #[error("the ${operation} request does not fit its declared parameters")]
    Parameters {
        /// The operation code, without the `$`.
        operation: &'static str,
        /// Which parameter was refused and why.
        #[source]
        source: ParametersError,
    },
    /// The body is not the FHIR resource the operation takes.
    #[error("the ${operation} body is not a {expected}")]
    Body {
        /// The operation code, without the `$`.
        operation: &'static str,
        /// The resource type the operation takes.
        expected: &'static str,
        /// Why the strict codec refused it.
        #[source]
        source: Box<DecodeError>,
    },
    /// The composition string is not a JSON object.
    #[error("the composition parameter does not hold a JSON object")]
    Payload {
        /// Why the reader refused it.
        #[source]
        source: serde_json::Error,
    },
    /// A body that must be a JSON object is not one.
    #[error("the {what} is not a JSON object")]
    NotAnObject {
        /// What was read.
        what: &'static str,
    },
    /// A resource of the model does not render as JSON.
    #[error("a resource of the bundle does not render as JSON")]
    Encode {
        /// Why the encoder refused it.
        #[source]
        source: fhir_types::codec::EncodeError,
    },
    /// A FLAT composition arrived without `templateId`.
    ///
    /// "`templateId` ... is also **required** when submitting a flat
    /// Composition to `$tofhir`, because a flat payload does not carry its
    /// template inline" (`engine/rest-api.adoc` §Query parameters).
    #[error("a flat composition carries no template, so `templateId` is required")]
    FlatTemplate,
    /// A FLAT composition stands for more than one call takes
    /// ([`size`](crate::operations::contract::size)).
    #[error(
        "the flat composition is too large: it has more than {nodes} nodes, the empty places \
         below an index included, or a key of more than {} segments",
        crate::operations::contract::size::MAX_SEGMENTS
    )]
    FlatSize {
        /// The most nodes a document has.
        nodes: usize,
    },
    /// A canonical composition names no template and none was pinned.
    #[error(
        "the composition names no `archetype_details.template_id`, so `templateId` is required"
    )]
    CanonicalTemplate,
    /// The payload and the parameter name different templates.
    #[error("the composition names the template `{payload}` and the request pins `{pinned}`")]
    TemplateDisagreement {
        /// The template the composition carries inline.
        payload: String,
        /// The template the request pinned.
        pinned: String,
    },
    /// No template of that identifier is loaded.
    #[error("no operational template `{template}` is loaded")]
    UnknownTemplate {
        /// The template the request asked for.
        template: String,
    },
    /// No single compiled program answers the request.
    #[error("no single mapping answers this request")]
    Select {
        /// Why the selection did not narrow to one program.
        #[source]
        source: SelectError,
    },
    /// The bundle carries no resource of the type the program maps.
    #[error("the bundle carries no {resource} for the mapping `{context}`")]
    NoSubjectResource {
        /// The resource type the program maps.
        resource: String,
        /// The context mapping the program compiled from.
        context: String,
    },
    /// The selected mapping writes nothing into openEHR.
    #[error(
        "the mapping `{context}` writes a {resource} from the record and takes none into it, so \
         nothing of the bundle would be stored; keep the document itself, since its entries are \
         not taken in"
    )]
    ReadOnly {
        /// The resource type the program maps.
        resource: String,
        /// The context mapping the program compiled from.
        context: String,
    },
    /// The composition would hold a resource under another meaning, such as an
    /// order to give a medicine that is not to be given, or a diagnosis that was
    /// refuted or is only considered. An order of a medicine without a name is one too.
    #[error("{}", refused_for(turned))]
    Turned {
        /// Each element that says so.
        turned: Vec<Turned>,
        /// What the run noted as lost before it, in order.
        warnings: Vec<Warning>,
    },
    /// The bundle carries more than one resource of the mapped type.
    #[error("{}", several_of(resource, *count))]
    SeveralSubjectResources {
        /// The resource type the program maps.
        resource: String,
        /// How many the bundle carries.
        count: usize,
    },
    /// A prescription of several medicines is not stored.
    #[error("nothing of the prescription is stored")]
    Prescription {
        /// Why it is not.
        #[from]
        source: PrescriptionError,
    },
    /// No report belongs to the `Composition` of a laboratory document.
    #[error(
        "no DiagnosticReport is linked to the Composition: no section names one, the Composition \
         has no extension composition-diagnosticReportReference, and no report names the \
         Composition in its extension DiagnosticReport.composition"
    )]
    NoReport,
    /// More than one report belongs to the `Composition` of a laboratory
    /// document, which has one and only one.
    #[error(
        "{} reports are linked to the Composition, and a laboratory document has one: {}",
        reports.len(),
        reports.join(", ")
    )]
    SeveralReports {
        /// Each of them, in the order of the bundle.
        reports: Vec<String>,
    },
    /// The `Composition` of a laboratory document names a report that is no entry
    /// of the bundle.
    #[error(
        "the extension composition-diagnosticReportReference names {reference}, and the bundle \
         holds no DiagnosticReport under that name"
    )]
    ReportNotHeld {
        /// The reference as the `Composition` has it.
        reference: String,
    },
    /// The bundle references more than one subject.
    ///
    /// One Bundle maps to one composition, and a composition belongs to one
    /// EHR, so a mixed-subject Bundle cannot be one composition.
    #[error("the bundle references {} subjects: {}", subjects.len(), subjects.join(", "))]
    SeveralSubjects {
        /// Every distinct subject the bundle names, in order.
        subjects: Vec<String>,
    },
    /// The request names an entry its Bundle does not hold.
    #[error("the request maps entry {index} of a bundle of {entries} entries")]
    Focus {
        /// The index the request named.
        index: usize,
        /// The entries the Bundle holds.
        entries: usize,
    },
    /// The mapped resource states a `language` the composition cannot carry.
    ///
    /// `COMPOSITION.language` is coded from the openEHR `languages` code set
    /// (<https://specifications.openehr.org/releases/RM/Release-1.1.0/ehr.html#_composition_class>),
    /// and a composition in another language than the one its source states
    /// would misstate the record.
    #[error("the mapped {resource} states a language the composition cannot carry")]
    Language {
        /// The resource type the program maps.
        resource: String,
        /// The tag the resource states.
        #[source]
        source: UncodedLanguage,
    },
    /// The mapping did not run to completion.
    #[error("the mapping did not run to completion")]
    Mapping {
        /// The element the engine refused.
        #[source]
        source: Box<EngineError>,
        /// What the run noted as lost before it, in order.
        warnings: Vec<Warning>,
    },
    /// The composition could not be converted between its two serializations.
    #[error("the composition could not be converted between its serializations")]
    Serialization {
        /// Why the conversion refused.
        #[source]
        source: Box<PathError>,
    },
    /// The mapped resource is not a resource of the FHIR version in play.
    #[error("the mapping produced a document the {version} model does not admit")]
    Mapped {
        /// The FHIR version the model carries.
        version: &'static str,
        /// Why the strict codec refused it.
        #[source]
        source: Box<DecodeError>,
    },
    /// Neither the mapping nor the composition gives the mapped resource an
    /// identity.
    ///
    /// The chapter puts a `Provenance` in every `$tofhir` Bundle, and
    /// `Provenance.target` is a reference, so a resource with no identity
    /// cannot be the target of one.
    #[error(
        "the mapped {resource} carries no `id` and the composition carries no `uid`, so the \
         Provenance has nothing to target"
    )]
    Unidentified {
        /// The resource type the program maps.
        resource: String,
    },
    /// Two resources of one answer took the same identity.
    ///
    /// A Bundle entry's `fullUrl` and the `Provenance` target name a resource
    /// by `<type>/<id>`, so two resources sharing one could not be told apart
    /// (<https://hl7.org/fhir/R4/bundle.html#references>).
    #[error("two resources of the answer take the identity {reference}")]
    DuplicateId {
        /// The `<type>/<id>` the resources share.
        reference: String,
    },
    /// The caller's identity seam assigned the mapped resource no id.
    #[error("the identity seam assigned the mapped {resource} no id")]
    Identity {
        /// The resource type the program maps.
        resource: String,
        /// Why the seam refused.
        #[source]
        source: ReferenceError,
    },
    /// The caller's identity seam answered an id outside the R4 `id`
    /// grammar (<https://hl7.org/fhir/R4/datatypes.html#id>).
    #[error("the identity seam assigned the mapped {resource} the id `{id}`, which is no FHIR id")]
    InvalidId {
        /// The resource type the program maps.
        resource: String,
        /// The id the seam answered.
        id: String,
    },
}

impl OperationError {
    /// Returns the R4 issue type this refusal renders as.
    ///
    /// The codes are the ones `valueset-issue-type.html` defines
    /// (<https://hl7.org/fhir/R4/valueset-issue-type.html>).
    #[must_use]
    pub fn issue_type(&self) -> &'static str {
        match *self {
            Self::Parameters { ref source, .. } => parameters_issue_type(source),
            Self::Prescription { ref source } => match *source {
                PrescriptionError::Refused { ref source, .. } => source.issue_type(),
                PrescriptionError::NotHeld { .. } => "not-found",
                PrescriptionError::Unreadable { .. } => "processing",
                PrescriptionError::Unnamed { .. }
                | PrescriptionError::Numbered { .. }
                | PrescriptionError::Differ { .. } => "business-rule",
            },
            Self::Body { .. }
            | Self::Payload { .. }
            | Self::NotAnObject { .. }
            | Self::Encode { .. }
            | Self::Mapped { .. } => "structure",
            // NOTE: valueset-issue-type.html, a value no code of the bound set carries is
            // "not in the applicable value set" (`code-invalid`).
            Self::Language { .. } => "code-invalid",
            Self::FlatTemplate | Self::CanonicalTemplate => "required",
            // NOTE: valueset-issue-type.html, `too-costly`: "stopped to protect server resources".
            Self::FlatSize { .. } => "too-costly",
            Self::TemplateDisagreement { .. } | Self::Focus { .. } => "invalid",
            Self::UnknownTemplate { .. }
            | Self::NoSubjectResource { .. }
            | Self::NoReport
            | Self::ReportNotHeld { .. } => "not-found",
            Self::Select { ref source } => match *source {
                SelectError::Ambiguous { .. } => "multiple-matches",
                SelectError::NoMatch { .. } | SelectError::ProfileVersion { .. } => "not-found",
            },
            Self::ReadOnly { .. } | Self::Turned { .. } => "not-supported",
            Self::SeveralSubjectResources { .. }
            | Self::SeveralSubjects { .. }
            | Self::SeveralReports { .. } => "business-rule",
            Self::Mapping { .. }
            | Self::Serialization { .. }
            | Self::Unidentified { .. }
            | Self::DuplicateId { .. } => "processing",
            // NOTE: valueset-issue-type.html: a refusing identity seam is "an
            // unexpected internal error" (`exception`), and an id it answers
            // outside the `id` grammar fails "a content validation rule" (`value`).
            Self::Identity { .. } => "exception",
            Self::InvalidId { .. } => "value",
        }
    }

    /// Returns the `OperationOutcome` this refusal answers with.
    ///
    /// The first issue is the one `error`, because strictness is the default: a
    /// failed mapping answers an outcome and no Bundle or composition. The losses the
    /// run noted before it follow, since one of them often says what to correct, such
    /// as a reference that names no entry of the Bundle.
    #[must_use]
    pub fn outcome(&self) -> OperationOutcome {
        let refusal = issues::issue(issues::ERROR, self.issue_type(), &self.rendered());
        OperationOutcome {
            issue: std::iter::once(refusal)
                .chain(self.warnings().iter().map(issues::of_warning))
                .collect(),
            ..OperationOutcome::default()
        }
    }

    /// Returns what the run noted as lost before it was refused, in order.
    #[must_use]
    pub fn warnings(&self) -> &[Warning] {
        match self {
            Self::Mapping { warnings, .. } | Self::Turned { warnings, .. } => warnings,
            Self::Prescription {
                source: PrescriptionError::Refused { source, .. },
            } => source.warnings(),
            _ => &[],
        }
    }

    /// Returns the text the outcome carries.
    ///
    /// The whole cause chain is rendered, because a refusal naming only its
    /// outermost layer tells a mapping author nothing. The text answers the
    /// caller that sent the content and never reaches a log; "Diagnostic
    /// information" is what `OperationOutcome.details` is for
    /// (<https://hl7.org/fhir/R4/operationoutcome.html>).
    fn rendered(&self) -> String {
        let mut line = self.to_string();
        let mut cause: Option<&dyn core::error::Error> = core::error::Error::source(self);
        while let Some(source) = cause {
            line.push_str(": ");
            line.push_str(&source.to_string());
            cause = source.source();
        }
        line
    }
}

/// Returns the R4 issue type one parameter refusal renders as.
fn parameters_issue_type(error: &ParametersError) -> &'static str {
    match *error {
        ParametersError::Unnamed { .. }
        | ParametersError::Undeclared { .. }
        | ParametersError::Repeated { .. } => "structure",
        ParametersError::Missing { .. } | ParametersError::MissingValue { .. } => "required",
        ParametersError::WrongType { .. } => "value",
    }
}

#[cfg(test)]
mod tests {
    use super::OperationError;
    use fhir_types::operation::ParametersError;

    #[test]
    fn a_flat_payload_without_a_template_is_required() {
        let error = OperationError::FlatTemplate;
        assert_eq!(error.issue_type(), "required");
        let outcome = error.outcome();
        assert_eq!(outcome.issue.len(), 1);
        assert_eq!(
            outcome
                .issue
                .first()
                .and_then(|issue| issue.code.value.clone()),
            Some(String::from("required"))
        );
    }

    #[test]
    fn an_undeclared_parameter_is_a_structural_refusal() {
        let error = OperationError::Parameters {
            operation: crate::operations::TO_FHIR,
            source: ParametersError::Undeclared {
                operation: "$tofhir",
                name: String::from("subject"),
            },
        };
        assert_eq!(error.issue_type(), "structure");
        let outcome = error.outcome();
        let text = outcome
            .issue
            .first()
            .and_then(|issue| issue.details.as_ref())
            .and_then(|details| details.text.as_ref())
            .and_then(|text| text.value.clone())
            .unwrap_or_default();
        assert!(
            text.contains("subject"),
            "the outcome names the refused parameter: {text}"
        );
    }
}
