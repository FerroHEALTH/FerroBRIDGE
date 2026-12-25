// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the document template holds.
//!
//! One composition is one document as an HL7 v2 message carries it: its number
//! and its statuses, and its content unchanged as media files in the report's
//! context. The CKM publishes no entry archetype for a whole document, so the
//! composition has no content of its own. No specification governs which
//! archetypes a document uses: our own design, on the published archetypes of the
//! CKM.

use openehr_its::opt14_writer::TemplateDefinition;

use crate::parts::{About, MEDIA_FILE, coded_or_text, placed, using};

/// The report: its id, its statuses and its open context.
const REPORT: &str = "openEHR-EHR-COMPOSITION.report.v1";

/// The archetypes the template names.
pub(crate) const ARCHETYPES: [&str; 2] = [REPORT, MEDIA_FILE];

/// Returns the template's definition.
pub(crate) fn definition() -> TemplateDefinition {
    let mut file = using(MEDIA_FILE);
    file.narrowings = vec![coded_or_text("/items[at0002]")];
    let mut root = using(REPORT);
    root.narrowings = vec![coded_or_text(
        "/context/other_context[at0001]/items[at0005]",
    )];
    root.fills = vec![placed("/context/other_context[at0001]/items[at0006]", file)];
    About {
        id: "ferrobridge_document.v1.0.0",
        purpose: "One document as an HL7 v2 message carries it, such as a letter, a report or a \
                  scan: its number, its statuses and its content as it was sent.",
        keywords: ["document", "letter"],
        use_: "Documents of any sender and any type. The content is stored unchanged, and codes \
               are stored as the sender wrote them.",
        misuse: "Not for results or findings that a sender gives one by one.",
    }
    .definition(root)
}
