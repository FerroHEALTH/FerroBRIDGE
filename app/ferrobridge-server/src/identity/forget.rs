// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the bridge keeps of a patient goes with the record it is kept for.
//!
//! An erasure in the CDR reaches the bridge as a tombstone of the change feed, and
//! every consumer of the feed is wrapped in [`Forgetting`], so all that the identity
//! map holds of it goes ([`Erased`]) whichever consumer runs (GDPR Art 5(1)(e) and Art 17,
//! <https://eur-lex.europa.eu/eli/reg/2016/679/oj>). No specification governs
//! how: our own design.

use std::sync::Arc;

use crate::audit::AccessLog;
use crate::change_feed::follow::{Consumer, ConsumerError, HELD_PAGE, HeldPage};
use crate::change_feed::missed::Missed;
use crate::change_feed::{Domain, Event, Ledger, Position};
use crate::identity::erased::Erased;
use crate::identity::store::{Store, StoreError};
use crate::identity_source::IdentitySource;

/// What a page of held compositions is asked for with once all the map holds was
/// paged: the wrapped consumer's own page follows it.
const INNER: &str = "held:";

/// What a page of the compositions the map holds something of is asked for with.
const MAP: &str = "map:";

/// The RM type name of a composition in an erasure.
const COMPOSITION: &str = "COMPOSITION";

/// The RM type name of an erased EHR in an erasure.
const EHR: &str = "EHR";

