// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a reader of the reference CDR's feed missed, in `reader_handled` and
//! `feed_gap` of the state store.
//!
//! The CDR's retention removes old events, and a reader that had not read one
//! of them is answered `410` until it acknowledges the highest number removed.
//! The follower first makes up for the gap (`follow::make_up`): it reads the
//! versions committed since the last event it finished from the record itself,
//! over the AQL of the vendor-neutral source, and then checks what the
//! consumer holds, since a deletion or an erasure leaves nothing to read. How
//! far it came is written in the transaction of each step, under the reader's
//! lane lease, so a restart and another replica go on from there. No
//! specification governs this: our own design.

use std::fmt;

use sqlx::PgConnection;
use sqlx::postgres::PgPool;

use crate::cdr::CdrClient;
use crate::change_feed::ChangeFeed;
use crate::change_feed::Committed;
use crate::change_feed::Domain;
use crate::change_feed::FeedError;
use crate::change_feed::Ledger;
use crate::change_feed::Page;
use crate::change_feed::PageSize;
use crate::change_feed::Position;
use crate::change_feed::ReaderName;
use crate::change_feed::Seq;
use crate::change_feed::aql;
use crate::change_feed::follow::Parking;
use crate::store::lease::Term;

/// The events one outbox removed before a reader had read them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missed {
    /// The outbox.
    pub domain: Domain,
    /// The highest sequence number removed.
    pub pruned_through: Seq,
    /// The instant the record is read again from, RFC 3339, `None` for all of
    /// it: a reader that finished no event since the bridge keeps the instant
    /// has none.
    pub since: Option<String>,
}

impl fmt::Display for Missed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the CDR removed {} events through seq {} before this reader read them; ",
            self.domain.as_str(),
            self.pruned_through
        )?;
        match &self.since {
            Some(since) => write!(f, "the record is read again from {since}"),
            None => f.write_str("the record is read again whole"),
        }
    }
}

/// One gap and how far making up for it came.
#[derive(Debug, Clone)]
pub struct Gap {
    /// The number the store keeps it under.
    pub(super) id: i64,
    /// What was missed.
    pub(super) missed: Missed,
    /// Whether every version committed since was read again.
    pub(super) window_read: bool,
    /// The last page of held compositions checked.
    pub(super) held_after: Option<String>,
    /// Whether every held composition was checked.
    pub(super) held_read: bool,
}

/// One open row of `feed_gap`: its number, `pruned_through`, `since`,
/// `window_read`, `held_after` and `held_read`.
type Row = (i64, i64, Option<String>, bool, Option<String>, bool);

/// The gaps of every reader, with what making up for one needs.
#[derive(Debug, Clone)]
pub struct Gaps {
    /// The state store's pool.
    pool: PgPool,
    /// The CDR the record is read from.
    cdr: CdrClient,
    /// Where an event that cannot be finished, or a decision only an operator
    /// can take, is parked.
    parking: Parking,
}

impl Gaps {
    /// Returns the gaps the state store behind `pool` keeps, made up for from
    /// `cdr`, parking through `parking`.
    #[must_use]
    pub const fn new(pool: PgPool, cdr: CdrClient, parking: Parking) -> Self {
        Self { pool, cdr, parking }
    }

    /// Returns the CDR the record is read from.
    pub(super) const fn cdr(&self) -> &CdrClient {
        &self.cdr
    }

    /// Returns where an event is parked.
    pub(super) const fn parked_in(&self) -> &Parking {
        &self.parking
    }

    /// Records `at` as an instant `reader` finished an event of `domain` at,
    /// inside the follower's transaction on `connection`; an earlier instant
    /// than the one kept changes nothing.
    pub(super) async fn handled(
        connection: &mut PgConnection,
        reader: &ReaderName,
        domain: Domain,
        at: jiff::Timestamp,
    ) -> Result<(), FeedError> {
        sqlx::query(
            "INSERT INTO reader_handled (reader, domain, committed_at) \
             VALUES ($1, $2, $3::text::timestamptz) ON CONFLICT (reader, domain) DO UPDATE SET \
             committed_at = GREATEST(reader_handled.committed_at, excluded.committed_at)",
        )
        .bind(reader.as_str())
        .bind(domain.as_str())
        .bind(at.to_string())
        .execute(connection)
        .await?;
        Ok(())
    }

