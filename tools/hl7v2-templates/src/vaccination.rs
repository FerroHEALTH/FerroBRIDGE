// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the vaccination template holds.
//!
//! One composition is one vaccination as a sender reports it: given, given in
//! part, or not given, now or long ago. The action's own steps tell these
//! apart. The vaccine's batch, maker and expiry and the dose stand in the
//! clusters the action has slots for, and the place in its extension. No
//! specification governs which
//! archetypes a vaccination uses: our own design, on the published archetypes
//! of the CKM.

use openehr_its::opt14_writer::{SlotFill, TemplateDefinition};

use crate::parts::{About, between, coded_or_text, placed, using};

/// The report.
const REPORT: &str = "openEHR-EHR-COMPOSITION.report.v1";

/// The vaccination: its step, its time and its vaccine.
const MEDICATION: &str = "openEHR-EHR-ACTION.medication.v1";

/// The vaccine: its batch, its maker and its expiry.
const PRODUCT: &str = "openEHR-EHR-CLUSTER.medication.v2";

/// The dose.
const DOSAGE: &str = "openEHR-EHR-CLUSTER.dosage.v2";

/// The place it was given at.
const ORGANISATION: &str = "openEHR-EHR-CLUSTER.organisation.v1";

/// The address of the place, with its country.
const ADDRESS: &str = "openEHR-EHR-CLUSTER.address.v1";

/// The archetypes the template names.
pub(crate) const ARCHETYPES: [&str; 6] =
    [REPORT, MEDICATION, PRODUCT, DOSAGE, ORGANISATION, ADDRESS];

/// Returns the template's definition.
pub(crate) fn definition() -> TemplateDefinition {
    let mut place = using(ORGANISATION);
    place.fills = vec![placed("/items[at0005]", using(ADDRESS))];
    let mut medication = using(MEDICATION);
    medication.fills = vec![
        placed("/description[at0017]/items[at0104]", using(PRODUCT)),
        placed("/description[at0017]/items[at0131]", using(DOSAGE)),
        placed("/protocol[at0030]/items[at0085]", place),
    ];
    // The vaccine, the comment, the reason, the indication, the route and the body site.
    medication.narrowings = ["at0020", "at0024", "at0021", "at0156"]
        .iter()
        .map(|code| format!("/description[at0017]/items[{code}]"))
        .chain(
            ["at0147", "at0141"]
                .iter()
                .map(|code| format!("/description[at0017]/items[at0140]/items[{code}]")),
        )
        .map(|path| coded_or_text(&path))
        .collect();
    let mut root = using(REPORT);
    root.fills = vec![SlotFill {
        path: "/content".to_owned(),
        occurrences: Some(between(1, 1)),
        filler: medication,
    }];
    About {
        id: "ferrobridge_vaccination.v1.0.0",
        purpose: "One vaccination as a sender reports it: the vaccine, when, how much, where on \
                  the body and by whom, or that it was not given and why.",
        keywords: ["vaccination", "immunisation"],
        use_: "Vaccinations of any sender, given now or told from history. Codes are stored as \
               the sender wrote them.",
        misuse: "Not for a vaccination that is planned or advised, and not for any other \
                 medication.",
    }
    .definition(root)
}
