// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The cases of the ordinary day, in the order they are sent: a case can go on
//! where an earlier one of the same patient ended.

use super::Case;

/// What each message is answered, and what stands in the record after it.
pub(super) const CASES: &[Case] = &[
    // NOTE: HL7 v2.5.1 §7.4.2: the number, the unit (OBX-6), the range (OBX-7), the flag
    // (OBX-8, which may be empty) and the status of each line are the result.
    Case {
        name: "lab-blood-count",
        answer: "AA",
        record: &[
            "2026-12-01 08:15 Hemoglobine 7.2 mmol/L (8.5-11.0) L Final",
            "2026-12-01 08:15 Hematocriet 0.36 L/L (0.40-0.50) L Final",
            "2026-12-01 08:15 Leukocyten 12.4 10*9/L (4.0-10.0) H Final",
            "2026-12-01 08:15 Trombocyten 250 10*9/L (150-400) Final",
            "2026-12-01 08:15 MCV 88 fL (80-100) N Final",
        ],
        person: "",
    },
    Case {
        name: "lab-electrolytes-v231",
        answer: "AA",
        record: &[
            "2026-12-01 08:30 Natrium 139 mmol/L (135-145) Final",
            "2026-12-01 08:30 Kalium 4.1 mmol/L (3.5-5.0) Final",
            "2026-12-01 08:30 Chloride 104 mmol/L (97-107) Final",
        ],
        person: "",
    },
    Case {
        name: "lab-liver-v24",
        answer: "AA",
        record: &[
            "2026-12-01 08:45 ALAT 88 U/L (<45) H Final",
            "2026-12-01 08:45 ASAT 61 U/L (<35) H Final",
            "2026-12-01 08:45 Bilirubine 12 umol/L (<17) N Final",
            "2026-12-01 08:45 Albumine 38 g/L (>35) N Final",
        ],
        person: "",
    },
    // NOTE: HL7 v2.5 §7.4.1, the OBX table: OBX-6 is optional, and an INR has no unit. This source
    // names no `tests_without_unit`, so the record and the sender are told that none was given.
    Case {
        name: "lab-inr",
        answer: "AA W@OBX-6",
        record: &["2026-12-01 09:00 INR 2.5 (no unit given) (2.0-3.0) N Final"],
        person: "",
    },
    // NOTE: HL7 v2.5.1 §7.4.2.6: a pH is a number whose unit laboratories leave empty.
    Case {
        name: "lab-blood-gas-ph",
        answer: "AA W@OBX-6",
        record: &[
            "2026-12-01 10:25 pH arterieel 7.31 (no unit given) (7.35-7.45) L Final",
            "2026-12-01 10:25 pCO2 arterieel 6.8 kPa (4.6-6.0) H Final",
        ],
        person: "",
    },
    Case {
        name: "lab-base-excess",
        answer: "AA",
        record: &[
            "2026-12-01 10:25 pH arterieel 7.31 [pH] (7.35-7.45) L Final",
            "2026-12-01 10:25 Base excess -2.5 mmol/L (-3.0 - 3.0) N Final",
            "2026-12-01 10:25 Zuurstofsaturatie 93 % (95-99) L Final",
        ],
        person: "",
    },
    Case {
        name: "lab-urine-dipstick",
        answer: "AA",
        record: &[
            "2026-12-01 09:30 Glucose neg (neg) Final",
            "2026-12-01 09:30 Eiwit ++ (neg) A Final",
            "2026-12-01 09:30 Nitriet positief (neg) A Final",
            "2026-12-01 09:30 Leukocyten 3+ (neg) A Final",
            "2026-12-01 09:30 pH urine 6.5 (5.0-8.0) Final",
        ],
        person: "",
    },
    Case {
        name: "lab-hba1c-two-units",
        answer: "AA",
        record: &[
            "2026-12-01 09:45 HbA1c IFCC 48 mmol/mol (20-42) H Final",
            "2026-12-01 09:45 HbA1c NGSP 6.5 % (4.0-6.0) H Final",
        ],
        person: "",
    },
    // NOTE: HL7 v2.5.1 §7.4.2.14: OBX-14 is the time of each point of the curve.
    Case {
        name: "lab-glucose-curve",
        answer: "AA",
        record: &[
            "2026-12-01 08:00 Glucose 5.1 mmol/L Final",
            "2026-12-01 09:00 Glucose 9.8 mmol/L Final",
            "2026-12-01 10:00 Glucose 8.2 mmol/L Final",
        ],
        person: "",
    },
    Case {
        name: "lab-blood-group",
        answer: "AA",
        record: &[
            "2026-12-01 09:05 ABO-bloedgroep A Final",
            "2026-12-01 09:05 Rhesus D positief Final",
        ],
        person: "",
    },
    Case {
        name: "lab-serology",
        answer: "AA",
        record: &[
            "2026-12-01 09:10 HBsAg Negative Final",
            "2026-12-01 09:10 Anti-HBs Positief A Final",
            "2026-12-01 09:10 HIV 1+2 niet aangetoond Final",
        ],
        person: "",
    },
    // NOTE: HL7 v2.5.1 §2.A.75, SN: "^1^:^128" is a titre, as "1:80" is in words.
    Case {
        name: "lab-titre",
        answer: "AA",
        record: &[
            "2026-12-01 09:15 ANA 1:80 (<1:80) A Final",
            "2026-12-01 09:15 RPR titer 1:16 A Final",
        ],
        person: "",
    },
    // NOTE: HL7 v2.4 §7.4.2.2: a number with a bound is sent as text or as SN.
    Case {
        name: "lab-less-than",
        answer: "AA",
        record: &[
            "2026-12-01 09:20 CRP <5 mg/L (<10) Final",
            "2026-12-01 09:20 Troponine T <14 ng/L (<14) Final",
        ],
        person: "",
    },
    // NOTE: FerroBRIDGE #3274: an NM with a bound is no number by HL7 v2.3.1 §2.8.27, and it
    // is taken with its bound, since nothing of it is guessed.
    Case {
        name: "lab-less-than-numeric",
        answer: "AA",
        record: &[
            "2026-12-01 09:20 CRP <5 mg/L (<10) Final",
            "2026-12-01 09:20 Kreatinine 79 umol/L (60-110) Final",
        ],
        person: "",
    },
    Case {
        name: "lab-comment",
        answer: "AA",
        record: &[
            "2026-12-01 09:30 Kalium 6.1 mmol/L (3.5-5.0) H Final # Monster hemolytisch. / Graag herhalen.",
        ],
        person: "",
    },
    Case {
        name: "lab-two-orders",
        answer: "AA",
        record: &[
            "2026-12-01 09:40 Kreatinine 132 umol/L (60-110) H Final",
            "2026-12-01 09:40 Hemoglobine 9.1 mmol/L (8.5-11.0) Final",
        ],
        person: "",
    },
    Case {
        name: "lab-preliminary",
        answer: "AA",
        record: &["2026-12-01 10:00 Kalium 5.1 mmol/L (3.5-5.0) H Partial"],
        person: "",
    },
    // NOTE: HL7 v2.5.1 §7.4.2.11: a final result takes the place of a preliminary one.
    Case {
        name: "lab-then-final",
        answer: "AA",
        record: &["2026-12-01 10:00 Kalium 4.9 mmol/L (3.5-5.0) Final"],
        person: "",
    },
    // NOTE: HL7 v2.5.1 chapter 2A, CE: the coding system (CE.3) is optional, so a test without
    // one is the sender's own. The sender is told where it names none: not of `L`, which is a name.
    Case {
        name: "lab-local-codes",
        answer: "AA W@OBR-4 W@OBX[2]-3 W@OBX[3]-3",
        record: &[
            "2026-12-01 10:10 Natrium 141 mmol/L (135-145) Final",
            "2026-12-01 10:10 Kalium 3.9 mmol/L (3.5-5.0) Final",
            "2026-12-01 10:10 KREA 77 umol/L (60-110) Final",
        ],
        person: "",
    },
    // NOTE: HL7 v2.5.1 §7.4.1: the ordering provider (OBR-16) and the observer (OBX-16) are
    // optional, so a low sodium without them is still a result.
    Case {
        name: "lab-no-requester",
        answer: "AA W@OBR-16",
        record: &["2026-12-01 10:20 Natrium 128 mmol/L (135-145) L Final"],
        person: "",
    },
    // NOTE: HL7 v2.4 §2.9.52, XCN: the assigning authority of a number is optional.
    Case {
        name: "lab-requester-bare-number",
        answer: "AA",
        record: &["2026-12-01 10:20 Natrium 129 mmol/L (135-145) L Final"],
        person: "",
    },
    // A result without a time is stored, and the sender and the reader are told.
    Case {
        name: "lab-no-time",
        answer: "AA W@OBR-7",
        record: &["time not stated Natrium 140 mmol/L (135-145) Final"],
        person: "",
    },
    Case {
        name: "lab-pathology-text",
        answer: "AA",
        record: &[
            "2026-12-01 09:00 Conclusie Huidbiopt onderarm. / Geen maligniteit & geen dysplasie. Final",
        ],
        person: "",
    },
    // A reader of a report sees one text. No specification governs lines that each have an OBX
    // of their own: our own design.
    Case {
        name: "lab-text-in-lines",
        answer: "AA",
        record: &["2026-12-01 09:00 Verslag Hart niet vergroot. /  / Geen infiltraat. Final"],
        person: "",
    },
    Case {
        name: "lab-pdf",
        answer: "AA",
        record: &["2026-12-01 09:00 Laboratoriumverslag application/pdf of 15 bytes Final"],
        person: "",
    },
    Case {
        name: "lab-culture-negative",
        answer: "AA",
        record: &["2026-12-01 09:00 Urinekweek Geen groei na 48 uur Final"],
        person: "",
    },
    // NOTE: HL7 v2.5.1 §2.7: a receiver ignores components, fields and segments it does not
    // expect. The bridge says of a segment of the site that it is not in the record.
    Case {
        name: "lab-harmless-mistakes",
        answer: "AA W@ZLB",
        record: &["2026-12-01 10:30 Natrium 138 mmol/L (135-145) Final"],
        person: "",
    },
    Case {
        name: "lab-accents-latin1",
        answer: "AA",
        record: &["2026-12-01 10:30 Natrium 137 mmol/L (135-145) Final # Patiënte was nuchter."],
        person: "",
    },
    Case {
        name: "lab-micro-sign-utf8",
        answer: "AA",
        record: &["2026-12-01 10:30 Kreatinine 81 µmol/L (60-110) Final"],
        person: "",
    },
    Case {
        name: "lab-local-units",
        answer: "AA",
        record: &[
            "2026-12-01 10:30 Leukocyten 8 /gez.veld (0-5) H Final",
            "2026-12-01 10:30 Trombocyten 251 x10^9/l (150-400) Final",
        ],
        person: "",
    },
    Case {
        name: "lab-number-of-the-hospital",
        answer: "AA",
        record: &["2026-12-01 10:30 Natrium 136 mmol/L (135-145) Final"],
        person: "",
    },
    Case {
        name: "lab-bare-number",
        answer: "AA",
        record: &["2026-12-01 10:30 Natrium 144 mmol/L (135-145) Final"],
        person: "",
    },
    // An empty PV1 says nothing of the visit. An empty required field refuses no message but in
    // MSH-9, MSH-10 and MSH-12: our own design.
    Case {
        name: "lab-empty-visit",
        answer: "AA",
        record: &["2026-12-01 10:30 Natrium 145 mmol/L (135-145) Final"],
        person: "",
    },
    // NOTE: HL7 v2.5.1 §2.5.4: a segment ends in a carriage return, which no sender may change.
    Case {
        name: "lab-line-feeds",
        answer: "AR E@",
        record: &[],
        person: "",
    },
    // NOTE: HL7 v2.5.1 §2.A.36, HD: a name beside a universal id names the same authority.
    Case {
        name: "lab-number-with-name-and-oid",
        answer: "AA",
        record: &["2026-12-01 10:30 Natrium 142 mmol/L (135-145) Final"],
        person: "",
    },
    Case {
        name: "visit-admission",
        answer: "AA",
        record: &["2026-12-02 08:45 to open, CHI, 12, 2, inpatient encounter, by Alex Arts"],
        person: "Hendrik Proefpersoon 1951-06-20 male",
    },
    Case {
        name: "visit-transfer",
        answer: "AA W@PV1-6",
        record: &["2026-12-02 08:45 to open, IC, 3, 1, inpatient encounter, by Alex Arts"],
        person: "Hendrik Proefpersoon 1951-06-20 male",
    },
    Case {
        name: "visit-transfer-cancelled",
        answer: "AA",
        record: &["2026-12-02 08:45 to open, CHI, 12, 2, inpatient encounter, by Alex Arts"],
        person: "Hendrik Proefpersoon 1951-06-20 male",
    },
    Case {
        name: "visit-update",
        answer: "AA",
        record: &["2026-12-02 08:45 to open, CHI, 12, 2, inpatient encounter, by Sam Specialist"],
        person: "Hendrik Proefpersoon 1951-06-20 male",
    },
    Case {
        name: "visit-discharge",
        answer: "AA",
        record: &[
            "2026-12-02 08:45 to 2026-12-04 10:55, CHI, 12, 2, inpatient encounter, by Sam Specialist",
        ],
        person: "Hendrik Proefpersoon 1951-06-20 male",
    },
    Case {
        name: "visit-discharge-cancelled",
        answer: "AA",
        record: &["2026-12-02 08:45 to open, CHI, 12, 2, inpatient encounter, by Sam Specialist"],
        person: "Hendrik Proefpersoon 1951-06-20 male",
    },
    Case {
        name: "visit-admission-to-cancel",
        answer: "AA",
        record: &["2026-12-02 09:30 to open, CAR, 4, 1, inpatient encounter, by Alex Arts"],
        person: "Willem Proefpersoon 1962-02-14 male",
    },
    Case {
        name: "visit-admission-cancelled",
        answer: "AA",
        record: &[],
        person: "Willem Proefpersoon 1962-02-14 male",
    },
    Case {
        name: "visit-outpatient",
        answer: "AA",
        record: &["2026-12-02 10:00 to open, POLI-INT, ambulatory, by Alex Arts"],
        person: "Karin Proefpersoon 1983-09-01 female",
    },
    // The diagnosis and the fields a visit has no place for are named to the sender.
    Case {
        name: "visit-admission-full",
        answer: "AA W@DG1 W@PV1-10 W@PV1-14 W@PV1-18",
        record: &[
            "2026-12-02 10:15 to open, NEU, 7, 1, inpatient encounter, Routine, Verwardheid sinds gisteren, by Alex Arts, by Hanna Huisarts",
        ],
        person: "Gerda Proefpersoon 1945-03-17 female",
    },
    Case {
        name: "visit-doctor-bare-number",
        answer: "AA",
        record: &["2026-12-02 10:20 to open, CHI, 14, 1, inpatient encounter, by A. Arts"],
        person: "Otto Proefpersoon 1970-04-12 male",
    },
    // NOTE: HL7 v2.4 §3.4.3: PV1-7 is optional, and an emergency visit starts without a doctor.
    Case {
        name: "visit-without-doctor",
        answer: "AA",
        record: &["2026-12-02 10:30 to open, SEH, emergency"],
        person: "Nel Proefpersoon 1934-05-06 female",
    },
    // A visit is told from another by its number, so the sender hears that it is missing.
    Case {
        name: "visit-without-number",
        answer: "AA W@PV1-19",
        record: &[],
        person: "Loes Proefpersoon 1965-01-01 female",
    },
    Case {
        name: "patient-new",
        answer: "AA",
        record: &[],
        person: "Fleur Proefpersoon 1992-02-28 female",
    },
    Case {
        name: "patient-changed",
        answer: "AA",
        record: &[],
        person: "Fleur Proefpersoon-Voorbeeld 1992-02-29 female",
    },
    Case {
        name: "patient-birth-year",
        answer: "AA",
        record: &[],
        person: "Amir Proefpersoon 1950 male",
    },
    // NOTE: HL7 v2.5.1 §3.4.2.3: PID-3 repeats, and the number of the hospital says who it is. The
    // sender is told that the number of an authority nobody registered is not kept.
    Case {
        name: "patient-two-numbers",
        answer: "AA W@PID-3",
        record: &[],
        person: "Rob Proefpersoon 1957-08-23 male",
    },
    Case {
        name: "patient-partner-name",
        answer: "AA",
        record: &[],
        person: "Eva Maria van der Proef-de Test 1981-10-30 female",
    },
    Case {
        name: "patient-telephones",
        answer: "AA",
        record: &[],
        person: "Mo Proefpersoon 2000-07-04 male",
    },
    Case {
        name: "letter-text",
        answer: "AA",
        record: &[
            "2026-12-03 08:30 Polibrief by Alex Arts, AU, AV: Geachte collega, / Uw patient is klachtenvrij.",
        ],
        person: "",
    },
    Case {
        name: "letter-formatted",
        answer: "AA",
        record: &[
            "2026-12-03 08:30 Discharge summary by Alex Arts, LA: Conclusie / Hersteld & naar huis.",
        ],
        person: "",
    },
    Case {
        name: "letter-pdf",
        answer: "AA",
        record: &["2026-12-03 08:30 Polibrief by Alex Arts, AU: application/pdf of 15 bytes"],
        person: "",
    },
    // NOTE: HL7 table 0191 has AP for other application data and table 0291 no PDF, so the source
    // says which type the sender means (`media_types`).
    Case {
        name: "letter-pdf-table-codes",
        answer: "AA",
        record: &["2026-12-03 08:30 Polibrief by Alex Arts, AU: application/pdf of 15 bytes"],
        person: "",
    },
    Case {
        name: "vaccination-one",
        answer: "AA",
        record: &[
            "2026-12-03 09:45 Dose administered: MMR 0.5 mL, lot LOT-A1, until 2027-06-30, Subcutaan, Linkerarm",
        ],
        person: "",
    },
    // NOTE: HL7 v2.5.1 §4.14.7.6 has 999 for an amount that is not recorded, and a dose from an
    // old booklet has no lot.
    Case {
        name: "vaccination-history",
        answer: "AA W@RXA-10 W@RXA[2]-10",
        record: &[
            "2020-03-16 Dose administered: DTaP, Historical information - source unspecified",
            "2020-05-18 Dose administered: DTaP, Historical information - source unspecified",
            "2026-12-03 10:05 Dose administered: Influenza, seasonal, injectable 0.5 mL, lot LOT-B2",
        ],
        person: "",
    },
    // NOTE: HL7 v2.3.1 §4.8.1: ORC is optional in a VXU^V04, and nobody signs an old booklet.
    Case {
        name: "vaccination-history-alone",
        answer: "AA W@RXA-10",
        record: &["2011-03-16 Dose administered: MMR, Historical information"],
        person: "",
    },
];
