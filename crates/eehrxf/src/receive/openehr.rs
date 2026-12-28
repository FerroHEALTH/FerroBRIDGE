// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A received document mapped into openEHR, the original kept beside it
//! (feature `openehr`).
//!
//! FHIRconnect's `$toopenehr` maps one Bundle into one composition through
//! the context whose profile the Bundle's resources claim
//! (<https://sevkohler.github.io/FHIRconnect-spec/build/site/FHIRconnect/v1.0.0/basics/main.html>).
//! [`Mapping::to_openehr`] runs it in process over the received document,
//! then keeps the document itself in the composition: the openEHR RM lets
//! `FEEDER_AUDIT.original_content` carry "the original content item itself
//! ... included inline", and puts a single one at the composition node to
//! establish "basic equivalent between the whole Composition and the whole
//! document" (RM Release 1.1.0, Common IM, §Original Content,
//! <https://specifications.openehr.org/releases/RM/Release-1.1.0/common.html#_feeder_audit_class>).
//! What the mapping does not carry into structured content is therefore
//! still stored, and what the run declared lost travels beside the
//! composition as an `OperationOutcome`. Each element of the received
//! resources the project accounts for and the run did not carry is also named
//! in the composition itself, by its FHIRPath and never by its value, in the
//! `other_details` of its `FEEDER_AUDIT.feeder_system_audit`, the RM's place
//! for "custom meta-data" of a system that handled the item (Common IM,
//! `FEEDER_AUDIT_DETAILS`), beside the original content that keeps it. Where
//! the project's template has a composition-level comment
//! ([`crate::mappings::Project::note`]), the same paths are written there as
//! well, in the `other_context` a clinician reading the record sees (EHR IM,
//! `EVENT_CONTEXT.other_context`).

#![expect(
    clippy::disallowed_types,
    reason = "the exchange format is read and written as FHIR JSON before it is typed"
)]

use std::fmt;

use fhir_types::codec::Value;
use fhir_types::r4::bundle::Bundle;
use fhir_types::r4::operation_outcome::{OperationOutcome, OperationOutcomeIssue};
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::library::Library;
use fhirconnect::engine::outcome::Location;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::SkipReason;
use fhirconnect::engine::outcome::Warning;
use fhirconnect::engine::seam::NoReferences;
use fhirconnect::engine::seam::Seams;
use fhirconnect::operations::contract::ToOpenehrRequest;
use fhirconnect::operations::contract::ToOpenehrResponse;
use fhirconnect::operations::error::OperationError;
use fhirconnect::operations::run;
use fhirconnect::operations::run::Settings;
use fhirconnect::operations::run::Transformed;
use openehr_base::containers::NonEmptyVec;
use openehr_base::v1_3::base_types::identification::locatable_ref::LocatableRef;
use openehr_mapping_core::composition::audit::FILLED_VALUE;
use openehr_rm::v1_2::common::archetyped::feeder_audit::FeederAudit;
use openehr_rm::v1_2::common::archetyped::feeder_audit_details::FeederAuditDetails;
use openehr_rm::v1_2::common::generic::party_identified::{PartyIdentified, PartyIdentifiedData};
use openehr_rm::v1_2::common::generic::party_proxy::PartyProxy;
use openehr_rm::v1_2::common::generic::party_self::PartySelf;
use openehr_rm::v1_2::composition::composition::Composition;
use openehr_rm::v1_2::composition::content::content_item::ContentItem;
use openehr_rm::v1_2::composition::content::entry::instruction_details::InstructionDetails;
use openehr_rm::v1_2::data_structures::item_structure::item_structure::ItemStructure;
use openehr_rm::v1_2::data_structures::item_structure::item_tree::ItemTree;
use openehr_rm::v1_2::data_structures::representation::item::Item;
use openehr_rm::v1_2::data_types::basic::dv_identifier::DvIdentifier;
use openehr_rm::v1_2::data_types::encapsulated::dv_encapsulated::DvEncapsulated;
use openehr_rm::v1_2::data_types::encapsulated::dv_parsable::DvParsable;

use crate::mapping::Mapping;
use crate::mappings::Note;
use crate::receive::ReceivedDocument;
use crate::receive::ReceivedResources;
use crate::receive::accounted;
use crate::receive::left_out::LeftOut;
use crate::receive::left_out::Standing;
use crate::receive::reference;

/// The media type of FHIR JSON (<https://hl7.org/fhir/R4/json.html>), the
/// `DV_PARSABLE.formalism` the original document is kept under.
pub const FHIR_JSON: &str = "application/fhir+json";

/// The name of the declaration of the elements a composition does not carry.
pub const DECLARATION: &str = "Elements of the received document this composition does not carry";

