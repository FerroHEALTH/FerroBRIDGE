// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! `CodeSystem/$lookup`
//! (<https://hl7.org/fhir/R4/codesystem-operation-lookup.html>).

use crate::support::{RELEASES, client, parameter, release_path, request_body, request_header};
use ferrobridge_term::concept::PropertyValue;
use ferrobridge_term::config::WireVersion;
use ferrobridge_term::error::Error;
use ferrobridge_term::outcome::LookupOutcome;
use ferrobridge_term::outcome::UNTEXTED_WARNING;
use ferrobridge_testkit::fixtures;
use ferrobridge_testkit::stubs::terminology;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The route the operation is invoked on, under the release prefix.
fn route(version: WireVersion) -> String {
    format!("/{}/CodeSystem/$lookup", release_path(version))
}

/// Mounts `response` as the one answer of the `$lookup` route.
async fn mount(server: &MockServer, version: WireVersion, response: ResponseTemplate) {
    Mock::given(method("POST"))
        .and(path(route(version)))
        .respond_with(response)
        .mount(server)
        .await;
}

#[tokio::test]
async fn a_found_code_answers_its_display_in_both_releases()
-> Result<(), Box<dyn std::error::Error>> {
    for &version in RELEASES {
        let server = MockServer::start().await;
        mount(
            &server,
            version,
            terminology::lookup_detailed(
                "FerroBridgeSyntheticSource",
                fixtures::TERM_MEMBER_DISPLAY,
                Some("1.0.0"),
                &[("nl", "Alfa bevinding")],
                &[("inactive", "valueBoolean", serde_json::Value::Bool(false))],
            ),
        )
        .await;

        let outcome = client(&server, version)?
            .lookup(
                fixtures::TERM_SOURCE_SYSTEM,
                fixtures::TERM_MEMBER_CODE,
                Some("1.0.0"),
            )
            .await?;
        let LookupOutcome::Found {
            name,
            version: code_system_version,
            display,
            designations,
            properties,
            ..
        } = outcome
        else {
            return Err(format!(
                "expected a found code in {}, got {outcome:?}",
                version.as_str()
            )
            .into());
        };
        assert_eq!("FerroBridgeSyntheticSource", name);
        assert_eq!(Some("1.0.0".to_owned()), code_system_version);
        assert_eq!(fixtures::TERM_MEMBER_DISPLAY, display);
        assert_eq!(1, designations.len(), "the designation was dropped");
        assert_eq!(
            Some("nl"),
            designations
                .first()
                .and_then(|designation| designation.language.as_deref())
        );
        let property = properties.first().ok_or("the property was dropped")?;
        assert_eq!("inactive", property.code);
        assert_eq!(
            Some("valueBoolean"),
            property.value.as_ref().map(|value| value.member.as_str()),
            "the choice member the value arrived in was lost"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_found_code_carries_every_warning_the_server_sent()
-> Result<(), Box<dyn std::error::Error>> {
    let warnings = [
        "The display is in English: no translation in zxx is published",
        "A second synthetic warning",
    ];
    for &version in RELEASES {
        let server = MockServer::start().await;
        mount(
            &server,
            version,
            terminology::lookup_warned(
                "FerroBridgeSyntheticSource",
                fixtures::TERM_MEMBER_DISPLAY,
                &warnings,
            ),
        )
        .await;

        let outcome = client(&server, version)?
            .lookup(
                fixtures::TERM_SOURCE_SYSTEM,
                fixtures::TERM_MEMBER_CODE,
                None,
            )
            .await?;
        let LookupOutcome::Found {
            warnings: carried, ..
        } = outcome
        else {
            return Err(format!(
                "expected a found code in {}, got {outcome:?}",
                version.as_str()
            )
            .into());
        };
        assert_eq!(
            warnings.map(String::from).to_vec(),
            carried,
            "the warnings were dropped or reordered in {}",
            version.as_str()
        );
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_warning_with_no_text_is_carried_as_an_untexted_warning()
-> Result<(), Box<dyn std::error::Error>> {
    let mut parameters = terminology::lookup_body(
        "FerroBridgeSyntheticSource",
        fixtures::TERM_MEMBER_DISPLAY,
        None,
        &[],
        &[],
    );
    parameters.push(serde_json::json!({"name": "warning", "valueString": "A synthetic warning"}));
    parameters.push(serde_json::json!({
        "name": "warning",
        "_valueString": {"extension": [{
            "url": "http://example.org/fhir/StructureDefinition/synthetic-note",
            "valueCode": "untexted"
        }]}
    }));
    let body = terminology::parameters_resource(&parameters).to_string();
    for &version in RELEASES {
        let server = MockServer::start().await;
        mount(
            &server,
            version,
            ResponseTemplate::new(200)
                .insert_header("Content-Type", "application/fhir+json")
                .set_body_string(body.clone()),
        )
        .await;

        let outcome = client(&server, version)?
            .lookup(
                fixtures::TERM_SOURCE_SYSTEM,
                fixtures::TERM_MEMBER_CODE,
                None,
            )
            .await?;
        let LookupOutcome::Found { warnings, .. } = outcome else {
            return Err(format!(
                "expected a found code in {}, got {outcome:?}",
                version.as_str()
            )
            .into());
        };
        assert_eq!(
            vec![
                String::from("A synthetic warning"),
                String::from(UNTEXTED_WARNING)
            ],
            warnings,
            "the warning with no text was dropped in {}",
            version.as_str()
        );
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_request_carries_the_declared_parameter_names() -> Result<(), Box<dyn std::error::Error>>
{
    for &version in RELEASES {
        let server = MockServer::start().await;
        mount(
            &server,
            version,
            terminology::lookup("FerroBridgeSyntheticSource", "Alpha finding", None),
        )
        .await;
        client(&server, version)?
            .lookup(
                fixtures::TERM_SOURCE_SYSTEM,
                fixtures::TERM_MEMBER_CODE,
                Some("1.0.0"),
            )
            .await?;

        let body = request_body(&server, 0).await?;
        assert_eq!(
            Some(serde_json::Value::from("Parameters")),
            body.get("resourceType").cloned()
        );
        assert_eq!(
            Some((
                "valueUri".to_owned(),
                serde_json::Value::from(fixtures::TERM_SOURCE_SYSTEM)
            )),
            parameter(&body, "system")
        );
        assert_eq!(
            Some((
                "valueCode".to_owned(),
                serde_json::Value::from(fixtures::TERM_MEMBER_CODE)
            )),
            parameter(&body, "code")
        );
        assert_eq!(
            Some(("valueString".to_owned(), serde_json::Value::from("1.0.0"))),
            parameter(&body, "version")
        );
        assert_eq!(
            vec!["application/fhir+json".to_owned()],
            request_header(&server, 0, "accept").await?
        );
        assert_eq!(
            vec!["application/fhir+json".to_owned()],
            request_header(&server, 0, "content-type").await?
        );
    }
    Ok(())
}

#[tokio::test]
async fn an_unknown_code_is_a_not_found_outcome_carrying_its_tx_issue()
-> Result<(), Box<dyn std::error::Error>> {
    for &version in RELEASES {
        let server = MockServer::start().await;
        mount(
            &server,
            version,
            terminology::outcome(
                400,
                "code-invalid",
                Some("invalid-code"),
                "the code is not in the code system",
            ),
        )
        .await;

        let outcome = client(&server, version)?
            .lookup(
                fixtures::TERM_SOURCE_SYSTEM,
                fixtures::TERM_UNKNOWN_CODE,
                None,
            )
            .await?;
        let LookupOutcome::NotFound { outcome } = outcome else {
            return Err(format!("expected a not-found outcome, got {outcome:?}").into());
        };
        assert_eq!(http::StatusCode::BAD_REQUEST, outcome.status());
        assert!(
            outcome.has_tx_issue("invalid-code"),
            "the tx-issue-type coding was dropped"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_bare_404_with_no_outcome_is_a_not_found_outcome()
-> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    mount(
        &server,
        WireVersion::R4,
        ResponseTemplate::new(404).set_body_string("not found"),
    )
    .await;

    let outcome = client(&server, WireVersion::R4)?
        .lookup(
            fixtures::TERM_SOURCE_SYSTEM,
            fixtures::TERM_UNKNOWN_CODE,
            None,
        )
        .await?;
    let LookupOutcome::NotFound { outcome } = outcome else {
        return Err(format!("expected a not-found outcome, got {outcome:?}").into());
    };
    assert_eq!("not found", outcome.body());
    Ok(())
}

#[tokio::test]
async fn another_refusal_is_a_typed_error_that_keeps_the_body()
-> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    mount(
        &server,
        WireVersion::R4,
        terminology::outcome(
            422,
            "business-rule",
            Some("vs-invalid"),
            "the code system cannot be evaluated",
        ),
    )
    .await;

    let error = client(&server, WireVersion::R4)?
        .lookup(
            fixtures::TERM_SOURCE_SYSTEM,
            fixtures::TERM_MEMBER_CODE,
            None,
        )
        .await
        .expect_err("a 422 is a refusal, not an outcome");
    let Error::Refused {
        operation,
        upstream,
        ..
    } = &error
    else {
        return Err(format!("expected a refusal, got {error:?}").into());
    };
    assert_eq!(ferrobridge_term::LOOKUP, *operation);
    assert_eq!(http::StatusCode::UNPROCESSABLE_ENTITY, upstream.status());
    assert!(upstream.has_tx_issue("vs-invalid"));
    assert!(!error.is_retryable());
    Ok(())
}

#[tokio::test]
async fn an_answer_that_is_not_parameters_is_a_decode_error()
-> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    mount(
        &server,
        WireVersion::R4,
        ResponseTemplate::new(200).set_body_string("{\"resourceType\":\"Bundle\"}"),
    )
    .await;

    let error = client(&server, WireVersion::R4)?
        .lookup(
            fixtures::TERM_SOURCE_SYSTEM,
            fixtures::TERM_MEMBER_CODE,
            None,
        )
        .await
        .expect_err("a Bundle is not the operation's answer");
    assert_eq!("body", error.kind());
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn each_named_property_is_one_input_and_its_values_come_back()
-> Result<(), Box<dyn std::error::Error>> {
    for &version in RELEASES {
        let server = MockServer::start().await;
        mount(
            &server,
            version,
            terminology::lookup_detailed(
                "FerroBridgeSyntheticSource",
                fixtures::TERM_MEMBER_DISPLAY,
                None,
                &[],
                &[
                    ("parent", "valueCode", serde_json::Value::from("root")),
                    ("child", "valueCode", serde_json::Value::from("alpha-1")),
                    ("child", "valueCode", serde_json::Value::from("alpha-2")),
                ],
            ),
        )
        .await;

        let outcome = client(&server, version)?
            .lookup_properties(
                fixtures::TERM_SOURCE_SYSTEM,
                fixtures::TERM_MEMBER_CODE,
                None,
                &["parent", "child"],
            )
            .await?;

        let body = request_body(&server, 0).await?;
        let sent: Vec<&serde_json::Value> = body
            .get("parameter")
            .and_then(serde_json::Value::as_array)
            .ok_or("the request carries no parameter")?
            .iter()
            .filter(|parameter| {
                parameter.get("name").and_then(serde_json::Value::as_str) == Some("property")
            })
            .collect();
        assert_eq!(
            vec![
                &serde_json::json!({"name": "property", "valueCode": "parent"}),
                &serde_json::json!({"name": "property", "valueCode": "child"}),
            ],
            sent
        );
        let LookupOutcome::Found { properties, .. } = outcome else {
            return Err(format!("expected a found code, got {outcome:?}").into());
        };
        let answered: Vec<(&str, Option<&str>)> = properties
            .iter()
            .map(|property| {
                (
                    property.code.as_str(),
                    property.value.as_ref().and_then(PropertyValue::as_str),
                )
            })
            .collect();
        assert_eq!(
            vec![
                ("parent", Some("root")),
                ("child", Some("alpha-1")),
                ("child", Some("alpha-2")),
            ],
            answered
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_lookup_that_names_no_property_sends_none() -> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    mount(
        &server,
        WireVersion::R4,
        terminology::lookup("FerroBridgeSyntheticSource", "Alpha finding", None),
    )
    .await;
    client(&server, WireVersion::R4)?
        .lookup(
            fixtures::TERM_SOURCE_SYSTEM,
            fixtures::TERM_MEMBER_CODE,
            None,
        )
        .await?;
    let body = request_body(&server, 0).await?;
    assert_eq!(None, parameter(&body, "property"));
    Ok(())
}

#[tokio::test]
async fn a_refused_property_is_a_typed_error() -> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    mount(
        &server,
        WireVersion::R4,
        terminology::outcome(400, "not-supported", None, "the property is not supported"),
    )
    .await;
    let error = client(&server, WireVersion::R4)?
        .lookup_properties(
            fixtures::TERM_SOURCE_SYSTEM,
            fixtures::TERM_MEMBER_CODE,
            None,
            &["parent"],
        )
        .await
        .expect_err("a 400 is a refusal");
    assert_eq!("refused", error.kind());
    assert_eq!(Some(http::StatusCode::BAD_REQUEST), error.upstream_status());
    Ok(())
}
