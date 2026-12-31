// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The identity map in the state store: one winner between two replicas, no
//! identifier value in clear, a store of another derivation or lookup key
//! refused at start, one entry recorded whole, and the copy that serves only
//! found rows while its session listens.

use std::collections::BTreeMap;
use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::failures::queue::Queue;
use ferrobridge_server::failures::words;
use ferrobridge_server::identity::allergy::{Allergies, Allergy};
use ferrobridge_server::identity::placed::{self, Digest, Issuer, Key};
use ferrobridge_server::identity::record::{
    CompositionBinding, Identifier, IdentifierQuery, SourceVersion, SystemMatch,
};
use ferrobridge_server::identity::state::StateStore;
use ferrobridge_server::identity::state::misfiled::Underway;
use ferrobridge_server::identity::store::{EntryWrite, NumbersOf, Store as _, StoreError};
use ferrobridge_server::identity::vaccination::{Dose, Vaccinations};
use ferrobridge_server::identity::visit::{
    Holds, Mark, Places, Standing, TimeSource, Times, VisitField, VisitRecord, Written,
};
use ferrobridge_server::identity::{ExternalResourceId, FhirResourceId, PersonId};
use ferrobridge_server::store::listen::SESSION_NAME;
use ferrobridge_testkit::containers;
use ihe_iti::pixm::identifier::SourceIdentifier;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use secrecy::ExposeSecret as _;

/// A person identifier shaped like a BSN, synthetic.
const BSN: &str = "999999990";

/// The binding of `uid`.
fn binding(uid: &str) -> CompositionBinding {
    CompositionBinding {
        ehr_id: String::from("bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f11"),
        versioned_object_uid: String::from(uid),
        template_id: String::from("ferrobridge.diagnose.v1"),
        resource_type: String::from("Condition"),
        entry_path: String::from("/content[1]"),
        split: 0,
        context: String::from("ferrobridge_diagnosis.context"),
        derivation: Some(ferrobridge_server::identity::derive::DERIVATION),
        created: None,
    }
}

#[tokio::test]
async fn how_far_the_entries_of_a_message_came_is_read_at_once() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = StateStore::open(&super::open_sealed(postgres.url(), super::KEY_B).await?).await?;
    crate::support::is_told_how_far_entries_came(&store).await
}

#[tokio::test]
async fn two_replicas_recording_one_binding_agree_on_one_winner() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let first = StateStore::open(&super::open_sealed(postgres.url(), super::KEY_B).await?).await?;
    let second = StateStore::open(&super::open_sealed(postgres.url(), super::KEY_B).await?).await?;
    let id = FhirResourceId::new("abc")?;
    let one = binding("uid-1");
    let two = binding("uid-2");
    let (left, right) = tokio::join!(
        first.record_binding("Condition", &id, &one),
        second.record_binding("Condition", &id, &two),
    );
    let (left, right) = (left?, right?);
    assert_eq!(left, right, "both replicas answer the binding that stands");
    assert!(left == one || left == two);
    assert_eq!(
        Some(left.clone()),
        first.binding_of("Condition", &id).await?
    );
    assert_eq!(Some(left), second.binding_of("Condition", &id).await?);
    Ok(())
}

/// After a merge in the patient index two Patient parties are one person. The
/// map keeps the person recorded for the party it knew first.
#[tokio::test]
async fn a_person_recorded_for_one_party_is_refused_for_another() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let map = StateStore::open(&super::open_sealed(postgres.url(), super::KEY_B).await?).await?;
    let survivor = PersonId::new("http://example.org/fhir", "pseudonym-a")?;
    let merged = PersonId::new("http://example.org/fhir", "pseudonym-b")?;
    map.record_party("party-a", &survivor).await?;
    map.record_party("party-b", &merged).await?;
    let refused = map.record_party("party-b", &survivor).await;
    assert!(
        matches!(&refused, Err(StoreError::Taken { key }) if key == "party-b"),
        "{refused:?}"
    );
    assert_eq!(Some(merged), map.person_of_party("party-b").await?);
    assert_eq!(
        Some(String::from("party-a")),
        map.party_of(&survivor).await?
    );
    map.forget_party("party-a").await?;
    assert_eq!(None, map.party_of(&survivor).await?);
    map.record_party("party-b", &survivor).await?;
    assert_eq!(Some(survivor), map.person_of_party("party-b").await?);
    Ok(())
}

