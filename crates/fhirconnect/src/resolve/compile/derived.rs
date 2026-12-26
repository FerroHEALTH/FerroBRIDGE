// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The pair a mapping with no `type` converts through.

use core::str::FromStr;

use fhir_types::schema::Kind;
use fhir_types::schema::ValueKind;
use openehr_mapping_core::diagnostic::Diagnostic;
use openehr_mapping_core::diagnostic::ModelPath;
use openehr_mapping_core::index::ResolvedNode;
use openehr_mapping_core::position::Position;
use openehr_rm::v1_2::model;
use openehr_rm::v1_2::paths::PathSegment;
use openehr_rm::v1_2::paths::Predicate;
use openehr_rm::v1_2::paths::RmPath;

use crate::model::ast::ModelMappingFile;
use crate::model::ast::keyword::Direction;
use crate::resolve::derive;
use crate::resolve::error::ResolveCode;
use crate::resolve::extensions::diagnostic;
use crate::resolve::program::mapping::Alternative;
use crate::resolve::program::mapping::Derived;
use crate::resolve::program::mapping::EventTime;
use crate::resolve::program::mapping::Pairing;
use crate::resolve::program::target::FhirTarget;
use crate::resolve::program::target::OpenehrTarget;
use crate::tree::element;
use crate::tree::element::Location;
use crate::tree::element::Move;
use crate::tree::path::FhirPath;

use crate::resolve::compile::Compiler;
use crate::resolve::compile::Derivation;
use crate::resolve::compile::openehr::occurrences;

/// The two resolved sides of a mapping with no `type` key, as its conversion
/// is derived from them.
#[derive(Debug, Clone, Copy)]
struct Sides<'target> {
    fhir: &'target FhirTarget,
    openehr: &'target OpenehrTarget,
    direction: Option<Direction>,
    children: bool,
}

/// The FHIR type every extension is (<https://hl7.org/fhir/R4/extensibility.html>).
const EXTENSION_TYPE: &str = "Extension";

/// The element of an extension that carries its value, `Extension.value[x]`.
const EXTENSION_VALUE: &str = "value";

/// The reference-model class of a leaf of an item structure, whose `value`
/// holds one data value (openEHR RM, the data structures `ELEMENT` class).
const ELEMENT: &str = "ELEMENT";

/// The abstract class of an event of a history (openEHR RM, the data
/// structures `EVENT` class).
const EVENT: &str = "EVENT";

/// The event a point in time makes (RM data structures, `POINT_EVENT`).
const POINT_EVENT: &str = "POINT_EVENT";

/// The event a period makes (RM data structures, `INTERVAL_EVENT`).
const INTERVAL_EVENT: &str = "INTERVAL_EVENT";

/// The attribute of an event that carries its time (RM `EVENT.time`).
const TIME: &str = "time";

/// The class of the value an event's `time` holds (RM `EVENT.time`).
const DV_DATE_TIME: &str = "DV_DATE_TIME";

/// The class of a coded text.
const CODED_TEXT: &str = "DV_CODED_TEXT";

/// The class of a free text.
const TEXT: &str = "DV_TEXT";

/// The FHIR type a `POINT_EVENT` is written as.
const DATE_TIME: &str = "dateTime";

/// The FHIR type an `INTERVAL_EVENT` is written as.
const PERIOD: &str = "Period";

/// The FHIR types `EVENT.adoc` pairs with a `POINT_EVENT` besides `dateTime`,
/// which go in and have no event class to come out as.
const POINT_CODES: &[&str] = &["instant", "date", "time"];

