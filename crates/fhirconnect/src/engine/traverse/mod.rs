// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The interpreter over a compiled program, one traversal for both
//! directions.
//!
//! The walk is top-down in program order. For each mapping it evaluates the
//! input-side conditions, reads the input occurrences, runs the data-type cell
//! the two classes fix, and writes the result where the recurrence rules put
//! it. A `followedBy` child runs once per occurrence its parent bound, which
//! is what pairs two repeating lists against each other
//! (`recurrence/PopulatingAnEntry.adoc`).
//!
//! Where a mapping writes is decided by one rule, applied on whichever side is
//! the output: the axes the parent bound keep their instance, and every
//! repeating element below them takes a fresh instance per input occurrence,
//! because "FHIRconnect always appends to a `0..n` path if it's not iterated"
//! (`recurrence/PopulatingAnEntry.adoc` §Wrong mapping). An output with no
//! repeating element below the parent holds one value, so a second write
//! overwrites the first (`recurrence/Overwriting.adoc`) and a `0..n` input
//! leaves only its last occurrence, with the rest declared lost
//! (`recurrence/TransformingList.adoc`).

#![expect(
    clippy::disallowed_types,
    reason = "the FHIRconnect engine reads and writes openEHR canonical JSON, the value seam of openehr-mapping-core"
)]

pub mod build;
pub mod convert;
pub mod defaults;
pub mod demographic;
pub mod display;
pub mod error;
pub mod event;
mod flags;
mod frame;
pub mod functions;
mod identified;
pub mod links;
pub mod manual;
mod member;
pub mod occurrence;
mod others;
mod parts;
pub mod party;
pub mod place;
pub mod programmed;
pub mod reference;
pub mod split;
pub mod tail;
mod times;
pub mod translate;
mod unread;
pub mod walk;

use std::collections::BTreeMap;

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhir_types::r4::coding::Coding;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::composition::CanonicalDocument;
use openehr_mapping_core::composition::NodeValue;
use openehr_mapping_core::composition::RmPosition;
use openehr_mapping_core::composition::audit::Handling;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::index::paths::FlatId;

use crate::engine::arrival::{Arrivals, Entered, Place};
use crate::engine::context::CallContext;
use crate::engine::family;
use crate::engine::invariant;
use crate::engine::lens::null_flavour::NullFlavour;
use crate::engine::outcome::Location;
use crate::engine::outcome::Outcome;
use crate::engine::outcome::Warning;
use crate::engine::rm::RmValue;
use crate::engine::seam::Seams;
use crate::engine::subject::SubjectIdentifier;
use crate::model::ast::keyword::Direction;
use crate::resolve::program::Program;
use crate::resolve::program::root::Root;
use crate::resolve::program::target::ListAxis;
use crate::resolve::program::target::OpenehrTarget;
use crate::tree::Occurrence;

use crate::tree::element::Table;

use crate::engine::traverse::defaults::Defaults;
use crate::engine::traverse::error::EngineError;
use crate::engine::traverse::others::Others;

/// How many instances of one repeating node a read probes for.
///
/// The composition carries no instance count of its own, so the read stops at
/// the first absent instance and this is the ceiling on that probe. No
/// specification governs this: our own design.
const INSTANCE_CEILING: u32 = 1024;

/// The `LINK.type` a `link` mapping that names none writes.
///
/// `LINK.type` is mandatory
/// (<https://specifications.openehr.org/releases/RM/Release-1.1.0/common.html#_link_class>)
/// and the `link` key leaves it optional. No specification governs the
/// value: our own design.
const LINK_TYPE: &str = "reference";