#[tokio::test]
async fn no_identifier_value_is_stored_in_clear() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = super::open_sealed(postgres.url(), super::KEY_B).await?;
    let map = StateStore::open(&store).await?;
    let person = PersonId::new("http://fhir.nl/fhir/NamingSystem/bsn", BSN)?;
    let ehr = EhrId::new("bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f11")?;
    let id = FhirResourceId::new("patient-1")?;
    assert_eq!(ehr, map.record_ehr(&person, &ehr).await?);
    assert_eq!(Some(ehr.clone()), map.ehr_of(&person).await?);
    assert_eq!(Some(person.clone()), map.person_of(&ehr).await?);
    let identifier = Identifier::new(Some("http://fhir.nl/fhir/NamingSystem/bsn"), BSN);
    map.record_identifier("Patient", &identifier, &id).await?;
    for query in [
        IdentifierQuery::new(SystemMatch::Any, BSN),
        IdentifierQuery::new(
            SystemMatch::Is(String::from("http://fhir.nl/fhir/NamingSystem/bsn")),
            BSN,
        ),
    ] {
        assert_eq!(vec![id.clone()], map.identified("Patient", &query).await?);
    }
    let absent = map
        .identified("Patient", &IdentifierQuery::new(SystemMatch::Absent, BSN))
        .await?;
    assert_eq!(Vec::<FhirResourceId>::new(), absent);
    let clear: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ( \
           SELECT id_hmac AS bytes, ehr_id || namespace AS text FROM person_ehr \
           UNION ALL SELECT person_sealed, ehr_id || key_id FROM ehr_subject \
           UNION ALL SELECT value_hmac, resource_type || system || internal_id FROM resource_identifier \
         ) AS stored \
         WHERE position(convert_to($1, 'UTF8') IN bytes) > 0 OR text LIKE '%' || $1 || '%'",
    )
    .bind(BSN)
    .fetch_one(store.pool())
    .await?;
    assert_eq!(0, clear);
    let rows: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM person_ehr) + (SELECT count(*) FROM ehr_subject) \
         + (SELECT count(*) FROM resource_identifier)",
    )
    .fetch_one(store.pool())
    .await?;
    assert_eq!(3, rows, "the scan read the rows it vouches for");
    Ok(())
}

#[tokio::test]
async fn a_visit_is_found_by_its_number_and_changes_one_revision_at_a_time()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = super::open_sealed(postgres.url(), super::KEY_B).await?;
    let first = StateStore::open(&store).await?;
    let second = StateStore::open(&super::open_sealed(postgres.url(), super::KEY_B).await?).await?;
    let issuer = Issuer::Namespace {
        id: "VISITS",
        facility: "NORTHHOSP",
    };
    let key = Key::of::<VisitRecord>(&first, issuer, "VISIT-0001");
    assert_eq!(None, placed::read::<VisitRecord>(&first, &key).await?);
    let at = "2026-03-01T09:00:00Z".parse()?;
    let open = VisitRecord {
        encounter: None,
        standing: Standing::Open,
        is_unadmitted: false,
        since: at,
        marks: BTreeMap::from([(
            VisitField::Start,
            Mark {
                at,
                holds: Holds::Time(TimeSource::Recorded),
            },
        )]),
        classed: None,
        times: Times::default(),
        places: Places::default(),
        written: Written::default(),
    }
    .stored_as(&FhirResourceId::new("encounter-1")?);
    let cancelled = VisitRecord {
        standing: Standing::Cancelled,
        ..open.clone()
    };
    let (one, two) = tokio::join!(
        placed::write(&first, &key, &open, None),
        placed::write(&second, &key, &open, None),
    );
    assert_eq!(
        1,
        [one?, two?].into_iter().filter(|written| *written).count(),
        "one replica is first"
    );
    let same = Key::of::<VisitRecord>(&second, issuer, "VISIT-0001");
    let read = placed::read::<VisitRecord>(&second, &same)
        .await?
        .ok_or("the visit is known")?;
    assert_eq!(open, read.record);
    let after = Some(read.revision);
    assert!(placed::write(&first, &key, &cancelled, after).await?);
    assert!(
        !placed::write(&second, &key, &open, after).await?,
        "a write that read an older revision changes nothing"
    );
    let read = placed::read::<VisitRecord>(&second, &key)
        .await?
        .ok_or("the visit is known")?;
    assert_eq!(cancelled, read.record);
    let past = "UPDATE placed SET updated_at = now() - interval '6 minutes'";
    sqlx::query(past).execute(store.pool()).await?;
    let old = placed::read::<VisitRecord>(&second, &key).await?;
    let old = old.ok_or("the visit is known")?.age;
    assert!(old >= Duration::from_mins(6), "the store says it: {old:?}");
    let clear: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM placed \
         WHERE position(convert_to($1, 'UTF8') IN number_hmac) > 0 OR state::text LIKE '%' || $1 || '%'",
    )
    .bind("VISIT-0001")
    .fetch_one(store.pool())
    .await?;
    assert_eq!(0, clear, "the number is not stored in clear");
    Ok(())
}

