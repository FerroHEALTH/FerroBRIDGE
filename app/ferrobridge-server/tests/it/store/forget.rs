// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ferrobridge forget` over the state store: it asks the CDR or the patient index
//! first, takes what was named and nothing of anybody else, and is recorded with who
//! asked and why (GDPR Art 17). Every id and number is invented.

use std::collections::BTreeMap;
use std::error::Error;

use ferrobridge_server::cli::{Forget, Order};
use ferrobridge_server::config::{Config, Process};
use ferrobridge_server::erasure::{Eraser, ErasureError, Named};
use ferrobridge_server::identity::state::StateStore;
use ferrobridge_server::identity::store::Store as _;
use ferrobridge_server::store::Store;
use ferrobridge_testkit::containers::Postgres;
use wiremock::{Mock, MockServer, ResponseTemplate, matchers};

use super::erased::{EHRS, SYSTEM, held, stored};
use crate::support::{PIX_PATH, PSEUDONYM_DOMAIN, pseudonym_answer};

/// A store with a composition `a` and `b` of one patient and `c` of another, the servers
/// the command asks, which hold nothing, and the command.
struct Desk {
    /// The store.
    store: Store,
    /// The identity map in it.
    map: StateStore,
    /// The CDR and the patient index.
    server: MockServer,
    /// The command.
    eraser: Eraser,
    /// The database, held so it stays.
    _postgres: Postgres,
}

/// One step as the record of the operators' steps keeps it.
type Step = (String, String, String, Option<String>, i32);

impl Desk {
    /// Opens it, `None` unless the harness is admitted.
    async fn open() -> Result<Option<Self>, Box<dyn Error>> {
        let Some((postgres, store)) = super::sealed_store().await? else {
            return Ok(None);
        };
        let map = StateStore::open(&store).await?;
        for (ehr, one) in [(0, "a"), (0, "b"), (1, "c")] {
            stored((&store, &map), ehr, one).await?;
        }
        let server = MockServer::start().await;
        let text = format!(
            "[state]\nurl = \"{state}\"\n\n\
             [state.seal]\nlookup_key = \"{lookup}\"\n\n\
             [[state.seal.keys]]\nid = \"test\"\nkey = \"{seal}\"\n\n\
             [[state.numbers.keys]]\nid = \"numbers\"\nkey = \"{lookup}\"\n\n\
             [cdr]\nendpoint.url = \"{server}/\"\n\n\
             [identity_source]\npseudonym_domain = \"{PSEUDONYM_DOMAIN}\"\n\
             source_domains = [\"{SYSTEM}\"]\nendpoint.url = \"{server}/pix\"\n",
            state = postgres.url(),
            lookup = super::KEY_B,
            seal = super::KEY_A,
            server = server.uri(),
        );
        let settings =
            Config::from_sources(Some(&text), &BTreeMap::new())?.resolve(Process::Job)?;
        let eraser = Eraser::open(&settings).await?;
        Ok(Some(Self {
            store,
            map,
            server,
            eraser,
            _postgres: postgres,
        }))
    }

    /// Runs the confirmed `command`.
    async fn run(&self, command: &Forget) -> Result<(), ErasureError> {
        let (named, order) = Named::of(command)?;
        self.eraser.forget(&named, &order).await
    }

    /// Has the CDR answer `status` for `path`.
    async fn answers(&self, path: &str, answer: ResponseTemplate) {
        Mock::given(matchers::method("GET"))
            .and(matchers::path(path))
            .respond_with(answer)
            .mount(&self.server)
            .await;
    }

    /// Has the CDR hold the EHR `ehr`.
    async fn holds(&self, ehr: &str) {
        let body = crate::facade::ehr_body();
        self.answers(
            &format!("/ehr/{ehr}"),
            ResponseTemplate::new(200).set_body_raw(body, "application/json"),
        )
        .await;
    }

    /// Has the patient index answer every question with `answer`.
    async fn index_answers(&self, answer: ResponseTemplate) {
        Mock::given(matchers::method("POST"))
            .and(matchers::path(PIX_PATH))
            .respond_with(answer)
            .mount(&self.server)
            .await;
    }

    /// Returns the steps the record holds, the oldest first.
    async fn steps(&self) -> Result<Vec<Step>, sqlx::Error> {
        sqlx::query_as(
            "SELECT actor, action, object, reason, status FROM operator_action ORDER BY id",
        )
        .fetch_all(self.store.pool())
        .await
    }
}

/// Who asks for it and why.
fn order() -> Order {
    Order {
        operator: String::from("operator-1"),
        reason: String::from("request 12"),
        confirm: true,
    }
}

/// The command for the EHR `ehr`.
fn ehr(ehr: &str) -> Forget {
    Forget::Ehr {
        ehr_id: ehr.to_owned(),
        order: order(),
        control_ehr: None,
    }
}

