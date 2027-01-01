// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The notifier: the events the `notifications` register turns on, mailed
//! and posted to the destinations it names.
//!
//! One replica at a time leads the notifier lane ([`LANE`]) and, every
//! [`EVERY`], reads what happened ([`watch`]): records a mapping refused
//! beyond [`REFUSALS_IN_AN_HOUR`] within an hour, each change-feed event or
//! inbound item parked after its last try, each OMOP ETL run that ended with
//! refusals, each connection whose last [`DOWN_IN_A_ROW`] checks
//! failed, and each refused message after which a withdrawn result can still
//! stand. A message names its event, the bridge, counts, lanes and ids,
//! never a clinical value. A message reaches every destination before it is
//! recorded as sent, so one a destination refused is sent again on the next
//! pass, to every destination. No specification governs notifications: our
//! own design.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use ferrobridge_operator_api::registers::Notifications;
use secrecy::SecretString;

use crate::settings::general::Switches;
use crate::settings::{Register, Registers};

pub mod send;
pub mod watch;

/// How many records a mapping refuses within an hour before the event is
/// sent, at most once an hour.
pub const REFUSALS_IN_AN_HOUR: i64 = 10;

/// How many checks of a connection in a row fail before the event is sent,
/// once per outage.
pub const DOWN_IN_A_ROW: usize = 3;

/// How often the leading replica reads what happened.
pub const EVERY: Duration = Duration::from_secs(30);

/// The lane the notifier leads, one replica at a time.
pub const LANE: &str = "notifier";

/// How long a claim of [`LANE`] holds before it is renewed.
const LEASE: Duration = Duration::from_secs(90);

/// The notifier's part of the configuration file, `[notifications]`.
#[derive(Debug, Clone, Default)]
pub struct Settings {
    /// The mail server, when one is configured.
    pub smtp: Option<Smtp>,
}

/// The mail server a message is mailed through, `[notifications.smtp]`.
#[derive(Debug, Clone)]
pub struct Smtp {
    /// The server's host name.
    pub host: String,
    /// The server's port.
    pub port: u16,
    /// How the connection is secured.
    pub tls: SmtpTls,
    /// The sender every message names.
    pub from: lettre::message::Mailbox,
    /// The user name and password the server takes, when it asks for them.
    pub credentials: Option<(String, SecretString)>,
}

/// How the connection to the mail server is secured; never in the clear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmtpTls {
    /// TLS from the first byte (RFC 8314 §3.3), port 465 by convention.
    Implicit,
    /// `STARTTLS` before anything else is sent, refusing a server that does
    /// not offer it (RFC 3207), port 587 by convention.
    StartTls,
}

/// An event a message reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Event {
    /// A mapping refused more records within an hour than the bound.
    MappingRefusals,
    /// An event or an item was parked after its last try.
    Parked,
    /// An OMOP ETL run ended with refusals.
    RunRefusals,
    /// A connection failed its last checks in a row.
    ConnectionDown,
    /// A message was refused after which a result that its laboratory withdrew can still stand
    /// in the record.
    WithdrawalRefused,
    /// An operator asked for a test message.
    Test,
}

impl Event {
    /// Returns the name a message and the sent record carry.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::MappingRefusals => "mapping-refusals",
            Self::Parked => "parked",
            Self::RunRefusals => "run-refusals",
            Self::ConnectionDown => "connection-down",
            Self::WithdrawalRefused => "withdrawal-refused",
            Self::Test => "test",
        }
    }

    /// Returns whether `notifications` sends the event; a test is always
    /// sent.
    #[must_use]
    pub const fn is_on(self, notifications: &Notifications) -> bool {
        let events = notifications.events;
        match self {
            Self::MappingRefusals => events.mapping_refusals,
            Self::Parked => events.parked,
            Self::RunRefusals => events.run_refusals,
            Self::ConnectionDown => events.connection_down,
            Self::WithdrawalRefused => events.withdrawal_refused,
            Self::Test => true,
        }
    }
}

