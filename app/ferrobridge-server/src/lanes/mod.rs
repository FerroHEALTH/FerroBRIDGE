// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Starting every lane `serve` runs: the upstream clients, the FHIR facade
//! with its mapping set and identity store, the HL7 v2 face, and the boot
//! summary they report.
//!
//! [`crate::boot`] repeats [`start`] while the CDR is not ready, and serves
//! the started lanes through [`serve_with_face`] when the HL7 v2 face runs.

use std::future::Future;
use std::sync::Arc;

use axum::Router;
use tokio::net::TcpListener;

pub(crate) mod feeds;
mod inbound;
mod subjects;

use crate::config::{self, Settings};
use crate::mappings::shipped::Library;
use crate::mappings::shipped::provision::Keeper;
use crate::serve_until;
use crate::state::AppState;
use crate::terminology::Translator;
use crate::{cdr, check, facade, hl7v2, operator, smart, startup};
use ferrohealth_health::lifecycle::Lifecycle;
use ferrohealth_server::section::ServerSection;
use std::collections::BTreeMap;

/// Every lane of one start, built and ready to serve.
pub(crate) struct Started {
    /// The state the router is built over, with no lanes recorded yet.
    pub(crate) state: AppState,
    /// The lanes the boot summary reports.
    pub(crate) lanes: Vec<startup::Lane>,
    /// The HL7 v2 face, when it runs.
    pub(crate) face: Option<StartedFace>,
    /// The change-feed consumers that run.
    pub(crate) feeds: Vec<feeds::StartedFeed>,
    /// The inbound workers, when the intake and the facade run.
    pub(crate) workers: Option<Arc<crate::inbound::worker::Pool>>,
}

impl Started {
    /// Logs the boot summary and the indicators readiness runs.
    pub(crate) fn announce(&self) {
        startup::log(&self.lanes);
        tracing::info!(
            version = crate::build_info::VERSION,
            indicators = self.state.health().names().join(","),
            "ferrobridge starting"
        );
    }
}

/// Builds the upstream clients and every lane `settings` configures.
///
/// The operations lane and the facade fetch the templates their mappings
/// name from the CDR here, so this is the step [`crate::boot::retry`] repeats.
pub(crate) async fn start(settings: &Settings) -> anyhow::Result<Started> {
    use anyhow::Context;

    let mut state = AppState::build(settings)
        .await
        .context("building the upstream clients")?;
    if let Some(auth) = settings.auth.clone() {
        let smart = smart::Smart::discover(auth)
            .await
            .context("reading the authorization server")?;
        state = state.with_auth(Arc::new(smart));
    } else {
        let open = guarded_surfaces(
            settings.facade.is_some(),
            settings.operator.is_some(),
            settings.operations.enabled && settings.maps_fhir(),
        );
        if !open.is_empty() {
            tracing::warn!(
                surfaces = open.join(","),
                "[auth] is off: these surfaces authenticate no caller and serve every request"
            );
        }
    }
    state = inbound::open_sources(settings, state)?;
    let mut lanes = startup::lanes(settings);
    if let Some(lane) = settings.facade.as_ref() {
        let mut lane = lane.clone();
        if let Some(audit) = settings.audit.as_ref() {
            let log = start_audit(audit, settings, &lane, &state).await?;
            subjects::audited(&mut lane, &log);
            state = state.with_access_log(Arc::new(log));
        }
        state = subjects::cached(&mut lane, state)?;
        if let Some(packages) = packages(&lane.packages).await? {
            state = state.with_packages(packages);
        }
        let (mounted, counts) = build_facade(settings, &lane, &state)
            .await
            .context("starting the FHIR facade")?;
        let mut mounted = mounted
            .with_usage(Arc::clone(state.usage_window()))
            .with_traffic(Arc::clone(state.traffic()));
        if let Some(store) = state.store() {
            mounted = mounted.with_failures(Arc::new(crate::failures::queue::Queue::new(
                store.pool().clone(),
            )));
        }
        state = state.with_facade(Arc::new(mounted));
        set_counts(&mut lanes, "facade", counts);
    }
    state = start_links(settings, state)?;
    if settings.operator.is_some() {
        let operator = build_operator(
            settings,
            (state.cdr(), state.shipped()),
            state.store(),
            state.facade().cloned(),
            state.operations_handle().cloned(),
            state
                .sources()
                .map(|sources| Arc::clone(sources.structuremaps())),
        )
        .await
        .context("starting the operator API")?;
        state = etl_lanes(settings, state.with_operator(Arc::new(operator)))?;
    }
    if let Some(operations) = state.operations() {
        set_counts(&mut lanes, "operations", operation_counts(operations));
    }
    let mut face = None;
    if let Some(lane) = settings.hl7v2.as_ref() {
        let started = start_hl7v2(settings, lane, &state)
            .await
            .context("starting the HL7 v2 face")?;
        state = reported(state, lane, &started);
        face = Some(started);
    }
    let (state, feeds) = Box::pin(feeds::follow_change_feed(settings, state)).await?;
    let workers = inbound::workers(settings, &state);
    Ok(Started {
        state,
        lanes,
        face,
        feeds,
        workers,
    })
}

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
fn reported(state: AppState, lane: &config::Hl7v2Settings, started: &StartedFace) -> AppState {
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
async fn start_hl7v2(
    settings: &Settings,
    lane: &config::Hl7v2Settings,
    state: &AppState,
) -> anyhow::Result<StartedFace> {
    use anyhow::Context;

    let facade = state
        .facade()
        .cloned()
        .context("the HL7 v2 face writes through the facade, and the facade is off")?;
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
        }));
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
        let ended = serve_until(listener, app, server, lifecycle, stopped(stop)).await;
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
        let ended = hl7v2::serve_until(socket, face, mllp_listener, listening, stopped(stop)).await;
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
            stopped(stop),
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

