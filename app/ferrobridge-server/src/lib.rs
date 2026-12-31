// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The FerroBRIDGE server library: the run path the `ferrobridge` binary and
//! its integration tests share.
//!
//! [`cli`] parses the command line, [`config`] reads the file, the
//! environment and the `--set` pairs into one [`config::Settings`],
//! `ferrohealth-telemetry` installs the console, [`router`] builds the HTTP
//! surface over [`state::AppState`] inside the stack of `ferrohealth-server`,
//! and [`serve_until`] runs it on a bound listener until the process is asked
//! to stop. `main.rs` only hands in the arguments and returns the exit code.
#![doc(test(attr(deny(warnings))))]

pub mod aql;
pub mod assurance;
pub mod audit;
pub mod banner;
pub mod boot;
pub mod build_info;
pub mod cdr;
pub(crate) mod trace361;
pub mod change_feed;
pub mod check;
pub mod cli;
pub mod config;
pub mod connections;
pub mod consent;
pub mod credentials;
pub mod erasure;
pub mod etl;
pub mod events;
pub mod facade;
pub mod failures;
pub mod hl7v2;
pub mod identity;
pub mod identity_source;
pub mod inbound;
pub mod indicators;
mod jobs;
mod lanes;
pub mod mappings;
pub mod misfiled;
pub mod mount;
pub mod notify;
pub mod operations;
pub mod operator;
pub mod outbound;
pub mod outcome_excerpt;
pub mod panic;
pub mod problem;
pub mod quality;
pub mod retry;
pub mod settings;
pub mod setup;
pub mod shl;
pub mod smart;
pub mod sources;
pub mod startup;
pub mod state;
pub mod store;
pub mod structuremap;
pub mod terminology;
pub mod traffic;
pub mod usage_report;
pub mod walk;

use std::future::Future;
use std::io::IsTerminal;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::Request;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use ferrohealth_config::loader::Loaded;
use ferrohealth_server::cli::{Common, ConfigCommand};
use ferrohealth_server::health::Health;
use ferrohealth_server::healthcheck::Outcome;
use ferrohealth_server::run::{EXIT_CONFIG, Run, chain};
use ferrohealth_server::section::ServerSection;
use ferrohealth_server::serve::{Drained, ServeError};
use ferrohealth_server::stack::{self, StackPolicy};
use ferrohealth_telemetry::request_log::{RequestId, RequestLog};
use ferrohealth_telemetry::telemetry::{Console, Service};
use http::HeaderValue;
use tokio::net::TcpListener;

use crate::cli::Cli;
use crate::config::{Config, Process, Settings};
use crate::state::AppState;

/// The exit code of a `mapping check` that could not run: a directory it
/// cannot read, or a CDR that does not serve a template.
///
/// `EX_UNAVAILABLE` from `sysexits`, so a pipeline tells a check that did
/// not run from a set that failed it, which exits 1.
pub const EXIT_CHECK_UNAVAILABLE: u8 = 69;

/// How long `healthcheck` waits for the running server's answer.
pub const HEALTHCHECK_TIMEOUT: Duration = Duration::from_secs(3);

/// Runs the binary with `args` and returns the process exit code.
///
/// `args` is the whole argument vector, the program name included, so the
/// command-line parser reports usage under the right name. The family's run
/// path parses it, answers help, the version and a usage error with clap's
/// exit code, and runs the job on its multi-threaded runtime.
pub fn run<I>(args: I) -> ExitCode
where
    I: IntoIterator<Item = String>,
{
    Run::new("ferrobridge").run(
        args,
        |cli: Cli| async move { Ok(Box::pin(dispatch(cli)).await) },
    )
}

