// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The guide's `IF CX.4 IN` identifier registry condition on CX.4 to
//! `system`: a universal id names its system, any other assigning authority
//! is searched as an identifier `NamingSystem`.

use std::time::Duration;

use ferrobridge_hl7v2::map::encapsulated::MediaTypes;
use ferrobridge_hl7v2::map::{MapError, Mapped, Outcome, map};
use ferrobridge_testkit::stubs::terminology;
use wiremock::{Mock, ResponseTemplate};

use crate::fixtures;
use crate::map::{resources, tables};
use crate::support;

/// The system the registry holds for the assigning authority `NORTHHOSP`.
const NORTHHOSP: &str = "http://example.org/fhir/sid/northhosp-mrn";

/// An admission whose PID-3 is `pid_3`.
fn admission(pid_3: &str) -> Vec<u8> {
    let pid = format!("PID|1||{pid_3}||Doe^Anna^^^^^L||19920304|F");
    fixtures::message(&[
        b"MSH|^~\\&|ADMIT|NORTHHOSP|EHR|SOUTHCLINIC|20260925090000+0200||ADT^A01^ADT_A01|MSG00002|P|2.5.1",
        b"EVN||20260925085900+0200",
        pid.as_bytes(),
        b"PV1|1|I|WARD1^101^A",
    ])
}

/// Maps `message` against a registry holding `registered`, returning the
/// run and the registry searches the server received.
async fn mapped_against(message: &[u8], registered: &[(&str, &str)]) -> (Mapped, usize) {
    let tables = tables();
    let (server, client) = tables.serve().await;
    support::mount_registry(&server, registered).await;
    let mapped = map(
        &support::parsed(message),
        support::corpus(),
        Some(&client),
        &MediaTypes::default(),
    )
    .await
    .expect("the message maps");
    let searches = server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|request| request.url.path() == "/r4/NamingSystem")
        .count();
    (mapped, searches)
}

/// The `system` of the Patient's first identifier.
fn system(mapped: Mapped) -> Option<String> {
    let bundle = mapped.into_bundle();
    let patient = resources(&bundle, "Patient").into_iter().next()?;
    patient
        .get("identifier")?
        .as_array()?
        .first()?
        .get("system")?
        .as_str()
        .map(String::from)
}

#[tokio::test]
async fn a_registered_assigning_authority_names_the_identifier_system() {
    let (mapped, searches) = mapped_against(
        &admission("PAT-0002^^^NORTHHOSP^MR"),
        &[("NORTHHOSP", NORTHHOSP)],
    )
    .await;
    assert_eq!(1, searches);
    assert!(
        !mapped
            .outcomes()
            .iter()
            .any(|outcome| matches!(outcome, Outcome::Unregistered { .. })),
        "{:?}",
        mapped.outcomes()
    );
    assert_eq!(Some(String::from(NORTHHOSP)), system(mapped));
}

#[tokio::test]
async fn an_unregistered_assigning_authority_leaves_the_system_unwritten_and_counted() {
    let (mapped, searches) = mapped_against(&admission("PAT-0002^^^NORTHHOSP^MR"), &[]).await;
    assert_eq!(1, searches);
    let unregistered: Vec<&str> = mapped
        .outcomes()
        .iter()
        .filter_map(|outcome| match outcome {
            Outcome::Unregistered { at, authority, .. } => {
                assert_eq!(("PID", Some(3)), (at.segment.as_ref(), at.field));
                Some(authority.as_str())
            }
            _ => None,
        })
        .collect();
    assert_eq!(vec!["NORTHHOSP"], unregistered);
    assert_eq!(None, system(mapped));
}

#[tokio::test]
async fn an_iso_universal_id_names_its_oid_with_no_registry_search() {
    let (mapped, searches) = mapped_against(&admission("PAT-0002^^^&2.999.1&ISO^MR"), &[]).await;
    assert_eq!(0, searches);
    assert_eq!(Some(String::from("urn:oid:2.999.1")), system(mapped));
}

#[tokio::test]
async fn two_registrations_of_one_authority_leave_the_system_unwritten() {
    let tables = tables();
    let (server, client) = tables.serve().await;
    Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/r4/NamingSystem"))
        .respond_with(terminology::naming_systems(&[
            ("NORTHHOSP", NORTHHOSP),
            ("NORTHHOSP", "http://example.org/fhir/sid/other"),
        ]))
        .with_priority(1)
        .mount(&server)
        .await;
    let mapped = map(
        &support::parsed(&admission("PAT-0002^^^NORTHHOSP^MR")),
        support::corpus(),
        Some(&client),
        &MediaTypes::default(),
    )
    .await
    .expect("the message maps");
    assert!(
        mapped.outcomes().iter().any(|outcome| matches!(
            outcome,
            Outcome::RegistryAmbiguous { systems, .. } if systems.len() == 2
        )),
        "{:?}",
        mapped.outcomes()
    );
    assert_eq!(None, system(mapped));
}

