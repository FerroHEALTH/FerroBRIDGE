// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The entries of a composition one program maps, and the paths that name
//! them.
//!
//! An entry is one occurrence of the archetype the start model mapping of a
//! program declares, wherever the template places it: a `content` item, an
//! item of a `SECTION` at any depth, or an instance repeating below another
//! entry. A context whose start is a composition model maps the composition
//! itself (`types-of-mapping-files/composition-element.adoc`). The entries
//! and their paths are the ones the engine's `$tofhir` names
//! ([`fhirconnect::engine::traverse::occurrence::occurrences`]), so the
//! facade derives the deterministic id the operation answers for the same
//! occurrence (FHIRconnect v1.0.0 `engine/id-management.adoc`, §Deterministic
//! IDs). The identity map keys each entry by [`Entry::identity_path`], and
//! [`entry_named`] reads a recorded path back to its entry.

#![expect(
    clippy::disallowed_types,
    reason = "the FHIR facade reads and writes FHIR resources as JSON at its wire"
)]

use std::borrow::Cow;

use fhirconnect::engine::arrival::Place;
use fhirconnect::engine::traverse::error::EngineError;
use fhirconnect::engine::traverse::groups::Standing;
use fhirconnect::engine::traverse::groups::Unnamed;
use fhirconnect::engine::traverse::groups::reads_names;
use fhirconnect::engine::traverse::groups::unnamed_events;
use fhirconnect::engine::traverse::occurrence::occurrences;
use fhirconnect::resolve::program::Program;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::index::ResolvedNode;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::template::PathError;
use openehr_rm::v1_2::paths::RmPath;

/// Where in a composition one entry a program maps sits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The path of the entry, as the engine renders it.
    rendered: String,
    /// What the engine makes the id of the entry of.
    name: String,
    /// The JSON pointer of the entry in the composition it was named in, empty
    /// for the composition itself.
    pointer: String,
    /// The pointers of every other entry of the same program there.
    others: Vec<String>,
    /// The 1-based place of the entry among the program's entries.
    ordinal: usize,
    /// The place in template order of the program's root the entry sits
    /// under.
    root: usize,
    /// Whether the entry is about the patient.
    about_patient: bool,
    /// Whether the condition of the program's context holds at the entry.
    admitted: bool,
    /// How the entry stands to the results beside it, as a result of a panel.
    standing: Option<Standing>,
    /// The standing that makes its resource say less than the record.
    beside: Option<Standing>,
    /// What it says of its events, as a laboratory entry with several that no name
    /// tells apart.
    unnamed_events: Option<Unnamed>,
}

/// Why the entries of a composition cannot be named.
#[derive(Debug, thiserror::Error)]
pub enum EntryError {
    /// The engine could not name the occurrences of the start archetype.
    #[error("the occurrences of the program's start archetype cannot be named")]
    Engine(#[source] EngineError),
    /// The template could not answer for a place of the composition.
    #[error("a place of the composition cannot be read")]
    Place(#[source] PathError),
}

impl Entry {
    /// Returns the 1-based place of the entry among the program's entries.
    #[must_use]
    pub const fn ordinal(&self) -> usize {
        self.ordinal
    }

    /// Returns the place in template order of the program's root the entry
    /// sits under ([`Program::roots`]), the root an update of its resource
    /// writes under ([`Program::writing_at`]).
    #[must_use]
    pub const fn root(&self) -> usize {
        self.root
    }

    /// Whether the entry is about the patient; one about somebody else is no
    /// resource of the patient ([`openehr_mapping_core::subject`]).
    #[must_use]
    pub const fn is_about_patient(&self) -> bool {
        self.about_patient
    }

    /// Whether the condition of the program's context holds at the entry
    /// ([`occurrences`]); one it does not hold at is no
    /// resource of the context.
    #[must_use]
    pub const fn is_admitted(&self) -> bool {
        self.admitted
    }

    /// Returns how the entry stands to the results beside it, `None` for one that
    /// is no result of a panel.
    #[must_use]
    pub const fn standing(&self) -> Option<Standing> {
        self.standing
    }

    /// Returns what the record holds of the laboratory results beside the entry, or in
    /// it, that a resource of it does not say ([`Standing::uncarried`]).
    #[must_use]
    pub fn uncarried(&self) -> Option<&'static str> {
        self.beside.and_then(Standing::uncarried)
    }

    /// Returns what the entry says of its events when it is a laboratory entry with
    /// several that no name tells apart ([`unnamed_events`]) and the program reads
    /// those names (`unnamed_in`).
    #[must_use]
    pub const fn unnamed_events(&self) -> Option<Unnamed> {
        self.unnamed_events
    }

    /// Whether the entry `part` stands in this one, in the same composition.
    #[must_use]
    pub fn surrounds(&self, part: &Self) -> bool {
        part.pointer
            .strip_prefix(&self.pointer)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    }

    /// Returns the path of the entry.
    ///
    /// At a repeating node the first instance keeps the template's predicate
    /// and every later one takes its 1-based place in the container, as
    /// openEHR BASE Release 1.2.0, Paths and Locators, §Using Positional
    /// Parameters, defines it, so the path parses back and navigates to the
    /// entry; the composition itself is `/`.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.rendered
    }

