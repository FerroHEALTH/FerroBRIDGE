// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the state store holds of an erased composition, EHR or patient goes (GDPR
//! Art 17), and nothing of anybody else. Every id and number is invented.

use std::collections::BTreeMap;
use std::error::Error;

use ferrobridge_operator_api::failures::State;
use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::failures::queue::Queue;
use ferrobridge_server::identity::came::{CameUnder, RecordOf};
use ferrobridge_server::identity::death::{DeathRecord, InVisit};
use ferrobridge_server::identity::erased::{Erased, Forgets as _};
use ferrobridge_server::identity::forget::forget;
use ferrobridge_server::identity::person::Person;
use ferrobridge_server::identity::placed::{self, Digest, Issuer, Key};
use ferrobridge_server::identity::record::{
    CommittedSource, CompositionBinding, Identifier, SourceVersion,
};
use ferrobridge_server::identity::state::StateStore;
use ferrobridge_server::identity::store::{EntryWrite, Store as _, StoreError};
use ferrobridge_server::identity::vaccination::{Dose, Vaccinations};
use ferrobridge_server::identity::visit::VisitRecord;
use ferrobridge_server::identity::{ExternalResourceId, FhirResourceId, PersonId};
use ferrobridge_server::shl::store::{Link, LinkStore, Resolution};
use ferrobridge_server::store::Store;
use ihe_iti::pixm::identifier::SourceIdentifier;

/// The EHR that is erased, and another patient's.
pub(super) const EHRS: [&str; 2] = [
    "bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f11",
    "bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f22",
];

/// The assigning authority of the numbers.
pub(super) const SYSTEM: &str = "urn:oid:2.999.1";

/// The tables an erasure reaches, with how many rows each holds.
pub(super) async fn held(store: &Store) -> Result<BTreeMap<&'static str, i64>, sqlx::Error> {
    let mut held = BTreeMap::new();
    for table in [
        "composition_binding",
        "external_internal",
        "resource_identifier",
        "consumed_source",
        "committed_source",
        "person_ehr",
        "ehr_subject",
        "patient_number",
        "composition_number",
        "placed",
        "failure",
        "inbound_work",
        "inbound_event",
    ] {
        let count =
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
                .fetch_one(store.pool())
                .await?;
        held.insert(table, count);
    }
    Ok(held)
}

/// The number of the patient of `ehr`.
fn number(ehr: usize) -> Result<SourceIdentifier, Box<dyn Error>> {
    Ok(SourceIdentifier::new(
        SYSTEM,
        format!("synthetic-number-{ehr}").into(),
    )?)
}

/// The number of a visit, or of a patient, that its sender gave.
const fn issued() -> Issuer<'static> {
    Issuer::Universal {
        id: SYSTEM,
        kind: "system",
    }
}

/// Stores the composition `one` of the patient `ehr`, with the visit it was stored for
/// and the failure listed of it.
pub(super) async fn stored(
    (store, map): (&Store, &StateStore),
    ehr: usize,
    one: &str,
) -> Result<(), Box<dyn Error>> {
    let ehr_id = EhrId::new(EHRS[ehr])?;
    let source = SourceVersion::new(
        "Encounter",
        ExternalResourceId::new(&format!("sent-{one}"))?,
        Some(String::from("1")),
    );
    map.record_ehr(
        &PersonId::new("urn:oid:2.999.30", &format!("pseudonym-{ehr}"))?,
        &ehr_id,
    )
    .await?;
    map.record_entry(&EntryWrite {
        resource_type: "Encounter",
        key: &ExternalResourceId::new(&format!("key-{one}"))?,
        derived: &FhirResourceId::new(&format!("encounter-{one}"))?,
        binding: &CompositionBinding {
            ehr_id: ehr_id.as_str().to_owned(),
            versioned_object_uid: format!("uid-{one}"),
            template_id: String::from("t"),
            resource_type: String::from("Encounter"),
            entry_path: String::from("/content[1]"),
            split: 0,
            context: String::from("c"),
            derivation: None,
            created: None,
        },
        identifiers: &[Identifier::new(Some(SYSTEM), one)],
        source: Some(&source),
        number: Some(&number(ehr)?.into()),
    })
    .await?;
    map.record_committed(
        &source,
        &CommittedSource {
            ehr_id: ehr_id.as_str().to_owned(),
            contribution_uid: format!("contribution-{one}"),
        },
    )
    .await?;
    let visit = Key::of::<VisitRecord>(map, issued(), one);
    sqlx::query(
        "INSERT INTO placed (kind, number_hmac, revision, state) \
         VALUES ('visit', $1, 1, jsonb_build_object('encounter', $2::text))",
    )
    .bind(visit.digest())
    .bind(format!("encounter-{one}"))
    .execute(store.pool())
    .await?;
    sqlx::query(
        "INSERT INTO failure (lane, record_key, record, reason_code, reason, composition, state) \
         VALUES ('hl7v2', $1, 'r', 'c', 'r', $2, 'parked')",
    )
    .bind(format!("message-{one}"))
    .bind(format!("uid-{one}::synthetic.cdr::1"))
    .execute(store.pool())
    .await?;
    Ok(())
}