/// The names a registry holds, each with its system.
type Names<'a> = &'a [(&'a str, &'a str)];

/// The four forms of an `HD` in PID-3 (HL7 v2.5 §2.A.33), against a registry that
/// holds a name under a system: the universal id decides wherever there is one.
#[tokio::test]
async fn an_authority_is_read_by_its_universal_id_and_by_its_name_alone_without_one() {
    const OID: &str = "urn:oid:2.999.1";
    let cases: [(&str, Names<'_>, &str, bool); 8] = [
        ("NORTHHOSP", &[("NORTHHOSP", NORTHHOSP)], NORTHHOSP, false),
        ("&2.999.1&ISO", &[("NORTHHOSP", NORTHHOSP)], OID, false),
        // Nobody registered the name, or it is registered for the same OID.
        ("NORTHHOSP&2.999.1&ISO", &[], OID, false),
        ("NORTHHOSP&2.999.1&ISO", &[("NORTHHOSP", OID)], OID, false),
        // One registration holds both, under the address the site chose.
        (
            "NORTHHOSP&2.999.1&ISO",
            &[("NORTHHOSP", NORTHHOSP), ("2.999.1", NORTHHOSP)],
            NORTHHOSP,
            false,
        ),
        // The name is of another system than the OID.
        (
            "NORTHHOSP&2.999.1&ISO",
            &[("NORTHHOSP", NORTHHOSP)],
            OID,
            true,
        ),
        (
            "NORTHHOSP&2.999.1&ISO",
            &[("NORTHHOSP", NORTHHOSP), ("2.999.1", "urn:other")],
            OID,
            true,
        ),
        (
            "NORTHHOSP&0b6a3f9e-0000-4000-8000-000000000001&UUID",
            &[],
            "urn:uuid:0b6a3f9e-0000-4000-8000-000000000001",
            false,
        ),
    ];
    for (authority, registered, expected, is_contradicted) in cases {
        let message = admission(&format!("PAT-0002^^^{authority}^MR"));
        let (mapped, _) = mapped_against(&message, registered).await;
        let told = mapped
            .outcomes()
            .iter()
            .any(|outcome| matches!(outcome, Outcome::AuthorityContradicted { .. }));
        assert_eq!(is_contradicted, told, "{authority} {registered:?}");
        let refused = mapped.outcomes().iter().any(|outcome| {
            matches!(
                outcome,
                Outcome::Unregistered { .. } | Outcome::RegistryAmbiguous { .. }
            )
        });
        assert!(!refused, "{authority}: {:?}", mapped.outcomes());
        assert_eq!(
            Some(String::from(expected)),
            system(mapped),
            "{authority} {registered:?}"
        );
    }
}

/// A universal id without a URI leaves the system to the name, unless the registry holds
/// the id for another authority: then nothing says whose number it is.
#[tokio::test]
async fn a_name_never_decides_against_a_universal_id_the_registry_holds_for_another() {
    const ELSEWHERE: &str = "http://example.org/fhir/sid/other";
    for id in ["2.999.2&iso", "2.999.2&L", "2.999.2", "group.example&DNS"] {
        let written = id.split('&').next().unwrap_or_default();
        let message = admission(&format!("PAT-0002^^^NORTHHOSP&{id}^MR"));
        for (of_id, expected) in [
            (None, Some(NORTHHOSP)),
            (Some(NORTHHOSP), Some(NORTHHOSP)),
            (Some(ELSEWHERE), None),
        ] {
            let mut registered = vec![("NORTHHOSP", NORTHHOSP)];
            registered.extend(of_id.map(|system| (written, system)));
            let (mapped, _) = mapped_against(&message, &registered).await;
            let is_unsettled = mapped.outcomes().iter().any(|outcome| {
                matches!(
                    outcome,
                    Outcome::RegistryAmbiguous { systems, .. }
                        if *systems == [NORTHHOSP, ELSEWHERE]
                )
            });
            assert_eq!(expected.is_none(), is_unsettled, "{id} {of_id:?}");
            assert_eq!(expected.map(String::from), system(mapped), "{id} {of_id:?}");
        }
    }
}

#[tokio::test]
async fn a_universal_id_names_its_system_without_a_terminology_server() {
    let mapped = map(
        &support::parsed(&admission("PAT-0002^^^NORTHHOSP&2.999.1&ISO^MR")),
        support::corpus(),
        None,
        &MediaTypes::default(),
    )
    .await
    .expect("the message maps");
    assert_eq!(Some(String::from("urn:oid:2.999.1")), system(mapped));
}

#[tokio::test]
async fn a_refused_registry_search_refuses_the_message_with_the_upstream_status() {
    let tables = tables();
    let (server, client) = tables.serve().await;
    Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/r4/NamingSystem"))
        .respond_with(ResponseTemplate::new(503))
        .with_priority(1)
        .mount(&server)
        .await;
    let refused = map(
        &support::parsed(&admission("PAT-0002^^^NORTHHOSP^MR")),
        support::corpus(),
        Some(&client),
        &MediaTypes::default(),
    )
    .await;
    let Err(MapError::Registry { authority, source }) = refused else {
        panic!("a registry refusal, got {refused:?}");
    };
    assert_eq!("NORTHHOSP", authority);
    assert_eq!("server-failure", source.kind());
}

#[tokio::test]
async fn with_no_terminology_server_the_registry_row_is_counted() {
    let mapped = map(
        &support::parsed(&admission("PAT-0002^^^NORTHHOSP^MR")),
        support::corpus(),
        None,
        &MediaTypes::default(),
    )
    .await
    .expect("the message maps");
    assert!(mapped.outcomes().iter().any(|outcome| matches!(
        outcome,
        Outcome::NoTerminology { row, .. } if row.target == "system"
    )));
}

/// The registry searches `server` received.
async fn searches(server: &wiremock::MockServer) -> usize {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|request| request.url.path() == "/r4/NamingSystem")
        .count()
}

