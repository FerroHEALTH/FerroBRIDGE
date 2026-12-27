// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A search for persons on behalf of a caller, one of whom the CDR does not let that
//! caller see (#3529).
//!
//! The others are given, and one warning says that this is not all there is, so that
//! nobody registers the shielded person a second time. It does not say who it is. No
//! specification governs the words: our own design, under the R4 issue type `suppressed`
//! (<https://hl7.org/fhir/R4/valueset-issue-type.html>).

use std::error::Error;

use ferrobridge_server::cdr::CdrClient;
use http::StatusCode;

use super::super::authority;
use super::super::bearing;
use super::super::get;
use super::super::mint;
use super::super::secured;
use super::Grant;
use super::World;
use crate::facade::Harness;
use crate::facade::call;
use crate::facade::search::party::OTHER;
use crate::facade::search::party::UID;
use crate::facade::search::party::facade_through;
use crate::facade::search::party::mount_party;
use crate::facade::search::party::mount_rows;
use crate::facade::search::party::mount_withheld;
use crate::facade::search::party::person;
use crate::facade::search::party::searching;

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_shielded_person_hides_no_other_and_is_not_named() -> Result<(), Box<dyn Error>> {
    let world = World::start(Grant::Standard, "").await?;
    let issued = mint(&world.key, &world.issued_claims(300));
    world
        .mount_token_endpoint(Grant::Standard, &issued, 300)
        .await;
    let cdr = &world.harness.cdr;
    let client = CdrClient::new(&world.cdr_config.clone().with_demographic(true))?;
    let search = searching(&["Patient"]);
    let harness = Harness {
        facade: facade_through(cdr, client, Some(search)).await?,
        cdr: wiremock::MockServer::start().await,
        store: std::sync::Arc::default(),
    };
    mount_rows(cdr, &[UID, OTHER]).await;
    mount_party(cdr, "person", &person(UID), UID).await;
    mount_withheld(cdr, OTHER).await;
    let mut claims = world.person_claims();
    claims["scope"] = serde_json::json!("user/Patient.rs");
    let token = mint(&world.key, &claims);
    let authority = authority(world.trusted.clone()).await;
    for (query, given) in [
        (String::from("identifier=SYN-0001"), vec![UID]),
        (format!("_id={OTHER}"), Vec::new()),
    ] {
        let request = bearing(get(&format!("/fhir/Patient?{query}")), &token);
        let (status, body) = call(secured(&harness, &authority), request).await?;
        assert_eq!(StatusCode::OK, status, "{query}: {body}");
        let entries = body["entry"].as_array().ok_or("entries")?;
        let of = |mode: &str| -> Vec<&serde_json::Value> {
            let of_mode = entries
                .iter()
                .filter(|entry| entry["search"]["mode"] == mode);
            of_mode.map(|entry| &entry["resource"]).collect()
        };
        let found: Vec<_> = of("match").iter().map(|one| one["id"].clone()).collect();
        assert_eq!(given, found, "{query}: {body}");
        let told = of("outcome");
        let outcome = told.first().ok_or("an outcome")?;
        let warnings = outcome["issue"].as_array().ok_or("issues")?;
        assert_eq!(1, warnings.len(), "{query}: {outcome}");
        assert_eq!("warning", warnings[0]["severity"], "{outcome}");
        assert_eq!("suppressed", warnings[0]["code"], "{outcome}");
        let said = outcome.to_string();
        assert!(said.contains("this is not all there is"), "{said}");
        assert!(!said.contains(OTHER), "nobody is named: {said}");
    }
    Ok(())
}