/// Stores what messages told of the patient `ehr`: their death, known from the visit
/// `visit`, a vaccination stored in each of `doses`, a claim, and an applied event.
async fn told(
    (store, map): (&Store, &StateStore),
    ehr: usize,
    (visit, doses): (&str, &[&str]),
) -> Result<(), Box<dyn Error>> {
    let named = Digest::of(Key::of::<VisitRecord>(map, issued(), visit).digest());
    let seen = InVisit {
        at: "2026-03-01T09:00:00Z".parse()?,
        dead: true,
    };
    let death = DeathRecord {
        visits: BTreeMap::from([(named, seen)]),
        ..DeathRecord::default()
    };
    let value = format!("synthetic-number-{ehr}");
    let key = Key::of::<DeathRecord>(map, issued(), &value);
    assert!(placed::write(map, &key, &death, None).await?, "the death");
    let row = Vaccinations {
        doses: doses
            .iter()
            .map(|one| Dose {
                immunization: format!("encounter-{one}"),
                number: None,
                given: true,
                told: true,
                vaccine: Digest::of(b"v"),
                when: Vec::new(),
                time: None,
                lot: None,
                content: Digest::of(one.as_bytes()),
            })
            .collect(),
    };
    let key = Key::of_ehr::<Vaccinations>(map, &EhrId::new(EHRS[ehr])?);
    assert!(placed::write(map, &key, &row, None).await?, "the doses");
    sqlx::query(
        "INSERT INTO placed (kind, number_hmac, revision, state) VALUES ('underway', \
         sha256(convert_to($1, 'UTF8')), 1, jsonb_build_object('by', jsonb_build_object( \
           'contribution', $1, 'ehrs', jsonb_build_array($1)), 'let_go', '[]'::jsonb))",
    )
    .bind(EHRS[ehr])
    .execute(store.pool())
    .await?;
    let source: uuid::Uuid = sqlx::query_scalar(
        "INSERT INTO inbound_source (name, kind, enabled, version, document, updated_by) \
         VALUES ('source-' || $1::text, 'mllp', true, 1, '{}', 'nobody') RETURNING id",
    )
    .bind(&value)
    .fetch_one(store.pool())
    .await?;
    for (entity, state) in [(value.as_str(), "done"), ("synthetic-waiting", "pending")] {
        sqlx::query(
            "WITH event AS (INSERT INTO inbound_event \
               (source_id, dedupe_key, tenant, entity_key, change) \
               VALUES ($1, sha256(convert_to($3, 'UTF8')), $2, $3, 'upsert')) \
             INSERT INTO inbound_work (source_id, tenant, entity_key, generation, change, state) \
             VALUES ($1, $2, $3, 1, 'upsert', $4)",
        )
        .bind(source)
        .bind(SYSTEM)
        .bind(entity)
        .bind(state)
        .execute(store.pool())
        .await?;
    }
    Ok(())
}

