// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The refusals of a run.

use core::fmt;

use openehr_mapping_core::composition::PositionError;
use openehr_mapping_core::index::ResolvedNode;
use openehr_mapping_core::subject::NoSubject;
use openehr_mapping_core::template::PathError;
use openehr_rm::v1_2::paths::EhrUriError;
use openehr_rm::v1_2::paths::write::SetPathError;

use crate::engine::condition::ConditionError;
use crate::engine::demographics::DemographicsError;
use crate::engine::family::FamilyError;
use crate::engine::fhir::FhirError;
use crate::engine::invariant::Breach;
use crate::engine::lens::LensError;
use crate::engine::rm::RmError;
use crate::engine::seam::ReferenceError;
use crate::engine::terminology::TerminologyError;
use crate::resolve::program::hierarchy::Create;
use crate::resolve::program::mapping::Mapping;
use crate::resolve::program::target::FhirTarget;
use openehr_mapping_core::party::PartyClass;
use openehr_mapping_core::party::PartyError;

use crate::tree::error::ReadError;
use crate::tree::error::WriteError;

use crate::engine::traverse::functions::MappingCodeError;

/// Why a run refused.
///
/// Every variant names the mapping it refused in, so a diagnostic points at
/// the file the mapping author edits.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    /// The program's own condition does not admit the input.
    #[error("the context {context} does not apply to this input")]
    NotApplicable {
        /// The context mapping the program compiled from.
        context: String,
    },
    /// Several entries of a list would share one openEHR value that can hold
    /// one of them.
    #[error("{mapping}: {elements} would have to share {node}, which can hold one of them")]
    SeveralInOne {
        /// The mapping, by its name.
        mapping: String,
        /// The FHIR elements of the entries.
        elements: String,
        /// The node of the template.
        node: String,
    },
    /// A result of a report states no time, and the event it would stand in has
    /// the time of another result.
    #[error(
        "{result} names a result that states no time the record can hold (effectiveDateTime), and neither does the report; the record would give it the time of another result"
    )]
    TimeOfAnother {
        /// The reference to the result, as its FHIRPath in the report.
        result: String,
    },
    /// Two results of a report state different times, and the event they would stand
    /// in has one.
    #[error(
        "{result} names a result at another time (effectiveDateTime) than {other}, and the report states none; the record has one time for both, so one of them would be shown at the time of the other. A report with results of different times states its own effective[x]"
    )]
    TimesDiffer {
        /// The reference to the result, as its FHIRPath in the report.
        result: String,
        /// The reference to the result whose time the event has.
        other: String,
    },
    /// A panel was withdrawn, and a result it lists does not say so.
    #[error(
        "Observation.status of {panel} is {status}, and the result it lists at {member} is neither cancelled nor entered-in-error; the record would show that result as a valid one. A panel is withdrawn together with each of its results"
    )]
    WithdrawnPanel {
        /// The panel, by its type and id, or by the reference that names it.
        panel: String,
        /// Its status.
        status: String,
        /// The reference to the result, as its FHIRPath in the panel.
        member: String,
    },
    /// The record has no place for an element, and without it the rest would say
    /// something else.
    #[error("{element}: {reason}")]
    NotAdmitted {
        /// The element and the resource that holds it.
        element: String,
        /// Why it is refused, and what is stored instead.
        reason: &'static str,
    },
    /// The resource states no time where the profile it is mapped as requires one.
    #[error(
        "{element} is missing: {profile} requires it, and no time is filled in for it. When it is not known, say why with the extension http://hl7.org/fhir/StructureDefinition/data-absent-reason on the element"
    )]
    NoTime {
        /// The element, as the profile names it.
        element: String,
        /// The canonical URL of the profile.
        profile: String,
    },
    /// A stay states its end and no start.
    #[error(
        "Encounter.period.start is missing and Encounter.period.end is not: the start would be filled with the time of receipt, and the record would hold a stay that starts after it ended"
    )]
    EndWithoutStart,
    /// The entry the run would map is about somebody else than the person of the
    /// record, so no resource of the patient may come of it.
    #[error(
        "the context {context} maps no resource here: the entry is about somebody else than the patient"
    )]
    AnotherSubject {
        /// The context mapping the program compiled from.
        context: String,
    },
    /// An entry of the composition does not say whom it is about.
    #[error("the context {context} cannot read the composition")]
    NoSubject {
        /// The context mapping the program compiled from.
        context: String,
        /// What the entry lacks.
        #[source]
        source: NoSubject,
    },
    /// A party program reached an entry point that runs over a composition.
    #[error(
        "the context {context} is a party context rooted at a {party}, and this entry point runs \
         over a composition"
    )]
    PartyProgram {
        /// The context mapping the program compiled from.
        context: String,
        /// The demographic class the program is rooted at.
        party: PartyClass,
    },
    /// A composition program reached an entry point that runs over a party.
    #[error("the context {context} is no party context, and this entry point runs over a party")]
    CompositionProgram {
        /// The context mapping the program compiled from.
        context: String,
    },
    /// The values a party program produced do not build a party.
    #[error("the values the run produced do not build a party")]
    PartyBuild {
        /// What the party build refused.
        #[source]
        source: Box<PartyError>,
    },
    /// A `manual` path writes a `$context` member and the run carries no call
    /// context.
    #[error("{mapping} writes `$context.{member}`, and this run carries no call context")]
    ContextMember {
        /// The dotted name of the manual entry.
        mapping: String,
        /// The `$context` member the path names.
        member: String,
    },
    /// A condition could not be decided.
    #[error("the condition of {mapping} could not be decided")]
    Condition {
        /// The mapping the condition belongs to.
        mapping: String,
        /// The refusal the evaluator returned.
        #[source]
        source: Box<ConditionError>,
    },
    /// The input side could not be read.
    #[error("{mapping} could not read {expression}")]
    Read {
        /// The mapping being run.
        mapping: String,
        /// The expression that refused.
        expression: String,
        /// The refusal the path model returned.
        #[source]
        source: Box<ReadError>,
    },
    /// The output side could not be written.
    #[error("{mapping} could not write {element}")]
    Write {
        /// The mapping being run.
        mapping: String,
        /// The element that refused.
        element: String,
        /// The refusal the path model returned.
        #[source]
        source: Box<WriteError>,
    },
    /// The data-type cell refused the value.
    #[error("{mapping} could not convert {element}")]
    Cell {
        /// The mapping being run.
        mapping: String,
        /// The element the cell refused.
        element: String,
        /// The refusal the cell returned.
        #[source]
        source: Box<LensError>,
        /// The `aqlPath` of the node that holds the value, where the element has no form for it
        /// and the resource would say something else than the record without it.
        node: Option<String>,
    },
    /// An openEHR value could not be read or written.
    #[error("{mapping} could not carry the openEHR value at {node}")]
    Rm {
        /// The mapping being run.
        mapping: String,
        /// The node the value belongs to.
        node: String,
        /// The refusal the value model returned.
        #[source]
        source: Box<RmError>,
    },
    /// A tail attribute could not be written into the openEHR value at its
    /// place (`openehr_rm::v1_2::paths::set_at_path`), such as an element of a
    /// `List` past the one after its last.
    #[error("{mapping} could not write its tail into the openEHR value at {node}")]
    TailWrite {
        /// The mapping being run.
        mapping: String,
        /// The node the value belongs to.
        node: String,
        /// The refusal the path writer returned.
        #[source]
        source: Box<SetPathError>,
    },
    /// A FHIR element could not be read or written.
    #[error("{mapping} could not carry the FHIR element {element}")]
    Fhir {
        /// The mapping being run.
        mapping: String,
        /// The element the value belongs to.
        element: String,
        /// The refusal the element model returned.
        #[source]
        source: Box<FhirError>,
    },
    /// The template could not answer for a node.
    #[error("{mapping} could not reach {node} in the template")]
    Template {
        /// The mapping being run.
        mapping: String,
        /// The node the mapping names.
        node: String,
        /// The refusal the index returned.
        #[source]
        source: Box<PathError>,
    },
    /// An instance index has no openEHR position.
    #[error("{mapping} produced an instance index with no openEHR position")]
    Position {
        /// The mapping being run.
        mapping: String,
        /// The refusal the position model returned.
        #[source]
        source: PositionError,
    },
    /// A FHIR time and an `EVENT` node cannot carry each other
    /// (`types-of-mappings/data-type/EVENT.adoc`).
    #[error("{mapping} cannot carry {element} as an event time: {reason}")]
    EventTime {
        /// The mapping being run.
        mapping: String,
        /// The FHIR element the time is read at or written to.
        element: String,
        /// Why the time cannot be carried.
        reason: EventRefusal,
    },
    /// Neither the mapping nor the element table says which element to write.
    #[error("{mapping} names no FHIR data type for {element}, and the table fixes none")]
    UnknownElement {
        /// The mapping being run.
        mapping: String,
        /// The element the mapping writes.
        element: String,
    },
    /// The mapping names an openEHR path below the template's deepest node
    /// that no FLAT part of the node's class carries.
    ///
    /// A value is written through the Simplified Formats attribute tables of
    /// its class, so an attribute those tables do not name would be merged
    /// into the value and lost on the way to the wire.
    #[error("{mapping} names {tail} below {node}, and no FLAT part of its class carries it")]
    UnsupportedTail {
        /// The mapping being run.
        mapping: String,
        /// The node the path resolved to.
        node: String,
        /// The reference-model attributes below it.
        tail: String,
    },
    /// Several occurrences of an openEHR node map onto the one resource the
    /// program answers.
    ///
    /// The resource takes one value per element, so all but the last
    /// occurrence would be lost, and FHIRconnect has no way to say which
    /// occurrence the resource stands for (`basics/path_operators.adoc` and
    /// `basics/Conditions.adoc` select by content, never by position). "Either
    /// all data should be mapped, or the mapping should fail"
    /// (`engine/Fail.adoc`).
    #[error(
        "{mapping} maps {count} occurrences of {node} onto the one resource it answers, and no \
         mapping construct says which occurrence the resource stands for"
    )]
    SeveralForResource {
        /// The mapping being run.
        mapping: String,
        /// The `aqlPath` of the repeated node.
        node: String,
        /// The occurrences the composition holds.
        count: usize,
    },
    /// The record holds a value the element has no form for, and the resource would say
    /// something else without it ([`crate::engine::kept`]).
    #[error(
        "{mapping} has no form for the value at {node} in {element}, and without it the resource \
         would say something else than the record"
    )]
    NoForm {
        /// The mapping being run.
        mapping: String,
        /// The element the value belongs in.
        element: String,
        /// The `aqlPath` of the node that holds the value.
        node: String,
    },
    /// A required child produced no value.
    ///
    /// "The mapping should fail if the child is not provided"
    /// (`engine/Fail.adoc`).
    #[error("{mapping} produced no value for {node}, which the template requires")]
    MissingRequired {
        /// The mapping that produced nothing.
        mapping: String,
        /// The node the template requires.
        node: String,
    },
    /// A slot chain enters one model mapping more often than
    /// [`crate::resolve::program::SLOT_DEPTH_LIMIT`] admits.
    #[error("the slot chain {chain} enters {model} past the limit of {limit}")]
    SlotDepth {
        /// The chain as the traversal entered it.
        chain: String,
        /// The model the chain enters too often.
        model: String,
        /// The most times one model may stand on a chain.
        limit: usize,
    },
    /// A registered function did not produce a value.
    #[error("{mapping} could not run the function {code}{}", over(element.as_deref()))]
    MappingCode {
        /// The mapping being run.
        mapping: String,
        /// The function the mapping names.
        code: String,
        /// The element of the FHIR input it ran over and the resource that
        /// holds it, where one element is meant.
        element: Option<String>,
        /// The refusal the registry returned.
        #[source]
        source: Box<MappingCodeError>,
    },
    /// A reference could not be resolved, or a created resource took no id.
    #[error("{mapping} could not resolve its reference")]
    Reference {
        /// The mapping being run.
        mapping: String,
        /// The refusal the seam returned.
        #[source]
        source: Box<ReferenceError>,
    },
    /// A reference chain reaches a resource it already entered.
    ///
    /// "To prevent circular dependencies in FHIR, the mapping engine should
    /// either stop at a given level of references or keep track of which ones
    /// are already resolved" (`engine/references.adoc`).
    #[error("{mapping} reaches {reference} a second time in one reference chain")]
    ReferenceCycle {
        /// The mapping being run.
        mapping: String,
        /// The reference the chain reaches again.
        reference: String,
    },
    /// The resource a reference points at was refused.
    #[error("the resource at {reference} is refused")]
    Referenced {
        /// The literal reference to the resource.
        reference: String,
        /// Why it was refused.
        #[source]
        source: Box<Self>,
    },
    /// A `link` target that no `DV_EHR_URI` can carry.
    ///
    /// `LINK.target` is a `DV_EHR_URI`, "a `DV_URI` which has the scheme name
    /// 'ehr'"
    /// (<https://specifications.openehr.org/releases/RM/Release-1.1.0/data_types.html#_dv_ehr_uri_class>).
    #[error("{mapping} links to {target}, which is no ehr: URI")]
    LinkTarget {
        /// The mapping being run.
        mapping: String,
        /// The reference the FHIR side carries.
        target: String,
        /// Why the `ehr:` URI parser of `openehr-rm` refused it.
        #[source]
        source: EhrUriError,
    },
    /// Two `link` mappings name the one resource a `reference` mapping
    /// creates as standing in two compositions, and the reference to it holds
    /// one.
    #[error("{mapping} links the resource it sits in to {second}, already linked to {first}")]
    LinkedTwice {
        /// The mapping being run.
        mapping: String,
        /// The `ehr:` URI the resource was linked to first.
        first: String,
        /// The `ehr:` URI the second link names.
        second: String,
    },
    /// A reference-model family the node carries does not decode.
    #[error("{mapping} could not read the family its node carries")]
    Family {
        /// The mapping being run.
        mapping: String,
        /// The refusal of the typed read.
        #[source]
        source: Box<FamilyError>,
    },
    /// A mandatory `COMPOSITION` attribute that no mapping writes and the run
    /// has no default for.
    ///
    /// `language` and `territory` are mandatory attributes of `COMPOSITION`
    /// (<https://specifications.openehr.org/releases/RM/Release-1.1.0/ehr.html#_composition_class>),
    /// which FHIRconnect leaves to "the project mapping files or ... default
    /// values by the engine" (`engine/defaults-for-fields.adoc`).
    #[error(
        "COMPOSITION.{attribute} is mandatory, and neither a mapping nor a default of the run sets it"
    )]
    UnsetCompositionAttribute {
        /// The attribute, `language` or `territory`.
        attribute: &'static str,
    },
    /// A composition attribute the FLAT builder sets through the `ctx/`
    /// vocabulary carries a part that vocabulary has no key for.
    ///
    /// Simplified Formats master06 §Composer and §Language and Territory set
    /// `COMPOSITION.composer`, `language` and `territory` from `ctx/` keys,
    /// and the builder takes no `|raw` value there, so the part would be lost.
    #[error("{mapping} writes {node}, whose value the FLAT context keys do not carry whole")]
    ContextAttribute {
        /// The mapping, or the node when no mapping is known.
        mapping: String,
        /// The `aqlPath` of the node.
        node: String,
    },
    /// A `link` whose FHIR side is no reference, which is the linked
    /// composition the specification leaves to a second context run.
    ///
    /// "If a context mapping for this `meta.url` is found, it is executed and
    /// saved as a separate composition"
    /// (`types-of-mappings/concept-type/concept-mappings.adoc`, §Linked
    /// mappings), and one run produces one composition.
    #[error("{mapping} links a separate composition, which one run does not produce")]
    LinkedComposition {
        /// The mapping being run.
        mapping: String,
    },
    /// A `hierarchy.split` the template or the direction cannot carry.
    #[error("the split of {model} cannot run: {reason}")]
    Split {
        /// The model mapping the hierarchy belongs to.
        model: String,
        /// What the split names that cannot be created.
        reason: SplitRefusal,
    },
    /// A reference the path model left for the engine to resolve.
    #[error("{mapping} reads through a reference at {expression}, which the engine resolves")]
    DeferredReference {
        /// The mapping being run.
        mapping: String,
        /// The expression that reached the reference.
        expression: String,
    },
    /// The demographics endpoint did not resolve a party reference, which is
    /// never dropped.
    #[error("{mapping} could not resolve its party reference through the demographics endpoint")]
    Demographics {
        /// The mapping being run.
        mapping: String,
        /// The refusal of the endpoint.
        #[source]
        source: Box<DemographicsError>,
    },
    /// A reference onto a `PARTY_REF` names a party of another server, which
    /// the demographic store of the CDR does not hold.
    #[error(
        "{mapping} names {reference}, which is no party of this server, so no PARTY_REF of the \
         CDR's demographic store carries it"
    )]
    ForeignParty {
        /// The mapping being run.
        mapping: String,
        /// The reference as the document carried it.
        reference: String,
    },
    /// A mapping onto a `PARTY_REF` names a FHIR element whose reference
    /// admits no single resource type.
    #[error("{mapping} maps {element} onto a PARTY_REF, and its reference admits no single type")]
    PartyRefTarget {
        /// The mapping being run.
        mapping: String,
        /// The FHIR element.
        element: String,
    },
    /// A code could not be translated through the concept map its mapping
    /// names.
    #[error("{mapping} could not translate its code through {conceptmap}")]
    Terminology {
        /// The mapping being run.
        mapping: String,
        /// The `ConceptMap.url` the mapping names.
        conceptmap: String,
        /// The refusal of the seam or of its answer.
        #[source]
        source: Box<TerminologyError>,
    },
    /// The terminology server failed while the engine asked it for the
    /// display of a code.
    #[error("{mapping} could not resolve the display of {code} in {system}")]
    DisplayLookup {
        /// The mapping being run.
        mapping: String,
        /// The code system.
        system: String,
        /// The code.
        code: String,
        /// The refusal of the seam.
        #[source]
        source: Box<TerminologyError>,
    },
    /// The terminology server does not know a code that carries no display,
    /// and the deployment did not choose the code as its display.
    #[error("{mapping} found no display for {code} in {system}, and openEHR requires one")]
    UnknownDisplay {
        /// The mapping being run.
        mapping: String,
        /// The code system.
        system: String,
        /// The code.
        code: String,
    },
    /// A code the concept map does not translate, at an element the output
    /// requires.
    ///
    /// An untranslated code is never written under a system it was not
    /// translated into, so a required element is left with nothing.
    #[error("{mapping} found no translation through {conceptmap} for {element}, which is required")]
    Untranslated {
        /// The mapping being run.
        mapping: String,
        /// The `ConceptMap.url` the mapping names.
        conceptmap: String,
        /// The output element: an openEHR `aqlPath` or a FHIR element path.
        element: String,
    },
    /// The composition did not build.
    #[error("the values the run produced do not build a composition")]
    Build {
        /// The refusal the builder returned.
        #[source]
        source: Box<PathError>,
    },
    /// The FHIR document the run produced breaks an error-severity
    /// constraint of the base specification, so it does not leave the engine
    /// (R4 conformance-rules.html §2.1.0.6: "a rule that all resources must
    /// conform to").
    #[error("the resource the context {context} produced breaks a constraint")]
    Invariant {
        /// The context mapping the program compiled from.
        context: String,
        /// The constraint and the element that breaks it.
        #[source]
        breach: Breach,
    },
    /// A part of an entry a resource is made from reads as nothing, so no id can
    /// be made of what it holds, and two such parts would share one unseen.
    #[error("{mapping} cannot name the part at {node}, which reads as nothing")]
    UnreadPart {
        /// The mapping that creates the resource.
        mapping: String,
        /// The `aqlPath` of the part.
        node: String,
    },
    /// An occurrence names a root the program does not hold, so it was named
    /// by another program.
    #[error("the context {context} holds no root at place {place}")]
    UnknownRoot {
        /// The context mapping the program compiled from.
        context: String,
        /// The place in template order the occurrence named.
        place: usize,
    },
}

