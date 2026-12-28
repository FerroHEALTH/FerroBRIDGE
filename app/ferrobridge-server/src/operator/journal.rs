// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The operator action record: every change an operator makes through the
//! operator API or `ferrobridge forget`, and every console sign-in, kept in the state
//! store.
//!
//! `operator::guard::audited!` writes each action's audit line and
//! hands it to [`note`], which records it in the journal the request runs
//! under: [`scoped`] puts the bridge's journal in reach of every route, so an
//! action is recorded where it is taken. A row carries the time, the subject
//! of the operator's token, the action, what it acted on as the fields of its
//! audit line, the reason the operator gave and the status, never a request
//! value, a clinical value or a token. A record that cannot be stored is
//! logged and the action stands; the audit line has gone out already.
//! Without a state store nothing is kept. No specification governs the
//! record: our own design.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;
use ferrobridge_operator_api::audit::{Entry, Page};
use ferrobridge_operator_api::operators::{Operator, Operators};
use ferrohealth_smart::resource::Caller;
use http::StatusCode;
use sqlx::PgPool;

tokio::task_local! {
    /// The journal of the request a route runs in, when the bridge keeps one.
    static JOURNAL: Option<Arc<Journal>>;
}

/// The most rows one read answers; an export reads as many such batches as its
/// selection takes.
pub const MOST: u32 = 10_000;

/// The record in the state store.
#[derive(Debug, Clone)]
pub struct Journal {
    /// The state store's pool.
    pool: PgPool,
}

/// What a read selects.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    /// The first instant, inclusive.
    pub from: Option<jiff::Timestamp>,
    /// The last instant, exclusive.
    pub to: Option<jiff::Timestamp>,
    /// The actor, when one.
    pub actor: Option<String>,
    /// The action, when one.
    pub action: Option<String>,
    /// How many rows the page skips.
    pub offset: u32,
    /// How many rows the page holds at most.
    pub limit: u32,
}

/// The condition of the actions a [`Filter`] selects, over its start, end,
/// actor and action as `$1` to `$4`.
macro_rules! selected {
    () => {
        "($1::timestamptz IS NULL OR at >= $1::timestamptz) \
         AND ($2::timestamptz IS NULL OR at < $2::timestamptz) \
         AND ($3::text IS NULL OR actor = $3) AND ($4::text IS NULL OR action = $4)"
    };
}

/// One action as `operator::guard::audited!` hands it over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Noted {
    /// The subject of the operator's token.
    pub actor: String,
    /// The action.
    pub action: &'static str,
    /// What it acted on, as `name=value` pairs.
    pub object: String,
    /// The reason the operator gave.
    pub reason: Option<String>,
    /// The status it was answered with.
    pub status: StatusCode,
}

impl Noted {
    /// Returns the action `action` of `actor`, answered with `status`, with
    /// no object and no reason yet.
    #[must_use]
    pub fn new(actor: &str, action: &'static str, status: StatusCode) -> Self {
        Self {
            actor: actor.to_owned(),
            action,
            object: String::new(),
            reason: None,
            status,
        }
    }

    /// Returns the action with the field `name` of its audit line: `reason`
    /// as the reason, any other as `name=value` added to the object.
    #[must_use]
    pub fn with(mut self, name: &str, value: &dyn std::fmt::Display) -> Self {
        if name == "reason" {
            self.reason = Some(value.to_string());
            return self;
        }
        if !self.object.is_empty() {
            self.object.push(' ');
        }
        self.object.push_str(name);
        self.object.push('=');
        self.object.push_str(&value.to_string());
        self
    }
}

/// A row as the store answers it.
type Row = (i64, String, String, String, String, Option<String>, i32);

/// Returns the entry of `row`.
fn entry((id, at, actor, action, object, reason, status): Row) -> Result<Entry, sqlx::Error> {
    Ok(Entry {
        id: id.cast_unsigned(),
        at,
        actor,
        action,
        object,
        reason,
        status: u16::try_from(status).map_err(|error| sqlx::Error::Decode(Box::new(error)))?,
    })
}

impl Journal {
    /// Returns the journal in `store`.
    #[must_use]
    pub fn new(store: &crate::store::Store) -> Self {
        Self {
            pool: store.pool().clone(),
        }
    }

