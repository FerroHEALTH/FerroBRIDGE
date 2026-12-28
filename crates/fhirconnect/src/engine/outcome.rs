// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a run produced, and the declared set of losses it took.
//!
//! An element the program cannot map refuses the unit (no specification
//! governs this: our own design), so a warning here is never "something went
//! wrong and the run carried on". Each variant of [`Loss`] is a loss the
//! specification itself declares: a mapping the direction skips (a gate, a
//! `unidirectional` marker, a reference that resolves to nothing, or an
//! optional code its concept map does not translate), a
//! `TERM_MAPPING` whose `match` is not `=` and so has no FHIR form, a
//! `TERM_MAPPING` of a value written into an element with no coding, the
//! `defining_code` of a coded text written into a `string`, a
//! composition field the engine defaulted, the occurrences a `0..n` into a
//! `0..1` dropped, a one-way row a data-type cell took, a reference whose
//! resolution belongs to the facade, and a display the terminology server
//! answered with a `warning`. Nothing else is a warning, and the
//! round-trip tests assert the set exactly. Every [`Warning`] pairs its loss
//! with the [`Location`] it happened at.

use core::fmt;

use fhir_types::codec::Value;
use openehr_rm::v1_2::data_types::text::code_phrase::CodePhrase;

use crate::engine::arrival::{Arrival, Reached};
use crate::engine::lens::Fallback;
use crate::engine::lens::term_mapping::Cause;
use crate::engine::lens::term_mapping::Withheld;
use crate::engine::subject::SubjectIdentifier;
use crate::engine::traverse::groups::Standing;

/// A produced document with the losses the run declared.
///
/// A run out of openEHR may create resources beside the one it maps, through
/// a `reference` mapping or a `hierarchy.split`; they travel as
/// [`Outcome::created`], each with the id the identity sink assigned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome<T> {
    value: T,
    warnings: Vec<Warning>,
    created: Vec<Value>,
    consumed: Vec<String>,
    subject: Vec<SubjectIdentifier>,
    reads: Vec<Location>,
    arrived: Vec<Arrival>,
    displaced: Vec<Arrival>,
    reached: Vec<Reached>,
}

impl<T> Outcome<T> {
    /// Wraps a produced value that took no declared loss.
    #[must_use]
    pub const fn clean(value: T) -> Self {
        Self::new(value, Vec::new())
    }

    /// Wraps a produced value with the losses the run declared.
    #[must_use]
    pub const fn new(value: T, warnings: Vec<Warning>) -> Self {
        Self {
            value,
            warnings,
            created: Vec::new(),
            consumed: Vec::new(),
            subject: Vec::new(),
            reads: Vec::new(),
            arrived: Vec::new(),
            displaced: Vec::new(),
            reached: Vec::new(),
        }
    }

    /// Returns this outcome with the resources the run created beside its
    /// value.
    #[must_use]
    pub fn with_created(mut self, created: Vec<Value>) -> Self {
        self.created = created;
        self
    }

    /// Returns this outcome with the references a `slotContext` consumed.
    #[must_use]
    pub fn with_consumed(mut self, consumed: Vec<String>) -> Self {
        self.consumed = consumed;
        self
    }

    /// Returns this outcome with the identifiers a `mappingCode` function
    /// offered as the subject reference of the EHR.
    #[must_use]
    pub fn with_subject(mut self, subject: Vec<SubjectIdentifier>) -> Self {
        self.subject = subject;
        self
    }

    /// Returns this outcome with the input elements the run read.
    #[must_use]
    pub fn with_reads(mut self, reads: Vec<Location>) -> Self {
        self.reads = reads;
        self
    }

    /// Returns every FHIR element a mapping read going into openEHR, with the
    /// openEHR node it wrote, in the order the run read them.
    ///
    /// A data-type cell reads its element whole, so an element below one listed
    /// here travelled with it. An element a mapping does not name is never
    /// listed: FHIRconnect is silent on unnamed input, so this list is how a
    /// caller tells what the run took from what it left (no specification
    /// governs this: our own design). Empty going out of openEHR.
    #[must_use]
    pub fn reads(&self) -> &[Location] {
        &self.reads
    }

    /// Returns this outcome with the elements what the run wrote came from.
    #[must_use]
    pub fn with_arrived(mut self, arrived: Vec<Arrival>) -> Self {
        self.arrived = arrived;
        self
    }