impl<'a> Compiler<'a> {
    /// Derives what the data-type cell of a mapping converts, when the
    /// mapping leaves it to the compiler.
    ///
    /// A plain value mapping with no `type` key derives its pair from its two
    /// sides, and a mapping whose `type` key names the type of a choice element
    /// no filter resolved takes that alternative. Every other mapping carries
    /// what it wrote.
    pub(super) fn derived_of(
        &mut self,
        file: &'a ModelMappingFile,
        derivation: &Derivation<'_>,
        position: Position,
        path: &ModelPath,
    ) -> Option<Derived> {
        let fhir = derivation.fhir?;
        match (derivation.openehr, derivation.data_type) {
            (Some(openehr), None) if derivation.plain => self.derive(
                file,
                Sides {
                    fhir,
                    openehr,
                    direction: derivation.direction,
                    children: derivation.children,
                },
                position,
                path,
            ),
            (_, Some(data_type))
                if derivation.plain
                    && matches!(*fhir.resolved().location(), Location::Choice(_)) =>
            {
                let code = derive::declared(data_type)?;
                self.declared_alternative(file, fhir, code, position, path)
            }
            _ => None,
        }
    }

    /// Derives the conversion of a mapping with no `type` key from its two
    /// resolved sides.
    ///
    /// A structural node anchors the children and converts nothing, as the
    /// `type: NONE` of `types-of-mappings/concept-type/FollowedBy.adoc` does,
    /// and one with no child writes nothing, which is refused. A choice
    /// element, and an `Extension` against a data value, read the alternative
    /// the document carries and write the first pair of the node's class the
    /// choice admits (`crate::resolve::derive`).
    fn derive(
        &mut self,
        file: &'a ModelMappingFile,
        sides: Sides<'_>,
        position: Position,
        path: &ModelPath,
    ) -> Option<Derived> {
        let owner = file.header().name().value();
        let Sides {
            fhir,
            openehr,
            direction,
            children,
        } = sides;
        let class = openehr.leaf_class().unwrap_or(openehr.node().rm_type());
        // NOTE: DV_QUANTITY.adoc §Range maps a range other than the normal one to the
        // `other_reference_ranges` List, whose elements only a mapping's children can fill.
        if openehr.ends_on_list() {
            return children.then_some(Derived::Anchor);
        }
        if model::is_a(class, derive::STRUCTURAL) {
            if let Some(event) = self.event_time(file, fhir, openehr, position, path) {
                return Some(event);
            }
            if let Some(polymorphic) = self.element_choice(file, fhir, openehr, position, path) {
                return Some(polymorphic);
            }
            if let Some(value) = self.element_value(fhir, openehr) {
                return Some(value);
            }
            if children {
                return Some(Derived::Anchor);
            }
            // NOTE: no specification governs this: our own design, the mapping is kept
            // with no derived pair so a run that carries its element refuses with no cell.
            self.diagnostics.push(
                Diagnostic::warning(
                    file.file().to_path_buf(),
                    ResolveCode::AnchorWithoutChildren.into(),
                    format!(
                        "`{}` names the {class} node `{}`, which holds other nodes, and no \
                         `type` or child says what to write into it, so a run that carries \
                         the element refuses",
                        fhir.expression(),
                        openehr.path()
                    ),
                )
                .with_position(position)
                .with_mapping_name(owner.clone())
                .with_model_path(path.clone()),
            );
            return None;
        }
        let read = match *fhir.resolved().location() {
            Location::Choice(_) => fhir.clone(),
            Location::Complex(schema)
                if schema.name == EXTENSION_TYPE && !derive::pairs(class).is_empty() =>
            {
                self.derived_target(file, fhir, EXTENSION_VALUE, position, path)?
            }
            Location::Complex(_) | Location::Primitive(_) | Location::Attribute => {
                return self.element_pair(file, sides, class, position, path);
            }
            Location::Resource
                if openehr.leaf_class().is_none() && !derive::pairs(class).is_empty() =>
            {
                let resource = fhir.resolved().leaf();
                self.unpaired(file, (fhir, openehr), class, resource, position, path);
                return None;
            }
            Location::PrimitiveElement | Location::Resource | Location::Deferred => return None,
        };
        if direction == Some(Direction::FhirToOpenehr) {
            return Some(Derived::Choice { read, write: None });
        }
        let variants = match read.resolved().moves().last() {
            Some(Move::Choice { schema, .. }) => match schema.kind {
                Kind::Choice(variants) => variants,
                _ => &[],
            },
            _ => &[],
        };
        let Some(suffix) = derive::alternative(class, variants) else {
            self.diagnostics.push(diagnostic(
                file.file(),
                owner,
                ResolveCode::UnderivedAlternative,
                position,
                path,
                format!(
                    "`{}` is written from the {class} node `{}`, and the choice admits none of \
                     the types {class} pairs with ({}); a `type` or an `as()` says which to write",
                    read.resolved().leaf(),
                    openehr.path(),
                    derive::pairs(class).join(", ")
                ),
            ));
            return None;
        };
        let written = self.derived_target(file, &read, &format!("as({suffix})"), position, path)?;
        let code = written.resolved().type_code().unwrap_or(suffix);
        Some(Derived::Choice {
            read,
            write: Some(Alternative::new(code, written)),
        })
    }

