// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The HL7 v2 face of one start: its listeners bound, what it reports, and
//! serving it beside HTTP.

use std::sync::Arc;

use anyhow::Context as _;
use axum::Router;
use ferrohealth_health::lifecycle::Lifecycle;
use ferrohealth_server::section::ServerSection;
use tokio::net::TcpListener;

use crate::config::{self, Settings};
use crate::hl7v2;
use crate::mappings::shipped::messages;
use crate::serve_until;
use crate::state::AppState;

/// The HL7 v2 face, bound and ready to serve.
pub(crate) struct StartedFace {
    /// The bound TLS socket and whether it accepts, for the readiness probe,
    /// when a sender sends over TLS.
    tls: Option<(TcpListener, hl7v2::Listening)>,
    /// The face its frames are answered by.
    face: Arc<hl7v2::Face>,
    /// How the listeners run.
    listener: hl7v2::Listener,
    /// The plain listener for the devices that cannot speak TLS, when one is
    /// configured.
    plain: Option<hl7v2::plain::StartedPlain>,
    /// The table maps the terminology server lacks, for the readiness probe.
    tables: hl7v2::tables::Tables,
}

/// Returns `state` with what `started`, the HL7 v2 face of `lane`, reports:
/// its maps, its listeners and the table maps the terminology server lacks.
pub(super) fn reported(
    state: AppState,
    lane: &config::Hl7v2Settings,
    started: &StartedFace,
) -> AppState {
    let mut state = state
        .with_concept_maps(Arc::clone(started.face.directory()))
        .with_hl7v2_face(Arc::clone(&started.face))
        .with_table_maps(started.tables.clone());
    if let Some((_, listening)) = started.tls.as_ref() {
        state = state.with_hl7v2(listening.clone(), &lane.listen.to_string());
    }
    if let Some(plain) = started.plain.as_ref() {
        state = state.with_hl7v2_plain(
            plain.listening.clone(),
            &lane
                .plain
                .map_or_else(String::new, |listen| listen.to_string()),
        );
    }
    state
}

/// Binds the HL7 v2 face's listeners: the TLS one when a sender sends over
/// TLS, and the plain one when it is configured.
///
/// A port that cannot be bound refuses the start. A terminology server that
/// does not answer does not: the face answers `AR` until it does
/// ([`hl7v2::tables`]), and the other lanes serve.
pub(super) async fn start(
    settings: &Settings,
    lane: &config::Hl7v2Settings,
    state: &AppState,
) -> anyhow::Result<StartedFace> {
    use anyhow::Context;

    let facade = state
        .facade()
        .cloned()
        .context("the HL7 v2 face writes through the facade, and the facade is off")?;
    tracing::info!(
        lane = "hl7v2",
        profiles = messages::profiles(&facade.programs())
            .into_values()
            .collect::<Vec<String>>()
            .join(","),
        "a sender that names no profile goes to the shipped mapping sets of these profiles"
    );
    let maps = ferrobridge_hl7v2::map::maps::Maps::corrected()
        .maps()
        .count();
    let client = state.terminology().cloned().context(
        "the HL7 v2 face translates on the terminology server, and [terminology] is not set",
    )?;
    let tables = hl7v2::tables::Tables::new(client.clone());
    let terminology = ferrobridge_hl7v2::map::terminology::Terminology::new(client)
        .with_max_age(lane.authority_max_age);
    let tls = match lane.tls.as_ref() {
        Some(_) => {
            let socket = TcpListener::bind(lane.listen)
                .await
                .with_context(|| format!("binding {}", lane.listen))?;
            tracing::info!(
                lane = "hl7v2",
                listen = %lane.listen,
                concept_maps = maps,
                "the HL7 v2 face listens for MLLP over TLS"
            );
            Some((socket, hl7v2::Listening::default()))
        }
        None => None,
    };
    let routes: Arc<dyn crate::sources::Routes> = state.sources().cloned().context(
        "the HL7 v2 face routes its senders from the state store, and [state] is not set",
    )?;
    let face = hl7v2::Face::new(facade, Some(terminology), routes)
        .with_tables(tables.clone())
        .with_usage(Arc::clone(state.usage_window()))
        .with_traffic(Arc::clone(state.traffic()))
        .with_messages(Arc::clone(state.hl7v2_messages()))
        .with_failures(
            state
                .store()
                .map(|store| Arc::new(crate::failures::queue::Queue::new(store.pool().clone()))),
        )
        .with_access_log(state.access_log().cloned(), lane.listen)
        .with_switches(
            state
                .registers()
                .map(|registers| crate::settings::general::Switches::new(Arc::clone(registers))),
        )
        .with_inbox(settings.inbound.and(state.store()).map(|store| {
            crate::inbound::store::InboxStore::new(store.pool().clone())
                .with_seal(store.seal().cloned())
        }))
        .with_registration_wait(lane.registration_wait)
        .with_iti8(
            settings
                .identity_source
                .as_ref()
                .and_then(|identity| identity.iti8().cloned())
                .map(Arc::new),
        );
    if settings.inbound.is_some() {
        feeds(state).await?;
    }
    let plain = match lane.plain {
        Some(bind) => Some(hl7v2::plain::bind(bind, &face).await?),
        None => None,
    };
    Ok(StartedFace {
        tls,
        face: Arc::new(face),
        listener: hl7v2::Listener::of(lane, settings.server.shutdown_timeout.get()),
        plain,
        tables,
    })
}