/// The opening of the part of the composition-level comment that names, to the record's
/// reader, the elements the composition does not carry; the FHIRPath of each
/// follows it, separated by `"; "`.
pub const COMMENT_LEAD: &str = "This composition does not carry these elements of the received \
                                document, which FEEDER_AUDIT.original_content keeps: ";

/// The value of each declared element.
pub const NOT_CARRIED: &str = "The composition carries this element of the received document in no \
                               structured element; FEEDER_AUDIT.original_content keeps it.";

// NOTE: RM Release 1.1.0, Common IM, FEEDER_AUDIT_DETAILS.other_details is "custom meta-data" that
// "may be archetyped"; the declaration is not, so its node ids are local to it.
/// The node id of the declaration's tree.
const DECLARATION_TREE: &str = "at0000";
/// The node id of each declared element.
const DECLARED_ELEMENT: &str = "at0001";

/// The openEHR composition a received document maps to.
#[derive(Debug, Clone)]
pub struct ReceivedComposition {
    model: Composition,
    composition: String,
    template_id: String,
    outcome: Option<OperationOutcome>,
    not_carried: Vec<String>,
}

// NOTE: no specification governs this: our own design; the canonical JSON is written from
// the model, so two compositions are equal when their canonical JSON is.
impl PartialEq for ReceivedComposition {
    fn eq(&self, other: &Self) -> bool {
        self.composition == other.composition
            && self.template_id == other.template_id
            && self.outcome == other.outcome
    }
}

impl Eq for ReceivedComposition {}

impl ReceivedComposition {
    /// Returns the composition in canonical JSON, the body of an ITS-REST
    /// `composition_create`.
    #[must_use]
    pub fn composition(&self) -> &str {
        &self.composition
    }

    /// Returns the composition as the RM model holds it, the typed body the
    /// `openehr-its` client sends to `composition_create`.
    #[must_use]
    pub const fn model(&self) -> &Composition {
        &self.model
    }

    /// Returns the template the composition is of.
    #[must_use]
    pub fn template_id(&self) -> &str {
        &self.template_id
    }

    /// Returns what the run declared lost, when it declared a loss.
    #[must_use]
    pub const fn outcome(&self) -> Option<&OperationOutcome> {
        self.outcome.as_ref()
    }

    /// Returns the FHIRPath of each element of the received resources the
    /// composition does not carry, in the order the run declared them, each
    /// once; the composition's feeder audit names them, and so does its
    /// comment where the template has one.
    #[must_use]
    pub fn not_carried(&self) -> &[String] {
        &self.not_carried
    }
}

impl Mapping {
    /// Maps a received document into one openEHR composition, the document
    /// itself kept in the composition's `FEEDER_AUDIT.original_content`.
    ///
    /// The whole document Bundle is the `$toopenehr` input, so the context
    /// that maps it is the one whose profile its resources claim, and a
    /// mapping may follow the document's references into its other entries.
    /// The composition is read back as RM 1.2 canonical JSON, the original
    /// document is set as a `DV_PARSABLE` with the formalism [`FHIR_JSON`],
    /// and it is written out again. `settings` names the engine's device,
    /// the system its `FEEDER_AUDIT` records. Each received instance of an
    /// element the mapping accounts for ([`Mapping::accounting`]) that the
    /// run carried into no structured element is declared in the
    /// composition's [`ReceivedComposition::outcome`] beside the engine's own
    /// losses, and named by its FHIRPath in the other details of the
    /// composition's feeder system audit ([`DECLARATION`]), beside the
    /// original content that keeps it ([`ReceivedComposition::not_carried`]).
    /// When the shipped project declares a composition-level comment
    /// ([`crate::mappings::Project::note`]), one comment opening with
    /// [`COMMENT_LEAD`] names the same paths in the composition's
    /// `other_context`, where the record's reader sees it. A resource left out
    /// because the composition would say its opposite stands before it in a
    /// line of its own, with its name and why it is not there.
    ///
    /// # Errors
    ///
    /// Returns [`ReceiveMappingError::Run`] when the engine refuses the
    /// document, [`ReceiveMappingError::Displaced`] when it would lose one of
    /// several elements that end in one place, [`ReceiveMappingError::Original`] when its text does not
    /// read as JSON, [`ReceiveMappingError::Composition`] when its composition
    /// does not read as RM canonical JSON, [`ReceiveMappingError::Untemplated`]
    /// when it names no template, [`ReceiveMappingError::OriginalTaken`] when
    /// the mapping already wrote an original content,
    /// [`ReceiveMappingError::DeclarationTaken`] when it already wrote the
    /// feeder system audit's other details,
    /// [`ReceiveMappingError::Uncontexted`] when a comment is due and the
    /// composition has no context, [`ReceiveMappingError::CommentTaken`] when
    /// the mapping already wrote the comment or another `other_context`, and
    /// [`ReceiveMappingError::Encode`] when it cannot be written out.
    pub fn to_openehr(
        &self,
        document: &ReceivedDocument,
        settings: &Settings,
    ) -> Result<ReceivedComposition, ReceiveMappingError> {
        self.compose(document.bundle(), document.original(), settings)
    }

