// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Making up for the events the CDR removed before the reader read them, one
//! step a pass.
//!
//! The steps are: read every composition version committed since the last
//! event the reader finished; check every composition the consumer holds, so
//! a deletion the feed no longer names is found; tell the consumer; and only
//! then acknowledge, so the CDR never hears that a gap was taken before it
//! was. The CDR answers `404` for an erased EHR and for a restricted one
//! alike, so neither is guessed: it is parked, and an operator decides. No
//! specification governs this: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a change feed event carries canonical JSON from the CDR"
)]

use std::collections::BTreeSet;

use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_its::rest::generated::ehr::client::EhrGetByIdOutcome;

use crate::cdr::ids::EhrId;
use crate::change_feed::ChangeFeed;
use crate::change_feed::ChangedVersion;
use crate::change_feed::Event;
use crate::change_feed::FeedError;
use crate::change_feed::Ledger;
use crate::change_feed::PageSize;
use crate::change_feed::Position;
use crate::change_feed::ReaderName;
use crate::change_feed::Seq;
use crate::change_feed::follow::{Consumer, Cursor, Held, Pass, PassError, offer, park};
use crate::change_feed::missed::{Gap, Gaps, Window};
use crate::etl::deletions::{self, Presence};
use crate::store::lease::Term;

/// Why an erasure nobody told of is parked, and what each decision does.
const UNANSWERED: &str = "the CDR removed events this reader had not read and no longer answers \
     this record: it was erased, or this client may not read it any more; retry removes what the \
     bridge holds of it, discard keeps it";

/// The audit change type of a deletion (openEHR terminology, group
/// `audit change type`).
const DELETED: &str = "523";

/// A gap this follower is making up for.
#[derive(Debug, Clone)]
pub(super) struct MakingUp {
    /// The gap.
    gap: Gap,
    /// The cursor over the versions read again.
    cursor: Cursor,
}

impl MakingUp {
    /// Returns the line readiness and the logs name the gap by.
    pub(super) fn line(&self) -> String {
        self.gap.missed.to_string()
    }
}

/// Opens the gap the `410` in `error` tells of and leaves it on `cursor`;
/// returns `error` itself when it is another failure or the cursor keeps no
/// gaps.
pub(super) async fn found(
    error: PassError,
    consumer: &dyn Consumer,
    cursor: &mut Cursor,
    term: &Term,
) -> Result<Pass, PassError> {
    let (
        PassError::Feed(FeedError::Missed {
            reader,
            domain,
            pruned_through,
            ..
        }),
        Some(gaps),
    ) = (&error, &cursor.gaps)
    else {
        return Err(error);
    };
    let making = MakingUp {
        gap: gaps.open(term, reader, *domain, *pruned_through).await?,
        cursor: Cursor::parking(gaps.parked_in().clone()),
    };
    tracing::warn!(consumer = consumer.name(), reader = %reader, missed = %making.gap.missed, "the change feed has a gap");
    cursor.making_up = Some(Box::new(making));
    Ok(NOTHING)
}

/// The pass of a step that read no event.
const NOTHING: Pass = Pass {
    read: 0,
    acknowledged: Vec::new(),
    full: false,
};

/// Takes the next step of `making`, and puts it back on `cursor` unless the
/// gap is closed.
pub(super) async fn step(
    feed: &dyn ChangeFeed,
    reader: &ReaderName,
    consumer: &dyn Consumer,
    page_size: PageSize,
    cursor: &mut Cursor,
    term: &Term,
) -> Result<Pass, PassError> {
    let (Some(gaps), Some(mut making)) = (cursor.gaps.clone(), cursor.making_up.take()) else {
        return Ok(NOTHING);
    };
    let clinical = making.gap.missed.domain == crate::change_feed::Domain::Clinical;
    let done = if clinical && !making.gap.window_read {
        window(&gaps, reader, consumer, page_size, &mut making, term).await
    } else if clinical && !making.gap.held_read {
        held(&gaps, reader, consumer, &mut making, term).await
    } else {
        match close(feed, &gaps, reader, consumer, &making.gap, term).await {
            Ok(position) => {
                cursor
                    .acknowledged
                    .insert(position.stream(), position.clone());
                return Ok(Pass {
                    read: 0,
                    acknowledged: vec![position],
                    full: false,
                });
            }
            // NOTE: no specification governs this: our own design; a refused number is stale,
            // so the next pass asks the feed again instead of repeating it for ever.
            Err(error @ PassError::Feed(FeedError::Conflict { .. })) => return Err(error),
            Err(error) => Err(error),
        }
    };
    cursor.making_up = Some(making);
    done
}

