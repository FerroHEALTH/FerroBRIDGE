// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The identifier `NamingSystem` search by unique id
//! (<https://hl7.org/fhir/R4/namingsystem.html#search>).

use crate::support::{RELEASES, client, release_path};
use ferrobridge_term::config::WireVersion;
use ferrobridge_term::error::Error;
use ferrobridge_testkit::stubs::terminology;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// Mounts `response` as the answer of the search for `value` in `version`.
async fn mount(server: &MockServer, version: WireVersion, value: &str, response: ResponseTemplate) {
    Mock::given(method("GET"))
        .and(path(format!("/{}/NamingSystem", release_path(version))))
        .and(query_param("kind", "identifier"))
        .and(query_param("value", value))
        .respond_with(response)
        .mount(server)
        .await;
}

#[tokio::test]
async fn a_registered_unique_id_names_its_uri_in_every_release()
-> Result<(), Box<dyn std::error::Error>> {
    for &version in RELEASES {
        let server = MockServer::start().await;
        let registered =
            terminology::naming_systems(&[("NORTHLAB", "http://example.org/sid/northlab")]);
        mount(&server, version, "NORTHLAB", registered).await;
        let systems = client(&server, version)?
            .identifier_systems("NORTHLAB")
            .await?;
        assert_eq!(
            vec![String::from("http://example.org/sid/northlab")],
            systems
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_prefix_match_of_the_string_search_is_no_registration()
-> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    let registered =
        terminology::naming_systems(&[("NORTHLAB2", "http://example.org/sid/northlab2")]);
    mount(&server, WireVersion::R4, "NORTHLAB", registered).await;
    let systems = client(&server, WireVersion::R4)?
        .identifier_systems("NORTHLAB")
        .await?;
    assert_eq!(Vec::<String>::new(), systems);
    Ok(())
}

#[tokio::test]
async fn an_unregistered_unique_id_names_no_system() -> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    mount(
        &server,
        WireVersion::R4,
        "NORTHLAB",
        terminology::naming_systems(&[]),
    )
    .await;
    let systems = client(&server, WireVersion::R4)?
        .identifier_systems("NORTHLAB")
        .await?;
    assert_eq!(Vec::<String>::new(), systems);
    Ok(())
}

#[tokio::test]
async fn two_registrations_name_both_systems() -> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    let registered = terminology::naming_systems(&[
        ("NORTHLAB", "http://example.org/sid/northlab"),
        ("NORTHLAB", "http://example.org/sid/north-laboratory"),
    ]);
    mount(&server, WireVersion::R4, "NORTHLAB", registered).await;
    let systems = client(&server, WireVersion::R4)?
        .identifier_systems("NORTHLAB")
        .await?;
    assert_eq!(2, systems.len());
    Ok(())
}

#[tokio::test]
async fn a_refused_search_is_a_typed_error() -> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    let refusal = terminology::outcome(400, "not-supported", None, "the search is not supported");
    mount(&server, WireVersion::R4, "NORTHLAB", refusal).await;
    let error = client(&server, WireVersion::R4)?
        .identifier_systems("NORTHLAB")
        .await
        .expect_err("a 400 is a refusal");
    let Error::Refused { operation, .. } = &error else {
        panic!("a refusal, got {error:?}");
    };
    assert_eq!(&ferrobridge_term::NAMING_SYSTEM_SEARCH, operation);
    Ok(())
}

#[tokio::test]
async fn a_unique_id_holding_a_separator_is_searched_escaped()
-> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    let registered =
        terminology::naming_systems(&[("NORTH,LAB", "http://example.org/sid/northlab")]);
    mount(&server, WireVersion::R4, r"NORTH\,LAB", registered).await;
    let systems = client(&server, WireVersion::R4)?
        .identifier_systems("NORTH,LAB")
        .await?;
    assert_eq!(
        vec![String::from("http://example.org/sid/northlab")],
        systems
    );
    Ok(())
}

#[tokio::test]
async fn a_code_system_is_searched_as_one_and_named_by_its_uri()
-> Result<(), Box<dyn std::error::Error>> {
    for &version in RELEASES {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(format!("/{}/NamingSystem", release_path(version))))
            .and(query_param("kind", "codesystem"))
            .and(query_param("value", "I10"))
            .respond_with(terminology::code_system_names(&[(
                "I10",
                "http://hl7.org/fhir/sid/icd-10",
            )]))
            .mount(&server)
            .await;
        let systems = client(&server, version)?.code_systems("I10").await?;
        assert_eq!(
            vec![String::from("http://hl7.org/fhir/sid/icd-10")],
            systems
        );
    }
    Ok(())
}

#[tokio::test]
async fn an_identifier_system_is_no_code_system() -> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/r4/NamingSystem"))
        .respond_with(terminology::naming_systems(&[(
            "NORTHLAB",
            "http://example.org/sid/northlab",
        )]))
        .mount(&server)
        .await;
    let systems = client(&server, WireVersion::R4)?
        .code_systems("NORTHLAB")
        .await?;
    assert_eq!(Vec::<String>::new(), systems);
    Ok(())
}

#[tokio::test]
async fn the_names_of_a_code_system_are_asked_by_its_address()
-> Result<(), Box<dyn std::error::Error>> {
    const ICD_10: &str = "http://hl7.org/fhir/sid/icd-10";
    for &version in RELEASES {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(format!("/{}/NamingSystem", release_path(version))))
            .and(query_param("kind", "codesystem"))
            .and(query_param("value", ICD_10))
            .respond_with(terminology::code_system_names(&[
                ("I10", ICD_10),
                // A search by string matches by prefix, so the address of another system comes too.
                ("I10C", "http://hl7.org/fhir/sid/icd-10-cm"),
            ]))
            .mount(&server)
            .await;
        let names = client(&server, version)?.code_system_names(ICD_10).await?;
        assert_eq!(vec![String::from("I10")], names);
    }
    Ok(())
}