    /// Maps resources received outside a document into one openEHR
    /// composition, the collection itself kept in the composition's
    /// `FEEDER_AUDIT.original_content`, as [`Mapping::to_openehr`] keeps a
    /// document.
    ///
    /// The whole collection is the `$toopenehr` input, so the context that
    /// maps it is the one whose profile its resources claim, and a mapping
    /// follows a reference into the collection's other entries: a
    /// `MedicationDispense-eu-mpd` and the `Medication-eu-mpd` it
    /// references give one composition of the dispense.
    ///
    /// # Errors
    ///
    /// The errors of [`Mapping::to_openehr`].
    pub fn resources_to_openehr(
        &self,
        resources: &ReceivedResources,
        settings: &Settings,
    ) -> Result<ReceivedComposition, ReceiveMappingError> {
        self.compose(resources.bundle(), resources.original(), settings)
    }

    /// Maps `bundle` into one composition, a resource it would hold under
    /// another meaning left out and named ([`Standing`]), `original` kept as its original
    /// content.
    fn compose(
        &self,
        bundle: &Bundle,
        original: &str,
        settings: &Settings,
    ) -> Result<ReceivedComposition, ReceiveMappingError> {
        let (transformed, left_out) = self.run_standing(bundle, settings)?;
        whole(transformed.displaced())?;
        let received: Value = serde_json::from_str(original)
            .map_err(|source| ReceiveMappingError::Original { source })?;
        let not_carried = accounted::not_carried(
            &received,
            self.accounted(),
            self.followed(),
            transformed.reads(),
        );
        let not_carried: Vec<OperationOutcomeIssue> = left_out
            .iter()
            .map(|one| one.issue(self.note().is_some()))
            .chain(not_carried)
            .collect();
        let mut lost = self::left_out(transformed.warnings());
        lost.extend(lost_paths(&not_carried));
        let response = transformed.into_response();
        let mut outcome = response.outcome().cloned();
        if !not_carried.is_empty() {
            outcome
                .get_or_insert_with(OperationOutcome::default)
                .issue
                .extend(not_carried);
        }
        let mut composition: Composition = serde_json::from_str(response.composition())
            .map_err(|source| ReceiveMappingError::Composition { source })?;
        let template_id = composition
            .archetype_details
            .as_ref()
            .and_then(|details| details.template_id.as_ref())
            .map(|template| template.value.clone())
            .ok_or(ReceiveMappingError::Untemplated)?;
        keep(&mut composition, original, &lost, settings.device())?;
        if let Some(note) = self.note()
            && !lost.is_empty()
        {
            let text = commented(&left_out, &lost, &received);
            comment(&mut composition, &note, &text)?;
        }
        let canonical = serde_json::to_string(&composition)
            .map_err(|source| ReceiveMappingError::Encode { source })?;
        Ok(ReceivedComposition {
            model: composition,
            composition: canonical,
            template_id,
            outcome,
            not_carried: lost,
        })
    }

    /// Runs `$toopenehr` over `bundle`, leaving out each resource the
    /// composition would hold under another meaning.
    fn run_standing(
        &self,
        bundle: &Bundle,
        settings: &Settings,
    ) -> Result<(Transformed<ToOpenehrResponse>, Vec<LeftOut>), ReceiveMappingError> {
        let refuse = |source| ReceiveMappingError::Run {
            source: Box::new(source),
        };
        let mut standing = Standing::new(bundle);
        loop {
            let request = ToOpenehrRequest::new(standing.bundle().clone())
                .with_template_id(self.template().clone());
            let ran = run::to_openehr_with_warnings(
                self.programs(),
                &SCHEMAS,
                &Seams::default()
                    .with_references(&NoReferences)
                    .with_functions(&Library),
                settings,
                &request,
            );
            match ran {
                Ok(transformed) => return Ok((transformed, standing.into_left_out())),
                Err(refused) => standing.leave_out(refused).map_err(refuse)?,
            }
        }
    }
}

/// Returns the FHIRPath of each entry of a document that `warnings` say was left
/// out, in their order.
///
/// The record has no place for what the resource of such an entry states
/// ([`SkipReason::NoPlace`]), such as that the patient has no allergy.
#[must_use]
pub fn left_out(warnings: &[Warning]) -> Vec<String> {
    warnings
        .iter()
        .filter(|warning| {
            matches!(
                *warning.loss(),
                Loss::Skipped {
                    reason: SkipReason::NoPlace,
                    ..
                }
            )
        })
        .filter_map(|warning| warning.location().fhir().map(str::to_owned))
        .collect()
}

