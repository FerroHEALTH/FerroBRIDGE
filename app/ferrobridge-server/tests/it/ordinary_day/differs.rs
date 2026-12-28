// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the bridge does otherwise than the cases expect.

use super::Differs;

/// The rows, each with its issue. Take a row out once its case goes right, and
/// never add one to get a change through.
pub(super) const DIFFERS: &[Differs] = &[
    Differs {
        name: "lab-inr",
        issue: 3055,
        because: "DV_QUANTITY.units",
        answer: "AE E@",
        record: &[],
        person: "",
    },
    Differs {
        name: "lab-blood-gas-ph",
        issue: 3055,
        because: "DV_QUANTITY.units",
        answer: "AE E@",
        record: &[],
        person: "",
    },
    Differs {
        name: "lab-comment",
        issue: 3642,
        because: "is not in the record",
        answer: "AA W@NTE[2]",
        record: &["2026-12-01 09:30 Kalium 6.1 mmol/L (3.5-5.0) H Final # Monster hemolytisch."],
        person: "",
    },
    Differs {
        name: "lab-local-codes",
        issue: 3056,
        because: "CODE_PHRASE.terminology_id",
        answer: "AE E@",
        record: &[],
        person: "",
    },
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
        name: "lab-number-with-name-and-oid",
        issue: 3658,
        because: "no identifier NamingSystem",
        answer: "AE E@PID-3",
        record: &["no record"],
        person: "",
    },
    Differs {
        name: "visit-transfer-cancelled",
        issue: 3643,
        because: "ADT_A12",
        answer: "AR E@",
        record: &["2026-12-02 08:45 to open, IC, 3, 1, inpatient encounter, by Alex Arts"],
        person: "Hendrik Proefpersoon 1951-06-20 male",
    },
    Differs {
        name: "patient-two-numbers",
        issue: 3644,
        because: "no identifier NamingSystem",
        answer: "AE E@PID-3",
        record: &["no record"],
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
