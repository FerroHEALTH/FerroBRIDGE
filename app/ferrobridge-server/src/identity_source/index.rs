// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether the patient index itself decides whose a number is, and what it says of a refused feed.
//!
//! A `FerroPIX` states in its `CapabilityStatement` that it never writes a registration over another
//! person, and names in a code why it refused one. Both are read here alone. No specification
//! governs either: our own design, and that of `FerroPIX`.

use ihe_iti::pixm::capabilities::CapabilitiesError;
use ihe_iti::pixm::refusal::{FEED_REFUSAL, FeedRefusal, NumberHolder};
use ihe_iti::pixm::source::error::SourceError as FeedError;

use super::IdentitySource;

/// The code of a death that is refused under a number of an `authoritative` domain.
// TODO(#3855): read it as a `FeedRefusal` once the published crate names it.
const DEATH_REFUSED: &str = "death-refused";

/// What the patient index says of a registration of another person under a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keeps {
    /// It refuses one, and asks a data steward.
    Stated,
    /// It does not say so, so it may write one person over the other.
    NotStated,
    /// It gave no answer now.
    Unanswered,
}

/// Why the patient index refused a feed, as far as the bridge acts on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// It keeps the message, and a data steward says whether both are one patient.
    Kept,
    /// A data steward said that this is another patient than the one who has the number.
    SaidAnother,
    /// It says that a patient died who differs from the living one who has the number, and is not
    /// kept.
    Death,
}

impl Refusal {
    /// Returns why `error` refused a feed, `None` for every reason the bridge does not act on, one
    /// it does not know among them.
    #[must_use]
    pub fn of(error: &FeedError) -> Option<Self> {
        let FeedError::Rejected { codings, .. } = error else {
            return None;
        };
        match FeedRefusal::of(codings) {
            Some(FeedRefusal::KeptForDataSteward) => Some(Self::Kept),
            Some(FeedRefusal::SaidAnotherPatient) => Some(Self::SaidAnother),
            Some(_) => None,
            None => codings
                .iter()
                .any(|coding| coding.system() == FEED_REFUSAL && coding.code() == DEATH_REFUSED)
                .then_some(Self::Death),
        }
    }
}

impl IdentitySource {
    /// Asks the patient index whether it refuses a registration of another person under a number,
    /// so that the bridge asks nobody about it.
    ///
    /// The answer is of this moment and is never kept: an older server can take its place.
    pub async fn keeps_holder(&self) -> Keeps {
        match self.pixm.capabilities(self.timeout).await {
            Ok(statement) if NumberHolder::of(&statement) == NumberHolder::Kept => Keeps::Stated,
            Ok(_) => Keeps::NotStated,
            Err(error) => {
                tracing::info!(error = %ferrohealth_server::run::chain(&error), "the patient index did not say whether it decides whose a number is");
                match error {
                    CapabilitiesError::Refused { status, .. }
                        if crate::inbound::STATUSES.failure(status)
                            == crate::retry::Failure::Poisoned =>
                    {
                        Keeps::NotStated
                    }
                    CapabilitiesError::NotAFhirServer(_) => Keeps::NotStated,
                    _ => Keeps::Unanswered,
                }
            }
        }
    }
}