    /// Derives the pair of an element that is no choice and no extension,
    /// refusing one no page of the data-type chapter pairs with `class`.
    fn element_pair(
        &mut self,
        file: &'a ModelMappingFile,
        sides: Sides<'_>,
        class: &str,
        position: Position,
        path: &ModelPath,
    ) -> Option<Derived> {
        let Sides {
            fhir,
            openehr,
            direction,
            ..
        } = sides;
        let code = fhir.resolved().type_code()?;
        let text = matches!(
            *fhir.resolved().location(),
            Location::Primitive(ValueKind::Text) | Location::Attribute
        );
        let pair = derive::element(class, code, text);
        // NOTE: openEHR RM data_types §DV_CODED_TEXT makes `defining_code` mandatory, so a plain text
        // is a DV_TEXT, which a coded node that takes one holds too; it only ever comes in.
        if direction == Some(Direction::FhirToOpenehr)
            && derive::pairs(TEXT).contains(&pair)
            && !derive::pairs(class).contains(&pair)
            && self.takes_text(openehr)
        {
            return Some(Derived::Element(pair));
        }
        if openehr.leaf_class().is_none()
            && !derive::pairs(class).is_empty()
            && !derive::pairs_in(class, pair, direction)
        {
            self.unpaired(file, (fhir, openehr), class, code, position, path);
            return None;
        }
        Some(Derived::Element(pair))
    }

    /// Whether the coded text node `openehr` names holds a `DV_TEXT` as well:
    /// its value set is open (Simplified Formats, §Open Value-Sets), or the
    /// element has a text beside it.
    fn takes_text(&self, openehr: &OpenehrTarget) -> bool {
        let node = openehr.node();
        openehr.leaf_class().is_none()
            && node.rm_type() == CODED_TEXT
            && (node.list_open()
                || self
                    .template
                    .all_at_rm_path(node.rm_path())
                    .into_iter()
                    .any(|other| other.rm_type() == TEXT))
    }

    /// Refuses a mapping whose openEHR `class` and FHIR `named` type no page
    /// of the data-type chapter pairs
    /// (`docs/specs/fhirconnect/modules/ROOT/pages/types-of-mappings/data-type/`),
    /// so it fails at load and never on the run that first carries it.
    fn unpaired(
        &mut self,
        file: &'a ModelMappingFile,
        (fhir, openehr): (&FhirTarget, &OpenehrTarget),
        class: &str,
        named: &str,
        position: Position,
        path: &ModelPath,
    ) {
        self.diagnostics.push(diagnostic(
            file.file(),
            file.header().name().value(),
            ResolveCode::UnpairedTypes,
            position,
            path,
            format!(
                "`{}` ({named}) is mapped onto the {class} node `{}`, and the data-type chapter \
                 pairs {class} only with {}; a `manual`, a `mappingCode` or a path to a paired \
                 element says how to carry it",
                fhir.expression(),
                openehr.path(),
                derive::pairs(class).join(", ")
            ),
        ));
    }

