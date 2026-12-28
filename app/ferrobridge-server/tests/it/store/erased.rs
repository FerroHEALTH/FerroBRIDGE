// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the state store holds of an erased composition, EHR or patient goes (GDPR
//! Art 17), and nothing of anybody else. Every id and number is invented.

use std::collections::BTreeMap;
use std::error::Error;

use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::identity::death::{DeathRecord, InVisit};
use ferrobridge_server::identity::erased::{Erased, Forgets as _};
use ferrobridge_server::identity::placed::{self, Digest, Issuer, Key};
use ferrobridge_server::identity::record::{
    CommittedSource, CompositionBinding, Identifier, SourceVersion,
};
use ferrobridge_server::identity::state::StateStore;
use ferrobridge_server::identity::store::{EntryWrite, Store as _};
use ferrobridge_server::identity::vaccination::{Dose, Vaccinations};
use ferrobridge_server::identity::visit::VisitRecord;
use ferrobridge_server::identity::{ExternalResourceId, FhirResourceId, PersonId};
use ferrobridge_server::store::Store;
use ihe_iti::pixm::identifier::SourceIdentifier;

/// The EHR that is erased, and another patient's.
const EHRS: [&str; 2] = [
    "bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f11",
    "bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f22",
];

/// The assigning authority of the numbers.
const SYSTEM: &str = "urn:oid:2.999.1";

/// The tables an erasure reaches, with how many rows each holds.
async fn held(store: &Store) -> Result<BTreeMap<&'static str, i64>, sqlx::Error> {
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
async fn stored(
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
        number: Some(&number(ehr)?),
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

    // The EHR: nothing of the patient is left, and all of the other one is.
    for _again in 0..2 {
        map.forget_erased(Erased::Ehr(EHRS[0])).await?;
        let after = held(&store).await?;
        for table in before.keys() {
            let stays = match *table {
                // The claim is empty and names nobody, until it is a day old.
                "placed" => 5,
                // What the patient index still has to be given stays for each.
                "inbound_work" | "inbound_event" => 3,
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
    assert_eq!([Some(4), Some(2), Some(0), Some(1)], left, "{after:?}");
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
