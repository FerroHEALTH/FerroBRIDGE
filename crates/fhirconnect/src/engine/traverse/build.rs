// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The composition defaults and the build of the values a run produced.

#![expect(
    clippy::disallowed_types,
    reason = "the FHIRconnect engine reads and writes openEHR canonical JSON, the value seam of openehr-mapping-core"
)]

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use fhir_types::codec::Value;
use openehr_base::v1_3::base_types::identification::terminology_id::TerminologyId;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::composition::NodeValue;
use openehr_mapping_core::composition::RmPosition;
use openehr_mapping_core::composition::audit::COMPOSER;
use openehr_mapping_core::composition::filled::MandatoryTime;
use openehr_mapping_core::index::ResolvedNode;
use openehr_mapping_core::index::paths::AqlPath;
use openehr_mapping_core::party::PartyClass;
use openehr_mapping_core::template::PathError;
use openehr_rm::v1_2::common::generic::party_identified::PartyIdentifiedData;
use openehr_rm::v1_2::data_types::text::code_phrase::CodePhrase;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use openehr_rm::v1_2::support::terminology::openehr_terminology_group_identifiers::OpenehrTerminologyGroupIdentifiersData;

use crate::engine::arrival::Place;
use crate::engine::family;
use crate::engine::outcome::Location;
use crate::engine::outcome::Loss;
use crate::engine::outcome::Outcome;
use crate::engine::outcome::Warning;
use crate::engine::rm;
use crate::engine::rm::RmError;
use crate::engine::rm::RmValue;

use crate::tree::Occurrence;
use crate::tree::element::Table;
use crate::tree::locate::locate;

use crate::engine::traverse::Held;
use crate::engine::traverse::Routed;
use crate::engine::traverse::Run;
use crate::engine::traverse::defaults::Defaults;
use crate::engine::traverse::error::EngineError;
use crate::engine::traverse::times;
use crate::model::ast::keyword::Direction;
use crate::resolve::compile::openehr::occurrences;
use crate::resolve::program::mapping::Mapping;
use crate::resolve::program::walk_mappings;

/// The archetype path of `COMPOSITION.context`.
const CONTEXT: &str = "/context";

/// The path a defaulted health care facility is recorded under.
const HEALTH_CARE_FACILITY_PATH: &str = "/context/health_care_facility";

/// The RM type of an `INSTRUCTION` entry (RM EHR IM §INSTRUCTION).
const INSTRUCTION: &str = "INSTRUCTION";

/// Whether `value` holds nothing but extensions, such as the reason that the
/// value is absent.
fn says_nothing(value: &Value) -> bool {
    match value {
        Value::Object(members) => members.keys().all(|name| name == "extension"),
        Value::Array(items) => items.iter().all(says_nothing),
        _ => false,
    }
}

impl<'a, T: Table + ?Sized> Run<'a, T> {
    /// Fills the composition fields no mapping wrote.
    ///
    /// Returns the openEHR path of every field it filled, in the order it
    /// filled them, which is the order of the
    /// [`Loss::Defaulted`] warnings it
    /// recorded. Which fields take a default is FHIRconnect's
    /// (`engine/defaults-for-fields.adoc`); every default travels as the `ctx/`
    /// key the FLAT builder resolves (Simplified Formats, master06 §Composer,
    /// §time, §setting, §Language and Territory). `ctx/setting` carries the
    /// code and the builder takes the rubric from the openEHR terminology's
    /// [`OpenehrTerminologyGroupIdentifiersData::GROUP_ID_SETTING`] group, so
    /// the project's value is checked against the built composition.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::Template`] when the template cannot answer for a
    /// defaulted field.
    pub(super) fn apply_defaults(
        &mut self,
        defaults: &Defaults,
        start_time: &str,
    ) -> Result<Vec<String>, EngineError> {
        let mut filled = Vec::new();
        self.release_void_composer()?;
        self.fill_composer(defaults, &mut filled)?;
        self.default_context(&mut filled, "/context/start_time", "time", start_time)?;
        if let Some(node) = self.unwritten("/context/setting")? {
            let setting = defaults.setting.clone();
            self.context_keys.push(NodeValue::context(
                "setting",
                serde_json::Value::String(setting.code.clone()),
            ));
            self.expected.push((
                node.flat_id().clone(),
                RmValue::CodedText(Box::new(DvCodedText {
                    value: setting.value,
                    hyperlink: None,
                    formatting: None,
                    mappings: None,
                    language: None,
                    encoding: None,
                    defining_code: CodePhrase {
                        terminology_id: TerminologyId {
                            value: String::from(
                                OpenehrTerminologyGroupIdentifiersData::TERMINOLOGY_ID_OPENEHR,
                            ),
                        },
                        code_string: setting.code,
                        preferred_term: None,
                    },
                })),
            ));
            self.defaulted(&mut filled, "/context/setting");
        }
        for (path, attribute, default) in [
            ("/language", "language", defaults.language.as_deref()),
            ("/territory", "territory", defaults.territory.as_deref()),
        ] {
            match default {
                Some(code) => self.default_context(&mut filled, path, attribute, code)?,
                None if self.unwritten(path)?.is_some() => {
                    return Err(EngineError::UnsetCompositionAttribute { attribute });
                }
                None => {}
            }
        }
        self.declare_narratives(&mut filled)?;
        Ok(filled)
    }