/// Runs the job `cli` names and returns the process exit code.
#[expect(
    clippy::print_stderr,
    reason = "a refused configuration is reported before any log subscriber exists"
)]
async fn dispatch(cli: Cli) -> ExitCode {
    let job = Job::of(&cli.command);
    if let Job::LogicalModel {
        openapi,
        schema,
        url,
    } = &job
    {
        return jobs::logical_model_command(openapi, schema, url);
    }
    if let Job::MappingTemplates { directory, names } = &job {
        return jobs::mapping_templates_command(directory, names);
    }
    let loaded = match Config::load(cli.config.config.as_deref(), &cli.config.sets) {
        Ok(loaded) => loaded,
        Err(error) => {
            eprintln!("ferrobridge: cannot start: {}", chain(&error));
            return ExitCode::from(EXIT_CONFIG.get());
        }
    };
    match job {
        Job::ConfigCheck => return config_check(loaded),
        Job::Healthcheck => return healthcheck_command(&loaded.settings().server).await,
        _ => {}
    }
    let config = Config::from_loaded(loaded);
    let resolved = match job {
        Job::Serve => config.resolve(Process::Server),
        _ => config.resolve(Process::Job),
    };
    let mut settings = match resolved {
        Ok(settings) => settings,
        Err(error) => {
            eprintln!("ferrobridge: cannot start: {}", chain(&error));
            return ExitCode::from(EXIT_CONFIG.get());
        }
    };
    let console = Console::detect();
    if matches!(job, Job::Serve) {
        banner::print(
            &startup::lanes(&settings),
            settings
                .telemetry
                .format
                .resolve(std::io::stdout().is_terminal()),
        );
    }
    // NOTE: no specification governs this: our own design; `mapping check`
    // installs no log subscriber, so its report is the whole of stdout.
    if matches!(job, Job::MappingCheck { .. }) {
        return Box::pin(job.run(settings)).await;
    }
    let service = Service::new("ferrobridge", build_info::VERSION);
    // The clearing keeps an `https` collector cleared for revocation, and
    // stops when dropped, so it lives as long as the job runs.
    let (telemetry, _clearing) =
        match ferrohealth_server::telemetry::build(&settings.telemetry, service) {
            Ok(built) => built,
            Err(error) => {
                eprintln!("ferrobridge: cannot start: {}", chain(&error));
                return ExitCode::from(EXIT_CONFIG.get());
            }
        };
    match telemetry.install(&settings.telemetry, &console) {
        Ok(filter) => settings.log_filter = Some(filter),
        Err(error) => {
            eprintln!("ferrobridge: cannot start: {}", chain(&error));
            return ExitCode::from(EXIT_CONFIG.get());
        }
    }
    identity_source::holder::count_on(&telemetry.meter("ferrobridge"));
    ferrohealth_telemetry::panic::install_hook();
    for unverified in &settings.unverified_transport {
        unverified.warn();
    }
    let terminal = std::io::stdout().is_terminal();
    tracing::info!(
        format = match settings.telemetry.format.resolve(terminal) {
            ferrohealth_telemetry::section::Rendering::Json => "json",
            ferrohealth_telemetry::section::Rendering::Pretty => "pretty",
        },
        colour = console.colour(settings.telemetry.format),
        filter = settings.telemetry.filter.as_str(),
        "console"
    );
    let code = Box::pin(job.run(settings)).await;
    if let Err(error) = telemetry.shutdown() {
        tracing::warn!(error = %error, "the telemetry did not flush");
    }
    code
}

/// `ferrobridge config check`: the running tree with every secret redacted
/// and where each key came from, then every refusal the resolution finds.
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "config check prints the running tree for a person and its refusals on stderr"
)]
fn config_check(loaded: Loaded<Config>) -> ExitCode {
    let report = match ferrohealth_config::report::check_report(&loaded) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("ferrobridge config check: {}", chain(&error));
            return ExitCode::from(EXIT_CONFIG.get());
        }
    };
    println!("{report}");
    match Config::from_loaded(loaded).resolve(Process::Server) {
        Ok(settings) => {
            let visits = settings.etl.as_ref().and_then(|etl| etl.visits.as_ref());
            if visits.is_some_and(|visits| visits.query.trusts_filled_starts()) {
                eprintln!(
                    "ferrobridge config check: warning: {}",
                    etl::visits::FILLED_STARTS
                );
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("ferrobridge config check: {}", chain(&error));
            ExitCode::from(EXIT_CONFIG.get())
        }
    }
}

/// `ferrobridge healthcheck`: silent when the server beside this process is
/// ready, the reason on stderr otherwise.
#[expect(
    clippy::print_stderr,
    reason = "the probe's refusal is the whole of its output, and no log subscriber exists"
)]
async fn healthcheck_command(section: &ServerSection) -> ExitCode {
    let outcome = healthcheck(section).await;
    if outcome.exit_code() == 0 {
        return ExitCode::SUCCESS;
    }
    eprintln!("ferrobridge healthcheck: {outcome}");
    ExitCode::FAILURE
}

