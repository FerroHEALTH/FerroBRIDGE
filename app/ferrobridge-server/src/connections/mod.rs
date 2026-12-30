// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The connections the operator API lists: every readiness indicator with
//! what it checks, and the last checks each ran.
//!
//! An indicator joins readiness through [`Checks::watch`], which wraps it so
//! every check it runs is kept, whether readiness, a probe or an operator
//! asked for it. A check the registry gives up on is kept as down when its
//! future is dropped. Only the last [`KEPT`] checks of each indicator are
//! kept, in memory, so a restart starts the history again. No specification
//! governs this: our own design (`docs/architecture.md`, "Connections").

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

pub mod calls;

use ferrobridge_operator_api::connections::{
    Check, Connection, ConnectionDetail, Connections, Direction, Kind, State,
};
use ferrohealth_health::registry::{CHECK_TIMEOUT, HealthIndicator, Outcome};

/// How many checks of each indicator are kept.
pub const KEPT: usize = 6;

/// What an indicator checks, as the connections list names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct About {
    /// What it reaches.
    pub kind: Kind,
    /// Where it is, with no userinfo, query or secret.
    pub address: Option<String>,
    /// Which way records move over it.
    pub direction: Direction,
    /// The section of the running configuration that describes it.
    pub section: &'static str,
}

impl About {
    /// What the CDR probe over `client` checks.
    #[must_use]
    pub fn cdr(client: &crate::cdr::CdrClient) -> Self {
        Self {
            kind: Kind::Cdr,
            address: address(client.base_url().as_str()),
            direction: Direction::ReadWrite,
            section: "cdr",
        }
    }

    /// What the terminology server probe over `client` checks.
    #[must_use]
    pub fn terminology(client: &ferrobridge_term::client::Client) -> Self {
        Self {
            kind: Kind::Terminology,
            address: address(client.config().base_url.as_str()),
            direction: Direction::Lookup,
            section: "terminology",
        }
    }

    /// What the probe of the CDM database at `url` checks.
    #[must_use]
    pub fn cdm(url: &str) -> Self {
        Self {
            kind: Kind::OmopDatabase,
            address: address(url),
            direction: Direction::Out,
            section: "cdm",
        }
    }

    /// What the state store probe checks.
    #[must_use]
    pub const fn state_store() -> Self {
        Self {
            kind: Kind::StateStore,
            address: None,
            direction: Direction::ReadWrite,
            section: "state",
        }
    }

    /// What a change-feed consumer reading `source` checks: the CDR at
    /// `cdr` for the AQL source, the outbox feed's root for the reference
    /// CDR's.
    #[must_use]
    pub fn change_feed(source: &crate::change_feed::Source, cdr: Option<&url::Url>) -> Self {
        let feed = match source {
            crate::change_feed::Source::Aql { .. } => cdr,
            crate::change_feed::Source::FerroEhr { root } => Some(root),
        };
        Self {
            kind: Kind::ChangeFeed,
            address: feed.and_then(|url| address(url.as_str())),
            direction: Direction::In,
            section: "change_feed",
        }
    }

    /// What a listener HL7 v2 senders connect to on `listen` checks.
    #[must_use]
    pub fn hl7v2_listener(listen: &str) -> Self {
        Self {
            kind: Kind::Hl7v2Listener,
            address: Some(format!("mllp://{listen}")),
            direction: Direction::In,
            section: "hl7v2",
        }
    }

    /// What the probe of an identity source without a patient search checks.
    #[must_use]
    pub fn patient_index(source: &crate::identity_source::IdentitySource) -> Self {
        Self {
            kind: Kind::PatientIndex,
            address: address(source.patient_search_base()),
            direction: Direction::ReadWrite,
            section: "identity_source",
        }
    }

    /// What the FHIR facade's identity store probe checks.
    #[must_use]
    pub const fn identity_store() -> Self {
        Self {
            kind: Kind::IdentityStore,
            address: None,
            direction: Direction::ReadWrite,
            section: "facade",
        }
    }
}

/// Every watched indicator with its last checks.
#[derive(Debug, Default)]
pub struct Checks {
    /// The indicators by name.
    watched: Mutex<BTreeMap<&'static str, Watched>>,
}

/// One watched indicator.
#[derive(Debug)]
struct Watched {
    /// What it checks.
    about: About,
    /// The wrapped indicator, which keeps each check it runs.
    indicator: Arc<dyn HealthIndicator>,
    /// The last checks, the newest first.
    kept: VecDeque<Check>,
}

