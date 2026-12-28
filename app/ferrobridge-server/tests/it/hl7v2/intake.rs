// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The ADT patient triggers the face stores in the inbound intake (IHE ITI-8
//! and ITI-30): which triggers enter, the event's key and stamp, the
//! minimised patient an upsert carries, and the merge statement of A40.

use ferrobridge_hl7v2::decode::{self, Charset};
use ferrobridge_hl7v2::parse::Message;
use ferrobridge_server::hl7v2::intake::{Trigger, Unidentified, events, trigger, unmerged};
use ferrobridge_server::identity::death::Death;
use ferrobridge_server::identity::message::{MessageKey, MessageSender};
use ferrobridge_server::identity_source::domains::Domains;
use fhir_types::codec::Value;

/// The identifier system the registry settles the assigning authority in.
const SYSTEM: &str = "http://example.org/fhir/sid/northhosp-mrn";

/// The identifier system of another sender's patients.
const OTHER: &str = "http://example.org/fhir/sid/southhosp-mrn";

/// Returns the domains of the source ADMIT is routed to: [`SYSTEM`] alone.
fn domains() -> Domains {
    Domains::new(vec![String::from(SYSTEM)], "the source's patient_domains")
}

/// Returns the key of a message of ADMIT whose content has `digest`.
fn key(digest: u8) -> MessageKey {
    let sender = MessageSender {
        application: "ADMIT",
        facility: "NORTHHOSP",
        device: None,
    };
    MessageKey::new("ADT^A08", sender, "MSG-A08", &[digest]).expect("a legal key")
}

/// Returns the message `segments` form, lexed.
fn message(segments: &[&str]) -> Message {
    let text = segments.join("\r");
    let decoded = decode::decode(text.as_bytes(), Charset::Ascii).expect("the message decodes");
    ferrobridge_hl7v2::parse::lex::lex(&decoded.text, decoded.charset)
        .expect("the message lexes")
        .message
}

/// Returns an ADT of trigger `event` with `rest` after its PID.
fn adt(event: &str, rest: &[&str]) -> Message {
    let header = format!(
        "MSH|^~\\&|ADMIT|NORTHHOSP|EHR|SOUTH|20260925090000+0200||ADT^{event}^ADT_A01|MSG-{event}|P|2.5.1"
    );
    let mut segments = vec![
        header.as_str(),
        "EVN||20260925085900+0200",
        "PID|1||PAT-0002^^^NORTHHOSP^MR||Doe^Anna^^^^^L||19920304|F",
    ];
    segments.extend_from_slice(rest);
    message(&segments)
}

/// Returns a Bundle holding one `Patient` per identifier value of `values`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn bundle(values: &[&str]) -> Value {
    let entries: Vec<serde_json::Value> = values
        .iter()
        .map(|value| {
            serde_json::json!({"resource": {
                "resourceType": "Patient",
                "identifier": [{"system": SYSTEM, "value": value}],
                "name": [{"family": "Doe"}],
                "birthDate": "1992-03-04",
                "gender": "female",
                "address": [{"city": "Utrecht"}]
            }})
        })
        .collect();
    serde_json::from_value(serde_json::json!({"resourceType": "Bundle", "entry": entries}))
        .expect("a legal Bundle")
}

