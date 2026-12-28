// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The data-type cell of one mapping, run over its input values.

use core::str::FromStr;
use std::borrow::Cow;

use fhir_types::codec::Value;
use openehr_mapping_core::composition::RmPosition;
use openehr_rm::v1_2::data_types::text::code_phrase::CodePhrase;

use crate::engine::cell;
use crate::engine::fhir::FhirKind;
use crate::engine::fhir::FhirValue;
use crate::engine::lens::Lens;
use crate::engine::lens::LensError;
use crate::engine::lens::null_flavour;
use crate::engine::lens::null_flavour::NullFlavour;
use crate::engine::lens::null_flavour::NullFlavourLens;
use crate::engine::lens::scalar;
use crate::engine::lens::scalar::IntegerLens;
use crate::engine::lens::scalar::RealLens;
use crate::engine::lens::term_mapping::Withheld;
use crate::engine::outcome::Loss;
use crate::engine::outcome::SkipReason;
use crate::engine::outcome::Warning;
use crate::engine::rm;
use crate::engine::rm::RmValue;
use crate::engine::rm::carried::Carried;
use crate::model::ast::keyword::Direction;
use crate::resolve::program::manual::Manual;
use crate::resolve::program::manual::ManualValue;
use crate::resolve::program::mapping::Alternative;
use crate::resolve::program::mapping::Derived;
use crate::resolve::program::mapping::Mapping;
use crate::resolve::program::target::FhirTarget;
use crate::resolve::program::target::OpenehrTarget;
use crate::tree::Occurrence;

use crate::tree::element::Move;
use crate::tree::element::Table;

use crate::engine::traverse::Binding;
use crate::engine::traverse::Held;
use crate::engine::traverse::Leaf;
use crate::engine::traverse::Run;
use crate::engine::traverse::Written;
use crate::engine::traverse::alone::LeftOut;
use crate::engine::traverse::alone::no_form;
use crate::engine::traverse::demographic::Shape;
use crate::engine::traverse::error::EngineError;
use crate::engine::traverse::place::rm_positions;
use crate::engine::traverse::tail::tail_segments;
use crate::engine::traverse::tail::unsupported_tail;
use crate::engine::traverse::translate::Output;