#[tokio::test]
async fn a_store_of_another_derivation_or_lookup_key_refuses_start() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = super::open_sealed(postgres.url(), super::KEY_B).await?;
    StateStore::open(&store).await?;
    let other_key = super::open_sealed(postgres.url(), super::KEY_A).await?;
    assert!(matches!(
        StateStore::open(&other_key).await,
        Err(StoreError::LookupKey)
    ));
    sqlx::query("UPDATE identity_meta SET derivation = derivation - 1")
        .execute(store.pool())
        .await?;
    assert!(matches!(
        StateStore::open(&store).await,
        Err(StoreError::Derivation { .. })
    ));
    let unsealed = super::open(postgres.url()).await?;
    assert!(matches!(
        StateStore::open(&unsealed).await,
        Err(StoreError::Unsealed)
    ));
    Ok(())
}

/// The longest a case waits for the listener.
const WAIT: Duration = Duration::from_secs(10);

#[tokio::test]
async fn one_entry_is_recorded_whole_and_its_first_record_stands() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let map = StateStore::open(&super::open_sealed(postgres.url(), super::KEY_B).await?).await?;
    let key = ExternalResourceId::new("entry-key-1")?;
    let derived = FhirResourceId::new("entry-1")?;
    let identifier = Identifier::new(Some("urn:oid:2.999.1.2"), "synthetic-condition-1");
    let source = SourceVersion::new(
        "Condition",
        ExternalResourceId::new("sender-1")?,
        Some(String::from("1")),
    );
    let first = binding("uid-1");
    let number = SourceIdentifier::new("urn:oid:2.999.1.1", "synthetic-number-1".into())?;
    let (id, stood) = map
        .record_entry(&EntryWrite {
            resource_type: "Condition",
            key: &key,
            derived: &derived,
            binding: &first,
            identifiers: std::slice::from_ref(&identifier),
            source: Some(&source),
            number: Some(&number.clone().into()),
        })
        .await?;
    assert_eq!((derived.clone(), first.clone()), (id.clone(), stood));
    assert_eq!(Some(id.clone()), map.internal_of("Condition", &key).await?);
    assert_eq!(Some(first.clone()), map.binding_of("Condition", &id).await?);
    let query = IdentifierQuery::new(
        SystemMatch::Is(String::from("urn:oid:2.999.1.2")),
        "synthetic-condition-1",
    );
    assert_eq!(vec![id.clone()], map.identified("Condition", &query).await?);
    let consumed = map
        .consumed(&source)
        .await?
        .ok_or("the source is consumed")?;
    assert_eq!(id.as_str(), consumed.internal_id);
    assert_eq!(first.versioned_object_uid, consumed.versioned_object_uid);
    let numbers = map.numbers_of(&first.versioned_object_uid).await?;
    assert_eq!(vec!["synthetic-number-1"], values(&numbers));

    let again = map
        .record_entry(&EntryWrite {
            resource_type: "Condition",
            key: &key,
            derived: &FhirResourceId::new("entry-2")?,
            binding: &binding("uid-2"),
            identifiers: &[],
            source: None,
            number: None,
        })
        .await?;
    assert_eq!((id, first), again, "the first record stands");
    Ok(())
}