    /// Fills the composer when no mapping wrote it, with the default one: whole
    /// where it has identifiers, which the `ctx/` keys cannot carry, and as those
    /// keys otherwise. One the content names is no default
    /// ([`Defaults::with_stated_composer`]).
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::Template`] when the template cannot answer for
    /// the composer.
    fn fill_composer(
        &mut self,
        defaults: &Defaults,
        filled: &mut Vec<String>,
    ) -> Result<(), EngineError> {
        let Some(node) = self.unwritten(COMPOSER)? else {
            return Ok(());
        };
        if defaults.composer_identifiers.is_empty() {
            let id = defaults.composer_id.as_ref();
            let id = id.map(|id| {
                [
                    ("composer_id", &id.id),
                    ("id_namespace", &id.namespace),
                    ("id_scheme", &id.scheme),
                ]
            });
            let name = ("composer_name", &defaults.composer);
            for (field, value) in id.into_iter().flatten().chain([name]) {
                self.context_keys.push(NodeValue::context(
                    field,
                    serde_json::Value::String(value.clone()),
                ));
            }
        } else {
            self.families.push(family::composer(
                node,
                &defaults.composer,
                defaults.composer_id.as_ref(),
                &defaults.composer_identifiers,
            ));
        }
        if !defaults.composer_is_stated {
            let mut location = Location::default().with_openehr(COMPOSER);
            if let Some(element) = self.unstated_author() {
                location = location.with_fhir(element);
            }
            self.defaulted_at(filled, COMPOSER, location);
        }
        Ok(())
    }

    /// Returns the element of the resource that gives the composer, when a
    /// mapping reads one and the resource says nobody there.
    ///
    /// An element that says somebody the run could not name is stated, so it is
    /// none.
    fn unstated_author(&self) -> Option<String> {
        let kind = self.fhir.get("resourceType")?.as_str()?;
        let target = walk_mappings(self.root.mappings())
            .filter(|mapping| mapping.direction() != Some(Direction::OpenehrToFhir))
            .filter(|mapping| {
                mapping
                    .openehr()
                    .is_some_and(|target| target.node().aql_path().as_str() == COMPOSER)
            })
            .filter_map(Mapping::fhir)
            .find(|target| target.resolved().resource() == kind)?;
        let element = locate(&Value::Null, target.resolved(), &Occurrence::default());
        let member = element.split('.').nth(1)?;
        self.fhir
            .get(member)
            .is_none_or(says_nothing)
            .then_some(element)
    }

    /// Declares every mandatory time of `draft` the run wrote no value for as a
    /// default and returns them, for the build to fill with the time of the run or
    /// the latest time the document can be of
    /// ([`openehr_mapping_core::index::WebTemplateIndex::build_filled`]).
    /// `defaulted` holds the fields declared already.
    ///
    /// # Errors
    ///
    /// Returns [`PathError`] when a written time has no place in `draft`.
    pub(super) fn declare_times(
        &mut self,
        draft: &CanonicalComposition,
        defaulted: &mut Vec<String>,
    ) -> Result<Vec<MandatoryTime>, PathError> {
        let mut stated = BTreeSet::new();
        for written in &self.written {
            let node = self.index.node_by_flat_id(&written.flat_id)?;
            if times::is_mandatory(node) {
                stated.extend(self.index.entry_pointer(draft, node, &written.positions)?);
            }
        }
        for (flat_id, positions, attribute) in &self.entry_times {
            let entry = self.index.node_by_flat_id(flat_id)?;
            let entry = self.index.entry_pointer(draft, entry, positions)?;
            stated.extend(entry.map(|entry| format!("{entry}/{attribute}")));
        }
        let mut words = BTreeMap::new();
        for worded in &self.worded_times {
            let node = self.index.node_by_flat_id(&worded.flat_id)?;
            if let Some(pointer) = self.index.entry_pointer(draft, node, &worded.positions)? {
                words.insert(pointer, worded.words.as_str());
            }
        }
        let mut starts = BTreeMap::new();
        for begun in &self.begun_times {
            let node = self.index.node_by_flat_id(&begun.flat_id)?;
            if let Some(pointer) = self.index.entry_pointer(draft, node, &begun.positions)? {
                starts.insert(pointer, begun.start.as_str());
            }
        }
        let filled: Vec<MandatoryTime> = draft
            .unstated_times(&stated)
            .into_iter()
            .map(|time| {
                let pointer = time.pointer();
                time.stated_as(words.get(&pointer).copied())
                    .filled_with(starts.get(&pointer).copied())
            })
            .collect();
        for time in &filled {
            if !defaulted.iter().any(|known| known == time.path()) {
                self.defaulted(defaulted, time.path());
            }
        }
        Ok(filled)
    }

    /// Writes the default facility as the `_health_care_facility` family of the
    /// `context` node when the template has one and no mapping wrote the
    /// family, and answers whether the composition has no `EVENT_CONTEXT` to
    /// hold it.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::Template`] when the template cannot answer for
    /// the context node.
    pub(super) fn place_facility(
        &mut self,
        defaults: &Defaults,
        filled: &mut Vec<String>,
    ) -> Result<bool, EngineError> {
        let Some(facility) = defaults.facility.as_ref() else {
            return Ok(false);
        };
        let Some(context) = self.node_at(CONTEXT)? else {
            return Ok(true);
        };
        if !self.facility_written {
            self.families
                .extend(family::health_care_facility(context, facility));
            self.defaulted(filled, HEALTH_CARE_FACILITY_PATH);
        }
        Ok(false)
    }

    /// Declares every `INSTRUCTION.narrative` the run leaves to the FLAT
    /// builder, one per instruction instance the run writes into.
    ///
    /// `narrative` is a mandatory `DV_TEXT` of `INSTRUCTION` (RM EHR IM
    /// §INSTRUCTION), and the builder fills one no key carries with a
    /// placeholder text, so the value reaches the composition without a
    /// mapping writing it. `engine/defaults-for-fields.adoc` does not list
    /// it; declaring the fill as a default is our own design, so the stored
    /// composition names it in `FEEDER_AUDIT` and the run warns.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::Template`] when the template cannot answer for
    /// a narrative node or its occurrence axes.
    fn declare_narratives(&mut self, filled: &mut Vec<String>) -> Result<(), EngineError> {
        let instructions: Vec<&'a ResolvedNode> = self
            .index
            .nodes()
            .filter(|node| node.rm_type() == INSTRUCTION)
            .collect();
        for instruction in instructions {
            let path = format!("{}/narrative", instruction.aql_path().as_str());
            let narrative = self.node_at(&path)?.map(|node| node.flat_id().clone());
            let refuse = |source: PathError| EngineError::Template {
                mapping: String::from(self.program.context().as_str()),
                node: path.clone(),
                source: Box::new(source),
            };
            let depth = occurrences(self.index, instruction).map_err(refuse)?.len();
            let within = format!("{}/", instruction.flat_id().as_str());
            let instances: BTreeSet<&[RmPosition]> = self
                .written
                .iter()
                .filter(|written| written.flat_id.as_str().starts_with(&within))
                .filter_map(|written| written.positions.get(..depth))
                .collect();
            let unwritten = instances
                .into_iter()
                .filter(|instance| {
                    !self.written.iter().any(|written| {
                        narrative.as_ref() == Some(&written.flat_id)
                            && written.positions.get(..depth) == Some(*instance)
                    })
                })
                .count();
            for _ in 0..unwritten {
                self.defaulted(filled, &path);
            }
        }
        Ok(())
    }

    /// Writes one default as the `ctx/` key `field`, when the template holds
    /// a node at `path` and nothing wrote it already.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::Template`] when the template cannot answer for
    /// the path for any reason other than holding no node at it.
    fn default_context(
        &mut self,
        filled: &mut Vec<String>,
        path: &str,
        field: &str,
        value: &str,
    ) -> Result<(), EngineError> {
        if self.unwritten(path)?.is_some() {
            self.context_keys.push(NodeValue::context(
                field,
                serde_json::Value::String(String::from(value)),
            ));
            self.defaulted(filled, path);
        }
        Ok(())
    }

    /// Records that the engine filled the field at `path`.
    fn defaulted(&mut self, filled: &mut Vec<String>, path: &str) {
        self.defaulted_at(filled, path, Location::default().with_openehr(path));
    }

    /// Records that the engine filled the field at `path`, which `location`
    /// tells the sender of.
    fn defaulted_at(&mut self, filled: &mut Vec<String>, path: &str, location: Location) {
        self.warnings.push(Warning::new(
            Loss::Defaulted {
                field: String::from(path),
            },
            location,
        ));
        filled.push(String::from(path));
    }

    /// Returns the node at `path` when the template holds one and no mapping
    /// wrote it.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::Template`] when the template cannot answer for
    /// the path for any reason other than holding no node at it.
    fn unwritten(&self, path: &str) -> Result<Option<&'a ResolvedNode>, EngineError> {
        let Some(node) = self.node_at(path)? else {
            return Ok(None);
        };
        let written = self
            .written
            .iter()
            .any(|written| written.flat_id == *node.flat_id());
        Ok((!written).then_some(node))
    }

    /// Forgets a composer the run wrote as a `PARTY_IDENTIFIED` holding no
    /// name, identifier or external reference, so the default composer
    /// applies.
    ///
    /// A FHIR `Reference` carrying only `reference` puts nothing in the
    /// party, since the demographics lookup the `PARTY_IDENTIFIED` cell of
    /// FHIRconnect names is the caller's, and the RM refuses such a party.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::Template`] when the template cannot answer for
    /// the composer for any reason other than holding no node at it.
    fn release_void_composer(&mut self) -> Result<(), EngineError> {
        let Some(node) = self.node_at(COMPOSER)? else {
            return Ok(());
        };
        self.written.retain(|written| {
            written.flat_id != *node.flat_id()
                || !matches!(written.value, Held::Value(RmValue::Party(ref party)) if void(party))
        });
        Ok(())
    }

    /// Returns the node at `path`, `None` when the template holds none.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::Template`] when the template cannot answer for
    /// the path for any reason other than holding no node at it.
    fn node_at(&self, path: &str) -> Result<Option<&'a ResolvedNode>, EngineError> {
        match self.index.node(&AqlPath::new(path)) {
            Ok(node) => Ok(Some(node)),
            // NOTE: engine/defaults-for-fields.adoc, the context "is usually
            // populated", so a template with no node at the path takes no default.
            Err(PathError::UnknownPath { .. }) => Ok(None),
            Err(source) => Err(EngineError::Template {
                mapping: String::from(self.program.context().as_str()),
                node: String::from(path),
                source: Box::new(source),
            }),
        }
    }

    /// Returns the outcome of the run that built `built`: its losses, what it read,
    /// which elements reached a value that was written and which gave way.
    pub(super) fn finished<B>(self, built: B) -> Outcome<B> {
        let written = self.written.iter().flat_map(|written| {
            let place = || Place::new(written.flat_id.clone(), written.positions.clone());
            written.from.iter().map(move |&at| (at, place()))
        });
        let (arrived, displaced) = self.arrivals.held(written);
        Outcome::new(built, self.warnings)
            .with_consumed(self.consumed)
            .with_subject(self.subject)
            .with_reads(self.reads)
            .with_arrived(arrived)
            .with_displaced(displaced)
    }

    /// Returns the values the run produced, as the composition builder wants
    /// them, with the defaults the builder takes through the `ctx/` keys.
    ///
    /// Every value travels whole as its canonical JSON under `|raw`
    /// (Simplified Formats, master04 §Raw canonical JSON), the COMPOSITION
    /// `language`, `territory` and `composer` included; each default the run
    /// expects is returned beside its node so the run can check the built
    /// composition carries it.
    pub(super) fn node_values(&self) -> Result<(Vec<NodeValue>, Vec<Routed>), EngineError> {
        let mut values = Vec::new();
        let routed = self.expected.clone();
        for written in &self.written {
            let node = self
                .index
                .node_by_flat_id(&written.flat_id)
                .map_err(|source| EngineError::Build {
                    source: Box::new(source),
                })?;
            let refuse = |source: RmError| EngineError::Rm {
                mapping: String::from(node.aql_path().as_str()),
                node: String::from(node.aql_path().as_str()),
                source: Box::new(source),
            };
            // NOTE: no specification governs a party context: our own design, a `PARTY_REF` of a
            // party node (`rm::PARTY_REFS`) travels as the node's members, which no data-type
            // cell reads whole.
            if let Held::Partial(ref object) = written.value
                && (PartyClass::from_rm_type(node.rm_type()).is_some()
                    || rm::holds_party_ref(node.rm_type()))
            {
                let mut whole = serde_json::Value::Object(object.clone());
                rm::interval::fill_flags(&mut whole, node.rm_type());
                values.push(
                    NodeValue::new(node, whole)
                        .with_occurrences(written.positions.clone())
                        .with_datum(rm::RAW),
                );
                continue;
            }
            if let Held::Partial(ref object) = written.value
                && object.contains_key(rm::carried::NAME)
                && openehr_rm::v1_2::model::is_a(node.rm_type(), crate::resolve::derive::STRUCTURAL)
            {
                values.push(family::name(node, &written.positions, object).map_err(refuse)?);
                continue;
            }
            let value = match written.value {
                Held::Canonical(ref value) => {
                    values.push(
                        NodeValue::new(node, value.clone())
                            .with_occurrences(written.positions.clone())
                            .with_datum(rm::RAW),
                    );
                    continue;
                }
                Held::Value(ref value) => value.clone(),
                Held::Partial(ref object) => {
                    let rm_type = object
                        .get("_type")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or(node.rm_type());
                    let mut whole = serde_json::Value::Object(object.clone());
                    rm::interval::fill_flags(&mut whole, rm_type);
                    RmValue::from_canonical(rm_type, node.aql_path().as_str(), &whole)
                        .map_err(refuse)?
                }
            };
            values.push(
                NodeValue::new(node, value.to_canonical().map_err(refuse)?)
                    .with_occurrences(written.positions.clone())
                    .with_datum(rm::RAW),
            );
        }
        values.extend(self.families.iter().cloned());
        values.extend(self.context_keys.iter().cloned());
        Ok((values, routed))
    }

    /// Refuses a composition whose context-set attributes do not carry the
    /// value the run wrote there whole.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::ContextAttribute`] when the built value differs
    /// from the written one, and [`EngineError::Build`] or
    /// [`EngineError::Rm`] when the built value cannot be read back.
    pub(super) fn carried_whole(
        &self,
        built: &CanonicalComposition,
        routed: &[Routed],
    ) -> Result<(), EngineError> {
        let refuse_build = |source: PathError| EngineError::Build {
            source: Box::new(source),
        };
        for (flat_id, written) in routed {
            let node = self.index.node_by_flat_id(flat_id).map_err(refuse_build)?;
            let path = node.aql_path().as_str();
            let back = self
                .index
                .read(built, node, &[])
                .map_err(refuse_build)?
                .map(|value| RmValue::from_canonical(node.rm_type(), path, &value))
                .transpose()
                .map_err(|source| EngineError::Rm {
                    mapping: String::from(self.program.context().as_str()),
                    node: String::from(path),
                    source: Box::new(source),
                })?;
            if back.as_ref() != Some(written) {
                return Err(EngineError::ContextAttribute {
                    mapping: String::from(self.program.context().as_str()),
                    node: String::from(path),
                });
            }
        }
        Ok(())
    }
}