    /// Returns what the identity map keys the entry by, the entry path the
    /// deterministic id derives from
    /// ([`fhirconnect::engine::traverse::occurrence::StartOccurrence::name`]).
    ///
    /// That is [`Self::path`], and for an analyte or a specimen of a laboratory
    /// report what identifies it, since its place may come to be another one's.
    #[must_use]
    pub fn identity_path(&self) -> &str {
        &self.name
    }

    /// Whether the entry is named by what identifies it and not by its place.
    #[must_use]
    pub fn is_identified(&self) -> bool {
        self.name != self.rendered
    }

    /// Returns `composition` with every other entry of the program removed,
    /// wherever it sits, so the program maps this entry alone.
    #[must_use]
    pub fn isolate(&self, composition: &CanonicalComposition) -> CanonicalComposition {
        if self.is_alone() {
            return composition.clone();
        }
        let mut value = composition.value().clone();
        for other in &self.others {
            if let Some(slot) = value.pointer_mut(other) {
                *slot = serde_json::Value::String(String::from(REMOVED));
            }
        }
        sweep(&mut value);
        CanonicalComposition::new(value, composition.template_id(), composition.generation())
    }

    /// Returns `composition` as a mapping of this entry reads it: the entry
    /// alone ([`Self::isolate`]), copied only when it holds another one.
    #[must_use]
    pub fn view<'c>(&self, composition: &'c CanonicalComposition) -> Cow<'c, CanonicalComposition> {
        if self.is_alone() {
            Cow::Borrowed(composition)
        } else {
            Cow::Owned(self.isolate(composition))
        }
    }

    /// Whether the program maps no other entry of the composition.
    const fn is_alone(&self) -> bool {
        self.pointer.is_empty() || self.others.is_empty()
    }

    /// Returns the JSON pointer of the entry in the composition it was named in, empty for
    /// the composition itself.
    #[must_use]
    pub fn pointer(&self) -> &str {
        &self.pointer
    }

    /// Returns the entry's item in `composition`.
    #[must_use]
    pub fn item<'c>(&self, composition: &'c CanonicalComposition) -> Option<&'c serde_json::Value> {
        composition.value().pointer(&self.pointer)
    }

    /// Returns `composition` with the entry's item replaced by `item`, and
    /// every other item and field as it stands, or nothing
    /// when the composition holds nothing where the entry was found.
    ///
    /// An update of one entry's resource replaces that entry alone, because
    /// every other entry is a resource of its own (no specification governs
    /// how one entry is spliced into a composition: our own design).
    #[must_use]
    pub fn replaced(
        &self,
        composition: &CanonicalComposition,
        item: serde_json::Value,
    ) -> Option<CanonicalComposition> {
        let mut value = composition.value().clone();
        *value.pointer_mut(&self.pointer)? = item;
        Some(CanonicalComposition::new(
            value,
            composition.template_id(),
            composition.generation(),
        ))
    }

    /// Whether the entry's item in `composition` is `node` or holds it.
    ///
    /// `composition` is the document the entry was found in, or the same one as
    /// `node` is written, such as the row of a CDR that holds both.
    #[must_use]
    pub fn holds(&self, composition: &serde_json::Value, node: &serde_json::Value) -> bool {
        composition
            .pointer(&self.pointer)
            .is_some_and(|item| contains(item, node))
    }
}

/// The marker an entry [`Entry::isolate`] removes stands as until the sweep.
///
/// A canonical composition holds no string inside a container of `LOCATABLE`
/// nodes, so the marker cannot collide with content (no specification
/// governs this: our own design).
const REMOVED: &str = "\u{0}ferrobridge-removed-entry";

/// Removes every [`REMOVED`] marker from the containers of `value`.
fn sweep(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Array(items) => {
            items.retain(|item| item.as_str() != Some(REMOVED));
            items.iter_mut().for_each(sweep);
        }
        serde_json::Value::Object(members) => members.values_mut().for_each(sweep),
        _ => {}
    }
}