#[tokio::test]
async fn an_erasure_takes_what_is_kept_of_it_and_nothing_else() -> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = super::sealed_store().await? else {
        return Ok(());
    };
    let map = StateStore::open(&store).await?;
    let both = (&store, &map);
    for (ehr, one) in [(0, "a"), (0, "b"), (1, "c")] {
        stored(both, ehr, one).await?;
    }
    told(both, 0, ("a", &["a", "b"])).await?;
    told(both, 1, ("c", &["c"])).await?;
    let before = held(&store).await?;
    assert_eq!(Some(&9), before.get("placed"), "{before:?}");

    // One composition: the death stays, and so does the vaccination of the other one.
    for _again in 0..2 {
        map.forget_erased(Erased::Composition("uid-a")).await?;
        let after = held(&store).await?;
        let one_less = [
            "composition_binding",
            "external_internal",
            "resource_identifier",
            "consumed_source",
            "committed_source",
            "composition_number",
            "placed",
            "failure",
        ];
        for (table, count) in &before {
            let gone = i64::from(one_less.contains(table));
            assert_eq!(Some(&(count - gone)), after.get(table), "{table}");
        }
        let key = Key::of_ehr::<Vaccinations>(&map, &EhrId::new(EHRS[0])?);
        let row = placed::read::<Vaccinations>(&map, &key).await?;
        let doses = row.ok_or("the row stays")?.record.doses;
        let left: Vec<&str> = doses.iter().map(|one| one.immunization.as_str()).collect();
        assert_eq!(vec!["encounter-b"], left);
    }

    // The EHR: what is known of the death and what the index was given of the patient stay
    // for the index to end, and all of the other patient does.
    for _again in 0..2 {
        map.forget_erased(Erased::Ehr(EHRS[0])).await?;
        let after = held(&store).await?;
        for table in before.keys() {
            let stays = match *table {
                // The claim is empty and names nobody, until it is a day old.
                "placed" => 6,
                "inbound_work" | "inbound_event" => 4,
                _ => 1,
            };
            assert_eq!(Some(&stays), after.get(table), "{table}");
        }
        let other = EhrId::new(EHRS[1])?;
        assert!(map.person_of(&other).await?.is_some(), "the other patient");
        assert_eq!(1, map.numbers_of("uid-c").await?.len());
    }
    map.forget_erased(Erased::Ehr("nobody-knows-this-one"))
        .await?;

    // The patient index deletes the other one, whose record stays.
    map.forget_patient(&number(1)?).await?;
    let after = held(&store).await?;
    let left = ["placed", "inbound_work", "patient_number", "person_ehr"];
    let left = left.map(|table| after.get(table).copied());
    assert_eq!([Some(5), Some(3), Some(0), Some(1)], left, "{after:?}");
    // And the one whose EHR was erased before. What the index was not given yet stays.
    map.forget_patient(&number(0)?).await?;
    let after = held(&store).await?;
    let left = ["placed", "inbound_work", "inbound_event"];
    let left = left.map(|table| after.get(table).copied());
    assert_eq!([Some(4), Some(2), Some(2)], left, "{after:?}");
    Ok(())
}

/// Returns the key of what is known of the death of the patient `value` names.
fn death_of(map: &StateStore, value: &str) -> Key {
    Key::of::<DeathRecord>(map, issued(), value)
}

