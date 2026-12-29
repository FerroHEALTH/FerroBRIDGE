// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The medicines a received document lists as stopped before it was written
//! ([`crate::mappings::Project::stopped`]).
//!
//! A medicine of that section is never stored as one the patient has to take, so the answer and the
//! comment of the composition say which section it stands in. The sender's own status may say
//! otherwise, and the comment gives both.

use std::collections::BTreeSet;

use fhir_types::codec::Object;
use fhir_types::codec::Value;

use crate::receive::reference::Entry;
use crate::receive::reference::Target;
use crate::receive::reference::resolve_in;

/// Returns the place of each medicine of `entries` that stands in the section of the code `code`
/// and in no other one, and of each `Medication` that only such an entry refers to.
pub(super) fn places(entries: &[Entry<'_>], code: &str) -> BTreeSet<usize> {
    let mut listed = Listed::default();
    if let Some(document) = entries.first().and_then(|entry| entry.resource) {
        listed.sections(entries, document, code, false);
    }
    let mut found: BTreeSet<usize> = (listed.stopped.difference(&listed.others))
        .copied()
        .filter(|&place| is_medicine(entries.get(place)))
        .collect();
    let mut used = BTreeSet::new();
    let mut used_by_others = BTreeSet::new();
    for (holder, entry) in entries.iter().enumerate() {
        let medicine = entry
            .resource
            .and_then(|resource| resource.get("medicationReference")?.as_object());
        let Some(place) = medicine.and_then(|reference| entry_of(entries, holder, reference))
        else {
            continue;
        };
        if found.contains(&holder) {
            used.insert(place);
        } else {
            used_by_others.insert(place);
        }
    }
    found.extend(used.difference(&used_by_others));
    found
}

/// Whether the resource of `entry` is about a medicine.
pub(super) fn is_medicine(entry: Option<&Entry<'_>>) -> bool {
    entry
        .and_then(Entry::resource_type)
        .is_some_and(|kind| kind.starts_with("Medication"))
}

/// The entries the sections of a document list, by the section.
#[derive(Default)]
struct Listed {
    /// Those of the section of stopped medicines, and of the sections in it.
    stopped: BTreeSet<usize>,
    /// Those of every other section.
    others: BTreeSet<usize>,
}

impl Listed {
    /// Adds the entries of each section of `holder`, a document or a section of it, which stands in
    /// the section of the code `code` when `inside` says so.
    fn sections(&mut self, entries: &[Entry<'_>], holder: &Object, code: &str, inside: bool) {
        for section in objects(holder, "section") {
            let is_stopped = inside || is_coded(section, code);
            let places =
                objects(section, "entry").filter_map(|reference| entry_of(entries, 0, reference));
            if is_stopped {
                self.stopped.extend(places);
            } else {
                self.others.extend(places);
            }
            self.sections(entries, section, code, is_stopped);
        }
    }
}

/// Returns the place of the entry that `reference`, held by the entry at `holder`, names.
fn entry_of(entries: &[Entry<'_>], holder: usize, reference: &Object) -> Option<usize> {
    // NOTE: a reference that names no single entry of the document lists none of its medicines.
    match resolve_in(entries, holder, reference) {
        Ok(Target::Entry(place)) => Some(place),
        _ => None,
    }
}

/// Whether `section` has the LOINC code `code`.
fn is_coded(section: &Object, code: &str) -> bool {
    let codings = section
        .get("code")
        .and_then(|held| held.get("coding")?.as_array());
    codings.unwrap_or_default().iter().any(|coding| {
        let is = |name: &str, value: &str| coding.get(name).and_then(Value::as_str) == Some(value);
        is("system", "http://loinc.org") && is("code", code)
    })
}

/// Returns the objects of the list `name` of `held`.
fn objects<'d>(held: &'d Object, name: &str) -> impl Iterator<Item = &'d Object> + use<'d> {
    let list = held.get(name).and_then(Value::as_array);
    list.unwrap_or_default().iter().filter_map(Value::as_object)
}