/// The occurrence a mapping is bound to, on both sides.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Binding {
    fhir: Occurrence,
    /// The repeating FHIR elements `fhir` holds an instance of, outermost
    /// first.
    fhir_axes: Vec<String>,
    openehr: Vec<RmPosition>,
    /// The repeating openEHR nodes `openehr` holds an instance of, one per
    /// position, outermost first.
    axes: Vec<FlatId>,
    /// The element of each `List` attribute below the node `elements` holds
    /// an instance of, one per position, outermost first.
    elements: Vec<RmPosition>,
    /// The `List` attributes `elements` holds an element of.
    lists: Vec<ListAxis>,
    /// How many references deep the document the FHIR occurrence indexes
    /// lies, the program's own resource being `0`.
    level: usize,
}

impl Binding {
    /// Returns how many of the leading repeating nodes of `axes` this
    /// binding holds an instance of.
    ///
    /// A path may leave the node its parent is anchored at
    /// (`basics/path_operators.adoc`, `../`), so only the repeating nodes the
    /// two share keep the parent's instance; one the target does not lie
    /// below binds nothing of it.
    fn shared(&self, axes: &[FlatId]) -> usize {
        self.axes
            .iter()
            .zip(axes)
            .zip(&self.openehr)
            .take_while(|&((held, wanted), _)| held == wanted)
            .count()
    }

    /// Returns how many of the `List` axes of `target` this binding holds an
    /// element of.
    ///
    /// A list lies inside the value of one node instance, so the binding
    /// holds its element only while it holds every repeating node of the
    /// target and names the same attributes below the same node.
    fn shared_lists(&self, target: &OpenehrTarget) -> usize {
        let depth = target.occurrences().len();
        if self.shared(target.occurrences()) != depth || self.openehr.len() != depth {
            return 0;
        }
        self.lists
            .iter()
            .zip(target.lists())
            .zip(&self.elements)
            .take_while(|&((held, wanted), _)| held == wanted)
            .count()
    }

    /// Returns the binding of an openEHR occurrence's `positions`, its node's
    /// instance followed by the element of each `List` axis of `target`.
    ///
    /// A mapping with no openEHR side reads the instance its parent bound, so
    /// it keeps the parent's elements.
    fn of_openehr(
        &self,
        target: Option<&OpenehrTarget>,
        fhir: Occurrence,
        mut positions: Vec<RmPosition>,
        level: usize,
    ) -> Self {
        let Some(target) = target else {
            return Self {
                fhir,
                fhir_axes: Vec::new(),
                axes: self.axes_of(None, positions.len()),
                openehr: positions,
                elements: self.elements.clone(),
                lists: self.lists.clone(),
                level,
            };
        };
        let depth = target.occurrences().len().min(positions.len());
        let elements = positions.split_off(depth);
        let lists = target
            .lists()
            .get(..elements.len())
            .unwrap_or(target.lists())
            .to_vec();
        Self {
            fhir,
            fhir_axes: Vec::new(),
            axes: self.axes_of(Some(target), positions.len()),
            openehr: positions,
            elements,
            lists,
            level,
        }
    }

    /// Returns the repeating nodes of `target` the positions `held` name,
    /// or the parent's when the mapping has no openEHR side.
    fn axes_of(&self, target: Option<&OpenehrTarget>, held: usize) -> Vec<FlatId> {
        let axes = target.map_or(self.axes.as_slice(), OpenehrTarget::occurrences);
        axes.get(..held).unwrap_or(axes).to_vec()
    }
}

/// A document a `reference` mapping left to run over the resource it
/// resolved or creates.
///
/// A `^` run can climb back out of the referenced resource
/// (`basics/path_operators.adoc`, §Recurrence and parent elements), so the
/// document stays reachable with the occurrence the reference was entered at.
#[derive(Debug)]
struct Frame {
    /// The document the reference mapping was written in.
    document: Value,
    /// The occurrence of the reference element in that document.
    occurrence: Occurrence,
    /// The repeating elements `occurrence` holds an instance of.
    axes: Vec<String>,
    /// The split pin that document held.
    pin: Option<(Vec<String>, Occurrence)>,
    /// The instance counters of that document.
    counters: BTreeMap<(String, String), usize>,
}

