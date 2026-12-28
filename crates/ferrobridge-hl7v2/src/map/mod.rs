// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The interpreter of the HL7 v2-to-FHIR `ConceptMaps`.
//!
//! The maps are the `hl7.fhir.uv.v2mappings` package's, generated at build
//! time with FerroBRIDGE's corrections beside them ([`maps`]). A parsed
//! message runs through them in the guide's order: the message map of its
//! structure names, per segment, the resource it maps to; the segment map for
//! that segment and resource maps each field; a data type map maps the
//! components of a complex field; and a table map, named by `mappedVia`, is
//! answered by `ConceptMap/$translate` on a terminology server loaded with the
//! guide's table maps and FerroBRIDGE's value package, through the
//! `ferrobridge-term` client. [`single`] maps one segment to one
//! resource, and [`inverse`] one resource back to one segment.
//!
//! The FHIR side is written through `fhirconnect::tree::write` over the
//! `fhir-types` R4 element table, so every element, cardinality and choice
//! comes from the generated table. Rows at the same `[n]` fill one instance
//! and rows at different ones fill different instances, allocated in the
//! order a value first reaches them (`mapping_guidelines.md` §\[n\] Notation:
//! the labels are identities, never positions). A `(Type)` reference creates
//! a resource of that type with a `urn:uuid` full url and writes the
//! reference to it.
//!
//! The output is an R4 `message` Bundle: the `MessageHeader` first, then every
//! other resource in the order the run created it
//! (<https://hl7.org/fhir/R4/bundle.html>, `Bundle.type` `message`). Every
//! segment, field and component no row maps, and every condition, target or
//! assignment the interpreter cannot evaluate, is an [`Outcome`] on the
//! result. A value outside its primitive's lexical form is never written, an
//! element or resource lacking a required element is left out, and a
//! resource that still does not decode as R4 is left out too, each counted,
//! so the Bundle decodes. A message whose `MessageHeader` is left out is
//! refused, since a `message` Bundle opens with one (`bdl-12`).

pub mod amount;
pub mod carried;
pub mod condition;
mod constraint;
pub mod convert;
pub mod encapsulated;
mod generated;
pub mod inverse;
pub mod maps;
pub mod notation;
mod run;
pub mod single;
pub mod terminology;
pub mod zone;

use std::collections::{BTreeMap, BTreeSet};

use fhir_types::codec::{DecodeError, DecodeErrorKind, Value};
use fhirconnect::tree::error::{ParseError, ResolveError, WriteError};

use crate::map::carried::Carried;
use crate::map::convert::ConvertError;
use crate::map::encapsulated::MediaTypes;
use crate::map::maps::Maps;
use crate::map::notation::NotationError;
use crate::map::terminology::Terminology;
use crate::map::zone::{ClockChange, Reading};
use crate::parse::{Location, Unplaced};

/// The row an outcome is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowRef {
    /// The `ConceptMap` id.
    pub map: &'static str,
    /// The source code as written.
    pub source: &'static str,
    /// The target code as written.
    pub target: &'static str,
}

