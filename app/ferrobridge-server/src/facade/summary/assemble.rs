// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The patient summary document of one patient, written from the
//! compositions of the patient's EHR.
//!
//! The entries are gathered wherever they stand in the record
//! ([`eehrxf::record`]). Each composition it answers runs through the EPS
//! project of `eehrxf`, every code in
//! no preferred system is translated on the terminology server
//! (`eehrxf::terminology::translation`), and the sections of every run are
//! placed in the form's slots. A required section with no entry is
//! `unavailable` (FHIR R4 `list-empty-reason`), and its narrative says that
//! nothing is recorded, or that the bridge does not supply the section, and
//! that neither means the patient has none. `nilknown` is a clinician's
//! statement, so it is written only where the record holds one, and the
//! narrative quotes it. An entry the record holds and the summary does not
//! list is counted and named. A term mapping the run wrote as no coding
//! and every element it could not carry are written into the section's
//! narrative. No specification governs these rules: our own design, against
//! the `Composition.section` elements of the form's profile.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::VecDeque;

use eehrxf::crosswalk::patient_summary::PATIENT_SUMMARY;
use eehrxf::crosswalk::patient_summary::SOURCES;
use eehrxf::document::Document;
use eehrxf::document::DocumentError;
use eehrxf::document::form::Form;
use eehrxf::document::form::ReasonSystem;
use eehrxf::document::form::SectionRule;
use eehrxf::document::form::Slot;
use eehrxf::document::section::DataAbsentReason;
use eehrxf::document::section::EmptyReason;
use eehrxf::document::section::MappedSection;
use eehrxf::document::section::Section;
use eehrxf::mapping::Mapping;
use eehrxf::mapping::MappingError;
use eehrxf::record::Exclusion;
use eehrxf::record::Gathered;
use eehrxf::record::Run;
use eehrxf::record::Unplaced;
use eehrxf::record::quoted::Quoted;
use eehrxf::terminology::Terminology;
use eehrxf::terminology::ehn;
use eehrxf::terminology::system::ARCHETYPE_LOCAL;
use eehrxf::terminology::translation::Binding;
use eehrxf::terminology::translation::TranslationError;
use eehrxf::terminology::translation::Translator;
use eehrxf::terminology::withheld::Withheld;
use fhir_types::r4::bundle::Bundle;
use fhir_types::r4::bundle::BundleEntry;
use fhir_types::r4::codeable_concept::CodeableConcept;
use fhir_types::r4::device::Device;
use fhir_types::r4::device::DeviceDeviceName;
use fhir_types::r4::device::DeviceVersion;
use fhir_types::r4::organization::Organization;
use fhir_types::r4::patient::Patient;
use fhir_types::r4::reference::Reference;
use fhir_types::r4::resource::Resource;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::operations::run::Settings;

/// The narrative of a section the record holds no entry for.
const NOTHING_RECORDED: &str = "Nothing is recorded for this section in the record this server reads. This does not mean that the patient has none.";

/// The narrative of a section whose entries the record holds and the summary
/// does not list.
const NOTHING_LISTED: &str =
    "This summary lists no entry for this section, and the record holds what is named here.";

/// The narrative of a required section no openEHR content feeds.
const NOT_SUPPLIED: &str = "This server does not supply this section: no openEHR content it reads feeds it, so the section says nothing about whether the patient has any.";

/// The narrative of a section the record holds entries for.
const RECORDED: &str = "This section lists what the record holds.";

/// What one summary is written from.
#[derive(Debug)]
pub(super) struct Inputs<'a> {
    /// The document form.
    pub(super) form: &'static Form,
    /// The value-set bindings the document's codes meet through the
    /// terminology server.
    pub(super) bindings: &'static [Binding],
    /// The absolute FHIR base every entry is named under.
    pub(super) base: &'a str,
    /// The document identifier, a `urn:uuid:` URN.
    pub(super) identifier: String,
    /// The instant it is written, a FHIR `instant`.
    pub(super) timestamp: String,
    /// The patient, as the party context renders it.
    pub(super) patient: Patient,
    /// The name of the organisation that operates this server.
    pub(super) operator: &'a str,
    /// The custodian the document names: the healthcare provider that holds
    /// the records behind the CDR.
    pub(super) custodian: &'a crate::facade::Custodian,
    /// What the patient's record holds for a summary.
    pub(super) record: &'a Gathered,
    /// The runs of the record, by position, whose entry the document cannot
    /// hold because it breaks the document's profile.
    pub(super) unfit: &'a BTreeSet<usize>,
}