#[tokio::test]
async fn an_authority_is_searched_once_per_max_age_across_messages() {
    let tables = tables();
    let (server, terminology) = tables.serve().await;
    let terminology = terminology.with_max_age(Duration::from_secs(1));
    support::mount_registry(&server, &[("NORTHHOSP", NORTHHOSP)]).await;
    let message = support::parsed(&admission("PAT-0002^^^NORTHHOSP^MR"));
    let first = map(
        &message,
        support::corpus(),
        Some(&terminology),
        &MediaTypes::default(),
    )
    .await
    .expect("the message maps");
    assert_eq!(Some(String::from(NORTHHOSP)), system(first));
    let again = map(
        &message,
        support::corpus(),
        Some(&terminology.clone()),
        &MediaTypes::default(),
    )
    .await
    .expect("the message maps");
    assert_eq!(Some(String::from(NORTHHOSP)), system(again));
    assert_eq!(
        1,
        searches(&server).await,
        "no second search within the max age"
    );
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let later = map(
        &message,
        support::corpus(),
        Some(&terminology),
        &MediaTypes::default(),
    )
    .await
    .expect("the message maps");
    assert_eq!(Some(String::from(NORTHHOSP)), system(later));
    assert_eq!(
        2,
        searches(&server).await,
        "a search again after the max age"
    );
}

#[tokio::test]
async fn an_unregistered_answer_is_held_like_a_system() {
    let tables = tables();
    let (server, terminology) = tables.serve().await;
    support::mount_registry(&server, &[]).await;
    let message = support::parsed(&admission("PAT-0002^^^NORTHHOSP^MR"));
    for _ in 0..2 {
        let mapped = map(
            &message,
            support::corpus(),
            Some(&terminology),
            &MediaTypes::default(),
        )
        .await
        .expect("the message maps");
        assert!(
            mapped
                .outcomes()
                .iter()
                .any(|outcome| matches!(outcome, Outcome::Unregistered { .. })),
            "{:?}",
            mapped.outcomes()
        );
    }
    assert_eq!(1, searches(&server).await);
}

#[tokio::test]
async fn a_refused_search_is_never_held() {
    let tables = tables();
    let (server, terminology) = tables.serve().await;
    Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/r4/NamingSystem"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    support::mount_registry(&server, &[("NORTHHOSP", NORTHHOSP)]).await;
    let message = support::parsed(&admission("PAT-0002^^^NORTHHOSP^MR"));
    let refused = map(
        &message,
        support::corpus(),
        Some(&terminology),
        &MediaTypes::default(),
    )
    .await;
    assert!(
        matches!(refused, Err(MapError::Registry { .. })),
        "{refused:?}"
    );
    let mapped = map(
        &message,
        support::corpus(),
        Some(&terminology),
        &MediaTypes::default(),
    )
    .await
    .expect("the message maps");
    assert_eq!(Some(String::from(NORTHHOSP)), system(mapped));
    assert_eq!(2, searches(&server).await, "the refusal held nothing");
}