#[tokio::test]
async fn the_copy_serves_found_rows_while_listening_and_drops_them_on_a_loss()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = super::open_sealed(postgres.url(), super::KEY_B).await?;
    let map = StateStore::open(&store).await?.with_copy(8);
    let other = StateStore::open(&store).await?;
    let listened = map.listened().ok_or("a copy of eight entries")?;
    store.listeners(&[Arc::clone(&listened)]).spawn();
    assert!(listened.listening_within(WAIT).await);

    let missing = FhirResourceId::new("written-later")?;
    assert_eq!(None, map.binding_of("Condition", &missing).await?);
    other
        .record_binding("Condition", &missing, &binding("uid-later"))
        .await?;
    assert_eq!(
        Some(binding("uid-later")),
        map.binding_of("Condition", &missing).await?,
        "a miss is never copied"
    );

    let id = FhirResourceId::new("copied")?;
    map.record_binding("Condition", &id, &binding("uid-1"))
        .await?;
    sqlx::query("DELETE FROM composition_binding WHERE internal_id = $1")
        .bind(id.as_str())
        .execute(store.pool())
        .await?;
    assert_eq!(
        Some(binding("uid-1")),
        map.binding_of("Condition", &id).await?,
        "a found row is served from the copy"
    );

    sqlx::query(
        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE application_name = $1",
    )
    .bind(SESSION_NAME)
    .execute(store.pool())
    .await?;
    assert!(listened.lost_after(0, WAIT).await);
    assert!(listened.listening_within(WAIT).await);
    assert_eq!(
        None,
        map.binding_of("Condition", &id).await?,
        "a lost session drops the copy"
    );
    Ok(())
}

/// The values of `numbers`, in their order.
fn values(numbers: &[SourceIdentifier]) -> Vec<&str> {
    numbers
        .iter()
        .map(|number| number.value().expose_secret())
        .collect()
}

/// Whether `patient_number` or `composition_number` holds `text` in clear.
async fn in_clear(
    store: &ferrobridge_server::store::Store,
    text: &str,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM ( \
           SELECT number_sealed AS bytes, system || key_id AS text FROM patient_number \
           UNION ALL SELECT number_hmac, versioned_object_uid || system || ehr_id \
           FROM composition_number) AS stored \
         WHERE position(convert_to($1, 'UTF8') IN bytes) > 0 OR text LIKE '%' || $1 || '%')",
    )
    .bind(text)
    .fetch_one(store.pool())
    .await
}

#[tokio::test]
async fn a_number_is_kept_once_and_sealed_for_every_composition_it_came_with()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = super::open_sealed(postgres.url(), super::KEY_B).await?;
    let map = StateStore::open(&store).await?;
    let one = SourceIdentifier::new("urn:oid:2.999.1.1", "synthetic-number-1".into())?;
    let two = SourceIdentifier::new("urn:oid:2.999.1.2", "synthetic-number-2".into())?;
    map.record_number(&binding("uid-1"), &one.clone().into())
        .await?;
    map.record_number(&binding("uid-1"), &one.clone().into())
        .await?;
    map.record_number(&binding("uid-1"), &two.clone().into())
        .await?;
    map.record_number(&binding("uid-2"), &one.clone().into())
        .await?;
    assert_eq!(
        vec!["synthetic-number-1", "synthetic-number-2"],
        values(&map.numbers_of("uid-1").await?),
        "a later version under another number adds its own row"
    );
    assert_eq!(
        vec!["synthetic-number-1"],
        values(&map.numbers_of("uid-2").await?)
    );
    assert!(
        map.numbers_of("uid-unknown").await?.is_empty(),
        "a composition with no row names no number"
    );
    let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM patient_number")
        .fetch_one(store.pool())
        .await?;
    assert_eq!(2, kept, "each number stands once");
    assert!(!in_clear(&store, "synthetic-number").await?);
    Ok(())
}

