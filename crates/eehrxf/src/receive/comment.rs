// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The comment of a composition, which tells the clinician who reads the record what it
//! does not hold of the document that was received (feature `openehr`).

#![expect(
    clippy::disallowed_types,
    reason = "a fixed element of the reference model is written as JSON and read into its type"
)]

use fhir_types::codec::Value;
use openehr_rm::v1_2::composition::composition::Composition;
use openehr_rm::v1_2::data_structures::item_structure::item_structure::ItemStructure;
use openehr_rm::v1_2::data_structures::item_structure::item_tree::ItemTree;
use openehr_rm::v1_2::data_structures::representation::item::Item;

use crate::mappings::Note;
use crate::receive::left_out::LeftOut;
use crate::receive::left_out::name;
use crate::receive::openehr::COMMENT_LEAD;
use crate::receive::openehr::DOCUMENT_STATUS;
use crate::receive::openehr::ReceiveMappingError;
use crate::receive::reference;
use crate::receive::reference::Entry;

/// Returns the comment of a composition: what a clinician reads of each
/// resource of `received` that was left out, the status of a document that is not finished, and
/// each element of `lost` by its FHIRPath.
pub(super) fn commented(left_out: &[LeftOut], lost: &[String], received: &Value) -> String {
    let entries = received.as_object().map_or_default(reference::entries);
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
                .map_or_else(|| typed(path, &entries), LeftOut::words)
        })
        .collect();
    lines.push(format!("{COMMENT_LEAD}{}", paths.join("; ")));
    lines.join("\n")
}

/// Returns `path`, that of an entry of `entries` with the type of its resource and the name a
/// clinician knows it by: `Bundle.entry[7] (Medication: Methotrexate)`.
///
/// It holds a clinical value, so it belongs in the record alone.
fn typed(path: &str, entries: &[Entry<'_>]) -> String {
    let found = path
        .strip_prefix("Bundle.entry[")
        .and_then(|rest| rest.strip_suffix(']')?.parse::<usize>().ok())
        .and_then(|place| {
            let entry = entries.get(place)?;
            let called = name(entry.resource?, entries, place);
            Some((entry.resource_type()?, called))
        });
    match found {
        Some((kind, Some(called))) => format!("{path} ({kind}: {called})"),
        Some((kind, None)) => format!("{path} ({kind})"),
        None => path.to_owned(),
    }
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
