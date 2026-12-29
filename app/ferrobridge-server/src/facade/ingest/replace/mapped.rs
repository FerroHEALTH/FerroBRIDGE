// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What of a composition the rows of a program map: what they write, what they only read, and
//! which element of the resource each takes. No specification governs it: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a participation is read as the canonical JSON it is committed in"
)]

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use fhir_types::codec::Value;
use fhirconnect::engine::library::directions::overall;
use fhirconnect::engine::rm::HANDLERS;
use fhirconnect::model::ast::keyword::Direction;
use fhirconnect::resolve::program::Program;
use fhirconnect::resolve::program::manual::Manual;
use fhirconnect::resolve::program::manual::ManualValue;
use fhirconnect::resolve::program::mapping::Mapping;
use fhirconnect::resolve::program::mapping::Method;
use fhirconnect::resolve::program::target::OpenehrTarget;
use fhirconnect::resolve::program::target::Target;
use fhirconnect::tree::Occurrence;
use fhirconnect::tree::locate::locate;
use openehr_mapping_core::index::matching::node_id_matches;
use openehr_rm::v1_2::paths::RmPath;

use super::merge::function_of;
use super::outside::element_of;
use super::quoted::concepts;
use super::unread::rest_of;

/// What of a composition the rows of a program map.
#[derive(Default)]
pub(super) struct Mapped {
    /// The archetypes on the way to its nodes.
    pub(super) archetypes: BTreeSet<String>,
    /// The paths of the nodes it writes, with the attributes below them, each
    /// with the element of the resource it is written from, when one is named.
    pub(super) paths: BTreeMap<String, Option<String>>,
    /// The path of each node it writes, with the names the template tells two of one id apart by,
    /// and the element of the resource it is written from.
    pub(super) named: Vec<(RmPath, String)>,
    /// The functions of the participations it writes.
    pub(super) functions: BTreeSet<String>,
    /// The nodes a row only reads, by their path with the name the template tells two sections
    /// of one archetype apart by, each with the element it is read as.
    pub(super) read: BTreeMap<String, (RmPath, String)>,
    /// The nodes that say again what a function reads of the nodes beside them, each with the
    /// element that function gives.
    pub(super) said_again: Vec<(String, String)>,
    /// The nodes that an element of the resource stands for together with others, though no row
    /// may write them, each with that element ([`concepts`]).
    pub(super) concepts: Vec<(String, &'static str)>,
    /// The words a row writes by itself, each with the path of the element that holds them.
    pub(super) words: BTreeSet<(String, String)>,
}

impl Mapped {
    /// Returns what the rows of `program` name.
    pub(super) fn of(program: &Program) -> Self {
        let mut mapped = Self::default();
        for root in program.roots() {
            mapped.take(root.mappings(), true);
        }
        mapped.concepts = concepts(program);
        mapped
    }

    /// Adds what `mappings` and the rows below them name, which `written` says
    /// a resource can write.
    fn take(&mut self, mappings: &[Mapping], written: bool) {
        for mapping in mappings {
            let written = written && mapping.direction() != Some(Direction::OpenehrToFhir);
            self.take(mapping.followed_by(), written);
            match mapping.method() {
                Method::Slot { mappings, .. }
                | Method::SlotContext { mappings, .. }
                | Method::Reference { mappings, .. } => self.take(mappings, written),
                Method::Participation { function } if written => {
                    self.functions.insert(function.clone());
                }
                Method::Participation { .. }
                | Method::Value
                | Method::Link { .. }
                | Method::Programmed { .. } => {}
            }
            let element = mapping
                .fhir()
                .map(|target| locate(&Value::Null, target.resolved(), &Occurrence::default()));
            if let Some(target) = mapping.openehr() {
                self.name(target, element.as_ref(), written);
                if let Some(element) = &element {
                    self.read_only(target, element, (mapping.method(), written));
                }
            }
            for entry in mapping.manual().iter().flat_map(Manual::openehr) {
                if let Target::Openehr(target) = entry.target() {
                    self.name(target, element.as_ref(), written);
                }
            }
            if written {
                mapping.manual().iter().for_each(|own| self.words_of(own));
            }
        }
    }

