// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! That no patient is compared with the patient index, since that offers no patient search.
//!
//! One entry stands in the queue as long as the configuration says so. No specification governs
//! this: our own design.

use ferrobridge_operator_api::failures::{Lane, State};

use super::queue::Queue;
use super::{Failed, Link};

/// The key and the reason code of the entry.
pub const UNCOMPARED: &str = "patient-index-without-patient-search";

/// What the entry says.
const ASKS: &str = "the patient index does not offer the question who has a number (ITI-78), as [identity_source] offers_patient_search says, so no message and no merge is compared with it: what is sent for one person under the number of another is stored in the record of the other. Never give a number to somebody else, and look for a patient index that answers this question. This entry closes at the first start without the setting";

/// Keeps the one entry in `queue`, or closes it when patients are compared, as `is_compared` says.
///
/// # Errors
/// Returns [`sqlx::Error`] when the queue cannot be written.
pub async fn keep(queue: &Queue, is_compared: bool) -> Result<(), sqlx::Error> {
    if is_compared {
        let how = "the patient index is asked who has a number";
        return queue
            .resolve(Lane::Hl7v2, &[UNCOMPARED.to_owned()], how)
            .await;
    }
    queue
        .brought_again(&Failed {
            lane: Lane::Hl7v2,
            record_key: UNCOMPARED,
            record: "patient index",
            reason_code: UNCOMPARED,
            reason: ASKS,
            mapping: None,
            place: [None; 3],
            composition: None,
            run: None,
            link: Link::None,
            state: State::NeedsDecision,
        })
        .await
}
