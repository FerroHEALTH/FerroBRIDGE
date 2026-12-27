// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! One section of a document: its slot, its narrative, its entries and the
//! reason it has none.

use fhir_types::r4::annotation::Annotation;
use fhir_types::r4::codeable_concept::CodeableConcept;
use fhir_types::r4::composition::CompositionSection;
use fhir_types::r4::extension::{Extension, ExtensionValue};
use fhir_types::r4::narrative::Narrative;

use super::form::{Code, Slot};
use super::{DATA_ABSENT_REASON, EMPTY_REASON, coding, loinc, reference};

/// The canonical URL of the note extension, which `CompositionEuImaging` slices
/// the extensions of each section by.
const NOTE: &str = "http://hl7.org/fhir/StructureDefinition/note";

/// The invariant of `CompositionEuImaging` that a section with a note meets with
/// neither an entry nor an empty reason (HL7 Europe Imaging Report 1.0.0-ballot).
pub(super) const NOTED_RULE: &str = "eu-imaging-composition-1";

/// Why a section has no entry (FHIR R4 `list-empty-reason`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum EmptyReason {
    /// `nilknown`: a clinician states, after reasonable investigation, that
    /// there are none. The code is "a positive statement by a clinical user,
    /// and not a default position asserted by a computer system in the lack of
    /// other information", so a section nobody recorded anything in takes
    /// [`Self::Unavailable`].
    NilKnown,
    /// `unavailable`: the information to populate the section cannot be
    /// obtained, which the IPS guide 2.0.1 names for a source system that has
    /// none about it.
    Unavailable,
}

impl EmptyReason {
    /// Returns the code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::NilKnown => "nilknown",
            Self::Unavailable => "unavailable",
        }
    }
}

/// Why a section has no entry, a code of HL7 Data Absent Reason.
///
/// The code system
/// (<https://hl7.org/fhir/R4/codesystem-data-absent-reason.html>) is the
/// binding draft `EEHRxF` Annex IV gives every patient summary section's
/// `emptyReason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum DataAbsentReason {
    /// `unknown`: the value is expected to exist but is not known.
    Unknown,
    /// `asked-unknown`: the source was asked but does not know the value.
    AskedUnknown,
    /// `temp-unknown`: there is reason to expect, from the workflow, that the
    /// value may become known.
    TempUnknown,
    /// `not-asked`: the workflow did not lead to the value being known.
    NotAsked,
    /// `asked-declined`: the source was asked but declined to answer.
    AskedDeclined,
    /// `masked`: the information is not available due to security, privacy
    /// or related reasons.
    Masked,
    /// `not-applicable`: there is no proper value for this element.
    NotApplicable,
    /// `unsupported`: the source system was not capable of supporting the
    /// element.
    Unsupported,
    /// `as-text`: the content of the data is represented in the narrative,
    /// the value Annex IV asks of a section whose information is available
    /// only as unstructured text.
    AsText,
    /// `error`: some system or workflow process error means that the
    /// information is not available.
    Error,
    /// `not-a-number`: the numeric value is undefined or unrepresentable.
    NotANumber,
    /// `negative-infinity`: the numeric value is excessively low and
    /// unrepresentable.
    NegativeInfinity,
    /// `positive-infinity`: the numeric value is excessively high and
    /// unrepresentable.
    PositiveInfinity,
    /// `not-performed`: the value is not available because the observation
    /// procedure was not performed.
    NotPerformed,
    /// `not-permitted`: the value is not permitted in this context.
    NotPermitted,
}

impl DataAbsentReason {
    /// Returns the code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::AskedUnknown => "asked-unknown",
            Self::TempUnknown => "temp-unknown",
            Self::NotAsked => "not-asked",
            Self::AskedDeclined => "asked-declined",
            Self::Masked => "masked",
            Self::NotApplicable => "not-applicable",
            Self::Unsupported => "unsupported",
            Self::AsText => "as-text",
            Self::Error => "error",
            Self::NotANumber => "not-a-number",
            Self::NegativeInfinity => "negative-infinity",
            Self::PositiveInfinity => "positive-infinity",
            Self::NotPerformed => "not-performed",
            Self::NotPermitted => "not-permitted",
        }
    }
}

