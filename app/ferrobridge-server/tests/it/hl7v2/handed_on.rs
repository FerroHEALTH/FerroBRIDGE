// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A result under a number that the patient index gave to somebody else and announced to nobody,
//! while the bridge keeps the pseudonym of the one before.
//!
//! No specification governs what is kept: our own design. Every name, date and number is invented.

use std::error::Error;
use std::path::Path;
use std::time::Duration;

use ferrobridge_server::identity::subject::SubjectLink;
use ferrobridge_testkit::containers;
use wiremock::{Mock, ResponseTemplate, matchers};

use super::{FIXTURES, Running, Serving, face_settings, oru_r01, segments};
use crate::facade::{EHR_ID, ehr_body};
use crate::pseudonym_cache::confirmed::{self, Bed};
use crate::support::{PDQ_PATH, PIX_PATH, PSEUDONYM, pseudonym_answer};

/// The one who had the number before.
const BEFORE: (&str, &str) = ("Bo", "19510723");

/// The one who has it now.
const NOW: (&str, &str) = ("Sam", "19800101");

/// The pseudonym of [`NOW`].
const NEXT: &str = "synthetic-pseudonym-2";

/// The other EHR than the one whose contributions the stub CDR takes.
const OTHER_EHR: &str = "0c1d2e3f-0000-4000-8000-00000000000e";

/// A result with an order of its own, by its number `count`, of the patient `given`, born on
/// `birth`.
fn result(count: u8, (given, birth): (&str, &str)) -> Result<Vec<u8>, Box<dyn Error>> {
    let text = String::from_utf8(oru_r01(&format!("MSG-ON-{count}")))?;
    let text = text
        .replace("Synthetic^Sam^", &format!("Synthetic^{given}^"))
        .replace("|19800101|", &format!("|{birth}|"))
        .replace("PLC-1", &format!("PLC-{count}"))
        .replace("FIL-1", &format!("FIL-{count}"));
    Ok(text.into_bytes())
}

/// A face that keeps what the patient index says.
struct Keeping {
    /// What its CDR and its patient index are a stub of.
    running: Running,
    /// The face.
    face: Serving,
    /// What its cache runs on.
    _bed: Bed,
}

impl Keeping {
    /// Starts it over an index that says [`BEFORE`] has the number.
    async fn started() -> Result<Self, Box<dyn Error>> {
        let bed = confirmed::started().await?;
        let running = Running::start(true, Duration::ZERO).await?;
        running.number_is_of(("Bo", "1951-07-23"), 1).await;
        let mut settings = running.facade.settings().clone();
        let identity = settings.subject.identity().clone();
        let identity = identity.with_cache(bed.cache().ok_or("a cache")?);
        settings.subject = SubjectLink::new(std::sync::Arc::new(identity));
        let lane = face_settings(true);
        let routes = lane.routes()?;
        let wiring = (lane.listeners, routes, lane.inbox, lane.failures);
        let face = running
            .replica_of((settings, Path::new(FIXTURES)), wiring)
            .await?;
        Ok(Self {
            running,
            face,
            _bed: bed,
        })
    }

    /// Has the CDR say that the EHR of `pseudonym` is [`OTHER_EHR`].
    async fn other_ehr_is_of(&self, pseudonym: &str) {
        let other = ehr_body().replace(EHR_ID, OTHER_EHR);
        Mock::given(matchers::method("GET"))
            .and(matchers::path("/ehr"))
            .and(matchers::query_param("subject_id", pseudonym))
            .respond_with(ResponseTemplate::new(200).set_body_string(other))
            .with_priority(1)
            .mount(&self.running.cdr)
            .await;
    }

    /// Has the index give the number to [`NOW`], and announce nothing.
    async fn hands_on(&self) {
        self.running.number_is_of(("Sam", "1980-01-01"), 2).await;
        let settings = self.running.facade.settings();
        Mock::given(matchers::method("POST"))
            .and(matchers::path(PIX_PATH))
            .respond_with(pseudonym_answer(settings.subject.namespace(), NEXT))
            .with_priority(1)
            .mount(&self.running.cdr)
            .await;
    }

    /// Sends the result `count` of `named` and returns its acknowledgment code.
    async fn answers(
        &self,
        count: u8,
        named: (&str, &str),
    ) -> Result<Option<String>, Box<dyn Error>> {
        let ack = self.face.send(&result(count, named)?).await?;
        let code = segments(&ack, "MSA").first().and_then(|msa| {
            let code = msa.split('|').nth(1);
            code.map(str::to_owned)
        });
        Ok(code)
    }

    /// How often the index was asked who has a number, and how often for a pseudonym.
    async fn asked(&self) -> (usize, usize) {
        let who = self.running.requests("POST", PDQ_PATH).await.len();
        (who, self.running.requests("POST", PIX_PATH).await.len())
    }

    /// How many contributions were sent to [`OTHER_EHR`].
    async fn to_the_other_ehr(&self) -> usize {
        let path = format!("/ehr/{OTHER_EHR}/contribution");
        self.running.requests("POST", &path).await.len()
    }

    /// Stops both faces.
    async fn stop(self) -> Result<(), Box<dyn Error>> {
        self.face.stop().await?;
        self.running.stop().await
    }
}

#[tokio::test]
async fn the_result_of_the_next_holder_goes_to_their_own_record() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let keeping = Keeping::started().await?;
    keeping.other_ehr_is_of(PSEUDONYM).await;
    // The stub CDR takes no contribution to the other EHR, so these are sent there and no more.
    keeping.answers(1, BEFORE).await?;
    keeping.answers(2, BEFORE).await?;
    let before = keeping.to_the_other_ehr().await;
    assert!(before > 0, "the results of the one before");
    assert_eq!(0, keeping.running.contributions().await);

    keeping.hands_on().await;
    let code = keeping.answers(3, NOW).await?;
    assert_eq!(Some("AA"), code.as_deref());
    assert_eq!(1, keeping.running.contributions().await, "their own record");
    assert_eq!(before, keeping.to_the_other_ehr().await);
    keeping.stop().await
}

#[tokio::test]
async fn a_result_without_a_name_or_a_birth_date_asks_for_the_pseudonym_once_more()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let keeping = Keeping::started().await?;
    keeping.other_ehr_is_of(NEXT).await;
    for count in [1, 2] {
        assert_eq!(Some("AA"), keeping.answers(count, BEFORE).await?.as_deref());
    }
    let (who, pseudonym) = keeping.asked().await;
    for (more, (count, named)) in [(3, ("", BEFORE.1)), (4, (BEFORE.0, ""))]
        .into_iter()
        .enumerate()
    {
        assert_eq!(Some("AA"), keeping.answers(count, named).await?.as_deref());
        // Who has the number is asked beside it, since it can have two active patients.
        let asked = (who + more + 1, pseudonym + more + 1);
        assert_eq!(asked, keeping.asked().await, "each once for {count}");
    }
    let asked = keeping.asked().await;
    assert_eq!(Some("AA"), keeping.answers(5, BEFORE).await?.as_deref());
    assert_eq!(asked, keeping.asked().await, "still remembered");
    assert_eq!(5, keeping.running.contributions().await);

    keeping.hands_on().await;
    keeping.answers(6, ("", NOW.1)).await?;
    assert_eq!(5, keeping.running.contributions().await, "the one before");
    assert!(
        keeping.to_the_other_ehr().await > 0,
        "the one who has it now"
    );
    keeping.stop().await
}
