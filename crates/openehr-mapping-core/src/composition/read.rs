// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Building a canonical composition from node values and reading one value
//! back out of it, through the template index.

#![expect(
    clippy::disallowed_types,
    reason = "a canonical composition is built and read as openEHR canonical JSON"
)]

use std::borrow::Cow;

use openehr_rm::v1_2::paths::PathSegment;
use openehr_rm::v1_2::paths::RmPath;
use openehr_sdt::flat::build::BuildOptions;
use openehr_sdt::flat::build::build_composition_with;
use openehr_sdt::flat::navigate::Instance;
use openehr_sdt::flat::path::FlatKey;
use openehr_sdt::flat::path::MAX_INSTANCE_INDEX;
use openehr_sdt::flat::path::Segment;
use openehr_sdt::rm_instance::ValidationKind;
use openehr_sdt::rm_instance::ValidationMessage;
use openehr_sdt::rm_instance::validate_composition;
use serde_json::Value;

use crate::index::ResolvedNode;
use crate::index::WebTemplateIndex;
use crate::template::PathError;
use crate::template::place_of;

use super::CanonicalComposition;
use super::CanonicalDocument;
use super::FlatIndex;
use super::NodeValue;
use super::Place;
use super::RmPosition;
use super::audit::composer_is_filled;

/// The family a structural node's name travels under.
const NAME_FAMILY: &str = "_name";

/// The name of one structural node instance: the path of its `name` and the
/// text it takes.
pub(crate) type Name = (RmPath, Value);

impl WebTemplateIndex {
    /// Builds a canonical composition from `values`.
    ///
    /// Every value is keyed by its node's place in the template, the
    /// composition is built through the Simplified Formats builder of
    /// `openehr-sdt`, and the result is validated against the same template
    /// before it is returned, so a composition this function answers with is
    /// one the CDR's own validation admits. `now` is the caller's current
    /// timestamp, which the builder uses for the `ctx/time` default alone
    /// (Simplified Formats, §Context); this crate reads no clock.
    ///
    /// Every `ARCHETYPED.rm_version` names the RM release the composition
    /// conforms to: the oldest release whose model decodes it.
    ///
    /// # Errors
    ///
    /// Returns [`PathError::UnknownNode`] when a value names a node of another
    /// template, [`PathError::OccurrenceCount`] when its occurrences do not
    /// match the repeating nodes above it, [`PathError::CompositionBuild`]
    /// when the builder refuses the values, and
    /// [`PathError::InvalidComposition`] when the result does not validate or
    /// no RM release decodes it.
    pub fn build_composition(
        &self,
        values: &[NodeValue],
        now: &str,
    ) -> Result<CanonicalComposition, PathError> {
        self.accept(self.draft_composition(values, now)?.value)
    }

    /// Builds the composition of `values` as [`Self::build_composition`] does
    /// and leaves its validation to the caller, which has more to write into it.
    pub(super) fn draft_composition(
        &self,
        values: &[NodeValue],
        now: &str,
    ) -> Result<CanonicalComposition, PathError> {
        let (carried, names) = self.split_names(values)?;
        let mut flat = serde_json::Map::new();
        for value in carried {
            let (key, written) = self.flat_entry(value)?;
            flat.insert(key, written);
        }
        let mut value = self.draft_from_flat(&flat, now)?;
        if !names.is_empty() {
            self.write_names(&mut value, names)?;
        }
        Ok(CanonicalComposition::new(
            value,
            self.template_id(),
            self.generation(),
        ))
    }