    /// Returns the FHIR elements a value of the composition came from, in the
    /// order the run read them.
    ///
    /// Every one is among [`Outcome::reads`] or was read by a registered
    /// function. One that a mapping read and that left nothing in the
    /// composition is missing here (no specification governs this: our own
    /// design). Empty going out of openEHR.
    #[must_use]
    pub fn arrived(&self) -> &[Arrival] {
        &self.arrived
    }

    /// Returns this outcome with the elements whose value another one took the
    /// place of.
    #[must_use]
    pub fn with_displaced(mut self, displaced: Vec<Arrival>) -> Self {
        self.displaced = displaced;
        self
    }

    /// Returns the FHIR elements a mapping stored and another value then took the
    /// place of, in the order the run read them.
    ///
    /// FHIRconnect maps the last entry of a list that ends in one place
    /// (`recurrence/TransformingList.adoc`) and lets a later mapping overwrite
    /// an earlier one (`recurrence/Overwriting.adoc`). A caller that stores the
    /// composition as a record refuses one that lost a value this way (no
    /// specification governs this: our own design). Empty going out of openEHR.
    #[must_use]
    pub fn displaced(&self) -> &[Arrival] {
        &self.displaced
    }

    /// Returns this outcome with where the referenced resources stand.
    #[must_use]
    pub fn with_reached(mut self, reached: Vec<Reached>) -> Self {
        self.reached = reached;
        self
    }

    /// Returns each resource the run reached through a reference and wrote into
    /// a repeating node that holds nothing else, in the order it entered them.
    ///
    /// One whose node also holds a value of the resource that refers to it, or
    /// that shares its node with another, is left out: its node is not its own.
    /// Empty going out of openEHR.
    #[must_use]
    pub fn reached(&self) -> &[Reached] {
        &self.reached
    }

    /// Returns the identifiers the run offered as the subject reference of
    /// its EHR, in the order it read them ([`crate::engine::subject`]).
    #[must_use]
    pub fn subject(&self) -> &[SubjectIdentifier] {
        &self.subject
    }

    /// Returns the literal references whose resources a `slotContext` pulled
    /// into this run, in the order it entered them.
    ///
    /// "A resource consumed through `slotContext` is marked as resolved. The
    /// engine does not process it again as a root"
    /// (`docs/specs/fhirconnect/modules/ROOT/pages/types-of-mapping-files/sub-contexts.adoc`,
    /// §Rules), so a caller splitting a Bundle leaves these out.
    #[must_use]
    pub fn consumed(&self) -> &[String] {
        &self.consumed
    }

    /// Returns the resources the run created beside its value, in the order
    /// it created them.
    #[must_use]
    pub fn created(&self) -> &[Value] {
        &self.created
    }

    /// Returns the produced value and the created resources, consuming the
    /// outcome.
    #[must_use]
    pub fn into_parts(self) -> (T, Vec<Value>) {
        (self.value, self.created)
    }

    /// Returns the produced value.
    #[must_use]
    pub const fn value(&self) -> &T {
        &self.value
    }

    /// Returns the produced value, consuming the outcome.
    #[must_use]
    pub fn into_value(self) -> T {
        self.value
    }

    /// Returns the losses the run declared, in the order it took them.
    #[must_use]
    pub fn warnings(&self) -> &[Warning] {
        &self.warnings
    }

    /// Records one loss.
    pub fn warn(&mut self, warning: Warning) {
        self.warnings.push(warning);
    }

    /// Returns this outcome with `value` in place of the produced one.
    #[must_use]
    pub fn map<U>(self, transform: impl FnOnce(T) -> U) -> Outcome<U> {
        Outcome {
            value: transform(self.value),
            warnings: self.warnings,
            created: self.created,
            consumed: self.consumed,
            subject: self.subject,
            reads: self.reads,
            arrived: self.arrived,
            displaced: self.displaced,
            reached: self.reached,
        }
    }
}

impl Outcome<Value> {
    /// Returns every resource the run made, the produced one first.
    pub(crate) fn resources_mut(&mut self) -> impl Iterator<Item = &mut Value> {
        core::iter::once(&mut self.value).chain(&mut self.created)
    }
}