/// An erased EHR takes no death: the patient may have another EHR, the result in it may
/// have been of a patient of an undone merge that nobody checked yet, and the number may
/// have been given to somebody else since.
#[tokio::test]
async fn a_death_stays_when_an_ehr_goes() -> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = super::sealed_store().await? else {
        return Ok(());
    };
    let map = StateStore::open(&store).await?;
    let both = (&store, &map);
    stored(both, 0, "a").await?;
    stored(both, 1, "b").await?;
    // The first number stands in the other EHR too, and the second one in the erased EHR
    // alone, as after an undone merge.
    for (ehr, one, value) in [(1, "b", 0), (0, "a", 3)] {
        let binding = map
            .binding_of(
                "Encounter",
                &FhirResourceId::new(&format!("encounter-{one}"))?,
            )
            .await?
            .ok_or("the binding")?;
        assert_eq!(EHRS[ehr], binding.ehr_id);
        map.record_number(&binding, &number(value)?.into()).await?;
    }
    let visit = Digest::of(Key::of::<VisitRecord>(&map, issued(), "a").digest());
    let dead = InVisit {
        at: "2026-03-01T09:00:00Z".parse()?,
        dead: true,
    };
    let died = DeathRecord {
        visits: BTreeMap::from([(visit, dead)]),
        ..DeathRecord::default()
    };
    // The third is the number of a patient who has no composition yet.
    let patients = [
        "synthetic-number-0",
        "synthetic-number-3",
        "synthetic-number-4",
    ];
    for patient in patients {
        assert!(placed::write(&map, &death_of(&map, patient), &died, None).await?);
    }

    map.forget_erased(Erased::Ehr(EHRS[0])).await?;
    assert_eq!(0, map.numbers_of("uid-a").await?.len());
    assert_eq!(2, map.numbers_of("uid-b").await?.len());
    for patient in patients {
        let known = placed::read::<DeathRecord>(&map, &death_of(&map, patient)).await?;
        let known = known.ok_or_else(|| format!("{patient}: the death stays"))?;
        assert_eq!(died, known.record, "{patient}");
        assert_eq!(1, known.revision, "{patient}");
    }
    Ok(())
}

/// The base the facade of the cases is served at.
const BASE: &str = "https://bridge.example.org/fhir";

/// Shares a health link of `owner`, with one file.
async fn share(store: &Store, owner: &str) -> Result<(), sqlx::Error> {
    sqlx::query(
        "WITH link AS (INSERT INTO shl_link (id_hash, handle_hash, handle_key_id, \
           handle_sealed, owner, expires, record) VALUES (convert_to($1, 'UTF8'), \
           convert_to($1, 'UTF8'), 'test', 'x', $1, 1, '{}') RETURNING id_hash) \
         INSERT INTO shl_file (id_hash, position, jwe) SELECT id_hash, 0, 'jwe' FROM link",
    )
    .bind(owner)
    .execute(store.pool())
    .await?;
    Ok(())
}

/// Returns the ids of the resources kept for apps and the owners of the links.
async fn kept_for_apps(store: &Store) -> Result<(Vec<String>, Vec<String>), sqlx::Error> {
    let resources = sqlx::query_scalar("SELECT id FROM owned_resource ORDER BY id")
        .fetch_all(store.pool())
        .await?;
    let links = sqlx::query_scalar(
        "SELECT owner FROM shl_link JOIN shl_file USING (id_hash) ORDER BY owner",
    )
    .fetch_all(store.pool())
    .await?;
    Ok((resources, links))
}