/// Returns `composition`, canonical JSON, with `original` as its
/// `FEEDER_AUDIT.original_content` and each element of `lost` named beside it
/// ([`DECLARATION`]), the audit of the system `system`.
///
/// # Errors
///
/// Returns [`ReceiveMappingError::Composition`] when the text is no RM canonical
/// JSON, [`ReceiveMappingError::OriginalTaken`] and
/// [`ReceiveMappingError::DeclarationTaken`] when the mapping already wrote in
/// those places, and [`ReceiveMappingError::Encode`] when it cannot be written
/// out.
pub fn declared(
    composition: &str,
    original: &str,
    lost: &[String],
    system: &str,
) -> Result<String, ReceiveMappingError> {
    let mut composition: Composition = serde_json::from_str(composition)
        .map_err(|source| ReceiveMappingError::Composition { source })?;
    keep(&mut composition, original, lost, system)?;
    serde_json::to_string(&composition).map_err(|source| ReceiveMappingError::Encode { source })
}

/// Writes `original` into `composition` as its original content, and the name of
/// each element of `lost` into the other details of the audit of `system`.
fn keep(
    composition: &mut Composition,
    original: &str,
    lost: &[String],
    system: &str,
) -> Result<(), ReceiveMappingError> {
    let details = || {
        Box::new(FeederAuditDetails {
            system_id: system.to_owned(),
            location: None,
            subject: None,
            provider: None,
            time: None,
            version_id: None,
            other_details: None,
        })
    };
    let audit = composition.feeder_audit.get_or_insert_with(|| {
        Box::new(FeederAudit {
            originating_system_item_ids: None,
            feeder_system_item_ids: None,
            original_content: None,
            originating_system_audit: details(),
            feeder_system_audit: None,
        })
    });
    if audit.original_content.is_some() {
        return Err(ReceiveMappingError::OriginalTaken);
    }
    if !lost.is_empty() {
        let feeder = audit.feeder_system_audit.get_or_insert_with(details);
        let filled = filled_values(feeder.other_details.take())?;
        feeder.other_details = Some(Box::new(declaration(lost, filled)?));
    }
    audit.original_content = Some(Box::new(DvEncapsulated::DvParsable(DvParsable {
        charset: None,
        language: None,
        value: original.to_owned(),
        formalism: FHIR_JSON.to_owned(),
    })));
    Ok(())
}

/// Checks that no element took the place of another in the composition, `gone`
/// naming those one did.
fn whole(gone: &[Location]) -> Result<(), ReceiveMappingError> {
    let displaced: Vec<String> = gone
        .iter()
        .filter_map(|location| location.fhir().map(str::to_owned))
        .collect();
    if displaced.is_empty() {
        return Ok(());
    }
    Err(ReceiveMappingError::Displaced { displaced })
}

/// The FHIRPath of every element `issues` declares the composition does not
/// carry, each once, in the order declared.
fn lost_paths(issues: &[OperationOutcomeIssue]) -> Vec<String> {
    let mut lost: Vec<String> = Vec::new();
    for path in issues
        .iter()
        .flat_map(|issue| issue.expression.iter())
        .filter_map(|path| path.value.as_deref())
    {
        if !lost.iter().any(|held| held == path) {
            lost.push(path.to_owned());
        }
    }
    lost
}

/// The values `details` says the run filled in because nobody stated them
/// ([`FILLED_VALUE`]), which stay beside the declaration.
///
/// # Errors
///
/// Returns [`ReceiveMappingError::DeclarationTaken`] when `details` holds
/// anything else.
fn filled_values(details: Option<Box<ItemStructure>>) -> Result<Vec<Item>, ReceiveMappingError> {
    let items = match details.map(|details| *details) {
        None => Vec::new(),
        Some(ItemStructure::ItemTree(tree)) => tree.items.unwrap_or_default(),
        Some(_) => return Err(ReceiveMappingError::DeclarationTaken),
    };
    let filled = |item: &Item| matches!(item, Item::Element(element) if element.archetype_node_id == FILLED_VALUE);
    if items.iter().all(filled) {
        Ok(items)
    } else {
        Err(ReceiveMappingError::DeclarationTaken)
    }
}