    /// Returns the value alternative of a polymorphic `ELEMENT` the FHIR element
    /// converts into with its FHIR type, when the node is one and an alternative
    /// pairs.
    ///
    /// The Web Template gives each data type an `ELEMENT` admits a child node
    /// of its own, so the node holds other nodes; `FollowedBy.adoc` runs the
    /// children after the parent "has been executed", so the parent converts
    /// its own value first. A class that pairs with the FHIR type itself
    /// outranks one reached through the text fallback of [`derive::element`]:
    /// `types-of-mappings/data-type/DV_DATE_TIME.adoc` §`DateTime` pairs
    /// `dateTime` with `DV_DATE_TIME`, while `DV_TEXT.adoc` §`String` pairs only
    /// `string`. Among the rest the alternative is the one whose class pairs
    /// with the FHIR type earliest in [`derive::PAIRS`], the first in template
    /// order on a tie (no specification governs the tie-break: our own design).
    pub(super) fn value_alternative(
        &self,
        fhir: &FhirTarget,
        openehr: &OpenehrTarget,
    ) -> Option<(&'a ResolvedNode, &'static str)> {
        if openehr.node().rm_type() != ELEMENT || !openehr.tail().segments.is_empty() {
            return None;
        }
        let location = fhir.resolved().location();
        let text = match *location {
            Location::Primitive(ValueKind::Text) | Location::Attribute => true,
            Location::Complex(_) | Location::Primitive(_) => false,
            Location::Choice(_)
            | Location::PrimitiveElement
            | Location::Resource
            | Location::Deferred => return None,
        };
        let code = fhir.resolved().type_code()?;
        let mut chosen: Option<((bool, usize), &'a ResolvedNode, &'static str)> = None;
        for flat_id in openehr.node().children() {
            let Ok(child) = self.template.node_by_flat_id(flat_id) else {
                continue;
            };
            let class = child.rm_type();
            let pair = derive::element(class, code, text);
            let Some(rank) = derive::pairs(class)
                .iter()
                .position(|&paired| paired == pair)
            else {
                continue;
            };
            let key = (pair != code, rank);
            if chosen.is_none_or(|(best, _, _)| key < best) {
                chosen = Some((key, child, pair));
            }
        }
        chosen.map(|(_, child, pair)| (child, pair))
    }

    /// Returns the conversion of the FHIR element into the value alternative of a
    /// polymorphic `ELEMENT` that [`Self::value_alternative`] chooses.
    fn element_value(&self, fhir: &FhirTarget, openehr: &OpenehrTarget) -> Option<Derived> {
        let (child, pair) = self.value_alternative(fhir, openehr)?;
        // NOTE: openEHR RM data_structures §ELEMENT: `value` holds one data value, so the
        // alternative repeats exactly where the `ELEMENT` does and takes its axes.
        let target = OpenehrTarget::new(
            child.rm_path().clone(),
            child.clone(),
            openehr.tail().clone(),
            openehr.occurrences().to_vec(),
        );
        Some(Derived::Value { code: pair, target })
    }