/// One message: its event, the bridge it comes from, when, one sentence,
/// and the counts and ids it names.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Message {
    /// The event.
    pub event: &'static str,
    /// The name the bridge is shown by.
    pub bridge: String,
    /// When the message was written, RFC 3339 UTC.
    pub at: String,
    /// What happened, in one sentence of counts and ids.
    pub summary: String,
    /// The lane, the counts and the ids, by name.
    #[serde(flatten)]
    pub facts: BTreeMap<&'static str, String>,
}

/// The notifier of one replica.
#[derive(Debug)]
pub struct Notifier {
    /// The mail server, when one is configured.
    smtp: Option<Smtp>,
    /// The `notifications` register and the display name.
    registers: Arc<Registers>,
    /// The client every webhook is posted with.
    http: reqwest::Client,
    /// The state store's pool, which holds the failures and what was sent.
    pool: sqlx::PgPool,
    /// The connections' last checks.
    checks: Arc<crate::connections::Checks>,
    /// How long the intake keeps the record of a message that waits for a person.
    kept: Option<Duration>,
}

/// Why the notifier could not be built.
#[derive(Debug, thiserror::Error)]
#[error("the notifier's HTTP client could not be built")]
pub struct BuildError(#[source] reqwest::Error);

impl Notifier {
    /// Returns the notifier over `store`, reading `registers`, mailing
    /// through `settings`' server and watching `checks`.
    ///
    /// # Errors
    ///
    /// Returns [`BuildError`] when the HTTP client cannot be built.
    pub fn new(
        settings: &Settings,
        store: &crate::store::Store,
        registers: Arc<Registers>,
        checks: Arc<crate::connections::Checks>,
    ) -> Result<Self, BuildError> {
        let http = reqwest::Client::builder()
            .timeout(send::TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(BuildError)?;
        Ok(Self {
            smtp: settings.smtp.clone(),
            registers,
            http,
            pool: store.pool().clone(),
            checks,
            kept: None,
        })
    }

    /// Returns this notifier over an intake that keeps the record of a message that waits for a
    /// person as long as `kept`, `None` without an intake.
    #[must_use]
    pub fn with_kept(self, kept: Option<Duration>) -> Self {
        Self { kept, ..self }
    }

    /// Returns a message of `event` with `summary` and `facts`, from the
    /// bridge as the `general` register names it.
    async fn message(
        &self,
        event: Event,
        summary: String,
        facts: BTreeMap<&'static str, String>,
    ) -> Message {
        Message {
            event: event.name(),
            bridge: Switches::new(Arc::clone(&self.registers))
                .display_name()
                .await,
            at: jiff::Timestamp::now()
                .strftime("%Y-%m-%dT%H:%M:%SZ")
                .to_string(),
            summary,
            facts,
        }
    }

    /// Returns the `notifications` register in force.
    ///
    /// # Errors
    ///
    /// Returns the register's error when it cannot be read.
    pub async fn notifications(&self) -> Result<Notifications, crate::settings::RegisterError> {
        let version = self.registers.current(Register::Notifications).await?;
        crate::settings::notifications::checked(&version.document)
    }

    /// Sends a test message to every destination of `notifications` now.
    pub async fn test(&self, notifications: &Notifications) -> send::Delivered {
        let message = self
            .message(
                Event::Test,
                String::from("A test message from the bridge's notifier."),
                BTreeMap::new(),
            )
            .await;
        self.send(notifications, &message).await
    }

    /// Spawns the notifier lane over `store`'s lease, a pass every
    /// [`EVERY`] while this replica leads it, until `stop` reads `true`.
    ///
    /// # Errors
    ///
    /// Returns the lease's error for a lane name it refuses.
    pub fn spawn(
        self: &Arc<Self>,
        store: &crate::store::Store,
        stop: &tokio::sync::watch::Receiver<bool>,
    ) -> Result<tokio::task::JoinHandle<()>, crate::store::lease::LeaseError> {
        let lease = store.lease(crate::store::lease::Lane::new(LANE)?, LEASE);
        let notifier = Arc::clone(self);
        Ok(crate::store::lease::spawn_led(
            lease,
            EVERY,
            LANE,
            stop,
            move |_term| {
                let notifier = Arc::clone(&notifier);
                async move {
                    notifier.pass().await;
                    crate::store::lease::Kept::Held
                }
            },
        ))
    }
}