/// The declaration of the elements `lost` names, an `ITEM_TREE` of one
/// `ELEMENT` per element, named by its FHIRPath and saying that the
/// composition's original content keeps it, with the `filled` values after them.
fn declaration(lost: &[String], filled: Vec<Item>) -> Result<ItemStructure, ReceiveMappingError> {
    let items: Vec<serde_json::Value> = lost
        .iter()
        .map(|path| {
            serde_json::json!({
                "_type": "ELEMENT",
                "name": {"_type": "DV_TEXT", "value": path},
                "archetype_node_id": DECLARED_ELEMENT,
                "value": {"_type": "DV_TEXT", "value": NOT_CARRIED},
            })
        })
        .collect();
    let mut tree: ItemTree = serde_json::from_value(serde_json::json!({
        "_type": "ITEM_TREE",
        "name": {"_type": "DV_TEXT", "value": DECLARATION},
        "archetype_node_id": DECLARATION_TREE,
        "items": items,
    }))
    .map_err(|source| ReceiveMappingError::Encode { source })?;
    tree.items.get_or_insert_with(Vec::new).extend(filled);
    Ok(ItemStructure::from(tree))
}

/// Returns the comment of a composition: what a clinician reads of each
/// resource of `received` that was left out, and each element of `lost` by its
/// FHIRPath.
fn commented(left_out: &[LeftOut], lost: &[String], received: &Value) -> String {
    let entries = received.as_object().map_or_default(reference::entries);
    let mut lines: Vec<String> = left_out.iter().map(|one| one.told(&entries)).collect();
    let paths: Vec<String> = lost
        .iter()
        .map(|path| {
            left_out
                .iter()
                .find(|one| one.at() == *path)
                .map_or_else(|| typed(path, received), LeftOut::words)
        })
        .collect();
    lines.push(format!("{COMMENT_LEAD}{}", paths.join("; ")));
    lines.join("\n")
}

/// Returns `path`, that of an entry of `received` with the type of its resource:
/// `Bundle.entry[7] (DocumentReference)`.
fn typed(path: &str, received: &Value) -> String {
    let kind = path
        .strip_prefix("Bundle.entry[")
        .and_then(|rest| rest.strip_suffix(']')?.parse::<usize>().ok())
        .and_then(|place| {
            let entry = received.get("entry")?.as_array()?.get(place)?;
            entry.get("resource")?.get("resourceType")?.as_str()
        });
    kind.map_or_else(|| path.to_owned(), |kind| format!("{path} ({kind})"))
}

/// Writes the comment `note` declares into `composition`'s
/// `context/other_context`, saying `text`.
fn comment(
    composition: &mut Composition,
    note: &Note,
    text: &str,
) -> Result<(), ReceiveMappingError> {
    let element: Item = serde_json::from_value(serde_json::json!({
        "_type": "ELEMENT",
        "name": {"_type": "DV_TEXT", "value": note.element_name},
        "archetype_node_id": note.element,
        "value": {"_type": "DV_TEXT", "value": text},
    }))
    .map_err(|source| ReceiveMappingError::Encode { source })?;
    let context = composition
        .context
        .as_deref_mut()
        .ok_or(ReceiveMappingError::Uncontexted)?;
    match context.other_context.as_mut() {
        None => {
            let mut tree: ItemTree = serde_json::from_value(serde_json::json!({
                "_type": "ITEM_TREE",
                "name": {"_type": "DV_TEXT", "value": note.tree_name},
                "archetype_node_id": note.tree,
            }))
            .map_err(|source| ReceiveMappingError::Encode { source })?;
            tree.items = Some(vec![element]);
            context.other_context = Some(ItemStructure::from(tree));
            Ok(())
        }
        Some(ItemStructure::ItemTree(tree)) if tree.archetype_node_id == note.tree => {
            let items = tree.items.get_or_insert_with(Vec::new);
            let taken = items.iter().any(|item| match item {
                Item::Element(held) => held.archetype_node_id == note.element,
                Item::Cluster(held) => held.archetype_node_id == note.element,
            });
            if taken {
                return Err(ReceiveMappingError::CommentTaken);
            }
            items.push(element);
            Ok(())
        }
        Some(_) => Err(ReceiveMappingError::CommentTaken),
    }
}

impl ReceivedComposition {
    /// Returns this composition with every entry's provider the subject of
    /// the record, for a document the subject inserted.
    ///
    /// The openEHR RM defines `ENTRY.provider` as "the agent who provided
    /// the information", which "is usually the patient or the clinician"
    /// (RM Release 1.1.0, EHR IM, §Entry and its Subclasses,
    /// <https://specifications.openehr.org/releases/RM/Release-1.1.0/ehr.html#_entry_class>),
    /// and refers to the subject of the record with a `PARTY_SELF` (Common
    /// IM, §`PARTY_SELF` and Referring to the Patient from the EHR,
    /// <https://specifications.openehr.org/releases/RM/Release-1.1.0/common.html#_party_self_class>).
    /// Each entry, in the composition and in every section, gets a
    /// `PARTY_SELF` with no `external_ref`, so the mark names no identifier
    /// of the patient. A provider the mapping wrote is replaced; the
    /// document as received stays in the original content.
    ///
    /// # Errors
    ///
    /// Returns [`SubjectInsertionError::NoEntry`] when the composition holds
    /// no entry, [`SubjectInsertionError::GenericEntry`] when it holds a
    /// `GENERIC_ENTRY`, which has no provider, and
    /// [`SubjectInsertionError::Encode`] when it cannot be written out.
    pub fn inserted_by_subject(self) -> Result<Self, SubjectInsertionError> {
        self.provided_by(&PartyProxy::PartySelf(PartySelf { external_ref: None }))
    }