#[tokio::test]
async fn a_number_goes_with_the_last_composition_it_came_with() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = super::open_sealed(postgres.url(), super::KEY_B).await?;
    let map = StateStore::open(&store).await?;
    let number = SourceIdentifier::new("urn:oid:2.999.1.1", "synthetic-number-1".into())?;
    let kept = async || {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM patient_number")
            .fetch_one(store.pool())
            .await
    };
    map.record_number(&binding("uid-1"), &number.clone().into())
        .await?;
    map.record_number(&binding("uid-2"), &number.clone().into())
        .await?;
    map.forget_numbers(NumbersOf::Composition("uid-1")).await?;
    assert!(map.numbers_of("uid-1").await?.is_empty());
    assert_eq!(1, kept().await?, "another composition still names it");
    map.forget_numbers(NumbersOf::Ehr(&binding("uid-2").ehr_id))
        .await?;
    assert!(map.numbers_of("uid-2").await?.is_empty());
    assert_eq!(0, kept().await?, "no composition names it any more");
    map.record_number(&binding("uid-3"), &number.clone().into())
        .await?;
    map.forget_numbers(NumbersOf::Number(&number)).await?;
    assert!(map.numbers_of("uid-3").await?.is_empty());
    assert_eq!(0, kept().await?);
    Ok(())
}

#[tokio::test]
async fn a_number_forgotten_while_it_is_recorded_again_stands_anew() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = super::open_sealed(postgres.url(), super::KEY_B).await?;
    let map = StateStore::open(&store).await?;
    let number = SourceIdentifier::new("urn:oid:2.999.1.1", "synthetic-number-1".into())?;
    map.record_number(&binding("uid-1"), &number.clone().into())
        .await?;
    let mut forgetting = store.pool().begin().await?;
    sqlx::query("DELETE FROM composition_number")
        .execute(&mut *forgetting)
        .await?;
    sqlx::query("SELECT 1 FROM patient_number FOR UPDATE")
        .execute(&mut *forgetting)
        .await?;
    let again = binding("uid-2");
    let forgotten = async {
        while !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM pg_locks WHERE NOT granted)",
        )
        .fetch_one(store.pool())
        .await?
        {
            tokio::task::yield_now().await;
        }
        sqlx::query("DELETE FROM patient_number")
            .execute(&mut *forgetting)
            .await?;
        forgetting.commit().await
    };
    let came = number.clone().into();
    let (recorded, forgotten) = tokio::join!(map.record_number(&again, &came), forgotten);
    forgotten?;
    recorded?;
    assert_eq!(
        vec!["synthetic-number-1"],
        values(&map.numbers_of("uid-2").await?)
    );
    Ok(())
}

#[tokio::test]
async fn a_number_sealed_under_an_older_key_still_opens() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let number = SourceIdentifier::new("urn:oid:2.999.1.1", "synthetic-number-1".into())?;
    let first = StateStore::open(&super::open_sealed(postgres.url(), super::KEY_B).await?).await?;
    first
        .record_number(&binding("uid-1"), &number.clone().into())
        .await?;
    let rotated =
        StateStore::open(&super::open_rotated(postgres.url(), super::KEY_B).await?).await?;
    assert_eq!(
        vec!["synthetic-number-1"],
        values(&rotated.numbers_of("uid-1").await?)
    );
    Ok(())
}

#[tokio::test]
async fn a_map_without_the_keys_of_the_numbers_refuses_start() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = super::open_unnumbered(postgres.url(), super::KEY_B).await?;
    assert!(matches!(
        StateStore::open(&store).await,
        Err(StoreError::Unnumbered)
    ));
    Ok(())
}

/// A vaccination that is served as `immunization`.
fn dose(immunization: &str) -> Dose {
    Dose {
        immunization: String::from(immunization),
        number: None,
        given: true,
        told: false,
        vaccine: Digest::of(b"vaccine"),
        when: Vec::new(),
        time: None,
        lot: None,
        content: Digest::of(immunization.as_bytes()),
    }
}

