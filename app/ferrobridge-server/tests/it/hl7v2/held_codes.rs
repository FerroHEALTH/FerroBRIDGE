// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The codes the stub terminology server of the HL7 v2 cases holds.

use ferrobridge_testkit::stubs::terminology;
use wiremock::{Request, Respond, ResponseTemplate};

use super::MAP_NOT_HELD;
use super::translated::TRANSLATED;

/// The system of a document's completion status (TXA-17), which HL7 v2 sends without a display.
const COMPLETION: &str = "http://terminology.hl7.org/CodeSystem/v2-0271";

/// The codes of [`COMPLETION`] with the displays HL7 Terminology publishes.
const COMPLETIONS: [(&str, &str); 7] = [
    ("DI", "Dictated"),
    ("DO", "Documented"),
    ("IP", "In Progress"),
    ("IN", "Incomplete"),
    ("PA", "Pre-authenticated"),
    ("AU", "Authenticated"),
    ("LA", "Legally authenticated"),
];

/// The system of a document's availability (TXA-19), with the displays of its codes.
const AVAILABILITIES: (&str, [(&str, &str); 4]) = (
    "http://terminology.hl7.org/CodeSystem/v2-0273",
    [
        ("AV", "Available for patient care"),
        ("CA", "Deleted"),
        ("OB", "Obsolete"),
        ("UN", "Unavailable for patient care"),
    ],
);

/// The names of code systems (HL7 table 0396) the registry of the stub settles.
pub(super) const NAMED_SYSTEMS: [(&str, &str); 3] = [
    ("RXNORM", "http://www.nlm.nih.gov/research/umls/rxnorm"),
    ("SCT", "http://snomed.info/sct"),
    (
        "2.16.840.1.113883.18.311",
        "http://terminology.hl7.org/CodeSystem/v2-0487",
    ),
];

/// The codes of an allergy the stub holds: a medicine of `RxNorm`, two of SNOMED CT, and of
/// HL7's own tables a severity (0128) and clinical statuses (0438).
const OF_ALLERGIES: [[&str; 3]; 6] = [
    [NAMED_SYSTEMS[0].1, "7980", "penicillin G"],
    [NAMED_SYSTEMS[1].1, "91935009", "Allergy to peanut"],
    [NAMED_SYSTEMS[1].1, "716186003", "No known allergy"],
    [
        "http://terminology.hl7.org/CodeSystem/v2-0128",
        "SV",
        "Severe",
    ],
    [
        "http://terminology.hl7.org/CodeSystem/v2-0438",
        "S",
        "suspect",
    ],
    [
        "http://terminology.hl7.org/CodeSystem/v2-0438",
        "I",
        "confirmed but inactive",
    ],
];

/// A terminology server loaded with [`TRANSLATED`], [`COMPLETIONS`] and
/// [`OF_ALLERGIES`], alone or in a `batch`. Every other translation states no match, and
/// every other code is not found.
#[derive(Debug, Clone, Copy)]
pub(super) struct HeldCodes;

impl Respond for HeldCodes {
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn respond(&self, request: &Request) -> ResponseTemplate {
        terminology::each_parameters(request, |body| {
            let parameter = |name: &str, kind: &str| {
                body["parameter"]
                    .as_array()
                    .and_then(|parameters| {
                        parameters
                            .iter()
                            .find(|parameter| parameter["name"] == name)
                            .and_then(|parameter| parameter[kind].as_str())
                    })
                    .map_or_default(String::from)
            };
            let url = parameter("url", "valueUri");
            let code = parameter("code", "valueCode");
            let system = parameter("system", "valueUri");
            if url.is_empty() {
                let translated = TRANSLATED.iter().map(|(_, _, known)| *known);
                let completions = COMPLETIONS.map(|(code, display)| [COMPLETION, code, display]);
                let known = translated
                    .chain(completions)
                    .chain(
                        (AVAILABILITIES.1).map(|(code, display)| [AVAILABILITIES.0, code, display]),
                    )
                    .chain(OF_ALLERGIES)
                    .find(|[of, name, _]| system == *of && code == *name);
                let Some([of, _, display]) = known else {
                    let absent =
                        terminology::outcome_body("not-found", Some("not-found"), "no such code");
                    return (404, absent);
                };
                let looked_up = terminology::lookup_body(of, display, None, &[], &[]);
                return (200, terminology::parameters_resource(&looked_up));
            }
            if url == MAP_NOT_HELD {
                let absent = terminology::outcome_body("not-found", None, "no such concept map");
                return (404, absent);
            }
            let found = TRANSLATED
                .iter()
                .find(|(map, from, _)| url.ends_with(map) && code == *from);
            let parameters = if let Some((_, _, [system, code, _])) = found {
                vec![
                    serde_json::json!({"name": "result", "valueBoolean": true}),
                    serde_json::json!({"name": "match", "part": [
                        {"name": "equivalence", "valueCode": "equivalent"},
                        {"name": "concept", "valueCoding": {"system": system, "code": code}},
                    ]}),
                ]
            } else {
                vec![
                    serde_json::json!({"name": "result", "valueBoolean": false}),
                    serde_json::json!({"name": "message", "valueString": "no mapping for the code"}),
                ]
            };
            (200, terminology::parameters_resource(&parameters))
        })
    }
}