/// Whether `value` is `node` or holds it at any depth.
pub(crate) fn contains(value: &serde_json::Value, node: &serde_json::Value) -> bool {
    if same(value, node) {
        return true;
    }
    match value {
        serde_json::Value::Object(members) => members.values().any(|child| contains(child, node)),
        serde_json::Value::Array(items) => items.iter().any(|child| contains(child, node)),
        _ => false,
    }
}

/// Returns the template nodes at `path`, whose steps each name an attribute and a node id, an
/// `ELEMENT` also as the node of its value.
pub(crate) fn nodes_at<'i>(index: &'i WebTemplateIndex, path: &str) -> Vec<&'i ResolvedNode> {
    let at = |path: &str| {
        path.parse::<RmPath>()
            .map_or_default(|path| index.all_at_rm_path(&path))
    };
    let own = at(path);
    if own.is_empty() {
        at(&format!("{path}/value"))
    } else {
        own
    }
}

/// Returns the name the template gives the node at `path`, never the one the record gives
/// it, which can hold what a person typed.
pub(crate) fn name_at(index: &WebTemplateIndex, path: &str) -> Option<String> {
    let node = *nodes_at(index, path).first()?;
    let name = node.flat_id().as_str().rsplit('/').next()?;
    Some(name.replace('_', " "))
}

/// Whether `one` and `other` are one node of a record, however each is written.
///
/// A number is what it says: `140` and `140.0` are one `Real`. A `_type` or a
/// `null` on one side alone says nothing of the node: canonical JSON names the type
/// where it differs from the one the definition gives (ITS-REST 1.1.0 overview,
/// `_type`), and a node selected on its own has no definition around it.
pub(crate) fn same(one: &serde_json::Value, other: &serde_json::Value) -> bool {
    use serde_json::Value;
    let silent = |name: &str, held: &Value| name == "_type" || held.is_null();
    match (one, other) {
        (Value::Number(a), Value::Number(b)) => {
            let value = serde_json::Number::as_f64;
            a == b || (value(a).zip(value(b))).is_some_and(|(a, b)| a.total_cmp(&b).is_eq())
        }
        (Value::Object(a), Value::Object(b)) => {
            a.iter().all(|(name, held)| {
                b.get(name)
                    .map_or_else(|| silent(name, held), |other| same(held, other))
            }) && b
                .iter()
                .all(|(name, held)| a.contains_key(name) || silent(name, held))
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
        }
        _ => one == other,
    }
}

/// Returns the first entry of `program` in `composition`.
///
/// A composition with no such entry answers `None`: the program mapped no entry
/// of its own archetype, which the caller reports rather than papering over.
///
/// # Errors
///
/// Returns [`EntryError`] when the entries cannot be named.
pub fn entry_of(
    program: &Program,
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
) -> Result<Option<Entry>, EntryError> {
    Ok(entries_of(program, index, composition)?.into_iter().next())
}

/// Returns every entry of `program` in `composition`, in document order,
/// named as the engine's `$tofhir` names each occurrence.
///
/// # Errors
///
/// Returns [`EntryError`] when the template cannot answer for the start
/// archetype.
pub fn entries_of(
    program: &Program,
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
) -> Result<Vec<Entry>, EntryError> {
    let found = occurrences(
        program,
        &fhir_types::r4::schema::SCHEMAS,
        index,
        composition,
    )
    .map_err(EntryError::Engine)?;
    Ok(found
        .iter()
        .zip(1_usize..)
        .map(|(occurrence, ordinal)| Entry {
            others: found
                .iter()
                .zip(1_usize..)
                .filter(|(_, place)| *place != ordinal)
                .map(|(other, _)| other.pointer().to_owned())
                .collect(),
            rendered: occurrence.path().to_owned(),
            name: occurrence.name().to_owned(),
            pointer: occurrence.pointer().to_owned(),
            ordinal,
            root: occurrence.root(),
            about_patient: occurrence.is_about_patient(),
            admitted: occurrence.is_admitted(),
            standing: occurrence.standing(),
            beside: occurrence.beside(),
            unnamed_events: unnamed_in(composition, occurrence.pointer())
                .filter(|_| reads_names(program)),
        })
        .collect())
}

/// The start of the id of each version of the template the set `hl7v2-laboratory` stores a
/// report under.
const OF_HL7V2: &str = "ferrobridge_laboratory_report.v";