impl EngineError {
    /// Returns the literal reference of each resource the run had entered when it refused, the
    /// outermost first; none for a refusal of the resource the run was given.
    #[must_use]
    pub fn referenced(&self) -> Vec<&str> {
        let mut references = Vec::new();
        let mut refused = self;
        while let Self::Referenced { reference, source } = refused {
            references.push(reference.as_str());
            refused = source;
        }
        references
    }

    /// Returns why the run refused without a value or a code of the input, for a reader who may
    /// not see one; `None` when the refusal cannot be told apart from what it refused.
    #[must_use]
    pub fn without_value(&self) -> Option<String> {
        match self {
            Self::Referenced { source, .. } => source.without_value(),
            Self::Cell { source, .. } => Some(source.without_value()),
            Self::MappingCode { source, .. } => match &**source {
                MappingCodeError::Cell { source, .. } => Some(source.without_value()),
                _ => None,
            },
            Self::Untranslated { conceptmap, .. } => {
                Some(format!("a code has no translation through {conceptmap}"))
            }
            Self::UnknownDisplay { system, .. } => {
                Some(format!("a code has no display in {system}"))
            }
            Self::UnknownElement { element, .. } => {
                Some(format!("no data type of the record carries {element}"))
            }
            _ => None,
        }
    }