impl<T: Table + ?Sized> Run<'_, T> {
    /// Returns the text a `manual` path writes.
    ///
    /// A `$context` member is a per-call value the caller supplies, so a
    /// member this run does not carry is a refusal rather than an invented
    /// value (`basics/Variables.adoc`, §`$context`).
    pub(super) fn manual_text<'run>(
        &'run self,
        mapping: &Mapping,
        entry: &Manual,
        value: &'run ManualValue,
    ) -> Result<&'run str, EngineError> {
        match *value {
            ManualValue::Literal(ref text) => Ok(text.as_str()),
            ManualValue::Context(ref member) => {
                self.context
                    .member(member)
                    .ok_or_else(|| EngineError::ContextMember {
                        mapping: format!("{}.{}", mapping.name(), entry.name()),
                        member: member.clone(),
                    })
            }
        }
    }

    /// Runs the data-type cell of a plain `with` mapping, or only binds.
    pub(super) fn values(
        &mut self,
        mapping: &Mapping,
        parent: &Binding,
        inputs: &[Occurrence],
    ) -> Result<Vec<Binding>, EngineError> {
        let inputs = self.held_inputs(mapping, inputs)?;
        let inputs = inputs.as_ref();
        let bindings = self.bindings(mapping, parent, inputs)?;
        if !mapping.manual().is_empty() {
            // The instances run in the order they were sent, so of several onto one place the last
            // is the one kept, whichever row admits it.
            for binding in &bindings {
                for entry in mapping.manual() {
                    self.manual(mapping, entry, binding)?;
                    self.arrivals.end();
                }
            }
            return Ok(bindings);
        }
        // NOTE: PopulatingAnEntry.adoc writes `type: NONE` on the parent whose
        // `followedBy` children carry every value, so the parent anchors them
        // and transforms nothing of its own (recorded as a silence in #185).
        if mapping.data_type() == Some(crate::model::ast::keyword::DataType::None)
            || matches!(mapping.derived(), Some(Derived::Anchor))
        {
            return Ok(bindings);
        }
        let (Some(_fhir), Some(_openehr)) = (mapping.fhir(), mapping.openehr()) else {
            return Ok(bindings);
        };
        // NOTE: no specification governs this: our own design, a list holds no single value,
        // so a cell aimed at one refuses whether or not the run meets an element of it.
        if let Some(openehr) = converted(mapping).filter(|target| target.ends_on_list()) {
            return Err(unsupported_tail(mapping, openehr));
        }
        let (inputs, bindings) = self.last_of_each(mapping, inputs, bindings)?;
        self.convert_each(mapping, &inputs, &bindings)?;
        // What stands with a value, such as its range, stands with none.
        let reasoned = core::mem::take(&mut self.reasoned);
        let mut bindings = bindings;
        bindings.retain(|binding| !reasoned.contains(binding));
        Ok(bindings)
    }

    /// Returns the inputs of a mapping out of openEHR with children, less each
    /// one whose value another input takes the place of, with their bindings.
    ///
    /// "only the last entry of 0..n is mapped" (`TransformingList.adoc`), and it
    /// is mapped whole: a range below a value that is not given out would stand
    /// beside the value that is. An input that holds no value takes the place of
    /// none that does.
    fn last_of_each<'inputs>(
        &self,
        mapping: &Mapping,
        inputs: &'inputs [Occurrence],
        bindings: Vec<Binding>,
    ) -> Result<(Cow<'inputs, [Occurrence]>, Vec<Binding>), EngineError> {
        let several = self.direction == Direction::OpenehrToFhir
            && inputs.len() > 1
            && !mapping.followed_by().is_empty();
        let Some(target) = mapping.fhir().filter(|_| several) else {
            return Ok((Cow::Borrowed(inputs), bindings));
        };
        let mut given: Vec<(&Occurrence, Binding)> = Vec::with_capacity(inputs.len());
        let mut empty: Vec<(&Occurrence, Binding)> = Vec::new();
        for (input, binding) in inputs.iter().zip(bindings).rev() {
            if given.iter().any(|(_, last)| last.fhir == binding.fhir) {
                continue;
            }
            match self.output_source(mapping, target, input)? {
                Source::Empty => empty.push((input, binding)),
                Source::Held(_) | Source::Left(..) => given.push((input, binding)),
            }
        }
        empty.retain(|(_, binding)| given.iter().all(|(_, last)| last.fhir != binding.fhir));
        given.extend(empty);
        given.sort_by_key(|(input, _)| inputs.iter().position(|held| held == *input));
        let (inputs, bindings): (Vec<Occurrence>, Vec<Binding>) = given
            .into_iter()
            .map(|(input, binding)| (input.clone(), binding))
            .unzip();
        Ok((Cow::Owned(inputs), bindings))
    }

    /// Returns the inputs of a mapping out of openEHR that hold a value.
    ///
    /// A leaf cell out of openEHR whose node holds no value writes nothing
    /// and has no child to anchor, so it takes no output instance: a later
    /// mapping onto the same repeating element then writes its first one. One
    /// whose value goes alone takes one only where a reason stands in its place.
    /// Every other mapping keeps every input, since its binding anchors its
    /// children or a `manual` writes without a source value.
    pub(super) fn held_inputs<'inputs>(
        &self,
        mapping: &Mapping,
        inputs: &'inputs [Occurrence],
    ) -> Result<Cow<'inputs, [Occurrence]>, EngineError> {
        let leaf = self.direction == Direction::OpenehrToFhir
            && mapping.manual().is_empty()
            && mapping.followed_by().is_empty()
            && mapping.data_type() != Some(crate::model::ast::keyword::DataType::None)
            && !matches!(mapping.derived(), Some(Derived::Anchor | Derived::Event(_)))
            && converted(mapping).is_some_and(|target| !target.ends_on_list());
        let Some(target) = mapping.fhir().filter(|_| leaf) else {
            return Ok(Cow::Borrowed(inputs));
        };
        let mut held = Vec::with_capacity(inputs.len());
        // A list gets no empty item, and of several values none stands for another.
        let is_tried = inputs.len() > 1 || is_list(target);
        for input in inputs {
            let source = match self.output_source(mapping, target, input)? {
                Source::Held(held) if is_tried => self.tried(mapping, target, input, held)?,
                source => source,
            };
            match source {
                Source::Empty => {}
                Source::Held(_) => held.push(input.clone()),
                Source::Left(node, how) => {
                    // Of several values onto one place another one would stand for this one.
                    if inputs.len() > 1 && !is_list(target) {
                        return Err(no_form(mapping, target, node));
                    }
                    if how == LeftOut::Reasoned {
                        held.push(input.clone());
                    }
                }
            }
        }
        Ok(Cow::Owned(held))
    }

    /// Returns the FHIR value one openEHR value reads as, with what the cell
    /// withheld, a party's minted identity read back as its reference.
    fn read_value(
        &self,
        value: &RmValue,
        kind: FhirKind,
        terminology: Option<&str>,
    ) -> Result<(FhirValue, Dropped), LensError> {
        let (value, reference) = self.minted(value);
        let dropped = Dropped {
            code: cell::withheld::uncarried_code(&value, kind).cloned(),
            mappings: cell::withheld::withheld(&value, kind, terminology),
            reason: false,
        };
        let mut view = cell::get(&value, kind, terminology)?;
        if let (Some(reference), FhirValue::Reference(held)) = (reference, &mut view) {
            held.reference = Some(fhir_types::r4::primitives::String::from(reference));
        }
        Ok((view, dropped))
    }

    /// Returns the kind of the FHIR alternative a choice or polymorphic
    /// mapping writes.
    fn written_kind(mapping: &Mapping, written: &Alternative) -> Result<FhirKind, EngineError> {
        FhirKind::of_code(written.code()).ok_or_else(|| EngineError::UnknownElement {
            mapping: String::from(mapping.name()),
            element: String::from(written.target().resolved().leaf()),
        })
    }

    /// Runs each of `inputs` through the data-type cell of `mapping`, into the
    /// binding at its place.
    pub(super) fn convert_each(
        &mut self,
        mapping: &Mapping,
        inputs: &[Occurrence],
        bindings: &[Binding],
    ) -> Result<(), EngineError> {
        for (input, binding) in inputs.iter().zip(bindings) {
            if self.direction == Direction::FhirToOpenehr {
                self.arrives(mapping.name(), mapping.fhir(), (input, &binding.elements));
            }
            self.convert(mapping, input, binding)?;
            self.arrivals.end();
            if self.direction == Direction::FhirToOpenehr {
                self.reads.push(self.locate(mapping, input));
            }
        }
        Ok(())
    }

    /// Runs one occurrence of a mapping through its data-type cell.
    fn convert(
        &mut self,
        mapping: &Mapping,
        input: &Occurrence,
        binding: &Binding,
    ) -> Result<(), EngineError> {
        if let Some(Derived::Event(event)) = mapping.derived() {
            return match self.direction {
                Direction::FhirToOpenehr => self.event_in(mapping, event, input, binding),
                Direction::OpenehrToFhir => self.event_out(mapping, event, input, binding),
            };
        }
        let Some(target) = mapping.fhir() else {
            return Ok(());
        };
        match self.direction {
            Direction::FhirToOpenehr => self.convert_in(mapping, target, input, binding),
            Direction::OpenehrToFhir => self.convert_out(mapping, target, input, binding),
        }
    }

    /// Runs one occurrence of a mapping from FHIR into openEHR.
    fn convert_in(
        &mut self,
        mapping: &Mapping,
        target: &FhirTarget,
        input: &Occurrence,
        binding: &Binding,
    ) -> Result<(), EngineError> {
        let found = match mapping.derived() {
            Some(Derived::Polymorphic { read, pairings }) => {
                self.polymorphic_in(mapping, read, pairings, input)?
            }
            _ => match converted(mapping) {
                Some(openehr) => self
                    .input_value(mapping, target, openehr, input)?
                    .map(|view| (openehr, view)),
                None => None,
            },
        };
        let Some((openehr, view)) = found else {
            return Ok(());
        };
        let Some(view) = self.translated(mapping, view, Output::openehr(openehr, input))? else {
            return Ok(());
        };
        if !openehr.tail().segments.is_empty() {
            return self.convert_tail(mapping, target, openehr, &view, binding);
        }
        let text = self.text_place(openehr, &view);
        let openehr = text.as_ref().unwrap_or(openehr);
        let node = openehr.node();
        let held = self.held(&binding.openehr, node.flat_id());
        let mut produced = cell::put(
            &view,
            openehr.value_class(),
            held.as_ref(),
            self.binding_of(node).as_deref(),
            self.index.ordinal_options(node).unwrap_or_default(),
        )
        .map_err(EngineError::cell(mapping, target.expression().as_str()))?;
        if let Some(loss) = self.resolve_display(mapping, &view, &mut produced)? {
            self.warnings
                .push(Warning::new(loss, self.locate(mapping, input)));
        }
        self.warn_fallbacks(mapping, input, &produced.fallbacks);
        let value = self.identified((mapping, input), &view, produced.value, Shape::at(node))?;
        self.put_openehr_at(mapping.name(), openehr, (binding, value))?;
        Ok(())
    }

    /// Runs one occurrence of a mapping from openEHR out to FHIR.
    fn convert_out(
        &mut self,
        mapping: &Mapping,
        target: &FhirTarget,
        input: &Occurrence,
        binding: &Binding,
    ) -> Result<(), EngineError> {
        let whole = target;
        let (openehr, source, target, kind) = match self.output_source(mapping, target, input)? {
            Source::Held(held) => held,
            Source::Left(node, LeftOut::Reasoned) => {
                let positions = Self::positions_of(mapping, input, node)?;
                return self.give_reason(mapping, target, (node, &positions), binding);
            }
            Source::Left(_, LeftOut::Untold) | Source::Empty => return Ok(()),
        };
        let refuse = EngineError::cell(mapping, target.expression().as_str());
        let (view, dropped) = match source {
            Leaf::Value(ref value) if let RmValue::PartyRef(ref party) = **value => (
                self.reference_of_party(mapping, target, party)?,
                Dropped::default(),
            ),
            Leaf::Value(ref value) if let RmValue::LocatableRef(ref order) = **value => (
                self.reference_of_locatable(mapping, target, order)?,
                Dropped::default(),
            ),
            Leaf::Value(ref value) => {
                let terminology = self.binding_of(openehr.node());
                let read = self.read_value(value, kind, terminology.as_deref());
                let (mut view, dropped) = match read {
                    Ok(read) => read,
                    Err(source) => {
                        let at = (input, openehr);
                        let (node, how) = self.goes_alone(mapping, whole, at, source)?;
                        if how == LeftOut::Reasoned {
                            let positions = Self::positions_of(mapping, input, node)?;
                            self.give_reason(mapping, whole, (node, &positions), binding)?;
                        }
                        return Ok(());
                    }
                };
                self.state_composer(openehr.node(), value, &mut view);
                (view, dropped)
            }
            Leaf::Scalar(ref text) => (
                Self::read_scalar(mapping, target, openehr, kind, text)?,
                Dropped::default(),
            ),
            Leaf::NullFlavour(ref flavour) => (
                read_null_flavour(flavour, kind).map_err(refuse)?,
                Dropped {
                    reason: null_flavour::uncarried_reason(flavour).is_some(),
                    ..Dropped::default()
                },
            ),
        };
        // NOTE: R4 `ele-1`, an element has a value or children, so an interval open on both sides,
        // which says nothing, is no `Period`.
        if matches!(view, FhirValue::Period(ref period) if period.start.is_none() && period.end.is_none())
        {
            return Ok(());
        }
        let output = Output::fhir(target, &binding.fhir);
        let Some(view) = self.translated(mapping, view, output)? else {
            return Ok(());
        };
        self.put_fhir_at(mapping, target, binding, &view)?;
        self.record_dropped(mapping, binding, &dropped);
        Ok(())
    }

    /// Returns the openEHR node one occurrence reads out of, what it holds
    /// there, and the FHIR target and kind it writes.
    ///
    /// A [`Derived::Polymorphic`] mapping reads the first value node, in the
    /// order of its pairs, that holds a value of its own class, and writes the
    /// alternative that node's first pair names. A value no pair reads goes alone
    /// or refuses ([`Run::left_out`]): one of another class in a polymorphic
    /// `ELEMENT`, one of another alternative than that of a [`Derived::Value`]
    /// mapping, and a proportion that is no percentage. What the cell refuses is met where the
    /// value is converted ([`Run::goes_alone`]).
    fn output_source<'mapping>(
        &self,
        mapping: &'mapping Mapping,
        target: &'mapping FhirTarget,
        input: &Occurrence,
    ) -> Result<Source<'mapping>, EngineError> {
        let left = |node: &'mapping OpenehrTarget, positions: &[RmPosition]| {
            let element = mapping.openehr().unwrap_or(node);
            let how = self.left_out(mapping, target, (element, positions))?;
            Ok(Source::Left(element, how))
        };
        if let Some(Derived::Polymorphic { pairings, .. }) = mapping.derived() {
            // NOTE: openEHR RM data_structures §ELEMENT: the value alternatives share
            // the `value` attribute, so the class the instance carries picks the pair.
            let Some(first) = pairings.first() else {
                return Ok(Source::Empty);
            };
            let positions = Self::positions_of(mapping, input, first.target())?;
            for pairing in pairings {
                let openehr = pairing.target();
                if self.is_no_quantity(mapping, openehr, &positions)? {
                    return left(openehr, &positions);
                }
                let Some(source) = self.value_at(mapping, openehr, &positions)? else {
                    continue;
                };
                let written = pairing.alternative();
                let kind = Self::written_kind(mapping, written)?;
                return Ok(Source::Held((openehr, source, written.target(), kind)));
            }
            if self.node_held(mapping.name(), first.target(), &positions)? {
                return left(first.target(), &positions);
            }
            return Ok(Source::Empty);
        }
        let Some(openehr) = converted(mapping) else {
            return Ok(Source::Empty);
        };
        let positions = Self::positions_of(mapping, input, openehr)?;
        if self.is_no_quantity(mapping, openehr, &positions)? {
            return left(openehr, &positions);
        }
        let Some(source) = self.value_at(mapping, openehr, &positions)? else {
            if matches!(mapping.derived(), Some(Derived::Value { .. }))
                && self.node_held(mapping.name(), openehr, &positions)?
            {
                return left(openehr, &positions);
            }
            return Ok(Source::Empty);
        };
        let (target, kind) = Self::output_target(mapping, target)?;
        Ok(Source::Held((openehr, source, target, kind)))
    }

    /// Returns `held`, or how it goes alone when the cell refuses it: a list has no place for it.
    ///
    /// A party and an order are read as references, which no cell writes.
    fn tried<'mapping>(
        &self,
        mapping: &'mapping Mapping,
        target: &'mapping FhirTarget,
        input: &Occurrence,
        held: OutSource<'mapping>,
    ) -> Result<Source<'mapping>, EngineError> {
        let (openehr, ref source, _, kind) = held;
        let Leaf::Value(ref value) = *source else {
            return Ok(Source::Held(held));
        };
        if matches!(**value, RmValue::PartyRef(_) | RmValue::LocatableRef(_)) {
            return Ok(Source::Held(held));
        }
        let terminology = self.binding_of(openehr.node());
        match cell::get(value, kind, terminology.as_deref()) {
            Err(source) => {
                let (node, how) = self.goes_alone(mapping, target, (input, openehr), source)?;
                Ok(Source::Left(node, how))
            }
            Ok(_) => Ok(Source::Held(held)),
        }
    }

    /// Returns the node of the value of `mapping` at `input` and how the value goes alone, which
    /// the cell refused with `source` for what it says, such as `~` or a limit that is not in its
    /// range.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the cell: with the node when the resource would say something else
    /// without the value, and without it when the refusal is none of what the value says.
    fn goes_alone<'mapping>(
        &self,
        mapping: &'mapping Mapping,
        target: &FhirTarget,
        (input, openehr): (&Occurrence, &'mapping OpenehrTarget),
        source: LensError,
    ) -> Result<(&'mapping OpenehrTarget, LeftOut), EngineError> {
        if !source.is_of_the_value() {
            return Err(EngineError::cell(mapping, target.expression().as_str())(
                source,
            ));
        }
        let element = mapping.openehr().unwrap_or(openehr);
        let positions = Self::positions_of(mapping, input, element)?;
        match self.left_out(mapping, target, (element, &positions)) {
            Ok(how) => Ok((element, how)),
            Err(EngineError::NoForm { node, .. }) => Err(EngineError::Cell {
                mapping: String::from(mapping.name()),
                element: String::from(target.expression().as_str()),
                source: Box::new(source),
                node: Some(node),
            }),
            Err(other) => Err(other),
        }
    }

    /// Reads the text a scalar leaf holds as the FHIR element `kind` names.
    fn read_scalar(
        mapping: &Mapping,
        target: &FhirTarget,
        openehr: &OpenehrTarget,
        kind: FhirKind,
        text: &str,
    ) -> Result<FhirValue, EngineError> {
        let refuse = EngineError::cell(mapping, target.expression().as_str());
        // NOTE: a scalar leaf carries text, so only an element that travels as
        // text, or one `String.adoc` writes as text, takes it; no specification
        // governs the rest: our own design.
        match kind {
            FhirKind::Coding | FhirKind::Identifier | FhirKind::Reference
                if openehr.leaf_class() == Some(cell::STRING) =>
            {
                cell::get_string(text, kind).map_err(refuse)
            }
            FhirKind::Integer | FhirKind::Decimal
                if let Some(read) = scalar_number(openehr, kind, text) =>
            {
                read.map_err(refuse)
            }
            FhirKind::String
            | FhirKind::Date
            | FhirKind::DateTime
            | FhirKind::Instant
            | FhirKind::Time
            | FhirKind::Url => {
                let element = target.resolved().leaf();
                FhirValue::read(kind, element, &Value::String(String::from(text))).map_err(
                    |source| EngineError::Fhir {
                        mapping: String::from(mapping.name()),
                        element: String::from(element),
                        source: Box::new(source),
                    },
                )
            }
            FhirKind::Boolean
            | FhirKind::Coding
            | FhirKind::CodeableConcept
            | FhirKind::Period
            | FhirKind::Reference
            | FhirKind::Identifier
            | FhirKind::Quantity
            | FhirKind::Integer
            | FhirKind::UnsignedInt
            | FhirKind::PositiveInt
            | FhirKind::Decimal
            | FhirKind::Count
            | FhirKind::Duration
            | FhirKind::Age
            | FhirKind::Attachment
            | FhirKind::Range => Err(refuse(LensError::NoCell {
                rm_type: String::from(openehr.leaf_class().unwrap_or(cell::STRING)),
                kind: kind.as_str(),
                direction: Direction::OpenehrToFhir,
            })),
        }
    }

    /// Records the defining code and each term mapping a cell of `mapping`
    /// left out of the FHIR element it wrote under `binding`.
    fn record_dropped(&mut self, mapping: &Mapping, binding: &Binding, dropped: &Dropped) {
        if dropped.code.is_none() && dropped.mappings.is_empty() && !dropped.reason {
            return;
        }
        let location = self.locate(mapping, &binding.fhir);
        // NOTE: no specification governs this: our own design, each loss
        // concerns one attribute of the value, so the openEHR side names that
        // attribute below the node's path.
        let below = |attribute: &str| match location.openehr() {
            Some(path) => location.clone().with_openehr(format!("{path}/{attribute}")),
            None => location.clone(),
        };
        if let Some(ref code) = dropped.code {
            self.warnings.push(Warning::uncarried_code(
                mapping.name(),
                code,
                below("defining_code"),
            ));
        }
        let mappings = below("mappings");
        for taken in &dropped.mappings {
            self.warnings
                .push(Warning::withheld(mapping.name(), taken, mappings.clone()));
        }
        if dropped.reason {
            self.warnings.push(Warning::new(
                Loss::Skipped {
                    mapping: String::from(mapping.name()),
                    reason: SkipReason::NullReasonUncarried,
                },
                location.clone(),
            ));
        }
    }

    /// Reads the FHIR element one input occurrence names, as the conversion
    /// the compiler derived or the `type` key names.
    fn input_value(
        &self,
        mapping: &Mapping,
        target: &FhirTarget,
        openehr: &OpenehrTarget,
        input: &Occurrence,
    ) -> Result<Option<FhirValue>, EngineError> {
        match mapping.derived() {
            Some(Derived::Choice { read, .. } | Derived::Polymorphic { read, .. }) => {
                self.choice_at(mapping, read, openehr, input)
            }
            Some(Derived::Declared(declared)) => {
                let kind = Self::kind(mapping, declared.target())?;
                self.element_at(mapping, declared.target(), input, kind)
            }
            Some(
                Derived::Element(_) | Derived::Anchor | Derived::Value { .. } | Derived::Event(_),
            )
            | None => {
                let kind = Self::kind(mapping, target)?;
                self.element_at(mapping, target, input, kind)
            }
        }
    }

    /// Returns the target a mapping writes FHIR through, with the element
    /// kind it writes.
    fn output_target<'mapping>(
        mapping: &'mapping Mapping,
        target: &'mapping FhirTarget,
    ) -> Result<(&'mapping FhirTarget, FhirKind), EngineError> {
        match mapping.derived() {
            Some(Derived::Choice {
                write: Some(written),
                ..
            }) => {
                let kind = Self::written_kind(mapping, written)?;
                Ok((written.target(), kind))
            }
            Some(Derived::Declared(declared)) => {
                Ok((declared.target(), Self::kind(mapping, declared.target())?))
            }
            Some(Derived::Choice { write: None, .. } | Derived::Polymorphic { .. }) => {
                Err(EngineError::UnknownElement {
                    mapping: String::from(mapping.name()),
                    element: String::from(target.resolved().leaf()),
                })
            }
            Some(
                Derived::Element(_) | Derived::Anchor | Derived::Value { .. } | Derived::Event(_),
            )
            | None => Ok((target, Self::kind(mapping, target)?)),
        }
    }

    /// Stores one written value for the mapping `name`.
    ///
    /// A whole value takes the place of what stands there, the last entry of a
    /// list the one before it (`recurrence/TransformingList.adoc`), and the
    /// outcome names each element that is gone
    /// ([`crate::engine::outcome::Outcome::displaced`]). The same value again
    /// displaces nothing.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::SeveralInOne`] when an attribute of one entry of a
    /// list would join the attributes of another in one value.
    pub(super) fn store(&mut self, name: &str, mut written: Written) -> Result<(), EngineError> {
        let whole = !matches!(written.value, Held::Partial(_));
        let Some(slot) = self
            .written
            .iter_mut()
            .find(|held| held.flat_id == written.flat_id && held.positions == written.positions)
        else {
            self.arrivals.stored(whole, &[]);
            self.written.push(written);
            return Ok(());
        };
        if slot.value == written.value {
            slot.from.append(&mut written.from);
            return Ok(());
        }
        // NOTE: no specification governs this: our own design; TransformingList.adoc has the
        // last entry mapped, and a value made of two entries is neither of them.
        if !whole && self.arrivals.is_another_entry(&slot.from) {
            let mut of = slot.from.clone();
            of.append(&mut written.from);
            return Err(EngineError::SeveralInOne {
                mapping: String::from(name),
                elements: self.arrivals.paths(&of),
                node: written.flat_id.as_str().to_owned(),
            });
        }
        written.from.extend(self.arrivals.stored(whole, &slot.from));
        *slot = written;
        Ok(())
    }

    /// Returns the positions one input occurrence names for an openEHR node,
    /// followed by the element of each `List` axis below it.
    pub(super) fn positions_of(
        mapping: &Mapping,
        input: &Occurrence,
        target: &OpenehrTarget,
    ) -> Result<Vec<RmPosition>, EngineError> {
        let depth = target
            .occurrences()
            .len()
            .saturating_add(target.lists().len());
        let taken = input.indices().get(..depth).unwrap_or(input.indices());
        let mut positions = rm_positions(mapping.name(), taken)?;
        positions.resize(depth, RmPosition::first());
        Ok(positions)
    }
}

