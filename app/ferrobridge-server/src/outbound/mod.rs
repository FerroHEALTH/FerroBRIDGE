// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The outbound FHIR lane: a change-feed consumer that maps each changed
//! composition to FHIR R4 through the loaded FHIRconnect programs and
//! delivers the resources to a configured FHIR endpoint.
//!
//! An event names the compositions a contribution changed. For each one the
//! lane reads the version that is given out ([`crate::cdr::drafts`]) and
//! maps it as the facade's read does (`facade::emit`),
//! each resource carrying its `id`, `meta.versionId` and `meta.source`. A
//! draft with no finished version below it sends nothing: its event waits for
//! the version its author finishes. A deletion, such a draft and an erasure
//! retract every resource the composition
//! was last delivered as, and an update retracts the ones its new version no
//! longer maps to, from the record [`delivered`] keeps. The event's resources
//! travel as one `transaction` Bundle ([`sink`]): a `PUT` per resource and a
//! `DELETE` per retraction, so a delivery sent again changes nothing (FHIR R4
//! http.html#transaction). Once the endpoint accepted it the lane stages what
//! each composition stands at, and the follower writes that record in the
//! transaction that moves the watermark under the lane's lease, so each
//! effect lands once at the endpoint however the lane stops. A clinical
//! resource without a subject is never emitted: the event is refused, and the
//! follower parks it. No specification governs the
//! outbound lane: our own design.

pub mod delivered;
pub mod sink;

use std::collections::BTreeSet;
use std::sync::Arc;

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;

use crate::cdr::CdrClient;
use crate::cdr::drafts::DraftError;
use crate::cdr::drafts::Finished;
use crate::cdr::held::Stored;
use crate::cdr::ids::EhrId;
use crate::change_feed::Event;
use crate::change_feed::Ledger;
use crate::change_feed::ReaderName;
use crate::change_feed::follow::{Consumer, ConsumerError, HELD_PAGE, HeldPage};
use crate::change_feed::health::Following;
use crate::facade::Facade;
use crate::outcome_excerpt::OutcomeExcerpt;
use delivered::Delivered;
use delivered::DeliveredError;
use sink::Sink;
use sink::SinkError;

/// The name the lane reports to readiness and the logs under.
pub const NAME: &str = "fhir-outbound";

/// The RM type name of the versioned objects the lane emits.
const COMPOSITION: &str = "COMPOSITION";

/// The RM type name of an erased EHR in an erasure.
const EHR: &str = "EHR";

/// The lane, resolved from `[fhir_outbound]`.
#[derive(Debug, Clone)]
pub struct Settings {
    /// The reader name the lane follows the change feed under.
    pub reader: ReaderName,
    /// The FHIR endpoint.
    pub sink: Sink,
}