    /// Returns this refusal as one of the resource at `reference`. One of several resources, or of
    /// a chain of references, is not of that one alone, and one of a link names the resource
    /// itself, so these stay as they are.
    pub(crate) fn of_referenced(self, reference: String) -> Self {
        match self {
            Self::SeveralInOne { .. }
            | Self::SeveralForResource { .. }
            | Self::ReferenceCycle { .. }
            | Self::LinkTarget { .. } => self,
            refused => Self::Referenced {
                reference,
                source: Box::new(refused),
            },
        }
    }

    /// Returns the refusal of the cell that converts `target` for `mapping`.
    pub(crate) fn cell<'run>(
        mapping: &'run Mapping,
        target: &'run FhirTarget,
    ) -> impl Fn(LensError) -> Self + Copy + 'run {
        |source| Self::Cell {
            mapping: String::from(mapping.name()),
            element: String::from(target.expression().as_str()),
            source: Box::new(source),
            node: None,
        }
    }

    /// Returns the refusal of the value `mapping` carries at `node`.
    pub(crate) fn rm<'run>(
        mapping: &'run Mapping,
        node: &'run ResolvedNode,
    ) -> impl Fn(RmError) -> Self + Copy + 'run {
        |source| Self::Rm {
            mapping: String::from(mapping.name()),
            node: String::from(node.aql_path().as_str()),
            source: Box::new(source),
        }
    }
}

