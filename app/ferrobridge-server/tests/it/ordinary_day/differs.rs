// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the bridge does otherwise than the cases expect.

use super::Differs;

/// The rows, each with its issue. Take a row out once its case goes right, and
/// never add one to get a change through.
pub(super) const DIFFERS: &[Differs] = &[
    Differs {
        name: "lab-no-requester",
        issue: 3645,
        because: "names no clinician",
        answer: "AE E@OBX-16",
        record: &[],
        person: "",
    },
    Differs {
        name: "lab-text-in-lines",
        issue: 3646,
        because: "",
        answer: "AA",
        record: &[
            "2026-12-01 09:00 Verslag Final",
            "2026-12-01 09:00 Verslag Geen infiltraat. Final",
            "2026-12-01 09:00 Verslag Hart niet vergroot. Final",
        ],
        person: "",
    },
    Differs {
        name: "lab-pdf",
        issue: 3072,
        because: "cannot be stored",
        answer: "AE E@OBX-5",
        record: &[],
        person: "",
    },
    Differs {
        name: "vaccination-one",
        issue: 3648,
        because: "",
        answer: "AA",
        record: &[
            "2026-12-03 09:45 Dose administered: MMR 0.5 mL, lot LOT-A1, until 2027-06-30, Injection, subcutaneous, Linkerarm",
        ],
        person: "",
    },
];