impl Checks {
    /// Returns `indicator` wrapped so each check it runs is kept under its
    /// name, with `about` as what it checks.
    ///
    /// A second indicator under one name takes the first one's place.
    pub fn watch(
        self: &Arc<Self>,
        about: About,
        indicator: Arc<dyn HealthIndicator>,
    ) -> Arc<dyn HealthIndicator> {
        let kept: Arc<dyn HealthIndicator> = Arc::new(Keeping {
            checks: Arc::clone(self),
            inner: indicator,
        });
        self.lock().insert(
            kept.name(),
            Watched {
                about,
                indicator: Arc::clone(&kept),
                kept: VecDeque::with_capacity(KEPT),
            },
        );
        kept
    }

    /// Returns every connection with its last check, in the order of their
    /// ids, each used by the lanes `lanes` names for it.
    pub fn list(&self, lanes: &dyn Fn(&str, Kind) -> Vec<String>) -> Vec<Connection> {
        self.lock()
            .iter()
            .map(|(name, watched)| watched.connection(name, lanes))
            .collect()
    }

    /// Returns the connection `id` with its last checks; `None` for an id
    /// no indicator carries.
    pub fn detail(
        &self,
        id: &str,
        lanes: &dyn Fn(&str, Kind) -> Vec<String>,
    ) -> Option<ConnectionDetail> {
        let watched = self.lock();
        let (name, entry) = watched.get_key_value(id)?;
        Some(ConnectionDetail {
            connection: entry.connection(name, lanes),
            checks: entry.kept.iter().cloned().collect(),
            calls: Vec::new(),
        })
    }

    /// Runs the check of `id` now and keeps it; `None` for an id no
    /// indicator carries.
    pub async fn check(&self, id: &str) -> Option<Check> {
        let indicator = self
            .lock()
            .get(id)
            .map(|watched| Arc::clone(&watched.indicator))?;
        let name = indicator.name();
        // NOTE: a check that does not answer in time is dropped here, and its
        // guard keeps it as down, as the registry's own timeout does.
        let _outcome = tokio::time::timeout(CHECK_TIMEOUT, indicator.check()).await;
        self.lock()
            .get(name)
            .and_then(|watched| watched.kept.front().cloned())
    }

    /// Returns the names of every watched indicator, in order.
    pub fn names(&self) -> Vec<&'static str> {
        self.lock().keys().copied().collect()
    }

    /// Returns each indicator whose newest `in_a_row` checks were all down,
    /// with `true`, and each whose newest check was not down, with `false`,
    /// in the order of their names; an indicator with fewer checks than
    /// that and none up is left out.
    pub fn outages(&self, in_a_row: usize) -> Vec<(&'static str, bool)> {
        self.lock()
            .iter()
            .filter_map(|(name, watched)| {
                let newest = watched.kept.front()?;
                if newest.state != State::Down {
                    return Some((*name, false));
                }
                let down = watched.kept.len() >= in_a_row
                    && watched
                        .kept
                        .iter()
                        .take(in_a_row)
                        .all(|check| check.state == State::Down);
                down.then_some((*name, true))
            })
            .collect()
    }

    /// Keeps `check` as the newest of `name`, dropping the oldest past
    /// [`KEPT`].
    fn keep(&self, name: &str, check: Check) {
        if let Some(watched) = self.lock().get_mut(name) {
            watched.kept.push_front(check);
            watched.kept.truncate(KEPT);
        }
    }

    /// Locks the indicators; a poisoned lock still holds whole entries, since
    /// every change is one insert or one push and truncate.
    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<&'static str, Watched>> {
        self.watched.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Watched {
    /// Returns the connection this indicator checks, named `name`.
    fn connection(&self, name: &str, lanes: &dyn Fn(&str, Kind) -> Vec<String>) -> Connection {
        Connection {
            id: name.to_owned(),
            kind: self.about.kind,
            address: self.about.address.clone(),
            direction: self.about.direction,
            lanes: lanes(name, self.about.kind),
            section: self.about.section.to_owned(),
            checked: self.kept.front().cloned(),
        }
    }
}

/// An indicator that keeps each check it runs.
#[derive(Debug)]
struct Keeping {
    /// Where the checks are kept.
    checks: Arc<Checks>,
    /// The indicator.
    inner: Arc<dyn HealthIndicator>,
}

