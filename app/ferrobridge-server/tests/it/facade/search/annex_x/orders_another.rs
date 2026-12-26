// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A care plan another application wrote, sent back as the server gives it:
//! alone in its composition and beside an allergy, with a step that completed
//! it and with none.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use http::StatusCode;
use serde_json::Value;
use serde_json::json;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::matchers;

use super::super::super::CONTAINER;
use super::super::super::EHR_ID;
use super::super::super::Harness;
use super::super::super::VERSION_ONE;
use super::super::super::call;
use super::super::super::stub::mount_version_read;
use super::super::entry_update::EchoUpdate;
use super::super::entry_update::mount_version_two_read;
use super::super::entry_update::updated;
use super::super::get;
use super::annex_x;
use super::composition_of;
use super::group_named;
use super::orders::answered;
use super::orders::found;
use super::orders::step;
use super::orders::told;
use super::orders::update;
use super::orders::update_in_bundle;

/// The plan of another application in a stub CDR that takes an update.
struct Held {
    /// The harness over the CDR.
    harness: Harness,
    /// The terminology server, which answers as long as it is held.
    _terminology: MockServer,
    /// The composition with the plan.
    composition: Value,
    /// The plan as the server gives it.
    plan: Value,
    /// Its id.
    id: String,
}

impl Held {
    /// Stores the plan, with an allergy after it when `beside`, and has the
    /// record answer `steps` for it.
    async fn new(beside: bool, steps: &[Value]) -> Result<Self, Box<dyn Error>> {
        let allergy = composition_of(&annex_x().await?, &group_named("EHDSAllergyIntolerance")?);
        let mut composition = Value::Null;
        let (harness, terminology) = told(
            |stood| {
                stood["composer"] =
                    json!({ "_type": "PARTY_IDENTIFIED", "name": "Invented Author" });
                stood["feeder_audit"] = json!({
                    "_type": "FEEDER_AUDIT",
                    "originating_system_audit": {
                        "_type": "FEEDER_AUDIT_DETAILS",
                        "system_id": "another.example.org"
                    }
                });
                if let Some(content) = stood["content"].as_array_mut().filter(|_| beside) {
                    content.extend(allergy["content"].as_array().into_iter().flatten().cloned());
                }
                composition = stood.clone();
            },
            found(steps),
        )
        .await?;
        mount_version_read(&harness.cdr, VERSION_ONE, &composition).await;
        Mock::given(matchers::method("PUT"))
            .and(matchers::path(format!(
                "/ehr/{EHR_ID}/composition/{CONTAINER}"
            )))
            .respond_with(EchoUpdate)
            .mount(&harness.cdr)
            .await;
        let [_, plan] = answered(&harness).await?;
        let id = plan["id"].as_str().ok_or("an id")?.to_owned();
        Ok(Self {
            harness,
            _terminology: terminology,
            composition,
            plan,
            id,
        })
    }

    /// Sends the plan back unchanged, and holds the new version to the one that
    /// stood in all but the `uid` its order gets, and the plan to what it said.
    async fn stays_as_it_was(&self) -> Result<(), Box<dyn Error>> {
        let (status, body) = call(self.harness.app(), update(&self.id, &self.plan)?).await?;
        assert_eq!(StatusCode::OK, status, "{body}");
        let mut sent = updated(&self.harness).await?;
        mount_version_two_read(&self.harness, &sent).await;
        let (status, mut read) = get(&self.harness, &format!("CarePlan/{}", self.id)).await?;
        assert_eq!(StatusCode::OK, status, "{read}");
        let mut plan = self.plan.clone();
        // The version and its time are the composition's.
        plan["meta"] = Value::Null;
        read["meta"] = Value::Null;
        assert_eq!(plan, read, "the plan says what it said");

        let uid = sent["content"][0]
            .as_object_mut()
            .and_then(|order| order.remove("uid"))
            .ok_or("the order has a uid")?;
        assert_eq!("HIER_OBJECT_ID", uid["_type"], "{uid}");
        for member in ["composer", "content"] {
            assert_eq!(self.composition[member], sent[member], "{member} stands");
        }
        Ok(())
    }

    /// Sends the plan back as `status`, alone and in a transaction, and holds
    /// both answers to a refusal that names the status and stores nothing.
    async fn refuses(&self, status: &str) -> Result<(), Box<dyn Error>> {
        let mut plan = self.plan.clone();
        plan["status"] = json!(status);
        for request in [update(&self.id, &plan)?, update_in_bundle(&self.id, &plan)?] {
            let (answer, body) = call(self.harness.app(), request).await?;
            assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, answer, "{body}");
            assert!(body.to_string().contains("CarePlan.status"), "{body}");
        }
        let requests = self
            .harness
            .cdr
            .received_requests()
            .await
            .ok_or("recorded")?;
        assert!(
            !requests.iter().any(|request| {
                request.method.as_str() == "PUT" || request.url.path().ends_with("/contribution")
            }),
            "nothing is stored"
        );
        Ok(())
    }
}

#[tokio::test]
async fn a_completed_plan_of_another_application_sent_back_unchanged_stays_completed()
-> Result<(), Box<dyn Error>> {
    for beside in [false, true] {
        let held = Held::new(beside, &[step("532", "2026-12-01T21:00:00Z")]).await?;
        assert_eq!("completed", held.plan["status"], "{}", held.plan);
        held.stays_as_it_was().await?;
    }
    Ok(())
}

// Its composition stays the one of the other application, which may end a plan without a step.
#[tokio::test]
async fn a_plan_of_another_application_beside_other_content_stays_unknown()
-> Result<(), Box<dyn Error>> {
    let held = Held::new(true, &[]).await?;
    assert_eq!("unknown", held.plan["status"], "{}", held.plan);
    held.refuses("active").await?;
    held.stays_as_it_was().await
}

// The whole composition is replaced by one written here, whose plan reads as `active`.
#[tokio::test]
async fn a_plan_of_another_application_alone_asks_for_its_status() -> Result<(), Box<dyn Error>> {
    let held = Held::new(false, &[]).await?;
    assert_eq!("unknown", held.plan["status"], "{}", held.plan);
    held.refuses("unknown").await
}