/// Where a loss happened, in both trees, with no value in it.
///
/// [`Location::fhir`] is the FHIRPath of the FHIR element the loss concerns:
/// the input element going into openEHR, the output element coming out to
/// FHIR. It is written in the simple subset `OperationOutcome.issue.expression`
/// admits, "element names, repetition indicators and the default child
/// accessor"
/// (<https://hl7.org/fhir/R4/operationoutcome-definitions.html#OperationOutcome.issue.expression>),
/// rooted at the type of the resource the run reads or writes at that point
/// (a resource a `reference` mapping resolved or created included), with an
/// index on every repeating element whose instance the run knows. A choice
/// element carries no type suffix: "choice elements are labeled according to
/// the name without the '\[x\]' suffix" (<https://hl7.org/fhir/R4/fhirpath.html>,
/// §Polymorphism in FHIR). An
/// `extension(url)` step is the `extension` element at the index the url
/// matched in the document, for example `Condition.code.coding[1].code`,
/// `Observation.value` or `Patient.extension[2].value`.
///
/// [`Location::openehr`] is the archetype path of the RM node the loss
/// concerns: the `aqlPath` the Web Template gives the node, with the attribute
/// tail below it appended, for example
/// `/content[openEHR-EHR-OBSERVATION.blood_pressure.v2]/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude`.
/// It carries node ids and the template's own names, never an instance value.
///
/// [`Location::resource`] names the resource the FHIR element lies in as
/// `Type/id` (<https://hl7.org/fhir/R4/references.html>, a relative literal
/// reference), when that resource carries an id, so two resources of one type
/// a run reads are told apart.
///
/// Either side is `None` where the loss has no element there: a composition
/// field the engine defaulted has no FHIR element, and a mapping with no
/// `with.openehr` has no openEHR node. No specification governs the shape:
/// our own design.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Location {
    fhir: Option<String>,
    openehr: Option<String>,
    resource: Option<String>,
    /// The literal reference that leads to a resource with no id.
    reference: Option<String>,
}

impl Location {
    /// Returns this location with `path` as its FHIRPath.
    #[must_use]
    pub fn with_fhir(mut self, path: impl Into<String>) -> Self {
        self.fhir = Some(path.into());
        self
    }

    /// Returns this location with `path` as its openEHR path.
    #[must_use]
    pub fn with_openehr(mut self, path: impl Into<String>) -> Self {
        self.openehr = Some(path.into());
        self
    }

    /// Returns this location with `reference` as the resource its FHIR
    /// element lies in.
    #[must_use]
    pub fn with_resource(mut self, reference: impl Into<String>) -> Self {
        self.resource = Some(reference.into());
        self
    }

    /// Returns this location with `reference`, the literal one the run took to the
    /// resource of its FHIR element, which has no id.
    #[must_use]
    pub(crate) fn with_reference(mut self, reference: String) -> Self {
        self.reference = Some(reference);
        self
    }

    /// Returns the literal reference to the resource the FHIR element lies in, when
    /// that resource carries no id and the reader of the element named it.
    #[must_use]
    pub(crate) fn reference(&self) -> Option<&str> {
        self.reference.as_deref()
    }

    /// Returns the resource the FHIR element lies in, as `Type/id`, when the
    /// resource carries an id.
    #[must_use]
    pub fn resource(&self) -> Option<&str> {
        self.resource.as_deref()
    }

    /// Returns the FHIRPath of the FHIR element, when the loss has one.
    #[must_use]
    pub fn fhir(&self) -> Option<&str> {
        self.fhir.as_deref()
    }

    /// Returns the archetype path of the openEHR node, when the loss has one.
    #[must_use]
    pub fn openehr(&self) -> Option<&str> {
        self.openehr.as_deref()
    }
}

/// One loss a run declared, with where it happened.
///
/// Match on [`Warning::loss`] for what was lost and read
/// [`Warning::location`] for where. The location never carries a value, so a
/// consumer can log it without clinical content: its paths name elements and
/// nodes, and its resource the logical id the resource is addressed by. The
/// [`fmt::Display`] text is the loss's own.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Warning {
    loss: Loss,
    location: Location,
}

impl Warning {
    /// Pairs a loss with where it happened.
    #[must_use]
    pub const fn new(loss: Loss, location: Location) -> Self {
        Self { loss, location }
    }

