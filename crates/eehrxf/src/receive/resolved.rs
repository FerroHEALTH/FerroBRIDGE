// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a run into openEHR read of each resource of a received Bundle, and the parties of the
//! record among them (feature `openehr`).
//!
//! The engine names a resource it read by its type and id, or by the reference that led to it
//! when it has no id (`fhirconnect::engine::outcome::Location`). No specification governs this:
//! our own design.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhir_types::r4::schema::SCHEMAS;
use fhir_types::schema::Kind;
use fhir_types::schema::TypeSchema;
use fhirconnect::engine::outcome::Location;

use crate::receive::reference::{self, Entry, Target};

/// The type that names a person by a reference.
pub(super) const ROLE: &str = "PractitionerRole";

/// The types a party of the record is made of, by its name and an identifier.
pub(super) const PARTIES: [&str; 5] = [
    "Device",
    "Organization",
    "Practitioner",
    ROLE,
    "RelatedPerson",
];

/// The entries of a received Bundle and what a run read of each.
pub(super) struct Resolved<'d> {
    pub(super) entries: Vec<Entry<'d>>,
    /// The paths read in the resource of each entry.
    read: BTreeMap<usize, Vec<&'d str>>,
    /// The paths read in each contained resource, by its entry and its place in it.
    pub(super) contained: BTreeMap<(usize, usize), Vec<&'d str>>,
    /// The entries that are a party of the record.
    pub(super) parties: BTreeSet<usize>,
    /// The contained resources that are.
    pub(super) contained_parties: BTreeSet<(usize, usize)>,
    /// The words a reference gave the record as the name of a party, by the entry and the place
    /// in it of a contained one.
    pub(super) shown: BTreeMap<(usize, Option<usize>), &'d str>,
}

impl<'d> Resolved<'d> {
    /// Reads the entries of the Bundle `document` and what `reads` reached in each.
    pub(super) fn new(document: &'d Value, reads: &'d [Location]) -> Self {
        let mut resolved = Self {
            entries: document.as_object().map_or_default(reference::entries),
            read: BTreeMap::new(),
            contained: BTreeMap::new(),
            parties: BTreeSet::new(),
            contained_parties: BTreeSet::new(),
            shown: BTreeMap::new(),
        };
        for read in reads {
            let Some(path) = read.fhir() else {
                continue;
            };
            resolved.reach(read, path);
        }
        resolved.find_parties();
        resolved
    }

    /// Adds `path`, which `read` reached, to the resource it lies in.
    ///
    /// A resource is known by its type and id, one without an id by the reference that led to it,
    /// and the one the run started at by its type.
    fn reach(&mut self, read: &'d Location, path: &'d str) {
        let kind = path.split_once('.').map_or(path, |(kind, _)| kind);
        for (index, entry) in self.entries.iter().enumerate() {
            let Some(resource) = entry.resource else {
                continue;
            };
            let named = name_of(resource);
            let is_it = match (read.resource(), read.reference()) {
                (Some(id), _) => named.as_deref() == Some(id),
                (None, Some(literal)) => {
                    named.is_none()
                        && entry.full_url.is_some_and(|url| {
                            url == literal || url.ends_with(&format!("/{literal}"))
                        })
                }
                (None, None) => named.is_none() && entry.resource_type() == Some(kind),
            };
            if is_it {
                self.read.entry(index).or_default().push(path);
            }
            for (place, held) in contained(resource).enumerate() {
                if read.resource().is_some() && name_of(held).as_deref() == read.resource() {
                    self.contained.entry((index, place)).or_default().push(path);
                }
            }
        }
    }

    /// Returns the paths the run read in the resource of the entry at `index`.
    pub(super) fn read_in(&self, index: usize) -> &[&'d str] {
        self.read.get(&index).map_or(&[], Vec::as_slice)
    }

    /// Returns what the reference `value`, held by the resource of the entry at `holder`, names.
    pub(super) fn target(&self, holder: usize, value: &Value) -> Option<Target> {
        // NOTE: no specification governs this: our own design; a reference that names no single entry
        // names no resource the run read, so it carries nothing.
        let reference = value.as_object()?;
        reference::resolve_in(&self.entries, holder, reference).ok()
    }

    /// Returns whether `value`, held by the resource of the entry at `holder`, is a reference
    /// that resolves to an entry, or to a resource its holder contains, that the run read.
    pub(super) fn reaches_read(&self, holder: usize, value: &Value) -> bool {
        match self.target(holder, value) {
            Some(Target::Entry(index)) => self.read.contains_key(&index),
            Some(Target::Contained { entry, ref id }) => self
                .contained_at(entry, id)
                .is_some_and(|place| self.contained.contains_key(&(entry, place))),
            None => false,
        }
    }

    /// Returns the place of the resource with the id `id` in the one of the entry at `entry`.
    fn contained_at(&self, entry: usize, id: &str) -> Option<usize> {
        contained(self.entries.get(entry)?.resource?)
            .position(|held| held.get("id").and_then(Value::as_str) == Some(id))
    }

