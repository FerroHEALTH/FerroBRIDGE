// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Building the state from the resolved settings: one client per configured
//! upstream, each with its readiness indicator, and the operations lane.

use std::sync::Arc;

use ferrohealth_health::lifecycle::Lifecycle;
use ferrohealth_health::registry::Registry;
use fhirconnect::engine::demographics::Demographics;
use fhirconnect::engine::demographics::IssuerDemographics;
use fhirconnect::engine::demographics::NoDemographics;

use secrecy::ExposeSecret;

use super::{AppState, BuildError};
use crate::config::Settings;
use crate::connections::calls::Calls;
use crate::connections::{About, Checks};
use crate::indicators;
use crate::mappings::shipped::holds::Holds;
use crate::mappings::shipped::provision::Keeper;
use crate::operations::lane::{OperationsLane, OperationsOff};
use crate::operator::journal::Journal;
use crate::settings::Registers;
use crate::terminology::Translator;

/// Returns the client of the `[cdr]` CDR, when one is configured, with its
/// readiness indicator added to `indicators` and watched by `checks`.
///
/// # Errors
/// Returns [`crate::config::error::Error::Client`] when the client refuses
/// the configuration.
fn cdr_client(
    settings: &Settings,
    indicators: &mut Vec<Arc<dyn ferrohealth_health::registry::HealthIndicator>>,
    checks: &Arc<Checks>,
) -> Result<Option<crate::cdr::CdrClient>, crate::config::error::Error> {
    let Some(config) = settings.cdr.as_ref() else {
        return Ok(None);
    };
    name_unchecked_roots(config);
    let client = crate::cdr::CdrClient::new(config).map_err(|source| {
        crate::config::error::Error::Client {
            upstream: "cdr",
            source: Box::new(source),
        }
    })?;
    indicators.push(checks.watch(
        About::cdr(&client),
        Arc::new(indicators::Cdr::new(client.clone())),
    ));
    Ok(Some(client))
}

/// Returns the client of the `[terminology]` server, with its readiness
/// indicator added to `indicators` and watched by `checks`, its calls counted
/// in `calls`, and the answers every lane shares when
/// `[terminology.cache]` keeps them, counted in `usage`.
fn terminology_lane(
    settings: &Settings,
    usage: &Arc<ferrohealth_usage_report::window::Window>,
    indicators: &mut Vec<Arc<dyn ferrohealth_health::registry::HealthIndicator>>,
    (checks, calls): (&Arc<Checks>, &Arc<Calls>),
) -> (
    Option<ferrobridge_term::client::Client>,
    Option<Arc<crate::terminology::cache::Cache>>,
) {
    let Some(client) = settings.terminology.clone() else {
        return (None, None);
    };
    let client = client.with_observer(Arc::new(crate::connections::calls::Terminology(
        Arc::clone(calls),
    )));
    indicators.push(checks.watch(
        About::terminology(&client),
        Arc::new(indicators::Terminology::new(client.clone())),
    ));
    let cache =
        crate::terminology::cache::Cache::new(settings.terminology_cache, Some(Arc::clone(usage)))
            .map(Arc::new);
    (Some(client), cache)
}

impl AppState {
    /// Returns this state with the table maps the terminology server lacks
    /// reported by readiness, degraded and never down.
    #[must_use]
    pub fn with_table_maps(mut self, tables: crate::hl7v2::tables::Tables) -> Self {
        self.health = self.health.and(Arc::new(tables));
        self
    }