/// Returns what the entry at the JSON pointer `place` of `composition` says of its events
/// when it is a laboratory entry with several that no name tells apart
/// ([`unnamed_events`]), and the whole composition at the empty one.
///
/// Every release that writes several events for a report from HL7 v2 names the panels among
/// them, so such a record without names is never one report of an earlier release.
pub(crate) fn unnamed_in(composition: &CanonicalComposition, place: &str) -> Option<Unnamed> {
    let unnamed = unnamed_events(composition.value().pointer(place)?)?;
    let is_of_hl7v2 = composition.template_id().starts_with(OF_HL7V2);
    Some(if is_of_hl7v2 {
        Unnamed::Beside
    } else {
        unnamed
    })
}

/// Returns the entry the recorded `path` names in `composition`, as
/// [`Entry::identity_path`] wrote it.
///
/// # Errors
///
/// Returns [`EntryError`] when the entries cannot be named.
pub fn entry_named(
    program: &Program,
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
    path: &str,
) -> Result<Option<Entry>, EntryError> {
    Ok(entries_of(program, index, composition)?
        .into_iter()
        .find(|entry| entry.name == path))
}

/// Returns the value `composition` holds at `place`, where a run wrote one.
///
/// # Errors
///
/// Returns [`EntryError::Place`] when the template cannot answer for it.
pub fn value_at(
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
    place: &Place,
) -> Result<Option<serde_json::Value>, EntryError> {
    index
        .node_by_flat_id(place.node())
        .and_then(|node| index.read(composition, node, place.positions()))
        .map_err(EntryError::Place)
}

/// Returns the archetype the start model mapping of `program` declares, the
/// archetype of every entry [`entries_of`] reads.
#[must_use]
pub fn archetype_of(program: &Program) -> Option<String> {
    program
        .models()
        .iter()
        .find(|model| model.name() == program.start())
        .and_then(|model| model.archetype())
        .map(ToString::to_string)
}

#[cfg(test)]
mod tests {
    use super::Entry;
    use super::REMOVED;
    use super::sweep;
    use super::unnamed_in;
    use fhirconnect::engine::traverse::groups::Unnamed;
    use openehr_mapping_core::composition::CanonicalComposition;
    use openehr_mapping_core::template::Generation;

    /// The archetype every case below looks for.
    const DIAGNOSIS: &str = "openEHR-EHR-EVALUATION.problem_diagnosis.v1";

    /// The section the nested cases hold their entries in.
    const SECTION: &str = "openEHR-EHR-SECTION.adhoc.v1";

