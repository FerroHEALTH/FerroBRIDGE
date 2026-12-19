// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The notifier's test on the operator API.
//!
//! `POST /operator/notifications/test` sends a test message to every
//! destination the `notifications` register names, now, and answers which
//! took it. A register that names no destination is `409`
//! (`not-configured`); a destination that did not take the message is `502`
//! (`notification-failed`), naming the destination and the kind of
//! failure, never the webhook's URL or the server's answer. The test is
//! audited. No specification governs the operator surface: our own design.

use std::sync::Arc;

use axum::Router;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use ferrobridge_operator_api::notifications::{Destination, TestSent};
use ferrohealth_smart::resource::Access;
use http::StatusCode;

use super::guard::audited;
use super::lane::Lane;
use super::refused::Refused;
use super::save::subject_of;
use crate::notify::Notifier;
use crate::notify::send::Delivered;
use crate::problem::Kind;

/// Returns the notifier's routes over `notifier`, when the bridge keeps
/// one, guarded by `smart`'s operator scope.
pub fn routes(notifier: Option<Arc<Notifier>>, smart: &crate::smart::Smart) -> Router {
    Router::new()
        .route("/operator/notifications/test", post(test))
        .with_state(notifier)
        .route_layer(crate::operator::guard::layer(smart))
}

/// `POST /operator/notifications/test`: sends the test message.
async fn test(Lane(notifier): Lane<Notifier>, access: Access) -> Result<Response, Refused> {
    let notifications = notifier.notifications().await.map_err(|error| {
        tracing::warn!(
            reason = %crate::indicators::reason(&error),
            "the notifications register could not be read"
        );
        Refused::Problem(
            Kind::RegistersUnavailable,
            "the notifications register could not be read",
        )
    })?;
    if notifications.webhook.is_none() && notifications.email.is_empty() {
        return Err(Refused::Problem(
            Kind::NotConfigured,
            "the notifications register names no webhook and no email address",
        ));
    }
    let delivered = notifier.test(&notifications).await;
    let answer = answered(&delivered);
    let status = match &answer {
        Ok(_) => StatusCode::OK,
        Err(_) => StatusCode::BAD_GATEWAY,
    };
    audited!(subject_of(&access), "notifications-test", status).await;
    answer.map(|sent| axum::Json(sent).into_response())
}

/// Returns the answer of `delivered`: every destination, or the refusal
/// naming each one that did not take the message.
fn answered(delivered: &Delivered) -> Result<TestSent, Refused> {
    let mut destinations = Vec::new();
    let mut failed = Vec::new();
    for (destination, outcome) in [
        (Destination::Webhook, &delivered.webhook),
        (Destination::Email, &delivered.email),
    ] {
        match outcome {
            Some(Ok(())) => destinations.push(destination),
            Some(Err(failure)) => failed.push(format!(
                "{}: {failure}",
                match destination {
                    Destination::Webhook => "webhook",
                    Destination::Email => "email",
                }
            )),
            None => {}
        }
    }
    if failed.is_empty() {
        Ok(TestSent { destinations })
    } else {
        Err(Refused::Detailed(
            Kind::NotificationFailed,
            format!("the test message was not delivered: {}", failed.join("; ")),
        ))
    }
}

#[cfg(test)]
mod tests {
    use ferrobridge_operator_api::notifications::Destination;
    use http::StatusCode;

    use super::answered;
    use crate::notify::send::{Delivered, Failed};
    use crate::operator::refused::Refused;
    use crate::problem::Kind;

    #[test]
    fn every_destination_that_took_the_message_is_answered() {
        let delivered = Delivered {
            webhook: Some(Ok(())),
            email: None,
        };
        let sent = answered(&delivered)
            .map_err(|_refused| "refused")
            .expect("sent");
        assert_eq!(vec![Destination::Webhook], sent.destinations);
    }

    #[test]
    fn a_destination_that_did_not_take_it_is_notification_failed_by_its_kind() {
        let delivered = Delivered {
            webhook: Some(Err(Failed::Status(StatusCode::INTERNAL_SERVER_ERROR))),
            email: Some(Err(Failed::NoServer)),
        };
        let Err(Refused::Detailed(kind, detail)) = answered(&delivered) else {
            panic!("a failed delivery should be refused");
        };
        assert_eq!(Kind::NotificationFailed, kind);
        assert_eq!(
            "the test message was not delivered: webhook: the webhook answered 500 \
             Internal Server Error; email: no mail server is configured",
            detail
        );
    }
}