/// Returns the openEHR node a mapping's data-type cell reads and writes.
///
/// A polymorphic `ELEMENT` converts into the value alternative the compiler
/// chose (`Derived::Value`); every other mapping converts at its own node.
fn converted(mapping: &Mapping) -> Option<&OpenehrTarget> {
    match mapping.derived() {
        Some(Derived::Value { target, .. }) => Some(target),
        _ => mapping.openehr(),
    }
}

/// Reads the number a scalar `Integer` or `Real` leaf holds as a FHIR
/// `integer` or `decimal`, `None` when the leaf and the kind are no such
/// pair.
fn scalar_number(
    openehr: &OpenehrTarget,
    kind: FhirKind,
    text: &str,
) -> Option<Result<FhirValue, LensError>> {
    let carried = rm::carried::carried(openehr.tail_class(), &tail_segments(openehr))
        .map(|(_, carried)| carried);
    let unreadable = |cell: &'static str, attribute: &'static str| LensError::Shape {
        cell,
        attribute,
        found: String::from(text),
        reason: "the composition holds no number there",
        direction: Direction::OpenehrToFhir,
    };
    match (carried, kind) {
        (Some(Carried::Integer), FhirKind::Integer) => Some(
            text.parse::<i64>()
                .map_err(|_refused| unreadable(scalar::INTEGER_CELL, "Integer"))
                .and_then(|number| IntegerLens.get(&number))
                .map(FhirValue::Integer),
        ),
        (Some(Carried::Real), FhirKind::Decimal) => Some(
            serde_json::Number::from_str(text)
                .map_err(|_refused| unreadable(scalar::REAL_CELL, "Real"))
                .and_then(|number| RealLens.get(&number))
                .map(FhirValue::Decimal),
        ),
        _ => None,
    }
}

