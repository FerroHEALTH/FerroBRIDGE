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
use crate::support::{PDQ_PATH, mount_holder, mount_nobody_once, mount_pseudonym};

/// The one who has each number at the index.
const HOLDER: (&str, &str) = ("Sam", "1980-01-01");

/// Somebody else.
const OTHER: (&str, &str) = ("Bo", "1951-07-23");

/// What forgetting one number changes on the replica that forgets it, which hears of it too, and
/// on the other one.
const ONE_NUMBER: [u64; 2] = [4, 2];

/// Two replicas, and what they run on.
struct Bed {
    /// The replicas.
    replicas: Vec<Replica>,
    /// The patient index.
    index: MockServer,
    /// The issuer of the tokens the index is asked with.
    _provider: Provider,
    /// The state store.
    _state: containers::Postgres,
}

/// Starts two replicas over an index that says [`HOLDER`] has every number.
async fn started() -> Result<Bed, Box<dyn Error>> {
    let index = MockServer::start().await;
    mount_pseudonym(&index, PSEUDONYMS).await;
    mount_holder(&index, HOLDER, 2).await;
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

/// The patient `given`, born on `birth`.
fn patient((given, birth): (&str, &str)) -> Result<Patient, Box<dyn Error>> {
    let read = Value::from_serde_json(json!({
        "resourceType": "Patient",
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
    Ok(Stated::of_typed(&patient(named)?))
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

    /// Takes two messages of [`HOLDER`] about the number `value`, as the lanes ask for each.
    async fn learns(&self, value: &str) -> Result<(), Box<dyn Error>> {
        for _ in 0..2 {
            let compared = self.compares(value, HOLDER).await?;
            assert_eq!(Compared::Same, compared, "{value}: the holder");
            let number = number(value)?;
            self.identity
                .pseudonym(&number, &OnBehalfOf::System)
                .await?;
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
    let fed = one.identity.feed(&number("n-2")?, &patient(OTHER)?).await;
    assert!(fed.is_err(), "the stub takes no feed");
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
