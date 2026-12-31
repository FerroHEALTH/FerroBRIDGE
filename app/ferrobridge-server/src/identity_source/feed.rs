// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The receiver of the identity source's PMIR feed (PMIR 1.6.0 ITI-93,
//! §2:3.93), the channel endpoint of the deployment's subscription.
//!
//! Under `[audit]` each message's receipt is recorded first. Each message
//! then forgets, on every replica, the source identifiers whose pseudonym it
//! may have changed (every pseudonym, for a merge or a delete), and only
//! then is acknowledged, so the identity source sends again a message whose
//! receipt was not recorded or whose change did not reach every cache. The
//! route admits only an access token whose `client_id` the deployment
//! lists. No specification governs the route's path: our own design.

use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::response::{IntoResponse as _, Response};
use axum::routing::post;
use ferrohealth_smart::guard::{AuthLayer, Requirement};
use http::header::CONTENT_TYPE;
use http::{HeaderMap, HeaderValue, StatusCode};
use ihe_atna::balp::AuditRecorder;
use ihe_iti::pixm::identifier::SourceIdentifier;
use ihe_iti::pmir::audit::received;
use ihe_iti::pmir::feed::{Event, Feed, PatientIdentity, ResponseId, refusal};
use secrecy::ExposeSecret as _;

use super::cache::PseudonymCache;
use crate::inbound::question::index_answered;
use crate::misfiled::{CheckError, Misfiled, Scope};
use crate::smart::{Routed, Smart};

/// The path the identity source sends each ITI-93 message to.
pub const PATH: &str = "/pmir/feed";

/// The media type of every answer (ITI TF-2 Appendix Z.6).
const FHIR_JSON: &str = "application/fhir+json";

/// The interaction the gate's audit line records.
const INTERACTION: &str = "pmir-feed";

/// Returns the receiver of `running`'s cache, guarded by the gate of
/// `smart`, admitting the access tokens of its feed clients.
///
/// `misfiled` forgets the numbers of a patient the identity source deleted, and looks at the
/// records of an updated one: an undone merge arrives as an update.
pub fn routes(running: &super::Running, smart: &Smart, misfiled: Option<Arc<Misfiled>>) -> Router {
    let settings = &running.settings;
    // NOTE: PMIR 1.6.0 §2:3.93.5 leaves the feed's authentication to the two parties;
    // the identity source sends its client-credentials token, so the route admits its client ids.
    let requirement = Requirement::Client {
        client_ids: settings.feed_clients.clone(),
        basic_users: Vec::new(),
    };
    let layer = AuthLayer::new(smart.gate().clone(), Routed::new(INTERACTION, requirement));
    let audit = settings.recorder.as_ref().and_then(|recorder| {
        url::Url::parse(&settings.feed_url)
            .ok()
            .map(|endpoint| Audit {
                recorder: Arc::clone(recorder),
                registry: settings.registry.clone(),
                endpoint,
            })
    });
    Router::new()
        .route(PATH, post(receive))
        .with_state(Receiver {
            cache: running.cache.clone(),
            source: settings.feed_url.clone(),
            audit,
            misfiled,
        })
        .route_layer(layer)
}

/// What the receiver holds.
#[derive(Debug, Clone)]
struct Receiver {
    /// The cache each message forgets from.
    cache: PseudonymCache,
    /// The endpoint the acknowledgements name.
    source: String,
    /// What records each message, under `[audit]`.
    audit: Option<Audit>,
    /// What keeps the patient numbers and looks at the records of an updated
    /// patient.
    misfiled: Option<Arc<Misfiled>>,
}

/// The audit record of each received message (PMIR 1.6.0 §2:3.93.5.1).
#[derive(Clone)]
struct Audit {
    /// The recorder.
    recorder: Arc<dyn AuditRecorder>,
    /// The Registry the messages come from.
    registry: url::Url,
    /// The channel endpoint they arrive at.
    endpoint: url::Url,
}