impl HealthIndicator for Keeping {
    fn name(&self) -> &'static str {
        self.inner.name()
    }

    fn check(&self) -> ferrohealth_health::registry::Check<'_> {
        Box::pin(async move {
            let mut running = Running {
                checks: &self.checks,
                name: self.inner.name(),
                at: jiff::Timestamp::now(),
                started: Instant::now(),
                outcome: None,
            };
            let outcome = self.inner.check().await;
            running.outcome = Some(outcome.clone());
            outcome
        })
    }
}

/// A check under way, kept when it is dropped: with its outcome once it
/// answered, as down when it was given up on.
struct Running<'c> {
    /// Where it is kept.
    checks: &'c Checks,
    /// The indicator's name.
    name: &'static str,
    /// When it started.
    at: jiff::Timestamp,
    /// When it started, for its latency.
    started: Instant,
    /// What it found, once it answered.
    outcome: Option<Outcome>,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        let latency = self.started.elapsed();
        let (state, detail) = match self.outcome.take() {
            Some(outcome) => (
                match outcome.state() {
                    ferrohealth_health::document::State::Up => State::Up,
                    ferrohealth_health::document::State::Degraded => State::Degraded,
                    ferrohealth_health::document::State::Down => State::Down,
                },
                outcome.detail().map(str::to_owned),
            ),
            None => (
                State::Down,
                Some(String::from("the check did not answer in time")),
            ),
        };
        self.checks.keep(
            self.name,
            Check {
                at: self.at.to_string(),
                state,
                latency_ms: u64::try_from(latency.as_millis()).unwrap_or(u64::MAX),
                detail,
            },
        );
    }
}

/// The connections the operator API answers: the checks, and the lanes
/// that use each kind of connection.
#[derive(Debug, Clone)]
pub struct Listing {
    /// The checks.
    checks: Arc<Checks>,
    /// Today's calls to the CDR and the terminology server.
    calls: Arc<calls::Calls>,
    /// The lanes that reach the CDR, the terminology server and the CDM
    /// database, by the names `GET /health/info` gives them.
    reaching: BTreeMap<Kind, Vec<String>>,
}

impl Listing {
    /// Returns the connections `checks` keeps, with the `calls` counted to
    /// them, used by the `lanes` the boot summary reported.
    #[must_use]
    pub fn new(
        checks: Arc<Checks>,
        calls: Arc<calls::Calls>,
        lanes: &[crate::startup::Lane],
    ) -> Self {
        let reaching = |reaches: fn(&crate::startup::Lane) -> bool| -> Vec<String> {
            lanes
                .iter()
                .filter(|lane| lane.enabled && reaches(lane))
                .map(|lane| lane.name.to_owned())
                .collect()
        };
        Self {
            reaching: BTreeMap::from([
                (Kind::Cdr, reaching(|lane| lane.cdr_host.is_some())),
                (
                    Kind::Terminology,
                    reaching(|lane| lane.terminology_host.is_some()),
                ),
                (Kind::OmopDatabase, reaching(|lane| lane.cdm_host.is_some())),
            ]),
            checks,
            calls,
        }
    }

    /// Returns every connection with its last check, in the order of their
    /// ids.
    #[must_use]
    pub fn list(&self) -> Connections {
        Connections {
            connections: self.checks.list(&|id, kind| self.lanes(id, kind)),
        }
    }

    /// Returns the connection `id` with its last checks and today's calls;
    /// `None` for an id no indicator carries.
    #[must_use]
    pub fn detail(&self, id: &str) -> Option<ConnectionDetail> {
        let mut detail = self
            .checks
            .detail(id, &|name, kind| self.lanes(name, kind))?;
        detail.calls = self.calls.today(id, &jiff::Timestamp::now());
        Some(detail)
    }

    /// Runs the check of `id` now, keeps it and answers the connection with
    /// its last checks; `None` for an id no indicator carries.
    pub async fn check(&self, id: &str) -> Option<ConnectionDetail> {
        self.checks.check(id).await?;
        self.detail(id)
    }

    /// Runs every check at once, keeps each and answers every connection.
    pub async fn check_all(&self) -> Connections {
        let names = self.checks.names();
        let _checked =
            futures_util::future::join_all(names.iter().map(|name| self.checks.check(name))).await;
        self.list()
    }