/// Asks the server `section` configures for its readiness over loopback.
pub async fn healthcheck(section: &ServerSection) -> Outcome {
    use ferrohealth_server::healthcheck::{check, check_tls, target};
    let address = target(section.listen);
    let base = section.base_path.as_str();
    match &section.tls {
        None => check(address, base, HEALTHCHECK_TIMEOUT).await,
        Some(tls) => match ferrohealth_server::tls::HealthcheckTls::read_of(
            tls,
            ferrohealth_server::tls::TlsKeys::SERVER,
        ) {
            Ok(pinned) => check_tls(address, base, HEALTHCHECK_TIMEOUT, &pinned).await,
            Err(error) => Outcome::Failed(format!("the TLS files do not read: {error}")),
        },
    }
}

impl Job {
    /// Returns the job `command` names.
    fn of(command: &cli::Command) -> Self {
        match command {
            cli::Command::Common(Common::Serve) => Self::Serve,
            cli::Command::Common(Common::Config {
                command: ConfigCommand::Check,
            }) => Self::ConfigCheck,
            cli::Command::Common(Common::Healthcheck) => Self::Healthcheck,
            cli::Command::Check { format } => Self::SetupCheck { format: *format },
            cli::Command::Cdm {
                command: cli::Cdm::Init { with_constraints },
            } => Job::CdmInit {
                with_constraints: *with_constraints,
            },
            cli::Command::Etl {
                command: cli::Etl::Run { resume, since },
            } => Job::EtlRun(etl::RunOptions {
                resume: *resume,
                since: since.clone(),
                retry: None,
            }),
            cli::Command::Vocab {
                command: cli::Vocab::Load { directory, schema },
            } => Job::VocabLoad {
                directory: directory.clone(),
                schema: schema.clone(),
            },
            cli::Command::Etl {
                command: cli::Etl::Fhir { input, extracted },
            } => Job::EtlFhir {
                input: input.clone(),
                extracted: *extracted,
            },
            cli::Command::Mapping {
                command: cli::Mapping::Check { format, vocabulary },
            } => Job::MappingCheck {
                format: *format,
                vocabulary: *vocabulary,
            },
            cli::Command::Dq {
                command: cli::Dq::Check { format },
            } => Job::DqCheck { format: *format },
            cli::Command::Mapping {
                command:
                    cli::Mapping::LogicalModel {
                        openapi,
                        schema,
                        url,
                    },
            } => Job::LogicalModel {
                openapi: openapi.clone(),
                schema: schema.clone(),
                url: url.clone(),
            },
            cli::Command::Mapping {
                command: cli::Mapping::Templates { directory, names },
            } => Job::MappingTemplates {
                directory: directory.clone(),
                names: names.clone(),
            },
            cli::Command::Forget { command } => Job::Forget(command.clone()),
        }
    }

    /// Runs the job under `settings` and returns the process exit code.
    #[expect(
        clippy::print_stderr,
        reason = "a missing section and a refused check are reported on stderr, outside the report on stdout"
    )]
    async fn run(self, settings: Settings) -> ExitCode {
        match self {
            Job::ConfigCheck | Job::Healthcheck => ExitCode::SUCCESS,
            Job::LogicalModel {
                openapi,
                schema,
                url,
            } => jobs::logical_model_command(&openapi, &schema, &url),
            Job::MappingTemplates { directory, names } => {
                jobs::mapping_templates_command(&directory, &names)
            }
            Job::Serve => match Box::pin(serve_command(settings)).await {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    tracing::error!(error = format!("{error:#}"), "cannot serve");
                    ExitCode::FAILURE
                }
            },
            Job::SetupCheck { format } => jobs::setup_check_command(&settings, format).await,
            Job::CdmInit { with_constraints } => {
                let Some(cdm) = settings.cdm else {
                    eprintln!("ferrobridge: cannot start: `cdm init` needs a [cdm] section");
                    return ExitCode::from(EXIT_CONFIG.get());
                };
                match jobs::cdm_init_command(&cdm, with_constraints).await {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(error) => failed("cdm init", &error),
                }
            }
            Job::VocabLoad { directory, schema } => {
                let Some(cdm) = settings.cdm else {
                    eprintln!("ferrobridge: cannot start: `vocab load` needs a [cdm] section");
                    return ExitCode::from(EXIT_CONFIG.get());
                };
                match jobs::vocab_load_command(&cdm, &directory, &schema).await {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(error) => failed("vocab load", &error),
                }
            }
            Job::EtlRun(options) => {
                if let Some(missing) = etl::job::missing_section(&settings) {
                    eprintln!("ferrobridge: cannot start: `etl run` needs {missing}");
                    return ExitCode::from(EXIT_CONFIG.get());
                }
                match jobs::etl_run_command(&settings, &options).await {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(error) => failed("etl run", &error),
                }
            }
            Job::DqCheck { format } => {
                let Some(cdm) = settings.cdm else {
                    eprintln!("ferrobridge: cannot start: `dq check` needs a [cdm] section");
                    return ExitCode::from(EXIT_CONFIG.get());
                };
                match jobs::dq_check_command(&cdm, format).await {
                    Ok(true) => ExitCode::SUCCESS,
                    Ok(false) => ExitCode::FAILURE,
                    Err(error) => {
                        tracing::error!(error = format!("{error:#}"), "dq check failed");
                        ExitCode::from(EXIT_CHECK_UNAVAILABLE)
                    }
                }
            }
            Job::EtlFhir { input, extracted } => {
                if let Some(missing) = etl::job::missing_fhir_section(&settings) {
                    eprintln!("ferrobridge: cannot start: `etl fhir` needs {missing}");
                    return ExitCode::from(EXIT_CONFIG.get());
                }
                match jobs::etl_fhir_command(&settings, &input, extracted).await {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(error) => failed("etl fhir", &error),
                }
            }
            Job::Forget(command) => Box::pin(forget_command(&settings, &command)).await,
            Job::MappingCheck { format, vocabulary } => {
                match jobs::mapping_check_command(&settings, format, vocabulary).await {
                    Ok(true) => ExitCode::SUCCESS,
                    Ok(false) => ExitCode::FAILURE,
                    Err(jobs::CheckFailure::Configuration(error)) => {
                        eprintln!("ferrobridge: cannot check: {}", chain(&error));
                        ExitCode::from(EXIT_CONFIG.get())
                    }
                    Err(jobs::CheckFailure::Run(error)) => {
                        eprintln!("ferrobridge: cannot check: {error:#}");
                        ExitCode::from(EXIT_CHECK_UNAVAILABLE)
                    }
                }
            }
        }
    }
}