    /// Stores `noted`.
    ///
    /// # Errors
    ///
    /// Returns [`sqlx::Error`] when the row cannot be written.
    pub async fn keep(&self, noted: &Noted) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO operator_action (actor, action, object, reason, status) \
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(&noted.actor)
        .bind(noted.action)
        .bind(&noted.object)
        .bind(noted.reason.as_deref())
        .bind(i32::from(noted.status.as_u16()))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Stores `noted`, logging a refusal.
    async fn store(&self, noted: &Noted) {
        if let Err(error) = self.keep(noted).await {
            tracing::warn!(
                action = noted.action,
                reason = %crate::indicators::reason(&error),
                "an operator action could not be kept in the record"
            );
        }
    }

    /// Returns the actions `filter` selects, newest first, its `limit` of them
    /// after its `offset`, all of them older than the action `before` when one
    /// is given.
    ///
    /// # Errors
    ///
    /// Returns [`sqlx::Error`] when the read fails or a row does not read.
    pub async fn batch(
        &self,
        filter: &Filter,
        before: Option<u64>,
    ) -> Result<Vec<Entry>, sqlx::Error> {
        let rows: Vec<Row> = sqlx::query_as(concat!(
            "SELECT id, to_char(at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'), \
             actor, action, object, reason, status FROM operator_action WHERE ",
            selected!(),
            " AND ($5::bigint IS NULL OR id < $5) ORDER BY id DESC LIMIT $6 OFFSET $7"
        ))
        .bind(filter.from.map(|from| from.to_string()))
        .bind(filter.to.map(|to| to.to_string()))
        .bind(filter.actor.as_deref())
        .bind(filter.action.as_deref())
        .bind(before.map(u64::cast_signed))
        .bind(i64::from(filter.limit.clamp(1, MOST)))
        .bind(i64::from(filter.offset))
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(entry).collect()
    }

    /// Returns the page of actions `filter` selects, newest first, with the
    /// count of the selection and the actors and actions its facets offer.
    ///
    /// # Errors
    ///
    /// Returns [`sqlx::Error`] when a read fails or a row does not read.
    pub async fn read(&self, filter: &Filter) -> Result<Page, sqlx::Error> {
        let from = filter.from.map(|from| from.to_string());
        let to = filter.to.map(|to| to.to_string());
        let actions = self.batch(filter, None).await?;
        let total: i64 = sqlx::query_scalar(concat!(
            "SELECT count(*) FROM operator_action WHERE ",
            selected!()
        ))
        .bind(from.as_deref())
        .bind(to.as_deref())
        .bind(filter.actor.as_deref())
        .bind(filter.action.as_deref())
        .fetch_one(&self.pool)
        .await?;
        // Each facet leaves its own filter out, so it keeps offering every
        // value of the rest of the selection while one is picked.
        let actors: Vec<String> = sqlx::query_scalar(concat!(
            "SELECT DISTINCT actor FROM operator_action WHERE ",
            selected!(),
            " ORDER BY actor"
        ))
        .bind(from.as_deref())
        .bind(to.as_deref())
        .bind(None::<&str>)
        .bind(filter.action.as_deref())
        .fetch_all(&self.pool)
        .await?;
        let action_names: Vec<String> = sqlx::query_scalar(concat!(
            "SELECT DISTINCT action FROM operator_action WHERE ",
            selected!(),
            " ORDER BY action"
        ))
        .bind(from.as_deref())
        .bind(to.as_deref())
        .bind(filter.actor.as_deref())
        .bind(None::<&str>)
        .fetch_all(&self.pool)
        .await?;
        Ok(Page {
            actions,
            total: total.cast_unsigned(),
            actors,
            action_names,
        })
    }