/// Whether `target` ends on an element that repeats.
fn is_list(target: &FhirTarget) -> bool {
    matches!(
        target.resolved().moves().last(),
        Some(Move::Member(field) | Move::Choice { field, .. }) if field.repeats()
    )
}

/// Reads an `ELEMENT`'s null flavour as the `code` of a `data-absent-reason`
/// extension.
///
/// The extension's value is a `code`
/// (<https://hl7.org/fhir/R4/extension-data-absent-reason.html>), which
/// travels as text, so the cell pairs only with a FHIR element that does.
fn read_null_flavour(flavour: &NullFlavour, kind: FhirKind) -> Result<FhirValue, LensError> {
    match kind {
        FhirKind::String => NullFlavourLens.get(flavour).map(FhirValue::String),
        other => Err(LensError::NoCell {
            rm_type: String::from("ELEMENT.null_flavour"),
            kind: other.as_str(),
            direction: Direction::OpenehrToFhir,
        }),
    }
}

/// What a cell read out of openEHR left out of the FHIR element it wrote.
#[derive(Debug, Default)]
struct Dropped {
    /// The `defining_code` a `string` cannot carry.
    code: Option<CodePhrase>,
    /// The term mappings the element cannot carry.
    mappings: Vec<Withheld>,
    /// Whether a `null_reason` that names no code was left out.
    reason: bool,
}