    /// Finds the parties of the record: the resources an element the run read refers to, and the
    /// person of such a [`ROLE`].
    fn find_parties(&mut self) {
        let mut references: Vec<(usize, &'d Value, Option<&'d str>)> = Vec::new();
        for (holder, entry) in self.entries.iter().enumerate() {
            let read = self.read_in(holder);
            let Some((resource, kind)) =
                (entry.resource.zip(entry.resource_type())).filter(|_| !read.is_empty())
            else {
                continue;
            };
            let held = SCHEMAS.type_named(kind);
            let mut left: Vec<(String, &Value, Option<&'static TypeSchema>)> = Vec::new();
            for (key, member) in resource {
                let (name, inner) = element_of(held, key);
                left.push((format!("{kind}.{name}"), member, inner));
            }
            while let Some((path, value, held)) = left.pop() {
                match value {
                    Value::Object(members) => {
                        if read.iter().any(|reached| within(&path, reached)) {
                            references.push((holder, value, None));
                        }
                        for (key, member) in members {
                            let (name, inner) = element_of(held, key);
                            left.push((format!("{path}.{name}"), member, inner));
                        }
                    }
                    Value::Array(items) => {
                        for (index, item) in items.iter().enumerate() {
                            left.push((format!("{path}[{index}]"), item, held));
                        }
                    }
                    Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
                }
            }
        }
        while let Some((holder, value, above)) = references.pop() {
            // NOTE: no specification governs this: our own design; the engine takes the words of a
            // reference for the name of the party, before the name its resource has.
            let shown = above.or_else(|| value.get("display").and_then(Value::as_str));
            let (resource, next) = match self.target(holder, value) {
                Some(Target::Entry(index)) => {
                    let party = self.entries.get(index).and_then(|entry| entry.resource);
                    if party.is_none_or(|party| !is_a_party(party)) || !self.parties.insert(index) {
                        continue;
                    }
                    if let Some(shown) = shown {
                        self.shown.insert((index, None), shown);
                    }
                    (party, index)
                }
                Some(Target::Contained { entry, ref id }) => {
                    let holder = self.entries.get(entry).and_then(|entry| entry.resource);
                    let place = self.contained_at(entry, id);
                    let party = (holder.zip(place))
                        .and_then(|(holder, place)| contained(holder).nth(place))
                        .filter(|party| is_a_party(party));
                    let Some(place) = place.filter(|_| party.is_some()) else {
                        continue;
                    };
                    if !self.contained_parties.insert((entry, place)) {
                        continue;
                    }
                    if let Some(shown) = shown {
                        self.shown.insert((entry, Some(place)), shown);
                    }
                    (party, entry)
                }
                None => continue,
            };
            let person = resource
                .filter(|role| role.get("resourceType").and_then(Value::as_str) == Some(ROLE))
                .and_then(|role| role.get("practitioner"));
            references.extend(person.map(|person| (next, person, shown)));
        }
    }
}

/// Returns the resources `resource` contains.
pub(super) fn contained(resource: &Object) -> impl Iterator<Item = &Object> {
    let held = resource.get("contained").and_then(Value::as_array);
    held.unwrap_or_default().iter().filter_map(Value::as_object)
}

/// Whether `resource` is of a type a party of the record is made of.
fn is_a_party(resource: &Object) -> bool {
    let kind = resource.get("resourceType").and_then(Value::as_str);
    kind.is_some_and(|kind| PARTIES.contains(&kind))
}

/// Returns the type and the id of `resource`, as a read names it.
fn name_of(resource: &Object) -> Option<String> {
    let text = |name: &str| resource.get(name).and_then(Value::as_str);
    Some(format!("{}/{}", text("resourceType")?, text("id")?))
}

/// Returns the FHIRPath name of the element the JSON member `key` of a `held`
/// is, with the type it holds.
pub(super) fn element_of<'key>(
    held: Option<&'static TypeSchema>,
    key: &'key str,
) -> (&'key str, Option<&'static TypeSchema>) {
    // NOTE: R4 json.html §Primitive Types: `_name` holds the id and
    // extensions of the primitive `name`, so it is reported under it.
    let name = key.strip_prefix('_').unwrap_or(key);
    let Some(member) = held.and_then(|held| held.member(key)) else {
        return (name, None);
    };
    let inner = match member.kind {
        _ if member.sibling => SCHEMAS.type_named("Element"),
        Kind::Complex(of) => SCHEMAS.type_named(of),
        _ => None,
    };
    // NOTE: R4 fhirpath.html §Polymorphism in FHIR: a choice is named without its `[x]`, so
    // `valueAnnotation` is `value`, the name a run records its reads under.
    (member.field.name, inner)
}

/// Returns whether the element at `path` lies at or below `ancestor`.
pub(super) fn within(path: &str, ancestor: &str) -> bool {
    path.strip_prefix(ancestor)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.') || rest.starts_with('['))
}

#[cfg(test)]
mod tests {
    use fhir_types::r4::schema::SCHEMAS;

    use super::element_of;
    use super::within;

    #[test]
    fn a_choice_is_named_without_its_type() {
        let extension = SCHEMAS.type_named("Extension");
        let (name, inner) = element_of(extension, "valueAnnotation");
        assert_eq!(name, "value");
        assert_eq!(inner.map(|held| held.name), Some("Annotation"));
        assert_eq!(element_of(extension, "_valueString").0, "value");
        assert_eq!(element_of(extension, "url").0, "url");
        assert_eq!(element_of(None, "_text").0, "text");
    }

    #[test]
    fn an_element_lies_within_itself_and_its_ancestors_alone() {
        assert!(within("Observation.basedOn[0]", "Observation.basedOn[0]"));
        assert!(within(
            "Observation.basedOn[0].identifier",
            "Observation.basedOn[0]"
        ));
        assert!(within("Observation.basedOn[0]", "Observation.basedOn"));
        assert!(!within("Observation.basedOn[1]", "Observation.basedOn[0]"));
        assert!(!within("Observation.basedOnX", "Observation.basedOn"));
    }
}
