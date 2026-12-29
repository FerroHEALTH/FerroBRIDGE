// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The comment of a composition, which tells the clinician who reads the record what it
//! does not hold of the document that was received (feature `openehr`).

#![expect(
    clippy::disallowed_types,
    reason = "a fixed element of the reference model is written as JSON and read into its type"
)]

use std::collections::BTreeSet;

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use openehr_rm::v1_2::composition::composition::Composition;
use openehr_rm::v1_2::data_structures::item_structure::item_structure::ItemStructure;
use openehr_rm::v1_2::data_structures::item_structure::item_tree::ItemTree;
use openehr_rm::v1_2::data_structures::representation::item::Item;

use crate::mappings::Note;
use crate::receive::accounted::NotCarried;
use crate::receive::accounted::RELATES_TO;
use crate::receive::accounted::called;
use crate::receive::left_out::LeftOut;
use crate::receive::left_out::concept;
use crate::receive::left_out::name;
use crate::receive::left_out::with_code;
use crate::receive::listed;
use crate::receive::listed::Listed;
use crate::receive::openehr::COMMENT_LEAD;
use crate::receive::openehr::DOCUMENT_STATUS;
use crate::receive::openehr::ReceiveMappingError;
use crate::receive::other_words;
use crate::receive::reference;
use crate::receive::reference::Entry;

/// What stands before the list when an allergy, a medicine or an implant is in it.
const TREATMENT_LEAD: &str = "Allergies, medicines or implants of the received document are NOT in \
                              this record: they stand first in the list";

/// What stands before the list when an element of a stored allergy, medicine or implant is in it.
const OF_TREATMENT_LEAD: &str = "Of allergies, medicines or implants that ARE in this record some \
                                 elements were not taken over: the list names them";

/// Returns the comment of a composition: what a clinician reads of each resource of `received`
/// that was left out, the status of a document that is not finished, that it replaces another
/// one, and one line for each of `not_carried` and of the paths `named` beside them.
///
/// It holds clinical values, so it belongs in the record alone.
pub(super) fn commented(
    left_out: &[LeftOut],
    not_carried: &[NotCarried],
    named: &[String],
    received: &Value,
) -> String {
    let entries = received.as_object().map_or_default(reference::entries);
    let listed = listed::listed(&entries);
    let document = entries.first().and_then(|document| document.resource);
    let mut lines = Vec::new();
    let status = document
        .and_then(|document| document.get("status")?.as_str())
        .filter(|status| *status != "final");
    let is_named = |path: &str| {
        named.iter().any(|one| one == path) || not_carried.iter().any(|one| one.path == path)
    };
    if let Some(status) = status.filter(|_| is_named(DOCUMENT_STATUS)) {
        lines.push(format!("The sender gave this document the status {status}"));
    }
    if (not_carried.iter()).any(|one| one.path.starts_with(RELATES_TO)) {
        let others = document.and_then(|document| document.get("relatesTo")?.as_array());
        lines.extend(others.unwrap_or_default().iter().map(related));
    }
    lines.extend(left_out.iter().map(|one| one.told(&entries)));
    if not_carried.iter().any(NotCarried::is_treatment)
        || left_out.iter().any(|one| one.is_treatment(&entries))
    {
        lines.push(String::from(TREATMENT_LEAD));
    }
    if not_carried.iter().any(NotCarried::is_of_treatment) {
        lines.push(String::from(OF_TREATMENT_LEAD));
    }
    lines.extend(other_words::shown(&entries, &|place| {
        !is_named(&format!("Bundle.entry[{place}]"))
    }));
    lines.push(String::from(COMMENT_LEAD));
    lines.extend(left_out.iter().map(LeftOut::words));
    let mut told = BTreeSet::new();
    for one in not_carried {
        let line = format!("{} [{}]", words(one, &entries, &listed), one.path);
        if told.insert(line.clone()) {
            lines.push(line);
        }
    }
    lines.extend(
        (named.iter())
            .filter(|path| !left_out.iter().any(|one| one.at() == **path))
            .filter(|path| !other_words::is_shown(path))
            .filter(|path| !not_carried.iter().any(|one| one.path == **path))
            .map(
                |path| match placed(path).and_then(|place| entries.get(place).zip(Some(place))) {
                    Some((entry, place)) => {
                        format!("{} [{path}]", described(entry, &entries, place, &listed))
                    }
                    None => format!("{} [{path}]", element(path)),
                },
            ),
    );
    lines.join("\n")
}

/// Returns what the comment says of `held`, a member of `Composition.relatesTo`.
fn related(held: &Value) -> String {
    let code = held.get("code").and_then(Value::as_str);
    let does = match code {
        Some("replaces") => "replaces an earlier one: do not read the earlier one as valid",
        Some("appends") => "adds to an earlier one: read the two together",
        Some("transforms") => "is a translation or another form of an earlier one",
        Some("signs") => "signs another one",
        _ => "belongs to another one",
    };
    let number = held
        .get("targetIdentifier")
        .and_then(|number| number.get("value")?.as_str());
    let reference = held.get("targetReference").and_then(|target| {
        target
            .get("display")
            .or_else(|| target.get("reference"))?
            .as_str()
    });
    let named = (number.or(reference)).map_or_else(String::new, |named| format!(" ({named})"));
    format!("The sender says that this document {does}{named}")
}

/// Returns the place of the entry that `path` names whole.
fn placed(path: &str) -> Option<usize> {
    let place = path.strip_prefix("Bundle.entry[")?;
    place.strip_suffix(']')?.parse().ok()
}