#[test]
fn each_patient_trigger_enters_the_intake_and_no_other_message() {
    for event in ["A01", "A04", "A05", "A08", "A28", "A31"] {
        assert_eq!(Some(Trigger::Upsert), trigger(&adt(event, &[])), "{event}");
    }
    for event in ["A40", "A47"] {
        assert_eq!(Some(Trigger::Merge), trigger(&adt(event, &[])), "{event}");
    }
    for event in ["A02", "A03", "A11"] {
        assert_eq!(None, trigger(&adt(event, &[])), "{event}");
    }
    let oru = message(&[
        "MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTH|20260925090000+0200||ORU^R01^ORU_R01|M-1|P|2.5.1",
    ]);
    assert_eq!(None, trigger(&oru));
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn an_upsert_is_keyed_by_its_message_stamped_by_evn_2_and_carries_the_minimised_patient()
-> Result<(), Box<dyn std::error::Error>> {
    let stored = events(
        &adt("A08", &[]),
        &bundle(&["PAT-0002"]),
        (Trigger::Upsert, &domains()),
        &key(1),
    )?;
    let [patient] = stored.as_slice() else {
        return Err(format!("one event, got {stored:?}").into());
    };
    assert_eq!(SYSTEM, patient.tenant);
    assert_eq!("PAT-0002", patient.event.entity);
    assert_eq!(Some("2026-09-25T06:59:00Z"), patient.event.stamp.as_deref());
    let again = events(
        &adt("A08", &[]),
        &bundle(&["PAT-0002"]),
        (Trigger::Upsert, &domains()),
        &key(1),
    )?;
    assert_eq!(
        again.first().map(|event| event.event.dedupe_key),
        Some(patient.event.dedupe_key),
        "one MSH-10, one key"
    );
    let other = events(
        &adt("A08", &[]),
        &bundle(&["PAT-0002"]),
        (Trigger::Upsert, &domains()),
        &key(2),
    )?;
    assert_ne!(
        other.first().map(|event| event.event.dedupe_key),
        Some(patient.event.dedupe_key),
        "other content under one MSH-10 is another event"
    );
    let body: serde_json::Value = serde_json::from_slice(patient.body().as_bytes())?;
    assert_eq!(None, body.get("address"), "the record is minimised: {body}");
    assert_eq!(serde_json::json!("1992-03-04"), body["birthDate"]);
    Ok(())
}

/// A newborn carries what the message says of its birth, and no name when the
/// message gives none.
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_newborn_enters_with_its_birth_order_and_without_a_name()
-> Result<(), Box<dyn std::error::Error>> {
    for (member, value) in [
        ("multipleBirthInteger", serde_json::json!(2)),
        ("multipleBirthBoolean", serde_json::json!(true)),
        ("multipleBirthBoolean", serde_json::json!(false)),
    ] {
        let mut patient = serde_json::json!({
            "resourceType": "Patient",
            "identifier": [{"system": SYSTEM, "value": "PAT-0002"}],
            "birthDate": "2026-09-25",
            "gender": "female"
        });
        patient[member] = value.clone();
        let bundle: Value = serde_json::from_value(serde_json::json!({
            "resourceType": "Bundle", "entry": [{"resource": patient}]
        }))?;
        let stored = events(
            &adt("A28", &[]),
            &bundle,
            (Trigger::Upsert, &domains()),
            &key(1),
        )?;
        let [event] = stored.as_slice() else {
            return Err(format!("one event, got {stored:?}").into());
        };
        let body: serde_json::Value = serde_json::from_slice(event.body().as_bytes())?;
        assert_eq!(value, body[member], "{body}");
        assert!(body.get("name").is_none(), "{body}");
    }
    Ok(())
}

#[test]
fn an_event_without_evn_2_is_stamped_by_msh_7() -> Result<(), Box<dyn std::error::Error>> {
    let message = message(&[
        "MSH|^~\\&|ADMIT|NORTHHOSP|EHR|SOUTH|20260925090000+0200||ADT^A04^ADT_A01|MSG-1|P|2.5.1",
        "EVN|",
        "PID|1||PAT-0002^^^NORTHHOSP^MR",
    ]);
    let stored = events(
        &message,
        &bundle(&["PAT-0002"]),
        (Trigger::Upsert, &domains()),
        &key(1),
    )?;
    assert_eq!(
        Some("2026-09-25T07:00:00Z"),
        stored
            .first()
            .and_then(|event| event.event.stamp.as_deref())
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_patient_without_a_system_is_unidentified_at_pid_3() {
    let bare: Value =
        serde_json::from_value(serde_json::json!({"resourceType": "Bundle", "entry": [
            {"resource": {"resourceType": "Patient", "identifier": [{"value": "PAT-0002"}]}}
        ]}))
        .expect("a legal Bundle");
    assert_eq!(
        Err(Unidentified {
            segment: "PID",
            field: 3
        }),
        events(
            &adt("A01", &[]),
            &bare,
            (Trigger::Upsert, &domains()),
            &key(1)
        )
    );
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a40_states_the_prior_identifier_replaced_by_the_patient()
-> Result<(), Box<dyn std::error::Error>> {
    let merge = adt("A40", &["MRG|PAT-0001^^^NORTHHOSP^MR"]);
    let stored = events(
        &merge,
        &bundle(&["PAT-0002"]),
        (Trigger::Merge, &domains()),
        &key(1),
    )?;
    let [statement] = stored.as_slice() else {
        return Err(format!("one event, got {stored:?}").into());
    };
    assert_eq!("PAT-0001", statement.event.entity);
    assert_eq!(SYSTEM, statement.tenant);
    let body: serde_json::Value = serde_json::from_slice(statement.body().as_bytes())?;
    assert_eq!(
        serde_json::json!([{
            "other": {"identifier": {"system": SYSTEM, "value": "PAT-0002"}},
            "type": "replaced-by"
        }]),
        body["link"]
    );
    Ok(())
}

#[test]
fn a_prior_identifier_of_another_authority_is_unidentified_at_mrg_1() {
    let merge = adt("A40", &["MRG|PAT-0001^^^SOUTHHOSP^MR"]);
    assert_eq!(
        Err(Unidentified {
            segment: "MRG",
            field: 1
        }),
        events(
            &merge,
            &bundle(&["PAT-0002"]),
            (Trigger::Merge, &domains()),
            &key(1)
        )
    );
}

/// Returns a Bundle of one `Patient` numbered by each of `identifiers`, a
/// system and a value.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn numbered(identifiers: &[(&str, &str)]) -> Value {
    let identifiers: Vec<serde_json::Value> = identifiers
        .iter()
        .map(|(system, value)| serde_json::json!({"system": system, "value": value}))
        .collect();
    serde_json::from_value(serde_json::json!({"resourceType": "Bundle", "entry": [
        {"resource": {"resourceType": "Patient", "identifier": identifiers}}
    ]}))
    .expect("a legal Bundle")
}

#[test]
fn a_patient_named_in_another_senders_domain_is_unidentified_at_pid_3() {
    let unidentified = Err(Unidentified {
        segment: "PID",
        field: 3,
    });
    let foreign = numbered(&[(OTHER, "PAT-0002")]);
    assert_eq!(
        unidentified,
        events(
            &adt("A08", &[]),
            &foreign,
            (Trigger::Upsert, &domains()),
            &key(1)
        )
    );
    // PID-3 does not say which authority gave the number of the source's domain.
    let merge = adt("A40", &["MRG|PAT-0001^^^NORTHHOSP^MR"]);
    let second = numbered(&[(OTHER, "PAT-0002"), (SYSTEM, "PAT-0003")]);
    assert_eq!(
        unidentified,
        events(&merge, &second, (Trigger::Merge, &domains()), &key(1))
    );
}

/// Returns an A40 whose PID-3 is `numbers` and whose MRG-1 is `priors`.
fn merge(numbers: &str, priors: &str) -> Message {
    message(&[
        "MSH|^~\\&|ADMIT|NORTHHOSP|EHR|SOUTH|20260925090000+0200||ADT^A40^ADT_A39|MSG-A40|P|2.5.1",
        "EVN||20260925085900+0200",
        &format!("PID|1||{numbers}||Doe^Anna^^^^^L||19920304|F"),
        &format!("MRG|{priors}"),
    ])
}

/// The number of an insurer beside the one of the hospital, in PID-3, in MRG-1 and in
/// both, at any place, merges the two numbers of the hospital and no other.
#[test]
fn a_merge_pairs_the_numbers_of_the_domain_of_its_source() -> Result<(), Box<dyn std::error::Error>>
{
    let own = numbered(&[(SYSTEM, "PAT-0003")]);
    for (numbers, priors, beside) in [
        // One authority, with and without its name.
        (
            "PAT-0003^^^NORTHHOSP&2.999.1&ISO",
            "PAT-0001^^^&2.999.1&ISO",
            0,
        ),
        (
            "X-7^^^INSURER~PAT-0003^^^NORTHHOSP",
            "PAT-0001^^^NORTHHOSP",
            0,
        ),
        (
            "PAT-0003^^^NORTHHOSP",
            "X-6^^^INSURER~PAT-0001^^^NORTHHOSP",
            1,
        ),
        (
            "X-7^^^INSURER~PAT-0003^^^NORTHHOSP",
            "X-6^^^INSURER~PAT-0001^^^NORTHHOSP",
            1,
        ),
    ] {
        let merge = merge(numbers, priors);
        let stored = events(&merge, &own, (Trigger::Merge, &domains()), &key(1))?;
        let [statement] = stored.as_slice() else {
            return Err(format!("one event, got {stored:?}").into());
        };
        assert_eq!(
            (SYSTEM, "PAT-0001"),
            (statement.tenant.as_str(), statement.event.entity.as_str()),
            "{numbers} {priors}"
        );
        assert_eq!(beside, unmerged(&merge, &own, &domains()).len(), "{priors}");
    }
    Ok(())
}

#[test]
fn a_merge_that_only_an_insurer_numbers_twice_merges_nobody() {
    let own = numbered(&[(SYSTEM, "PAT-0003")]);
    // The prior number is of the insurer alone, so nothing says whom the hospital ends.
    let insured = merge("X-7^^^INSURER~PAT-0003^^^NORTHHOSP", "X-6^^^INSURER");
    let at = |segment, field| Err(Unidentified { segment, field });
    // One name and two universal ids are two authorities.
    let named = merge("PAT-0003^^^HOSP&2.999.1&ISO", "PAT-0001^^^HOSP&2.999.2&ISO");
    assert_eq!(
        at("MRG", 1),
        events(&named, &own, (Trigger::Merge, &domains()), &key(1))
    );
    assert_eq!(
        at("MRG", 1),
        events(&insured, &own, (Trigger::Merge, &domains()), &key(1))
    );
    // The insurer and the hospital gave the same number, so its authority is not known.
    let alike = merge("PAT-0003^^^INSURER~PAT-0003^^^NORTHHOSP", "X-6^^^INSURER");
    assert_eq!(
        at("PID", 3),
        events(&alike, &own, (Trigger::Merge, &domains()), &key(1))
    );
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn an_upsert_takes_its_own_domain_and_tells_nothing_of_another()
-> Result<(), Box<dyn std::error::Error>> {
    let both = numbered(&[(OTHER, "PAT-0002"), (SYSTEM, "PAT-0003")]);
    let stored = events(
        &adt("A08", &[]),
        &both,
        (Trigger::Upsert, &domains()),
        &key(1),
    )?;
    let [patient] = stored.as_slice() else {
        return Err(format!("one event, got {stored:?}").into());
    };
    assert_eq!(
        (SYSTEM, "PAT-0003"),
        (patient.tenant.as_str(), patient.event.entity.as_str())
    );
    let body: serde_json::Value = serde_json::from_slice(patient.body().as_bytes())?;
    assert_eq!(
        serde_json::json!([{"system": SYSTEM, "value": "PAT-0003"}]),
        body["identifier"]
    );
    Ok(())
}

/// The inbox of a state store no server answers, sealing under a test key.
fn unreachable_inbox()
-> Result<ferrobridge_server::inbound::store::InboxStore, Box<dyn std::error::Error>> {
    use ferrobridge_server::store::seal::{KeyId, LookupKey, SealKeys, SealingKey};
    let key = SealingKey::from_base64("QUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUE=")?;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .acquire_timeout(std::time::Duration::from_millis(300))
        .connect_lazy("postgres://bridge@127.0.0.1:1/state?sslmode=disable")?;
    Ok(
        ferrobridge_server::inbound::store::InboxStore::new(pool).with_seal(Some(SealKeys::new(
            (KeyId::new("test")?, key.clone()),
            Vec::new(),
            LookupKey::new(&key),
        ))),
    )
}

// NOTE: HL7 v2.5.1 §2.9.2.2: a reason unrelated to the content of the message is an AR (#3166).
#[tokio::test]
async fn a_patient_trigger_the_intake_cannot_store_is_answered_ar_and_commits_nothing()
-> Result<(), Box<dyn std::error::Error>> {
    let mut lane = super::face_settings(true);
    lane.inbox = Some(unreachable_inbox()?);
    let lookup = wiremock::ResponseTemplate::new(200).set_body_string(crate::facade::ehr_body());
    let running = super::Running::start_with(lane, lookup).await?;
    let ack = running.send(&super::adt_a01("MSG-ADT-STORE")).await?;
    assert_eq!(
        vec!["MSA|AR|MSG-ADT-STORE"],
        super::segments(&ack, "MSA"),
        "{ack}"
    );
    assert!(ack.contains("send the message again"), "{ack}");
    assert_eq!(0, running.contributions().await, "nothing is committed");
    running.stop().await
}

#[tokio::test]
async fn a_message_that_is_no_patient_trigger_never_touches_the_intake()
-> Result<(), Box<dyn std::error::Error>> {
    let mut lane = super::face_settings(true);
    lane.inbox = Some(unreachable_inbox()?);
    let lookup = wiremock::ResponseTemplate::new(200).set_body_string(crate::facade::ehr_body());
    let running = super::Running::start_with(lane, lookup).await?;
    let ack = running.send(&super::oru_r01("MSG-ORU-STORE")).await?;
    assert_eq!(
        vec!["MSA|AA|MSG-ORU-STORE"],
        super::segments(&ack, "MSA"),
        "{ack}"
    );
    running.stop().await
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn each_patient_trigger_is_stored_and_answered_aa_after_the_commit()
-> Result<(), Box<dyn std::error::Error>> {
    let Some((_postgres, store)) = crate::store::sealed_store().await? else {
        return Ok(());
    };
    let secrets = tempfile::tempdir()?;
    let sources = std::sync::Arc::new(crate::inbound::store::sources(&store, secrets.path())?);
    crate::inbound::store::create(
        &sources,
        &ferrobridge_operator_api::sources::Write {
            name: String::from("northlab-adt"),
            kind: ferrobridge_operator_api::sources::Kind::Mllp,
            enabled: true,
            document: serde_json::json!({
                "routes": [super::route("ADT", "NORTHLAB", Some(super::NORTHLAB_SUBJECT), &[])],
                "profiles": {"Observation": super::PROFILE},
                "patient_domains": [super::PATIENTS]
            }),
        },
    )
    .await?;
    let inbox = ferrobridge_server::inbound::store::InboxStore::new(store.pool().clone())
        .with_seal(store.seal().cloned());
    let lookup = wiremock::ResponseTemplate::new(200).set_body_string(crate::facade::ehr_body());
    let running = Box::pin(super::Running::start_wired(
        (super::listeners(), sources, Some(inbox.clone()), None),
        lookup,
        None,
        ferrobridge_testkit::fixtures::DIAGNOSE_OPT,
    ))
    .await?;
    let triggers = [
        ("A01", "ADT_A01"),
        ("A04", "ADT_A01"),
        ("A05", "ADT_A05"),
        ("A08", "ADT_A01"),
        ("A28", "ADT_A05"),
        ("A31", "ADT_A05"),
    ];
    for (index, (event, structure)) in triggers.iter().enumerate() {
        let control = format!("MSG-ADT-{index}");
        let message = String::from_utf8(super::adt_a01(&control))?
            .replace("ADT^A01^ADT_A01", &format!("ADT^{event}^{structure}"))
            .replace(
                "EVN||20260925143000+0200",
                &format!("EVN||202609251430{index:02}+0200"),
            );
        let ack = running.send(message.as_bytes()).await?;
        assert_eq!(
            vec![format!("MSA|AA|{control}")],
            super::segments(&ack, "MSA"),
            "{event}: {ack}"
        );
    }
    let stored: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM inbound_event WHERE body IS NOT NULL AND NOT superseded",
    )
    .fetch_one(inbox.pool())
    .await?;
    assert_eq!(6, stored, "one stored patient event per trigger");
    running.stop().await
}

/// A registration of `event`, with `rest` after its PID: no mapping of the
/// suite takes anything of it.
fn plain(event: &str, structure: &str, control: &str, rest: &[&str]) -> Vec<u8> {
    let header = format!(
        "MSH|^~\\&|ADT|NORTHLAB|EHR|SOUTHCLINIC|20260925143000+0200||ADT^{event}^{structure}|{control}|P|2.5.1"
    );
    let mut segments = vec![
        header.as_str(),
        "EVN||20260925143000+0200|||OP-1^Operator^Olive^^^^^^NORTHLAB",
        "PID|1||synthetic-subject-0001^^^&2.999.1&ISO^MR||Synthetic^Sam^^^^^L||19800101|M",
    ];
    segments.extend_from_slice(rest);
    segments.join("\r").into_bytes()
}

/// A discharge whose PID-29 states a death.
fn died(control: &str) -> Vec<u8> {
    let message = plain("A03", "ADT_A03", control, &["PV1|1|I"]);
    let text = String::from_utf8(message).expect("an ASCII message");
    let at = format!("|19800101|M{}20260925140000+0200", "|".repeat(21));
    text.replace("|19800101|M", &at).into_bytes()
}

#[tokio::test]
async fn a_death_without_an_intake_is_refused_at_its_field()
-> Result<(), Box<dyn std::error::Error>> {
    let running = super::Running::start(true, std::time::Duration::ZERO).await?;
    let ack = running.send(&died("MSG-DIED-OFF")).await?;
    assert_eq!(
        vec!["MSA|AE|MSG-DIED-OFF"],
        super::segments(&ack, "MSA"),
        "{ack}"
    );
    assert!(ack.contains("PID^1^30"), "{ack}");
    assert!(ack.contains("[inbound]"), "{ack}");
    running.stop().await
}

#[tokio::test]
async fn a_registration_without_an_intake_is_refused_and_says_what_is_off()
-> Result<(), Box<dyn std::error::Error>> {
    let running = super::Running::start(true, std::time::Duration::ZERO).await?;
    let message = plain("A04", "ADT_A01", "MSG-PLAIN-OFF", &["PV1|1|O"]);
    let ack = running.send(&message).await?;
    assert_eq!(
        vec!["MSA|AE|MSG-PLAIN-OFF"],
        super::segments(&ack, "MSA"),
        "{ack}"
    );
    assert!(ack.contains("[inbound]"), "{ack}");
    assert_eq!(0, running.contributions().await);
    running.stop().await
}

// HL7 v2.5.1 §2.9.2.2: `AE` is for a message with an error, and a registration whose patient is
// stored has none.
#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_registration_with_nothing_else_is_stored_and_answered_aa()
-> Result<(), Box<dyn std::error::Error>> {
    let Some((_postgres, store)) = crate::store::sealed_store().await? else {
        return Ok(());
    };
    let secrets = tempfile::tempdir()?;
    let sources = std::sync::Arc::new(crate::inbound::store::sources(&store, secrets.path())?);
    crate::inbound::store::create(
        &sources,
        &ferrobridge_operator_api::sources::Write {
            name: String::from("northlab-adt"),
            kind: ferrobridge_operator_api::sources::Kind::Mllp,
            enabled: true,
            document: serde_json::json!({
                "routes": [super::route("ADT", "NORTHLAB", Some(super::NORTHLAB_SUBJECT), &[])],
                "patient_domains": [super::PATIENTS],
            }),
        },
    )
    .await?;
    let inbox = ferrobridge_server::inbound::store::InboxStore::new(store.pool().clone())
        .with_seal(store.seal().cloned());
    let lookup = wiremock::ResponseTemplate::new(200).set_body_string(crate::facade::ehr_body());
    let running = Box::pin(super::Running::start_wired(
        (super::listeners(), sources, Some(inbox.clone()), None),
        lookup,
        None,
        ferrobridge_testkit::fixtures::DIAGNOSE_OPT,
    ))
    .await?;
    let visit = ["PV1|1|O"];
    let prior = ["MRG|PAT-0002^^^&2.999.1&ISO^MR"];
    let result = [
        "PV1|1|O",
        "OBX|1|NM|2345-7^Glucose^LN||5.4|mmol/L|||||F|||20260925130000+0200",
    ];
    // An A08 whose result nothing takes stays refused: an AA would lose the result.
    for (event, structure, rest, code) in [
        ("A04", "ADT_A01", visit.as_slice(), "AA"),
        ("A40", "ADT_A39", prior.as_slice(), "AA"),
        ("A08", "ADT_A01", result.as_slice(), "AE"),
    ] {
        let control = format!("MSG-PLAIN-{event}");
        let ack = running
            .send(&plain(event, structure, &control, rest))
            .await?;
        assert_eq!(
            vec![format!("MSA|{code}|{control}")],
            super::segments(&ack, "MSA"),
            "{event}: {ack}"
        );
    }
    // The death of a discharge is stored, and the visit it ends has no place yet.
    let ack = running.send(&died("MSG-DIED")).await?;
    assert_eq!(
        vec!["MSA|AE|MSG-DIED"],
        super::segments(&ack, "MSA"),
        "{ack}"
    );
    let stored: i64 = sqlx::query_scalar("SELECT count(*) FROM inbound_event")
        .fetch_one(inbox.pool())
        .await?;
    assert_eq!(4, stored, "each patient event is stored");
    assert_eq!(0, running.contributions().await);
    running.stop().await
}

/// Returns an ADT of trigger `event` whose PID-29 and PID-30 are `at` and
/// `indicator`, and whose PID-7 is `birth`.
fn stating(event: &str, birth: &str, at: &str, indicator: &str) -> Message {
    let header = format!(
        "MSH|^~\\&|ADMIT|NORTHHOSP|EHR|SOUTH|20260925090000+0200||ADT^{event}^ADT_A03|MSG-{event}|P|2.4"
    );
    let empty = "|".repeat(20);
    let pid = format!(
        "PID|1||PAT-0002^^^NORTHHOSP^MR||Doe^Anna^^^^^L||{birth}|F{empty}|{at}|{indicator}"
    );
    message(&[header.as_str(), "EVN||20260925085900+0200", pid.as_str()])
}

/// Returns the record the event of `message` carries.
fn record(message: &Message, trigger: Trigger) -> Result<Value, Box<dyn std::error::Error>> {
    let stored = events(
        message,
        &bundle(&["PAT-0002"]),
        (trigger, &domains()),
        &key(1),
    )?;
    let [patient] = stored.as_slice() else {
        return Err(format!("one event, got {stored:?}").into());
    };
    Ok(serde_json::from_slice(patient.body().as_bytes())?)
}

#[test]
fn a_message_about_a_visit_enters_the_intake_only_when_it_speaks_of_a_death() {
    for (at, indicator) in [
        ("20260925080000+0200", "Y"),
        ("20260925080000+0200", ""),
        ("", "Y"),
        ("", "N"),
        ("\"\"", "\"\""),
    ] {
        assert_eq!(
            Some(Trigger::Death),
            trigger(&stating("A03", "19920304", at, indicator)),
            "PID-29 {at}, PID-30 {indicator}"
        );
    }
    // The visit takes the death from each of these, so the patient index hears it too.
    for event in ["A02", "A03", "A11", "A12", "A13"] {
        for indicator in ["Y", "N", "\"\""] {
            let message = stating(event, "19920304", "", indicator);
            assert_eq!(Some(Trigger::Death), trigger(&message), "{event}");
        }
        assert_eq!(None, trigger(&stating(event, "19920304", "", "")));
    }
}

#[test]
fn a_cancelled_discharge_hands_the_patient_on_without_a_death()
-> Result<(), Box<dyn std::error::Error>> {
    let told = record(&stating("A13", "19920304", "", ""), Trigger::Death)?;
    assert_eq!(None, told.get("deceasedBoolean"), "nobody said they live");
    assert_eq!(None, told.get("deceasedDateTime"));
    Ok(())
}

/// A death a newer message took back leaves the record of an older one.
#[test]
fn a_record_follows_the_death_that_stands_and_its_debug_names_nobody()
-> Result<(), Box<dyn std::error::Error>> {
    let died = stating("A03", "19920304", "20260925080000+0200", "Y");
    let mut stored = events(
        &died,
        &bundle(&["PAT-0002"]),
        (Trigger::Death, &domains()),
        &key(1),
    )?;
    let patient = stored.first_mut().ok_or("one event")?;
    assert_eq!("PatientEvent(..)", format!("{patient:?}"));
    patient.follow(Some(&Death { time: None }));
    assert_eq!(None, patient.died_at());
    assert_eq!(
        Some(&Value::Bool(true)),
        patient.patient.get("deceasedBoolean")
    );
    patient.follow(None);
    assert!(patient.patient.get("deceasedBoolean").is_none());
    Ok(())
}

#[test]
fn an_indicator_of_no_death_wins_over_a_time_still_repeated()
-> Result<(), Box<dyn std::error::Error>> {
    let told = record(
        &stating("A03", "19920304", "20260925080000+0200", "N"),
        Trigger::Death,
    )?;
    assert_eq!(Some(&Value::Bool(false)), told.get("deceasedBoolean"));
    assert_eq!(None, told.get("deceasedDateTime"));
    Ok(())
}

#[test]
fn an_event_dated_without_a_time_is_ordered_by_its_message()
-> Result<(), Box<dyn std::error::Error>> {
    let dated = message(&[
        "MSH|^~\\&|ADMIT|NORTHHOSP|EHR|SOUTH|20260925090000+0200||ADT^A08^ADT_A01|MSG-1|P|2.4",
        "EVN||20260925",
        "PID|1||PAT-0002^^^NORTHHOSP^MR||Doe^Anna",
    ]);
    let stored = events(
        &dated,
        &bundle(&["PAT-0002"]),
        (Trigger::Upsert, &domains()),
        &key(1),
    )?;
    let stamps: Vec<_> = stored
        .iter()
        .map(|each| each.event.stamp.as_deref())
        .collect();
    assert_eq!(vec![Some("2026-09-25T07:00:00Z")], stamps);
    Ok(())
}

#[tokio::test]
async fn an_accepted_message_says_that_its_visit_is_not_kept()
-> Result<(), Box<dyn std::error::Error>> {
    let running = super::Running::start(true, std::time::Duration::ZERO).await?;
    let unnumbered = String::from_utf8(super::adt_a01("MSG-VISIT-1"))?;
    let numbered = unnumbered
        .replace("MSG-VISIT-1", "MSG-VISIT-2")
        .replace("BED-1", &format!("BED-1{}VISIT-1", "|".repeat(16)));
    for (message, why) in [
        (&unnumbered, "the message does not number it"),
        (&numbered, "list the set hl7v2-visit in [mappings] shipped"),
    ] {
        let ack = running.send(message.as_bytes()).await?;
        assert!(ack.contains("MSA|AA|"), "the result is stored: {ack}");
        assert!(ack.contains("ERR||PV1^1^19|"), "{ack}");
        assert!(ack.contains("|W|"), "it is a warning: {ack}");
        assert!(ack.contains(why), "{ack}");
    }
    let without = unnumbered
        .replace("MSG-VISIT-1", "MSG-VISIT-3")
        .replace("PV1|1|I|", "PV1|1|N|");
    let ack = running.send(without.as_bytes()).await?;
    let told = super::segments(&ack, "ERR");
    assert!(
        matches!(told.as_slice(), [one] if one.starts_with("ERR||OBX^1^7|")),
        "the visit is not told, and the range is, which the mapping of the case does not store: {ack}"
    );
    let (visit, _result) = numbered.split_once("OBX|").ok_or("a result")?;
    let moved = visit
        .replace("MSG-VISIT-2", "MSG-VISIT-4")
        .replace("ADT^A01^ADT_A01", "ADT^A02^ADT_A02");
    let ack = running.send(moved.as_bytes()).await?;
    assert!(ack.contains("MSA|AE|"), "nothing of it is stored: {ack}");
    let first = super::segments(&ack, "ERR")
        .first()
        .copied()
        .ok_or("an ERR")?;
    assert!(
        first.starts_with("ERR||PV1^1^19|") && first.contains("|E|"),
        "{first}"
    );
    assert!(first.contains("hl7v2-visit"), "{first}");
    running.stop().await
}