/// Something the run did not carry, typed and counted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// A segment or field the parse did not place.
    Parse(Unplaced),
    /// A supplement map the run used ([`maps::Origin::Supplement`]),
    /// counted once per message where it first ran, so a mapped value can be
    /// told from one the guide alone writes.
    Supplemented {
        /// Where the map first ran.
        at: Location,
        /// The map's id.
        map: String,
        /// Whether it replaced a map of the guide.
        overrides: bool,
    },
    /// A segment no row of the message map names.
    UnmappedSegment {
        /// Where.
        at: Location,
    },
    /// A valued field no row of the segment maps applied to its segment
    /// names.
    UnmappedField {
        /// Where.
        at: Location,
    },
    /// A valued component no row of the data type map names.
    UnmappedComponent {
        /// Where.
        at: Location,
        /// The data type map.
        map: String,
        /// The component position, from 1.
        component: usize,
    },
    /// A row gated by a `Narrative-Condition`.
    NarrativeCondition {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
    },
    /// A row gated by a condition in a form the interpreter does not
    /// evaluate.
    UnsupportedCondition {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
        /// The condition as written.
        text: String,
    },
    /// A row gated by a condition whose check names no operand, as
    /// `IF NOT VALUED` does.
    DefectiveCondition {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
        /// The condition as written.
        text: String,
    },
    /// A row whose condition names an operand the scope cannot read.
    UnevaluableCondition {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
        /// The operand.
        operand: String,
    },
    /// A row whose target is not in the notation.
    UnsupportedTarget {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
        /// Why.
        error: NotationError,
    },
    /// A row whose target continues after a `(Type)` reference, or whose
    /// source names another segment than the one mapped.
    UnsupportedShape {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
    },
    /// A row whose `assignment` is neither a literal nor a concatenation.
    UnsupportedAssignment {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
        /// The assignment as written.
        text: String,
    },
    /// A row whose `assignment` joins two parts with no `+`, as
    /// `RP.3"/"RP.4` does.
    DefectiveAssignment {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
        /// The assignment as written.
        text: String,
    },
    /// A row whose concatenation names an operand the scope cannot read.
    UnevaluableAssignment {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
        /// The operand.
        operand: String,
    },
    /// No single segment map maps the segment to the resource the message map
    /// names.
    NoSegmentMap {
        /// Where.
        at: Location,
        /// The resource type.
        resource: String,
        /// The qualified candidates, when there are several.
        candidates: Vec<String>,
    },
    /// No single data type map maps the source type to the target type.
    NoDatatypeMap {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
        /// The v2 data type.
        source_type: String,
        /// The FHIR type.
        target_type: String,
    },
    /// A child of a complex target that two of the data type maps a row runs
    /// wrote for one value, which refuses the row: none of the maps' writes
    /// are kept.
    DatatypeConflict {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
        /// The child element, for example `name`.
        element: String,
        /// The ids of the maps that wrote it.
        maps: Vec<String>,
    },
    /// Alternative data type maps for one value, of which no single one is
    /// the most specific, so the row writes none of them.
    DatatypeAmbiguous {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
        /// The ids of the equally specific maps.
        candidates: Vec<String>,
    },
    /// One of the data type maps that each fill one half of a value
    /// ([`maps::Map::half_of`]), chosen for a row by its place among the
    /// rows of its map from the same source into the same element: the
    /// first row takes the half read from the first component.
    DatatypeHalf {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
        /// The id of the map chosen.
        map: String,
        /// The ids of every half, in component order.
        halves: Vec<String>,
    },
    /// A `(Type)` row whose path inside the referenced resource ends at a
    /// `Reference` no data type map fills, written through the data type map
    /// from the row's source into the referenced resource, whose rows write
    /// that element.
    ReferenceRoot {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
        /// The id of the data type map run at the resource.
        map: String,
    },
    /// A primitive a data type map writes at `$value` of a complex element,
    /// written into that element's `value` child, as `ST.1` into an
    /// `Identifier`.
    ValueChild {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
        /// The complex type, for example `Identifier`.
        target_type: String,
    },
    /// A `mappedVia` that names no loaded table map.
    UnresolvedTable {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
        /// The `mappedVia` as written.
        mapped_via: String,
    },
    /// A table map was reached and no translator was given.
    NoTerminology {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
    },
    /// The translator found no equivalent translation.
    Untranslated {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
        /// The table map's canonical url.
        concept_map: String,
    },
    /// A code without a translation that its content means something else
    /// without, such as the status of a report. It is written nowhere, so the
    /// message says more than the Bundle does.
    CodeNeeded {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
    },
    /// A code without a translation for an element R4 requires, whose resource is left
    /// out of the Bundle for lack of it, such as an order without its status.
    ResourceUncoded {
        /// Where the code stands.
        at: Location,
        /// The row.
        row: RowRef,
        /// The resource type.
        resource: String,
        /// The full url of the resource.
        full_url: String,
    },
    /// A value the target's FHIR type cannot hold.
    Unconvertible {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
        /// Why.
        error: ConvertError,
    },
    /// A time that names its hour and no minute, written as the full hour, since a
    /// FHIR time of the day has its minutes.
    HourAlone {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
    },
    /// A target with no single FHIR type to render a value as: a choice
    /// element no alternative names, a resource or a deferred reference
    /// (<https://hl7.org/fhir/R4/formats.html#choice>).
    UntypedTarget {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
        /// The definition path of the target element.
        element: String,
    },
    /// A further repetition of a field whose target does not repeat.
    RepetitionDropped {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
    },
    /// A data type map row whose `[n].` prefix names another instance of an
    /// element that does not repeat, or of the resource the data type fills
    /// when the map names no sibling of that resource.
    UnplacedInstance {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
    },
    /// The level of a `[k].` sibling family every reference to the family
    /// takes: its finest valued sibling, the bed of a PL, else its room,
    /// else its point of care.
    FinestSibling {
        /// Where the row that references the family ran.
        at: Location,
        /// That row.
        row: RowRef,
        /// The `k` of the sibling the references take.
        label: u32,
    },
    /// A reference between siblings that reaches no valued sibling: one back
    /// to its own sibling, a loop, or a climb past the last valued level.
    SiblingUnresolved {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
        /// The `k` the row names.
        label: u32,
    },
    /// A sibling family with no single finest valued sibling, whose
    /// references stay at the resource the `(Type)` row names.
    SiblingAmbiguous {
        /// Where the row that references the family ran.
        at: Location,
        /// That row.
        row: RowRef,
        /// The `k` of every valued sibling no other one is part of.
        labels: Vec<u32>,
    },
    /// A complex value read as a primitive, whose later components hold
    /// values the primitive does not carry.
    ComponentsDropped {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
    },
    /// A target path the element table does not resolve.
    UnknownElement {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
        /// Why.
        error: ElementError,
    },
    /// A value the writer refused.
    Unwritable {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
        /// Why.
        error: WriteError,
    },
    /// A value for an element an earlier row already wrote, which keeps the
    /// earlier value; a choice element holding one alternative counts as
    /// written for every other.
    Superseded {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
    },
    /// A `MessageHeader` endpoint written from the facility field because
    /// neither the application nor the network address field is valued:
    /// MSH-4 for `source`, MSH-6 for `destination`. The value replaces the
    /// data-absent-reason extension the guide's rows write on that endpoint.
    FacilityEndpoint {
        /// Where: the facility field.
        at: Location,
        /// The facility field's row of the segment map.
        row: RowRef,
        /// The element path from the table, for example
        /// `MessageHeader.source.endpoint`.
        element: String,
    },
    /// A field of a legacy structure whose own version's data type differs
    /// from the type the segment map's row names; the version's type chooses
    /// the data type map.
    VersionTyped {
        /// Where: the field.
        at: Location,
        /// The row.
        row: RowRef,
        /// The field, for example `OBR-4`.
        field: String,
        /// The type the row names, for example `CWE`.
        row_type: String,
        /// The type the version's segment definition gives, for example `CE`.
        version_type: String,
        /// The HL7 version of the structure, for example `2.3`.
        version: &'static str,
    },
    /// A field of a legacy structure whose own version's data type code is
    /// version-specific; the base type it stands for chooses the data type
    /// map.
    BaseTyped {
        /// Where: the field.
        at: Location,
        /// The row.
        row: RowRef,
        /// The field, for example `MSH-9`.
        field: String,
        /// The code the version's segment definition gives, for example
        /// `CM_MSG`.
        code: &'static str,
        /// The base type it stands for, for example `MSG`.
        base: &'static str,
        /// The HL7 version of the code, for example `2.3`.
        version: &'static str,
    },
    /// A segment whose group path no row of the message map names, reached
    /// by the one row whose group path differs from it by a single group.
    GroupPath {
        /// Where: the segment.
        at: Location,
        /// The row's source, for example `ORM_O01.ORDER_DETAIL.CHOICE.OBR`.
        row_path: String,
        /// The segment's path in the parsed tree, for example
        /// `ORM_O01.ORDER.ORDER_DETAIL.CHOICE.OBR`.
        tree_path: String,
    },
    /// A group of a row's path paired with a tree group of another name at
    /// the same position, whose segments hold the row's segment and every
    /// segment the guide's rows place in the row's group.
    GroupRenamed {
        /// Where: the segment.
        at: Location,
        /// The row's source, for example `ORM_O01.PATIENT.VISIT.PV1`.
        row_path: String,
        /// The segment's path in the parsed tree, for example
        /// `ORM_O01.PATIENT.PATIENT_VISIT.PV1`.
        tree_path: String,
        /// The group the row names, for example `VISIT`.
        row_group: String,
        /// The group the tree names at its position, for example
        /// `PATIENT_VISIT`.
        tree_group: String,
    },
    /// A value outside the lexical form of the FHIR primitive its element
    /// holds (<https://hl7.org/fhir/R4/datatypes.html#primitive>), which is
    /// never written.
    InvalidValue {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
        /// The element path from the table, for example
        /// `MessageHeader.source.endpoint`.
        element: String,
        /// The FHIR primitive type, for example `url`.
        fhir_type: String,
        /// The decoder's refusal.
        error: DecodeErrorKind,
    },
    /// An element dropped from a resource, or a resource dropped from the
    /// Bundle, because it lacks an element its definition requires
    /// (<https://hl7.org/fhir/R4/elementdefinition.html>,
    /// `ElementDefinition.min`).
    MissingRequired {
        /// The resource type.
        resource: String,
        /// The entry's full url.
        full_url: String,
        /// The instance path of what was dropped, the resource type when the
        /// resource itself was.
        element: String,
        /// The definition path of the required element it lacks.
        required: String,
    },
    /// A resource that does not decode as R4, which is left out of the
    /// Bundle.
    Undecodable {
        /// The resource type.
        resource: String,
        /// The entry's full url.
        full_url: String,
        /// Why.
        error: DecodeError,
    },
    /// A reference to a resource left out of the Bundle, removed from the
    /// resource that kept it, since a Bundle reference resolves against the
    /// entries' `fullUrl` (<https://hl7.org/fhir/R4/bundle.html#references>)
    /// and would point at nothing. The referring resource stays, unless the
    /// removal leaves it without a required element ([`Outcome::MissingRequired`]).
    DanglingReference {
        /// The referring resource's type.
        resource: String,
        /// The referring resource's full url.
        full_url: String,
        /// The instance path of the `Reference` element, for example
        /// `DiagnosticReport.result[1]`.
        element: String,
        /// The type of the resource left out.
        target_resource: String,
        /// The full url of the resource left out.
        target: String,
    },
    /// A valued repetition of an OBX-5 whose value no resource of the Bundle
    /// holds, or a text of any field that is in the Bundle without all its
    /// words, whatever took them out.
    ValueLost {
        /// Where.
        at: Location,
    },
    /// A range (OBX-7) of a numeric result that is written in none of the forms
    /// of HL7 v2.5.1 §7.4.2.7, so it stands as a text and bounds nothing.
    TextRange {
        /// The full url of the result.
        full_url: String,
    },
    /// A dose whose sender wrote the number for an amount that is not known, so
    /// the vaccination has no dose.
    AmountNotKnown {
        /// The full url of the vaccination.
        full_url: String,
    },
    /// A Bundle entry member the writer refused, which leaves the entry
    /// without it.
    EntryUnwritable {
        /// The resource type.
        resource: String,
        /// The entry's full url.
        full_url: String,
        /// The Bundle path written, `$resource.entry.fullUrl` or
        /// `$resource.entry.resource`.
        path: &'static str,
        /// Why.
        error: WriteError,
    },
    /// A row gated by the identifier registry whose assigning authority no
    /// identifier `NamingSystem` on the terminology server registers, so
    /// the system stays unwritten.
    Unregistered {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
        /// The assigning authority searched.
        authority: String,
    },
    /// A row gated by the identifier registry whose assigning authority more
    /// than one identifier `NamingSystem` registers, so the system stays
    /// unwritten.
    RegistryAmbiguous {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
        /// The assigning authority searched.
        authority: String,
        /// The `uri` of each registration.
        systems: Vec<String>,
    },
    /// A code system the message names by a short name or an OID, which none or
    /// more than one code system `NamingSystem` on the terminology server
    /// registers, so the system is written as it was sent.
    CodeSystemUnresolved {
        /// Where.
        at: Location,
        /// The row.
        row: RowRef,
        /// The name the message gives the code system.
        system: String,
        /// The `uri` of each registration, none when there is none.
        systems: Vec<String>,
    },
}