/// One openEHR value the run produced.
#[derive(Debug, Clone, PartialEq)]
struct Written {
    flat_id: FlatId,
    positions: Vec<RmPosition>,
    value: Held,
    /// The elements the value came from, of the run's arrivals.
    from: Vec<usize>,
}

/// What the run holds at one place of the composition.
#[derive(Debug, Clone, PartialEq)]
enum Held {
    /// A whole value a cell produced.
    Value(RmValue),
    /// A value written one tail attribute at a time, as canonical JSON, read
    /// as its class when the run builds the composition.
    Partial(serde_json::Map<String, serde_json::Value>),
    /// The canonical JSON of a whole value a registered function produced,
    /// which travels to the builder as written.
    Canonical(serde_json::Value),
}

/// The value at the end of an openEHR target, the node's own or its tail's.
#[derive(Debug, Clone, PartialEq)]
enum Leaf {
    /// A data value a cell reads.
    Value(Box<RmValue>),
    /// A scalar attribute, as its text.
    Scalar(String),
    /// An `ELEMENT`'s null flavour with its reason.
    NullFlavour(Box<NullFlavour>),
}

/// Runs `program` over a FHIR document, producing a composition.
///
/// The resource is written under the program's inbound root
/// ([`Program::inbound_root`]): its first root in template order, unless the
/// program was taken with [`Program::writing_at`].
///
/// `seams` carries what the run calls out to: the `mappingCode` registry, the
/// source a `reference` mapping fetches the referenced resource from, and the
/// terminology server a `conceptmap` translates through, which every
/// translation reaches before the composition is built.
/// `context` carries the per-call values a `manual` path reads through
/// `$context`; pass [`CallContext::new`] when the caller supplied none.
///
/// # Errors
///
/// Returns [`EngineError`] for any element the program cannot map, and for a
/// set of values the template does not admit as a composition.
pub fn to_openehr<T: Table + ?Sized>(
    program: &Program,
    table: &T,
    index: &WebTemplateIndex,
    document: &Value,
    seams: &Seams<'_>,
    defaults: &Defaults,
    context: &CallContext,
) -> Result<Outcome<CanonicalComposition>, EngineError> {
    composition_program(program)?;
    times::required(program.profile().url().as_str(), document)?;
    let latest = times::latest(program.profile().url().as_str(), document)?;
    let mut run = Run::inbound(program, table, index, seams, context, document);
    if let Some(ref latest) = latest {
        run.note_latest(latest);
    }
    let filled_with = latest.map_or(defaults.start_time.as_str(), |latest| latest.time);
    run.whole_program()?;
    run.settle()?;
    let mut defaulted = run.apply_defaults(defaults, filled_with)?;
    let unplaced = run.place_facility(defaults, &mut defaulted)?;
    if let Some(origin) = defaults.origin() {
        run.families.extend(family::feeder_audit(
            index.root(),
            origin,
            defaults.start_time.as_str(),
            &defaulted,
            defaults.facility.as_ref().filter(|_| unplaced),
        ));
    }
    if defaults.origin().is_none() {
        run.lose_worded_times();
    }
    let (values, routed) = run.node_values()?;
    let part = program.inbound_root().node().filter(|_| defaults.part);
    let built = part
        .map(|root| index.node_by_flat_id(root))
        .transpose()
        .and_then(|part| {
            index.build_filled(
                &values,
                part,
                filled_with,
                defaults.origin().map(|origin| Handling {
                    system_id: origin.system_id(),
                    at: defaults.start_time.as_str(),
                }),
                |draft| run.declare_times(draft, &mut defaulted),
            )
        })
        .map_err(|source| EngineError::Build {
            source: Box::new(source),
        })?;
    let built = run.amend_intervals(built)?;
    run.carried_whole(&built, &routed)?;
    let reached = run.reached(&built)?;
    let (arrived, displaced) = run.arrivals.held(run.written.iter().flat_map(|written| {
        let place = || Place::new(written.flat_id.clone(), written.positions.clone());
        written.from.iter().map(move |&at| (at, place()))
    }));
    times::own(document, &arrived, &displaced)?;
    Ok(Outcome::new(built, run.warnings)
        .with_consumed(run.consumed)
        .with_subject(run.subject)
        .with_reads(run.reads)
        .with_arrived(arrived)
        .with_displaced(displaced)
        .with_reached(reached))
}