    /// Returns a composition carrying `items` under `content`.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn composition(items: &serde_json::Value) -> CanonicalComposition {
        CanonicalComposition::new(
            serde_json::json!({ "_type": "COMPOSITION", "content": items }),
            "ferrobridge.diagnose.v1",
            Generation::Adl14,
        )
    }

    /// Returns the entry of [`nested`] at the 1-based place `ordinal`.
    fn entry(ordinal: usize) -> Entry {
        Entry {
            rendered: nested_paths()[ordinal - 1].clone(),
            name: nested_paths()[ordinal - 1].clone(),
            pointer: NESTED[ordinal - 1].to_owned(),
            others: NESTED
                .iter()
                .zip(1_usize..)
                .filter(|(_, place)| *place != ordinal)
                .map(|(other, _)| (*other).to_owned())
                .collect(),
            ordinal,
            root: 0,
            about_patient: true,
            admitted: true,
            standing: None,
            beside: None,
            unnamed_events: None,
        }
    }

    /// Two diagnoses inside one section, beside a third outside it.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn nested() -> CanonicalComposition {
        composition(&serde_json::json!([
            {
                "archetype_node_id": SECTION,
                "items": [
                    { "archetype_node_id": DIAGNOSIS, "n": 1 },
                    { "archetype_node_id": "openEHR-EHR-OBSERVATION.other.v1" },
                    { "archetype_node_id": DIAGNOSIS, "n": 2 }
                ]
            },
            { "archetype_node_id": DIAGNOSIS, "n": 3 }
        ]))
    }

    /// Where the three entries of [`nested`] are.
    const NESTED: [&str; 3] = ["/content/0/items/0", "/content/0/items/2", "/content/1"];

    /// The three entry paths of [`nested`], as the engine renders them.
    fn nested_paths() -> [String; 3] {
        [
            format!("/content[{SECTION}]/items[{DIAGNOSIS}]"),
            format!("/content[{SECTION}]/items[3]"),
            format!("/content[{DIAGNOSIS}]"),
        ]
    }

    #[test]
    fn an_entry_inside_a_section_is_read_at_its_path() {
        let held = nested();
        for (place, expected) in [1, 2, 3].into_iter().zip([1, 2, 3]) {
            let one = entry(place);
            assert_eq!(
                Some(&serde_json::json!(expected)),
                one.item(&held).and_then(|item| item.get("n")),
                "{}",
                one.identity_path()
            );
        }
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn an_isolated_entry_is_the_only_entry_left_at_any_depth() {
        let held = nested();
        let second = entry(2);
        let isolated = second.isolate(&held);
        assert_eq!(
            &serde_json::json!([
                {
                    "archetype_node_id": SECTION,
                    "items": [
                        { "archetype_node_id": "openEHR-EHR-OBSERVATION.other.v1" },
                        { "archetype_node_id": DIAGNOSIS, "n": 2 }
                    ]
                }
            ]),
            isolated.value().get("content").expect("content")
        );
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn a_replaced_entry_leaves_every_other_item_as_it_stood() {
        let held = nested();
        let second = entry(2);
        let replaced = second
            .replaced(
                &held,
                serde_json::json!({ "archetype_node_id": DIAGNOSIS, "n": 9 }),
            )
            .expect("the entry is there");
        let mut expected = held.value().clone();
        expected["content"][0]["items"][2]["n"] = serde_json::json!(9);
        assert_eq!(&expected, replaced.value());
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn a_node_held_by_an_entry_is_found_in_that_entry_alone() {
        let held = nested();
        let node = serde_json::json!({ "archetype_node_id": DIAGNOSIS, "n": 3 });
        assert!(entry(3).holds(held.value(), &node));
        assert!(!entry(1).holds(held.value(), &node));
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn a_node_is_the_same_however_the_record_writes_it() {
        let held = serde_json::json!({ "items": [{ "name": "a", "value": { "magnitude": 140 } }] });
        for node in [
            serde_json::json!({ "_type": "ELEMENT", "name": "a", "value": { "magnitude": 140.0 } }),
            serde_json::json!({ "name": "a", "value": { "magnitude": 140 }, "uid": null }),
        ] {
            assert!(super::contains(&held, &node), "{node}");
        }
        for node in [
            serde_json::json!({ "name": "b", "value": { "magnitude": 140 } }),
            serde_json::json!({ "name": "a", "value": { "magnitude": 141 } }),
            serde_json::json!({ "name": "a" }),
            serde_json::json!({ "name": "a", "value": { "magnitude": 140 }, "uid": "u" }),
        ] {
            assert!(!super::contains(&held, &node), "{node}");
        }
        let typed = serde_json::json!({ "_type": "DV_TEXT", "value": "a" });
        let coded = serde_json::json!({ "_type": "DV_CODED_TEXT", "value": "a" });
        assert!(!super::contains(&typed, &coded), "two types are two nodes");
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn a_report_from_hl7_v2_without_names_is_never_one_of_an_earlier_release() {
        let event = serde_json::json!({ "archetype_node_id": "at0002" });
        let held = |template: &str| {
            CanonicalComposition::new(
                serde_json::json!({ "_type": "COMPOSITION", "content": [{
                    "archetype_node_id": "openEHR-EHR-OBSERVATION.laboratory_test_result.v1",
                    "data": { "events": [event, event] }
                }] }),
                template,
                Generation::Adl14,
            )
        };
        for (template, unnamed) in [
            ("ferrobridge_laboratory_report.v1.0.0", Unnamed::Beside),
            ("ferrobridge_laboratory_report.v1.1.0", Unnamed::Beside),
            ("ferrobridge.diagnose.v1", Unnamed::Every),
        ] {
            for place in ["", "/content/0"] {
                assert_eq!(
                    Some(unnamed),
                    unnamed_in(&held(template), place),
                    "{template}"
                );
            }
        }
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn the_sweep_removes_only_the_marker() {
        let mut value = serde_json::json!({"a": [REMOVED, {"b": [REMOVED, 1]}, 2]});
        sweep(&mut value);
        assert_eq!(serde_json::json!({"a": [{"b": [1]}, 2]}), value);
    }

    /// A context whose start is a composition model maps the composition
    /// itself, so its one entry is the root, named `/`.
    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn a_composition_rooted_entry_is_the_composition_itself() {
        let held = nested();
        let root = Entry {
            rendered: String::from("/"),
            name: String::from("/"),
            pointer: String::new(),
            others: Vec::new(),
            ordinal: 1,
            root: 0,
            about_patient: true,
            admitted: true,
            standing: None,
            beside: None,
            unnamed_events: None,
        };
        assert_eq!("/", root.identity_path());
        assert_eq!(Some(held.value()), root.item(&held));
        assert_eq!(held, root.isolate(&held));
        let replaced = root
            .replaced(&held, serde_json::json!({"_type": "COMPOSITION"}))
            .expect("the composition is there");
        assert_eq!(
            &serde_json::json!({"_type": "COMPOSITION"}),
            replaced.value()
        );
    }
}