#[tokio::test]
async fn what_apps_and_links_hold_goes_with_the_patient_and_no_other_one()
-> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = super::sealed_store().await? else {
        return Ok(());
    };
    let map = StateStore::open(&store).await?.served_at(BASE);
    stored((&store, &map), 0, "a").await?;
    stored((&store, &map), 1, "b").await?;
    let kept = [
        (
            "Basic",
            "own",
            "subject",
            format!("{BASE}/Patient/pseudonym-0"),
        ),
        ("Task", "own", "for", String::from("Patient/pseudonym-0")),
        (
            "Task",
            "elsewhere",
            "for",
            String::from("https://other.example.org/Patient/pseudonym-0"),
        ),
        (
            "Basic",
            "other",
            "subject",
            format!("{BASE}/Patient/pseudonym-1"),
        ),
        (
            "Basic",
            "longer",
            "subject",
            format!("{BASE}/Patient/pseudonym-00"),
        ),
        (
            "Basic",
            "clinician",
            "subject",
            format!("{BASE}/Practitioner/pseudonym-0"),
        ),
        (
            "Basic",
            "party",
            "subject",
            format!("{BASE}/Patient/party-a"),
        ),
    ];
    for (kind, id, member, reference) in &kept {
        sqlx::query(
            "INSERT INTO owned_resource (resource_type, id, version, body) VALUES ($1, $2, 1, \
             jsonb_build_object($3::text, jsonb_build_object('reference', $4::text)))",
        )
        .bind(kind)
        .bind(id)
        .bind(member)
        .bind(reference)
        .execute(store.pool())
        .await?;
    }
    for owner in ["pseudonym-0", "pseudonym-1", "party-a"] {
        share(&store, owner).await?;
    }

    forget(&map, (None, None), Erased::Composition("uid-a")).await?;
    assert_eq!((7, 3), {
        let (resources, links) = kept_for_apps(&store).await?;
        (resources.len(), links.len())
    });
    forget(&map, (None, None), Erased::Ehr(EHRS[0])).await?;
    let (resources, links) = kept_for_apps(&store).await?;
    assert_eq!(
        vec!["clinician", "elsewhere", "longer", "other", "party"],
        resources
    );
    assert_eq!(vec!["party-a", "pseudonym-1"], links);
    let person = PersonId::new("urn:oid:2.999.30", "pseudonym-2")?;
    let other = PersonId::new("urn:oid:2.999.30", "pseudonym-1")?;
    map.record_party("party-a", &person).await?;
    map.record_party("party-b", &other).await?;
    forget(&map, (None, None), Erased::Party("party-a")).await?;
    assert_eq!(None, map.person_of_party("party-a").await?);
    assert_eq!(Some(other), map.person_of_party("party-b").await?);
    let (resources, links) = kept_for_apps(&store).await?;
    assert_eq!(vec!["clinician", "elsewhere", "longer", "other"], resources);
    assert_eq!(vec!["pseudonym-1"], links);
    Ok(())
}

/// The trail of a link says how it ended, as it does for an expiry or a revocation.
#[tokio::test]
async fn a_link_that_ends_with_an_erased_record_is_in_the_audit_trail() -> Result<(), Box<dyn Error>>
{
    let Some((_postgres, store)) = super::sealed_store().await? else {
        return Ok(());
    };
    let map = StateStore::open(&store).await?;
    stored((&store, &map), 0, "a").await?;
    let links = LinkStore::open(&store)?;
    for (id, handle, owner) in [
        ("manifest-0", "handle-0", "pseudonym-0"),
        ("manifest-1", "handle-1", "pseudonym-1"),
    ] {
        let link = Link {
            handle: handle.to_owned(),
            owner: owner.to_owned(),
            created: 0,
            expires: 1_000_000,
            label: None,
            resolution: Resolution::Direct,
            passcode: None,
            attempts_left: 1,
            answers_left: 1,
            files: Vec::new(),
            outstanding: 0,
        };
        links.create(id, &link, &[]).await?;
    }
    let arr = crate::audit::repository().await;
    let cdr = "http://cdr.invalid/".parse()?;
    let log = crate::audit::access_log(&arr, &store, &cdr, None).await?;
    for _repeat in 0..2 {
        forget(&map, (None, Some(log.as_ref())), Erased::Ehr(EHRS[0])).await?;
    }
    let records = crate::audit::records(&arr, 1).await?;
    assert_eq!(1, records.len(), "a repeat ends nothing");
    let record = records[0].to_string();
    for named in ["handle-0", "pseudonym-0", "erased"] {
        assert!(record.contains(named), "{named}: {record}");
    }
    assert_eq!(1, links.list("pseudonym-1", 0).await?.len());
    Ok(())
}

#[tokio::test]
async fn the_entry_of_a_record_whose_numbers_were_not_kept_goes_with_it()
-> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = super::sealed_store().await? else {
        return Ok(());
    };
    let map = StateStore::open(&store).await?;
    for ehr in EHRS {
        sqlx::query(
            "INSERT INTO failure (lane, record_key, record, reason_code, reason, state) \
             VALUES ('patient-record', $1, 'r', 'number-not-kept', 'r', 'parked')",
        )
        .bind(format!("{ehr}/number-not-kept"))
        .execute(store.pool())
        .await?;
    }
    map.forget_erased(Erased::Ehr(EHRS[0])).await?;
    let left: Vec<String> = sqlx::query_scalar("SELECT record_key FROM failure")
        .fetch_all(store.pool())
        .await?;
    assert_eq!(vec![format!("{}/number-not-kept", EHRS[1])], left);
    Ok(())
}