impl Outcome {
    /// Returns where the outcome was met: the place in the message, or the
    /// element of the resource a resource lost. It carries no value of the
    /// message.
    #[must_use]
    pub fn place(&self) -> String {
        match self {
            Self::Parse(unplaced) => unplaced
                .location()
                .map_or_else(|| String::from("MSH[1]"), ToString::to_string),
            Self::BaseTyped { at, .. }
            | Self::CodeNeeded { at, .. }
            | Self::CodeSystemUnresolved { at, .. }
            | Self::ComponentsDropped { at, .. }
            | Self::DatatypeAmbiguous { at, .. }
            | Self::DatatypeConflict { at, .. }
            | Self::DatatypeHalf { at, .. }
            | Self::DefectiveAssignment { at, .. }
            | Self::DefectiveCondition { at, .. }
            | Self::FacilityEndpoint { at, .. }
            | Self::FinestSibling { at, .. }
            | Self::GroupPath { at, .. }
            | Self::GroupRenamed { at, .. }
            | Self::HourAlone { at, .. }
            | Self::InvalidValue { at, .. }
            | Self::NarrativeCondition { at, .. }
            | Self::NoDatatypeMap { at, .. }
            | Self::NoSegmentMap { at, .. }
            | Self::NoTerminology { at, .. }
            | Self::ReferenceRoot { at, .. }
            | Self::RegistryAmbiguous { at, .. }
            | Self::RepetitionDropped { at, .. }
            | Self::SiblingAmbiguous { at, .. }
            | Self::SiblingUnresolved { at, .. }
            | Self::Superseded { at, .. }
            | Self::Supplemented { at, .. }
            | Self::Unconvertible { at, .. }
            | Self::UnevaluableAssignment { at, .. }
            | Self::UnevaluableCondition { at, .. }
            | Self::UnknownElement { at, .. }
            | Self::UnmappedComponent { at, .. }
            | Self::UnmappedField { at, .. }
            | Self::UnmappedSegment { at, .. }
            | Self::UnplacedInstance { at, .. }
            | Self::Unregistered { at, .. }
            | Self::UnresolvedTable { at, .. }
            | Self::UnsupportedAssignment { at, .. }
            | Self::UnsupportedCondition { at, .. }
            | Self::UnsupportedShape { at, .. }
            | Self::UnsupportedTarget { at, .. }
            | Self::ResourceUncoded { at, .. }
            | Self::Untranslated { at, .. }
            | Self::UntypedTarget { at, .. }
            | Self::Unwritable { at, .. }
            | Self::ValueChild { at, .. }
            | Self::ValueLost { at, .. }
            | Self::VersionTyped { at, .. } => at.to_string(),
            Self::MissingRequired { element, .. } | Self::DanglingReference { element, .. } => {
                element.clone()
            }
            Self::TextRange { full_url } | Self::AmountNotKnown { full_url } => full_url.clone(),
            Self::Undecodable { resource, .. } | Self::EntryUnwritable { resource, .. } => {
                resource.clone()
            }
        }
    }

