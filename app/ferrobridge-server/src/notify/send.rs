// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Delivering one message to the destinations a `notifications` document
//! names: one `POST` of the message as JSON to the webhook, and one plain
//! text mail to every address through the configured server.
//!
//! A webhook delivered the message when it answers a `2xx` within
//! [`TIMEOUT`]; a redirect is not followed. A mail was delivered when the
//! server accepted it. A failure is reported by its kind and status alone,
//! never by the webhook's URL or the server's answer. No specification
//! governs the delivery: our own design.

use std::time::Duration;

use ferrobridge_operator_api::registers::Notifications;
use http::StatusCode;
use lettre::AsyncTransport as _;
use secrecy::ExposeSecret as _;

use super::{Message, Notifier, Smtp, SmtpTls};
use crate::settings::notifications::webhook_url;

/// How long one delivery may take.
pub const TIMEOUT: Duration = Duration::from_secs(10);

/// What happened to one message at each destination.
#[derive(Debug, Default)]
pub struct Delivered {
    /// The webhook's outcome, when one is named.
    pub webhook: Option<Result<(), Failed>>,
    /// The mail's outcome, when an address is named.
    pub email: Option<Result<(), Failed>>,
}

impl Delivered {
    /// Returns whether every destination named took the message.
    #[must_use]
    pub fn everywhere(&self) -> bool {
        [&self.webhook, &self.email]
            .into_iter()
            .flatten()
            .all(Result::is_ok)
    }
}

