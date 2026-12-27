// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which source a message is taken under: the one its MSH-3 and MSH-4 are routed
//! to, when the connection proves the route and the source is served.
//!
//! HL7 v2.5.1 §2.9.2.2 leaves the words of a reject to the receiver, so what a
//! sender is told of a paused source is our own design.

use std::sync::Arc;

use ferrobridge_hl7v2::mllp::listener::Connection;

use crate::hl7v2::answer::Settled;
use crate::hl7v2::{Face, Routed, plain, route_of};
use crate::sources::Source;
use crate::sources::document::Document;

impl Face {
    /// Returns the MLLP source the sender of the message `bytes` is routed to, a
    /// paused one too, with its route; `None` when no route takes it, and `Err`
    /// when the routes cannot be read.
    pub(super) async fn route(&self, bytes: &[u8]) -> Result<Option<Routed>, ()> {
        let Some((application, facility)) = route_of(bytes) else {
            return Ok(None);
        };
        match self.routes.routed(&application, &facility).await {
            Ok(source) => Ok(source.and_then(|source| routed_by(&source, &application, &facility))),
            Err(error) => {
                tracing::error!(error = %error, "the MLLP routes could not be read");
                Err(())
            }
        }
    }

    /// Returns the source and the route a message `routed` so is taken under, when
    /// the face is on, a route takes its sender, `connection` proves that route and
    /// the source is served.
    ///
    /// Only a connection that proves the route is told that its source is paused;
    /// any other reads as one of a sender nobody routes.
    ///
    /// # Errors
    ///
    /// Returns how a message settles that is not let in.
    pub(super) async fn let_in(
        &self,
        routed: Result<Option<Routed>, ()>,
        connection: &Connection,
    ) -> Result<Routed, Settled> {
        if let Some(switches) = self.switches.as_ref()
            && !switches.is_on(crate::settings::general::Lane::Hl7v2).await
        {
            return Err(Settled::SwitchedOff);
        }
        let Some(routed) = routed.map_err(|()| Settled::Routes)? else {
            connection.refuse();
            return Err(Settled::Sender);
        };
        if !routed.source.enabled {
            if plain::unproven(self.lane(), &routed.route, connection).is_none() {
                return Err(Settled::Paused);
            }
            connection.refuse();
            return Err(Settled::Sender);
        }
        if let Some(settled) = self.unbound(&routed.route, connection) {
            connection.refuse();
            return Err(settled);
        }
        Ok(routed)
    }
}

/// Returns the route of `source` that takes the sender `application` at
/// `facility`, `None` when it routes no such sender.
pub(super) fn routed_by(source: &Arc<Source>, application: &str, facility: &str) -> Option<Routed> {
    let Document::Mllp(mllp) = &source.parsed else {
        return None;
    };
    let route = mllp.routes.iter().find(|route| {
        route.sending_application == application && route.sending_facility == facility
    })?;
    Some(Routed {
        source: Arc::clone(source),
        route: route.clone(),
    })
}
