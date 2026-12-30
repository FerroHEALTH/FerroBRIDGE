// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! How the CDR, the state store and the face of the visit cases are started.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::sources::{Kind, Write};
use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::cdr::config::CdrConfig;
use ferrobridge_server::facade::{Facade, Settings, programs};
use ferrobridge_server::failures::queue::Queue;
use ferrobridge_server::identity;
use ferrobridge_server::identity::ehr::Policy;
use ferrobridge_server::identity::store::MemoryStore;
use ferrobridge_server::inbound::store::InboxStore;
use ferrobridge_server::sources::{Routes, Source};
use ferrobridge_server::store::Store;
use ferrobridge_server::terminology::Translator;
use ferrobridge_testkit::containers;
use serde_json::json;

use super::super::{Serving, face_settings, terminology_stub};
use super::{Hospital, MAPPING, TEMPLATE};

impl Hospital {
    /// Starts the CDR with the shipped template and the face over it, `None`
    /// without the harness.
    pub(super) async fn open() -> Result<Option<Self>, Box<dyn Error>> {
        Self::open_with(TEMPLATE).await
    }

    /// Starts the CDR with `template` and the face over it, `None` without the
    /// harness.
    pub(super) async fn open_with(template: &str) -> Result<Option<Self>, Box<dyn Error>> {
        let Some(state) = crate::store::sealed_store().await? else {
            return Ok(None);
        };
        let hospital = Self::open_over(template, state, Arc::new(MemoryStore::default()));
        hospital.await.map(Some)
    }

    /// Starts the CDR with `template` and the face over it, with `map` as the identity map.
    pub(super) async fn open_over(
        template: &str,
        (postgres, store): (containers::Postgres, Store),
        map: Arc<dyn identity::store::Store>,
    ) -> Result<Self, Box<dyn Error>> {
        let cdr = containers::cdr().await?;
        let address = cdr.base_url().to_owned();
        let opened = Self::open_at((cdr, &address), template, (postgres, store), map);
        Box::pin(opened).await
    }

    /// Starts what [`Hospital::open_over`] starts over `cdr`, which the bridge reaches at
    /// `address`.
    pub(super) async fn open_at(
        (cdr, address): (containers::Cdr, &str),
        template: &str,
        (postgres, store): (containers::Postgres, Store),
        map: Arc<dyn identity::store::Store>,
    ) -> Result<Self, Box<dyn Error>> {
        crate::facade_e2e::upload_published(cdr.base_url(), template).await?;
        let client = CdrClient::new(&CdrConfig::new(address.parse()?))?;
        let set = programs::read_set(std::path::Path::new(MAPPING))?;
        let templates =
            programs::fetch_templates(std::slice::from_ref(&set), &client, None).await?;
        let compiled = programs::compile_sets(std::slice::from_ref(&set), &templates)?;
        let (pix, subject) = crate::support::per_identifier(&[]).await;
        let (names, term) = terminology_stub().await;
        let facade = Facade::new(
            compiled,
            map,
            client,
            Settings {
                base_url: String::from("http://ferrobridge.invalid/fhir"),
                ehr_policy: Policy::CreateOnFirstWrite,
                subject,
                system_id: String::from("ferrobridge.e2e"),
                language: String::from("en"),
                territory: String::from("GB"),
                ehr_status_system: None,
                custodian: crate::facade::custodian(),
            },
        );
        let facade = Arc::new(facade.with_translator(Translator::new(Some(term))));
        let mut lane = face_settings(false);
        let mut document = lane.source().clone();
        document["profiles"] =
            json!({"Encounter": ferrobridge_server::hl7v2::visit::stored::PROFILE});
        let source = Source::fixed(&Write {
            name: String::from("northlab-adt"),
            kind: Kind::Mllp,
            enabled: true,
            document: document.clone(),
        })?;
        let secrets = tempfile::tempdir()?;
        let sources = Arc::new(crate::inbound::store::sources(&store, secrets.path())?);
        crate::inbound::store::create(
            &sources,
            &Write {
                name: String::from("northlab-adt"),
                kind: Kind::Mllp,
                enabled: true,
                document,
            },
        )
        .await?;
        let inbox = InboxStore::new(store.pool().clone()).with_seal(store.seal().cloned());
        let routes: Arc<dyn Routes> = sources;
        let queue = Arc::new(Queue::new(store.pool().clone()));
        let wiring = (
            lane.listeners,
            routes,
            Some(inbox),
            Some(Arc::clone(&queue)),
        );
        let serving = Serving::start_routed(Arc::clone(&facade), wiring, None).await?;
        Ok(Self {
            cdr,
            queue,
            _state: Box::new((postgres, store, secrets)),
            answering: (pix, names),
            facade,
            serving,
            source: Arc::new(source),
        })
    }
}