#[tokio::test]
async fn a_zero_max_age_searches_on_every_message() {
    let tables = tables();
    let (server, terminology) = tables.serve().await;
    let terminology = terminology.with_max_age(Duration::ZERO);
    support::mount_registry(&server, &[("NORTHHOSP", NORTHHOSP)]).await;
    let message = support::parsed(&admission("PAT-0002^^^NORTHHOSP^MR"));
    for _ in 0..2 {
        map(
            &message,
            support::corpus(),
            Some(&terminology),
            &MediaTypes::default(),
        )
        .await
        .expect("the message maps");
    }
    assert_eq!(2, searches(&server).await);
}

/// A result whose test and unit are named in `test` and `unit`, the systems a
/// message gives by a short name, an OID or a URI.
fn result(test: &str, unit: &str) -> Vec<u8> {
    let observation = format!(
        "OBX|1|NM|2345-7^Glucose^{test}||5.4|mmol/L^mmol/L^{unit}|||||F|||20260925130000+0200"
    );
    fixtures::message(&[
        b"MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20260925143000+0200||ORU^R01^ORU_R01|MSG00083|P|2.5.1",
        b"PID|1||PAT-0083^^^&2.999.1&ISO^MR||Doe^Sam^^^^^L||19800101|M",
        b"OBR|1|PLC-1|FIL-1|24323-8^Panel^LN|||20260925120000+0200||||||||||||||||||F",
        observation.as_bytes(),
    ])
}

/// The code system of the test and of the unit of the one Observation, with
/// the names no code system was found for.
async fn systems_of(message: &[u8]) -> (Option<String>, Option<String>, Vec<String>) {
    let tables = tables().answer(
        "table-hl70085-result-to-observation-status",
        "F",
        "http://hl7.org/fhir/observation-status",
        "final",
        "Final",
    );
    let (_server, client) = tables.serve().await;
    let mapped = map(
        &support::parsed(message),
        support::shipped(),
        Some(&client),
        &MediaTypes::default(),
    )
    .await
    .expect("the message maps");
    let unresolved = mapped
        .outcomes()
        .iter()
        .filter_map(|outcome| match outcome {
            Outcome::CodeSystemUnresolved {
                system, systems, ..
            } => {
                assert_eq!(Vec::<String>::new(), *systems, "no registration");
                Some(system.clone())
            }
            _ => None,
        })
        .collect();
    let bundle = mapped.into_bundle();
    let observation = resources(&bundle, "Observation")
        .into_iter()
        .next()
        .expect("the Observation");
    let text = |value: Option<&fhir_types::codec::Value>| {
        value
            .and_then(fhir_types::codec::Value::as_str)
            .map(String::from)
    };
    let coding = observation
        .get("code")
        .and_then(|code| code.get("coding"))
        .and_then(fhir_types::codec::Value::as_array)
        .and_then(|codings| codings.first());
    (
        text(coding.and_then(|coding| coding.get("system"))),
        text(
            observation
                .get("valueQuantity")
                .and_then(|quantity| quantity.get("system")),
        ),
        unresolved,
    )
}

// HL7 v2.5.1 table 0396 names LOINC `LN` and UCUM `UCUM`, and FHIR R4 `Coding.system` is the URI of
// the system (https://hl7.org/fhir/R4/datatypes.html#Coding).
#[tokio::test]
async fn a_registered_code_system_is_written_by_its_uri() {
    assert_eq!(
        (
            Some(String::from("http://loinc.org")),
            Some(String::from("http://unitsofmeasure.org")),
            Vec::new()
        ),
        systems_of(&result("LN", "UCUM")).await
    );
}

#[tokio::test]
async fn a_code_system_nobody_registers_stays_as_it_was_sent_and_is_counted() {
    assert_eq!(
        (
            Some(String::from("99LAB")),
            Some(String::from("L")),
            vec![String::from("99LAB"), String::from("L")]
        ),
        systems_of(&result("99LAB", "L")).await
    );
}

#[tokio::test]
async fn a_code_system_sent_by_its_uri_is_not_searched() {
    let sent = "http://example.org/fhir/CodeSystem/tests";
    let (test, _, unresolved) = systems_of(&result(sent, "UCUM")).await;
    assert_eq!(Some(String::from(sent)), test);
    assert_eq!(Vec::<String>::new(), unresolved);
}