/// Returns what a clinician knows `one` by: an entry by what it is and its name, a section by its
/// title, and an element by its name and the resource it is of.
fn words(one: &NotCarried, entries: &[Entry<'_>], listed: &Listed) -> String {
    let held = one
        .entry
        .and_then(|place| Some((place, entries.get(place)?)));
    let Some((place, entry)) = held else {
        return format!("{} of the document", element(&one.path));
    };
    if placed(&one.path).is_some() {
        return described(entry, entries, place, listed);
    }
    if entry.resource_type() == Some("Composition") {
        let element = element(&one.path);
        let Some(title) = title(&one.path, entries) else {
            return format!("{element} of the document");
        };
        let inner: Vec<&str> = element
            .split('.')
            .filter(|step| *step != "section")
            .collect();
        return if inner.is_empty() {
            format!("the section \"{title}\"")
        } else {
            format!("{} of the section \"{title}\"", inner.join("."))
        };
    }
    format!(
        "{} of {}",
        element(&one.path),
        described(entry, entries, place, &Listed::new())
    )
}

/// Returns `path` without the type it starts at and the places in its lists.
fn element(path: &str) -> String {
    let inner = path.split_once('.').map_or(path, |(_, inner)| inner);
    (inner.split('['))
        .map(|part| part.split_once(']').map_or(part, |(_, rest)| rest))
        .collect()
}

/// Returns what the resource of `entry`, the one at `place`, is, its name, and each state the
/// sender gave it, so that nothing refuted, not done or mistaken is named as if it were true.
fn described(entry: &Entry<'_>, entries: &[Entry<'_>], place: usize, listed: &Listed) -> String {
    let Some((resource, kind)) = entry.resource.zip(entry.resource_type()) else {
        return String::from("an entry without a resource");
    };
    let mut said = called(kind).to_owned();
    if let Some(name) = name(resource, entries, place, with_code) {
        said.push_str(": ");
        said.push_str(&name);
    }
    for state in states(resource, kind) {
        said.push_str(", ");
        said.push_str(&state);
    }
    let sections = listed.get(&place).map_or(&[][..], Vec::as_slice);
    if let Some(places) = listed::to_the_reader(sections, resource) {
        said.push_str(", ");
        said.push_str(&places);
    }
    said
}

/// Returns each state the sender gave `resource`, of the type `kind`, and why.
fn states(resource: &Object, kind: &str) -> Vec<String> {
    let mut said = Vec::new();
    if resource.get("doNotPerform") == Some(&Value::Bool(true)) {
        said.push(String::from("NOT to be given or done"));
    }
    for (member, words) in [
        ("status", "status"),
        ("clinicalStatus", "clinical status"),
        ("verificationStatus", "verification status"),
        ("criticality", "criticality"),
    ] {
        // NOTE: R4 Medication.status says whether the medicine itself is in use, and nothing of the patient.
        let Some(held) = (resource.get(member)).filter(|_| kind != "Medication") else {
            continue;
        };
        let state = held.as_str().map(str::to_owned).or_else(|| concept(held));
        said.extend(state.map(|state| format!("{words} {state}")));
    }
    let reasons = resource.get("statusReason").map_or_default(|held| {
        let list = held.as_array().unwrap_or(core::slice::from_ref(held));
        list.iter().filter_map(concept).collect::<Vec<_>>()
    });
    if !reasons.is_empty() {
        said.push(format!("reason: {}", reasons.join(", ")));
    }
    said
}

/// Returns the title of the section of the document that `path` leads to or into, `None` when it
/// leads to none or the sender gave it no title.
fn title(path: &str, entries: &[Entry<'_>]) -> Option<String> {
    let mut held = entries.first()?.resource?;
    let mut steps = path.strip_prefix("Composition.")?.split('.').peekable();
    while let Some(step) = steps.next_if(|step| step.starts_with("section[")) {
        let place = step.strip_prefix("section[")?.strip_suffix(']')?;
        let sections = held.get("section")?.as_array()?;
        held = sections.get(place.parse::<usize>().ok()?)?.as_object()?;
    }
    path.starts_with("Composition.section[")
        .then(|| held.get("title")?.as_str().map(str::to_owned))
        .flatten()
}

/// Writes the comment `note` declares into `composition`'s
/// `context/other_context`, saying `text`.
pub(super) fn comment(
    composition: &mut Composition,
    note: &Note,
    text: &str,
) -> Result<(), ReceiveMappingError> {
    let element: Item = serde_json::from_value(serde_json::json!({
        "_type": "ELEMENT",
        "name": {"_type": "DV_TEXT", "value": note.element_name},
        "archetype_node_id": note.element,
        "value": {"_type": "DV_TEXT", "value": text},
    }))
    .map_err(|source| ReceiveMappingError::Encode { source })?;
    let context = composition
        .context
        .as_deref_mut()
        .ok_or(ReceiveMappingError::Uncontexted)?;
    match context.other_context.as_mut() {
        None => {
            let mut tree: ItemTree = serde_json::from_value(serde_json::json!({
                "_type": "ITEM_TREE",
                "name": {"_type": "DV_TEXT", "value": note.tree_name},
                "archetype_node_id": note.tree,
            }))
            .map_err(|source| ReceiveMappingError::Encode { source })?;
            tree.items = Some(vec![element]);
            context.other_context = Some(ItemStructure::from(tree));
            Ok(())
        }
        Some(ItemStructure::ItemTree(tree)) if tree.archetype_node_id == note.tree => {
            let items = tree.items.get_or_insert_with(Vec::new);
            let taken = items.iter().any(|item| match item {
                Item::Element(held) => held.archetype_node_id == note.element,
                Item::Cluster(held) => held.archetype_node_id == note.element,
            });
            if taken {
                return Err(ReceiveMappingError::CommentTaken);
            }
            items.push(element);
            Ok(())
        }
        Some(_) => Err(ReceiveMappingError::CommentTaken),
    }
}