    /// Returns whether something of the message did not reach the Bundle,
    /// `false` for an outcome that only tells how the run carried it.
    ///
    /// A code without a translation is kept as sent, so what is lost with one
    /// has an outcome of its own ([`Self::CodeNeeded`], [`Self::MissingRequired`]).
    #[must_use]
    pub const fn is_loss(&self) -> bool {
        !matches!(
            self,
            Self::Parse(
                Unplaced::EarlierVersion { .. }
                    | Unplaced::VersionSelected { .. }
                    | Unplaced::MissingRequiredField { .. }
                    | Unplaced::OtherStructure { .. }
                    | Unplaced::WithdrawnStructure { .. }
                    | Unplaced::UnreadPrecision { .. }
            ) | Self::Supplemented { .. }
                | Self::DatatypeHalf { .. }
                | Self::ReferenceRoot { .. }
                | Self::ValueChild { .. }
                | Self::FinestSibling { .. }
                | Self::FacilityEndpoint { .. }
                | Self::VersionTyped { .. }
                | Self::BaseTyped { .. }
                | Self::GroupPath { .. }
                | Self::GroupRenamed { .. }
                | Self::HourAlone { .. }
                | Self::Untranslated { .. }
                | Self::CodeSystemUnresolved { .. }
                | Self::TextRange { .. }
        )
    }

