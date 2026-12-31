// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! How long the bridge remembers that the patient index confirmed who has a number, on two
//! replicas over one state store: no longer than it keeps the pseudonym of that number, and not
//! after anything about the number passed. The patient index is a stub; every name and number is
//! invented.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use ferrobridge_server::config::{Config, Process};
use ferrobridge_server::identity_source::cache::PseudonymCache;
use ferrobridge_server::identity_source::holder::{Compared, Stated};
use ferrobridge_server::store::Store;
use ferrobridge_testkit::{containers, oidc::Provider};
use fhir_types::codec::{Json as _, Path, Value};
use fhir_types::r4::patient::Patient;
use ihe_atna::user::OnBehalfOf;
use ihe_iti::pixm::identifier::SourceIdentifier;
use secrecy::SecretString;
use serde_json::json;
use wiremock::MockServer;

use super::e2e::{BRIDGE, PSEUDONYMS, SECRET, STATUS_EVERY, SUBJECTS, bridge_config, until};
use super::order::{Replica, replicas};
use crate::inbound::apply::FEED_PATH;
use crate::support::{
    PDQ_PATH, PIX_PATH, PSEUDONYM, mount_holder, mount_no_search, mount_nobody_once,
    mount_pseudonym, mount_unnamed, pseudonym_answer,
};

/// The one who has each number at the index.
const HOLDER: (&str, &str) = ("Sam", "1980-01-01");

/// Somebody else.
const OTHER: (&str, &str) = ("Bo", "1951-07-23");

/// What forgetting one number changes on the replica that forgets it, which hears of it too, and
/// on the other one.
const ONE_NUMBER: [u64; 2] = [4, 2];

/// The pseudonym of [`OTHER`].
const NEXT: &str = "synthetic-pseudonym-2";

/// Two replicas, and what they run on.
pub(crate) struct Bed {
    /// The replicas.
    replicas: Vec<Replica>,
    /// The patient index.
    index: MockServer,
    /// The issuer of the tokens the index is asked with.
    _provider: Provider,
    /// The state store.
    _state: containers::Postgres,
}

impl Bed {
    /// Returns the cache of the first replica, which serves.
    pub(crate) fn cache(&self) -> Option<PseudonymCache> {
        let first = self.replicas.first()?;
        Some(first.running.cache.clone())
    }

    /// Has the index name [`OTHER`] for every number from now on, with a pseudonym of their own,
    /// and announce nothing.
    async fn hands_on(&self) {
        mount_holder(&self.index, OTHER, 1).await;
        self.answers_next().await;
    }

    /// Has the index answer every number with [`NEXT`] from now on.
    async fn answers_next(&self) {
        wiremock::Mock::given(wiremock::matchers::method("POST"))
            .and(wiremock::matchers::path(PIX_PATH))
            .respond_with(pseudonym_answer(PSEUDONYMS, NEXT))
            .with_priority(1)
            .mount(&self.index)
            .await;
    }

    /// How often the index was asked at `path`.
    async fn asked(&self, path: &str) -> usize {
        let asked = self.index.received_requests().await.unwrap_or_default();
        asked.iter().filter(|one| one.url.path() == path).count()
    }
}

/// Starts two replicas over an index that says [`HOLDER`] has every number.
pub(crate) async fn started() -> Result<Bed, Box<dyn Error>> {
    let index = MockServer::start().await;
    mount_pseudonym(&index, PSEUDONYMS).await;
    mount_holder(&index, HOLDER, 3).await;
    let provider = Provider::start().await?;
    provider.publish_metadata().await;
    let base = format!("{}/pix", index.uri());
    provider
        .issue_client_credentials(&[(BRIDGE, SECRET)], &[base.as_str()])
        .await;
    let state = containers::postgres().await?;
    let written = bridge_config(
        &base,
        &provider.issuer(),
        (BRIDGE, "system/Patient.rs"),
        Some(("http://127.0.0.1:1", state.url())),
    );
    let often = format!("status_every = \"{STATUS_EVERY}\"");
    let written = written.replace(&often, "status_every = \"1min\"");
    let settings = Config::from_sources(Some(&written), &std::collections::BTreeMap::new())?
        .resolve(Process::Job)?;
    let store = Store::open(settings.state.as_deref().ok_or("the state store")?).await?;
    let identity = settings.identity_source.as_deref();
    let replicas = replicas(identity.ok_or("the identity source")?, &store).await?;
    Ok(Bed {
        replicas,
        index,
        _provider: provider,
        _state: state,
    })
}

/// The number `value`.
fn number(value: &str) -> Result<SourceIdentifier, Box<dyn Error>> {
    Ok(SourceIdentifier::new(SUBJECTS, SecretString::from(value))?)
}