/// Runs `program` over a composition, producing a FHIR resource.
///
/// The run maps the first occurrence of the context's start archetype, the
/// roots taken in template order ([`Program::roots`]). When the composition
/// holds it more than once, the further occurrences are
/// declared as [`crate::engine::outcome::Loss::UnmappedOccurrences`], never
/// mixed into the resource; [`to_fhir_each`] maps every occurrence on its own.
/// An occurrence about somebody else than the patient is passed over and
/// declared as [`crate::engine::outcome::Loss::AnotherSubject`].
/// A time or a composer the composition names as filled is no value of it
/// ([`CanonicalComposition::shown`]), so no element states it.
///
/// `seams` carries what the run calls out to: the `mappingCode` registry and
/// the sink that assigns the id of every resource a `reference` mapping or a
/// `hierarchy.split` creates. Those resources travel as
/// [`Outcome::created`]. A `conceptmap` translates the code the composition
/// holds through the seams' terminology server. `context` carries the per-call values a `manual`
/// path reads through `$context`; pass [`CallContext::new`] when the caller
/// supplied none.
///
/// # Errors
///
/// Returns [`EngineError::NotApplicable`] when the program's own
/// `openehrCondition` does not hold over the composition,
/// [`EngineError::AnotherSubject`] when every occurrence is about somebody
/// else, [`EngineError::NoSubject`] for an entry that names no subject,
/// [`EngineError::Invariant`] when the produced resource or one it created
/// breaks a constraint [`crate::engine::invariant::check`] holds it to, and
/// [`EngineError`]
/// for any element the program cannot map.
pub fn to_fhir<T: Table + ?Sized>(
    program: &Program,
    table: &T,
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
    seams: &Seams<'_>,
    context: &CallContext,
) -> Result<Outcome<Value>, EngineError> {
    composition_program(program)?;
    let others = Others::of(program.context().as_str(), index, composition)?;
    let mut instances = Vec::new();
    let mut left_out = 0_usize;
    for (place, root, instance) in occurrence::root_instances(program, index, composition)? {
        if occurrence::entry_path(program, root, index, composition, &instance)?.is_none() {
            continue;
        }
        if occurrence::about_another(root, &others, &instance) {
            left_out = left_out.saturating_add(1);
        } else {
            instances.push((place, root, instance));
        }
    }
    if instances.is_empty() && left_out > 0 {
        return Err(EngineError::AnotherSubject {
            context: String::from(program.context().as_str()),
        });
    }
    let (root, first) = instances.first().map_or(
        (program.first_root(), Vec::new()),
        |&(_, root, ref first)| (root, first.clone()),
    );
    let mut outcome = read_out(
        program,
        root,
        table,
        index,
        &composition.shown(),
        Some(composition),
        seams,
        context,
        &first,
    )?;
    let further = instances.len().saturating_sub(1);
    if further > 0 {
        outcome.warn(Warning::new(
            crate::engine::outcome::Loss::UnmappedOccurrences {
                archetype: start_archetype(program),
                count: further,
            },
            Location::default(),
        ));
    }
    if left_out > 0 {
        outcome.warn(left_out_of(program, left_out));
    }
    times::unknown(&mut outcome, composition);
    Ok(outcome)
}

