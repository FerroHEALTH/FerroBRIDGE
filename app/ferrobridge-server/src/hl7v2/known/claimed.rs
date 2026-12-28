// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The names a message claims before it is held against the record: in this replica,
//! and in every one. No specification governs this: our own design.

use std::collections::BTreeSet;

use ferrobridge_hl7v2::parse::Location;
use tokio::time::Instant;

use super::underway::Held;
use super::{Refusal, Settling, Unsettled, Why};
use crate::facade::Facade;
use crate::hl7v2::exchange::Run;

impl<'f> Settling<'f> {
    /// Claims `names` for the message in every replica, unless it is only tried.
    /// It waits for another message that holds one of them, until `latest` at most.
    pub(super) async fn claim(
        &mut self,
        (facade, underway): (&'f Facade, &Held),
        names: &BTreeSet<String>,
        (run, latest): (Run, Instant),
        at: &Location,
    ) -> Result<(), Unsettled> {
        let is_held = (self.claim_here(facade, names.clone(), (run, latest), at)).await?;
        if !is_held {
            return Ok(());
        }
        for name in names {
            if let Some(stopped) = underway.take(facade.client(), name, latest).await? {
                return Err(Unsettled::Refused(Box::new(Refusal {
                    earlier: stopped.earlier,
                    open: stopped.open.into_iter().collect(),
                    ..Refusal::new(stopped.why, at.clone())
                })));
            }
        }
        Ok(())
    }

    /// Claims `names` for the message in this replica alone, unless it is only tried,
    /// waiting until `latest` at most. Answers whether it holds them.
    pub(super) async fn claim_here(
        &mut self,
        facade: &'f Facade,
        names: BTreeSet<String>,
        (run, latest): (Run, Instant),
        at: &Location,
    ) -> Result<bool, Unsettled> {
        if run == Run::Trial {
            return Ok(false);
        }
        let left = latest.saturating_duration_since(Instant::now());
        let claim = (facade.claims().claim_within(names, left).await)
            .map_err(|_held| Unsettled::Refused(Box::new(Refusal::new(Why::Busy, at.clone()))))?;
        self.claims.push(claim);
        Ok(true)
    }
}