    /// Returns the gap of `reader` in `domain` that reaches `pruned_through`,
    /// opened when none is open.
    ///
    /// An open gap goes on where it stopped. It is read again from its start
    /// when the CDR removed more since, or when it was done and the CDR still
    /// answers `410`, since the state store cannot tell what was committed
    /// between.
    pub(super) async fn open(
        &self,
        term: &Term,
        reader: &ReaderName,
        domain: Domain,
        pruned_through: Seq,
    ) -> Result<Gap, FeedError> {
        let through =
            i64::try_from(pruned_through.get()).map_err(|_large| FeedError::Malformed {
                reason: String::from("the 410 names a pruned_through no outbox reaches"),
                source: None,
            })?;
        let mut tx = self.pool.begin().await?;
        term.fence(&mut tx).await?;
        sqlx::query(
            "UPDATE feed_gap SET pruned_through = GREATEST(pruned_through, $3), read_to = NULL, \
             finished = '{}', window_read = false, held_after = NULL, held_read = false \
             WHERE reader = $1 AND domain = $2 AND closed_at IS NULL \
             AND (pruned_through < $3 OR (window_read AND held_read))",
        )
        .bind(reader.as_str())
        .bind(domain.as_str())
        .bind(through)
        .execute(&mut *tx)
        .await?;
        // NOTE: no specification governs this: our own design; a commit stamped before the last
        // one finished can get a later number, so the read starts a day earlier.
        sqlx::query(
            "INSERT INTO feed_gap (reader, domain, pruned_through, since) \
             VALUES ($1, $2, $3, (SELECT to_char((committed_at - interval '1 day') \
             AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') FROM reader_handled \
             WHERE reader = $1 AND domain = $2)) \
             ON CONFLICT (reader, domain) WHERE closed_at IS NULL DO NOTHING",
        )
        .bind(reader.as_str())
        .bind(domain.as_str())
        .bind(through)
        .execute(&mut *tx)
        .await?;
        let (id, through, since, window_read, held_after, held_read): Row = sqlx::query_as(
            "SELECT id, pruned_through, since, window_read, held_after, held_read FROM feed_gap \
             WHERE reader = $1 AND domain = $2 AND closed_at IS NULL",
        )
        .bind(reader.as_str())
        .bind(domain.as_str())
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Gap {
            id,
            missed: Missed {
                domain,
                pruned_through: Seq::new(through.cast_unsigned()),
                since,
            },
            window_read,
            held_after,
            held_read,
        })
    }

    /// Records under `term` that every version of the gap `id` was read again.
    pub(super) async fn window_read(&self, term: &Term, id: i64) -> Result<(), FeedError> {
        let mut tx = self.pool.begin().await?;
        term.fence(&mut tx).await?;
        sqlx::query("UPDATE feed_gap SET window_read = true WHERE id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Records inside the follower's transaction on `connection` that the held
    /// compositions of the gap `id` were checked up to `next`, or all of them
    /// without one.
    pub(super) async fn held_read(
        connection: &mut PgConnection,
        id: i64,
        next: Option<&str>,
    ) -> Result<(), FeedError> {
        sqlx::query("UPDATE feed_gap SET held_after = $2, held_read = $2 IS NULL WHERE id = $1")
            .bind(id)
            .bind(next)
            .execute(connection)
            .await?;
        Ok(())
    }

    /// Closes the gap `id` of `reader` under `term`, once the CDR took the
    /// acknowledgement, and keeps the last instant it read as handled.
    pub(super) async fn close(
        &self,
        term: &Term,
        reader: &ReaderName,
        id: i64,
    ) -> Result<(), FeedError> {
        let mut tx = self.pool.begin().await?;
        term.fence(&mut tx).await?;
        let read: (String, Option<String>) = sqlx::query_as(
            "UPDATE feed_gap SET closed_at = now() WHERE id = $1 RETURNING domain, read_to",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if let (Some(domain), Some(at)) = (Domain::parse(&read.0), &read.1) {
            Self::handled(&mut tx, reader, domain, instant(at)?).await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

/// Returns the instant the stored text `at` names.
fn instant(at: &str) -> Result<jiff::Timestamp, FeedError> {
    at.parse().map_err(|_refused| FeedError::Malformed {
        reason: String::from("a stored gap names no instant"),
        source: None,
    })
}

/// The versions committed since a gap began, read from the record as the
/// vendor-neutral source reads them, with its cursor on the gap's own row.
#[derive(Debug)]
pub(super) struct Window<'g> {
    /// The gaps.
    pub(super) gaps: &'g Gaps,
    /// The number of the gap.
    pub(super) id: i64,
}

#[async_trait::async_trait]
impl ChangeFeed for Window<'_> {
    async fn page(&self, _reader: &ReaderName, limit: PageSize) -> Result<Page, FeedError> {
        let (at, finished): (Option<String>, Vec<String>) =
            sqlx::query_as("SELECT COALESCE(read_to, since), finished FROM feed_gap WHERE id = $1")
                .bind(self.id)
                .fetch_one(&self.gaps.pool)
                .await?;
        let after = at
            .map(|text| {
                Ok::<_, FeedError>(Committed::new(
                    instant(&text)?,
                    text,
                    finished.into_iter().collect(),
                ))
            })
            .transpose()?;
        aql::page_after(&self.gaps.cdr, after, limit).await
    }

    async fn record(
        &self,
        ledger: &mut Ledger<'_>,
        _reader: &ReaderName,
        last: &Position,
    ) -> Result<(), FeedError> {
        let Position::Committed(read) = last else {
            return Err(FeedError::Foreign {
                position: last.clone(),
            });
        };
        sqlx::query("UPDATE feed_gap SET read_to = $2, finished = $3 WHERE id = $1")
            .bind(self.id)
            .bind(read.text())
            .bind(read.versions().iter().cloned().collect::<Vec<_>>())
            .execute(ledger.connection().await?)
            .await?;
        Ok(())
    }
}
