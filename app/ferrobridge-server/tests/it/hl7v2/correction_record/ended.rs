// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the sentence of a dispute says, how one of several disputes ends whatever becomes of
//! the others, and which results do not differ at all (#3564, #3565).
//!
//! No specification says what a receiver does with a result in dispute: our own design.

use std::error::Error;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::response::Response;
use ferrobridge_server::hl7v2::correction::signed::{self, Unaligned};
use http::{Method, StatusCode, header};

use super::disputed::{disputed, open, settled};
use super::partly::{culture, of};
use super::pending::listing;
use super::{CHLORIDE, Laboratory, POTASSIUM, SODIUM, analyte};

/// Two final results that stand.
const STANDS: [(&str, &str, &str); 2] = [(POTASSIUM, "5.4", "F"), (SODIUM, "140", "F")];

/// Another value for each of them.
const OTHERS: [(&str, &str, &str); 2] = [(POTASSIUM, "4.5", "F"), (SODIUM, "130", "F")];

/// How a sentence about `test` ends, whoever is right.
fn sentence(test: &str) -> String {
    format!(
        "FerroBRIDGE: the laboratory sent something else about {test}, and it was not stored. What this report says of it may not hold. Ask the laboratory."
    )
}

#[tokio::test]
async fn the_sentence_holds_whichever_result_stands() -> Result<(), Box<dyn Error>> {
    // What stands with its minute, and what comes with its minute.
    for (name, stands, next) in [
        ("cancelled", ("", "X", 20), ("5.4", "F", 10)),
        ("an older correction", ("5.4", "F", 20), ("4.5", "C", 10)),
        ("taken back", ("5.4", "F", 10), ("", "X", 20)),
    ] {
        let Some((laboratory, _queue, _state)) = listing().await? else {
            return Ok(());
        };
        let (value, status, minute) = stands;
        let first = [(POTASSIUM, value, status), (SODIUM, "140", "F")];
        laboratory.takes(("ORU-1", minute), &first).await?;
        let (value, status, minute) = next;
        let second = [(POTASSIUM, value, status), (CHLORIDE, "101", "F")];
        laboratory.takes(("ORU-2", minute), &second).await?;
        assert_eq!(disputed(1), laboratory.shows().await?, "{name}");
        let text = laboratory.compositions().await?.concat();
        let expected = sentence(&format!("Synthetic {POTASSIUM}"));
        assert!(text.contains(&expected), "{name}: {text}");
    }
    Ok(())
}

#[tokio::test]
async fn a_text_that_is_no_organism_names_the_results_that_belong_to_it()
-> Result<(), Box<dyn Error>> {
    let Some((laboratory, _queue, _state)) = listing().await? else {
        return Ok(());
    };
    // Without a sub-ID (OBX-4) the other result of the order goes along.
    let group = |name: &str| format!("ST|882-1^Blood group^LN|ID|{name}||||||F");
    for message in [
        culture("ORU-1", 10, &group("Synthetic one"), "neither"),
        culture("ORU-2", 20, &group("Synthetic other"), "neither"),
    ] {
        let ack = laboratory.serving.send(message.as_bytes()).await?;
        assert!(ack.contains("MSA|AA|"), "{ack}");
    }
    let text = laboratory.compositions().await?.concat();
    let expected = sentence("Blood group and the results that belong to it");
    assert!(text.contains(&expected), "{text}");
    Ok(())
}

#[tokio::test]
async fn a_dispute_a_changed_report_does_not_show_ends_beside_another() -> Result<(), Box<dyn Error>>
{
    let Some((laboratory, queue, _state)) = listing().await? else {
        return Ok(());
    };
    laboratory.takes(("ORU-1", 10), &STANDS).await?;
    laboratory.written_by_hand("532").await?;
    let before = laboratory.report_versions().await?;
    assert!(!laboratory.refuses(&of("ORU-2", 20, &OTHERS, "")).await?);
    let entries = open(&queue).await?;
    assert_eq!(2, entries.len(), "{entries:?}");
    for entry in &entries {
        signed::close(&laboratory.facade, entry).await?;
    }
    assert_eq!(before, laboratory.report_versions().await?);
    assert_eq!(settled(), laboratory.shows().await?);
    Ok(())
}

#[tokio::test]
async fn a_sentence_that_stands_in_a_changed_report_keeps_its_own_dispute_alone()
-> Result<(), Box<dyn Error>> {
    let Some((laboratory, queue, _state)) = listing().await? else {
        return Ok(());
    };
    laboratory.takes(("ORU-1", 10), &STANDS).await?;
    let [potassium, sodium] = OTHERS;
    assert!(
        laboratory
            .refuses(&of("ORU-2", 20, &[potassium], ""))
            .await?
    );
    let shown = open(&queue).await?;
    laboratory.written_by_hand("532").await?;
    let next = of("ORU-3", 30, &[sodium], "");
    assert!(!laboratory.refuses(&next).await?);
    let entries = open(&queue).await?;
    assert_eq!(2, entries.len(), "{entries:?}");
    for entry in &entries {
        let closed = signed::close(&laboratory.facade, entry).await;
        if shown.contains(entry) {
            assert!(matches!(closed, Err(Unaligned::Changed)), "{closed:?}");
        } else {
            closed?;
        }
    }
    assert_eq!(disputed(1), laboratory.shows().await?);
    Ok(())
}