/// A row this version cannot read stops the erasure it belongs to, whole, and no other.
#[tokio::test]
async fn an_unreadable_row_stops_its_own_erasure_alone() -> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = super::sealed_store().await? else {
        return Ok(());
    };
    let map = StateStore::open(&store).await?;
    stored((&store, &map), 0, "a").await?;
    stored((&store, &map), 1, "b").await?;
    sqlx::query(
        "INSERT INTO placed (kind, number_hmac, revision, state) VALUES ('document', \
         sha256('synthetic'), 1, '{\"documents\": [{\"reference\": \"encounter-a\", \
         \"newer\": 1}]}')",
    )
    .execute(store.pool())
    .await?;
    let before = held(&store).await?;
    let refused = map.forget_erased(Erased::Ehr(EHRS[0])).await;
    assert!(
        matches!(refused, Err(StoreError::Record { .. })),
        "{refused:?}"
    );
    assert_eq!(before, held(&store).await?, "nothing of it went");
    map.forget_erased(Erased::Ehr(EHRS[1])).await?;
    assert!(map.person_of(&EhrId::new(EHRS[1])?).await?.is_none());
    Ok(())
}

#[tokio::test]
async fn a_store_that_cannot_be_reached_fails_the_erasure() -> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = super::sealed_store().await? else {
        return Ok(());
    };
    let map = StateStore::open(&store).await?;
    stored((&store, &map), 0, "a").await?;
    store.pool().close().await;
    for erased in [
        Erased::Composition("uid-a"),
        Erased::Ehr(EHRS[0]),
        Erased::Party("party-a"),
    ] {
        assert!(map.forget_erased(erased).await.is_err(), "{erased:?}");
    }
    assert!(map.forget_patient(&number(0)?).await.is_err());
    Ok(())
}

/// The sender replaced the words of a patient, whose message the entry still names. The entry of
/// another sender keeps its message.
#[tokio::test]
async fn the_message_of_an_erased_patient_is_named_no_more() -> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = super::sealed_store().await? else {
        return Ok(());
    };
    let map = StateStore::open(&store).await?;
    for (ehr, uid) in EHRS.into_iter().zip(["uid-a", "uid-b"]) {
        super::in_words(&store, (uid, ehr)).await?;
    }
    sqlx::query(
        "INSERT INTO failure (lane, record_key, record, reason_code, reason, state) \
         SELECT 'hl7v2', 'allergy/' || words || '/allergy-stored-in-words', words, \
           'allergy-stored-in-words', 'read it', 'dismissed' \
         FROM UNNEST(ARRAY['aa/bb', 'aa/dd', 'ee/bb']) AS words",
    )
    .execute(store.pool())
    .await?;
    map.forget_erased(Erased::Ehr(EHRS[0])).await?;
    let named: Vec<String> = sqlx::query_scalar("SELECT record FROM failure ORDER BY record_key")
        .fetch_all(store.pool())
        .await?;
    assert_eq!(vec!["erased", "erased", "ee/bb"], named);
    Ok(())
}

/// Entries that name nobody, which the upgrade leaves open for a person: the erasure of a patient
/// with other words closes none of them.
#[tokio::test]
async fn an_erasure_closes_no_entry_on_the_words_of_others() -> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = super::sealed_store().await? else {
        return Ok(());
    };
    let map = StateStore::open(&store).await?;
    super::in_words(&store, ("uid-a", EHRS[0])).await?;
    sqlx::query(
        "INSERT INTO failure (lane, record_key, record, reason_code, reason, state) \
         SELECT 'hl7v2', 'allergy/' || words || '/allergy-stored-in-words', 'M-1', \
           'allergy-stored-in-words', 'read it', 'needs-decision' \
         FROM UNNEST(ARRAY['aa/bb', 'aa/ff', 'ee/bb']) AS words",
    )
    .execute(store.pool())
    .await?;
    map.forget_erased(Erased::Ehr(EHRS[0])).await?;
    let states: Vec<String> = sqlx::query_scalar("SELECT state FROM failure ORDER BY record_key")
        .fetch_all(store.pool())
        .await?;
    assert_eq!(vec!["resolved", "needs-decision", "needs-decision"], states);
    Ok(())
}