    /// Returns a short name of the outcome's kind, for a count.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Parse(unplaced) => unplaced.kind(),
            Self::Supplemented { .. } => "supplemented",
            Self::UnmappedSegment { .. } => "unmapped-segment",
            Self::UnmappedField { .. } => "unmapped-field",
            Self::UnmappedComponent { .. } => "unmapped-component",
            Self::NarrativeCondition { .. } => "narrative-condition",
            Self::UnsupportedCondition { .. } => "unsupported-condition",
            Self::DefectiveCondition { .. } => "defective-condition",
            Self::UnevaluableCondition { .. } => "unevaluable-condition",
            Self::UnsupportedTarget { .. } => "unsupported-target",
            Self::UnsupportedShape { .. } => "unsupported-shape",
            Self::UnsupportedAssignment { .. } => "unsupported-assignment",
            Self::DefectiveAssignment { .. } => "defective-assignment",
            Self::UnevaluableAssignment { .. } => "unevaluable-assignment",
            Self::NoSegmentMap { .. } => "no-segment-map",
            Self::NoDatatypeMap { .. } => "no-datatype-map",
            Self::DatatypeConflict { .. } => "datatype-conflict",
            Self::DatatypeAmbiguous { .. } => "datatype-ambiguous",
            Self::DatatypeHalf { .. } => "datatype-half",
            Self::ReferenceRoot { .. } => "reference-root",
            Self::ValueChild { .. } => "value-child",
            Self::UnresolvedTable { .. } => "unresolved-table",
            Self::NoTerminology { .. } => "no-terminology",
            Self::Untranslated { .. } => "untranslated",
            Self::CodeNeeded { .. } => "code-needed",
            Self::ResourceUncoded { .. } => "resource-uncoded",
            Self::Unconvertible { .. } => "unconvertible",
            Self::HourAlone { .. } => "hour-alone",
            Self::UntypedTarget { .. } => "untyped-target",
            Self::RepetitionDropped { .. } => "repetition-dropped",
            Self::UnplacedInstance { .. } => "unplaced-instance",
            Self::FinestSibling { .. } => "finest-sibling",
            Self::SiblingUnresolved { .. } => "sibling-unresolved",
            Self::SiblingAmbiguous { .. } => "sibling-ambiguous",
            Self::ComponentsDropped { .. } => "components-dropped",
            Self::UnknownElement { .. } => "unknown-element",
            Self::Unwritable { .. } => "unwritable",
            Self::Superseded { .. } => "superseded",
            Self::FacilityEndpoint { .. } => "facility-endpoint",
            Self::VersionTyped { .. } => "version-typed",
            Self::BaseTyped { .. } => "base-typed",
            Self::GroupPath { .. } => "group-path",
            Self::GroupRenamed { .. } => "group-renamed",
            Self::InvalidValue { .. } => "invalid-value",
            Self::MissingRequired { .. } => "missing-required",
            Self::Undecodable { .. } => "undecodable",
            Self::DanglingReference { .. } => "dangling-reference",
            Self::ValueLost { .. } => "value-lost",
            Self::TextRange { .. } => "text-range",
            Self::AmountNotKnown { .. } => "amount-not-known",
            Self::EntryUnwritable { .. } => "entry-unwritable",
            Self::Unregistered { .. } => "unregistered",
            Self::RegistryAmbiguous { .. } => "registry-ambiguous",
            Self::CodeSystemUnresolved { .. } => "code-system-unresolved",
        }
    }
}