/// Why the lane did not finish an event.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum OutboundError {
    /// The version to send could not be read.
    #[error("the CDR did not answer the composition read")]
    Version(#[source] DraftError),
    /// The event names an identifier that is no openEHR identifier.
    #[error("the {what} `{value}` is no openEHR identifier")]
    Identifier {
        /// What the identifier names.
        what: &'static str,
        /// The identifier.
        value: String,
    },
    /// The mapping refused the composition, with the status a read answers.
    #[error("the composition could not be mapped to FHIR ({status})")]
    Mapping {
        /// The status a facade read of it answers.
        status: StatusCode,
        /// The excerpt of the refusal's `OperationOutcome`.
        #[source]
        outcome: Option<OutcomeExcerpt>,
    },
    /// A clinical resource names no subject, so it is never emitted.
    #[error("{what} names no subject, so it is not emitted")]
    NoSubject {
        /// The resource, as `[type]/[id]`, or the EHR no subject is bound to.
        what: String,
    },
    /// The identity map could not be read.
    #[error("the identity map could not be read")]
    Identity(#[source] crate::identity::store::StoreError),
    /// The Bundle could not be written as JSON.
    #[error("the transaction Bundle could not be written as JSON")]
    Encode(#[source] serde_json::Error),
    /// The endpoint did not accept the delivery.
    #[error("the FHIR endpoint did not accept the delivery")]
    Sink(#[source] SinkError),
    /// The endpoint refused to delete some resources it was sent before, which
    /// stay there, and took everything else of the event.
    #[error(
        "the FHIR endpoint keeps {references}, which it refused to delete; everything else of the event was delivered"
    )]
    Kept {
        /// Each one as `[type]/[id]`.
        references: String,
        /// The endpoint's last refusal.
        #[source]
        source: SinkError,
    },
    /// The delivery record could not be read or written.
    #[error("the delivery record could not be read or written")]
    Delivered(#[source] DeliveredError),
}

/// Returns the consumer failure `error` is: a fault of the event or of what
/// the CDR holds for it is poisoned, an upstream that did not answer is
/// transient.
fn failure(error: OutboundError) -> ConsumerError {
    let transient = match &error {
        OutboundError::Version(unread) => unread.is_transient(),
        OutboundError::Delivered(_) | OutboundError::Identity(_) => true,
        OutboundError::Sink(sink) => sink.is_transient(),
        OutboundError::Mapping { status, .. } => {
            status.is_server_error() && *status != StatusCode::INTERNAL_SERVER_ERROR
        }
        OutboundError::Encode(_)
        | OutboundError::Identifier { .. }
        | OutboundError::NoSubject { .. }
        | OutboundError::Kept { .. } => false,
    };
    if transient {
        ConsumerError::transient(error)
    } else {
        ConsumerError::poisoned(error)
    }
}

/// What one event delivers: the resources to write and the references to
/// retract, and what each composition stands at once it is accepted.
#[derive(Debug, Default)]
struct Delivery {
    /// The resources, each written by a `PUT`.
    resources: Vec<Object>,
    /// The references, each retracted by a `DELETE`.
    retracted: BTreeSet<String>,
    /// Each composition's `(ehr_id, vo_id)` and the references it stands at.
    standing: Vec<(String, String, BTreeSet<String>)>,
}

/// The change-feed consumer that emits FHIR resources.
#[derive(Debug)]
pub struct Outbound {
    /// The facade whose programs and identity map the resources are mapped
    /// with.
    facade: Arc<Facade>,
    /// The CDR the compositions are read from.
    cdr: CdrClient,
    /// The endpoint.
    sink: Sink,
    /// What the lane has delivered.
    delivered: Delivered,
    /// The status each delivered event is counted in, when reported.
    following: Option<Following>,
}

impl Outbound {
    /// Returns the lane `settings` describes over `facade`, reading through
    /// `cdr` and keeping its delivery record in `store`.
    #[must_use]
    pub fn start(
        settings: &Settings,
        facade: Arc<Facade>,
        cdr: CdrClient,
        store: &crate::store::Store,
    ) -> Self {
        Self {
            facade,
            cdr,
            sink: settings.sink.clone(),
            delivered: Delivered::new(store.pool().clone()),
            following: None,
        }
    }

    /// Returns this lane counting each delivered event in the status
    /// `following` holds.
    #[must_use]
    pub fn with_following(mut self, following: Following) -> Self {
        self.following = Some(following);
        self
    }

    /// Adds what the composition `container` of `ehr` delivers to `delivery`.
    async fn composition(
        &self,
        delivery: &mut Delivery,
        ehr: &EhrId,
        container: &HierObjectId,
    ) -> Result<(), OutboundError> {
        let finished = self.cdr.finished_version(NAME, ehr, container).await;
        let stored = match finished.map_err(OutboundError::Version)? {
            Finished::Version(stored) => stored,
            Finished::Nothing => {
                return self
                    .retract(delivery, ehr.as_str(), container.value())
                    .await;
            }
            Finished::Unknown => return Ok(()),
        };
        let Stored {
            uid: version,
            composition,
            ..
        } = *stored;
        // NOTE: no specification governs this: our own design; a resource of an EHR no subject
        // is bound to could not be attributed to its patient at the endpoint, so none is sent.
        if self
            .facade
            .store()
            .person_of(ehr)
            .await
            .map_err(OutboundError::Identity)?
            .is_none()
        {
            return Err(OutboundError::NoSubject {
                what: format!("the EHR {}", ehr.as_str()),
            });
        }
        let resources =
            crate::facade::emit::resources_of(&self.facade, &self.cdr, ehr, &version, &composition)
                .await
                .map_err(|refused| OutboundError::Mapping {
                    status: refused.status(),
                    outcome: OutcomeExcerpt::of(&crate::facade::outcome::outcome(refused.issues())),
                })?;
        let mut standing = BTreeSet::new();
        for resource in resources {
            // NOTE: no specification governs this: our own design; a clinical resource with no
            // subject could not be attributed to its patient at the endpoint, so none is sent.
            if resource.lacks_subject() {
                return Err(OutboundError::NoSubject {
                    what: resource.reference(),
                });
            }
            standing.insert(resource.reference());
            delivery.resources.push(resource.body);
        }
        let before = self
            .delivered
            .delivered(container.value())
            .await
            .map_err(OutboundError::Delivered)?;
        delivery
            .retracted
            .extend(before.difference(&standing).cloned());
        delivery.standing.push((
            ehr.as_str().to_owned(),
            container.value().to_owned(),
            standing,
        ));
        Ok(())
    }

    /// Retracts every resource the composition `vo_id` of `ehr_id` was last
    /// delivered as.
    async fn retract(
        &self,
        delivery: &mut Delivery,
        ehr_id: &str,
        vo_id: &str,
    ) -> Result<(), OutboundError> {
        let before = self
            .delivered
            .delivered(vo_id)
            .await
            .map_err(OutboundError::Delivered)?;
        delivery.retracted.extend(before);
        delivery
            .standing
            .push((ehr_id.to_owned(), vo_id.to_owned(), BTreeSet::new()));
        Ok(())
    }

    /// Adds the retraction of everything the erasure `event` names: each
    /// erased composition, and every composition of an erased EHR.
    async fn erase(&self, delivery: &mut Delivery, event: &Event) -> Result<(), OutboundError> {
        let Some(ehr) = event.ehr_id.as_ref() else {
            return Ok(());
        };
        for version in &event.versions {
            match (version.kind.as_str(), version.vo_id) {
                (COMPOSITION, Some(vo_id)) => {
                    self.retract(delivery, ehr.as_str(), &vo_id.to_string())
                        .await?;
                }
                (EHR, _) => {
                    for vo_id in self
                        .delivered
                        .compositions(ehr.as_str())
                        .await
                        .map_err(OutboundError::Delivered)?
                    {
                        self.retract(delivery, ehr.as_str(), &vo_id).await?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Sends `delivery` and, once the endpoint accepted it, stages what each
    /// composition stands at for the follower's commit.
    ///
    /// # Errors
    ///
    /// Returns [`OutboundError::Kept`] when the endpoint refused a retraction and
    /// took everything else. What it kept is staged as standing, so the next
    /// delivery of its composition retracts it again.
    async fn send(&self, delivery: Delivery) -> Result<(), OutboundError> {
        let retracted: Vec<&String> = delivery
            .retracted
            .iter()
            .filter(|reference| {
                !delivery
                    .standing
                    .iter()
                    .any(|(_, _, standing)| standing.contains(*reference))
            })
            .collect();
        let mut kept = BTreeSet::new();
        let mut refusal = None;
        if (!delivery.resources.is_empty() || !retracted.is_empty())
            && let Err(refused) = self.post(&delivery.resources, &retracted).await
        {
            if retracted.is_empty() || !answered(&refused) {
                return Err(refused);
            }
            // NOTE: R4 http.html#delete lets a server refuse a delete for referential integrity, and a
            // transaction then fails whole; nothing else of the event waits for that, whatever the status.
            if !delivery.resources.is_empty() {
                self.post(&delivery.resources, &[]).await?;
            }
            (kept, refusal) = self
                .retract_each(retracted, !delivery.resources.is_empty())
                .await?;
        }
        for (ehr_id, vo_id, mut standing) in delivery.standing {
            if !kept.is_empty() {
                let before = self.delivered.delivered(&vo_id).await;
                let before = before.map_err(OutboundError::Delivered)?;
                standing.extend(before.intersection(&kept).cloned());
            }
            self.delivered.stage(&ehr_id, &vo_id, standing);
        }
        refusal.map_or(Ok(()), |source| {
            Err(OutboundError::Kept {
                references: kept.into_iter().collect::<Vec<_>>().join(", "),
                source,
            })
        })
    }

    /// Retracts each of `retracted` on its own, and returns the ones the endpoint
    /// refused to delete with its last refusal.
    ///
    /// A refused one is tried again as long as others went, since one of those
    /// may be what referred to it. A `5xx` refuses a deletion once the endpoint
    /// `took` a write of this event. Before that a failure that says "not now"
    /// ([`SinkError::is_unable`]) leaves the event waiting, whatever a read says,
    /// and any other `5xx` counts when the endpoint answers a read of the resource.
    /// One it says is gone needs no deletion.
    ///
    /// # Errors
    ///
    /// Returns [`OutboundError::Sink`] when the endpoint takes no write, so the
    /// event is read again and never charged.
    async fn retract_each(
        &self,
        mut retracted: Vec<&String>,
        mut took: bool,
    ) -> Result<(BTreeSet<String>, Option<SinkError>), OutboundError> {
        loop {
            let mut kept = Vec::new();
            let mut refusal = None;
            for reference in &retracted {
                match self.post(&[], &[reference]).await {
                    Err(OutboundError::Sink(source)) if source.is_answer() => {
                        if source.is_transient() && !took {
                            if source.is_unable() {
                                return Err(OutboundError::Sink(source));
                            }
                            let gone = self.sink.is_gone(reference).await;
                            if gone.map_err(OutboundError::Sink)? {
                                continue;
                            }
                        }
                        kept.push(*reference);
                        refusal = Some(source);
                    }
                    done => {
                        done?;
                        took = true;
                    }
                }
            }
            if kept.is_empty() || kept.len() == retracted.len() {
                return Ok((kept.into_iter().cloned().collect(), refusal));
            }
            retracted = kept;
        }
    }

    /// Posts the Bundle that writes `resources` and retracts `retracted`.
    async fn post(&self, resources: &[Object], retracted: &[&String]) -> Result<(), OutboundError> {
        let bundle = transaction(resources, retracted);
        let bytes = serde_json::to_vec(&bundle).map_err(OutboundError::Encode)?;
        self.sink.deliver(&bytes).await.map_err(OutboundError::Sink)
    }
}

/// Whether `error` is the endpoint's answer to the Bundle, which one entry of it
/// alone may have caused.
fn answered(error: &OutboundError) -> bool {
    matches!(error, OutboundError::Sink(source) if source.is_answer())
}

/// Returns the `transaction` Bundle that writes `resources` and retracts
/// `retracted` (<https://hl7.org/fhir/R4/bundle.html>, `Bundle.entry.request`).
fn transaction(resources: &[Object], retracted: &[&String]) -> Value {
    let text = |value: &str| Value::String(value.to_owned());
    let entry = |method: &str, url: String, resource: Option<Object>| {
        let request = Object::from([
            (String::from("method"), text(method)),
            (String::from("url"), Value::String(url)),
        ]);
        let mut entry = Object::from([(String::from("request"), Value::Object(request))]);
        if let Some(resource) = resource {
            entry.insert(String::from("resource"), Value::Object(resource));
        }
        Value::Object(entry)
    };
    let written = resources.iter().map(|resource| {
        let name = |key: &str| {
            resource
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let url = format!("{}/{}", name("resourceType"), name("id"));
        entry("PUT", url, Some(resource.clone()))
    });
    let removed = retracted
        .iter()
        .map(|reference| entry("DELETE", (*reference).clone(), None));
    Value::Object(Object::from([
        (String::from("resourceType"), text("Bundle")),
        (String::from("type"), text("transaction")),
        (
            String::from("entry"),
            Value::Array(written.chain(removed).collect()),
        ),
    ]))
}

/// Returns the versioned object id `vo_id` names.
fn container(vo_id: uuid::Uuid) -> Result<HierObjectId, OutboundError> {
    HierObjectId::new(vo_id.to_string()).map_err(|_refused| OutboundError::Identifier {
        what: "versioned object id",
        value: vo_id.to_string(),
    })
}

#[async_trait::async_trait]
impl Consumer for Outbound {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn process(&self, event: &Event) -> Result<(), ConsumerError> {
        let mut delivery = Delivery::default();
        if event.erasure {
            self.erase(&mut delivery, event).await.map_err(failure)?;
        } else if let Some(ehr) = event.ehr_id.as_ref() {
            for vo_id in event.compositions() {
                let container = container(vo_id).map_err(failure)?;
                self.composition(&mut delivery, ehr, &container)
                    .await
                    .map_err(failure)?;
            }
        }
        self.send(delivery).await.map_err(failure)?;
        if let Some(following) = self.following.as_ref() {
            following.delivered();
        }
        Ok(())
    }

    fn discard(&self) {
        self.delivered.discard();
    }

    async fn held(&self, after: Option<&str>) -> Result<HeldPage, ConsumerError> {
        let rows = self
            .delivered
            .held(after, HELD_PAGE)
            .await
            .map_err(ConsumerError::transient)?;
        HeldPage::of(&rows, false)
    }

    async fn commit(&self, ledger: &mut Ledger<'_>) -> Result<(), ConsumerError> {
        let connection = ledger
            .connection()
            .await
            .map_err(ConsumerError::transient)?;
        self.delivered
            .commit(connection)
            .await
            .map_err(ConsumerError::transient)
    }
}