    /// Returns the state `settings` describes, with one indicator per
    /// configured upstream.
    ///
    /// The operations lane compiles its mapping set here, against the
    /// templates [`crate::mappings::load_configured`] takes from the template
    /// directory or the CDR, so a template the CDR does not serve refuses the
    /// start. The templates of the shipped sets are put into the CDR first.
    ///
    /// # Errors
    /// Returns [`BuildError::Config`] over [`crate::config::error::Error::Client`]
    /// when an upstream client refuses the configuration it was handed, and
    /// [`BuildError::Mappings`] when the mapping set does not load.
    pub async fn build(settings: &Settings) -> Result<Self, BuildError> {
        let mut indicators: Vec<Arc<dyn ferrohealth_health::registry::HealthIndicator>> =
            Vec::new();
        let checks = Arc::new(Checks::default());
        let calls = Arc::new(Calls::new(jiff::tz::TimeZone::system()));
        let cdr = cdr_client(settings, &mut indicators, &checks)?
            .map(|client| client.with_calls(Arc::clone(&calls)));
        let usage = Arc::new(crate::usage_report::window());
        let (terminology, terminology_cache) =
            terminology_lane(settings, &usage, &mut indicators, (&checks, &calls));
        if let Some(cdm) = settings.cdm.as_ref() {
            let probe = indicators::Cdm::new(&cdm.connection).map_err(|source| {
                crate::config::error::Error::CdmConnection {
                    key: String::from("cdm.url"),
                    source,
                }
            })?;
            indicators.push(checks.watch(About::cdm(cdm.url.expose_secret()), Arc::new(probe)));
        }
        let store = state_store(settings, &mut indicators, &checks).await?;
        let (registers, notifier) = settings_lanes(settings, store.as_ref(), &checks)?;
        let shipped = shipped_templates(settings, cdr.as_ref(), &mut indicators).await?;
        let programs = crate::mappings::load_configured(settings, cdr.as_ref())
            .await
            .map_err(|source| BuildError::Mappings {
                source: Box::new(source),
            })?;
        // NOTE: engine/demographics.adoc falls back to "the IDs maintained by the FHIRconnect
        // engine's FHIR-server"; with no facade there is none, so a party reference refuses.
        let demographics: Arc<dyn Demographics> = match settings.facade.as_ref() {
            Some(facade) => Arc::new(IssuerDemographics::new(&facade.settings.base_url).map_err(
                |source| crate::config::error::Error::DemographicsIssuer {
                    key: String::from("facade.base_url"),
                    source: Box::new(source),
                },
            )?),
            None => Arc::new(NoDemographics),
        };
        let operations = programs.map(|programs| {
            Arc::new(
                OperationsLane::new(programs, settings.operations.device_reference.as_str())
                    .with_composition_defaults(
                        settings.operations.composer.as_str(),
                        settings.operations.composition_language.clone(),
                        settings.operations.composition_territory.clone(),
                    )
                    .with_translator(
                        Translator::new(terminology.clone())
                            .with_display_fallback(settings.display_fallback)
                            .with_cache(terminology_cache.clone()),
                    )
                    .with_demographics(Arc::clone(&demographics)),
            )
        });
        Ok(Self {
            health: Registry::new(indicators),
            checks,
            calls,
            facade_requests: Arc::default(),
            hl7v2_messages: Arc::default(),
            lifecycle: Lifecycle::default(),
            logged_query_parameters: settings.telemetry.logged_query_parameters.clone(),
            facade: None,
            operations,
            operations_off: if settings.operations.enabled {
                OperationsOff::NoMappingSet
            } else {
                OperationsOff::Disabled
            },
            lanes: Vec::new(),
            hl7v2: None,
            etl: crate::operator::etl::Etl::default(),
            concept_maps: None,
            hl7v2_face: None,
            auth: None,
            usage,
            traffic: Arc::new(crate::traffic::Traffic::new(jiff::tz::TimeZone::system())),
            operator: None,
            cdr,
            terminology,
            terminology_cache,
            change_feed: None,
            access_log: None,
            links: None,
            pseudonyms: None,
            misfiled: None,
            registers,
            notifier,
            journal: store.as_ref().map(|store| Arc::new(Journal::new(store))),
            test_cases: store
                .as_ref()
                .map(|store| Arc::new(crate::mappings::test_cases::TestCases::new(store))),
            packages: None,
            dry_run: None,
            store,
            sources: None,
            intake: None,
            shipped,
        })
    }
}

/// Settles the templates of the shipped sets in `cdr`, watched by one
/// indicator in `indicators`, when `settings` names sets the facade runs.
///
/// # Errors
/// Returns [`BuildError::Mappings`] when a shipped template does not build or
/// the CDR reached no documented answer.
async fn shipped_templates(
    settings: &Settings,
    cdr: Option<&crate::cdr::CdrClient>,
    indicators: &mut Vec<Arc<dyn ferrohealth_health::registry::HealthIndicator>>,
) -> Result<Option<Arc<Keeper>>, BuildError> {
    let refused = |source| BuildError::Mappings {
        source: Box::new(source),
    };
    let Some(keeper) = Keeper::configured(settings, cdr).map_err(refused)? else {
        return Ok(None);
    };
    keeper.settle().await.map_err(refused)?;
    let holds: Arc<Holds> = Arc::clone(keeper.holds());
    indicators.push(holds);
    Ok(Some(Arc::new(keeper)))
}

/// Opens the state store `[state]` names, when it names one, watched by
/// one indicator in `indicators`.
///
/// # Errors
/// Returns [`BuildError::Store`] when the store cannot be opened or
/// migrated.
async fn state_store(
    settings: &Settings,
    indicators: &mut Vec<Arc<dyn ferrohealth_health::registry::HealthIndicator>>,
    checks: &Arc<Checks>,
) -> Result<Option<crate::store::Store>, BuildError> {
    let Some(state) = settings.state.as_ref() else {
        return Ok(None);
    };
    let store = crate::store::Store::open(state)
        .await
        .map_err(|source| BuildError::Store { source })?;
    indicators.push(checks.watch(
        About::state_store(),
        Arc::new(indicators::State::new(store.clone())),
    ));
    Ok(Some(store))
}

/// Returns the runtime settings registers and the notifier over `store`,
/// when `[state]` is configured.
///
/// # Errors
/// Returns [`BuildError::Notifier`] when the notifier's client cannot be
/// built.
fn settings_lanes(
    settings: &Settings,
    store: Option<&crate::store::Store>,
    checks: &Arc<Checks>,
) -> Result<SettingsLanes, BuildError> {
    let Some(store) = store else {
        return Ok((None, None));
    };
    let registers =
        Arc::new(Registers::new(store).with_file(crate::settings::FileOwned::of(settings)));
    let notifier = crate::notify::Notifier::new(
        &settings.notifications,
        store,
        Arc::clone(&registers),
        Arc::clone(checks),
    )?
    .with_kept(
        settings
            .inbound
            .as_ref()
            .map(|inbound| inbound.parked_body_retention),
    );
    Ok((Some(registers), Some(Arc::new(notifier))))
}

/// The runtime settings registers and the notifier, each when `[state]` is
/// configured.
type SettingsLanes = (Option<Arc<Registers>>, Option<Arc<crate::notify::Notifier>>);

/// Names at the start the roots the CDR's TLS trusts with no revocation
/// check (`trust_roots_without_revocation_file`), as the family's split
/// outbound verification asks of a product.
fn name_unchecked_roots(config: &crate::cdr::config::CdrConfig) {
    if let Some(roots) = config
        .tls
        .as_ref()
        .and_then(ferrohealth_smart::client::PresentedTls::unchecked_roots)
    {
        tracing::warn!(
            lane = "cdr",
            roots,
            "the CDR's TLS trusts these roots with no revocation check"
        );
    }
}