/// Completes once `stop` reads `true`.
pub(crate) fn stopped(
    stop: &tokio::sync::watch::Sender<bool>,
) -> impl Future<Output = ()> + Send + 'static {
    let mut receiver = stop.subscribe();
    async move {
        let _settled = receiver.wait_for(|stopped| *stopped).await.is_ok();
    }
}

/// Records `counts` on the lane called `name`.
fn set_counts(lanes: &mut [startup::Lane], name: &str, counts: startup::MappingCounts) {
    if let Some(lane) = lanes.iter_mut().find(|lane| lane.name == name) {
        lane.mappings = Some(counts);
    }
}

/// Returns what the operations lane compiled: one program per context, over
/// the distinct templates the programs name.
fn operation_counts(lane: &crate::operations::lane::OperationsLane) -> startup::MappingCounts {
    let set = lane.programs();
    let programs = set.programs();
    let contexts: std::collections::BTreeSet<&str> = programs
        .iter()
        .map(|program| program.context().as_str())
        .collect();
    let templates: std::collections::BTreeSet<&str> = programs
        .iter()
        .map(|program| program.template().id().as_str())
        .collect();
    startup::MappingCounts {
        contexts: contexts.len(),
        programs: programs.len(),
        templates: templates.len(),
    }
}

/// Opens the access-record lane `audit` describes for the facade `lane` over
/// the CDR of `settings`, its outbox and its category register in the state
/// store of `state`.
async fn start_audit(
    audit: &crate::audit::Settings,
    settings: &Settings,
    lane: &config::FacadeSettings,
    state: &AppState,
) -> anyhow::Result<crate::audit::AccessLog> {
    use anyhow::Context;

    let base = url::Url::parse(&lane.settings.base_url)
        .context("reading [facade] base_url as the address the access records name")?;
    let cdr = settings
        .cdr
        .as_ref()
        .context("the facade needs a [cdr] section: it maps every request onto CDR operations")?;
    let store = state.store().context(
        "the access-record lane keeps its outbox in the state store, and [state] is not set",
    )?;
    let registers = state.registers().cloned().context(
        "the access records are classified by a settings register, and [state] is not set",
    )?;
    let log = crate::audit::AccessLog::open(audit, (&base, &cdr.base_url), store, registers)
        .await
        .context("reading the audit-categories register the access records are classified by")?;
    tracing::info!(
        lane = "audit",
        repository = %startup::host_of(audit.feed.endpoint()).unwrap_or_default(),
        "the facade records every access in the audit trail"
    );
    Ok(log)
}