/// Returns the loss of the `count` occurrences of the start archetype that are
/// about somebody else than the patient.
pub(crate) fn left_out_of(program: &Program, count: usize) -> Warning {
    Warning::new(
        crate::engine::outcome::Loss::AnotherSubject {
            archetype: start_archetype(program),
            count,
        },
        Location::default(),
    )
}

/// One occurrence of a context's start archetype, run on its own by
/// [`to_fhir_each`].
#[derive(Debug)]
pub enum Each {
    /// The occurrence mapped to a resource.
    Mapped {
        /// The 1-based instance of each repeating axis down to the start
        /// archetype.
        occurrence: Vec<u32>,
        /// What names the occurrence in the composition
        /// ([`occurrence::StartOccurrence::name`]), the entry path its
        /// deterministic id derives from
        /// ([`crate::engine::identity::deterministic_id`]).
        path: String,
        /// The resource and what its run declared.
        outcome: Box<Outcome<Value>>,
    },
    /// The occurrence is about somebody else than the patient, so no resource
    /// comes of it.
    AnotherSubject {
        /// The 1-based instance of each repeating axis down to the start
        /// archetype.
        occurrence: Vec<u32>,
        /// The path that names the occurrence in the composition.
        path: String,
    },
    /// The context's `openehrCondition` does not hold at the occurrence.
    NotApplicable {
        /// The 1-based instance of each repeating axis down to the start
        /// archetype.
        occurrence: Vec<u32>,
        /// The path that names the occurrence in the composition.
        path: String,
    },
}

/// Runs `program` once per occurrence of its start archetype in a
/// composition, producing one resource per occurrence.
///
/// Each run reads its own occurrence's subtree alone, the start archetype's
/// axes pinned to it the way a `hierarchy.split` pins its node
/// (`types-of-mappings/concept-type/HierarchyMappings.adoc`, §split), and the
/// context's `openehrCondition` is evaluated at that occurrence, so one
/// occurrence may map while another is not applicable. FHIRconnect v1.0.0
/// does not say how a context binds to a start archetype a composition holds
/// more than once, or to one the template carries at several nodes: no
/// specification governs this, our own design. The occurrences come root by
/// root in template order ([`Program::roots`]), each root's in document
/// order, and each runs the mappings compiled against its own root. A
/// composition that holds no occurrence answers an empty list.
///
/// # Errors
///
/// [`EngineError`] for any element one occurrence cannot map, and the
/// [`EngineError::Invariant`] of a resource that breaks a constraint; a
/// condition that does not hold is [`Each::NotApplicable`] and an occurrence
/// about somebody else [`Each::AnotherSubject`], never an error.
pub fn to_fhir_each<T: Table + ?Sized>(
    program: &Program,
    table: &T,
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
    seams: &Seams<'_>,
    context: &CallContext,
) -> Result<Vec<Each>, EngineError> {
    composition_program(program)?;
    let names = occurrence::names(program, index, composition)?;
    let mut each = Vec::new();
    for (_, root, instance) in occurrence::root_instances(program, index, composition)? {
        let occurrence: Vec<u32> = instance.iter().map(|position| position.get()).collect();
        // NOTE: an instance of the axes that holds no start archetype root is
        // no occurrence of it, a legitimate absence; no specification governs
        // this, our own design.
        let Some((path, pointer)) =
            occurrence::entry_path(program, root, index, composition, &instance)?
        else {
            continue;
        };
        let path = names.at(&pointer).map_or(path, identified::Name::as_path);
        match read_out(
            program,
            root,
            table,
            index,
            &composition.shown(),
            Some(composition),
            seams,
            context,
            &instance,
        ) {
            Ok(mut outcome) => {
                times::unknown(&mut outcome, composition);
                each.push(Each::Mapped {
                    occurrence,
                    path,
                    outcome: Box::new(outcome),
                });
            }
            Err(EngineError::NotApplicable { .. }) => {
                each.push(Each::NotApplicable { occurrence, path });
            }
            Err(EngineError::AnotherSubject { .. }) => {
                each.push(Each::AnotherSubject { occurrence, path });
            }
            Err(error) => return Err(error),
        }
    }
    Ok(each)
}