    /// Records the one-way row a data-type cell took at `location`.
    #[must_use]
    pub fn fallback(taken: &Fallback, location: Location) -> Self {
        Self::new(
            Loss::OneWayFallback {
                cell: String::from(taken.cell()),
                field: String::from(taken.field()),
            },
            location,
        )
    }

    /// Records the term mapping a data-type cell of `mapping` left out of the
    /// FHIR element, at `location`.
    #[must_use]
    pub fn withheld(mapping: &str, taken: &Withheld, location: Location) -> Self {
        let terminology = String::from(taken.terminology());
        let code = String::from(taken.code());
        let reason = match taken.cause() {
            Cause::Match => SkipReason::TermMappingMatch {
                match_code: taken.match_code(),
                terminology,
                code,
            },
            Cause::Uncarried => SkipReason::TermMappingUncarried { terminology, code },
        };
        Self::new(
            Loss::Skipped {
                mapping: String::from(mapping),
                reason,
            },
            location,
        )
    }

    /// Records the `defining_code` a data-type cell of `mapping` left out of
    /// the FHIR `string` it wrote, at `location`.
    #[must_use]
    pub fn uncarried_code(mapping: &str, code: &CodePhrase, location: Location) -> Self {
        Self::new(
            Loss::Skipped {
                mapping: String::from(mapping),
                reason: SkipReason::DefiningCodeUncarried {
                    terminology: code.terminology_id.value.clone(),
                    code: code.code_string.clone(),
                },
            },
            location,
        )
    }

    /// Returns what was lost.
    #[must_use]
    pub const fn loss(&self) -> &Loss {
        &self.loss
    }

    /// Returns where the loss happened.
    #[must_use]
    pub const fn location(&self) -> &Location {
        &self.location
    }

    /// Returns the loss and its location, consuming the warning.
    #[must_use]
    pub fn into_parts(self) -> (Loss, Location) {
        (self.loss, self.location)
    }
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.loss, f)
    }
}