/// The patient `given`, born on `birth`, under the number `value`.
fn patient(value: &str, (given, birth): (&str, &str)) -> Result<Patient, Box<dyn Error>> {
    let read = Value::from_serde_json(json!({
        "resourceType": "Patient",
        "identifier": [{ "system": SUBJECTS, "value": value }],
        "name": [{ "family": "Synthetic", "given": [given] }],
        "birthDate": birth
    }));
    let Value::Object(object) = read else {
        return Err("a patient is an object".into());
    };
    Ok(Patient::from_json(&object, &mut Path::root("Patient"))?)
}

/// What a message states of the patient `named`.
fn stated(named: (&str, &str)) -> Result<Stated, Box<dyn Error>> {
    Ok(Stated::of_typed(&patient("n-0", named)?))
}

impl Replica {
    /// Whether it remembers that `named` has the number `value`.
    fn remembers(&self, value: &str, named: (&str, &str)) -> Result<bool, Box<dyn Error>> {
        Ok(self.identity.is_confirmed(&number(value)?, &stated(named)?))
    }

    /// Compares `named` with the one who has the number `value` at the index.
    async fn compares(&self, value: &str, named: (&str, &str)) -> Result<Compared, Box<dyn Error>> {
        let (number, stated) = (number(value)?, stated(named)?);
        let found = self
            .identity
            .holder_compared(&number, &stated, &OnBehalfOf::System);
        Ok(found.await?.compared)
    }

    /// Takes a message of the patient `named` about the number `value`, as the lanes ask for one,
    /// and returns the pseudonym whose record it goes into. A patient who is remembered is not
    /// compared again.
    async fn takes(&self, value: &str, named: (&str, &str)) -> Result<String, Box<dyn Error>> {
        let (number, stated) = (number(value)?, stated(named)?);
        let system = &OnBehalfOf::System;
        if !self.identity.is_confirmed(&number, &stated) {
            let (held, ()) = tokio::join!(
                self.identity.held(&number, system),
                self.identity.look_ahead(&number, system),
            );
            let found = self.identity.judged((&number, &stated), held?).await;
            assert_eq!(Compared::Same, found.compared, "{value}: the holder");
        }
        let person = self.identity.pseudonym(&number, system).await?;
        Ok(person.current().id().to_owned())
    }

    /// Takes two messages of [`HOLDER`] about the number `value`.
    async fn learns(&self, value: &str) -> Result<(), Box<dyn Error>> {
        for _ in 0..2 {
            assert_eq!(PSEUDONYM, self.takes(value, HOLDER).await?, "{value}");
        }
        assert!(self.remembers(value, HOLDER)?, "{value}: remembered");
        Ok(())
    }
}

/// Where each of `replicas` stands once it made its number of `changes` more to its cache.
fn after(replicas: &[Replica], changes: [u64; 2]) -> Vec<u64> {
    let each = replicas.iter().zip(changes);
    each.map(|(replica, more)| replica.running.cache.changes() + more)
        .collect()
}

/// Waits until each of `replicas` is as far as `settled` says, and asserts that neither
/// remembers anybody under the number `value`.
async fn forgotten(
    replicas: &[Replica],
    settled: &[u64],
    value: &str,
) -> Result<(), Box<dyn Error>> {
    for (replica, settled) in replicas.iter().zip(settled) {
        until("the change on each replica", || {
            replica.running.cache.changes() >= *settled
        })
        .await?;
        assert!(!replica.remembers(value, HOLDER)?, "{value}: forgotten");
    }
    Ok(())
}

#[tokio::test]
async fn who_has_a_number_is_remembered_while_its_pseudonym_is_kept() -> Result<(), Box<dyn Error>>
{
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let bed = started().await?;
    let [one, two] = bed.replicas.as_slice() else {
        return Err("two replicas".into());
    };
    assert_eq!(Compared::Same, one.compares("n-1", HOLDER).await?);
    assert!(
        !one.remembers("n-1", HOLDER)?,
        "nothing is remembered of a number whose pseudonym is not kept"
    );
    one.learns("n-1").await?;
    assert!(
        !one.remembers("n-1", OTHER)?,
        "another person is asked about"
    );
    assert!(
        !one.remembers("n-1", (HOLDER.0, OTHER.1))?,
        "one difference is asked about, so its warning is told each time"
    );
    assert!(
        !one.remembers("n-2", HOLDER)?,
        "another number is asked about"
    );
    assert!(
        !two.remembers("n-1", HOLDER)?,
        "each replica asks for itself"
    );
    let asked = bed.index.received_requests().await.unwrap_or_default();
    let asked = asked.iter().filter(|one| one.url.path() == PDQ_PATH);
    assert_eq!(3, asked.count(), "one question for each comparison");
    Ok(())
}