/// Returns the archetype id the context's start model mapping declares.
pub(crate) fn start_archetype(program: &Program) -> String {
    program
        .models()
        .iter()
        .find(|model| model.name() == program.start())
        .and_then(|model| model.archetype())
        .map_or_default(ToString::to_string)
}

/// Runs `program` over a canonical document, a composition or a party,
/// producing a FHIR resource, with the start archetype's axes pinned to
/// `instance` when it names one.
#[expect(
    clippy::too_many_arguments,
    reason = "the three composition entry points and the party one share this one run"
)]
fn read_out<T: Table + ?Sized>(
    program: &Program,
    root: &Root,
    table: &T,
    index: &WebTemplateIndex,
    document: &dyn CanonicalDocument,
    composition: Option<&CanonicalComposition>,
    seams: &Seams<'_>,
    context: &CallContext,
    instance: &[RmPosition],
) -> Result<Outcome<Value>, EngineError> {
    let mut run = Run::new(
        program,
        root,
        table,
        index,
        Direction::OpenehrToFhir,
        *seams,
        context,
        empty_resource(program.resource().as_str()),
        Some(document),
    );
    run.pin_root(instance);
    if let Some(composition) = composition {
        run.others = Others::of(program.context().as_str(), index, composition)?;
        if occurrence::about_another(root, &run.others, instance) {
            return Err(EngineError::AnotherSubject {
                context: String::from(program.context().as_str()),
            });
        }
    }
    run.stand_at_start(instance)?;
    run.whole_program()?;
    if let Some(composition) = composition {
        if let Some(node) = root.node() {
            run.warnings.extend(run.others.losses(node));
        }
        let read = unread::Read {
            nodes: run.carried.take(),
            whole: run.whole.take(),
        };
        let unread = unread::unread(
            (program, root),
            index,
            composition,
            instance,
            &read,
            &run.others,
        )?;
        // NOTE: no specification governs this: our own design, an element a warning of the run
        // already names (a mapping it skipped) is declared once.
        let named: std::collections::BTreeSet<String> = run
            .warnings
            .iter()
            .filter_map(|warning| warning.location().openehr().map(String::from))
            .collect();
        run.warnings.extend(unread.into_iter().filter(|warning| {
            warning
                .location()
                .openehr()
                .is_none_or(|path| !named.contains(path))
        }));
    }
    let created = core::mem::take(&mut run.created);
    for document in core::iter::once(&run.fhir).chain(&created) {
        invariant::check(document).map_err(|breach| EngineError::Invariant {
            context: String::from(program.context().as_str()),
            breach,
        })?;
    }
    Ok(Outcome::new(run.fhir, run.warnings).with_created(created))
}

/// Refuses a party program at an entry point that runs over a composition.
///
/// A party program reads and builds a `PARTY`, and the composition builder
/// applies the composition defaults and the `ctx/` vocabulary, so a party
/// program never reaches it; it runs through [`party::to_party`] and
/// [`party::from_party`]. No specification governs this: our own design.
fn composition_program(program: &Program) -> Result<(), EngineError> {
    match program.party() {
        Some(party) => Err(EngineError::PartyProgram {
            context: String::from(program.context().as_str()),
            party,
        }),
        None => Ok(()),
    }
}

/// Returns a resource of `resource_type` that holds nothing else yet.
fn empty_resource(resource_type: &str) -> Value {
    let mut resource = Object::new();
    resource.insert(
        String::from("resourceType"),
        Value::String(String::from(resource_type)),
    );
    Value::Object(resource)
}