    /// Returns the event time a FHIR time maps onto an `EVENT` node as, when
    /// the node is one and the FHIR element is a time, a `Period` or a choice
    /// admitting either.
    ///
    /// `types-of-mappings/data-type/EVENT.adoc` §`POINT_EVENT` and
    /// `INTERVAL_EVENT` pairs `time`, `date`, `dateTime` and `instant` with a
    /// `POINT_EVENT` and `Period` with an `INTERVAL_EVENT`. Coming out a
    /// `POINT_EVENT` is written as `dateTime` and an `INTERVAL_EVENT` as
    /// `Period`, and a node the template narrows to one class takes only its
    /// own (no specification governs which alternative is written: our own
    /// design). A single `EVENT` the Web Template collapses into its
    /// `OBSERVATION` is named as the `OBSERVATION` node with the tail down to
    /// the event, and its `time` is the leaf the template keeps at the event's
    /// path (Simplified Formats master04 §"Conditionally Collapsed Wrapper
    /// Types").
    fn event_time(
        &mut self,
        file: &'a ModelMappingFile,
        fhir: &FhirTarget,
        openehr: &OpenehrTarget,
        position: Position,
        path: &ModelPath,
    ) -> Option<Derived> {
        let folded = !openehr.tail().segments.is_empty();
        let class = if folded {
            openehr.leaf_class()?
        } else {
            openehr.node().rm_type()
        };
        if !model::is_a(class, EVENT) {
            return None;
        }
        let points = model::is_a(POINT_EVENT, class);
        let intervals = model::is_a(INTERVAL_EVENT, class);
        let time = if folded {
            self.folded_event_time_node(openehr)?
        } else {
            self.event_time_node(openehr)?
        };
        let (point, interval) = match *fhir.resolved().location() {
            Location::Choice(_) => {
                let variants = match fhir.resolved().moves().last() {
                    Some(Move::Choice { schema, .. }) => match schema.kind {
                        Kind::Choice(variants) => variants,
                        _ => &[],
                    },
                    _ => &[],
                };
                let point = derive::suffix_of(DATE_TIME, variants).filter(|_| points);
                let interval = derive::suffix_of(PERIOD, variants).filter(|_| intervals);
                if point.is_none() && interval.is_none() {
                    return None;
                }
                let mut written = |suffix: Option<&str>| match suffix {
                    Some(suffix) => self
                        .derived_target(file, fhir, &format!("as({suffix})"), position, path)
                        .map(Some),
                    None => Some(None),
                };
                (written(point)?, written(interval)?)
            }
            Location::Complex(_) | Location::Primitive(_) => match fhir.resolved().type_code()? {
                PERIOD if intervals => (None, Some(fhir.clone())),
                DATE_TIME if points => (Some(fhir.clone()), None),
                code if points && POINT_CODES.contains(&code) => (None, None),
                _ => return None,
            },
            Location::Attribute
            | Location::PrimitiveElement
            | Location::Resource
            | Location::Deferred => return None,
        };
        let event = EventTime::new(fhir.clone(), time, point, interval);
        Some(Derived::Event(Box::new(if folded {
            event.in_folded_event()
        } else {
            event
        })))
    }

    /// Returns the `time` leaf the template keeps at the path of a single
    /// `EVENT` it collapses into its `OBSERVATION`, with the leaf's axes.
    fn folded_event_time_node(&self, openehr: &OpenehrTarget) -> Option<OpenehrTarget> {
        let mut path = openehr.path().clone();
        path.segments.push(PathSegment {
            attribute: String::from(TIME),
            predicate: Predicate::default(),
            descendant: false,
        });
        // NOTE: a path the template does not carry names no folded event, so the mapping
        // keeps the anchor diagnostics of a structure.
        let reached = self.locate(&path, None).ok()?;
        if !reached.tail.segments.is_empty() || reached.node.rm_type() != DV_DATE_TIME {
            return None;
        }
        let axes = occurrences(self.template, reached.node).ok()?;
        let tail = RmPath {
            absolute: false,
            segments: Vec::new(),
        };
        Some(OpenehrTarget::new(path, reached.node.clone(), tail, axes))
    }

    /// Returns the `time` node of an `EVENT` node, with the event's axes.
    ///
    /// `EVENT.time` is 1..1 (openEHR RM data structures, the `EVENT` class), so
    /// the node repeats exactly where the event does.
    fn event_time_node(&self, openehr: &OpenehrTarget) -> Option<OpenehrTarget> {
        let child = openehr.node().children().iter().find_map(|flat_id| {
            self.template.node_by_flat_id(flat_id).ok().filter(|child| {
                child
                    .rm_path()
                    .segments
                    .last()
                    .is_some_and(|segment| segment.attribute == TIME)
            })
        })?;
        Some(OpenehrTarget::new(
            child.rm_path().clone(),
            child.clone(),
            openehr.tail().clone(),
            openehr.occurrences().to_vec(),
        ))
    }