    /// Adds each text that `manual` writes by itself. One beside a code is the label of that code.
    fn words_of(&mut self, manual: &Manual) {
        let entries = manual.openehr().iter();
        let written: Vec<(&OpenehrTarget, &ManualValue)> = entries
            .filter_map(|entry| match entry.target() {
                Target::Openehr(target) => Some((target.as_ref(), entry.value())),
                Target::Fhir(_) => None,
            })
            .collect();
        let has = |target: &OpenehrTarget, attribute: &str| {
            let mut tail = target.tail().segments.iter();
            tail.any(|step| step.attribute == attribute)
        };
        if written
            .iter()
            .any(|(target, _)| has(target, "defining_code"))
        {
            return;
        }
        for (target, value) in written {
            let is_value = target.tail().segments.is_empty() || has(target, "value");
            if let (ManualValue::Literal(words), true) = (value, is_value) {
                let path = path_of(target);
                let path = path.strip_suffix("/value").unwrap_or(&path);
                self.words.insert((path.to_owned(), words.clone()));
            }
        }
    }

    /// Adds what a row that takes `target` out as `element` says of what no row writes: the
    /// node itself, when the row is not `written`, and what says again what its function reads.
    fn read_only(
        &mut self,
        target: &OpenehrTarget,
        element: &str,
        (method, written): (&Method, bool),
    ) {
        let node = target.node();
        match method {
            Method::Value if !written && target.tail().segments.is_empty() => {
                let read = (node.rm_path().clone(), element.to_owned());
                self.read.insert(node.aql_path().as_str().to_owned(), read);
            }
            Method::Value if !written && names_the_handler(target) => {
                let mut path = node.rm_path().clone();
                path.segments.extend(target.tail().segments.iter().cloned());
                self.read
                    .insert(path_of(target), (path, element.to_owned()));
            }
            Method::Programmed { code, .. } if code == overall::ORDER_DIRECTIONS => {
                let again = overall::SAID_AGAIN.iter();
                let path = path_of(target);
                let again = again.map(|port| format!("{path}/{port}"));
                let activity = path.rsplit_once("/description[");
                let timing =
                    activity.map(|(activity, _)| format!("{activity}/{}", overall::TIMING));
                let again = again.chain(timing).map(|path| (path, element.to_owned()));
                self.said_again.extend(again);
            }
            _ => {}
        }
    }

    /// Adds the archetypes on the path of `target`, and the path itself when
    /// it is `written`, from `element`.
    fn name(&mut self, target: &OpenehrTarget, element: Option<&String>, written: bool) {
        let mut path = target.node().aql_path().as_str().to_owned();
        self.archetypes.extend(
            path.split('[')
                .skip(1)
                .filter_map(|step| step.split([']', ',', ' ']).next())
                .filter(|id| id.starts_with("openEHR-"))
                .map(String::from),
        );
        if !written {
            return;
        }
        if let Some(element) = element {
            let node = target.node().rm_path().clone();
            self.named.push((node, element.clone()));
        }
        for segment in &target.tail().segments {
            path.push('/');
            path.push_str(segment.attribute.as_str());
        }
        self.paths
            .entry(unnamed(&path))
            .or_insert_with(|| element.cloned());
    }

    /// Whether the program maps the archetype `id`.
    pub(super) fn knows(&self, id: &str) -> bool {
        self.archetypes
            .iter()
            .any(|known| node_id_matches(known, id))
    }

    /// Whether a row writes what stands at `path` or below it.
    pub(super) fn writes(&self, path: &str) -> bool {
        self.rows(path).next().is_some()
    }

    /// Whether a row reads who handled a node of the archetype `id` in the system it came from.
    pub(super) fn shows_the_handler_of(&self, id: &str) -> bool {
        self.read.keys().any(|read| {
            let of = |(_, handler): &(&str, &str)| {
                let node = read.strip_suffix(handler)?.strip_suffix("]/")?;
                node.rsplit_once('[')
            };
            let mut nodes = HANDLERS.iter().filter_map(of);
            nodes.any(|(_, known)| node_id_matches(known, id))
        })
    }

    /// Whether a row reads who handled the node at `path` in the system it came from, which no
    /// row writes.
    pub(super) fn shows_the_handler(&self, path: &str) -> bool {
        self.read.keys().any(|read| {
            let below = rest_of(read, path).and_then(|below| below.strip_prefix('/'));
            below.is_some_and(|below| HANDLERS.iter().any(|(_, handler)| *handler == below))
        })
    }