/// A registry sends the whole list again, so what a vaccination is compared with
/// stands with the record the vaccination stands in.
#[tokio::test]
async fn a_moved_vaccination_is_compared_in_the_record_it_went_to() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let map = StateStore::open(&super::open_sealed(postgres.url(), super::KEY_B).await?).await?;
    let bound = CompositionBinding {
        resource_type: String::from("Immunization"),
        ..binding("0b1e5a1c-0000-4000-8000-000000000001")
    };
    let (from, to) = (
        EhrId::new(&bound.ehr_id)?,
        EhrId::new("bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f12")?,
    );
    map.record_binding("Immunization", &FhirResourceId::new("moved")?, &bound)
        .await?;
    let row = |ehr: &EhrId| Key::of_ehr::<Vaccinations>(&map, ehr);
    let both = Vaccinations {
        doses: vec![dose("stays"), dose("moved")],
    };
    assert!(placed::write(&map, &row(&from), &both, None).await?);
    let underway = Underway {
        container: bound.versioned_object_uid.clone(),
        from: bound.ehr_id.clone(),
        to: to.as_str().to_owned(),
        contribution: String::from("0b1e5a1c-0000-4000-8000-000000000002"),
        copied: format!("{}::ferrobridge.test::1", bound.versioned_object_uid),
        moved: None,
    };
    assert!(map.plan_move(&underway).await?);
    let copy = HierObjectId::new("0b1e5a1c-0000-4000-8000-000000000003")?;
    let version = format!("{}::ferrobridge.test::1", copy.value());
    map.rebind(&underway, (&copy, &version)).await?;
    for (ehr, expected) in [(&from, "stays"), (&to, "moved")] {
        let held = placed::read::<Vaccinations>(&map, &row(ehr)).await?;
        let held = held.ok_or("a row")?.record.doses;
        assert_eq!(vec![dose(expected)], held);
    }
    Ok(())
}

/// An allergy that is served as `resource`, at the `version` the bridge wrote.
fn allergy(resource: &str, version: &str) -> Allergy {
    Allergy {
        resource: Some(String::from(resource)),
        version: Some(String::from(version)),
        sender: Digest::of(b"sender"),
        number: None,
        allergen: Some(Digest::of(b"allergen")),
        content: Digest::of(b"content"),
        shared: [None, None, None, None],
        at: None,
        listed: true,
        by_change: false,
        is_known: true,
        answered: None,
    }
}

/// The copy is a version of its own, and what somebody else wrote stays theirs.
#[tokio::test]
async fn a_moved_allergy_is_known_in_the_record_it_went_to() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let map = StateStore::open(&super::open_sealed(postgres.url(), super::KEY_B).await?).await?;
    let to = EhrId::new("bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f12")?;
    let row = |ehr: &EhrId| Key::of_ehr::<Allergies>(&map, ehr);
    let mut arrived = Vec::new();
    for (index, is_changed) in [(1, false), (2, true)] {
        let bound = CompositionBinding {
            resource_type: String::from("AllergyIntolerance"),
            ..binding(&format!("0b1e5a1c-0000-4000-8000-00000000001{index}"))
        };
        let from = EhrId::new(&bound.ehr_id)?;
        let moved = format!("moved-{index}");
        let id = FhirResourceId::new(&moved)?;
        map.record_binding("AllergyIntolerance", &id, &bound)
            .await?;
        let first = format!("{}::ferrobridge.test::1", bound.versioned_object_uid);
        let copied = if is_changed {
            format!("{}::ferrobridge.test::2", bound.versioned_object_uid)
        } else {
            first.clone()
        };
        let after = placed::read::<Allergies>(&map, &row(&from)).await?;
        let both = Allergies {
            allergies: vec![allergy("stays", "own"), allergy(&moved, &first)],
        };
        let after = after.map(|held| held.revision);
        assert!(placed::write(&map, &row(&from), &both, after).await?);
        let underway = Underway {
            container: bound.versioned_object_uid.clone(),
            from: bound.ehr_id.clone(),
            to: to.as_str().to_owned(),
            contribution: format!("0b1e5a1c-0000-4000-8000-00000000002{index}"),
            copied,
            moved: None,
        };
        assert!(map.plan_move(&underway).await?);
        let copy = HierObjectId::new(format!("0b1e5a1c-0000-4000-8000-00000000003{index}"))?;
        let version = format!("{}::ferrobridge.test::1", copy.value());
        map.rebind(&underway, (&copy, &version)).await?;
        let left = placed::read::<Allergies>(&map, &row(&from)).await?;
        assert_eq!(
            vec![allergy("stays", "own")],
            left.ok_or("a row")?.record.allergies
        );
        arrived.push(allergy(&moved, if is_changed { &first } else { &version }));
        let held = placed::read::<Allergies>(&map, &row(&to)).await?;
        assert_eq!(arrived, held.ok_or("a row")?.record.allergies);
    }
    Ok(())
}