    /// Records that `caller` signed in now, with the name and the roles its
    /// token carries.
    ///
    /// # Errors
    /// Returns the database's error when the row cannot be written.
    pub async fn seen(&self, caller: &Caller) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO operator_seen (subject, name, roles, last_sign_in) \
             VALUES ($1, $2, $3, now()) \
             ON CONFLICT (subject) DO UPDATE SET name = EXCLUDED.name, \
               roles = EXCLUDED.roles, last_sign_in = EXCLUDED.last_sign_in",
        )
        .bind(caller.subject())
        .bind(caller.claim_text("name"))
        .bind(caller.roles())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Returns each operator who signed in, the most recent sign-in first.
    ///
    /// # Errors
    /// Returns the database's error when the rows cannot be read.
    pub async fn operators(&self) -> Result<Operators, sqlx::Error> {
        let rows: Vec<(String, Option<String>, Vec<String>, String)> = sqlx::query_as(
            "SELECT subject, name, roles, \
             to_char(last_sign_in AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') \
             FROM operator_seen ORDER BY last_sign_in DESC, subject LIMIT $1",
        )
        .bind(i64::from(MOST))
        .fetch_all(&self.pool)
        .await?;
        Ok(Operators {
            operators: rows
                .into_iter()
                .map(|(subject, name, roles, last_sign_in)| Operator {
                    subject,
                    name,
                    roles,
                    last_sign_in,
                })
                .collect(),
        })
    }
}

/// Records `noted` in the journal the current request runs under; nothing
/// outside a request of the operator API.
pub async fn note(noted: Noted) {
    if let Ok(Some(journal)) = JOURNAL.try_with(Clone::clone) {
        journal.store(&noted).await;
    }
}

/// Runs `request` through `next` under `journal`, so every action its route
/// takes is recorded there.
pub async fn scoped(
    State(journal): State<Option<Arc<Journal>>>,
    request: Request,
    next: Next,
) -> Response {
    JOURNAL.scope(journal, next.run(request)).await
}

/// The header line of the CSV [`csv`] writes the lines of.
pub const CSV_HEADER: &str = "at,actor,action,object,reason,status\r\n";

/// Returns the CSV lines of `actions`, one per action, every field quoted as
/// RFC 4180 §2 allows.
#[must_use]
pub fn csv(actions: &[Entry]) -> String {
    let quoted = |field: &str| format!("\"{}\"", field.replace('"', "\"\""));
    let mut text = String::new();
    for action in actions {
        let line = [
            quoted(&action.at),
            quoted(&action.actor),
            quoted(&action.action),
            quoted(&action.object),
            quoted(action.reason.as_deref().unwrap_or_default()),
            action.status.to_string(),
        ]
        .join(",");
        text.push_str(&line);
        text.push_str("\r\n");
    }
    text
}

#[cfg(test)]
impl Journal {
    /// A journal over a database no server answers.
    pub(crate) fn unreachable() -> Self {
        Self {
            pool: sqlx::postgres::PgPoolOptions::new()
                .acquire_timeout(std::time::Duration::from_millis(300))
                .connect_lazy("postgres://bridge.0.0.1:1/state?sslmode=disable")
                .expect("a lazy pool"),
        }
    }
}

#[cfg(test)]
mod tests {
    use ferrobridge_operator_api::audit::Entry;

    use http::StatusCode;

    use super::{CSV_HEADER, Noted, csv};

    #[test]
    fn a_field_named_reason_is_the_reason_and_the_others_the_object() {
        let noted = Noted::new("operator-1", "apply", StatusCode::OK)
            .with("revision", &"r-2")
            .with("reason", &"roll the unit fix out")
            .with("files", &3);
        assert_eq!("revision=r-2 files=3", noted.object);
        assert_eq!(Some("roll the unit fix out"), noted.reason.as_deref());
    }

    #[test]
    fn the_csv_quotes_each_field_and_doubles_a_quote() {
        let lines = csv(&[Entry {
            id: 7,
            at: String::from("2026-12-19T10:00:00Z"),
            actor: String::from("operator-1"),
            action: String::from("save"),
            object: String::from("file=fhirconnect/a.yml"),
            reason: Some(String::from("fix the \"unit\"")),
            status: 200,
        }]);
        let text = format!("{CSV_HEADER}{lines}");
        assert_eq!(
            "at,actor,action,object,reason,status\r\n\
             \"2026-12-19T10:00:00Z\",\"operator-1\",\"save\",\"file=fhirconnect/a.yml\",\"fix the \"\"unit\"\"\",200\r\n",
            text
        );
    }
}
