// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The `reference` mappings: the resource resolved going in and created going
//! out, and the id every created resource takes.

#![expect(
    clippy::disallowed_types,
    reason = "the FHIRconnect engine reads and writes openEHR canonical JSON, the value seam of openehr-mapping-core"
)]

use fhir_types::codec::Object;
use fhir_types::codec::Value;

use crate::engine::arrival::Entered;
use crate::engine::fhir::FhirKind;
use crate::engine::kept::worded::is_named;
use crate::engine::medicine;
use crate::engine::member::name_of;
use crate::engine::outcome::Loss;
use crate::engine::outcome::SkipReason;
use crate::engine::outcome::Warning;
use crate::engine::seam::ReferenceError;
use crate::engine::seam::identity::IdentityRequest;
use crate::model::ast::keyword::Direction;
use crate::resolve::program::binding::ResourceType;
use crate::resolve::program::mapping::Mapping;
use crate::resolve::program::mapping::Method;
use crate::tree::Occurrence;

use crate::tree::element::Table;

use crate::engine::traverse::Binding;
use crate::engine::traverse::Run;
use crate::engine::traverse::empty_resource;
use crate::engine::traverse::error::EngineError;
use crate::engine::traverse::results::RESULT;
use crate::engine::traverse::times::REPORT;
use crate::engine::traverse::walk::Ran;

/// Returns the resource `document` contains that `literal`, a `#id`, names;
/// `None` for any other reference.
pub(super) fn contained<'v>(document: &'v Value, literal: &str) -> Option<&'v Value> {
    let local = literal.strip_prefix('#')?;
    document
        .get("contained")?
        .as_array()?
        .iter()
        .find(|entry| entry.get("id").and_then(Value::as_str) == Some(local))
}

/// What one literal reference points at, for the mapping that follows it.
enum Target {
    /// A resource of the type the mapping names.
    Found(Value),
    /// No resource the run can reach.
    Missing,
    /// A resource of another type, which is no input of the mapping.
    OtherType,
}

