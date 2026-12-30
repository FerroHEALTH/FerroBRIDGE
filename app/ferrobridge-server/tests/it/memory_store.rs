// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The identity map in memory, which the first write of a row wins.

use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::identity::record::{CompositionBinding, ConsumedSource, SourceVersion};
use ferrobridge_server::identity::store::{MemoryStore, Store as _};
use ferrobridge_server::identity::{ExternalResourceId, FhirResourceId, PersonId};

/// Returns a binding naming `uid` as its version container.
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
async fn an_empty_store_knows_nothing() {
    let store = MemoryStore::default();
    let patient = PersonId::new("http://example.org/ns", "p-1").expect("a legal person id");
    assert!(
        store
            .ehr_of(&patient)
            .await
            .expect("a read of an empty store")
            .is_none()
    );
}

#[tokio::test]
async fn the_map_wins_once_written() {
    let store = MemoryStore::default();
    let internal = FhirResourceId::new("abc").expect("a legal FHIR id");
    let first = store
        .record_binding("Condition", &internal, &binding("uid-1"))
        .await
        .expect("the first write");
    let second = store
        .record_binding("Condition", &internal, &binding("uid-2"))
        .await
        .expect("the second write");
    assert_eq!(first, second, "a second write does not move the binding");
    assert_eq!("uid-1", second.versioned_object_uid);
}

#[tokio::test]
async fn a_recorded_ehr_and_internal_id_read_back() {
    let store = MemoryStore::default();
    let patient = PersonId::new("http://example.org/ns", "p-1").expect("a legal person id");
    let ehr = EhrId::new("bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f11").expect("a legal ehr_id");
    assert_eq!(
        ehr,
        store.record_ehr(&patient, &ehr).await.expect("the write")
    );
    assert_eq!(
        Some(ehr.clone()),
        store.ehr_of(&patient).await.expect("the read")
    );
    assert_eq!(
        Some(patient),
        store.person_of(&ehr).await.expect("the reverse read")
    );
    let unknown = EhrId::new("0f4b3a0c-9f11-4a4a-9e0b-bd6b1e5a3b9b").expect("a legal ehr_id");
    assert_eq!(
        None,
        store.person_of(&unknown).await.expect("the reverse read")
    );

    let external = ExternalResourceId::new("sender-1").expect("a legal external id");
    let internal = FhirResourceId::new("abc").expect("a legal FHIR id");
    assert_eq!(
        internal,
        store
            .record_internal("Condition", &external, &internal)
            .await
            .expect("the write")
    );
    assert_eq!(
        Some(internal),
        store
            .internal_of("Condition", &external)
            .await
            .expect("the read")
    );
}

#[tokio::test]
async fn a_consumed_source_resolves_a_re_sent_resource() {
    let store = MemoryStore::default();
    let external = ExternalResourceId::new("sender-1").expect("a legal external id");
    let source = SourceVersion::new("Condition", external, Some(String::from("1")));
    let consumed = ConsumedSource {
        ehr_id: String::from("bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f11"),
        versioned_object_uid: String::from("uid-1"),
        internal_id: String::from("abc"),
        context: String::from("ferrobridge_diagnosis.context"),
    };
    assert!(
        store
            .consumed(&source)
            .await
            .expect("an empty read")
            .is_none()
    );
    store
        .record_consumed(&source, &consumed)
        .await
        .expect("the write");
    assert_eq!(
        Some(consumed),
        store.consumed(&source).await.expect("the read back")
    );
}

#[tokio::test]
async fn how_far_the_entries_of_a_message_came_is_read_at_once() {
    let store = MemoryStore::default();
    crate::support::is_told_how_far_entries_came(&store)
        .await
        .expect("the entries read back");
}

#[tokio::test]
async fn every_consumed_version_of_one_id_reads_back_and_no_other_id() {
    let store = MemoryStore::default();
    let source = |id: &str, version: Option<&str>| {
        SourceVersion::new(
            "Condition",
            ExternalResourceId::new(id).expect("a legal external id"),
            version.map(String::from),
        )
    };
    let consumed = |uid: &str| ConsumedSource {
        ehr_id: String::from("bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f11"),
        versioned_object_uid: String::from(uid),
        internal_id: String::from("abc"),
        context: String::from("ferrobridge_diagnosis.context"),
    };
    for (id, version, uid) in [
        ("c-1", Some("1"), "uid-1"),
        ("c-1", None, "uid-2"),
        ("c-10", Some("1"), "uid-3"),
    ] {
        store
            .record_consumed(&source(id, version), &consumed(uid))
            .await
            .expect("the write");
    }
    assert_eq!(
        vec![consumed("uid-2"), consumed("uid-1")],
        store
            .consumed_versions(&source("c-1", Some("9")))
            .await
            .expect("the read")
    );
}