#[tokio::test]
async fn a_correction_ends_its_dispute_beside_another_in_a_changed_report()
-> Result<(), Box<dyn Error>> {
    let Some((laboratory, queue, _state)) = listing().await? else {
        return Ok(());
    };
    laboratory.takes(("ORU-1", 10), &STANDS).await?;
    laboratory.written_by_hand("532").await?;
    assert!(!laboratory.refuses(&of("ORU-2", 20, &OTHERS, "")).await?);
    assert_eq!(2, open(&queue).await?.len());
    laboratory
        .takes(("ORU-3", 30), &[(POTASSIUM, "4.5", "C")])
        .await?;
    assert_eq!(1, open(&queue).await?.len(), "the sodium alone is left");
    Ok(())
}

/// Passes `request` on to the server at `base` and returns its answer. A `PUT` is refused.
// NOTE: openEHR ITS-REST 1.1.0, EHR API, "Update composition": 422 is for content that does not
// fit its template.
async fn pass(
    client: reqwest::Client,
    base: String,
    request: Request,
) -> Result<Response, StatusCode> {
    let (mut parts, body) = request.into_parts();
    if parts.method == Method::PUT {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let body = axum::body::to_bytes(body, 4 * 1024 * 1024).await;
    let body = body.map_err(|_error| StatusCode::BAD_GATEWAY)?;
    parts.headers.remove(header::HOST);
    let failed = |_error: reqwest::Error| StatusCode::BAD_GATEWAY;
    let sent = client
        .request(parts.method, format!("{base}{}", parts.uri))
        .headers(parts.headers)
        .body(body);
    let answered = sent.send().await.map_err(failed)?;
    let (status, mut headers) = (answered.status(), answered.headers().clone());
    headers.remove(header::TRANSFER_ENCODING);
    let mut answer = Response::new(Body::from(answered.bytes().await.map_err(failed)?));
    *answer.status_mut() = status;
    *answer.headers_mut() = headers;
    Ok(answer)
}

/// Starts what passes every request on to the server at `base` but a new version of a
/// composition, which it refuses, and returns its address.
async fn refusing(base: String) -> Result<String, Box<dyn Error>> {
    let client = reqwest::Client::new();
    let passed = move |request: Request| pass(client.clone(), base.clone(), request);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = format!("http://{}", listener.local_addr()?);
    let app = Router::new().fallback(passed);
    tokio::spawn(async move { axum::serve(listener, app).await });
    Ok(address)
}

#[tokio::test]
async fn a_dispute_ends_beside_another_when_the_cdr_refuses_the_sentence()
-> Result<(), Box<dyn Error>> {
    let Some((laboratory, queue, _state)) = listing().await? else {
        return Ok(());
    };
    laboratory.takes(("ORU-1", 10), &STANDS).await?;
    let base = laboratory.cdr.base_url().trim_end_matches('/').to_owned();
    let origin = url::Url::parse(&base)?.origin().ascii_serialization();
    let path = base.strip_prefix(&origin).ok_or("the path of the CDR")?;
    let refusing = format!("{}{path}", refusing(origin.clone()).await?);
    let facade = Arc::new(laboratory.replica(&refusing).await?);
    let (serving, _source) =
        Laboratory::serve(Arc::clone(&facade), Some(Arc::clone(&queue))).await?;
    let ack = serving
        .send(of("ORU-2", 20, &OTHERS, "").as_bytes())
        .await?;
    assert!(ack.contains("MSA|AE|"), "{ack}");
    let entries = open(&queue).await?;
    assert_eq!(2, entries.len(), "{entries:?}");
    for entry in &entries {
        signed::close(&facade, entry).await?;
    }
    assert_eq!(settled(), laboratory.shows().await?);
    Ok(())
}

#[tokio::test]
async fn the_final_result_settles_what_was_in_dispute_of_the_preliminary_one()
-> Result<(), Box<dyn Error>> {
    let Some((laboratory, queue, _state)) = listing().await? else {
        return Ok(());
    };
    let stands = [(POTASSIUM, "5.4", "P"), (SODIUM, "140", "F")];
    laboratory.takes(("ORU-1", 10), &stands).await?;
    let faulty = [(POTASSIUM, "4.5", ""), (CHLORIDE, "101", "F")];
    laboratory.takes(("ORU-2", 20), &faulty).await?;
    assert_eq!(disputed(1), laboratory.shows().await?);
    laboratory
        .takes(("ORU-3", 30), &[(POTASSIUM, "5.4", "F")])
        .await?;
    assert_eq!(settled(), laboratory.shows().await?);
    assert_eq!(0, open(&queue).await?.len(), "its entry is closed");
    Ok(())
}

#[tokio::test]
async fn the_same_number_written_otherwise_is_no_other_value() -> Result<(), Box<dyn Error>> {
    let Some((laboratory, queue, _state)) = listing().await? else {
        return Ok(());
    };
    laboratory.takes(("ORU-1", 10), &STANDS).await?;
    let before = laboratory.report_versions().await?;
    let again = [(POTASSIUM, "5.40", "F"), (SODIUM, "140.0", "F")];
    laboratory.takes(("ORU-2", 20), &again).await?;
    assert_eq!(before, laboratory.report_versions().await?);
    assert_eq!(0, open(&queue).await?.len());

    // The same number in another unit is another value.
    let other = of("ORU-3", 30, &[(POTASSIUM, "5.4", "F")], "").replace("|mmol/L|", "|mg/dL|");
    assert!(laboratory.refuses(&other).await?);
    assert_eq!(disputed(1), laboratory.shows().await?);
    let (_, results) = laboratory.report().await?;
    assert!(results.contains(&analyte(POTASSIUM, 5.4, "Final")));
    Ok(())
}