/// What one declared loss was.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Loss {
    /// A mapping the direction does not run.
    Skipped {
        /// The dotted name of the mapping inside its model mapping.
        mapping: String,
        /// Why the mapping did not run.
        reason: SkipReason,
    },
    /// A composition field the engine filled because no mapping did.
    ///
    /// The defaults are the ones `engine/defaults-for-fields.adoc` names, and
    /// they apply going into openEHR only. The `INSTRUCTION.narrative` the
    /// composition builder fills when no mapping writes it is declared the
    /// same way, once per instruction (no specification governs this: our own
    /// design).
    Defaulted {
        /// The openEHR path of the field.
        field: String,
    },
    /// The occurrences a `0..n` input lost writing into a `0..1` output.
    ///
    /// "If we transform from a `0..n` to a `0..1` field, only the last entry
    /// of `0..n` is mapped" (`recurrence/TransformingList.adoc`).
    LastOfMany {
        /// The output path that took the last occurrence.
        path: String,
        /// How many occurrences the write dropped.
        dropped: usize,
    },
    /// A data-type row the specification writes for one direction only.
    OneWayFallback {
        /// The cell that took the row.
        cell: String,
        /// The attribute the row filled.
        field: String,
    },
    /// The further occurrences of the start archetype a run over its first
    /// occurrence left unmapped.
    ///
    /// No specification governs a context's start archetype held more than
    /// once by one composition: our own design maps each occurrence on its own
    /// through [`crate::engine::traverse::to_fhir_each`], and a run that maps
    /// one names how many it left.
    UnmappedOccurrences {
        /// The archetype the context starts at.
        archetype: String,
        /// How many occurrences after the first the run did not map.
        count: usize,
    },
    /// The occurrences of the start archetype at which the context's
    /// `openehrCondition` does not hold, so a run over every occurrence
    /// mapped no resource for them.
    ///
    /// No specification governs a start archetype held more than once: our
    /// own design, after [`crate::engine::traverse::to_fhir_each`].
    InapplicableOccurrences {
        /// The archetype the context starts at.
        archetype: String,
        /// How many occurrences the condition did not admit.
        count: usize,
    },
    /// Entries about somebody else than the person of the record, such as a
    /// mother or an unborn child, which no resource of the patient carries.
    ///
    /// `ENTRY.subject` says whom an entry is about (openEHR RM 1.1.0 EHR IM).
    AnotherSubject {
        /// The archetype of the entries.
        archetype: String,
        /// How many entries were left out.
        count: usize,
    },
    /// An element a mapping wrote out of openEHR with only the FHIR R4
    /// data-absent-reason extension, because the content holds no value for
    /// it ([`crate::engine::absent`]).
    Absent {
        /// The extension's `valueCode`.
        reason: String,
    },
    /// An element of the composition, at the occurrence the run mapped, that
    /// no mapping of the program read going out to FHIR.
    ///
    /// A composition may hold elements a context's mappings do not name, and
    /// the resource the run answers then carries nothing of them; the run
    /// names each so a reader of the resource is told the source holds more
    /// (no specification governs the declaration: our own design).
    Unread {
        /// The node identifier of the element in its archetype (`at0009`).
        node: String,
    },
    /// What a laboratory result, or a report with one, does not say of the results it
    /// belongs with ([`crate::engine::traverse::groups`]).
    Beside {
        /// How the result stands to them.
        standing: Standing,
    },
    /// An element of the resource that the composition does not hold, going
    /// into openEHR ([`crate::engine::kept`]).
    NotStored,
    /// The status of a result that was changed after it was final, which the composition has
    /// no place for, so the result reads as a final one ([`crate::engine::kept::corrected`]).
    Corrected,
    /// What the resources of the request say of a party beside the name and the
    /// one identifier the record holds of it, going into openEHR.
    PartyParts {
        /// The elements, each by its resource type and its path.
        parts: Vec<String>,
    },
    /// An allergen that the resource states in words alone, stored in those words.
    ///
    /// R4 lets `AllergyIntolerance.code` be "either a positive or a negated/excluded
    /// statement", and words do not say which it is to a program that counts allergies.
    InWords,
    /// An author of a document who is not its composer: the composition holds one, and
    /// this one as a participation of its context.
    FurtherAuthor,
    /// What a note of an update quotes of the record, and a new value of the element the
    /// loss is located at takes the place of ([`crate::engine::library::quoted`]).
    Replaced {
        /// What the note calls the value.
        about: String,
    },
    /// What the record held beside a status that the update leaves out, the element the loss
    /// is located at.
    LeftOut {
        /// What went out of the record: the name a note calls the value by, or the element.
        about: String,
    },
    /// What the record held and no read shows, which an update took the place of or took out
    /// with what it belonged to.
    Unseen {
        /// The name of the element.
        about: String,
    },
    /// What the record holds and no read shows, and what stays in it beside something an
    /// update changed.
    StillHeld {
        /// The names of the elements.
        about: String,
    },
    /// The day an illness ended, which the record holds beside words, stays beside a new status
    /// that ends it, the element the loss is located at. The words can say that it came back.
    DayKept,
    /// A line of a note that has the form of a quote of the record, with other words than
    /// the value the record holds ([`crate::engine::library::quoted`]).
    QuoteChanged {
        /// What the note calls the value.
        about: String,
    },
    /// A display the terminology server answered with a `warning` going into
    /// openEHR.
    ///
    /// The terminology ecosystem IG has `CodeSystem/$lookup` answer an ICD-11
    /// or ICF display in English, with a `warning`, when WHO publishes none in
    /// the requested language (`icd-11.html`, Display Terms), so the value the
    /// run wrote is the server's fallback.
    DisplayWarned {
        /// The dotted name of the mapping inside its model mapping.
        mapping: String,
        /// The terminology the code is from.
        system: String,
        /// The code whose display the server answered.
        code: String,
        /// Every `warning` the server returned, in its order.
        warnings: Vec<String>,
    },
}

impl Loss {
    /// Returns the name of what an update took out of the record and no read showed, `None` for
    /// any other loss.
    #[must_use]
    pub fn taken_out(&self) -> Option<&str> {
        match *self {
            Self::Unseen { ref about } => Some(about),
            _ => None,
        }
    }
}

