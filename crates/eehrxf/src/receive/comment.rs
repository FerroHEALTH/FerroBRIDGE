// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The comment of a composition, which tells the clinician who reads the record what it
//! does not hold of the document that was received (feature `openehr`).

#![expect(
    clippy::disallowed_types,
    reason = "a fixed element of the reference model is written as JSON and read into its type"
)]

use std::collections::BTreeSet;

use fhir_types::codec::Value;
use openehr_rm::v1_2::composition::composition::Composition;
use openehr_rm::v1_2::data_structures::item_structure::item_structure::ItemStructure;
use openehr_rm::v1_2::data_structures::item_structure::item_tree::ItemTree;
use openehr_rm::v1_2::data_structures::representation::item::Item;

use crate::mappings::Note;
use crate::receive::left_out::LeftOut;
use crate::receive::left_out::concept;
use crate::receive::left_out::name;
use crate::receive::openehr::COMMENT_LEAD;
use crate::receive::openehr::DOCUMENT_STATUS;
use crate::receive::openehr::ReceiveMappingError;
use crate::receive::reference;
use crate::receive::reference::Entry;
use crate::receive::stopped;
use crate::receive::stopped::is_medicine;

/// What the comment says of a medicine that stands in the section of the stopped ones.
const STOPPED: &str = ", in the list of medicines stopped before this document was written";

/// Returns the comment of a composition: what a clinician reads of each
/// resource of `received` that was left out, the status of a document that is not finished, and
/// each element of `lost` by its FHIRPath. `stopped` is the code of the section of the medicines
/// that were stopped.
pub(super) fn commented(
    left_out: &[LeftOut],
    lost: &[String],
    received: &Value,
    stopped: Option<&str>,
) -> String {
    let entries = received.as_object().map_or_default(reference::entries);
    let stopped = stopped.map_or_default(|code| stopped::places(&entries, code));
    let mut lines: Vec<String> = left_out.iter().map(|one| one.told(&entries)).collect();
    let status = entries
        .first()
        .and_then(|document| document.resource?.get("status")?.as_str())
        .filter(|status| *status != "final");
    if let Some(status) = status.filter(|_| lost.iter().any(|path| path == DOCUMENT_STATUS)) {
        lines.insert(
            0,
            format!("The sender gave this document the status {status}"),
        );
    }
    let paths: Vec<String> = lost
        .iter()
        .map(|path| {
            left_out
                .iter()
                .find(|one| one.at() == *path)
                .map_or_else(|| typed(path, &entries, &stopped), LeftOut::words)
        })
        .collect();
    lines.push(format!("{COMMENT_LEAD}{}", paths.join("; ")));
    lines.join("\n")
}

/// Returns `path` with what a clinician knows it by: that of an entry of `entries` with the type of
/// its resource and its name, `Bundle.entry[7] (Medication: Methotrexate)`, that of a section with
/// its title. A medicine has the status its sender gave it and why, and is said to be one that was
/// stopped at a place of `stopped`.
///
/// It holds a clinical value, so it belongs in the record alone.
fn typed(path: &str, entries: &[Entry<'_>], stopped: &BTreeSet<usize>) -> String {
    let place = path
        .strip_prefix("Bundle.entry[")
        .and_then(|rest| rest.strip_suffix(']')?.parse::<usize>().ok());
    let Some(place) = place else {
        let title = title(path, entries);
        return title.map_or_else(|| path.to_owned(), |title| format!("{path} ({title})"));
    };
    let Some((entry, kind)) = entries
        .get(place)
        .and_then(|entry| Some((entry, entry.resource_type()?)))
    else {
        return path.to_owned();
    };
    let mut said = kind.to_owned();
    if let Some(called) = entry
        .resource
        .and_then(|resource| name(resource, entries, place))
    {
        said.push_str(": ");
        said.push_str(&called);
    }
    // NOTE: R4 Medication.status says whether the medicine itself is in use, and nothing of the patient.
    if let Some(resource) = entry.resource
        && is_medicine(Some(entry))
        && kind != "Medication"
    {
        if let Some(status) = resource.get("status").and_then(Value::as_str) {
            said.push_str(", status ");
            said.push_str(status);
        }
        let reasons = resource.get("statusReason").map_or_default(reasons);
        if !reasons.is_empty() {
            said.push_str(", reason: ");
            said.push_str(&reasons.join(", "));
        }
    }
    if stopped.contains(&place) {
        said.push_str(STOPPED);
    }
    format!("{path} ({said})")
}

/// Returns each reason of `held`, one `CodeableConcept` or a list of them.
fn reasons(held: &Value) -> Vec<String> {
    let list = held.as_array().unwrap_or(core::slice::from_ref(held));
    list.iter().filter_map(concept).collect()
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