/// Why an event time cannot be carried between a FHIR time and an `EVENT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventRefusal {
    /// The FHIR element is of a type `EVENT.adoc` pairs with no event class.
    Type,
    /// A FHIR `time` has no date, and `EVENT.time` is a `DV_DATE_TIME`.
    NoDate,
    /// The period misses a bound, so it has no trailing edge or no width.
    OpenPeriod,
    /// The period ends before it starts, or a bound is partial, so it has no
    /// exact width.
    NoWidth,
    /// The event is of the class the FHIR element has no target for.
    OtherClass,
    /// The `INTERVAL_EVENT` holds no readable `time` or `width`.
    Unreadable,
}

impl fmt::Display for EventRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match *self {
            Self::Type => "its type is paired with no event class",
            Self::NoDate => "a time has no date, and an event's time is a date and time",
            Self::OpenPeriod => "the period misses a bound",
            Self::NoWidth => {
                "the period has no exact width: it ends before it starts or a bound is partial"
            }
            Self::OtherClass => "the event is of the class the element has no alternative for",
            Self::Unreadable => "the interval event holds no readable time or width",
        })
    }
}

/// Why a `hierarchy.split` cannot run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SplitRefusal {
    /// The element to create is a template node that does not repeat, so no
    /// second instance of it exists.
    NotRepeating {
        /// The `aqlPath` of the node.
        node: String,
    },
    /// The side names an element the other side creates.
    ///
    /// `resource` is created on the FHIR side and `event` and `archetype` on
    /// the openEHR side (`types-of-mappings/concept-type/HierarchyMappings.adoc`,
    /// §split).
    WrongSide {
        /// The element the side names.
        create: Create,
    },
    /// A FHIR split names a path, and a resource is created at the root.
    ///
    /// "This is left empty if the element is the archetype or resource
    /// itself" (`HierarchyMappings.adoc`, §Hierarchy and unique values).
    ResourcePath,
    /// The side names no element to create.
    NoCreate,
    /// The hierarchy names no `with` path on the side the split iterates.
    NoWith,
}

impl fmt::Display for SplitRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::NotRepeating { ref node } => {
                write!(f, "{node} does not repeat, so it takes no second instance")
            }
            Self::WrongSide { create } => {
                write!(f, "`{create}` is created on the other side")
            }
            Self::ResourcePath => {
                f.write_str("a resource is created at the root, and the split names a path")
            }
            Self::NoCreate => f.write_str("the split names no element to create"),
            Self::NoWith => f.write_str("the hierarchy names no path to iterate"),
        }
    }
}

/// Returns the part of a message that names the element a function ran over.
fn over(element: Option<&str>) -> String {
    element.map_or_else(String::new, |element| format!(" over {element}"))
}
