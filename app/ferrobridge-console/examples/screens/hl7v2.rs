// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The HL7 v2 face's fixtures, after the canvas: today's messages by type
//! and the concept maps the face runs. Every code and count is invented.

use ferrobridge_operator_api::hl7v2::{
    ConceptMap, ConceptMaps, Ends, Kind, MessageType, Origin, Today,
};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// One message type: its type, accepted, refused and when it was last answered.
const TYPES: [(&str, u64, u64, Option<&str>); 5] = [
    ("ADT^A08", 1_102, 1, Some("2026-12-18T10:42:00Z")),
    ("ORU^R01", 760, 0, Some("2026-12-18T10:41:00Z")),
    ("ADT^A01", 412, 0, Some("2026-12-18T10:40:00Z")),
    ("VXU^V04", 30, 0, Some("2026-12-18T09:58:00Z")),
    ("SIU^S12", 0, 0, None),
];

/// Today's messages.
fn today() -> Today {
    Today {
        at: String::from("2026-12-18T10:45:00Z"),
        messages: TYPES.iter().map(|each| each.1 + each.2).sum(),
        refused: TYPES.iter().map(|each| each.2).sum(),
        types: TYPES
            .iter()
            .map(|&(kind, accepted, refused, last)| MessageType {
                r#type: Some(kind.to_owned()),
                accepted,
                refused,
                last: last.map(str::to_owned),
            })
            .collect(),
    }
}

/// One concept map: id, title, kind, origin, its ends, rows and messages.
type MapFixture = (
    &'static str,
    &'static str,
    Kind,
    Origin,
    (&'static str, &'static str),
    u64,
    u64,
);

/// The concept maps the face runs.
const MAPS: [MapFixture; 5] = [
    (
        "message-adt-a01-to-bundle",
        "ADT A01 to Bundle",
        Kind::Message,
        Origin::Guide,
        ("ADT_A01", "Bundle"),
        14,
        412,
    ),
    (
        "segment-pv1-to-encounter",
        "PV1 to Encounter",
        Kind::Segment,
        Origin::Guide,
        ("PV1", "Encounter"),
        9,
        1_514,
    ),
    (
        "datatype-cwe-to-codeableconcept",
        "CWE to CodeableConcept",
        Kind::Datatype,
        Origin::Supplement,
        ("CWE", "CodeableConcept"),
        62,
        760,
    ),
    (
        "table-hl70001-to-administrative-gender",
        "Administrative sex",
        Kind::Table,
        Origin::Override,
        (
            "http://terminology.hl7.org/CodeSystem/v2-0001",
            "http://hl7.org/fhir/administrative-gender",
        ),
        0,
        1_514,
    ),
    (
        "zpv-local",
        "Local visit segment",
        Kind::Other,
        Origin::Supplement,
        ("ZPV", "Encounter"),
        0,
        1,
    ),
];

/// The concept maps.
fn maps() -> ConceptMaps {
    ConceptMaps {
        counted_since: String::from("2026-12-18T00:00:00Z"),
        maps: MAPS
            .iter()
            .map(
                |&(id, title, kind, origin, (source, target), rows, messages)| ConceptMap {
                    id: id.to_owned(),
                    url: format!("https://hl7v2.example/ConceptMap/{id}"),
                    title: Some(title.to_owned()),
                    kind,
                    origin,
                    ends: vec![Ends {
                        source: source.to_owned(),
                        target: target.to_owned(),
                    }],
                    rows,
                    messages,
                },
            )
            .collect(),
    }
}

/// The dry run of a synthetic `ORU^R01`: the message Bundle with its
/// patient and one result, and the outcomes of the guide's maps.
const TRANSFORMED: &str = r#"{"message_type":"ORU^R01","structure":"ORU_R01","version":"2.5.1","source":"synthetic-lab","outcomes":{"mapped":14,"translated":3},"bundle":{"resourceType":"Bundle","type":"message","entry":[{"resource":{"resourceType":"Patient","identifier":[{"system":"urn:oid:2.999.1","value":"synthetic-0001"}]}},{"resource":{"resourceType":"Observation","status":"final","code":{"coding":[{"system":"http://loinc.org","code":"2345-7"}]},"valueQuantity":{"value":5.4,"unit":"mmol/L"}}}]}}"#;

/// Mounts the HL7 v2 face's answers on `bridge`.
pub(super) async fn mount(bridge: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/operator/hl7v2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(today()))
        .mount(bridge)
        .await;
    Mock::given(method("GET"))
        .and(path("/operator/hl7v2/concept-maps"))
        .respond_with(ResponseTemplate::new(200).set_body_json(maps()))
        .mount(bridge)
        .await;
    Mock::given(method("POST"))
        .and(path("/operator/hl7v2/transform"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(TRANSFORMED, "application/json"))
        .mount(bridge)
        .await;
}