/// A refusal to map a message.
#[derive(Debug, thiserror::Error)]
pub enum MapError {
    /// The corpus carries no message map for the message's structure.
    #[error("no message map names segments of the structure {structure}")]
    NoMessageMap {
        /// The structure name, for example `ORU_R01`.
        structure: String,
    },
    /// A `NOT VALUED ERROR` condition held, which stops the mapper.
    #[error("the condition of {} in {} stops the mapper: {operand} is not valued", row.source, row.map)]
    Stopped {
        /// Where.
        at: Box<Location>,
        /// The row.
        row: Box<RowRef>,
        /// The operand.
        operand: String,
    },
    /// The terminology server refused a translation or could not be reached.
    #[error("the translation through {concept_map} failed")]
    Terminology {
        /// The table map's canonical url.
        concept_map: String,
        /// The cause, with the upstream status and body.
        #[source]
        source: Box<ferrobridge_term::error::Error>,
    },
    /// The run completed no `MessageHeader`, which a `message` Bundle holds
    /// as its first resource (<https://hl7.org/fhir/R4/bundle.html#invs>,
    /// `bdl-12`).
    #[error(
        "the message Bundle would carry no MessageHeader (FHIR R4 bdl-12){}",
        lacking(dropped.as_deref())
    )]
    NoMessageHeader {
        /// The outcome that left the `MessageHeader` out, `None` when the run
        /// created none.
        dropped: Option<Box<Outcome>>,
    },
    /// The terminology server refused the registry search for an assigning
    /// authority or a code system, or could not be reached.
    #[error("the registry search for {authority} failed")]
    Registry {
        /// The assigning authority or the code system searched.
        authority: String,
        /// The cause, with the upstream status and body.
        #[source]
        source: Box<ferrobridge_term::error::Error>,
    },
}