impl std::fmt::Debug for Audit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Audit").finish_non_exhaustive()
    }
}

impl Receiver {
    /// Records the receipt of `feed`, `None` for a message refused unread.
    ///
    /// # Errors
    /// Returns the recorder's error when the record cannot be kept.
    async fn audited(&self, feed: Option<&Feed>) -> Result<(), ihe_atna::balp::AuditError> {
        match &self.audit {
            Some(audit) => {
                audit
                    .recorder
                    .record(received(&audit.registry, &audit.endpoint, feed))
                    .await
            }
            None => Ok(()),
        }
    }

    /// Forgets the number of each patient `feed` says the identity source
    /// deleted.
    ///
    /// # Errors
    /// Returns the [`CheckError`] of a number that could not be asked about or
    /// forgotten.
    async fn forget_deleted(&self, feed: &Feed) -> Result<(), CheckError> {
        if let Some(misfiled) = &self.misfiled {
            misfiled.forget_deleted(&deleted(feed)).await?;
        }
        Ok(())
    }

    /// Looks at the records that hold something of a patient `feed` says was
    /// updated: an update that brings a merged patient back is its unmerge
    /// (PMIR 1.6.0 §2:3.93.4.1.3).
    ///
    /// # Errors
    /// Returns the [`CheckError`] of a check that was not finished.
    async fn look_at_updated(&self, feed: &Feed) -> Result<(), CheckError> {
        if let Some(misfiled) = &self.misfiled {
            misfiled.check(Scope::Under(&updated(feed))).await?;
        }
        Ok(())
    }
}

/// Returns the identifiers of every patient `feed` says was deleted.
fn deleted(feed: &Feed) -> Vec<SourceIdentifier> {
    numbers(feed, |event| match event {
        Event::Deleted(identity) => Some(identity),
        _ => None,
    })
}

/// Returns the identifiers of every patient `feed` says was updated.
fn updated(feed: &Feed) -> Vec<SourceIdentifier> {
    numbers(feed, |event| match event {
        Event::Updated(identity) => Some(identity),
        _ => None,
    })
}

/// Returns the identifiers of every patient `of` picks from `feed`.
fn numbers(
    feed: &Feed,
    of: impl for<'e> Fn(&'e Event) -> Option<&'e PatientIdentity>,
) -> Vec<SourceIdentifier> {
    feed.events()
        .iter()
        .filter_map(of)
        .flat_map(PatientIdentity::identifiers)
        // NOTE: an identifier with no system, or none the bridge asks by, legitimately names no
        // number it keeps.
        .filter_map(|identifier| {
            SourceIdentifier::new(identifier.system()?, identifier.value().clone()).ok()
        })
        .collect()
}

/// The answer to a message whose receipt could not be recorded: refused, so
/// the identity source sends it again (PMIR 1.6.0 §2:3.93.5.1).
fn unaudited(error: &ihe_atna::balp::AuditError) -> Response {
    tracing::warn!(error = %ferrohealth_server::run::chain(error), "a PMIR feed message is refused: its receipt could not be recorded");
    StatusCode::SERVICE_UNAVAILABLE.into_response()
}