    /// Returns the lanes that use the connection `id` of `kind`.
    fn lanes(&self, id: &str, kind: Kind) -> Vec<String> {
        match kind {
            Kind::Cdr | Kind::Terminology | Kind::OmopDatabase => {
                self.reaching.get(&kind).cloned().unwrap_or_default()
            }
            Kind::ChangeFeed => vec![id.to_owned()],
            Kind::Hl7v2Listener => vec![String::from("hl7v2")],
            Kind::IdentityStore | Kind::PatientIndex => vec![String::from("facade")],
            Kind::StateStore => Vec::new(),
        }
    }
}

/// Returns `url` with no userinfo, query or fragment; `None` for a value
/// that is not a URL.
#[must_use]
pub fn address(url: &str) -> Option<String> {
    let mut url = url::Url::parse(url).ok()?;
    // NOTE: setting an empty username and no password only fails for a URL
    // that cannot carry them, which then carries none to strip.
    let _stripped = url.set_username("");
    let _no_password = url.set_password(None);
    url.set_query(None);
    url.set_fragment(None);
    Some(url.to_string())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ferrobridge_operator_api::connections::{Direction, Kind, State};
    use ferrohealth_health::registry::{Check, HealthIndicator, Outcome};

    use super::{About, Checks, KEPT, address};

    #[derive(Debug)]
    struct Fixed(&'static str, Outcome);

    impl HealthIndicator for Fixed {
        fn name(&self) -> &'static str {
            self.0
        }

        fn check(&self) -> Check<'_> {
            Box::pin(std::future::ready(self.1.clone()))
        }
    }

    #[derive(Debug)]
    struct Never;

    impl HealthIndicator for Never {
        fn name(&self) -> &'static str {
            "never"
        }

        fn check(&self) -> Check<'_> {
            Box::pin(std::future::pending())
        }
    }

    fn about() -> About {
        About {
            kind: Kind::Cdr,
            address: None,
            direction: Direction::ReadWrite,
            section: "cdr",
        }
    }

    fn no_lanes(_name: &str, _kind: Kind) -> Vec<String> {
        Vec::new()
    }

    #[tokio::test]
    async fn every_check_is_kept_the_newest_first_up_to_the_bound() {
        let checks = Arc::new(Checks::default());
        let watched = checks.watch(about(), Arc::new(Fixed("cdr", Outcome::degraded("slow"))));
        for _ in 0..=KEPT {
            let _outcome = watched.check().await;
        }
        let detail = checks
            .detail("cdr", &no_lanes)
            .expect("the indicator is watched");
        assert_eq!(KEPT, detail.checks.len());
        assert_eq!(
            Some((State::Degraded, Some("slow"))),
            detail
                .connection
                .checked
                .as_ref()
                .map(|check| (check.state, check.detail.as_deref())),
        );
    }

    #[tokio::test]
    async fn an_outage_is_the_newest_checks_down_in_a_row_and_an_up_check_ends_it() {
        let checks = Arc::new(Checks::default());
        let down = checks.watch(about(), Arc::new(Fixed("cdr", Outcome::down("refused"))));
        let up = checks.watch(about(), Arc::new(Fixed("terminology", Outcome::up())));
        let _up = up.check().await;
        for _ in 0..2 {
            let _down = down.check().await;
        }
        assert_eq!(vec![("terminology", false)], checks.outages(3));
        let _down = down.check().await;
        assert_eq!(
            vec![("cdr", true), ("terminology", false)],
            checks.outages(3)
        );
    }

    #[tokio::test]
    async fn a_check_given_up_on_is_kept_as_down() {
        let checks = Arc::new(Checks::default());
        let _watched = checks.watch(about(), Arc::new(Never));
        tokio::time::pause();
        let check = checks
            .check("never")
            .await
            .expect("the indicator is watched");
        assert_eq!(State::Down, check.state);
    }

    #[tokio::test]
    async fn an_unknown_id_is_none() {
        let checks = Arc::new(Checks::default());
        assert!(checks.check("cdr").await.is_none());
        assert!(checks.detail("cdr", &no_lanes).is_none());
    }

    #[test]
    fn an_address_loses_its_userinfo_and_query() {
        assert_eq!(
            Some(String::from("postgresql://omop.example:5432/cdm")),
            address("postgresql://bridge:secret@omop.example:5432/cdm?sslmode=verify-full"),
        );
    }
}