/// Serves HTTP and the HL7 v2 face, with its plain listener when one is
/// configured, until `stop` reads `true`, each draining within the same bound.
///
/// The one signal stops them all, and a listener that fails stops the others, so
/// the process never keeps half its surface.
pub(crate) async fn serve_with_face(
    listener: TcpListener,
    app: Router,
    server: &ServerSection,
    lifecycle: Lifecycle,
    face: StartedFace,
    stop: &tokio::sync::watch::Sender<bool>,
) -> anyhow::Result<()> {
    use anyhow::Context;

    let http = async {
        let ended = serve_until(listener, app, server, lifecycle, super::stopped(stop)).await;
        stop.send_replace(true);
        ended
    };
    let StartedFace {
        tls,
        face,
        listener: mllp_listener,
        plain,
        tables: _,
    } = face;
    let plain_listener = mllp_listener.clone();
    let mllp = async {
        let Some((socket, listening)) = tls else {
            return Ok(());
        };
        let ended =
            hl7v2::serve_until(socket, face, mllp_listener, listening, super::stopped(stop)).await;
        stop.send_replace(true);
        ended
    };
    let plain = async {
        let Some(plain) = plain else {
            return Ok(());
        };
        let ended = hl7v2::serve_until(
            plain.socket,
            plain.face,
            plain_listener,
            plain.listening,
            super::stopped(stop),
        )
        .await;
        stop.send_replace(true);
        ended
    };
    let (http, mllp, plain) = tokio::join!(http, mllp, plain);
    http.context("serving HTTP")?;
    mllp.context("serving MLLP")?;
    plain.context("serving plain MLLP")?;
    Ok(())
}

/// Says how each domain of the HL7 v2 senders is fed, and names every one a
/// value can get lost in.
///
/// # Errors
/// Returns an error when the sources cannot be read, and when one feeds whole
/// records into a domain that is fed over ITI-8 (ITI TF-2 §3.8.4.1.3: "a single
/// Patient Identity Source per domain").
async fn feeds(state: &AppState) -> anyhow::Result<()> {
    let Some(sources) = state.sources() else {
        return Ok(());
    };
    let held = sources
        .store()
        .list()
        .await
        .context("reading the inbound sources")?;
    for source in held.iter().filter(|source| source.enabled) {
        if let Some(domain) = sources.contested(&source.parsed) {
            anyhow::bail!(
                "the source {} feeds {domain}, which [identity_source.iti8] feeds over ITI-8; a domain has one feed, so take it out of one of the two",
                source.name
            );
        }
    }
    for domain in sources.uncovered_of(&held) {
        tracing::warn!(
            lane = "hl7v2",
            domain,
            "the patients of this domain reach the identity source as a whole (ITI-104): a message that leaves the birth date, the sex or the death out removes it there; name the domain in [identity_source.iti8] to keep it"
        );
    }
    Ok(())
}