/// What one occurrence of a mapping reads out of openEHR.
enum Source<'mapping> {
    /// Nothing.
    Empty,
    /// A value the mapping writes.
    Held(OutSource<'mapping>),
    /// A value of the node that goes alone, since the element has no form for it.
    Left(&'mapping OpenehrTarget, LeftOut),
}

/// The node an occurrence reads out of, what it holds, and the FHIR target
/// and kind it writes.
type OutSource<'mapping> = (
    &'mapping OpenehrTarget,
    Leaf,
    &'mapping FhirTarget,
    FhirKind,
);

#[cfg(test)]
mod tests {
    use super::read_null_flavour;
    use crate::engine::fhir::FhirKind;
    use crate::engine::lens::Lens;
    use crate::engine::lens::null_flavour::NullFlavourLens;

    #[test]
    fn a_null_flavour_pairs_only_with_an_element_that_travels_as_text() {
        // R4 extension-data-absent-reason: the value is a `code`.
        let flavour = NullFlavourLens
            .put(&fhir_types::r4::primitives::String::from("masked"), None)
            .expect("masked is in the value set");
        assert!(read_null_flavour(&flavour, FhirKind::String).is_ok());
        let error = read_null_flavour(&flavour, FhirKind::Coding)
            .expect_err("no cell pairs a null flavour with a Coding");
        assert!(error.to_string().contains("null_flavour"), "{error}");
    }
}
