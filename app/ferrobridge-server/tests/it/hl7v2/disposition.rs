// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the terminology server says of a discharge disposition (PV1-36). Every
//! code is invented, as one of a site's own.

use std::error::Error;

use ferrobridge_hl7v2::decode::{self, Charset};
use ferrobridge_hl7v2::parse::Message;
use ferrobridge_server::hl7v2::disposition::{Disposition, of};
use serde_json::json;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer};

use super::terminology;

/// The code system a disposition is translated into.
const DISPOSITIONS: &str = "http://terminology.hl7.org/CodeSystem/discharge-disposition";

/// Returns a discharge with `disposition` in PV1-36.
fn discharge(disposition: &str) -> Result<Message, Box<dyn Error>> {
    let text = format!(
        "MSH|^~\\&|ADT|NORTHLAB|EHR|SOUTHCLINIC|20260925090000+0200||ADT^A03^ADT_A03|1|P|2.5.1\rPV1|1|I{}{disposition}",
        "|".repeat(34)
    );
    let decoded = decode::decode(text.as_bytes(), Charset::Ascii)?;
    Ok(ferrobridge_hl7v2::parse::lex::lex(&decoded.text, decoded.charset)?.message)
}

/// Makes `server` translate the site's `code` to the disposition `meant`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn translates(server: &MockServer, code: &str, meant: &str) {
    let answer = terminology::parameters_resource(&[
        json!({"name": "result", "valueBoolean": true}),
        json!({"name": "match", "part": [
            {"name": "equivalence", "valueCode": "equivalent"},
            {"name": "concept", "valueCoding": {"system": DISPOSITIONS, "code": meant}},
        ]}),
    ]);
    Mock::given(method("POST"))
        .and(path("/r4/ConceptMap/$translate"))
        .and(body_string_contains(code))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(answer))
        .with_priority(1)
        .mount(server)
        .await;
}

#[tokio::test]
async fn the_terminology_server_says_which_disposition_is_a_death() -> Result<(), Box<dyn Error>> {
    let (server, client) = super::terminology_stub().await;
    translates(&server, "SITE-DIED", "exp").await;
    translates(&server, "SITE-HOME", "home").await;
    translates(&server, "SITE-OTHER", "oth").await;
    Mock::given(method("POST"))
        .and(path("/r4/ConceptMap/$translate"))
        .and(body_string_contains("SITE-DOWN"))
        .respond_with(wiremock::ResponseTemplate::new(503))
        .with_priority(1)
        .mount(&server)
        .await;
    for (code, expected) in [
        ("SITE-DIED", Disposition::Died),
        ("SITE-HOME", Disposition::Left),
        // "Other" does not say that the patient lives.
        ("SITE-OTHER", Disposition::Unknown),
        ("SITE-UNKNOWN", Disposition::Unknown),
        // The server does not answer.
        ("SITE-DOWN", Disposition::Unknown),
        // A code of another code system is not one of the table.
        ("SITE-HOME^^OTHER", Disposition::Unknown),
        ("", Disposition::Unknown),
    ] {
        let message = discharge(code)?;
        assert_eq!(expected, of(&message, Some(&client)).await, "{code}");
    }
    let message = discharge("SITE-HOME")?;
    assert_eq!(Disposition::Unknown, of(&message, None).await);
    Ok(())
}