    /// Returns this composition with every entry's provider `representative`,
    /// for a document a representative of the record's subject inserted for
    /// them.
    ///
    /// The Common IM refers to the subject of the record with a
    /// `PARTY_SELF`, "while `PARTY_IDENTIFIED` is used for all other
    /// situations" (RM Release 1.1.0, Common IM, §Referring to Demographic
    /// Entities,
    /// <https://specifications.openehr.org/releases/RM/Release-1.1.0/common.html#_referring_to_demographic_entities>),
    /// so each entry, in the composition and in every section, names the
    /// representative as a `PARTY_IDENTIFIED`, never as the subject. A
    /// provider the mapping wrote is replaced; the document as received
    /// stays in the original content.
    ///
    /// # Errors
    ///
    /// As [`ReceivedComposition::inserted_by_subject`].
    pub fn inserted_by_representative(
        self,
        representative: &Representative,
    ) -> Result<Self, SubjectInsertionError> {
        self.provided_by(&PartyProxy::PartyIdentified(
            PartyIdentified::PartyIdentified(representative.party.clone()),
        ))
    }

    /// Returns this composition with every entry's provider `provider`.
    fn provided_by(mut self, provider: &PartyProxy) -> Result<Self, SubjectInsertionError> {
        let marked = match self.model.content.as_mut() {
            Some(content) => mark(content, provider)?,
            None => 0,
        };
        if marked == 0 {
            return Err(SubjectInsertionError::NoEntry);
        }
        self.composition = serde_json::to_string(&self.model)
            .map_err(|source| SubjectInsertionError::Encode { source })?;
        Ok(self)
    }
}

/// A natural person who acts for the subject of a record, as a proxy or a
/// legal representative (Regulation (EU) 2025/327 Art 4(2)), named as a
/// `PARTY_IDENTIFIED`.
///
/// It holds at least one of a name and an identifier, as `PARTY_IDENTIFIED`
/// requires when it carries no `external_ref` (RM Release 1.1.0, Common IM,
/// `PARTY_IDENTIFIED` invariant `Basic_validity`). `Debug` shows which of
/// the two it holds and neither value.
#[derive(Clone, PartialEq)]
pub struct Representative {
    /// The representative as the provider every entry names.
    party: PartyIdentifiedData,
}

impl Representative {
    /// Returns the representative named `name` and identified by
    /// `identifier`, or `None` when neither is given.
    ///
    /// An empty name, or an identifier whose `id` is empty, counts as not
    /// given (RM Release 1.1.0, Common IM, `PARTY_IDENTIFIED` invariant
    /// `Name_valid`; Data Types IM, `DV_IDENTIFIER` invariant `Id_valid`).
    #[must_use]
    pub fn new(name: Option<String>, identifier: Option<DvIdentifier>) -> Option<Self> {
        let name = name.filter(|name| !name.is_empty());
        let identifiers = identifier
            .filter(|identifier| !identifier.id.is_empty())
            .map(NonEmptyVec::of);
        if name.is_none() && identifiers.is_none() {
            return None;
        }
        Some(Self {
            party: PartyIdentifiedData {
                external_ref: None,
                name,
                identifiers,
            },
        })
    }
}

impl fmt::Debug for Representative {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Representative")
            .field("name", &self.party.name.is_some())
            .field("identifier", &self.party.identifiers.is_some())
            .finish()
    }
}

/// Sets the provider of every entry among `items`, and in their sections,
/// to `provider`, and returns how many it set.
fn mark(items: &mut [ContentItem], provider: &PartyProxy) -> Result<usize, SubjectInsertionError> {
    let mut marked = 0_usize;
    for item in items {
        let named = match item {
            ContentItem::Section(section) => {
                let within = match section.items.as_mut() {
                    Some(items) => mark(items, provider)?,
                    None => 0,
                };
                marked = marked.saturating_add(within);
                continue;
            }
            ContentItem::GenericEntry(_) => return Err(SubjectInsertionError::GenericEntry),
            ContentItem::Action(entry) => &mut entry.provider,
            ContentItem::AdminEntry(entry) => &mut entry.provider,
            ContentItem::Evaluation(entry) => &mut entry.provider,
            ContentItem::Instruction(entry) => &mut entry.provider,
            ContentItem::Observation(entry) => &mut entry.provider,
        };
        *named = Some(Box::new(provider.clone()));
        marked = marked.saturating_add(1);
    }
    Ok(marked)
}