/// The reason a section has no entry, as the document holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Emptied {
    /// The `list-empty-reason` code the caller gave.
    Coded(EmptyReason),
    /// The Data Absent Reason code the caller gave.
    Absent(DataAbsentReason),
    /// The `emptyReason` a mapping run wrote, kept whole.
    Mapped(CodeableConcept),
}

/// One section of the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub(super) slot: &'static Slot,
    pub(super) paragraphs: Vec<String>,
    /// Whether the paragraphs say what no entry does.
    pub(super) additional: bool,
    pub(super) entries: Vec<String>,
    pub(super) authors: Vec<String>,
    pub(super) empty: Option<Emptied>,
    pub(super) extensions: Vec<Extension>,
}

impl Section {
    /// Creates the section of `slot`, its generated narrative the
    /// `paragraphs`, with no entry and no author.
    #[must_use]
    pub fn new(slot: &'static Slot, paragraphs: Vec<String>) -> Self {
        Self {
            slot,
            paragraphs,
            additional: false,
            entries: Vec::new(),
            authors: Vec::new(),
            empty: None,
            extensions: Vec::new(),
        }
    }

    /// Returns the slot.
    #[must_use]
    pub const fn slot(&self) -> &'static Slot {
        self.slot
    }

    /// Returns this section with the entry `full_url`, the `fullUrl` of a
    /// resource the document holds ([`super::Document::add`]).
    #[must_use]
    pub fn with_entry(mut self, full_url: String) -> Self {
        self.entries.push(full_url);
        self
    }

    /// Returns this section with the author `full_url`, the `fullUrl` of a
    /// resource the document holds.
    #[must_use]
    pub fn with_author(mut self, full_url: String) -> Self {
        self.authors.push(full_url);
        self
    }

    /// Returns this section with the extension `extension`, one of the
    /// extensions the form's `Composition` profile slices the section's
    /// `extension` by.
    #[must_use]
    pub fn with_extension(mut self, extension: Extension) -> Self {
        self.extensions.push(extension);
        self
    }

    /// Returns this section with one paragraph of its narrative for each
    /// path of `paths`, naming an element the source composition holds that
    /// the section's entries do not carry, by its openEHR path and never by
    /// its value (`eehrxf::mapping::left_out` reads them from a run).
    ///
    /// A reader of the section's narrative is then told the record holds
    /// more than the document shows. No specification governs where the
    /// declaration goes: our own design.
    #[must_use]
    pub fn with_left_out<I: IntoIterator<Item = String>>(self, paths: I) -> Self {
        self.with_additional(paths.into_iter().map(|path| {
            format!(
                "The source record holds the element {path}, which this document does not carry."
            )
        }))
    }

    /// Returns this section with `paragraphs` after those of its narrative, each
    /// saying what none of its entries does.
    ///
    /// The narrative then has the status `additional`, so no reader takes it as
    /// "entirely generated from the core elements in the content" and drops it
    /// (<https://hl7.org/fhir/R4/valueset-narrative-status.html>).
    #[must_use]
    pub fn with_additional<I: IntoIterator<Item = String>>(mut self, paragraphs: I) -> Self {
        let held = self.paragraphs.len();
        self.paragraphs.extend(paragraphs);
        self.additional |= self.paragraphs.len() > held;
        self
    }

    /// Returns this section with the words `text` as a note of its own, in the
    /// extension its profile has for them, and in the narrative every reader shows.
    #[must_use]
    pub fn with_note(mut self, text: String) -> Self {
        self.extensions.push(Extension {
            url: NOTE.into(),
            value: Some(ExtensionValue::Annotation(Box::new(Annotation {
                text: text.as_str().into(),
                ..Annotation::default()
            }))),
            ..Extension::default()
        });
        self.with_additional([text])
    }

    /// Whether the section holds a note.
    pub(super) fn is_noted(&self) -> bool {
        self.extensions
            .iter()
            .any(|extension| extension.url == NOTE)
    }

    /// Returns this section with `reason` as the reason it has no entry,
    /// which the document writes only while it has none (`cmp-2`). A
    /// [`super::form::SectionRule::Reasoned`] rule of the document's form
    /// requires it of a section with no entry, and the form's
    /// [`super::form::ReasonSystem`] must be `list-empty-reason`.
    #[must_use]
    pub fn empty_because(mut self, reason: EmptyReason) -> Self {
        self.empty = Some(Emptied::Coded(reason));
        self
    }

    /// Returns this section with the Data Absent Reason `reason` as the
    /// reason it has no entry, which the document writes only while it has
    /// none (`cmp-2`), in a form whose [`super::form::ReasonSystem`] is Data
    /// Absent Reason. [`DataAbsentReason::AsText`] is the reason of a section
    /// whose information the source holds only as narrative text.
    #[must_use]
    pub fn absent_because(mut self, reason: DataAbsentReason) -> Self {
        self.empty = Some(Emptied::Absent(reason));
        self
    }

    /// Returns the section of the `Composition` this section is written as.
    pub(super) fn written(&self) -> CompositionSection {
        CompositionSection {
            title: Some(self.slot.title.into()),
            code: Some(CodeableConcept {
                coding: std::iter::once(self.slot.code)
                    .chain(self.slot.ehdsi)
                    .map(loinc)
                    .collect(),
                ..CodeableConcept::default()
            }),
            extension: self.extensions.clone(),
            author: self.authors.iter().map(|url| reference(url)).collect(),
            text: Some(self.narrative()),
            entry: self.entries.iter().map(|url| reference(url)).collect(),
            // NOTE: FHIR R4 Composition cmp-2: an empty reason stands only beside no entry.
            empty_reason: self
                .empty
                .as_ref()
                .filter(|_| self.entries.is_empty())
                .map(|empty| match empty {
                    Emptied::Coded(reason) => CodeableConcept {
                        coding: vec![coding(Code {
                            system: EMPTY_REASON,
                            code: reason.code(),
                        })],
                        ..CodeableConcept::default()
                    },
                    Emptied::Absent(reason) => CodeableConcept {
                        coding: vec![coding(Code {
                            system: DATA_ABSENT_REASON,
                            code: reason.code(),
                        })],
                        ..CodeableConcept::default()
                    },
                    Emptied::Mapped(reason) => reason.clone(),
                }),
            ..CompositionSection::default()
        }
    }

    /// Returns the narrative, `additional` when it says what no entry does: a reader
    /// is told so ([`Self::with_additional`]), or the information stands in it alone
    /// ([`DataAbsentReason::AsText`]).
    fn narrative(&self) -> Narrative {
        let narrative = super::narrative(self.slot.title, &self.paragraphs);
        let as_text = self.entries.is_empty()
            && self.empty == Some(Emptied::Absent(DataAbsentReason::AsText));
        if !self.additional && !as_text {
            return narrative;
        }
        Narrative {
            status: "additional".into(),
            ..narrative
        }
    }
}

/// One section a mapping run wrote, placed in the document's form.
///
/// It holds the slot the section's LOINC code names, the `fullUrl` of each
/// entry it references, as [`super::Document::with_mapped_composition`]
/// added them, and the `emptyReason` the run wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MappedSection {
    /// The slot of the form the section's code names.
    pub slot: &'static Slot,
    /// The `fullUrl` of each entry, in the section's order.
    pub entries: Vec<String>,
    /// The `emptyReason` the run wrote on the section, when it wrote one.
    pub empty_reason: Option<CodeableConcept>,
}

impl MappedSection {
    /// Returns the document section of this mapped section, its generated
    /// narrative the `paragraphs`, holding every entry and the run's
    /// `emptyReason`.
    #[must_use]
    pub fn into_section(self, paragraphs: Vec<String>) -> Section {
        Section {
            entries: self.entries,
            empty: self.empty_reason.map(Emptied::Mapped),
            ..Section::new(self.slot, paragraphs)
        }
    }
}