/// Why a summary cannot be written.
#[derive(Debug, thiserror::Error)]
pub(super) enum AssemblyError {
    /// The document breaks a rule of its form.
    #[error("the patient summary cannot be written")]
    Document(#[from] DocumentError),
    /// The EPS project refused a composition.
    #[error("the patient summary project refused a composition")]
    Mapping(#[source] MappingError),
    /// A code could not be translated.
    #[error("a code of the patient summary could not be translated")]
    Translation(#[source] TranslationError),
}

/// The document, and the authors this server wrote into it.
#[derive(Debug)]
pub(super) struct Assembled {
    /// The document `Bundle`.
    pub(super) bundle: Bundle,
    /// The `fullUrl` of this server's `Device` and of its operator.
    pub(super) authored: Vec<String>,
    /// The `fullUrl` of each resource an entry of the record outside the
    /// patient summary template became, with the position of its run.
    pub(super) gathered: BTreeMap<String, usize>,
}

/// One slot as the runs filled it.
#[derive(Debug, Default)]
struct Filled {
    /// The `fullUrl` of every entry, in run order.
    entries: Vec<String>,
    /// The section the first run that placed it wrote, with its empty
    /// reason.
    mapped: Option<MappedSection>,
    /// The narrative lines of what the runs withheld or dropped, each once.
    lines: Vec<String>,
    /// How many elements the entries hold that the summary has no place for.
    unread: usize,
    /// The narrative lines that name where the entries come from.
    sources: Vec<String>,
    /// Whether an entry comes from outside the patient summary template.
    elsewhere: bool,
}

/// Writes the summary `inputs` describe, mapping each composition with
/// `mapping` and translating its codes through `terminology`.
///
/// # Errors
///
/// [`AssemblyError::Mapping`] when the project refuses a composition,
/// [`AssemblyError::Translation`] when the terminology server gives no
/// answer, and [`AssemblyError::Document`] for a document its form refuses.
pub(super) async fn assemble(
    inputs: Inputs<'_>,
    mapping: &Mapping,
    terminology: &Terminology,
) -> Result<Assembled, AssemblyError> {
    let mut document = Document::of(
        inputs.form,
        inputs.base,
        inputs.identifier,
        inputs.timestamp.clone(),
        String::from("Patient Summary"),
    );
    let subject = document.with_patient(inputs.patient)?;
    let operator_url = document.full_url("Organization", "operator");
    let device = document.with_author(&Resource::Device(Box::new(device(&operator_url))))?;
    document.with_author(&Resource::Organization(Box::new(Organization {
        id: Some(String::from("operator")),
        name: Some(inputs.operator.into()),
        ..Organization::default()
    })))?;
    document.with_custodian(Organization {
        id: Some(String::from("custodian")),
        ..inputs.custodian.organization()
    })?;
    let settings = Settings::new(device.clone(), inputs.timestamp);
    let mut translator =
        Translator::new(terminology, &ehn::PATIENT_SUMMARY).with_bindings(inputs.bindings);
    let mut filled: BTreeMap<&'static str, Filled> = BTreeMap::new();
    let mut unplaced = inputs.record.unplaced.clone();
    let mut gathered = BTreeMap::new();
    let mut pending: VecDeque<(usize, Cow<'_, Run>)> = inputs
        .record
        .runs
        .iter()
        .map(Cow::Borrowed)
        .enumerate()
        .collect();
    while let Some((position, run)) = pending.pop_front() {
        if inputs.unfit.contains(&position) {
            unplaced.extend(run.refused());
            continue;
        }
        let context = CallContext::new()
            .with_patient(reference(&subject))
            .with_who(reference(&device));
        let Some(ran) = mapped(&run, mapping, (&settings, context), &mut translator).await? else {
            let apart = run.apart();
            if apart.is_empty() {
                unplaced.extend(run.refused());
            }
            for part in apart.into_iter().rev() {
                pending.push_front((position, Cow::Owned(part)));
            }
            continue;
        };
        let single = matches!(run, Cow::Borrowed(_)) && !run.is_own();
        for section in document.with_mapped_composition(&ran.bundle)? {
            let slot = filled.entry(section.slot.slice).or_default();
            if single {
                gathered.extend(section.entries.iter().map(|url| (url.clone(), position)));
            }
            slot.take(section, &run, &ran);
        }
    }
    if !translator.unbound().is_empty() {
        tracing::warn!(
            unbound = translator.unbound().len(),
            "a patient summary holds bound concepts the terminology server maps into no bound system"
        );
    }
    if !translator.unregistered().is_empty() {
        tracing::warn!(
            unregistered = translator.unregistered().len(),
            "a patient summary holds codes of a code system the terminology server registers no address for"
        );
    }
    let fed = fed_slices();
    for slot in inputs.form.slots {
        let said = Said::of(inputs.record, &unplaced, slot.slice);
        if let Some(section) = written(inputs.form, slot, (filled.remove(slot.slice), &said), &fed)
        {
            document.with_section(section)?;
        }
    }
    Ok(Assembled {
        bundle: document.into_bundle()?,
        authored: vec![device, operator_url],
        gathered,
    })
}

/// What one run answered.
struct Ran {
    /// The mapped resources, their codes translated.
    bundle: Bundle,
    /// The narrative lines of what the run withheld or dropped.
    lines: Vec<String>,
    /// How many elements it left unread.
    unread: usize,
}

/// Maps `run` and translates its codes; `None` when the project refuses it or
/// lists no entry of it, so nothing of it is dropped in silence.
async fn mapped(
    run: &Run,
    mapping: &Mapping,
    (settings, context): (&Settings, CallContext),
    translator: &mut Translator<'_>,
) -> Result<Option<Ran>, AssemblyError> {
    let (answer, warnings) =
        match mapping.to_fhir_with_warnings(&run.composition(), settings, context) {
            Ok(ran) => ran,
            Err(MappingError::Run { .. }) => return Ok(None),
            Err(refused) => return Err(AssemblyError::Mapping(refused)),
        };
    let held = answer.bundle();
    let known = translator.unregistered().len();
    let listed = held.entry.iter().any(|entry| {
        matches!(&entry.resource, Some(Resource::Composition(composition))
            if composition.section.iter().any(|section| !section.entry.is_empty()))
    });
    if !listed {
        return Ok(None);
    }
    let mut entry = Vec::with_capacity(held.entry.len());
    for resource in held.entry.iter().filter_map(|held| held.resource.clone()) {
        let resource = match resource {
            Resource::Composition(_) | Resource::Provenance(_) | Resource::OperationOutcome(_) => {
                resource
            }
            other => translator
                .translate(&other, preferred)
                .await
                .map_err(AssemblyError::Translation)?,
        };
        entry.push(BundleEntry {
            resource: Some(resource),
            ..BundleEntry::default()
        });
    }
    let (mut lines, unread) = narrated(&warnings);
    let names: BTreeSet<&String> = translator.unregistered().iter().skip(known).collect();
    lines.extend(names.into_iter().map(|name| unaddressed(name)));
    Ok(Some(Ran {
        bundle: Bundle {
            entry,
            ..held.clone()
        },
        lines,
        unread,
    }))
}

impl Filled {
    /// Takes the section `section` that `run` filled, with what `ran` left out.
    fn take(&mut self, section: MappedSection, run: &Run, ran: &Ran) {
        for line in &ran.lines {
            if !self.lines.contains(line) {
                self.lines.push(line.clone());
            }
        }
        self.unread = self
            .unread
            .saturating_add(ran.unread)
            .saturating_add(run.slotted());
        if !section.entries.is_empty() {
            self.sources.push(run.source_line(section.entries.len()));
            self.elsewhere |= !run.is_own();
        }
        self.entries.extend(section.entries.iter().cloned());
        if self.mapped.is_none() {
            self.mapped = Some(section);
        }
    }

    /// The narrative lines beside the entries: where they come from, when a
    /// reader cannot know it from the document, and what was left out.
    fn paragraphs(&mut self) -> Vec<String> {
        let mut lines = std::mem::take(&mut self.sources);
        if !self.elsewhere && lines.len() < 2 {
            lines.clear();
        }
        lines.append(&mut self.lines);
        if self.unread > 0 {
            lines.push(format!(
                "The record holds {} element(s) this summary has no place for.",
                self.unread
            ));
        }
        lines
    }
}

/// What the record says of one section beside the entries it lists.
struct Said<'a> {
    /// The entries it holds and the summary does not list.
    unplaced: Vec<Unplaced>,
    /// The statements that the patient has none.
    exclusions: Vec<&'a Exclusion>,
    /// The lines of the entries it holds and no document can, and of the
    /// documents with a later version that is not finished.
    told: Vec<String>,
}

impl<'a> Said<'a> {
    /// Returns what `record` says of the section `slice`, `unplaced` naming every
    /// entry the summary does not list.
    fn of(record: &'a Gathered, unplaced: &[Unplaced], slice: &str) -> Self {
        Self {
            unplaced: unplaced
                .iter()
                .filter(|held| held.slice == slice)
                .cloned()
                .collect(),
            exclusions: record
                .exclusions
                .iter()
                .filter(|held| held.slice == slice)
                .collect(),
            told: record
                .quoted
                .iter()
                .filter(|held| held.slice == slice)
                .map(Quoted::line)
                .chain(record.rewritten_line(slice))
                .collect(),
        }
    }
}

/// Why a section lists no entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Empty {
    /// The record holds nothing for it.
    NotRecorded,
    /// The record holds entries the summary does not list.
    NotListed,
    /// The record states that the patient has none.
    StatedNone,
    /// No content this server reads feeds it.
    NotSupplied,
}

/// The section `slot` takes from what the runs `filled` it with and what the
/// record says beside them, `None` for a slot the form does not require and
/// the record says nothing of.
fn written(
    form: &Form,
    slot: &'static Slot,
    (filled, said): (Option<Filled>, &Said<'_>),
    fed: &[&str],
) -> Option<Section> {
    let required = form.rules.iter().any(|rule| match rule {
        SectionRule::Required { slices } => slices.contains(&slot.slice),
        _ => false,
    });
    let mut named = said.told.clone();
    named.extend(eehrxf::record::lines(&said.unplaced));
    let stated: Vec<String> = said.exclusions.iter().map(|held| held.line()).collect();
    if filled.is_none() && !required && named.is_empty() && stated.is_empty() {
        return None;
    }
    if !fed.contains(&slot.slice) {
        let section = Section::new(slot, vec![String::from(NOT_SUPPLIED)]);
        return Some(emptied(form, section, Empty::NotSupplied));
    }
    // A statement about one type, such as a device the patient never had, says nothing of the others.
    let of_all = said.exclusions.iter().any(|held| held.is_of_all());
    let mut filled = filled.unwrap_or_default();
    let beside = filled.paragraphs();
    let (opening, empty) = if !filled.entries.is_empty() {
        (Some(RECORDED), None)
    } else if !named.is_empty() || (!stated.is_empty() && !of_all) {
        (Some(NOTHING_LISTED), Some(Empty::NotListed))
    } else if stated.is_empty() {
        (Some(NOTHING_RECORDED), Some(Empty::NotRecorded))
    } else {
        (None, Some(Empty::StatedNone))
    };
    let paragraphs: Vec<String> = opening.map(String::from).into_iter().collect();
    // What no entry says: a reader that drops a generated narrative keeps these.
    let more: Vec<String> = beside.into_iter().chain(named).chain(stated).collect();
    let Some(empty) = empty else {
        return Some(
            filled
                .entries
                .into_iter()
                .fold(Section::new(slot, paragraphs), Section::with_entry)
                .with_additional(more),
        );
    };
    Some(match filled.mapped {
        Some(mapped) if mapped.empty_reason.is_some() => {
            mapped.into_section(paragraphs).with_additional(more)
        }
        _ => emptied(
            form,
            Section::new(slot, paragraphs).with_additional(more),
            empty,
        ),
    })
}

/// `section` with the reason it lists no entry, in the code system of `form`.
///
/// Only a statement of the record says that the patient has none.
// NOTE: FHIR R4 `list-empty-reason`: `nilknown` is "a positive statement by a clinical user, and not a default position
// asserted by a computer system"; IPS 2.0.1 "Empty Sections and Missing Data" names `unavailable` for a source without one.
// NOTE: HL7 Data Absent Reason has no "nil known": `unknown` and `unsupported` are its codes for a value not known and
// one the source cannot carry, and draft EEHRxF Annex IV asks `as-text` where only text holds the information.
fn emptied(form: &Form, section: Section, empty: Empty) -> Section {
    match (form.reasons, empty) {
        (ReasonSystem::ListEmptyReason, Empty::StatedNone) => {
            section.empty_because(EmptyReason::NilKnown)
        }
        (ReasonSystem::ListEmptyReason, _) => section.empty_because(EmptyReason::Unavailable),
        (ReasonSystem::DataAbsentReason, Empty::StatedNone) => {
            section.absent_because(DataAbsentReason::AsText)
        }
        (ReasonSystem::DataAbsentReason, Empty::NotRecorded) => {
            section.absent_because(DataAbsentReason::Unknown)
        }
        (ReasonSystem::DataAbsentReason, Empty::NotListed | Empty::NotSupplied) => {
            section.absent_because(DataAbsentReason::Unsupported)
        }
    }
}

/// The slices the EPS project feeds, read from the crosswalk rows of its
/// sources.
fn fed_slices() -> Vec<&'static str> {
    let mut slices: Vec<&'static str> = SOURCES
        .iter()
        .filter_map(|source| PATIENT_SUMMARY.row(source.path))
        .filter_map(|row| row.eps.strip_prefix("Composition.section:"))
        .map(|rest| rest.split_once('.').map_or(rest, |(slice, _)| slice))
        .collect();
    slices.sort_unstable();
    slices.dedup();
    slices
}

/// The narrative lines of what one run withheld or could not carry, by
/// element path, never by value, and how many elements it left unread.
fn narrated(warnings: &[fhirconnect::engine::outcome::Warning]) -> (Vec<String>, usize) {
    let mut lines: Vec<String> = warnings
        .iter()
        .filter_map(Withheld::of)
        .map(|withheld| withheld.narrative())
        .collect();
    let unread = warnings
        .iter()
        .filter(|warning| matches!(warning.loss(), Loss::Unread { .. }))
        .count();
    for warning in warnings {
        if Withheld::of(warning).is_none() && !matches!(warning.loss(), Loss::Unread { .. }) {
            lines.push(format!(
                "Not carried into this summary: {}.",
                warning.loss()
            ));
        }
    }
    (lines, unread)
}

/// The narrative line for the code system `name`, whose codes this summary
/// gives with no address, since the terminology server registers none.
fn unaddressed(name: &str) -> String {
    format!("The code system {name} has no known address, so its codes carry the name alone.")
}

/// Whether a coding of `system` needs no translation: a preferred system of
/// the eHealth Network Guidelines on Patient Summary §4, or an
/// archetype-local code system rendered from the operational template.
fn preferred(system: &str) -> bool {
    ehn::PATIENT_SUMMARY.contains(&system) || system.starts_with(ARCHETYPE_LOCAL)
}

/// The `Device` that writes the summary: this server, owned by its operator.
fn device(operator: &str) -> Device {
    Device {
        id: Some(String::from("ferrobridge")),
        device_name: vec![DeviceDeviceName {
            name: crate::build_info::PRODUCT.into(),
            r#type: "manufacturer-name".into(),
            ..DeviceDeviceName::default()
        }],
        version: vec![DeviceVersion {
            value: crate::build_info::VERSION.into(),
            ..DeviceVersion::default()
        }],
        // NOTE: eHN Guidelines on Patient Summary A.1.4.3: the author device carries the nature of the summary.
        r#type: Some(CodeableConcept {
            text: Some("Software that generates the patient summary automatically".into()),
            ..CodeableConcept::default()
        }),
        owner: Some(reference(operator)),
        ..Device::default()
    }
}

/// The literal reference `url`.
fn reference(url: &str) -> Reference {
    Reference {
        reference: Some(url.into()),
        ..Reference::default()
    }
}