/// One run of one program, in one direction.
struct Run<'a, T: Table + ?Sized> {
    program: &'a Program,
    /// The root of the program the run reads or writes under.
    root: &'a Root,
    table: &'a T,
    index: &'a WebTemplateIndex,
    direction: Direction,
    seams: Seams<'a>,
    context: &'a CallContext,
    warnings: Vec<Warning>,
    /// The FHIR document the mappings read or write: the run's own resource,
    /// or the referenced or created one a nested run swapped in.
    fhir: Value,
    composition: Option<&'a dyn CanonicalDocument>,
    written: Vec<Written>,
    families: Vec<NodeValue>,
    /// The times of an entry a mapping stated: the entry, its instance and the
    /// attribute below it.
    entry_times: Vec<(FlatId, Vec<RmPosition>, String)>,
    /// The mandatory times the document states in a type no mapping read.
    unread_times: Vec<FlatId>,
    /// The mandatory times the document states in words.
    worded_times: Vec<times::Worded>,
    /// The times of the actions the document states a start and no end of.
    begun_times: Vec<times::Begun>,
    /// Where the record holds several values of an `Observation` that gives one.
    several_values: Vec<Binding>,
    /// Whether a mapping wrote `EVENT_CONTEXT.health_care_facility`.
    facility_written: bool,
    /// The defaults the run writes as `ctx/` keys.
    context_keys: Vec<NodeValue>,
    /// The values the built composition must carry at the nodes a `ctx/`
    /// default sets, where the key holds less than the value.
    expected: Vec<Routed>,
    counters: BTreeMap<(String, String), usize>,
    chain: Vec<String>,
    /// The references the current reference chain entered, outermost first.
    references: Vec<String>,
    /// The `ehr:` URI a resource-side `link` named for the resource the
    /// innermost `reference` mapping creates going out of openEHR.
    linked_to: Option<String>,
    /// The documents the current reference chain left, outermost first, so
    /// the frame at index `n` is the document of level `n`.
    frames: Vec<Frame>,
    /// The resources the run created beside its own.
    created: Vec<Value>,
    /// The literal references a `slotContext` consumed.
    consumed: Vec<String>,
    /// The instance a `hierarchy.split` fixes for each openEHR axis it pins.
    pins: Vec<(FlatId, RmPosition)>,
    /// The entries about somebody else, which no mapping reads.
    others: Others,
    /// The part of an entry the run makes a resource of now, when the entry has
    /// several.
    part: Option<parts::Part>,
    /// The names of the analytes and specimens the occurrence of the start
    /// archetype holds, read the first time a resource is made of one.
    identified: core::cell::OnceCell<identified::Names>,
    /// The FHIR element a split out of FHIR fixes, as its repeating axes and
    /// its occurrence.
    fhir_pin: Option<(Vec<String>, Occurrence)>,
    /// The concept each distinct code translated to, so the seam is asked
    /// once per code in a run.
    translations: BTreeMap<translate::TranslationKey, Option<Coding>>,
    /// The identifiers a `mappingCode` function offered as the subject of the EHR.
    subject: Vec<SubjectIdentifier>,
    /// The interval events the run wrote, set on the built composition.
    intervals: Vec<event::Interval>,
    /// The FHIR elements the run read going into openEHR.
    reads: Vec<Location>,
    /// The FHIR elements what the run wrote came from.
    arrivals: Arrivals,
    /// Where each reference of the run was entered.
    entered: Vec<Entered>,
    /// The template node instances whose value the run read going out of
    /// openEHR.
    carried: core::cell::RefCell<std::collections::BTreeSet<unread::Instance>>,
    /// The cluster instances a `mappingCode` function read with all they hold.
    whole: core::cell::RefCell<Vec<unread::Instance>>,
    /// What the elements of the resource stated so far for each node a
    /// function writes above the node its mapping names.
    shared: Vec<programmed::Shared>,
}