#[tokio::test]
async fn whatever_passes_about_a_number_forgets_who_has_it() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let bed = started().await?;
    let [one, two] = bed.replicas.as_slice() else {
        return Err("two replicas".into());
    };

    // Another person under the number, before anybody decides about the two.
    one.learns("n-1").await?;
    two.learns("n-1").await?;
    let settled = after(&bed.replicas, ONE_NUMBER);
    assert_eq!(Compared::Another, one.compares("n-1", OTHER).await?);
    forgotten(&bed.replicas, &settled, "n-1").await?;

    // A patient message, which this index refuses: it can have applied one that it did not answer.
    one.learns("n-2").await?;
    two.learns("n-2").await?;
    let settled = after(&bed.replicas, ONE_NUMBER);
    let fed = one
        .identity
        .feed(&number("n-2")?, &patient("n-2", OTHER)?)
        .await;
    assert!(fed.is_err(), "the stub takes no feed");
    assert_eq!(1, bed.asked(FEED_PATH).await, "the index got it");
    forgotten(&bed.replicas, &settled, "n-2").await?;

    // What the index announces of the number, as the receiver of the feed hands it on.
    one.learns("n-3").await?;
    two.learns("n-3").await?;
    let settled = after(&bed.replicas, ONE_NUMBER);
    one.running.cache.forget([(SUBJECTS, "n-3")]).await?;
    forgotten(&bed.replicas, &settled, "n-3").await?;

    // A merge or a removal, after which every answer goes.
    one.learns("n-4").await?;
    two.learns("n-4").await?;
    let settled = after(&bed.replicas, [2, 1]);
    one.identity.forget_answers().await?;
    forgotten(&bed.replicas, &settled, "n-4").await?;

    // A merge that this index refuses, which it can have applied as well.
    one.learns("n-5").await?;
    two.learns("n-5").await?;
    let settled = after(&bed.replicas, [2, 1]);
    let (subsumed, survivor) = (number("n-5")?, number("n-6")?);
    let of = patient("n-5", HOLDER)?;
    let merged = one.identity.merge((&subsumed, &survivor), &of).await;
    assert!(merged.is_err(), "the stub takes no merge");
    assert_eq!(2, bed.asked(FEED_PATH).await, "the index got it");
    forgotten(&bed.replicas, &settled, "n-5").await?;
    Ok(())
}

/// A merge the index applies while its answer never arrives: neither replica goes on with the
/// pseudonym from before it (#3838).
#[tokio::test]
async fn a_merge_whose_answer_is_lost_is_followed_on_every_replica() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let bed = started().await?;
    let [one, two] = bed.replicas.as_slice() else {
        return Err("two replicas".into());
    };
    one.learns("n-5").await?;
    two.learns("n-5").await?;
    wiremock::Mock::given(wiremock::matchers::path(FEED_PATH))
        .respond_with_err(|_: &wiremock::Request| {
            std::io::Error::from(std::io::ErrorKind::ConnectionReset)
        })
        .mount(&bed.index)
        .await;
    bed.answers_next().await;
    let settled = after(&bed.replicas, [2, 1]);
    let (subsumed, survivor) = (number("n-5")?, number("n-6")?);
    let of = patient("n-5", HOLDER)?;
    let merged = one.identity.merge((&subsumed, &survivor), &of).await;
    assert!(merged.is_err(), "the answer is lost");
    assert!(bed.asked(FEED_PATH).await > 0, "the index got the merge");
    forgotten(&bed.replicas, &settled, "n-5").await?;
    for replica in [one, two] {
        let person = replica.identity.pseudonym(&subsumed, &OnBehalfOf::System);
        assert_eq!(NEXT, person.await?.current().id(), "who survives");
    }
    Ok(())
}

#[tokio::test]
async fn an_answer_from_ahead_stands_until_something_passes_about_a_number()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let bed = started().await?;
    let [one, _] = bed.replicas.as_slice() else {
        return Err("two replicas".into());
    };
    let asked = number("n-1")?;
    let held = one.identity.held(&asked, &OnBehalfOf::System).await?;
    assert!(one.identity.stands(&held), "nothing passed since");
    let settled = after(&bed.replicas, ONE_NUMBER);
    one.running.cache.forget([(SUBJECTS, "n-1")]).await?;
    assert!(!one.identity.stands(&held), "the number was forgotten");
    // Nothing changes any more, so the next answer is judged by whom it names alone.
    forgotten(&bed.replicas, &settled, "n-1").await?;
    mount_nobody_once(&bed.index).await;
    let held = one.identity.held(&asked, &OnBehalfOf::System).await?;
    assert!(!one.identity.stands(&held), "nobody had the number");
    Ok(())
}