/// The required element whose absence left the `MessageHeader` out, as a
/// clause of [`MapError::NoMessageHeader`]'s message.
fn lacking(dropped: Option<&Outcome>) -> String {
    match dropped {
        Some(Outcome::MissingRequired { required, .. }) => format!(": it lacks {required}"),
        Some(Outcome::Undecodable { .. }) => String::from(": it does not decode as R4"),
        _ => String::new(),
    }
}

/// Why a target path names no element.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ElementError {
    /// The path does not parse as a FHIR path.
    #[error("the target path does not parse")]
    Parse(#[from] ParseError),
    /// The element table does not resolve the path.
    #[error("the element table does not resolve the target path")]
    Resolve(#[from] ResolveError),
}

/// A mapped message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mapped {
    bundle: Value,
    origins: Vec<Option<Location>>,
    carried: Vec<Carried>,
    outcomes: Vec<Outcome>,
    clock_changes: Vec<ClockChange>,
    translations: usize,
    applied: BTreeSet<&'static str>,
}

impl Mapped {
    /// Returns the R4 message Bundle.
    #[must_use]
    pub const fn bundle(&self) -> &Value {
        &self.bundle
    }

    /// Returns where the first value of each entry of the Bundle came from, in
    /// entry order: the segment that opened the resource.
    #[must_use]
    pub fn origins(&self) -> &[Option<Location>] {
        &self.origins
    }

    /// Returns the elements each field of the message was written to, those of a
    /// resource that was left out of the Bundle too.
    #[must_use]
    pub fn carried(&self) -> &[Carried] {
        &self.carried
    }