impl<T: Table + ?Sized> Run<'_, T> {
    /// Pins each repeating axis of the run's root to its place in `instance`.
    fn pin_root(&mut self, instance: &[RmPosition]) {
        self.pins = self
            .root
            .axes()
            .iter()
            .cloned()
            .zip(instance.iter().copied())
            .collect();
    }

    /// Runs the whole program from its start, once the program's own
    /// condition admits the input.
    fn whole_program(&mut self) -> Result<(), EngineError> {
        self.admits_context()?;
        let program = self.program;
        let root = self.root;
        self.split_or_run(
            root.mappings(),
            root.hierarchy(program.start()),
            program.start().as_str(),
            &Binding::default(),
        )
    }
}

impl<'a, T: Table + ?Sized> Run<'a, T> {
    /// Creates a run with nothing written yet.
    #[expect(
        clippy::too_many_arguments,
        reason = "a run is assembled once per entry point from exactly the inputs the two entry points take"
    )]
    fn new(
        program: &'a Program,
        root: &'a Root,
        table: &'a T,
        index: &'a WebTemplateIndex,
        direction: Direction,
        seams: Seams<'a>,
        context: &'a CallContext,
        fhir: Value,
        composition: Option<&'a dyn CanonicalDocument>,
    ) -> Self {
        Self {
            program,
            root,
            table,
            index,
            direction,
            seams,
            context,
            warnings: Vec::new(),
            fhir,
            composition,
            written: Vec::new(),
            families: Vec::new(),
            entry_times: Vec::new(),
            unread_times: Vec::new(),
            worded_times: Vec::new(),
            begun_times: Vec::new(),
            several_values: Vec::new(),
            facility_written: false,
            context_keys: Vec::new(),
            expected: Vec::new(),
            counters: BTreeMap::new(),
            chain: Vec::new(),
            references: Vec::new(),
            linked_to: None,
            frames: Vec::new(),
            created: Vec::new(),
            consumed: Vec::new(),
            pins: Vec::new(),
            others: Others::default(),
            fhir_pin: None,
            part: None,
            identified: core::cell::OnceCell::new(),
            translations: BTreeMap::new(),
            subject: Vec::new(),
            intervals: Vec::new(),
            reads: Vec::new(),
            arrivals: Arrivals::default(),
            entered: Vec::new(),
            carried: core::cell::RefCell::default(),
            whole: core::cell::RefCell::default(),
            shared: Vec::new(),
        }
    }

    /// Creates a run from a FHIR resource into openEHR, the start
    /// archetype's axes bound to its first instance.
    fn inbound(
        program: &'a Program,
        table: &'a T,
        index: &'a WebTemplateIndex,
        seams: &Seams<'a>,
        context: &'a CallContext,
        document: &Value,
    ) -> Self {
        let root = program.inbound_root();
        let mut run = Self::new(
            program,
            root,
            table,
            index,
            Direction::FhirToOpenehr,
            *seams,
            context,
            document.clone(),
            None,
        );
        // NOTE: basics/Variables.adoc, `$archetype` is the root as `$resource` is, so one
        // resource maps into one instance of the start archetype and its axes are bound.
        run.pins = root
            .axes()
            .iter()
            .map(|axis| (axis.clone(), RmPosition::first()))
            .collect();
        run
    }
}

/// Returns the archetype path of an openEHR target: its node's `aqlPath` with
/// the attribute tail appended.
///
/// The `aqlPath` carries the node ids and the names the template gives the
/// node, so the path holds no value of the composition.
fn openehr_path(target: &OpenehrTarget) -> String {
    let mut path = String::from(target.node().aql_path().as_str());
    for segment in &target.tail().segments {
        path.push('/');
        path.push_str(segment.attribute.as_str());
    }
    if path.is_empty() {
        path.push('/');
    }
    path
}

/// A value written at a composition attribute the FLAT builder sets from the
/// context vocabulary, beside the node it belongs to.
type Routed = (FlatId, RmValue);