/// The command for the EHR `ehr`, naming `control` as one the CDR holds.
fn ehr_beside(ehr: &str, control: &str) -> Forget {
    Forget::Ehr {
        ehr_id: ehr.to_owned(),
        order: order(),
        control_ehr: Some(control.to_owned()),
    }
}

/// The command for the composition `uid`.
fn composition(uid: &str) -> Forget {
    Forget::Composition {
        uid: uid.to_owned(),
        order: order(),
        control_ehr: None,
    }
}

/// The two rows a step leaves: that it was begun, and that it is done.
fn done(action: &str, object: &str) -> [Step; 2] {
    [202, 200].map(|status| {
        (
            String::from("operator-1"),
            action.to_owned(),
            object.to_owned(),
            Some(String::from("request 12")),
            status,
        )
    })
}

#[tokio::test]
async fn an_ehr_the_cdr_does_not_hold_is_forgotten_and_recorded() -> Result<(), Box<dyn Error>> {
    let Some(desk) = Desk::open().await? else {
        return Ok(());
    };
    desk.holds(EHRS[1]).await;
    let before = held(&desk.store).await?;
    let (named, _) = Named::of(&ehr(EHRS[0]))?;
    let asked = desk.eraser.asks(&named)?;
    assert!(asked.contains(&desk.server.uri()), "{asked}");
    assert!(asked.contains(EHRS[0]), "{asked}");
    desk.eraser.check(&named).await?;
    assert_eq!(before, held(&desk.store).await?, "asking changes nothing");
    assert_eq!(Vec::<Step>::new(), desk.steps().await?);

    // Twice, and one the bridge never knew: each is answered the same.
    let unknown = "bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f33";
    let mut steps = Vec::new();
    for id in [EHRS[0], EHRS[0], unknown] {
        desk.run(&ehr(id)).await?;
        steps.extend(done("forget-ehr", &format!("ehr_id={id}")));
        let after = held(&desk.store).await?;
        for table in ["composition_binding", "person_ehr", "patient_number"] {
            assert_eq!(Some(&1), after.get(table), "{table}: the other patient");
        }
    }
    assert_eq!(steps, desk.steps().await?);
    assert_eq!(1, desk.map.numbers_of("uid-c").await?.len());
    Ok(())
}

#[tokio::test]
async fn what_the_cdr_still_holds_is_kept() -> Result<(), Box<dyn Error>> {
    let Some(desk) = Desk::open().await? else {
        return Ok(());
    };
    let before = held(&desk.store).await?;
    let (id, [other, gone]) = (EHRS[0], [EHRS[1], "uid-b"]);
    desk.holds(id).await;
    desk.answers(&format!("/ehr/{other}"), ResponseTemplate::new(503))
        .await;
    // A deleted composition is read again in an earlier version, so it is not erased.
    desk.answers(
        &format!("/ehr/{id}/composition/uid-a"),
        ResponseTemplate::new(204),
    )
    .await;
    assert!(matches!(desk.run(&ehr(id)).await, Err(ErasureError::Held)));
    assert!(matches!(
        desk.run(&ehr(other)).await,
        Err(ErasureError::Cdr(_))
    ));
    assert!(matches!(
        desk.run(&composition("uid-a")).await,
        Err(ErasureError::Held)
    ));
    assert_eq!(before, held(&desk.store).await?);
    assert!(desk.steps().await?.is_empty(), "no step was taken");

    desk.run(&composition(gone)).await?;
    let after = held(&desk.store).await?;
    assert_eq!(Some(&2), after.get("composition_binding"));
    assert_eq!(
        done("forget-composition", "composition=uid-b").to_vec(),
        desk.steps().await?
    );
    Ok(())
}

/// A composition a person still has to judge may be another patient's, and so may one that
/// is half way to another record.
#[tokio::test]
async fn what_waits_for_a_person_is_named_and_kept() -> Result<(), Box<dyn Error>> {
    let Some(desk) = Desk::open().await? else {
        return Ok(());
    };
    let key = format!("{}/uid-a/person", EHRS[0]);
    sqlx::query(
        "INSERT INTO failure (lane, record_key, record, reason_code, reason, composition, state) \
         VALUES ('patient-record', $1, 'r', 'c', 'r', 'uid-a', 'parked')",
    )
    .bind(&key)
    .execute(desk.store.pool())
    .await?;
    sqlx::query(
        "INSERT INTO composition_move (versioned_object_uid, from_ehr_id, to_ehr_id, \
         contribution_uid, copied_version) VALUES ('uid-b', $1, $2, 'c', 'uid-b::cdr::1')",
    )
    .bind(EHRS[0])
    .bind(EHRS[1])
    .execute(desk.store.pool())
    .await?;
    let before = held(&desk.store).await?;
    let (judged, moved) = (format!("patient-record {key}"), "move of uid-b");
    for (command, named) in [
        (ehr(EHRS[0]), vec![moved, judged.as_str()]),
        (ehr(EHRS[1]), vec![moved]),
        (composition("uid-a"), vec![judged.as_str()]),
        (composition("uid-b"), vec![moved]),
    ] {
        match desk.run(&command).await {
            Err(ErasureError::Unsettled(open)) => assert_eq!(named, open, "{command:?}"),
            other => return Err(format!("{command:?}: {other:?}").into()),
        }
    }
    assert_eq!(before, held(&desk.store).await?);

    sqlx::query("UPDATE failure SET state = 'dismissed' WHERE lane = 'patient-record'")
        .execute(desk.store.pool())
        .await?;
    desk.holds(EHRS[1]).await;
    desk.run(&composition("uid-a")).await?;
    Ok(())
}