/// Builds the operator API over the configured mapping directories, with the
/// running load as the checker sees it.
///
/// With the state store, the running revision's console files join the
/// provisioned ones here and the start is refused when they do not compile;
/// without it, the check runs once over the inputs `mapping check` reads.
/// The search declaration of each context comes from the facade when it
/// runs (no specification governs the operator surface: our own design).
async fn build_operator(
    settings: &Settings,
    (cdr, shipped): (Option<&cdr::CdrClient>, Option<&Arc<Keeper>>),
    store: Option<&crate::store::Store>,
    facade: Option<Arc<facade::Facade>>,
    operations: Option<Arc<crate::operations::lane::OperationsLane>>,
    structuremaps: Option<Arc<crate::structuremap::Running>>,
) -> anyhow::Result<operator::Operator> {
    use anyhow::Context;

    let needs_cdr = settings.mappings.is_none() && (settings.maps_fhir() || store.is_some());
    let cdr = cdr.filter(|_| needs_cdr).cloned();
    let mut roots = Vec::new();
    if let Some(directory) = settings.mapping_directory.as_ref() {
        roots.push(crate::mappings::files::Root::new(
            crate::mappings::files::Language::Fhirconnect,
            directory.clone(),
        ));
    }
    if let Some(directory) = settings.omocl_directory.as_ref() {
        roots.push(crate::mappings::files::Root::new(
            crate::mappings::files::Language::Omocl,
            directory.clone(),
        ));
    }
    let searches = facade.as_ref().map_or_else(BTreeMap::new, |facade| {
        let mappings = facade.mappings();
        operator::reload::searches(mappings.programs(), mappings.search())
    });
    let built = if let Some(store) = store {
        let reloader = operator::reload::Reloader {
            fhirconnect: settings.mapping_directory.clone(),
            shipped: settings.shipped.clone(),
            keeper: shipped.cloned(),
            templates: settings
                .mappings
                .as_ref()
                .map(|mappings| mappings.templates.clone()),
            cdr,
            omocl: settings.omocl_directory.is_some(),
            facade,
            operations,
            structuremaps,
        };
        let revisions = crate::mappings::revisions::Revisions::new(store);
        revisions
            .baseline()
            .await
            .context("recording the baseline revision of the mapping set")?;
        let operator = Arc::new(
            operator::Operator::new(
                roots,
                operator::snapshot::Snapshot::new(check::Report::default(), searches),
            )
            .with_saving(revisions, reloader),
        );
        operator
            .converge(operator::watch::When::Always)
            .await
            .context("loading the running revision of the console's mapping files")?;
        Arc::try_unwrap(operator).map_err(|_shared| {
            anyhow::anyhow!("the operator API is still shared after its boot load")
        })?
    } else {
        let report = match check::inputs(settings, cdr.as_ref()) {
            Ok(inputs) => check::check(inputs)
                .await
                .context("checking the mapping set")?,
            Err(check::Error::NothingConfigured) => check::Report::default(),
            Err(error) => return Err(error).context("reading the mapping inputs"),
        };
        operator::Operator::new(roots, operator::snapshot::Snapshot::new(report, searches))
    };
    let built = match settings.configuration.clone() {
        Some(configuration) => built.with_configuration(configuration),
        None => built,
    };
    let built = match shipped {
        Some(keeper) => built.with_holds(Arc::clone(keeper.holds())),
        None => built,
    };
    tracing::info!(
        lane = "operator",
        roots = built.roots().len(),
        diagnostics = built.snapshot().report().diagnostics().len(),
        saving = store.is_some(),
        "the operator API is mounted under /operator"
    );
    Ok(built)
}