/// Why a composition cannot be marked as inserted by its subject.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SubjectInsertionError {
    /// The composition holds no entry, so nothing in it can carry the mark.
    #[error("the composition holds no entry a provider can be named in")]
    NoEntry,
    /// The composition holds a `GENERIC_ENTRY`, which has no provider.
    #[error("the composition holds a GENERIC_ENTRY, which names no provider")]
    GenericEntry,
    /// The marked composition cannot be written as canonical JSON.
    #[error("the marked composition cannot be written as canonical JSON")]
    Encode {
        /// The write failure.
        #[source]
        source: serde_json::Error,
    },
}

impl ReceivedComposition {
    /// Returns this composition with every `ACTION` it holds naming the
    /// `INSTRUCTION` that caused it, for a received dispense of an order the
    /// caller holds.
    ///
    /// The openEHR RM gives an `ACTION` the `instruction_details` of "the
    /// Instruction that caused this Action to be performed", whose
    /// `instruction_id` is a `LOCATABLE_REF` to that instruction and whose
    /// `activity_id` names the activity by its archetype path (RM Release
    /// 1.1.0, EHR IM, §`INSTRUCTION_DETAILS`,
    /// <https://specifications.openehr.org/releases/RM/Release-1.1.0/ehr.html#_instruction_details_class>).
    /// The caller resolves the instruction, so `instruction` names its
    /// versioned composition; no specification governs how a received
    /// dispense finds its order: our own design.
    ///
    /// # Errors
    ///
    /// Returns [`InstructionError::NoAction`] when the composition holds no
    /// `ACTION`, [`InstructionError::Taken`] when an `ACTION` already names an
    /// instruction, and [`InstructionError::Encode`] when the composition
    /// cannot be written out.
    pub fn instructed_by(
        mut self,
        instruction: &LocatableRef,
        activity_id: &str,
    ) -> Result<Self, InstructionError> {
        let details = InstructionDetails {
            instruction_id: instruction.clone(),
            activity_id: activity_id.to_owned(),
            wf_details: None,
        };
        let named = match self.model.content.as_mut() {
            Some(content) => instruct(content, &details)?,
            None => 0,
        };
        if named == 0 {
            return Err(InstructionError::NoAction);
        }
        self.composition = serde_json::to_string(&self.model)
            .map_err(|source| InstructionError::Encode { source })?;
        Ok(self)
    }
}

/// Names `details` on every `ACTION` of `items` and of the sections below
/// them, answering how many it named.
fn instruct(
    items: &mut [ContentItem],
    details: &InstructionDetails,
) -> Result<usize, InstructionError> {
    let mut named = 0_usize;
    for item in items {
        match item {
            ContentItem::Section(section) => {
                let within = match section.items.as_mut() {
                    Some(items) => instruct(items, details)?,
                    None => 0,
                };
                named = named.saturating_add(within);
            }
            ContentItem::Action(action) => {
                if action.instruction_details.is_some() {
                    return Err(InstructionError::Taken);
                }
                action.instruction_details = Some(Box::new(details.clone()));
                named = named.saturating_add(1);
            }
            ContentItem::AdminEntry(_)
            | ContentItem::Evaluation(_)
            | ContentItem::GenericEntry(_)
            | ContentItem::Instruction(_)
            | ContentItem::Observation(_) => {}
        }
    }
    Ok(named)
}

/// Why a composition cannot name the instruction its actions carry out.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum InstructionError {
    /// The composition holds no `ACTION`.
    #[error("the composition holds no ACTION")]
    NoAction,
    /// An `ACTION` of the composition already names an instruction.
    #[error("an ACTION of the composition already names an instruction")]
    Taken,
    /// The composition cannot be written as canonical JSON.
    #[error("the composition cannot be written as canonical JSON")]
    Encode {
        /// The write failure.
        #[source]
        source: serde_json::Error,
    },
}