/// Offers `consumer` the next page of the versions committed since the gap
/// began.
async fn window(
    gaps: &Gaps,
    reader: &ReaderName,
    consumer: &dyn Consumer,
    page_size: PageSize,
    making: &mut MakingUp,
    term: &Term,
) -> Result<Pass, PassError> {
    let source = Window {
        gaps,
        id: making.gap.id,
    };
    let done = offer(
        &source,
        reader,
        consumer,
        page_size,
        &mut making.cursor,
        term,
    )
    .await?;
    if !done.full {
        gaps.window_read(term, making.gap.id).await?;
        making.gap.window_read = true;
    }
    Ok(Pass {
        acknowledged: Vec::new(),
        ..done
    })
}

/// Checks the next page of the compositions `consumer` holds with the CDR:
/// one it reports deleted is offered as a deletion, and one it no longer
/// answers is parked for an operator.
async fn held(
    gaps: &Gaps,
    reader: &ReaderName,
    consumer: &dyn Consumer,
    making: &mut MakingUp,
    term: &Term,
) -> Result<Pass, PassError> {
    consumer.discard();
    let shared = |source| PassError::Settle { source };
    let page = consumer
        .held(making.gap.held_after.as_deref())
        .await
        .map_err(shared)?;
    let through = making.gap.missed.pruned_through;
    let mut unanswered = BTreeSet::new();
    let events = gone(gaps, &page.compositions, through, &mut unanswered).await?;
    for event in &events {
        match consumer.process(event).await {
            Ok(()) => park::forget(&mut making.cursor, term, reader, &event.position).await?,
            Err(source)
                if park::parked(&mut making.cursor, term, reader, event, &source).await? => {}
            Err(source) => {
                return Err(PassError::Consumer {
                    position: event.position.clone(),
                    source,
                });
            }
        }
    }
    for (ehr, composition) in unanswered {
        let event = erasure(through, &ehr, composition);
        let parked = gaps
            .parked_in()
            .store
            .park(term, reader, &event, UNANSWERED, 1)
            .await?;
        tracing::warn!(consumer = consumer.name(), reader = %reader, parked, "the CDR no longer answers a record the consumer holds; an operator decides whether it was erased");
    }
    consumer.settle().await.map_err(shared)?;
    let mut ledger = Ledger::new(term);
    consumer.commit(&mut ledger).await.map_err(shared)?;
    Gaps::held_read(
        ledger.connection().await?,
        making.gap.id,
        page.next.as_deref(),
    )
    .await?;
    ledger.commit().await?;
    making.gap.held_read = page.next.is_none();
    making.gap.held_after = page.next;
    Ok(NOTHING)
}

