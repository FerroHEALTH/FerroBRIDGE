// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The wait for a patient whose registration is on its way.
//!
//! A registration is answered once the inbound intake holds it and applied
//! after that, so a message that follows it can arrive before the identity
//! source knows the patient. The face then waits for the registration, no
//! longer than a bound, and goes on. HL7 v2 orders the messages of one
//! connection and says nothing of a receiver that applies one later, so the
//! wait is our own design.

use std::future::Future;
use std::time::Duration;

use fhir_types::codec::Value;
use tokio::time::Instant;

/// How long the face sleeps before it looks again.
const STEP: Duration = Duration::from_millis(100);

/// Where the registration of a patient stands in the inbound intake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// No registration of the patient is known.
    None,
    /// One waits or runs.
    Coming,
    /// The newest was applied.
    Applied,
    /// The newest failed for good, for this reason, which names no value.
    Parked(String),
}

/// What the wait for a registration came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Arrival {
    /// Nothing is on its way.
    Nobody,
    /// The registration was applied, so the patient can be asked for again.
    Arrived,
    /// The bound passed first.
    Late,
    /// The registration failed for good, for this reason.
    Parked(String),
}

/// Waits until `look` finds that the registration no longer comes, for `bound`
/// at most, and returns what became of it. A bound of zero looks once.
///
/// Nothing is held between two looks.
///
/// # Errors
///
/// Returns the first error of `look`.
pub async fn arrival<E, F>(bound: Duration, mut look: impl FnMut() -> F) -> Result<Arrival, E>
where
    F: Future<Output = Result<Standing, E>>,
{
    let end = Instant::now().checked_add(bound);
    loop {
        match look().await? {
            Standing::None => return Ok(Arrival::Nobody),
            Standing::Applied => return Ok(Arrival::Arrived),
            Standing::Parked(reason) => return Ok(Arrival::Parked(reason)),
            Standing::Coming => {}
        }
        let left = end.map_or(STEP, |end| end.saturating_duration_since(Instant::now()));
        if left.is_zero() {
            return Ok(Arrival::Late);
        }
        tokio::time::sleep(left.min(STEP)).await;
    }
}

/// Returns the system and value of each identifier of each `Patient` of
/// `bundle` that names both.
#[must_use]
pub fn identifiers(bundle: &Value) -> Vec<(&str, &str)> {
    bundle
        .get("entry")
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|entry| entry.get("resource"))
        .filter(|resource| resource.get("resourceType").and_then(Value::as_str) == Some("Patient"))
        .flat_map(|patient| {
            patient
                .get("identifier")
                .and_then(Value::as_array)
                .unwrap_or_default()
        })
        .filter_map(|identifier| {
            Some((
                identifier.get("system").and_then(Value::as_str)?,
                identifier.get("value").and_then(Value::as_str)?,
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::convert::Infallible;
    use std::time::Duration;

    use tokio::time::Instant;

    use super::{Arrival, Standing, arrival};

    /// Waits at most five seconds for a registration that comes until the look
    /// `after`, then stands at `then`; with the time the wait took.
    async fn waited(after: usize, then: Standing) -> (Arrival, Duration) {
        let looks = Cell::new(0_usize);
        let started = Instant::now();
        let found = arrival(Duration::from_secs(5), || {
            looks.set(looks.get().saturating_add(1));
            let standing = if looks.get() > after {
                then.clone()
            } else {
                Standing::Coming
            };
            async move { Ok::<_, Infallible>(standing) }
        })
        .await
        .expect("a look never fails");
        (found, started.elapsed())
    }

    #[tokio::test(start_paused = true)]
    async fn a_patient_nobody_registers_is_not_waited_for() {
        assert_eq!(
            waited(0, Standing::None).await,
            (Arrival::Nobody, Duration::ZERO)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn the_wait_ends_when_the_registration_is_applied_or_parked() {
        assert_eq!(
            waited(3, Standing::Applied).await,
            (Arrival::Arrived, Duration::from_millis(300))
        );
        let reason = String::from("identity-source-refused");
        assert_eq!(
            waited(1, Standing::Parked(reason.clone())).await.0,
            Arrival::Parked(reason)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn the_wait_is_no_longer_than_its_bound() {
        let (found, took) = waited(usize::MAX, Standing::Coming).await;
        assert_eq!(found, Arrival::Late);
        assert_eq!(took, Duration::from_secs(5));
    }

    #[tokio::test(start_paused = true)]
    async fn a_bound_of_zero_never_waits() {
        let started = Instant::now();
        let found = arrival(Duration::ZERO, || async {
            Ok::<_, Infallible>(Standing::Coming)
        })
        .await;
        assert_eq!(found, Ok(Arrival::Late));
        assert_eq!(started.elapsed(), Duration::ZERO);
    }
}