impl fmt::Display for Loss {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Skipped {
                ref mapping,
                ref reason,
            } => write!(f, "the mapping {mapping} did not run: {reason}"),
            Self::Defaulted { ref field } => write!(f, "the engine filled {field}"),
            Self::LastOfMany { ref path, dropped } => write!(
                f,
                "{path} holds one value, so the write dropped {dropped} earlier occurrences"
            ),
            Self::OneWayFallback {
                ref cell,
                ref field,
            } => write!(f, "{cell} filled {field} by a rule that runs one way"),
            Self::UnmappedOccurrences {
                ref archetype,
                count,
            } => write!(
                f,
                "the composition holds {archetype} {count} more times, which this run over its first occurrence did not map"
            ),
            Self::InapplicableOccurrences {
                ref archetype,
                count,
            } => write!(
                f,
                "the context's condition does not hold at {count} occurrences of {archetype}, so no resource maps them"
            ),
            Self::AnotherSubject {
                ref archetype,
                count,
            } => write!(
                f,
                "{count} entries of {archetype} are about somebody else than the patient, so no resource carries them"
            ),
            Self::Absent { ref reason } => write!(
                f,
                "the element is written absent, data-absent-reason `{reason}`"
            ),
            Self::Unread { ref node } => write!(
                f,
                "the composition holds the element {node}, which no mapping carries into the resource"
            ),
            Self::Beside { standing } => write!(
                f,
                "the record holds more than this resource says: {}",
                standing.beside_words()
            ),
            Self::NotStored => {
                f.write_str("the record does not hold this element, and it is stored without it")
            }
            Self::Corrected => f.write_str(
                "this result was changed after it was final, and the record has no place for that status: it is stored and reads as a final one. Replace the earlier result with it, since an earlier one that stays beside it still reads as right",
            ),
            Self::PartyParts { ref parts } => write!(
                f,
                "the record holds the name and one identifier of this party, and does not hold {}",
                parts.join(", ")
            ),
            Self::InWords => f.write_str(
                "the allergen is stored in words alone: a program that counts allergies cannot tell an allergy from the statement that there is none, and a check of a prescription against allergies does not recognise it, so send its code",
            ),
            Self::FurtherAuthor => f.write_str(
                "the composition has one composer, the author who attests the document or else the first person among the authors, and holds this author as a participation with the function `author`",
            ),
            Self::Replaced { ref about } => write!(
                f,
                "a note quotes the {about} of the record in words, and this new value takes its place: the words are no longer in the record"
            ),
            Self::LeftOut { ref about } => write!(
                f,
                "the update leaves this status out, so the {about} is no longer in the record: send the status to keep it"
            ),
            Self::Unseen { ref about } => write!(
                f,
                "the record held {about}, which a read does not show, with what this update replaces or takes out: it is no longer in the record, and the version before still holds it. Record it again if it is still true"
            ),
            Self::StillHeld { ref about } => write!(
                f,
                "the record still holds {about}, which a read does not show, beside what this update changes: check in the application that wrote this that it is still true"
            ),
            Self::DayKept => f.write_str(
                "the date of resolution that the record holds stays: when this illness ended on another day, send that day in abatementDateTime",
            ),
            Self::QuoteChanged { ref about } => write!(
                f,
                "a line of a note changes what it quotes of the record: the line is stored as a comment, and the {about} stays in the record as it was"
            ),
            Self::DisplayWarned {
                ref mapping,
                ref system,
                ref code,
                ref warnings,
            } => write!(
                f,
                "the mapping {mapping} took the display of {code} in {system} from an answer the terminology server sent with a warning: {}",
                warnings.join("; ")
            ),
        }
    }
}