/// Why a destination did not take a message.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Failed {
    /// The webhook answered a status other than `2xx`.
    #[error("the webhook answered {0}")]
    Status(StatusCode),
    /// The webhook could not be reached, or did not answer in time.
    #[error("the webhook could not be reached")]
    Unreachable(#[source] reqwest::Error),
    /// The webhook is no URL the register admits.
    #[error("the webhook is no URL the register admits")]
    BadUrl,
    /// No mail server is configured, so no address can be mailed.
    #[error("no mail server is configured")]
    NoServer,
    /// A mail could not be written, or the server refused or failed it.
    #[error("the mail server did not take the message")]
    Mail(#[source] Box<dyn std::error::Error + Send + Sync>),
}

impl Notifier {
    /// Sends `message` to every destination `notifications` names.
    pub(super) async fn send(&self, notifications: &Notifications, message: &Message) -> Delivered {
        let webhook = match notifications.webhook.as_deref() {
            Some(webhook) => Some(self.post(webhook, message).await),
            None => None,
        };
        let email = if notifications.email.is_empty() {
            None
        } else {
            Some(match self.smtp.as_ref() {
                Some(smtp) => mail(smtp, &notifications.email, message).await,
                None => Err(Failed::NoServer),
            })
        };
        for (destination, outcome) in [("webhook", &webhook), ("email", &email)] {
            if let Some(Err(failed)) = outcome {
                tracing::warn!(
                    event = message.event,
                    destination,
                    error = ferrohealth_server::run::chain(failed),
                    "a notification was not delivered"
                );
            }
        }
        Delivered { webhook, email }
    }

    /// Posts `message` as JSON to `webhook`.
    async fn post(&self, webhook: &str, message: &Message) -> Result<(), Failed> {
        let url = webhook_url(webhook).map_err(|_refused| Failed::BadUrl)?;
        let answer = self
            .http
            .post(url)
            .json(message)
            .send()
            .await
            .map_err(|error| Failed::Unreachable(error.without_url()))?;
        let status = answer.status();
        if status.is_success() {
            Ok(())
        } else {
            Err(Failed::Status(status))
        }
    }
}

/// Mails `message` to `to` through `smtp`.
async fn mail(smtp: &Smtp, to: &[String], message: &Message) -> Result<(), Failed> {
    let boxed = |error: Box<dyn std::error::Error + Send + Sync>| Failed::Mail(error);
    let mut builder = lettre::Message::builder()
        .from(smtp.from.clone())
        .subject(format!("{}: {}", message.bridge, message.summary));
    for address in to {
        let address: lettre::Address = address.parse().map_err(|error| boxed(Box::new(error)))?;
        builder = builder.to(lettre::message::Mailbox::new(None, address));
    }
    let mail = builder
        .body(text(message))
        .map_err(|error| boxed(Box::new(error)))?;
    let relay = match smtp.tls {
        SmtpTls::Implicit => {
            lettre::AsyncSmtpTransport::<lettre::Tokio1Executor>::relay(&smtp.host)
        }
        SmtpTls::StartTls => {
            lettre::AsyncSmtpTransport::<lettre::Tokio1Executor>::starttls_relay(&smtp.host)
        }
    }
    .map_err(|error| boxed(Box::new(error)))?
    .port(smtp.port)
    .timeout(Some(TIMEOUT));
    let relay = match smtp.credentials.as_ref() {
        Some((user, password)) => {
            relay.credentials(lettre::transport::smtp::authentication::Credentials::new(
                user.clone(),
                password.expose_secret().to_owned(),
            ))
        }
        None => relay,
    };
    relay
        .build()
        .send(mail)
        .await
        .map(|_answer| ())
        .map_err(|error| boxed(Box::new(error)))
}

/// Returns the plain text of `message`: its summary, then one `name: value`
/// line per fact.
#[must_use]
pub fn text(message: &Message) -> String {
    let mut text = format!(
        "{}\n\nBridge: {}\nEvent: {}\nAt: {}\n",
        message.summary, message.bridge, message.event, message.at
    );
    for (name, value) in &message.facts {
        text.push_str(name);
        text.push_str(": ");
        text.push_str(value);
        text.push('\n');
    }
    text
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use http::StatusCode;
    use wiremock::matchers::{body_partial_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::{Delivered, Failed, text};
    use crate::notify::{Message, Notifier};
    use crate::settings::Registers;
    use ferrobridge_operator_api::registers::Notifications;

    #[test]
    fn the_text_is_the_summary_then_every_fact_by_name() {
        let message = Message {
            event: "parked",
            bridge: String::from("Acme Hospital"),
            at: String::from("2026-12-19T10:00:00Z"),
            summary: String::from(
                "An event of the change-feed lane was parked after its last try.",
            ),
            facts: BTreeMap::from([
                ("failure", String::from("12")),
                ("lane", String::from("change-feed")),
            ]),
        };
        assert_eq!(
            "An event of the change-feed lane was parked after its last try.\n\n\
             Bridge: Acme Hospital\nEvent: parked\nAt: 2026-12-19T10:00:00Z\n\
             failure: 12\nlane: change-feed\n",
            text(&message)
        );
    }

    /// Returns a notifier over a state store no server answers, mailing
    /// through no server.
    fn notifier() -> Notifier {
        Notifier {
            smtp: None,
            registers: Arc::new(Registers::unreachable()),
            http: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("a client"),
            pool: sqlx::postgres::PgPoolOptions::new()
                .connect_lazy("postgres://bridge@127.0.0.1:1/state?sslmode=disable")
                .expect("a lazy pool"),
            checks: Arc::default(),
            kept: None,
        }
    }

    #[tokio::test]
    async fn the_test_message_reaches_the_webhook_with_no_clinical_value() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/hook"))
            .and(body_partial_json(BTreeMap::from([
                ("event", "test"),
                ("bridge", "FerroBRIDGE"),
                ("summary", "A test message from the bridge's notifier."),
            ])))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount(&server)
            .await;
        let notifications = Notifications {
            webhook: Some(format!("{}/hook", server.uri())),
            ..Notifications::default()
        };
        let delivered = notifier().test(&notifications).await;
        assert!(matches!(delivered.webhook, Some(Ok(()))), "{delivered:?}");
        assert!(delivered.email.is_none());
        let received = server.received_requests().await.expect("recorded");
        let body: BTreeMap<String, String> =
            serde_json::from_slice(&received.first().expect("one request").body).expect("JSON");
        let keys: std::collections::BTreeSet<&str> = body.keys().map(String::as_str).collect();
        assert_eq!(
            std::collections::BTreeSet::from(["at", "bridge", "event", "summary"]),
            keys
        );
    }

    #[tokio::test]
    async fn a_webhook_answering_500_is_a_failed_delivery_by_its_status() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&server)
            .await;
        let notifications = Notifications {
            webhook: Some(format!("{}/hook", server.uri())),
            ..Notifications::default()
        };
        let delivered = notifier().test(&notifications).await;
        assert!(
            matches!(
                delivered.webhook,
                Some(Err(Failed::Status(status))) if status == StatusCode::INTERNAL_SERVER_ERROR
            ),
            "{delivered:?}"
        );
    }

    #[tokio::test]
    async fn a_redirect_is_not_followed_and_fails_the_delivery() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(307).insert_header("location", "/elsewhere"))
            .mount(&server)
            .await;
        let notifications = Notifications {
            webhook: Some(format!("{}/hook", server.uri())),
            ..Notifications::default()
        };
        let delivered = notifier().test(&notifications).await;
        assert!(
            matches!(
                delivered.webhook,
                Some(Err(Failed::Status(status))) if status == StatusCode::TEMPORARY_REDIRECT
            ),
            "{delivered:?}"
        );
    }

    #[tokio::test]
    async fn an_address_with_no_mail_server_is_a_failed_delivery() {
        let notifications = Notifications {
            email: vec![String::from("ops@example.org")],
            ..Notifications::default()
        };
        let delivered = notifier().test(&notifications).await;
        assert!(
            matches!(delivered.email, Some(Err(Failed::NoServer))),
            "{delivered:?}"
        );
    }

    #[test]
    fn a_message_is_delivered_only_when_every_destination_took_it() {
        assert!(Delivered::default().everywhere());
        let half = Delivered {
            webhook: Some(Ok(())),
            email: Some(Err(Failed::NoServer)),
        };
        assert!(!half.everywhere());
    }
}