/// `ferrobridge forget`: succeeds only when what `command` names was removed.
#[expect(
    clippy::print_stderr,
    reason = "a missing section and a refusal are reported on stderr, outside the report on stdout"
)]
async fn forget_command(settings: &Settings, command: &cli::Forget) -> ExitCode {
    if let Some(missing) = erasure::missing_section(settings, command) {
        eprintln!("ferrobridge: cannot start: `forget` needs {missing}");
        return ExitCode::from(EXIT_CONFIG.get());
    }
    match jobs::forget_command(settings, command).await {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("ferrobridge forget: {}", chain(&error));
            ExitCode::FAILURE
        }
    }
}

/// Logs why the job called `job` failed and returns its exit code.
fn failed(job: &str, error: &anyhow::Error) -> ExitCode {
    tracing::error!(error = format!("{error:#}"), "{job} failed");
    ExitCode::FAILURE
}

/// The jobs the binary runs today.
enum Job {
    /// `serve`.
    Serve,
    /// `config check`.
    ConfigCheck,
    /// `healthcheck`.
    Healthcheck,
    /// `check`.
    SetupCheck {
        /// How the report is written.
        format: cli::ReportFormat,
    },
    /// `cdm init`.
    CdmInit {
        /// Whether OHDSI's foreign keys follow the tables.
        with_constraints: bool,
    },
    /// `vocab load`.
    VocabLoad {
        /// The directory holding the download.
        directory: std::path::PathBuf,
        /// The schema the vocabulary tables live in.
        schema: String,
    },
    /// `etl run`.
    EtlRun(etl::RunOptions),
    /// `dq check`.
    DqCheck {
        /// How the result is written.
        format: cli::ReportFormat,
    },
    /// `etl fhir`.
    EtlFhir {
        /// The FHIR input.
        input: Vec<std::path::PathBuf>,
        /// The day the input left its source.
        extracted: Option<jiff::civil::Date>,
    },
    /// `mapping check`.
    MappingCheck {
        /// How the report is written.
        format: cli::ReportFormat,
        /// Whether the OMOCL literals are checked against the vocabulary.
        vocabulary: bool,
    },
    /// `forget`.
    Forget(cli::Forget),
    /// `mapping templates`, which reads no configuration.
    MappingTemplates {
        /// The directory the templates are written into.
        directory: std::path::PathBuf,
        /// The names of the sets.
        names: Vec<String>,
    },
    /// `mapping logical-model`, which reads no configuration.
    LogicalModel {
        /// The `OpenAPI` document.
        openapi: std::path::PathBuf,
        /// The schema.
        schema: String,
        /// The model's canonical URL.
        url: String,
    },
}