/// Why a mapping did not run.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SkipReason {
    /// The mapping's `unidirectional` names the other direction.
    Unidirectional,
    /// A preprocessor gate of the slotted file did not admit the input.
    PreprocessorGate {
        /// The `metadata.name` of the slotted file whose gate closed.
        model: String,
    },
    /// The resource a reference points at could not be resolved.
    ///
    /// "If not possible, the engine proceeds with the mapping"
    /// (`engine/references.adoc`), so the mappings of the referenced
    /// resource do not run for it.
    UnresolvedReference {
        /// The reference as the document wrote it.
        reference: String,
    },
    /// The `Reference` carries no literal reference, so it names no resource
    /// to resolve or link.
    ///
    /// A `display` is "a very short description of the target resource" and
    /// an `identifier` a logical reference (R4 references.html §2.3.0.3 and
    /// §2.3.0.4), so neither alone names a resource the mapping can fetch,
    /// and a `Reference` holding only those is skipped the same way.
    EmptyReference,
    /// A condition of the mapping says that the resource a reference points at is
    /// none the record has a place for, so none of its mappings ran for it.
    ///
    /// An allergy coded "No known allergy" states that there is none, and an
    /// archetype of a risk that is there cannot hold it. No specification has the
    /// run say so: our own design, since the rest of the document is stored
    /// without it.
    NoPlace,
    /// A `link` names a resource that no context mapping maps, so no linked
    /// composition is committed and no `LINK` is written.
    ///
    /// "If a context mapping for this `meta.url` is found, it is executed and
    /// saved as a separate composition"
    /// (`types-of-mappings/concept-type/concept-mappings.adoc`, §Linked
    /// mappings), and a resource whose `meta.profile` no context names has
    /// none.
    UnmappedLink {
        /// The reference as the document wrote it.
        reference: String,
    },
    /// The resource a `reference` mapping would create going out of openEHR
    /// stands in the linked composition at `target`, so the reference names
    /// that composition and the run creates no copy of the resource.
    ///
    /// A `link` whose FHIR side is the resource it sits in names the
    /// composition the resource was "saved as"
    /// (`types-of-mappings/concept-type/concept-mappings.adoc`, §Linked
    /// mappings), and a reference holds one target.
    LinkedResource {
        /// The `ehr:` URI of the linked composition.
        target: String,
    },
    /// The concept map the mapping names translates the input code to no
    /// equivalent concept, so the optional output element is not written.
    Untranslated {
        /// The `ConceptMap.url` the mapping names.
        conceptmap: String,
    },
    /// A `TERM_MAPPING` of the value has a `match` FHIR cannot carry.
    ///
    /// `match` is "hard coded to `=`, other operators not mappable to FHIR"
    /// (`types-of-mappings/data-type/TERM_MAPPING.adoc`), so the mapping
    /// wrote no `Coding` for this term; the rest of the value converted.
    TermMappingMatch {
        /// The `match` operator of the mapping: `>`, `<` or `?`.
        match_code: char,
        /// The `terminology_id` value of the mapping's target.
        terminology: String,
        /// The `code_string` of the mapping's target.
        code: String,
    },
    /// A `TERM_MAPPING` of the value has no place in the FHIR element.
    ///
    /// The `DV_TEXT` against `string` and the `DV_CODED_TEXT` against
    /// `Coding` tables give `mappings` no FHIR row
    /// (`types-of-mappings/data-type/DV_TEXT.adoc` §String and
    /// `DV_CODED_TEXT.adoc` §Coding), so the mapping wrote no `Coding` for
    /// this term; the rest of the value converted.
    TermMappingUncarried {
        /// The `terminology_id` value of the mapping's target.
        terminology: String,
        /// The `code_string` of the mapping's target.
        code: String,
    },
    /// The `defining_code` of a `DV_CODED_TEXT` has no place in the FHIR
    /// `string` the mapping wrote.
    ///
    /// The chapter writes no `string` row for `DV_CODED_TEXT`
    /// (`types-of-mappings/data-type/DV_CODED_TEXT.adoc` §STRING calls the
    /// pairing not possible), so the value converts as its supertype
    /// `DV_TEXT`, whose table has no `defining_code` row: the rubric was
    /// written and the code was not.
    DefiningCodeUncarried {
        /// The `terminology_id` value of the defining code.
        terminology: String,
        /// The `code_string` of the defining code.
        code: String,
    },
    /// The mapping writes the subject reference of the EHR, which the
    /// `EHR_STATUS` holds and a run over a composition never reads (openEHR
    /// RM EHR IM Release 1.1.0, the `EHR_STATUS` class).
    EhrStatusSubject,
    /// The `math_function` of an `INTERVAL_EVENT` has no place in the FHIR
    /// `Period` the mapping wrote.
    ///
    /// A `Period` carries the interval alone, and an interval event whose
    /// function is not `640|actual|` records a function of its data over the
    /// interval (openEHR RM data structures, `INTERVAL_EVENT.math_function`),
    /// so the period was written and the function was not.
    EventFunctionUncarried {
        /// The openEHR `event math function` code the event holds.
        code: String,
    },
    /// The `null_reason` of an `ELEMENT` names no `data-absent-reason` code.
    ///
    /// `types-of-mappings/data-type/NULL_FLAVOUR.adoc` reads `null_reason`
    /// back only "if exists and matches fhir code", and the extension carries
    /// a `code` alone, so the reason's text was not written; the code was.
    NullReasonUncarried,
}