/// Why a received document gives no composition.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ReceiveMappingError {
    /// The FHIRconnect engine refused the document: no context maps it, it
    /// names several subjects, or it carries an element the mapping cannot
    /// carry.
    #[error("the mapping run was refused")]
    Run {
        /// The engine's refusal.
        #[source]
        source: Box<OperationError>,
    },
    /// Several elements end in one place of the composition, so it would hold
    /// one of them and look whole: of two doses, the last.
    #[error("the composition has one place for several elements, so it would lose {}", displaced.join(", "))]
    Displaced {
        /// The FHIRPath of each element that another one took the place of.
        displaced: Vec<String>,
    },
    /// The engine's composition does not read as RM canonical JSON.
    #[error("the mapped composition does not read as RM canonical JSON")]
    Composition {
        /// The read failure.
        #[source]
        source: serde_json::Error,
    },
    /// The received text does not read as JSON.
    #[error("the received text does not read as JSON")]
    Original {
        /// The read failure.
        #[source]
        source: serde_json::Error,
    },
    /// The mapped composition names no template.
    #[error("the mapped composition names no template")]
    Untemplated,
    /// The mapping already wrote the composition's original content.
    #[error("the mapping already wrote the composition's original content")]
    OriginalTaken,
    /// The composition cannot be written as canonical JSON.
    #[error("the composition cannot be written as canonical JSON")]
    Encode {
        /// The write failure.
        #[source]
        source: serde_json::Error,
    },
    /// The mapping already wrote the other details of the composition's
    /// feeder system audit, where the elements it does not carry are
    /// declared.
    #[error("the mapping already wrote the feeder system audit's other details")]
    DeclarationTaken,
    /// The mapped composition has no context, whose `other_context` holds
    /// the comment that names the elements it does not carry.
    #[error("the mapped composition has no context for the comment on what it does not carry")]
    Uncontexted,
    /// The mapping already wrote the comment that names the elements the
    /// composition does not carry, or wrote an `other_context` that is not the
    /// tree the template declares for it.
    #[error("the mapping already wrote the comment on what the composition does not carry")]
    CommentTaken,
}

#[cfg(test)]
#[expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]
mod tests {
    use std::error::Error;

    use openehr_rm::v1_2::composition::composition::Composition;

    use super::{ReceivedComposition, SubjectInsertionError};

    /// A synthetic composition whose `content` member is `content`.
    fn composition(content: &str) -> Result<ReceivedComposition, Box<dyn Error>> {
        let text = format!(
            r#"{{
  "_type": "COMPOSITION",
  "name": {{ "_type": "DV_TEXT", "value": "Synthetic" }},
  "archetype_node_id": "openEHR-EHR-COMPOSITION.synthetic.v1",
  "archetype_details": {{
    "_type": "ARCHETYPED",
    "archetype_id": {{ "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-COMPOSITION.synthetic.v1" }},
    "template_id": {{ "_type": "TEMPLATE_ID", "value": "synthetic.v1" }},
    "rm_version": "1.1.0"
  }},
  "language": {{ "_type": "CODE_PHRASE", "terminology_id": {{ "_type": "TERMINOLOGY_ID", "value": "ISO_639-1" }}, "code_string": "en" }},
  "territory": {{ "_type": "CODE_PHRASE", "terminology_id": {{ "_type": "TERMINOLOGY_ID", "value": "ISO_3166-1" }}, "code_string": "NL" }},
  "category": {{ "_type": "DV_CODED_TEXT", "value": "persistent", "defining_code": {{ "_type": "CODE_PHRASE", "terminology_id": {{ "_type": "TERMINOLOGY_ID", "value": "openehr" }}, "code_string": "431" }} }},
  "composer": {{ "_type": "PARTY_SELF" }}{content}
}}"#
        );
        let model: Composition = serde_json::from_str(&text)?;
        Ok(ReceivedComposition {
            composition: serde_json::to_string(&model)?,
            model,
            template_id: String::from("synthetic.v1"),
            outcome: None,
            not_carried: Vec::new(),
        })
    }

    #[test]
    fn a_composition_with_no_entry_cannot_carry_the_mark() -> Result<(), Box<dyn Error>> {
        let refused = composition("")?.inserted_by_subject();
        assert!(
            matches!(refused, Err(SubjectInsertionError::NoEntry)),
            "{refused:?}"
        );
        let empty = composition(
            r#",
  "content": [{ "_type": "SECTION", "name": { "_type": "DV_TEXT", "value": "Empty" }, "archetype_node_id": "openEHR-EHR-SECTION.synthetic.v1" }]"#,
        )?;
        let refused = empty.inserted_by_subject();
        assert!(
            matches!(refused, Err(SubjectInsertionError::NoEntry)),
            "a section with no entry carries no mark: {refused:?}"
        );
        Ok(())
    }

    #[test]
    fn a_generic_entry_cannot_carry_the_mark() -> Result<(), Box<dyn Error>> {
        let generic = composition(
            r#",
  "content": [{
    "_type": "GENERIC_ENTRY",
    "name": { "_type": "DV_TEXT", "value": "Legacy" },
    "archetype_node_id": "openEHR-EHR-GENERIC_ENTRY.synthetic.v1",
    "data": { "_type": "ELEMENT", "name": { "_type": "DV_TEXT", "value": "Item" }, "archetype_node_id": "at0001" }
  }]"#,
        )?;
        let refused = generic.inserted_by_subject();
        assert!(
            matches!(refused, Err(SubjectInsertionError::GenericEntry)),
            "{refused:?}"
        );
        Ok(())
    }
}