/// Another CDR, and a path that leads nowhere, answer `404` for every EHR.
#[tokio::test]
async fn a_404_of_a_cdr_that_knows_no_ehr_of_the_bridge_removes_nothing()
-> Result<(), Box<dyn Error>> {
    let Some(desk) = Desk::open().await? else {
        return Ok(());
    };
    let before = held(&desk.store).await?;
    let another = "bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f33";
    let refused = desk.run(&ehr(EHRS[0])).await;
    assert!(
        matches!(refused, Err(ErasureError::Unproven(1))),
        "{refused:?}"
    );
    let refused = desk.run(&composition("uid-a")).await;
    assert!(
        matches!(refused, Err(ErasureError::Unproven(2))),
        "{refused:?}"
    );
    let refused = desk.run(&ehr_beside(EHRS[0], another)).await;
    assert!(
        matches!(refused, Err(ErasureError::Unproven(1))),
        "{refused:?}"
    );

    // The CDR holds the other EHR, below a path the configuration does not name.
    let body = crate::facade::ehr_body();
    desk.answers(
        &format!("/rest/openehr/v1/ehr/{}", EHRS[1]),
        ResponseTemplate::new(200).set_body_raw(body, "application/json"),
    )
    .await;
    let refused = desk.run(&ehr(EHRS[0])).await;
    assert!(
        matches!(refused, Err(ErasureError::Unproven(1))),
        "{refused:?}"
    );
    assert_eq!(before, held(&desk.store).await?);
    assert!(desk.steps().await?.is_empty(), "no step was taken");
    Ok(())
}

#[tokio::test]
async fn the_last_ehr_goes_once_the_operator_names_one_the_cdr_holds() -> Result<(), Box<dyn Error>>
{
    let Some(desk) = Desk::open().await? else {
        return Ok(());
    };
    let control = "bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f33";
    desk.holds(control).await;
    desk.run(&ehr_beside(EHRS[1], control)).await?;
    let before = held(&desk.store).await?;
    let refused = desk.run(&ehr(EHRS[0])).await;
    assert!(
        matches!(refused, Err(ErasureError::NoControl)),
        "{refused:?}"
    );
    assert_eq!(before, held(&desk.store).await?);

    desk.run(&ehr_beside(EHRS[0], control)).await?;
    assert_eq!(
        Some(&0),
        held(&desk.store).await?.get("composition_binding")
    );
    Ok(())
}

#[tokio::test]
async fn a_number_goes_once_the_index_knows_nobody_by_it() -> Result<(), Box<dyn Error>> {
    let Some(desk) = Desk::open().await? else {
        return Ok(());
    };
    let file = tempfile::NamedTempFile::new()?;
    std::fs::write(file.path(), "synthetic-number-0 \n")?;
    let command = Forget::Patient {
        system: String::from(SYSTEM),
        number_file: file.path().to_owned(),
        order: order(),
    };
    // The number was given to somebody else, whom the index knows by it.
    desk.index_answers(pseudonym_answer(PSEUDONYM_DOMAIN, "pseudonym-9"))
        .await;
    assert!(matches!(desk.run(&command).await, Err(ErasureError::Known)));
    assert_eq!(1, desk.map.numbers_of("uid-a").await?.len());

    desk.server.reset().await;
    let nobody =
        r#"{"resourceType":"OperationOutcome","issue":[{"severity":"error","code":"not-found"}]}"#;
    desk.index_answers(ResponseTemplate::new(404).set_body_raw(nobody, "application/fhir+json"))
        .await;
    desk.run(&command).await?;
    assert!(desk.map.numbers_of("uid-a").await?.is_empty());
    assert!(desk.map.numbers_of("uid-b").await?.is_empty());
    assert_eq!(1, desk.map.numbers_of("uid-c").await?.len());
    let steps = desk.steps().await?;
    assert_eq!(
        done("forget-patient", &format!("system={SYSTEM}")).to_vec(),
        steps
    );
    assert!(!format!("{steps:?}").contains("synthetic-number"));
    Ok(())
}