/// The question on an allergy in words goes with the composition that is moved to the record
/// of the right patient.
#[tokio::test]
async fn a_question_on_words_follows_the_allergy_that_is_moved() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = super::open_sealed(postgres.url(), super::KEY_B).await?;
    let map = StateStore::open(&store).await?;
    let queue = Queue::new(store.pool().clone());
    let to = "bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f12";
    let bound = CompositionBinding {
        resource_type: String::from("AllergyIntolerance"),
        ..binding("0b1e5a1c-0000-4000-8000-000000000011")
    };
    let from = EhrId::new(&bound.ehr_id)?;
    let first = format!("{}::ferrobridge.test::1", bound.versioned_object_uid);
    let stands = Allergy {
        is_known: false,
        ..allergy("words", &first)
    };
    let (sender, allergen) = (Digest::of(b"sender"), Digest::of(b"allergen"));
    let id = FhirResourceId::new("words")?;
    map.record_binding("AllergyIntolerance", &id, &bound)
        .await?;
    let row = Allergies {
        allergies: vec![stands],
    };
    let key = Key::of_ehr::<Allergies>(&map, &from);
    assert!(placed::write(&map, &key, &row, None).await?);
    let keys = [
        (
            words::of_sender(&sender.to_string(), &allergen.to_string()),
            words::IN_WORDS,
            None,
        ),
        (
            words::of_allergy("words"),
            words::IN_WORDS_BESIDE,
            Some(bound.versioned_object_uid.as_str()),
        ),
    ];
    for (record_key, reason_code, composition) in &keys {
        sqlx::query(
            "INSERT INTO failure (lane, record_key, record, reason_code, reason, composition, \
               state) VALUES ('hl7v2', $1, 'M-1', $2, 'read it', $3, 'needs-decision')",
        )
        .bind(record_key)
        .bind(reason_code)
        .bind(composition)
        .execute(store.pool())
        .await?;
    }
    let underway = Underway {
        container: bound.versioned_object_uid.clone(),
        from: bound.ehr_id.clone(),
        to: to.to_owned(),
        contribution: String::from("0b1e5a1c-0000-4000-8000-000000000021"),
        copied: first,
        moved: None,
    };
    assert!(map.plan_move(&underway).await?);
    let copy = HierObjectId::new("0b1e5a1c-0000-4000-8000-000000000031")?;
    let version = format!("{}::ferrobridge.test::1", copy.value());
    map.rebind(&underway, (&copy, &version)).await?;
    for (record_key, _, composition) in &keys {
        let old = queue.question(record_key, &bound.versioned_object_uid);
        assert_eq!(None, old.await?);
        let question = queue.question(record_key, copy.value()).await?;
        assert_eq!(to, question.ok_or("it is asked about")?.ehr);
        let named: Option<String> =
            sqlx::query_scalar("SELECT composition FROM failure WHERE record_key = $1")
                .bind(record_key)
                .fetch_one(store.pool())
                .await?;
        assert_eq!(composition.map(|_| copy.value().to_owned()), named);
    }
    Ok(())
}
