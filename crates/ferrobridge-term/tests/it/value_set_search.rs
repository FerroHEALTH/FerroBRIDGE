// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The `ValueSet` search and its paging
//! (<https://hl7.org/fhir/R4/valueset.html#search>,
//! <https://hl7.org/fhir/R4/http.html#paging>).

use crate::support::{RELEASES, client, release_path};
use ferrobridge_term::config::WireVersion;
use ferrobridge_term::error::Error;
use ferrobridge_term::outcome::ValueSetPage;
use ferrobridge_term::request::ValueSetSearch;
use ferrobridge_testkit::stubs::terminology;
use wiremock::matchers::{method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The elements every search asks for.
const ELEMENTS: &str = "url,version,name,title,status";

/// The canonical URL of the first synthetic value set.
const ALPHA: &str = "http://example.org/fhir/ValueSet/alpha";

/// Returns the path the search is made at in `version`.
fn route(version: WireVersion) -> String {
    format!("/{}/ValueSet", release_path(version))
}

/// Mounts `response` as the answer of every `ValueSet` search in `version`.
async fn mount(server: &MockServer, version: WireVersion, response: ResponseTemplate) {
    Mock::given(method("GET"))
        .and(path(route(version)))
        .respond_with(response)
        .mount(server)
        .await;
}

/// Returns one page of a `ValueSet` search: one active value set per
/// `(url, title)` pair, with the `total` and the `next` link when given.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn value_sets(found: &[(&str, &str)], total: Option<u32>, next: Option<&str>) -> ResponseTemplate {
    let entries: Vec<serde_json::Value> = found
        .iter()
        .enumerate()
        .map(|(index, (url, title))| {
            serde_json::json!({
                "fullUrl": format!("urn:uuid:00000000-0000-4000-8000-{index:012}"),
                "resource": {
                    "resourceType": "ValueSet",
                    "url": url,
                    "version": "1.0.0",
                    "name": format!("Synthetic{index}"),
                    "title": title,
                    "status": "active"
                },
                "search": {"mode": "match"}
            })
        })
        .collect();
    let mut bundle = serde_json::Map::new();
    bundle.insert("resourceType".into(), "Bundle".into());
    bundle.insert("type".into(), "searchset".into());
    if let Some(total) = total {
        bundle.insert("total".into(), total.into());
    }
    if let Some(next) = next {
        bundle.insert(
            "link".into(),
            serde_json::json!([{"relation": "next", "url": next}]),
        );
    }
    if !entries.is_empty() {
        bundle.insert("entry".into(), entries.into());
    }
    ResponseTemplate::new(200).set_body_json(serde_json::Value::Object(bundle))
}

/// Returns the canonical URLs `page` lists.
fn urls(page: &ValueSetPage) -> Vec<Option<&str>> {
    page.value_sets
        .iter()
        .map(|found| found.url.as_deref())
        .collect()
}

#[tokio::test]
async fn a_search_sends_what_it_sets_and_answers_the_matches()
-> Result<(), Box<dyn std::error::Error>> {
    for &version in RELEASES {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(route(version)))
            .and(query_param("title", "Alpha & more"))
            .and(query_param("url", ALPHA))
            .and(query_param("_count", "20"))
            .and(query_param("_elements", ELEMENTS))
            .respond_with(value_sets(&[(ALPHA, "Alpha & more")], Some(1), None))
            .expect(1)
            .mount(&server)
            .await;
        let search = ValueSetSearch::default()
            .with_title("Alpha & more")
            .with_url(ALPHA)
            .with_count(20);
        let page = client(&server, version)?.value_sets(&search).await?;
        assert_eq!(Some(1), page.total);
        assert_eq!(None, page.next);
        assert_eq!(0, page.notices.len());
        let [found] = page.value_sets.as_slice() else {
            return Err(format!("expected one match, got {page:?}").into());
        };
        assert_eq!(Some(ALPHA), found.url.as_deref());
        assert_eq!(Some("1.0.0"), found.version.as_deref());
        assert_eq!(Some("Synthetic0"), found.name.as_deref());
        assert_eq!(Some("Alpha & more"), found.title.as_deref());
        assert_eq!("active", found.status);
    }
    Ok(())
}

#[tokio::test]
async fn a_search_that_sets_nothing_sends_no_criterion() -> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(route(WireVersion::R4)))
        .and(query_param_is_missing("title"))
        .and(query_param_is_missing("url"))
        .and(query_param_is_missing("_count"))
        .and(query_param("_elements", ELEMENTS))
        .respond_with(value_sets(&[], Some(0), None))
        .expect(1)
        .mount(&server)
        .await;
    let page = client(&server, WireVersion::R4)?
        .value_sets(&ValueSetSearch::default())
        .await?;
    assert_eq!(Vec::<Option<&str>>::new(), urls(&page));
    assert_eq!(Some(0), page.total);
    Ok(())
}