/// Builds the FHIR facade this deployment mounts and returns it with what its
/// mapping set loaded.
///
/// The mapping set is read and compiled once, at boot, against the templates
/// the CDR holds, so a mapping that does not compile refuses the start rather
/// than the first request that touches it (no specification governs this: our own design). The
/// identity map is opened here too, so a store without `[state.seal]` or of
/// another derivation is a boot error.
async fn build_facade(
    settings: &Settings,
    lane: &config::FacadeSettings,
    app: &AppState,
) -> anyhow::Result<(facade::Facade, startup::MappingCounts)> {
    use anyhow::Context;

    let client = app
        .cdr()
        .cloned()
        .context("the facade needs a [cdr] section: it maps every request onto CDR operations")?;
    if !settings.maps_fhir() {
        anyhow::bail!("the facade needs [mappings] shipped or directory: it runs those mappings");
    }
    let directory = settings.mapping_directory.as_deref();
    let sets = facade::programs::read_sets(&settings.shipped, directory)
        .context("reading the mapping sets")?;
    let library = app.shipped().map(|keeper| keeper.library());
    let templates = facade::programs::fetch_templates(&sets, &client, library)
        .await
        .context("fetching the templates the mappings name")?;
    let programs = facade::programs::compile_sets(&sets, &templates)
        .context("compiling the mapping set")?
        .kept_by(app.shipped());
    facade::programs::check_parties(&programs, client.demographic().is_some())
        .context("checking the party contexts against [cdr] demographic")?;
    facade::programs::check_party_search(&programs, lane.party_search.as_ref())
        .context("checking [facade.party_search] against the party contexts")?;
    let owned: Vec<&str> = [
        (lane.app_state, facade::app_state::BASIC),
        (lane.launch_task, facade::launch_task::TASK),
        (lane.endpoints.is_some(), facade::endpoint::ENDPOINT),
        (lane.mhd, facade::mhd::DOCUMENT_REFERENCE),
        (lane.mhd, facade::mhd::LIST),
    ]
    .into_iter()
    .filter_map(|(on, resource_type)| on.then_some(resource_type))
    .collect();
    facade::programs::check_owned(&programs, &owned)
        .context("checking the contexts against [facade.app_state], [facade.launch_task], [facade.endpoint] and [facade.mhd]")?;
    tracing::info!(
        lane = "facade",
        types = programs
            .resource_types()
            .iter()
            .cloned()
            .collect::<Vec<String>>()
            .join(","),
        "the FHIR facade serves these resource types"
    );
    let counts = startup::MappingCounts {
        contexts: sets.iter().map(|set| set.contexts().count()).sum(),
        programs: programs.len(),
        templates: templates.len(),
    };
    let search = facade::search::load_sets(&settings.shipped, directory, &programs)
        .context("reading the searches")?;
    let state = app.store().context(
        "the facade needs a [state] section: every replica resolves its identities in the state store",
    )?;
    let store = crate::identity::state::StateStore::open(state)
        .await
        .context("opening the identity map in the state store")?
        .with_copy(state.identity_copy_entries());
    let owned = |on: bool| on.then(|| Arc::new(facade::owned::OwnedStore::open(state)));
    let app_state = owned(lane.app_state);
    let launch_tasks = owned(lane.launch_task);
    let summary = match (lane.summary.as_ref(), app.packages()) {
        (Some(summary), Some(packages)) => Some(
            build_summary(summary, Arc::clone(packages), &programs, (&client, library))
                .await
                .context("building the patient summary of [facade.summary]")?,
        ),
        (Some(_), None) => anyhow::bail!(
            "the patient summary validates each document over [facade] packages, and none is set"
        ),
        (None, _) => None,
    };
    let built = facade::Facade::new(programs, Arc::new(store), client, lane.settings.clone())
        .with_translator(
            Translator::new(app.terminology().cloned())
                .with_display_fallback(settings.display_fallback)
                .with_cache(app.terminology_cache().cloned()),
        );
    Ok((
        built
            .with_search(search, lane.search)
            .with_references(lane.references.clone())
            .with_identifier_search(lane.identifier.clone())
            .with_party_search(lane.party_search.clone())
            .with_binding_issuers(lane.binding_issuers.clone())
            .with_consent(lane.consent.clone())
            .with_app_state(app_state)
            .with_launch_tasks(launch_tasks)
            .with_summary(summary)
            .with_endpoints(lane.endpoints.clone())
            .with_mhd(lane.mhd)
            .with_cors(lane.cors.clone())
            .with_fhirpath(settings.fhirpath),
        counts,
    ))
}

/// Reads the FHIR packages of `[facade] packages` once at boot, `None` when
/// the list is empty, so a package set that does not read refuses the start.
async fn packages(
    paths: &[std::path::PathBuf],
) -> anyhow::Result<Option<Arc<ferrobridge_validator::set::PackageSet>>> {
    use anyhow::Context;

    if paths.is_empty() {
        return Ok(None);
    }
    let paths = paths.to_vec();
    let packages =
        tokio::task::spawn_blocking(move || ferrobridge_validator::set::PackageSet::load(paths))
            .await
            .context("reading the profile packages")?
            .context("reading the profile packages of [facade] packages")?;
    Ok(Some(Arc::new(packages)))
}