/// An entry on the words of a sender asks about two patients. The erasure of one leaves the
/// question about the other and nothing of the one that is gone, and that of both ends it.
#[tokio::test]
async fn an_entry_on_words_stays_for_the_patient_who_is_left() -> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = super::sealed_store().await? else {
        return Ok(());
    };
    let map = StateStore::open(&store).await?;
    for (ehr, uid) in EHRS.into_iter().zip(["uid-a", "uid-b"]) {
        super::in_words(&store, (uid, ehr)).await?;
    }
    sqlx::query(
        "WITH words AS ( \
           INSERT INTO failure (lane, record_key, record, reason_code, reason, state) \
           VALUES ('hl7v2', 'allergy/aa/bb/allergy-stored-in-words', 'M-1', \
             'allergy-stored-in-words', 'read it', 'needs-decision') RETURNING id) \
         INSERT INTO failure_history (failure_id, kind, detail) \
         SELECT id, 'refused', detail FROM words, \
           UNNEST(ARRAY['it stands in uid-a', 'it stands in uid-b']) AS detail",
    )
    .execute(store.pool())
    .await?;
    let queue = Queue::new(store.pool().clone());
    let id: i64 = sqlx::query_scalar("SELECT id FROM failure")
        .fetch_one(store.pool())
        .await?;
    let id = u64::try_from(id)?;
    for (erased, left, state) in [
        (EHRS[0], vec!["uid-b"], State::NeedsDecision),
        (EHRS[1], vec![], State::Resolved),
    ] {
        map.forget_erased(Erased::Ehr(erased)).await?;
        let entry = queue.one(id).await?.ok_or("the entry stays")?;
        // It may name the last message of the one that is gone.
        assert_eq!("erased", entry.summary.record);
        let asks: Vec<&str> = (entry.asks.iter())
            .map(|one| one.composition.as_str())
            .collect();
        assert_eq!((left, state), (asks, entry.summary.state));
        let mut history = entry.history.iter().filter_map(|one| one.detail.as_deref());
        assert!(
            !history.any(|one| one.contains(if erased == EHRS[0] { "uid-a" } else { "uid-b" })),
            "{:?}",
            entry.history
        );
    }
    Ok(())
}

/// A patient who was merged into another one is named beside the number of what came in then. The
/// erasure of their own record takes that name out, and the other record keeps the rest.
#[tokio::test]
async fn an_erased_patient_is_no_longer_named_beside_the_number_of_another()
-> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = super::sealed_store().await? else {
        return Ok(());
    };
    let map = StateStore::open(&store).await?;
    let both = (&store, &map);
    stored(both, 0, "a").await?;
    stored(both, 1, "b").await?;
    let person = |ehr: usize| PersonId::new("urn:oid:2.999.30", &format!("pseudonym-{ehr}"));
    let survivor = Person::new(person(1)?, [person(0)?]);
    let id = FhirResourceId::new("encounter-b")?;
    let stands = map.binding_of("Encounter", &id).await?;
    let binding = stands.ok_or("the binding")?;
    let came = CameUnder::new(number(3)?, &survivor);
    map.record_number(&binding, &came).await?;
    assert_eq!(RecordOf::Joined, map.whose("uid-b", &person(0)?).await?);
    assert_eq!(RecordOf::Own, map.whose("uid-b", &person(1)?).await?);
    assert_eq!(RecordOf::Another, map.whose("uid-b", &person(2)?).await?);

    map.forget_erased(Erased::Ehr(EHRS[0])).await?;
    assert_eq!(RecordOf::Another, map.whose("uid-b", &person(0)?).await?);
    assert_eq!(2, map.numbers_of("uid-b").await?.len());
    Ok(())
}