    /// Splits `values` into the ones a FLAT document carries and the names
    /// of structural nodes, each with the path of its instance's `name`.
    ///
    /// No FLAT key names a node's `LOCATABLE.name` (RM common, the
    /// `LOCATABLE` class), so a name travels as the node's `_name` family and
    /// is written into the built instance. No specification governs the
    /// family: our own design.
    pub(crate) fn split_names<'v>(
        &self,
        values: &'v [NodeValue],
    ) -> Result<(Vec<&'v NodeValue>, Vec<Name>), PathError> {
        let mut carried = Vec::new();
        let mut names = Vec::new();
        for value in values {
            match (&value.place, value.sub_path.as_slice()) {
                (
                    Place::Node {
                        flat_id,
                        occurrences,
                    },
                    [only],
                ) if only.name == NAME_FAMILY => {
                    let node = self.node_by_flat_id(flat_id)?;
                    let mut path = self.instance_path(node, occurrences)?;
                    path.segments.push(PathSegment {
                        attribute: String::from("name"),
                        predicate: openehr_rm::v1_2::paths::Predicate::default(),
                        descendant: false,
                    });
                    names.push((path, value.value.clone()));
                }
                _ => carried.push(value),
            }
        }
        Ok((carried, names))
    }

    /// Writes each of `names` into `built`, an instance of the template's
    /// root.
    ///
    /// The node is found as a reader finds it, since an ADL 2 template says
    /// `problem_diagnosis.v1` where what is built says `problem_diagnosis.v1.0.0`
    /// ([`Self::entry_pointer`]).
    pub(crate) fn write_names(&self, built: &mut Value, names: Vec<Name>) -> Result<(), PathError> {
        let root = openehr_rm::v1_2::typing::RmType::simple(self.root().rm_type());
        for (path, name) in names {
            let node = path.segments.split_last().and_then(|(_, node)| {
                let found = self.navigator().descend(&Instance::root(built), node);
                found.first().map(Instance::pointer)
            });
            if let Some(Value::Object(node)) = node.and_then(|node| built.pointer_mut(&node)) {
                node.insert(String::from("name"), name);
                continue;
            }
            openehr_rm::v1_2::paths::write::set_at_path(built, &root, &path, name).map_err(
                |source| PathError::NameWrite {
                    template_id: self.template_id().to_owned(),
                    path: path.to_string(),
                    source: Box::new(source),
                },
            )?;
        }
        Ok(())
    }

    /// Builds a canonical composition from a FLAT document.
    ///
    /// FLAT (simSDT) is the single-level serialization whose keys are template
    /// paths (Simplified Formats, §Flat format), the second form a composition
    /// is exchanged in. `now` is the caller's current timestamp, used for the
    /// `ctx/time` default alone; this crate reads no clock.
    /// The `rm_version` follows [`Self::build_composition`].
    ///
    /// # Errors
    ///
    /// Returns [`PathError::CompositionBuild`] when the reader or the builder
    /// refuses the document and [`PathError::InvalidComposition`] when the
    /// result does not validate against the template.
    pub fn build_from_flat(
        &self,
        flat: &serde_json::Map<String, Value>,
        now: &str,
    ) -> Result<CanonicalComposition, PathError> {
        self.accept(self.draft_from_flat(flat, now)?)
    }

    /// Builds the canonical JSON of a FLAT document, not yet validated against
    /// the template.
    fn draft_from_flat(
        &self,
        flat: &serde_json::Map<String, Value>,
        now: &str,
    ) -> Result<Value, PathError> {
        let document = openehr_sdt::flat::sim::flat::parse_flat(flat).map_err(|source| {
            PathError::CompositionBuild {
                template_id: self.template_id().to_owned(),
                source: Box::new(source),
            }
        })?;
        crate::release::build(
            |release| {
                let options = BuildOptions::default().with_rm_version(release.spec_version());
                build_composition_with(&document, self.web_template(), now, &options)
                    .map(|composition| openehr_its::json::to_canonical_value(&composition))
                    .map_err(|source| PathError::CompositionBuild {
                        template_id: self.template_id().to_owned(),
                        source: Box::new(source),
                    })
            },
            |refusal| PathError::InvalidComposition {
                template_id: self.template_id().to_owned(),
                messages: refusal
                    .rejections()
                    .iter()
                    .map(|(generation, error)| format!("{generation}: {error}"))
                    .collect(),
                places: refusal
                    .rejections()
                    .iter()
                    .map(|(generation, _)| format!("{generation}: does not decode"))
                    .collect(),
                missing: Vec::new(),
            },
        )
    }

    /// Wraps canonical JSON a caller handed in, validated against this
    /// template.
    ///
    /// A composition that reaches the bridge from outside is validated before
    /// anything reads it, so a document of another template is a refusal
    /// rather than a read that answers nothing.
    ///
    /// # Errors
    ///
    /// Returns [`PathError::InvalidComposition`] when the document does not
    /// validate against the template.
    pub fn accept(&self, value: Value) -> Result<CanonicalComposition, PathError> {
        let findings = validate_composition(&value, self.web_template());
        self.accepted(value, &findings)
    }

    /// Wraps `value`, built to say the node `part` alone, where another composition
    /// holds the mandatory nodes it leaves out elsewhere
    /// ([`Self::build_filled`]).
    pub(super) fn accept_part(
        &self,
        value: Value,
        part: &ResolvedNode,
    ) -> Result<CanonicalComposition, PathError> {
        let part = part.aql_path().as_str();
        let mut findings = validate_composition(&value, self.web_template());
        findings.retain(|finding| !missing_beside(part, finding));
        self.accepted(value, &findings)
    }

    /// Wraps `value`, which validation found `findings` in.
    pub(super) fn accepted(
        &self,
        value: Value,
        findings: &[ValidationMessage],
    ) -> Result<CanonicalComposition, PathError> {
        if !findings.is_empty() {
            return Err(PathError::InvalidComposition {
                template_id: self.template_id().to_owned(),
                messages: findings
                    .iter()
                    .map(|finding| format!("{}: {}", finding.path, finding.message))
                    .collect(),
                places: findings.iter().map(place_of).collect(),
                missing: findings
                    .iter()
                    .filter(|finding| finding.kind == ValidationKind::Required)
                    .map(|finding| finding.path.clone())
                    .collect(),
            });
        }
        Ok(CanonicalComposition {
            value,
            template_id: self.template_id().to_owned(),
            generation: self.generation(),
        })
    }

    /// Returns `composition` as a FLAT document.
    ///
    /// The template drives the walk, so the result is the same content in the
    /// other serialization (Simplified Formats,
    /// §Conversion Between Formats).
    ///
    /// # Errors
    ///
    /// Returns [`PathError::TemplateMismatch`] when the composition was built
    /// against another template and [`PathError::CompositionFlatten`] when the
    /// flattener refuses it.
    pub fn flatten(
        &self,
        composition: &CanonicalComposition,
    ) -> Result<serde_json::Map<String, Value>, PathError> {
        if composition.document_template_id() != self.template_id() {
            return Err(PathError::TemplateMismatch {
                expected: self.template_id().to_owned(),
                found: composition.document_template_id().to_owned(),
            });
        }
        let document = openehr_sdt::flat::flatten::flatten_composition(
            &composition.value,
            self.web_template(),
        )
        .map_err(|source| PathError::CompositionFlatten {
            template_id: self.template_id().to_owned(),
            source: Box::new(source),
        })?;
        Ok(openehr_sdt::flat::sim::flat::emit_flat(&document))
    }

    /// Reads the value of one node out of a composition.
    ///
    /// The occurrences name the instance of each repeating node on the way to
    /// the target, outermost first, and become the positional predicates of
    /// the path the canonical JSON is navigated with.
    ///
    /// A value node of a polymorphic `ELEMENT` reads only a value of its own
    /// class ([`WebTemplateIndex::alternatives`]).
    ///
    /// # Errors
    ///
    /// Returns [`PathError::TemplateMismatch`] when the composition was built
    /// against another template, [`PathError::UnknownNode`] when the node
    /// belongs to another template, [`PathError::OccurrenceCount`] when the
    /// occurrences do not match the repeating nodes above it, and
    /// [`PathError::UntypedAlternative`] when the value of a polymorphic
    /// `ELEMENT` names no `_type`.
    pub fn read<D: CanonicalDocument + ?Sized>(
        &self,
        composition: &D,
        node: &ResolvedNode,
        occurrences: &[RmPosition],
    ) -> Result<Option<Value>, PathError> {
        let path = self.instance_in(composition.document_template_id(), node, occurrences)?;
        let Some(value) = self.walk(composition, &path.segments) else {
            return Ok(None);
        };
        Ok(self.belongs(node, &value)?.then_some(value))
    }

    /// Returns whether a composition holds a value at one instance of a node's
    /// path, of the node's class or of another alternative of its `ELEMENT`.
    ///
    /// # Errors
    ///
    /// The errors of [`WebTemplateIndex::read`], less the untyped value.
    pub fn holds<D: CanonicalDocument + ?Sized>(
        &self,
        composition: &D,
        node: &ResolvedNode,
        occurrences: &[RmPosition],
    ) -> Result<bool, PathError> {
        let path = self.instance_in(composition.document_template_id(), node, occurrences)?;
        Ok(self.find(composition, &path.segments).is_some())
    }

    /// Reads the `ELEMENT` a value node sits in out of a composition.
    ///
    /// The Web Template compacts an `ELEMENT` into the node of its value, whose
    /// `aqlPath` ends in `/value`, so the `LOCATABLE` attributes of the element
    /// (`links`, `null_flavour`, the openEHR RM `ELEMENT` and `LOCATABLE`
    /// classes) sit one step above what [`WebTemplateIndex::read`] returns.
    /// Simplified Formats writes both on one FLAT node ("there is no difference
    /// between an ELEMENT and its value", master05 §ELEMENT).
    ///
    /// # Errors
    ///
    /// The errors of [`WebTemplateIndex::read`], and
    /// [`PathError::NotAnElementValue`] when the node's `aqlPath` does not end
    /// in the `value` of an element.
    pub fn read_element<D: CanonicalDocument + ?Sized>(
        &self,
        composition: &D,
        node: &ResolvedNode,
        occurrences: &[RmPosition],
    ) -> Result<Option<Value>, PathError> {
        let path = self.instance_in(composition.document_template_id(), node, occurrences)?;
        let element = match path.segments.split_last() {
            Some((last, element))
                if last.attribute == "value" && last.predicate.archetype_node_id.is_none() =>
            {
                element
            }
            _ => {
                return Err(PathError::NotAnElementValue {
                    aql_path: node.aql_path().as_str().to_owned(),
                });
            }
        };
        Ok(self.walk(composition, element))
    }

    /// Reads the object that holds one instance of a node out of a
    /// composition, one attribute above it.
    ///
    /// The Web Template keeps the mandatory `time` of a single `EVENT` it
    /// collapses into its `OBSERVATION` and no node of the event itself
    /// (Simplified Formats master04 §"Conditionally Collapsed Wrapper
    /// Types"), so the event's class and attributes sit in the object that
    /// holds that leaf. The root of a composition has no holder, and reads as
    /// `None`.
    ///
    /// # Errors
    ///
    /// The errors of [`WebTemplateIndex::read`], less the untyped value.
    pub fn read_holder<D: CanonicalDocument + ?Sized>(
        &self,
        composition: &D,
        node: &ResolvedNode,
        occurrences: &[RmPosition],
    ) -> Result<Option<Value>, PathError> {
        let path = self.instance_in(composition.document_template_id(), node, occurrences)?;
        let Some((_, holder)) = path.segments.split_last() else {
            return Ok(None);
        };
        Ok(self.walk(composition, holder))
    }

    /// Returns the path that names one instance of `node` in a composition,
    /// or `None` when the composition does not hold that instance.
    ///
    /// The path follows the node's template path. At a repeating node, the
    /// first instance keeps the template's predicate (the archetype node id
    /// and, where the template names the node, its name) and a later one
    /// takes the 1-based positional predicate of its place in the container,
    /// as openEHR BASE Release 1.2.0, Paths and Locators, §Using Positional
    /// Parameters, defines it, so the path parses and navigates back to the
    /// instance. Keeping the first instance's predicate means a composition
    /// that gains a second instance does not rename its first (no
    /// specification governs the rendering: our own design).
    ///
    /// # Errors
    ///
    /// The errors of [`WebTemplateIndex::read`], less the untyped value.
    pub fn entry_path<D: CanonicalDocument + ?Sized>(
        &self,
        composition: &D,
        node: &ResolvedNode,
        occurrences: &[RmPosition],
    ) -> Result<Option<RmPath>, PathError> {
        let path = self.instance_in(composition.document_template_id(), node, occurrences)?;
        let found = self.navigator().instances(composition.document(), &path);
        let Some(instance) = found.first() else {
            return Ok(None);
        };
        let segments = path
            .segments
            .iter()
            .zip(instance.steps())
            .map(|(segment, step)| {
                if segment
                    .predicate
                    .position
                    .is_some_and(|position| position > 1)
                {
                    PathSegment {
                        attribute: segment.attribute.clone(),
                        predicate: openehr_rm::v1_2::paths::Predicate {
                            position: step.index().and_then(|index| index.checked_add(1)),
                            ..openehr_rm::v1_2::paths::Predicate::default()
                        },
                        descendant: false,
                    }
                } else {
                    step.segment().clone()
                }
            })
            .collect();
        Ok(Some(RmPath {
            absolute: path.absolute,
            segments,
        }))
    }

    /// Returns the JSON pointer (RFC 6901) of one instance of `node` in a
    /// composition, or `None` when the composition does not hold that instance.
    ///
    /// [`WebTemplateIndex::entry_path`] names the instance in the terms of the
    /// template, which are not always those of the data: an ADL 2 template says
    /// `problem_diagnosis.v1` where the data says `problem_diagnosis.v1.0.0`,
    /// and an instance may be renamed. The pointer is where the instance is.
    ///
    /// # Errors
    ///
    /// The errors of [`WebTemplateIndex::entry_path`].
    pub fn entry_pointer<D: CanonicalDocument + ?Sized>(
        &self,
        composition: &D,
        node: &ResolvedNode,
        occurrences: &[RmPosition],
    ) -> Result<Option<String>, PathError> {
        let path = self.instance_in(composition.document_template_id(), node, occurrences)?;
        let found = self.navigator().instances(composition.document(), &path);
        Ok(found.first().map(Instance::pointer))
    }

    /// Returns a copy of what `document` holds at the instance path `segments`
    /// ([`Self::find`]), without a time below it that the document does not show.
    fn walk<D: CanonicalDocument + ?Sized>(
        &self,
        document: &D,
        segments: &[PathSegment],
    ) -> Option<Value> {
        let instance = self.find(document, segments)?;
        let mut value = instance.value().clone();
        if let Some(unstated) = document.unstated() {
            unstated.leave_out(&mut value, document.document(), instance.steps());
        }
        Some(value)
    }

    /// Walks the instance path `segments` down a canonical document to the
    /// first instance it reaches, in document order.
    ///
    /// NOTE: no specification governs this: our own design, an absent optional
    /// node is a legitimate absence and never a defect, so it reads as `None`.
    /// So does a composer nobody stated ([`crate::composition::audit`]), and so
    /// does a time the document does not show (`unstated` of it).
    fn find<'d, D: CanonicalDocument + ?Sized>(
        &self,
        document: &'d D,
        segments: &[PathSegment],
    ) -> Option<Instance<'d>> {
        let root = document.document();
        let composer = segments
            .first()
            .is_some_and(|segment| segment.attribute == "composer");
        if composer && composer_is_filled(root) {
            return None;
        }
        let found = self.navigator().descend(&Instance::root(root), segments);
        let instance = found.into_iter().next()?;
        let hidden = document
            .unstated()
            .is_some_and(|unstated| unstated.hides(root, instance.steps()));
        (!hidden).then_some(instance)
    }

    /// Returns the FLAT key one value is written under, and what is written there:
    /// the value, without a `precision` that its node does not admit
    /// ([`Self::with_admitted_places`]).
    pub(crate) fn flat_entry(&self, value: &NodeValue) -> Result<(String, Value), PathError> {
        let written = match value.place {
            Place::Node { ref flat_id, .. } if value.sub_path.is_empty() => {
                self.with_admitted_places(flat_id, &value.value)
            }
            Place::Node { .. } | Place::Context => Cow::Borrowed(&value.value),
        };
        Ok((self.flat_key(value)?.to_string(), written.into_owned()))
    }

    /// Returns the FLAT key one value is written under.
    fn flat_key(&self, value: &NodeValue) -> Result<FlatKey, PathError> {
        let mut segments = Vec::new();
        let flat_id = match value.place {
            // NOTE: Simplified Formats master04 §Context, a context field is
            // spelled under the `ctx/` prefix.
            Place::Context => {
                segments.push(Segment {
                    name: String::from("ctx"),
                    index: None,
                });
                "ctx"
            }
            Place::Node {
                ref flat_id,
                ref occurrences,
            } => {
                let chain = self.chain(flat_id)?;
                let repeating = chain.iter().filter(|entry| entry.node().repeats()).count();
                if repeating != occurrences.len() {
                    return Err(PathError::OccurrenceCount {
                        flat_id: flat_id.as_str().to_owned(),
                        expected: repeating,
                        given: occurrences.len(),
                    });
                }
                let mut positions = occurrences.iter();
                for entry in chain {
                    // NOTE: the FLAT instance index is 0-based (Simplified
                    // Formats, §Instance Indexing), so the position converts.
                    let index = if entry.node().repeats() {
                        positions
                            .next()
                            .map(|&position| FlatIndex::from(position).get())
                    } else {
                        None
                    };
                    segments.push(Segment {
                        name: entry.id().to_owned(),
                        index,
                    });
                }
                flat_id.as_str()
            }
        };
        segments.extend(value.sub_path.iter().cloned());
        let key = FlatKey {
            segments,
            suffixes: value.suffixes.clone(),
        };
        let past = key
            .segments
            .iter()
            .map(|segment| segment.index)
            .chain(key.suffixes.iter().map(|suffix| suffix.index))
            .flatten()
            .find(|&index| index > MAX_INSTANCE_INDEX);
        if let Some(index) = past {
            return Err(PathError::InstanceIndex {
                flat_id: flat_id.to_owned(),
                index,
                max: MAX_INSTANCE_INDEX,
            });
        }
        Ok(key)
    }

    /// Returns the path of one instance of `node` in a composition built
    /// against the template `template_id`, with its positions set.
    pub(crate) fn instance_in(
        &self,
        template_id: &str,
        node: &ResolvedNode,
        occurrences: &[RmPosition],
    ) -> Result<RmPath, PathError> {
        if template_id != self.template_id() {
            return Err(PathError::TemplateMismatch {
                expected: self.template_id().to_owned(),
                found: template_id.to_owned(),
            });
        }
        self.instance_path(node, occurrences)
    }

    /// Returns the path of one instance of `node`, with its positions set.
    pub(crate) fn instance_path(
        &self,
        node: &ResolvedNode,
        occurrences: &[RmPosition],
    ) -> Result<RmPath, PathError> {
        let chain = self.chain(node.flat_id())?;
        let repeating: Vec<usize> = chain
            .iter()
            .filter(|entry| entry.node().repeats())
            .filter_map(|entry| position_segment(entry.path()))
            .collect();
        if repeating.len() != occurrences.len() {
            return Err(PathError::OccurrenceCount {
                flat_id: node.flat_id().as_str().to_owned(),
                expected: repeating.len(),
                given: occurrences.len(),
            });
        }
        let mut path = chain
            .last()
            .map(|entry| entry.path().clone())
            .ok_or_else(|| PathError::UnknownNode {
                template_id: self.template_id().to_owned(),
                flat_id: node.flat_id().as_str().to_owned(),
            })?;
        for (&segment, &position) in repeating.iter().zip(occurrences.iter()) {
            if let Some(target) = path.segments.get_mut(segment) {
                target.predicate.position = usize::try_from(position.get()).ok();
            }
        }
        Ok(path)
    }
}