/// Serves until the process is asked to stop.
async fn serve_command(settings: Settings) -> anyhow::Result<()> {
    use anyhow::Context;

    build_info::log();
    let listen = settings.server.listen;
    let bind = move || async move {
        TcpListener::bind(listen)
            .await
            .with_context(|| format!("binding {listen}"))
    };
    Box::pin(boot::serve_settings(
        &settings,
        bind,
        retry::Backoff::default(),
        ferrohealth_server::serve::shutdown_signal(),
    ))
    .await?;
    tracing::info!("ferrobridge stopped");
    Ok(())
}

/// Builds the HTTP application over `state` inside the family's stack.
///
/// `GET /` answers a small JSON document naming the product and its version,
/// and the stack serves `/health`, `/health/liveness`, `/health/readiness`
/// and `/health/info` over the state's indicators. The two FHIRconnect
/// operations and their direct forms are mounted under `/fhir`. Every route
/// passes the layer of [`facade::guard::layer`], which checks the credential
/// of a request under `/fhir` when the state carries a resource server and
/// leaves the facade open when it does not.
///
/// Inside the guard, [`assurance::require`] refuses a caller below the
/// assurance level `[assurance] fhir` names, before any record is taken.
/// With `[audit]` on, every facade access an authenticated caller makes
/// passes the layer of [`facade::audit::record`] inside that, which
/// records it and refuses it when its record has no place.
///
/// Outside the guard, [`facade::cors::apply`] answers the CORS of the FHIR
/// base: any origin on the discovery document and the `CapabilityStatement`,
/// the origins `[facade.cors]` lists on the REST routes.
pub fn router(state: Arc<AppState>, server: &ServerSection) -> Router {
    let app_state = state
        .facade()
        .is_some_and(|mounted| mounted.app_state().is_some());
    let mut routes = Router::new().route("/", get(root)).merge(
        operations::router(state.served_operations()).layer(axum::middleware::from_fn_with_state(
            "operations",
            connections::calls::scoped,
        )),
    );
    if let Some(intake) = state.intake() {
        routes = routes.merge(inbound::intake::routes(Arc::clone(intake)));
    }
    if let Some(smart) = state.auth() {
        routes = routes.merge(smart::routes(smart, app_state));
        if let Some(links) = state.links() {
            routes = routes.merge(shl::routes(Arc::clone(links), smart));
        }
        if let Some(running) = state.pseudonyms() {
            routes = routes.merge(identity_source::feed::routes(
                running,
                smart,
                state.misfiled().cloned(),
            ));
        }
        if let Some(operator) = state.operator() {
            routes = routes.merge(operator::mounted(&state, operator, smart));
        }
    }
    if let Some(mounted) = state.facade() {
        routes = routes.merge(facade_routes(&state, mounted));
    }
    if let (Some(log), Some(mounted)) = (state.access_log(), state.facade()) {
        let recording = facade::audit::Recording::new(Arc::clone(log), Arc::clone(mounted));
        routes = routes.layer(axum::middleware::from_fn_with_state(
            Arc::new(recording),
            facade::audit::record,
        ));
    }
    if let Some(smart) = state.auth() {
        routes = routes.layer(axum::middleware::from_fn_with_state(
            smart.assurance(assurance::RouteClass::Fhir),
            assurance::require,
        ));
    }
    let routes = routes.layer(facade::guard::layer(state.auth().map(AsRef::as_ref)));
    let routes = routes.layer(axum::middleware::from_fn_with_state(
        Arc::clone(state.facade_requests()),
        facade::requests::count,
    ));
    let cors = state
        .facade()
        .map_or_else(facade::cors::Cors::default, |mounted| {
            mounted.cors().clone()
        });
    let routes = routes.layer(axum::middleware::from_fn_with_state(
        cors,
        facade::cors::apply,
    ));
    with_middleware(routes, state, server)
}