/// Asks the CDR what became of each of `held`; returns the deletions, and adds
/// each EHR, or composition of an EHR it does answer, that it no longer
/// answers to `unanswered`.
async fn gone(
    gaps: &Gaps,
    held: &[Held],
    through: Seq,
    unanswered: &mut BTreeSet<(EhrId, Option<uuid::Uuid>)>,
) -> Result<Vec<Event>, PassError> {
    let unsaid = |source: Box<dyn std::error::Error + Send + Sync>| PassError::Unsaid { source };
    let mut containers = Vec::with_capacity(held.len());
    for one in held {
        let container = HierObjectId::new(one.composition.to_string())
            .map_err(|source| unsaid(Box::new(source)))?;
        containers.push((one, container));
    }
    let ids: Vec<&HierObjectId> = containers.iter().map(|(_, id)| id).collect();
    let present = deletions::present(gaps.cdr(), &ids)
        .await
        .map_err(|source| unsaid(Box::new(source)))?;
    let mut deleted = Vec::new();
    for (one, container) in &containers {
        if present.contains(container.value()) {
            continue;
        }
        let presence = deletions::presence(gaps.cdr(), &one.ehr_id, container)
            .await
            .map_err(|source| unsaid(Box::new(source)))?;
        match presence {
            Presence::Extant => {}
            Presence::Deleted if one.outlives_deletion => {}
            Presence::Deleted => deleted.push(event(
                through,
                &one.ehr_id,
                false,
                version("COMPOSITION", Some(one.composition), DELETED),
            )),
            Presence::Unknown => {
                if unanswered.contains(&(one.ehr_id.clone(), None)) {
                    continue;
                }
                let ehr = gaps
                    .cdr()
                    .ehr(&one.ehr_id)
                    .await
                    .map_err(|source| unsaid(Box::new(source)))?;
                let composition = match ehr.outcome {
                    EhrGetByIdOutcome::Ok { .. } => Some(one.composition),
                    EhrGetByIdOutcome::NotFound { .. } => None,
                };
                unanswered.insert((one.ehr_id.clone(), composition));
            }
        }
    }
    Ok(deleted)
}

/// Returns the changed object `vo_id` of the RM type `kind`.
fn version(kind: &str, vo_id: Option<uuid::Uuid>, change_type: &str) -> ChangedVersion {
    ChangedVersion {
        vo_id,
        kind: kind.to_owned(),
        sys_version: None,
        version_tree_id: None,
        change_type: change_type.to_owned(),
        template_id: None,
    }
}

/// Returns the erasure of `composition`, or of the whole of `ehr`.
fn erasure(through: Seq, ehr: &EhrId, composition: Option<uuid::Uuid>) -> Event {
    let kind = if composition.is_some() {
        "COMPOSITION"
    } else {
        "EHR"
    };
    event(through, ehr, true, version(kind, composition, "erase"))
}

/// Returns the event of `ehr` that `changed` names, with the envelope the feed
/// would have served it in as far as it is known.
fn event(through: Seq, ehr: &EhrId, erasure: bool, changed: ChangedVersion) -> Event {
    let mut named = serde_json::Map::new();
    if let Some(vo_id) = changed.vo_id {
        named.insert(
            String::from("vo_id"),
            serde_json::Value::from(vo_id.to_string()),
        );
    }
    named.insert(
        String::from("kind"),
        serde_json::Value::from(changed.kind.as_str()),
    );
    named.insert(
        String::from("change_type"),
        serde_json::Value::from(changed.change_type.as_str()),
    );
    let mut envelope = serde_json::Map::new();
    if erasure {
        envelope.insert(
            String::from("event"),
            serde_json::Value::from(changed.change_type.as_str()),
        );
    }
    envelope.insert(
        String::from("ehr_id"),
        serde_json::Value::from(ehr.as_str()),
    );
    envelope.insert(
        String::from("versions"),
        serde_json::Value::Array(vec![serde_json::Value::Object(named)]),
    );
    Event {
        position: Position::Unanswered {
            through,
            object: changed.vo_id.map_or_else(
                || format!("EHR {}", ehr.as_str()),
                |vo_id| format!("{} {vo_id}", changed.kind),
            ),
        },
        erasure,
        contribution_id: None,
        ehr_id: Some(ehr.clone()),
        committed_at: None,
        versions: vec![changed],
        envelope,
    }
}

/// Tells `consumer` what was missed, acknowledges it to the CDR and closes the
/// gap; returns the position the CDR goes on after.
async fn close(
    feed: &dyn ChangeFeed,
    gaps: &Gaps,
    reader: &ReaderName,
    consumer: &dyn Consumer,
    gap: &Gap,
    term: &Term,
) -> Result<Position, PassError> {
    consumer
        .missed(&gap.missed)
        .await
        .map_err(|source| PassError::Settle { source })?;
    let position = Position::Outbox {
        domain: gap.missed.domain,
        seq: gap.missed.pruned_through,
    };
    feed.acknowledge(reader, &position).await?;
    gaps.close(term, reader, gap.id).await?;
    tracing::info!(consumer = consumer.name(), reader = %reader, position = %position, "the gap in the change feed is made up for; the reader goes on");
    Ok(position)
}