/// Returns whether `party` holds none of `name`, `identifiers` and
/// `external_ref`.
///
/// The openEHR RM `PARTY_IDENTIFIED` requires "at least one of name,
/// identifier or `external_ref`", so such a party is no value.
fn void(party: &PartyIdentifiedData) -> bool {
    party.name.is_none() && party.identifiers.is_none() && party.external_ref.is_none()
}

#[cfg(test)]
mod tests {
    use openehr_base::v1_3::base_types::identification::generic_id::GenericId;
    use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
    use openehr_base::v1_3::base_types::identification::party_ref::PartyRef;
    use openehr_rm::v1_2::common::generic::party_identified::PartyIdentifiedData;

    use super::void;

    fn party(name: Option<&str>, external_ref: Option<PartyRef>) -> PartyIdentifiedData {
        PartyIdentifiedData {
            external_ref: external_ref.map(Box::new),
            name: name.map(String::from),
            identifiers: None,
        }
    }

    fn external_ref() -> PartyRef {
        PartyRef {
            namespace: String::from("demographics"),
            r#type: String::from("PERSON"),
            id: ObjectId::GenericId(GenericId {
                value: String::from("synthetic-practitioner-0001"),
                scheme: String::from("local"),
            }),
        }
    }

    #[test]
    fn a_composer_with_a_name_or_a_reference_is_no_void() {
        assert!(!void(&party(Some("Synthetic Recorder"), None)));
        assert!(!void(&party(None, Some(external_ref()))));
    }

    #[test]
    fn an_empty_composer_is_void() {
        assert!(void(&party(None, None)));
    }
}