#[tokio::test]
async fn the_pseudonym_of_the_one_before_is_asked_again_when_the_index_names_somebody_else()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let bed = started().await?;
    let [one, two] = bed.replicas.as_slice() else {
        return Err("two replicas".into());
    };
    // The one before is known by their messages on one replica, and by a read alone on the other.
    one.learns("n-1").await?;
    let read = number("n-2")?;
    let before = two.identity.pseudonym(&read, &OnBehalfOf::System).await?;
    assert_eq!(PSEUDONYM, before.current().id());

    bed.hands_on().await;
    assert_eq!(NEXT, one.takes("n-1", OTHER).await?, "known by messages");
    assert_eq!(NEXT, two.takes("n-2", OTHER).await?, "known by a read");
    Ok(())
}

#[tokio::test]
async fn a_patient_who_is_confirmed_is_asked_about_no_more() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let bed = started().await?;
    let [one, _] = bed.replicas.as_slice() else {
        return Err("two replicas".into());
    };
    one.takes("n-1", HOLDER).await?;
    assert!(!one.remembers("n-1", HOLDER)?, "after the first message");
    one.takes("n-1", HOLDER).await?;
    assert!(one.remembers("n-1", HOLDER)?, "after the second message");
    one.takes("n-1", HOLDER).await?;
    let asked = (bed.asked(PDQ_PATH).await, bed.asked(PIX_PATH).await);
    assert_eq!((2, 2), asked, "each question twice");
    let corrected = (HOLDER.0, "1980-01-02");
    let found = one.compares("n-1", corrected).await?;
    assert_eq!(Compared::OtherBirth, found, "a message that differs in one");
    one.identity
        .pseudonym(&number("n-1")?, &OnBehalfOf::System)
        .await?;
    assert_eq!(2, bed.asked(PIX_PATH).await, "the index names the same one");
    Ok(())
}

#[tokio::test]
async fn two_persons_of_whom_the_index_states_nothing_are_told_apart() -> Result<(), Box<dyn Error>>
{
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let bed = started().await?;
    let [one, _] = bed.replicas.as_slice() else {
        return Err("two replicas".into());
    };
    mount_unnamed(&bed.index, "first", 2).await;
    for _ in 0..2 {
        assert_eq!(PSEUDONYM, one.takes("n-1", HOLDER).await?);
    }
    mount_unnamed(&bed.index, "second", 1).await;
    bed.answers_next().await;
    assert_eq!(NEXT, one.takes("n-1", OTHER).await?);
    Ok(())
}

#[tokio::test]
async fn a_number_handed_on_after_the_pseudonym_was_told_misleads_one_message()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let bed = started().await?;
    let [one, _] = bed.replicas.as_slice() else {
        return Err("two replicas".into());
    };
    // The index names the next holder already, and answered with the pseudonym before that.
    mount_holder(&bed.index, OTHER, 1).await;
    assert_eq!(PSEUDONYM, one.takes("n-1", OTHER).await?, "the first");
    bed.answers_next().await;
    assert_eq!(NEXT, one.takes("n-1", OTHER).await?, "the second");
    assert_eq!(NEXT, one.takes("n-1", OTHER).await?, "the third");
    Ok(())
}

#[tokio::test]
async fn a_number_handed_on_after_its_holder_was_told_misleads_one_message()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let bed = started().await?;
    let [one, _] = bed.replicas.as_slice() else {
        return Err("two replicas".into());
    };
    // The index named the one before, and answers with the pseudonym of the next holder.
    bed.answers_next().await;
    assert_eq!(NEXT, one.takes("n-1", HOLDER).await?, "a late message");
    assert!(
        !one.remembers("n-1", HOLDER)?,
        "so the next one is compared"
    );
    mount_holder(&bed.index, OTHER, 1).await;
    assert_eq!(Compared::Another, one.compares("n-1", HOLDER).await?);
    assert_eq!(NEXT, one.takes("n-1", OTHER).await?, "who has it now");
    Ok(())
}

/// An index without ITI-78 names no holder to compare with, so the pseudonym that is kept decides
/// nothing by itself: it is asked for with each message.
#[tokio::test]
async fn an_index_without_iti_78_is_asked_for_the_pseudonym_of_each_message()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let bed = started().await?;
    let [one, _] = bed.replicas.as_slice() else {
        return Err("two replicas".into());
    };
    mount_no_search(&bed.index, (404, None), u8::MAX - 1).await;
    let identity = one.identity.clone().offering_patient_search(false);
    let (number, stated) = (number("n-1")?, stated(HOLDER)?);
    let system = &OnBehalfOf::System;
    for expected in [PSEUDONYM, NEXT] {
        let (held, ()) = tokio::join!(
            identity.held(&number, system),
            identity.look_ahead(&number, system),
        );
        let found = identity.judged((&number, &stated), held?).await;
        assert_eq!(Compared::Same, found.compared, "nobody to compare with");
        let person = identity.pseudonym(&number, system).await?;
        assert_eq!(expected, person.current().id());
        // The index gives the number to somebody else, and announces nothing.
        bed.answers_next().await;
    }
    Ok(())
}