impl<T: Table + ?Sized> Run<'_, T> {
    /// Returns the identity request of a resource this run creates.
    pub(super) fn identity_request(&self, resource_type: &str, mapping: &str) -> IdentityRequest {
        let mut request =
            IdentityRequest::new(resource_type, self.program.resource().as_str(), mapping);
        if let Some(id) = self.fhir.get("id").and_then(Value::as_str) {
            request = request.with_parent_id(id);
        }
        if let Some(uid) = self
            .composition
            .and_then(|composition| composition.document().get("uid"))
            .and_then(|uid| uid.get("value"))
            .and_then(serde_json::Value::as_str)
        {
            request = request.with_composition(uid);
        }
        if let Some(part) = self.part_digest() {
            request = request.with_part(part);
        }
        request
    }

    /// Asks the identity sink for a created resource's id and sets it.
    pub(super) fn identify(
        &self,
        mapping: &str,
        created: &mut Value,
        request: &IdentityRequest,
    ) -> Result<String, EngineError> {
        let id = self
            .seams
            .identities()
            .identify(request)
            .map_err(|source| EngineError::Reference {
                mapping: String::from(mapping),
                source: Box::new(source),
            })?;
        if let Value::Object(ref mut object) = *created {
            object.insert(String::from("id"), Value::String(id.clone()));
        }
        Ok(id)
    }

    /// Runs a `reference` mapping.
    ///
    /// "It allows us to initialize a new resource in FHIR (or the other way
    /// around) and reference it inside the resource we are currently mapping"
    /// (`types-of-mappings/concept-type/Reference.adoc`). Going into openEHR
    /// the referenced resource is found in the current document's
    /// `contained`, then through the reference source, and its mappings run
    /// over it; going out of openEHR a new resource is created, its mappings
    /// write it, and the reference to it is written in the current one.
    pub(super) fn reference(
        &mut self,
        mapping: &Mapping,
        parent: &Binding,
        inputs: &[Occurrence],
        resource: &ResourceType,
        mappings: &[Mapping],
    ) -> Result<Vec<Binding>, EngineError> {
        match self.direction {
            Direction::FhirToOpenehr => {
                let bindings: Vec<Binding> = inputs
                    .iter()
                    .map(|input| parent.keeping_openehr(input.clone(), mapping.fhir()))
                    .collect();
                if inputs.len() > 1 {
                    self.shares(mapping, inputs, &bindings);
                }
                for (input, binding) in inputs.iter().zip(&bindings) {
                    if let Some(node) = binding.axes.last()
                        && binding.axes.len() == binding.openehr.len()
                        && let Some(reference) = self.reference_at(mapping, input)?
                    {
                        self.entered.push(Entered {
                            reference,
                            node: node.clone(),
                            positions: binding.openehr.clone(),
                        });
                    }
                    self.arrivals.enter(mapping.name(), input);
                    let ran = self.enter_reference(mapping, input, resource, mappings, binding);
                    self.arrivals.leave();
                    ran?;
                }
                Ok(bindings)
            }
            Direction::OpenehrToFhir => {
                let bindings = self.bindings(mapping, parent, inputs)?;
                for binding in &bindings {
                    self.create_reference(mapping, resource, mappings, binding)?;
                }
                Ok(bindings)
            }
        }
    }

    /// Resolves one reference occurrence and runs the mappings over it.
    fn enter_reference(
        &mut self,
        mapping: &Mapping,
        input: &Occurrence,
        resource: &ResourceType,
        mappings: &[Mapping],
        binding: &Binding,
    ) -> Result<(), EngineError> {
        // NOTE: engine/references.adoc has the engine GET a referenced resource, which only a
        // literal reference addresses (R4 references.html §2.3.0.2), so a display alone skips.
        let Some(literal) = self.reference_at(mapping, input)? else {
            let location = self.locate(mapping, input);
            self.warnings.push(Warning::new(
                Loss::Skipped {
                    mapping: String::from(mapping.name()),
                    reason: SkipReason::EmptyReference,
                },
                location,
            ));
            return Ok(());
        };
        if self.references.contains(&literal) {
            return Err(EngineError::ReferenceCycle {
                mapping: String::from(mapping.name()),
                reference: literal,
            });
        }
        let mut fetched = match self.resolve_reference(mapping, &literal, resource)? {
            Target::Found(fetched) => fetched,
            Target::Missing => {
                let location = self.locate(mapping, input);
                self.warnings.push(Warning::new(
                    Loss::Skipped {
                        mapping: String::from(mapping.name()),
                        reason: SkipReason::UnresolvedReference { reference: literal },
                    },
                    location,
                ));
                return Ok(());
            }
            // NOTE: no specification governs this: our own design (docs/architecture.md); Reference.adoc's
            // `resourceType` names the resource the mapping takes, so a target of another type is no input.
            Target::OtherType => return Ok(()),
        };
        let name = self.named_for(mapping, input, mappings, &mut fetched)?;
        // NOTE: sub-contexts.adoc §Rules: "A resource consumed through `slotContext` is marked as
        // resolved", so the run names it for the caller that splits the Bundle.
        let enters_context = mappings
            .iter()
            .any(|inner| matches!(*inner.method(), Method::SlotContext { .. }));
        if enters_context && !literal.starts_with('#') && !self.consumed.contains(&literal) {
            self.consumed.push(literal.clone());
        }
        let of_a_report = [REPORT, RESULT].contains(&resource.as_str());
        let held = of_a_report.then(|| fetched.clone());
        let level = self.enter_frame(fetched, binding);
        let before = self.reads.len();
        self.references.push(literal.clone());
        if let Some(held) = held {
            self.resolved.insert(self.references.clone(), held);
        }
        let inner = binding.entering(Occurrence::default(), Vec::new(), level);
        let ran = self.takes_place(mappings, &inner);
        self.references.pop();
        self.leave_frame();
        // The code was given these words, so the element they are of is read with it.
        if let Some(name) = name
            && let Some(code) = (self.reads.get(before..).unwrap_or_default().iter()).find(|read| {
                read.fhir()
                    .is_some_and(|path| path.starts_with("Medication.code"))
            })
        {
            let read = code.clone().with_fhir(name);
            self.reads.push(read);
        }
        // The reference itself is in the record once something of its target is.
        if self.reads.len() > before {
            self.reads.push(self.locate(mapping, input));
        }
        if !ran.map_err(|refused| refused.of_referenced(literal))? {
            let location = self.locate(mapping, input);
            self.warnings.push(Warning::new(
                Loss::Skipped {
                    mapping: String::from(mapping.name()),
                    reason: SkipReason::NoPlace,
                },
                location,
            ));
        }
        Ok(())
    }

    /// Runs `mappings` over the resource a reference points at, and says whether
    /// the record has a place for it: it has none when the `fhirCondition` of the
    /// mapping that enters its archetype refused it, and no other one ran.
    fn takes_place(&mut self, mappings: &[Mapping], inner: &Binding) -> Result<bool, EngineError> {
        let mut ran = false;
        for mapping in mappings {
            ran |= self.mapping(mapping, inner)? == Ran::Ran;
        }
        let refusable = mappings.iter().any(|inner| {
            matches!(*inner.method(), Method::Slot { .. }) && inner.fhir_condition().is_some()
        });
        Ok(ran || !refusable)
    }

    /// Returns the resource a literal reference points at, `None` for one the
    /// run cannot reach.
    ///
    /// A `#id` reference names a resource in the current document's `contained`, or,
    /// from a contained resource, one beside it: "Contained resources SHALL NOT contain
    /// additional contained resources" and refer to each other through the one that
    /// contains them (<https://hl7.org/fhir/R4/references.html#contained>). Any other
    /// goes to the reference source.
    pub(super) fn target_of(
        &self,
        mapping: &Mapping,
        literal: &str,
        resource: &ResourceType,
    ) -> Result<Option<Value>, EngineError> {
        let refuse = |source: ReferenceError| EngineError::Reference {
            mapping: String::from(mapping.name()),
            source: Box::new(source),
        };
        if literal.starts_with('#') {
            let beside = || {
                self.frames
                    .iter()
                    .rev()
                    .zip(self.references.iter().rev())
                    .take_while(|(_, entered)| entered.starts_with('#'))
                    .find_map(|(frame, _)| contained(&frame.document, literal))
            };
            return Ok(contained(&self.fhir, literal).or_else(beside).cloned());
        }
        self.seams
            .references()
            .fetch(literal, resource)
            .map_err(refuse)
    }

    /// Returns what a literal reference points at, held to the type the
    /// mapping names.
    fn resolve_reference(
        &self,
        mapping: &Mapping,
        literal: &str,
        resource: &ResourceType,
    ) -> Result<Target, EngineError> {
        let Some(found) = self.target_of(mapping, literal, resource)? else {
            return Ok(Target::Missing);
        };
        let kind = found
            .get("resourceType")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if kind != resource.as_str() {
            return Ok(Target::OtherType);
        }
        Ok(Target::Found(found))
    }

    /// Returns the literal reference the mapping's FHIR side holds at one
    /// occurrence, `None` when it holds none.
    ///
    /// The side names either a `Reference` or its `reference` string, as the
    /// specification's example writes it (`Reference.adoc`).
    pub(super) fn reference_at(
        &self,
        mapping: &Mapping,
        input: &Occurrence,
    ) -> Result<Option<String>, EngineError> {
        let Some(value) = self.fhir_value_at(mapping, input)? else {
            return Ok(None);
        };
        Ok(match value {
            Value::String(text) => Some(text),
            Value::Object(ref object) => object
                .get("reference")
                .and_then(Value::as_str)
                .map(String::from),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::Array(_) => None,
        })
    }

    /// States the `type` of the resource `entry` references where it is a
    /// `Reference` that leaves it out: `Practitioner/12` says it (R4
    /// `references.html` §2.3.0.2), and any other is asked of its target.
    pub(super) fn state_type(
        &self,
        mapping: &Mapping,
        entry: &mut Value,
    ) -> Result<(), EngineError> {
        let Value::Object(ref mut held) = *entry else {
            return Ok(());
        };
        let Some(literal) = held.get("reference").and_then(Value::as_str) else {
            return Ok(());
        };
        if held.get("type").is_some() {
            return Ok(());
        }
        let named = literal
            .split("/_history/")
            .next()
            .and_then(|address| address.rsplit('/').nth(1))
            .filter(|kind| kind.starts_with(|first: char| first.is_ascii_uppercase()));
        let kind = if let Some(kind) = named {
            Some(String::from(kind))
        } else {
            self.target_of(mapping, literal, &ResourceType::new("Resource"))?
                .as_ref()
                .and_then(|found| found.get("resourceType"))
                .and_then(Value::as_str)
                .map(String::from)
        };
        if let Some(kind) = kind {
            held.insert(String::from("type"), Value::String(kind));
        }
        Ok(())
    }

    /// Takes the `display` out of `entry`, a `Reference`, when the resource it names has a name, a
    /// code or a product name of its own, and returns whether it said something else than the
    /// name that is stored.
    pub(super) fn leave_the_name_to_the_target(
        &self,
        mapping: &Mapping,
        entry: &mut Value,
    ) -> Result<bool, EngineError> {
        let Value::Object(ref mut held) = *entry else {
            return Ok(false);
        };
        let Some(literal) = held.get("reference").and_then(Value::as_str) else {
            return Ok(false);
        };
        let Some(found) = self.target_of(mapping, literal, &ResourceType::new("Resource"))? else {
            return Ok(false);
        };
        let own = name_of(&found);
        let is_named = own.is_some()
            || found.get("code").is_some_and(is_named)
            || medicine::product(&found).is_some();
        if !is_named {
            return Ok(false);
        }
        let label = medicine::label_of(held);
        let stored = own.or_else(|| medicine::named(&found, label));
        let is_other = (label.zip(stored.as_deref()))
            .is_some_and(|(label, stored)| medicine::says_otherwise(label, stored));
        held.retain(|name, _| name != "display");
        Ok(is_other)
    }

    /// Gives `fetched`, the medicine the reference at `input` names, the words that name it where
    /// its code has none and one of `mappings` takes its name, and returns the element they are of.
    fn named_for(
        &self,
        mapping: &Mapping,
        input: &Occurrence,
        mappings: &[Mapping],
        fetched: &mut Value,
    ) -> Result<Option<String>, EngineError> {
        let functions = self.seams.functions();
        let takes_a_name = mappings.iter().any(|inner| {
            matches!(*inner.method(), Method::Programmed { ref code, .. }
                if functions.names_a_medicine(code))
        });
        if !takes_a_name {
            return Ok(None);
        }
        let reference = self.fhir_value_at(mapping, input)?;
        let label = (reference.as_ref().and_then(Value::as_object)).and_then(medicine::label_of);
        let place = medicine::product(fetched).map(|(place, _)| place);
        if !medicine::complete(fetched, label) {
            return Ok(None);
        }
        Ok(place.map(|place| format!("Medication.extension[{place}]")))
    }

    /// Returns the raw FHIR value the mapping's FHIR side holds at one
    /// occurrence.
    pub(super) fn fhir_value_at(
        &self,
        mapping: &Mapping,
        input: &Occurrence,
    ) -> Result<Option<Value>, EngineError> {
        let Some(target) = mapping.fhir() else {
            return Ok(None);
        };
        let matches = self.matches_of(mapping.name(), target)?;
        Ok(matches
            .iter()
            .find(|matched| matched.occurrence() == input)
            .and_then(crate::tree::read::Match::value)
            .cloned())
    }

    /// Creates one referenced resource, and references it from the current
    /// one.
    fn create_reference(
        &mut self,
        mapping: &Mapping,
        resource: &ResourceType,
        mappings: &[Mapping],
        binding: &Binding,
    ) -> Result<(), EngineError> {
        let part = self.climbed_from(mapping.name(), mappings, binding)?;
        let above = self.part.clone();
        self.part = part.or_else(|| above.clone());
        let created = self.create_part(mapping, resource, mappings, binding);
        self.part = above;
        created
    }

    /// Creates one referenced resource of the part the run stands at.
    fn create_part(
        &mut self,
        mapping: &Mapping,
        resource: &ResourceType,
        mappings: &[Mapping],
        binding: &Binding,
    ) -> Result<(), EngineError> {
        let outer = self.linked_to.take();
        let level = self.enter_frame(empty_resource(resource.as_str()), binding);
        let inner = binding.entering(Occurrence::default(), Vec::new(), level);
        let ran = self.mappings(mappings, &inner);
        let mut created = self.leave_frame();
        let linked = core::mem::replace(&mut self.linked_to, outer);
        ran?;
        if let Some(target) = linked {
            let location = self.locate(mapping, &binding.fhir);
            self.warnings.push(Warning::new(
                Loss::Skipped {
                    mapping: String::from(mapping.name()),
                    reason: SkipReason::LinkedResource {
                        target: target.clone(),
                    },
                },
                location,
            ));
            return self.write_reference(mapping, binding, &target, None);
        }
        // NOTE: no specification governs this: our own design, a resource its
        // mappings wrote nothing into carries no content, so no resource and no
        // reference to it is created.
        if created.as_object().is_none_or(|object| object.len() <= 1) {
            return Ok(());
        }
        let request = self
            .identity_request(resource.as_str(), mapping.name())
            .with_occurrence(self.places(binding));
        let id = self.identify(mapping.name(), &mut created, &request)?;
        self.created.push(created);
        self.write_reference(
            mapping,
            binding,
            &format!("{}/{id}", resource.as_str()),
            None,
        )
    }

    /// Writes one literal reference at the mapping's FHIR side.
    ///
    /// A side that names a `Reference` takes the element, one that names its
    /// `reference` string takes the string.
    pub(super) fn write_reference(
        &mut self,
        mapping: &Mapping,
        binding: &Binding,
        literal: &str,
        display: Option<&str>,
    ) -> Result<(), EngineError> {
        let Some(target) = mapping.fhir() else {
            return Ok(());
        };
        let value = if FhirKind::at(target.resolved().location()) == Some(FhirKind::Reference) {
            let mut object = Object::new();
            object.insert(
                String::from("reference"),
                Value::String(String::from(literal)),
            );
            if let Some(display) = display {
                object.insert(
                    String::from("display"),
                    Value::String(String::from(display)),
                );
            }
            Value::Object(object)
        } else {
            Value::String(String::from(literal))
        };
        self.write_at(mapping.name(), target, &binding.fhir, value)
    }
}