    /// Returns the pairs a choice element converts through against a
    /// polymorphic `ELEMENT`, when the node is one and an alternative pairs.
    ///
    /// The Web Template gives each data type an `ELEMENT` admits a child node,
    /// and the data-type chapter pairs each class with FHIR types
    /// ([`derive::PAIRS`]), so every alternative of the choice that pairs with
    /// a child's class is kept, child by child in template order and each
    /// child's pairs in its page's order (no specification governs the order:
    /// our own design). The document's alternative or the composition's value
    /// node picks one at run time.
    fn element_choice(
        &mut self,
        file: &'a ModelMappingFile,
        fhir: &FhirTarget,
        openehr: &OpenehrTarget,
        position: Position,
        path: &ModelPath,
    ) -> Option<Derived> {
        if openehr.node().rm_type() != ELEMENT
            || !openehr.tail().segments.is_empty()
            || !matches!(*fhir.resolved().location(), Location::Choice(_))
        {
            return None;
        }
        let variants = match fhir.resolved().moves().last() {
            Some(Move::Choice { schema, .. }) => match schema.kind {
                Kind::Choice(variants) => variants,
                _ => &[],
            },
            _ => &[],
        };
        let mut pairings = Vec::new();
        for flat_id in openehr.node().children() {
            let Ok(child) = self.template.node_by_flat_id(flat_id) else {
                continue;
            };
            // NOTE: openEHR RM data_structures §ELEMENT: `value` holds one data value, so
            // each value alternative repeats exactly where the `ELEMENT` does.
            let target = OpenehrTarget::new(
                child.rm_path().clone(),
                child.clone(),
                openehr.tail().clone(),
                openehr.occurrences().to_vec(),
            );
            for (rank, code) in derive::pairs(child.rm_type()).iter().enumerate() {
                let Some(suffix) = derive::suffix_of(code, variants) else {
                    continue;
                };
                let written =
                    self.derived_target(file, fhir, &format!("as({suffix})"), position, path)?;
                let code = written.resolved().type_code().unwrap_or(code);
                pairings.push(Pairing::new(
                    Alternative::new(code, written),
                    suffix,
                    rank,
                    target.clone(),
                ));
            }
        }
        (!pairings.is_empty()).then(|| Derived::Polymorphic {
            read: fhir.clone(),
            pairings,
        })
    }

    /// Resolves the alternative of a choice element the `type` key names.
    ///
    /// The key names the FHIR type of the element, the Type ID column of the
    /// table in `types-of-mappings/data-type/data-mappings.adoc` §Deprecated, so
    /// on a choice it fixes the alternative both directions read and write.
    fn declared_alternative(
        &mut self,
        file: &'a ModelMappingFile,
        fhir: &FhirTarget,
        code: &'static str,
        position: Position,
        path: &ModelPath,
    ) -> Option<Derived> {
        let variants = match fhir.resolved().moves().last() {
            Some(Move::Choice { schema, .. }) => match schema.kind {
                Kind::Choice(variants) => variants,
                _ => &[],
            },
            _ => &[],
        };
        let Some(suffix) = derive::suffix_of(code, variants) else {
            self.diagnostics.push(diagnostic(
                file.file(),
                file.header().name().value(),
                ResolveCode::UnderivedAlternative,
                position,
                path,
                format!(
                    "the `type` of `{}` names {code}, which the choice `{}` does not admit",
                    fhir.expression(),
                    fhir.resolved().leaf()
                ),
            ));
            return None;
        };
        let written = self.derived_target(file, fhir, &format!("as({suffix})"), position, path)?;
        Some(Derived::Declared(Alternative::new(code, written)))
    }

    /// Resolves `target` extended by one step the compiler derived.
    ///
    /// The step is one the grammar admits below any element of the kind the
    /// target ends on, so a refusal is an element-table disagreement and is
    /// reported as one for a written path would be.
    fn derived_target(
        &mut self,
        file: &'a ModelMappingFile,
        target: &FhirTarget,
        step: &str,
        position: Position,
        path: &ModelPath,
    ) -> Option<FhirTarget> {
        let written = format!("{}.{step}", target.expression());
        let (code, reason) = match FhirPath::from_str(&written) {
            Ok(expression) => {
                match element::resolve(self.table, target.resolved().resource(), &expression) {
                    Ok(resolved) => {
                        return Some(
                            FhirTarget::new(expression, resolved).at_level(target.level()),
                        );
                    }
                    Err(error) => (ResolveCode::UnknownFhirElement, error.to_string()),
                }
            }
            Err(error) => (ResolveCode::MalformedFhirPath, error.to_string()),
        };
        self.diagnostics.push(diagnostic(
            file.file(),
            file.header().name().value(),
            code,
            position,
            path,
            format!("the derived `{written}` does not resolve: {reason}"),
        ));
        None
    }
}