/// Returns the facade's routes over `mounted`, with the shape its
/// `CapabilityStatement` declares, each request's caller named to the
/// request record and its calls counted under the lane `facade`.
fn facade_routes(state: &AppState, mounted: &Arc<facade::Facade>) -> Router {
    let shape = facade::capability::Shape {
        operations: if state.operations().is_some() {
            facade::capability::Operations::Served
        } else {
            facade::capability::Operations::Absent
        },
        hl7v2: if state.hl7v2_runs() {
            facade::capability::Hl7v2::Configured
        } else {
            facade::capability::Hl7v2::Absent
        },
        security: state.auth().map(|smart| smart.security()),
        links: state
            .links()
            .map(|links| format!("{}{}", links.settings().base_url, shl::BASE)),
    };
    let operator =
        facade::guard::OperatorScope(state.auth().map(|smart| smart.operator_scope().to_owned()));
    let routes = facade::routes(Arc::clone(mounted), shape, operator);
    let routes = match state.registers() {
        Some(registers) => routes.layer(axum::middleware::from_fn_with_state(
            settings::general::Switches::new(Arc::clone(registers)),
            facade::switch::gate,
        )),
        None => routes,
    };
    routes
        .layer(axum::middleware::from_fn(facade::requests::credit))
        .layer(axum::middleware::from_fn_with_state(
            "facade",
            connections::calls::scoped,
        ))
}

/// Wraps `product` in the stack every FerroBRIDGE surface carries.
///
/// The stack is `ferrohealth-server`'s request id, panic catch, timeout, body
/// limit, compression and health routes, and `ferrohealth-telemetry`'s
/// request log feeding the usage report's window.
///
/// A panic and a refusal the stack writes on a `/fhir` route answer an
/// `OperationOutcome` ([`panic::body`], [`facade::edge::body`]). Each product
/// route reads the server's request id from the `X-Request-Id` header, which
/// the CDR calls carry onward.
pub fn with_middleware(product: Router, state: Arc<AppState>, server: &ServerSection) -> Router {
    let product = product.layer(axum::middleware::from_fn(correlate));
    let policy = StackPolicy {
        panic_body: panic::body(),
        refusal_body: facade::edge::body(server.body_limit_bytes(), server.request_timeout.get()),
        request_log: RequestLog::new(state.logged_query_parameters()).with_recorder(Arc::<
            ferrohealth_usage_report::window::Window,
        >::clone(
            state.usage_window(),
        )),
        meter: None,
    };
    stack::app(product, health(state), server, policy)
}

/// Returns the health routes' view of `state`: its indicators, its lifecycle
/// and the build facts with the pins and the lanes for `/health/info`.
#[expect(
    clippy::disallowed_types,
    reason = "the info document's facts are the product's own JSON members"
)]
fn health(state: Arc<AppState>) -> Health {
    Health::new(state.health().clone(), state.lifecycle().clone()).with_info(
        build_info::BUILD,
        move || match serde_json::to_value(state.info()) {
            Ok(serde_json::Value::Object(map)) => map,
            _ => serde_json::Map::new(),
        },
    )
}

/// Puts the server's request id in the request's `X-Request-Id` for the
/// product routes, so a handler and the CDR calls it makes name the request
/// as the request log does.
async fn correlate(mut request: Request, next: Next) -> Response {
    let id = request
        .extensions()
        .get::<RequestId>()
        .and_then(|id| HeaderValue::from_str(id.id()).ok());
    if let Some(id) = id {
        request
            .headers_mut()
            .insert(ferrohealth_server::request_id::HEADER, id);
    }
    next.run(request).await
}

/// `GET /`: the product and the version, as JSON.
#[expect(
    clippy::disallowed_types,
    reason = "the root document is a small JSON index of the routes"
)]
pub(crate) async fn root() -> Response {
    axum::Json(serde_json::json!({
        "product": build_info::PRODUCT,
        "version": build_info::VERSION,
    }))
    .into_response()
}

/// Serves `app` on an already-bound listener as `server` configures it, over
/// TLS when `[server.tls]` is set, until `shutdown` completes, then finishes
/// the requests in flight within the drain bound of `server`.
///
/// `lifecycle` moves to serving when this starts and to draining on the
/// signal, so readiness answers `503` while the drain runs.
///
/// # Errors
/// Returns the error of `ferrohealth_server::serve::run`: TLS files that do
/// not read, or an I/O error of the listener.
pub async fn serve_until<F>(
    listener: TcpListener,
    app: Router,
    server: &ServerSection,
    lifecycle: ferrohealth_health::lifecycle::Lifecycle,
    shutdown: F,
) -> Result<Drained, ServeError>
where
    F: Future<Output = ()> + Send + 'static,
{
    let drained =
        ferrohealth_server::serve::run(listener, app, server, lifecycle, shutdown).await?;
    if drained == Drained::Cut {
        tracing::warn!(
            drain_ms = server.shutdown_timeout.as_millis(),
            "the drain did not finish in time; the remaining connections are dropped"
        );
    }
    Ok(drained)
}