    /// Returns the Bundle, consuming the result.
    #[must_use]
    pub fn into_bundle(self) -> Value {
        self.bundle
    }

    /// Returns every outcome, in the order the run met them.
    #[must_use]
    pub fn outcomes(&self) -> &[Outcome] {
        &self.outcomes
    }

    /// Returns each local time that occurs twice or never in the sender's
    /// zone, in the order the run met them.
    #[must_use]
    pub fn clock_changes(&self) -> &[ClockChange] {
        &self.clock_changes
    }

    /// Returns the number of outcomes of each kind, the clock changes among
    /// them.
    #[must_use]
    pub fn counts(&self) -> BTreeMap<&'static str, usize> {
        let mut counts = BTreeMap::new();
        for outcome in &self.outcomes {
            let count = counts.entry(outcome.kind()).or_insert(0usize);
            *count = count.saturating_add(1);
        }
        if !self.clock_changes.is_empty() {
            counts.insert("clock-change", self.clock_changes.len());
        }
        counts
    }

    /// Returns how many translations the run asked for.
    ///
    /// A table value costs one call per target code system its table map
    /// names (`ConceptMap.group.target`), in group order, until one answers
    /// with an equivalent match.
    #[must_use]
    pub const fn translations(&self) -> usize {
        self.translations
    }

    /// Returns the id of every `ConceptMap` the run applied: the message
    /// map, each segment and data type map it ran rows of, and each table
    /// map it asked a translation through.
    #[must_use]
    pub const fn applied(&self) -> &BTreeSet<&'static str> {
        &self.applied
    }
}

/// Maps a parsed message through `maps`, translating table values through the
/// terminology server `terminology` reaches.
///
/// A time without its own offset is read in the zone of MSH-7, or without one
/// in the sender's, which [`Reading::in_zone`] gives ([`zone`]).
///
/// Each translation names its table map by
/// canonical `url`, which an R4 or R4B terminology server takes. An STU3
/// server is not supported: STU3 `ConceptMap/$translate` declares no `url`
/// (<https://hl7.org/fhir/STU3/conceptmap-operations.html#translate>), and
/// addressing the map by `source` and `target` instead would let the server
/// answer from another map. With no terminology server, a table value is
/// counted as [`Outcome::NoTerminology`].
///
/// A PID-3 assigning authority `terminology` resolved within its max age
/// ([`Terminology::max_age`]) takes the held answer, and any other is
/// searched on the server's identifier registry.
///
/// `types` holds the media types the site gives the names its sender writes for a
/// file, none when it names none.
///
/// # Errors
///
/// Returns [`MapError::NoMessageMap`] when the corpus has no message map for
/// the structure, [`MapError::Stopped`] when a `NOT VALUED ERROR` condition
/// holds, [`MapError::Terminology`] when the terminology server refuses a
/// translation or cannot be reached, or the client speaks STU3 (the
/// client's `UnsupportedParameter`, sent before any request),
/// [`MapError::Registry`] when the server refuses an identifier registry
/// search or cannot be reached, and [`MapError::NoMessageHeader`] when the message Bundle would carry no
/// `MessageHeader`.
pub async fn map<'a>(
    message: impl Into<Reading<'a>>,
    maps: &Maps,
    terminology: Option<&Terminology>,
    types: &MediaTypes,
) -> Result<Mapped, MapError> {
    let message = message.into();
    let mut run = run::Run::new(maps, message.parsed())
        .in_zones(message.zones())
        .with_media_types(types);
    run.message()?;
    let translations = run.translate(terminology.map(Terminology::client)).await?;
    run.register(terminology).await?;
    let applied = run.take_applied();
    let clock_changes = run.take_clock_changes();
    let (bundle, origins, carried, outcomes) = run.finish()?;
    Ok(Mapped {
        bundle,
        origins,
        carried,
        outcomes,
        clock_changes,
        translations,
        applied,
    })
}