/// Builds the patient summary `summary` configures: the EPS project compiled
/// against the patient summary template, over `packages`. The template is the
/// one `library` ships, or the one the CDR serves, and one that cannot serve
/// refuses the start.
async fn build_summary(
    summary: &config::SummarySettings,
    packages: Arc<ferrobridge_validator::set::PackageSet>,
    programs: &facade::programs::Programs,
    (client, library): (&cdr::CdrClient, Option<&Library>),
) -> anyhow::Result<facade::summary::Summary> {
    use anyhow::Context;

    if programs.party(facade::summary::PATIENT).is_none() {
        anyhow::bail!(
            "the patient summary reads its patient through a Patient party context, and the mapping set loads none"
        );
    }
    let id = facade::summary::Summary::template_id();
    if let Some(shipped) = library.and_then(|library| library.get(id)) {
        return facade::summary::Summary::new(shipped.source(), packages, summary.operator.clone())
            .with_context(|| format!("compiling the patient summary project against {id}"));
    }
    let template_id =
        cdr::ids::template_id(id).with_context(|| format!("reading {id} as a template id"))?;
    let template = match client
        .template(&template_id)
        .await
        .with_context(|| format!("fetching the template {id}"))?
    {
        cdr::template::TemplateOutcome::Found(template) => template,
        cdr::template::TemplateOutcome::UnknownTemplate => {
            anyhow::bail!("the CDR holds no template {id}")
        }
        cdr::template::TemplateOutcome::BadRequest(upstream) => {
            anyhow::bail!(
                "the CDR refused the template {id} with {}",
                upstream.status()
            )
        }
    };
    facade::summary::Summary::new(&template, packages, summary.operator.clone())
        .with_context(|| format!("compiling the patient summary project against {id}"))
}

/// Returns `state` serving the person's SMART Health Links when `[shl]` is
/// on, with the sweep of its store started.
fn start_links(settings: &Settings, state: AppState) -> anyhow::Result<AppState> {
    use anyhow::Context;

    let (Some(shl), Some(mounted)) = (settings.shl.as_ref(), state.facade()) else {
        return Ok(state);
    };
    let store = state.store().context(
        "the links need a [state] section: every replica serves them from the state store",
    )?;
    let links = crate::shl::Links::open(
        store,
        shl.clone(),
        Arc::clone(mounted),
        state.access_log().cloned(),
    )
    .context("opening the links in the state store")?;
    let links = Arc::new(links);
    tracing::info!(
        lane = "shl",
        "the person's SMART Health Links are served under /shl"
    );
    Ok(state.with_links(links))
}

/// Returns the names of the surfaces `[auth]` guards that run: the facade,
/// the operator API, and the FHIRconnect operations over a mapping set.
///
/// A server with none of them serves only `/` and the health routes, so an
/// `[auth]` that is off leaves nothing open and warrants no warning (no
/// specification governs this: our own design).
fn guarded_surfaces(facade: bool, operator: bool, operations: bool) -> Vec<&'static str> {
    [
        (facade, "facade"),
        (operator, "operator"),
        (operations, "operations"),
    ]
    .into_iter()
    .filter_map(|(runs, name)| runs.then_some(name))
    .collect()
}

/// Returns `state` with the operator's OMOP ETL lanes: the run history when
/// `[cdm]` is set, the dry run when `[etl]` is set beside it, and the
/// launcher of its runs when the bridge can run the ETL.
///
/// # Errors
///
/// Fails when the run history's connection cannot be prepared or the
/// launcher's lease lane is refused.
fn etl_lanes(settings: &Settings, mut state: AppState) -> anyhow::Result<AppState> {
    use anyhow::Context as _;
    if let Some(cdm) = settings.cdm.as_ref() {
        let history = crate::etl::history::Store::new(cdm)
            .context("preparing the connection the run history is read through")?;
        state = state.with_etl_history(Arc::new(history));
        if let Some(etl) = settings.etl.as_ref() {
            state = state.with_dry_run(Arc::new(crate::etl::dry_run::DryRun::new(
                etl.clone(),
                cdm.clone(),
            )));
        }
    }
    if let Some(cdr) = state.cdr()
        && let Some(job) = crate::etl::launch::Job::new(settings, cdr, state.store())
    {
        let launcher = crate::etl::launch::Launcher::new(Arc::new(job), state.store())
            .context("preparing the launcher of the operator's ETL runs")?;
        state = state.with_etl_launcher(Arc::new(launcher));
    }
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::guarded_surfaces;

    #[test]
    fn only_a_running_guarded_surface_is_named() {
        assert_eq!(guarded_surfaces(false, false, false), Vec::<&str>::new());
        assert_eq!(vec!["facade"], guarded_surfaces(true, false, false));
        assert_eq!(
            vec!["operator", "operations"],
            guarded_surfaces(false, true, true)
        );
    }
}
