// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the visit template holds.
//!
//! One composition is one stay or attendance under one visit number. When it
//! began and ended, where the patient is and who treats them stand in the
//! event context, which the reference model has for them. The type of the
//! contact and the reason stand in one entry, and a death in another, since the
//! encounter archetype leaves its content open. No specification governs which archetypes a visit
//! uses: our own design, on the published archetypes of the CKM.

use openehr_its::opt14_writer::{SlotFill, TemplateDefinition};

use crate::parts::{About, between, using};

/// The visit: its event context.
const ENCOUNTER: &str = "openEHR-EHR-COMPOSITION.encounter.v1";

/// The type of the contact and the reason for it.
const REASON: &str = "openEHR-EHR-EVALUATION.reason_for_encounter.v1";

/// The death of the patient, when the visit ended with it.
const DEATH: &str = "openEHR-EHR-EVALUATION.death_summary.v1";

/// The archetypes the template names.
pub(crate) const ARCHETYPES: [&str; 3] = [ENCOUNTER, REASON, DEATH];

/// Returns the template's definition.
pub(crate) fn definition() -> TemplateDefinition {
    let mut root = using(ENCOUNTER);
    root.fills = [REASON, DEATH]
        .map(|entry| SlotFill {
            path: "/content".to_owned(),
            occurrences: Some(between(0, 1)),
            filler: using(entry),
        })
        .into();
    About {
        id: "ferrobridge_visit.v1.0.0",
        purpose: "One visit as the ADT messages of an HL7 v2 sender tell of it: when it began and \
                  ended, where the patient is, who treats them, the reason, and whether the \
                  patient died.",
        keywords: ["visit", "admission"],
        use_: "One stay or attendance under one visit number. Each later message about it makes a \
               new version.",
        misuse: "Not for an episode of care of several visits, and not for what was found or done \
                 during the visit.",
    }
    .definition(root)
}