/// Why what the bridge keeps of something erased did not go.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ForgetError {
    /// The identity map refused or failed it.
    #[error("the identity map could not forget it")]
    Map(#[from] StoreError),
    /// The other replicas could not be told.
    #[error("the replicas could not be told to forget the pseudonyms they keep")]
    Answers(#[from] sqlx::Error),
}

impl From<ForgetError> for ConsumerError {
    fn from(error: ForgetError) -> Self {
        match error {
            // NOTE: no specification governs this: our own design; a row that cannot be read reads no
            // better the next time, so its erasure is parked for a person and the feed goes on.
            ForgetError::Map(
                StoreError::Record { .. } | StoreError::Seal { .. } | StoreError::Identifier { .. },
            ) => Self::poisoned(error),
            ForgetError::Map(_) | ForgetError::Answers(_) => Self::transient(error),
        }
    }
}

/// Forgets in `map` what is kept of what was `erased`, and on every replica the
/// pseudonyms `source` keeps once an EHR is. `log` records each health link that ends.
///
/// The links end first, so none gives out an erased record while a row that cannot be
/// read holds up the rest.
///
/// # Errors
///
/// Returns [`ForgetError`] when the map or the other replicas cannot be reached, or the
/// map holds a row this version cannot read. A repeat finishes it.
pub async fn forget(
    map: &dyn Store,
    (source, log): (Option<&IdentitySource>, Option<&AccessLog>),
    erased: Erased<'_>,
) -> Result<(), ForgetError> {
    let ended = map.end_links(erased).await?;
    if let Some(log) = log {
        for link in &ended {
            crate::shl::record_end(log, link).await;
        }
    }
    map.forget_erased(erased).await?;
    if let (Erased::Ehr(_), Some(source)) = (erased, source) {
        source.forget_answers().await?;
    }
    Ok(())
}

/// A change-feed consumer that forgets what the bridge keeps of what an erasure names
/// before the consumer it wraps takes the event.
#[derive(Debug)]
pub struct Forgetting {
    /// The consumer.
    inner: Arc<dyn Consumer>,
    /// The identity map.
    map: Arc<dyn Store>,
    /// The identity source, whose answers a replica may keep.
    source: Option<IdentitySource>,
    /// The access-record lane, when it is on.
    log: Option<Arc<AccessLog>>,
}

impl Forgetting {
    /// Returns `inner`, forgetting in `map` first.
    #[must_use]
    pub fn new(inner: Arc<dyn Consumer>, map: Arc<dyn Store>) -> Self {
        Self {
            inner,
            map,
            source: None,
            log: None,
        }
    }

    /// Returns this consumer forgetting the pseudonyms `source` keeps too, once an EHR
    /// is erased.
    #[must_use]
    pub fn with_source(self, source: Option<IdentitySource>) -> Self {
        Self { source, ..self }
    }

    /// Returns this consumer recording in `log` each health link an erasure ends.
    #[must_use]
    pub fn with_log(self, log: Option<Arc<AccessLog>>) -> Self {
        Self { log, ..self }
    }

    /// Forgets each composition and each party the erasure `event` names, or the whole
    /// EHR.
    async fn forget(&self, event: &Event) -> Result<(), ConsumerError> {
        let is_party = matches!(
            event.position,
            Position::Outbox {
                domain: Domain::Party,
                ..
            }
        );
        for version in &event.versions {
            let container = version.vo_id.map(|uid| uid.to_string());
            let erased = match (version.kind.as_str(), &container, &event.ehr_id) {
                (COMPOSITION, Some(container), _) => Erased::Composition(container),
                (EHR, _, Some(ehr)) => Erased::Ehr(ehr.as_str()),
                (_, Some(party), _) if is_party => Erased::Party(party),
                _ => continue,
            };
            let kept = (self.source.as_ref(), self.log.as_deref());
            forget(self.map.as_ref(), kept, erased).await?;
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl Consumer for Forgetting {
    fn name(&self) -> &'static str {
        self.inner.name()
    }

    async fn process(&self, event: &Event) -> Result<(), ConsumerError> {
        if event.erasure {
            self.forget(event).await?;
        }
        self.inner.process(event).await
    }

    fn discard(&self) {
        self.inner.discard();
    }

    async fn commit(&self, ledger: &mut Ledger<'_>) -> Result<(), ConsumerError> {
        self.inner.commit(ledger).await
    }

    async fn settle(&self) -> Result<(), ConsumerError> {
        self.inner.settle().await
    }

    async fn held(&self, after: Option<&str>) -> Result<HeldPage, ConsumerError> {
        if let Some(inner) = after.and_then(|after| after.strip_prefix(INNER)) {
            let page = self
                .inner
                .held(Some(inner).filter(|after| !after.is_empty()))
                .await?;
            return Ok(HeldPage {
                next: page.next.map(|next| format!("{INNER}{next}")),
                ..page
            });
        }
        let rows = self
            .map
            .numbered(after.and_then(|after| after.strip_prefix(MAP)), HELD_PAGE)
            .await
            .map_err(ConsumerError::transient)?;
        // NOTE: no specification governs this: our own design; a deleted composition can be
        // read again in an earlier version, so what is kept of it goes with an erasure alone.
        let page = HeldPage::of(&rows, true)?;
        Ok(HeldPage {
            next: Some(
                page.next
                    .map_or_else(|| String::from(INNER), |next| format!("{MAP}{next}")),
            ),
            ..page
        })
    }

    async fn missed(&self, missed: &Missed) -> Result<(), ConsumerError> {
        self.inner.missed(missed).await
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    reason = "a change feed event carries canonical JSON from the CDR"
)]
mod tests {
    use std::sync::Arc;

    use super::{COMPOSITION, EHR, ForgetError, Forgetting};
    use crate::change_feed::follow::{Consumer, ConsumerError};
    use crate::change_feed::{ChangedVersion, Domain, Event, Position, Seq};
    use crate::identity::record::CompositionBinding;
    use crate::identity::store::{MemoryStore, Store, StoreError};
    use crate::retry::Failure;
    use ihe_iti::pixm::identifier::SourceIdentifier;

    /// The EHR of the cases.
    const EHR_ID: &str = "bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f11";

    /// The two compositions in it.
    const CONTAINERS: [&str; 2] = [
        "3c9d6a70-0000-4000-8000-00000000000e",
        "3c9d6a70-0000-4000-8000-00000000000f",
    ];

    /// A consumer that takes every event.
    #[derive(Debug)]
    struct Taking;

    #[async_trait::async_trait]
    impl Consumer for Taking {
        fn name(&self) -> &'static str {
            "taking"
        }

        async fn process(&self, _event: &Event) -> Result<(), ConsumerError> {
            Ok(())
        }
    }

    /// A map that holds one number for each of [`CONTAINERS`].
    async fn map() -> Arc<dyn Store> {
        let map = MemoryStore::default();
        let number = SourceIdentifier::new("urn:oid:2.999.1", "synthetic-1".into())
            .expect("a legal identifier");
        for container in CONTAINERS {
            let binding = CompositionBinding {
                ehr_id: String::from(EHR_ID),
                versioned_object_uid: String::from(container),
                template_id: String::from("t"),
                resource_type: String::from("Condition"),
                entry_path: String::from("/p"),
                split: 0,
                context: String::from("c"),
                derivation: None,
                created: None,
            };
            map.record_number(&binding, &number.clone().into())
                .await
                .expect("kept");
        }
        Arc::new(map)
    }

    /// An event of one `kind`, naming `container` when there is one.
    fn event(erasure: bool, kind: &str, container: Option<&str>) -> Event {
        Event {
            position: Position::Outbox {
                domain: Domain::Clinical,
                seq: Seq::new(1),
            },
            erasure,
            contribution_id: None,
            ehr_id: Some(crate::cdr::ids::EhrId::new(EHR_ID).expect("an ehr_id")),
            committed_at: None,
            versions: vec![ChangedVersion {
                vo_id: container.map(|uid| uid.parse().expect("a UUID")),
                kind: String::from(kind),
                sys_version: None,
                version_tree_id: None,
                change_type: String::from("erase"),
                template_id: None,
            }],
            envelope: serde_json::Map::new(),
        }
    }

    /// How many numbers `map` holds for each of [`CONTAINERS`].
    async fn held(map: &Arc<dyn Store>) -> [usize; 2] {
        let mut held = [0; 2];
        for (count, container) in held.iter_mut().zip(CONTAINERS) {
            *count = map.numbers_of(container).await.expect("read").len();
        }
        held
    }

    #[tokio::test]
    async fn an_erased_composition_takes_its_number_along() {
        let map = map().await;
        let consumer = Forgetting::new(Arc::new(Taking), Arc::clone(&map));
        let [first, _] = CONTAINERS;
        consumer
            .process(&event(true, COMPOSITION, Some(first)))
            .await
            .expect("taken");
        assert_eq!([0, 1], held(&map).await);
    }

    #[tokio::test]
    async fn every_composition_with_a_number_is_held_until_an_erasure() {
        let consumer = Forgetting::new(Arc::new(Taking), map().await);
        let first = consumer.held(None).await.expect("a page");
        let held: Vec<(String, bool)> = first
            .compositions
            .iter()
            .map(|one| (one.composition.to_string(), one.outlives_deletion))
            .collect();
        assert_eq!(CONTAINERS.map(|one| (one.to_owned(), true)).to_vec(), held);
        let inner = consumer.held(first.next.as_deref()).await.expect("a page");
        assert_eq!((0, None), (inner.compositions.len(), inner.next));
    }

    #[test]
    fn a_row_that_cannot_be_read_is_set_aside_and_a_store_that_is_away_is_waited_for() {
        let sealed = StoreError::Seal {
            source: crate::store::seal::SealError::Cipher,
        };
        let row = StoreError::Record {
            key: String::from("placed visit"),
            source: Box::new(serde::de::Error::custom("of a newer release")),
        };
        for unread in [sealed, row] {
            let error = ConsumerError::from(ForgetError::Map(unread));
            assert_eq!(Failure::Poisoned, error.failure());
        }
        let away = StoreError::from(sqlx::Error::PoolTimedOut);
        for waited in [
            ForgetError::Map(away),
            ForgetError::Answers(sqlx::Error::PoolTimedOut),
        ] {
            assert_eq!(Failure::Transient, ConsumerError::from(waited).failure());
        }
    }

    #[tokio::test]
    async fn an_erased_ehr_takes_every_number_along() {
        let map = map().await;
        let consumer = Forgetting::new(Arc::new(Taking), Arc::clone(&map));
        consumer
            .process(&event(true, EHR, None))
            .await
            .expect("taken");
        assert_eq!([0, 0], held(&map).await);
    }

    #[tokio::test]
    async fn a_change_that_erases_nothing_keeps_every_number() {
        let map = map().await;
        let consumer = Forgetting::new(Arc::new(Taking), Arc::clone(&map));
        let [first, _] = CONTAINERS;
        consumer
            .process(&event(false, COMPOSITION, Some(first)))
            .await
            .expect("taken");
        assert_eq!([1, 1], held(&map).await);
    }
}
