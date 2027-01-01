// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The table values the stub terminology server of the HL7 v2 cases holds.

/// The table values the stub terminology server translates: the map, the code
/// and the system, code and display it becomes. As `FerroTERM` over the published maps, a
/// translation has no display, and a `$lookup` of the code has it. A result needs OBX-11 and
/// OBR-25, each `F`, `P` or `C`, OBX-11 also `R`, `S`, `I`, `V`, `A`, `B` and `X`, the visit PV1-2 `I`
/// and PV1-4 `R`, a vaccination RXA-20 `CP` or, refused, `RE`, a death PID-30 `Y` or `N`, and the
/// sex PID-8 `M` or `F`.
/// The map of a site's own tests knows its code `K`, and the one of specimen types the code `LIQ`.
pub(super) const TRANSLATED: [(&str, &str, [&str; 3]); 25] = [
    (
        "/table-hl70001-to-administrative-gender",
        "M",
        ["http://hl7.org/fhir/administrative-gender", "male", "Male"],
    ),
    (
        "/table-hl70001-to-administrative-gender",
        "F",
        [
            "http://hl7.org/fhir/administrative-gender",
            "female",
            "Female",
        ],
    ),
    (
        "/local-tests",
        "K",
        ["http://loinc.org", "2823-3", "Potassium"],
    ),
    (
        "/table-hl70136-to-special-values",
        "Y",
        [
            "http://terminology.hl7.org/CodeSystem/special-values",
            "true",
            "true",
        ],
    ),
    (
        "/table-hl70136-to-special-values",
        "N",
        [
            "http://terminology.hl7.org/CodeSystem/special-values",
            "false",
            "false",
        ],
    ),
    (
        "/table-hl70085-result-to-observation-status",
        "R",
        [
            "http://hl7.org/fhir/observation-status",
            "preliminary",
            "Preliminary",
        ],
    ),
    (
        "/table-hl70085-result-to-observation-status",
        "S",
        [
            "http://hl7.org/fhir/observation-status",
            "preliminary",
            "Preliminary",
        ],
    ),
    (
        "/table-hl70085-result-to-observation-status",
        "D",
        [
            "http://hl7.org/fhir/observation-status",
            "entered-in-error",
            "Entered in Error",
        ],
    ),
    (
        "/table-hl70085-result-to-observation-status",
        "W",
        [
            "http://hl7.org/fhir/observation-status",
            "entered-in-error",
            "Entered in Error",
        ],
    ),
    (
        "/table-hl70085-result-to-observation-status",
        "I",
        [
            "http://hl7.org/fhir/observation-status",
            "registered",
            "Registered",
        ],
    ),
    (
        "/table-hl70085-result-to-observation-status",
        "V",
        ["http://hl7.org/fhir/observation-status", "final", "Final"],
    ),
    (
        "/table-hl70085-result-to-observation-status",
        "X",
        [
            "http://hl7.org/fhir/observation-status",
            "cancelled",
            "Cancelled",
        ],
    ),
    (
        "/table-hl70085-result-to-observation-status",
        "A",
        [
            "http://hl7.org/fhir/observation-status",
            "amended",
            "Amended",
        ],
    ),
    (
        "/table-hl70085-result-to-observation-status",
        "B",
        [
            "http://hl7.org/fhir/observation-status",
            "amended",
            "Amended",
        ],
    ),
    (
        "/table-hl70085-result-to-observation-status",
        "P",
        [
            "http://hl7.org/fhir/observation-status",
            "preliminary",
            "Preliminary",
        ],
    ),
    (
        "/table-hl70085-result-to-observation-status",
        "C",
        [
            "http://hl7.org/fhir/observation-status",
            "corrected",
            "Corrected",
        ],
    ),
    (
        "/table-hl70123-queries-to-diagnostic-report-status",
        "P",
        [
            "http://hl7.org/fhir/diagnostic-report-status",
            "preliminary",
            "Preliminary",
        ],
    ),
    (
        "/table-hl70123-queries-to-diagnostic-report-status",
        "C",
        [
            "http://hl7.org/fhir/diagnostic-report-status",
            "corrected",
            "Corrected",
        ],
    ),
    (
        "/table-hl70085-result-to-observation-status",
        "F",
        ["http://hl7.org/fhir/observation-status", "final", "Final"],
    ),
    (
        "/table-hl70123-queries-to-diagnostic-report-status",
        "F",
        [
            "http://hl7.org/fhir/diagnostic-report-status",
            "final",
            "Final",
        ],
    ),
    (
        "/table-hl70322-to-event-status",
        "CP",
        ["http://hl7.org/fhir/event-status", "completed", "Completed"],
    ),
    (
        "/table-hl70322-to-event-status",
        "RE",
        ["http://hl7.org/fhir/event-status", "not-done", "Not Done"],
    ),
    (
        "/table-hl70004-to-v3-actcode",
        "I",
        [
            "http://terminology.hl7.org/CodeSystem/v3-ActCode",
            "IMP",
            "inpatient encounter",
        ],
    ),
    (
        "/table-hl70007-to-v2-0007",
        "R",
        [
            "http://terminology.hl7.org/CodeSystem/v2-0007",
            "R",
            "Routine",
        ],
    ),
    (
        "/table-hl70487-to-v2-0487",
        "LIQ",
        [
            "http://terminology.hl7.org/CodeSystem/v2-0487",
            "LIQ",
            "Liquid, Unspecified",
        ],
    ),
];