    /// Whether a row writes `participation`, one of the list at `path`: one of its function,
    /// or the whole list where no row names a function.
    pub(super) fn writes_participation(
        &self,
        path: &str,
        participation: &serde_json::Value,
    ) -> bool {
        let named = self.functions.contains(function_of(participation));
        self.writes(path) && (named || self.functions.is_empty())
    }

    /// Returns the element of the resource that the mandatory node at the openEHR
    /// `path` is written from, whose row names the node or the `ELEMENT` it is the
    /// value of.
    pub(super) fn element(&self, path: &str) -> Option<String> {
        let path = unnamed(path);
        let holder = path.strip_suffix("/value").unwrap_or(&path);
        self.rows(holder).flatten().next().cloned()
    }

    /// Returns the element of the resource each row that writes at `path` or
    /// below it takes, `None` for a row that names none.
    pub(super) fn rows<'a>(&'a self, path: &str) -> impl Iterator<Item = Option<&'a String>> {
        self.paths
            .iter()
            .filter(move |(mapped, _)| {
                mapped
                    .strip_prefix(path)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '[']))
            })
            .map(|(_, element)| element.as_ref())
    }

    /// Returns each element of a resource of the type `kind` that a row writes from.
    pub(super) fn elements<'a>(&'a self, kind: &str) -> BTreeSet<&'a str> {
        let paths = self.paths.values().flatten();
        paths.filter_map(|path| own_element(kind, path)).collect()
    }

    /// Returns the path of each node that a row reads and none writes, with the element of a
    /// resource of the type `kind` that this row alone gives, so that an update that sends the
    /// element back says of the node that it stands.
    pub(super) fn one_way<'a>(&'a self, kind: &str) -> Vec<(&'a RmPath, &'a str)> {
        let written = self.elements(kind);
        let read = self.read.iter();
        let read = read.filter(|(path, _)| !self.writes(&unnamed(path)));
        read.filter_map(|(_, (path, element))| Some((path, own_element(kind, element)?)))
            .filter(|(_, element)| !written.contains(element))
            .collect()
    }

    /// Returns the path of each node that says again what an element says that `is_changed`
    /// holds of, with that element.
    pub(super) fn outdated<'a>(
        &'a self,
        kind: &str,
        is_changed: impl Fn(&str) -> bool,
    ) -> Vec<(&'a str, &'a str)> {
        let again = self.said_again.iter();
        again
            .filter_map(|(path, element)| Some((path.as_str(), own_element(kind, element)?)))
            .filter(|(_, element)| is_changed(element))
            .collect()
    }
}

/// Returns the element of a resource of the type `kind` that the FHIRPath `path` stands in,
/// `None` for the path of the resource itself and for one of another type.
pub(super) fn own_element<'p>(kind: &str, path: &'p str) -> Option<&'p str> {
    let is_own = path
        .strip_prefix(kind)
        .is_some_and(|rest| rest.starts_with('.'));
    element_of(path).filter(|_| is_own)
}

/// Whether `target` is who handled its node in the system it came from ([`HANDLERS`]).
fn names_the_handler(target: &OpenehrTarget) -> bool {
    let tail = target.tail().segments.iter();
    let tail: Vec<&str> = tail.map(|step| step.attribute.as_str()).collect();
    let tail = tail.join("/");
    HANDLERS.iter().any(|(_, path)| *path == tail)
}

/// Returns the path of `target` with the steps below its node, such as the tree an activity is
/// described in, which a Web Template has no node for.
fn path_of(target: &OpenehrTarget) -> String {
    let mut path = unnamed(target.node().aql_path().as_str());
    for step in &target.tail().segments {
        path.push('/');
        path.push_str(&step.attribute);
        if let Some(id) = &step.predicate.archetype_node_id {
            path.push('[');
            path.push_str(id);
            path.push(']');
        }
    }
    path
}

/// Returns the openEHR `path` with each step named by its node id alone, without
/// the name a template tells two nodes of one id apart by.
pub(super) fn unnamed(path: &str) -> String {
    let mut steps = path.split('[');
    let mut plain = String::from(steps.next().unwrap_or_default());
    for step in steps {
        let (inside, rest) = step.split_once(']').unwrap_or((step, ""));
        let id = inside.split([',', ' ']).next().unwrap_or_default();
        for part in ["[", id, "]", rest] {
            plain.push_str(part);
        }
    }
    plain
}