/// Returns the segment of `path` a repeat of its node applies to.
///
/// The Web Template compacts the RM levels an archetype leaves unconstrained
/// (Simplified Formats, §Level Removal), so a node's own path may end below
/// the container that repeats. The repeat applies to the deepest segment
/// carrying an archetype node id, which is that container. No specification
/// governs this mapping: it is FerroBRIDGE's own rule.
fn position_segment(path: &RmPath) -> Option<usize> {
    path.segments
        .iter()
        .rposition(|segment| segment.predicate.archetype_node_id.is_some())
        .or_else(|| path.segments.len().checked_sub(1))
}

/// Whether `finding` says only that a mandatory node is missing outside the
/// node at the `aqlPath` `part`.
fn missing_beside(part: &str, finding: &ValidationMessage) -> bool {
    let within = finding
        .path
        .strip_prefix(part)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    finding.kind == ValidationKind::Required && !within
}

#[cfg(test)]
mod tests {
    use openehr_sdt::rm_instance::ValidationKind;
    use openehr_sdt::rm_instance::ValidationMessage;

    use super::missing_beside;

    #[test]
    fn a_part_answers_for_itself_and_for_nothing_mandatory_beside_it() {
        const PART: &str = "/content[at0001]/items[at0002,'Analyte']";
        for (path, kind, passes) in [
            (
                "/content[at0001]/items[at0005]/value",
                ValidationKind::Required,
                true,
            ),
            (
                "/content[at0001]/items[at0002,'Analyte 2']",
                ValidationKind::Required,
                true,
            ),
            (PART, ValidationKind::Required, false),
            (
                "/content[at0001]/items[at0002,'Analyte']/items[at0024]/value",
                ValidationKind::Required,
                false,
            ),
            (
                "/content[at0001]/items[at0005]/value",
                ValidationKind::WrongType,
                false,
            ),
            ("/content[0]/data", ValidationKind::Invariant, false),
        ] {
            let finding = ValidationMessage {
                path: path.to_owned(),
                message: String::from("synthetic"),
                kind,
            };
            assert_eq!(passes, missing_beside(PART, &finding), "{path} {kind:?}");
        }
    }
}