/// Takes one ITI-93 message.
#[expect(
    clippy::disallowed_methods,
    reason = "an identifier minted here is random by design and keys no ordered index, a random version 4 UUID"
)]
async fn receive(State(receiver): State<Receiver>, headers: HeaderMap, body: Bytes) -> Response {
    let media = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok());
    let feed = match Feed::read(media, &body) {
        Ok(feed) => feed,
        Err(error) => {
            if let Err(unkept) = receiver.audited(None).await {
                return unaudited(&unkept);
            }
            return match refusal(&error) {
                Ok(outcome) => fhir(StatusCode::BAD_REQUEST, outcome),
                Err(_unwritable) => StatusCode::BAD_REQUEST.into_response(),
            };
        }
    };
    if let Err(unkept) = receiver.audited(Some(&feed)).await {
        return unaudited(&unkept);
    }
    let forgotten = match changed(&feed) {
        Changed::Identifiers(changed) => {
            receiver
                .cache
                .forget(
                    changed
                        .iter()
                        .map(|(system, value)| (system.as_str(), value.as_str())),
                )
                .await
        }
        Changed::Everything => receiver.cache.forget_all().await,
        Changed::Nothing => Ok(()),
    };
    if let Err(error) = forgotten {
        tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a PMIR feed message could not reach every replica; it is refused for the identity source to send again");
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    if let Err(error) = receiver.forget_deleted(&feed).await {
        tracing::warn!(error = %ferrohealth_server::run::chain(&error), "the number of a deleted patient could not be forgotten; the message is refused for the identity source to send again");
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    if let Err(error) = receiver.look_at_updated(&feed).await {
        tracing::warn!(error = %ferrohealth_server::run::chain(&error), "the records of an updated patient could not be looked at; the message is refused for the identity source to send again");
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    // NOTE: no specification governs this: our own design; what waits looks again by itself, so a
    // store that does not answer delays it and refuses no message.
    if let Err(error) = index_answered(receiver.cache.pool(), &updated(&feed)).await {
        tracing::warn!(reason = %crate::indicators::reason(&error), "the registrations that the patient index keeps could not be woken");
    }
    let response_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let acknowledged = ResponseId::new(&response_id)
        .map_err(|_invalid| "the response id is not a lowercase hyphenated UUID")
        .and_then(|id| {
            feed.acknowledgement(&id, &receiver.source)
                .map_err(|_unwritable| "the acknowledgement cannot be written as FHIR JSON")
        });
    match acknowledged {
        Ok(body) => fhir(StatusCode::OK, body),
        Err(reason) => {
            tracing::warn!(
                reason,
                "a PMIR feed message was taken and could not be acknowledged"
            );
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// What one message may have changed.
#[derive(Debug, PartialEq, Eq)]
enum Changed {
    /// No pseudonym that is held.
    Nothing,
    /// The pseudonyms of these identifiers, each its system and value, and of
    /// everybody into whom another was merged.
    Identifiers(Vec<(String, String)>),
    /// Any pseudonym.
    Everything,
}

/// Returns what `feed` may have changed.
fn changed(feed: &Feed) -> Changed {
    let mut changed = Vec::new();
    let mut updated = false;
    for event in feed.events() {
        let identity = match event {
            // NOTE: no specification governs this: our own design; a merge or a delete may name
            // the person without the source identifiers that resolved to it, so it forgets all.
            Event::Merged { .. } | Event::Deleted(_) => return Changed::Everything,
            // NOTE: PMIR 1.6.0 §2:3.93.4.1.3: an update that reinstates a merged patient is
            // its unmerge, and any update may move a link, so its identifiers are forgotten, and
            // whoever a merge is known of: it may not name the pseudonym they were found by.
            Event::Updated(identity) => identity,
            _ => continue,
        };
        updated = true;
        for identifier in identity.identifiers() {
            if let Some(system) = identifier.system() {
                changed.push((
                    system.to_owned(),
                    identifier.value().expose_secret().to_owned(),
                ));
            }
        }
    }
    if updated {
        Changed::Identifiers(changed)
    } else {
        Changed::Nothing
    }
}

/// Returns `body` as FHIR JSON with `status`.
fn fhir(status: StatusCode, body: Vec<u8>) -> Response {
    (
        status,
        [(CONTENT_TYPE, HeaderValue::from_static(FHIR_JSON))],
        body,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use ihe_iti::pmir::feed::Feed;

    use super::{Changed, changed, deleted};

    /// A synthetic ITI-93 message whose history carries `entries`.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn message(entries: &serde_json::Value) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "resourceType": "Bundle",
            "id": "message-1",
            "type": "message",
            "entry": [
                {
                    "fullUrl": "urn:uuid:7f4b3c2a-0000-4000-8000-000000000001",
                    "resource": {
                        "resourceType": "MessageHeader",
                        "id": "header-1",
                        "eventUri": "urn:ihe:iti:pmir:2019:patient-feed",
                        "destination": [{ "endpoint": "https://bridge.example.org/pmir/feed" }],
                        "source": { "endpoint": "https://pix.example.org/fhir" },
                        "focus": [{ "reference": "urn:uuid:7f4b3c2a-0000-4000-8000-000000000002" }]
                    }
                },
                {
                    "fullUrl": "urn:uuid:7f4b3c2a-0000-4000-8000-000000000002",
                    "resource": { "resourceType": "Bundle", "type": "history", "entry": entries }
                }
            ]
        }))
        .expect("a JSON message")
    }

    /// A history entry that `method`s the Patient `id` with `body`.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn entry(method: &str, id: &str, body: &serde_json::Value) -> serde_json::Value {
        let mut patient = body.clone();
        patient["resourceType"] = serde_json::json!("Patient");
        patient["id"] = serde_json::json!(id);
        serde_json::json!({
            "fullUrl": format!("https://pix.example.org/fhir/Patient/{id}"),
            "resource": patient,
            "request": {
                "method": method,
                "url": if method == "POST" { String::from("Patient") } else { format!("Patient/{id}") }
            },
            "response": { "status": if method == "POST" { "201" } else { "200" } }
        })
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn an_update_forgets_its_identifiers_and_a_create_none() {
        let body = message(&serde_json::json!([
            entry(
                "POST",
                "p3",
                &serde_json::json!({
                    "active": true,
                    "identifier": [{ "system": "urn:oid:2.999.1", "value": "created-1" }]
                })
            ),
            entry(
                "PUT",
                "p4",
                &serde_json::json!({
                    "active": true,
                    "identifier": [{ "system": "urn:oid:2.999.1", "value": "unmerged-1" }]
                })
            ),
        ]));
        let feed = Feed::read(Some("application/fhir+json"), &body).expect("a PMIR feed message");
        assert_eq!(
            Changed::Identifiers(vec![(
                String::from("urn:oid:2.999.1"),
                String::from("unmerged-1")
            )]),
            changed(&feed)
        );
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn a_merge_forgets_every_pseudonym() {
        // The subsumed patient as FerroPIX sends it: its master identity alone.
        let body = message(&serde_json::json!([
            entry(
                "PUT",
                "p2",
                &serde_json::json!({
                    "active": false,
                    "identifier": [{ "system": "https://pix.example.org", "value": "p2" }],
                    "link": [{ "other": { "reference": "Patient/p1" }, "type": "replaced-by" }]
                })
            ),
            entry(
                "PUT",
                "p1",
                &serde_json::json!({
                    "active": true,
                    "identifier": [{ "system": "urn:oid:2.999.1", "value": "survivor-1" }]
                })
            ),
        ]));
        let feed = Feed::read(Some("application/fhir+json"), &body).expect("a PMIR feed message");
        assert_eq!(Changed::Everything, changed(&feed));
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn only_a_deleted_patients_numbers_are_forgotten() {
        use secrecy::ExposeSecret as _;

        let gone = serde_json::json!({
            "active": false,
            "identifier": [{ "system": "urn:oid:2.999.1", "value": "gone-1" }]
        });
        let kept = serde_json::json!({
            "active": true,
            "identifier": [{ "system": "urn:oid:2.999.1", "value": "kept-1" }]
        });
        let body = message(&serde_json::json!([
            entry("DELETE", "p5", &gone),
            entry("PUT", "p6", &kept),
        ]));
        let feed = Feed::read(Some("application/fhir+json"), &body).expect("a PMIR feed message");
        let numbers = deleted(&feed);
        let values: Vec<&str> = numbers
            .iter()
            .map(|number| number.value().expose_secret())
            .collect();
        assert_eq!(vec!["gone-1"], values);
    }
}