#[tokio::test]
async fn an_unstated_total_stays_unstated() -> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    mount(
        &server,
        WireVersion::R4,
        value_sets(&[(ALPHA, "Alpha")], None, None),
    )
    .await;
    let page = client(&server, WireVersion::R4)?
        .value_sets(&ValueSetSearch::default())
        .await?;
    assert_eq!(None, page.total);
    Ok(())
}

#[tokio::test]
async fn the_next_link_reaches_the_next_page() -> Result<(), Box<dyn std::error::Error>> {
    for relative in [false, true] {
        let server = MockServer::start().await;
        let next = if relative {
            "ValueSet?_page=2".to_owned()
        } else {
            format!("{}{}?_page=2", server.uri(), route(WireVersion::R4))
        };
        Mock::given(method("GET"))
            .and(path(route(WireVersion::R4)))
            .and(query_param("_page", "2"))
            .respond_with(value_sets(
                &[("http://example.org/fhir/ValueSet/beta", "Beta")],
                Some(2),
                None,
            ))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(route(WireVersion::R4)))
            .and(query_param_is_missing("_page"))
            .respond_with(value_sets(&[(ALPHA, "Alpha")], Some(2), Some(&next)))
            .expect(1)
            .mount(&server)
            .await;
        let client = client(&server, WireVersion::R4)?;
        let first = client
            .value_sets(&ValueSetSearch::default().with_count(1))
            .await?;
        assert_eq!(vec![Some(ALPHA)], urls(&first));
        let link = first.next.ok_or("the first page names no next page")?;
        let second = client.value_sets_at(&link).await?;
        assert_eq!(
            vec![Some("http://example.org/fhir/ValueSet/beta")],
            urls(&second)
        );
        assert_eq!(None, second.next, "the last page names a further one");
    }
    Ok(())
}

#[tokio::test]
async fn a_next_link_off_the_base_is_never_followed() -> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    let elsewhere = MockServer::start().await;
    let client = client(&server, WireVersion::R4)?;
    for link in [
        format!("{}/r4/ValueSet?_page=2", elsewhere.uri()),
        format!("{}/admin", server.uri()),
    ] {
        let error = client
            .value_sets_at(&link.parse()?)
            .await
            .expect_err("a link off the base is refused");
        assert!(matches!(error, Error::ForeignLink { .. }), "{error:?}");
        assert_eq!("foreign-link", error.kind());
    }
    for server in [&server, &elsewhere] {
        let sent = server.received_requests().await.ok_or("not recording")?;
        assert!(sent.is_empty(), "a refused link was requested");
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn an_outcome_beside_the_matches_is_a_notice() -> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    let bundle = serde_json::json!({
        "resourceType": "Bundle",
        "type": "searchset",
        "total": 0,
        "entry": [{
            "resource": {
                "resourceType": "OperationOutcome",
                "issue": [{"severity": "warning", "code": "not-supported"}]
            },
            "search": {"mode": "outcome"}
        }]
    });
    mount(
        &server,
        WireVersion::R4,
        ResponseTemplate::new(200).set_body_string(bundle.to_string()),
    )
    .await;
    let page = client(&server, WireVersion::R4)?
        .value_sets(&ValueSetSearch::default())
        .await?;
    assert_eq!(0, page.value_sets.len());
    let codes: Vec<&str> = page
        .notices
        .iter()
        .flat_map(|notice| &notice.issues)
        .map(|issue| issue.code.as_str())
        .collect();
    assert_eq!(vec!["not-supported"], codes);
    Ok(())
}

#[tokio::test]
async fn an_answer_that_is_not_a_searchset_is_a_decode_error()
-> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    mount(
        &server,
        WireVersion::R4,
        ResponseTemplate::new(200)
            .set_body_string(r#"{"resourceType": "Bundle", "type": "collection"}"#),
    )
    .await;
    let error = client(&server, WireVersion::R4)?
        .value_sets(&ValueSetSearch::default())
        .await
        .expect_err("a collection is not a search answer");
    assert_eq!("body", error.kind());
    Ok(())
}

#[tokio::test]
async fn a_refused_search_is_a_typed_error() -> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    mount(
        &server,
        WireVersion::R4,
        terminology::outcome(400, "not-supported", None, "`title` is not supported"),
    )
    .await;
    let error = client(&server, WireVersion::R4)?
        .value_sets(&ValueSetSearch::default().with_title("Alpha"))
        .await
        .expect_err("a 400 is a refusal");
    let Error::Refused {
        operation,
        upstream,
        ..
    } = &error
    else {
        return Err(format!("expected a refusal, got {error:?}").into());
    };
    assert_eq!(ferrobridge_term::VALUE_SET_SEARCH, *operation);
    assert_eq!(http::StatusCode::BAD_REQUEST, upstream.status());
    Ok(())
}