impl fmt::Display for SkipReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Unidirectional => {
                f.write_str("its unidirectional marker names the other direction")
            }
            Self::PreprocessorGate { ref model } => {
                write!(
                    f,
                    "the preprocessor gate of {model} did not admit the input"
                )
            }
            Self::UnresolvedReference { ref reference } => {
                write!(f, "the reference {reference} resolves to no resource")
            }
            Self::EmptyReference => f.write_str("the Reference names no resource"),
            Self::NoPlace => f.write_str(
                "the record has no place for what that resource states, such as that there is none, so it is left out and the rest is kept",
            ),
            Self::UnmappedLink { ref reference } => {
                write!(f, "no context mapping maps the resource {reference} links")
            }
            Self::LinkedResource { ref target } => write!(
                f,
                "the resource stands in the linked composition {target}, so no copy is created"
            ),
            Self::Untranslated { ref conceptmap } => {
                write!(
                    f,
                    "{conceptmap} translates its code to no equivalent concept"
                )
            }
            Self::TermMappingMatch {
                match_code,
                ref terminology,
                ref code,
            } => write!(
                f,
                "its TERM_MAPPING `{match_code}` to {code} of {terminology} is no equivalence, \
                 and only `=` maps to a Coding"
            ),
            Self::TermMappingUncarried {
                ref terminology,
                ref code,
            } => write!(
                f,
                "its TERM_MAPPING to {code} of {terminology} has no place in an element \
                 that carries no coding"
            ),
            Self::DefiningCodeUncarried {
                ref terminology,
                ref code,
            } => write!(
                f,
                "its defining_code {code} of {terminology} has no place in a string, \
                 which carries the rubric only"
            ),
            Self::EhrStatusSubject => f.write_str(
                "it writes the subject of the EHR, which the EHR_STATUS holds and no composition does",
            ),
            Self::EventFunctionUncarried { ref code } => write!(
                f,
                "the math_function {code} of its interval event has no place in a Period"
            ),
            Self::NullReasonUncarried => f.write_str(
                "its null_reason names no data-absent-reason code, and the extension has no \
                 place for text",
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Location;
    use super::Loss;
    use super::Outcome;
    use super::SkipReason;
    use super::Warning;
    use crate::engine::lens::Fallback;

    #[test]
    fn a_clean_outcome_declares_no_loss() {
        let outcome = Outcome::clean(7);
        assert_eq!(*outcome.value(), 7);
        assert!(
            outcome.warnings().is_empty(),
            "a clean run declares no loss"
        );
    }

    #[test]
    fn the_losses_keep_the_order_the_run_took_them() {
        let mut outcome = Outcome::clean(String::from("document"));
        outcome.warn(Warning::new(
            Loss::Skipped {
                mapping: String::from("bodySite"),
                reason: SkipReason::Unidirectional,
            },
            Location::default(),
        ));
        outcome.warn(Warning::fallback(
            &Fallback::new("DV_CODED_TEXT against CodeableConcept", "DV_TEXT.value"),
            Location::default(),
        ));
        assert_eq!(outcome.warnings().len(), 2);
        assert_eq!(
            outcome.warnings().first().map(ToString::to_string),
            Some(String::from(
                "the mapping bodySite did not run: its unidirectional marker names the other direction"
            ))
        );
    }

    #[test]
    fn a_dropped_occurrence_names_its_path_and_its_count() {
        let warning = Warning::new(
            Loss::LastOfMany {
                path: String::from("$archetype/data[at0001]/items[at0002]"),
                dropped: 2,
            },
            Location::default(),
        );
        assert!(
            warning
                .to_string()
                .contains("dropped 2 earlier occurrences"),
            "the warning states how much was lost: {warning}"
        );
    }

    #[test]
    fn a_location_carries_each_side_it_was_given() {
        let location = Location::default()
            .with_fhir("Condition.code.coding[0]")
            .with_openehr("/content[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]");
        assert_eq!(location.fhir(), Some("Condition.code.coding[0]"));
        assert_eq!(
            location.openehr(),
            Some("/content[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]")
        );
        assert_eq!(Location::default().fhir(), None);
        assert_eq!(Location::default().openehr(), None);
    }
}
