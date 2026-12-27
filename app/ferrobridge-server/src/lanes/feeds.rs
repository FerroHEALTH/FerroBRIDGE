// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The change-feed lane's start: the consumers `[change_feed]` names, each
//! with its follower, its lease and its readiness indicator, and the tasks
//! that follow the feed. No specification governs the start order: our own
//! design.

use std::sync::Arc;

use crate::config::{self, Settings};
use crate::state::AppState;
use crate::{cdr, change_feed, events, startup};

/// Returns `state` with the change-feed consumers `settings` names started,
/// each reported to readiness and the operator API, and the consumers; none
/// when no change feed is configured.
pub(super) async fn follow_change_feed(
    settings: &Settings,
    mut state: AppState,
) -> anyhow::Result<(AppState, Vec<StartedFeed>)> {
    use anyhow::Context;

    let Some(feed_settings) = settings.change_feed.as_ref() else {
        return Ok((state, Vec::new()));
    };
    let (started, report) = start_change_feed(settings, feed_settings, &state)
        .await
        .context("starting the change-feed consumers")?;
    let about = crate::connections::About::change_feed(
        &feed_settings.source,
        state.cdr().map(cdr::CdrClient::base_url),
    );
    for consumer in &started {
        state = state.with_following(consumer.lane.following.clone(), about.clone());
    }
    Ok((state.with_change_feed(report), started))
}

/// One change-feed consumer, ready to follow its source.
pub(crate) struct StartedFeed {
    /// The source.
    feed: Arc<dyn change_feed::ChangeFeed>,
    /// The reader the consumer follows the source under.
    reader: change_feed::ReaderName,
    /// The consumer.
    consumer: Arc<dyn change_feed::follow::Consumer>,
    /// The lease of the reader's lane.
    lease: crate::store::lease::Lease,
    /// How the follower paces, parks and reports.
    lane: change_feed::follow::Lane,
}

impl StartedFeed {
    /// Follows the source on its own task until `stop` reads `true`.
    pub(crate) fn spawn(
        self,
        stop: &tokio::sync::watch::Sender<bool>,
    ) -> tokio::task::JoinHandle<()> {
        let stopped = stop.subscribe();
        let name = ferrohealth_health::registry::HealthIndicator::name(&self.lane.following);
        tokio::spawn(crate::connections::calls::LANE.scope(name, async move {
            change_feed::follow::follow(
                self.feed.as_ref(),
                &self.reader,
                self.consumer.as_ref(),
                Arc::new(self.lease),
                self.lane,
                stopped,
            )
            .await;
        }))
    }
}

/// Spawns every change-feed follower, the inbound recovery and the link
/// sweeper of `state`, the inbound `workers`, and what takes up the HL7 v2 messages
/// that wait for their patient and what deletes them once their time is over, each
/// on its own task until `stop` reads `true`.
pub(crate) fn spawn_followers(
    (feeds, workers): (Vec<StartedFeed>, Option<Arc<crate::inbound::worker::Pool>>),
    state: &AppState,
    settings: &Settings,
    stop: &tokio::sync::watch::Sender<bool>,
) -> Vec<tokio::task::JoinHandle<()>> {
    let mut followers: Vec<_> = feeds.into_iter().map(|feed| feed.spawn(stop)).collect();
    if let Some(workers) = workers {
        followers.extend(workers.spawn(&stop.subscribe()));
    }
    if let Some(face) = state.hl7v2_face() {
        followers.push(face.spawn_waiting(&stop.subscribe()));
    }
    // The kept messages go in time whether the face runs or not (GDPR Art 5(1)(e)).
    if let Some(store) = state.store() {
        let sweep = crate::hl7v2::waiting::store::spawn_sweep(store.clone(), &stop.subscribe());
        followers.push(sweep);
    }
    if let (Some(recoverer), Some(inbound)) = (
        state.intake().and_then(|intake| intake.recoverer()),
        settings.inbound,
    ) {
        followers.push(recoverer.spawn(inbound.recovery_tick, &stop.subscribe()));
    }
    if let (Some(store), Some(inbound)) = (state.store(), settings.inbound) {
        followers.push(crate::inbound::store::spawn_body_expiry(
            crate::inbound::store::InboxStore::new(store.pool().clone()),
            inbound.recovery_tick,
            inbound.parked_body_retention,
            &stop.subscribe(),
        ));
    }
    if let Some(shipped) = state.shipped() {
        followers.push(Arc::clone(shipped).spawn(&stop.subscribe()));
    }
    if let Some(links) = state.links() {
        followers.push(links.spawn_sweeper(&stop.subscribe()));
    }
    if let Some(running) = state.pseudonyms() {
        followers.push(running.holder.clone().spawn(&stop.subscribe()));
    }
    if let (Some(misfiled), Some(store)) = (state.misfiled(), state.store()) {
        match Arc::clone(misfiled).spawn(store, &stop.subscribe()) {
            Ok(checking) => followers.push(checking),
            Err(error) => tracing::warn!(
                reason = %crate::indicators::reason(&error),
                "the check of the records a merge may have reached could not start"
            ),
        }
    }
    if let (Some(registers), Some(filter)) = (state.registers(), settings.log_filter.clone()) {
        followers.push(crate::settings::logging::spawn_applier(
            Arc::clone(registers),
            filter,
            settings.telemetry.filter.as_str().to_owned(),
            &stop.subscribe(),
        ));
    }
    if let (Some(notifier), Some(store)) = (state.notifier(), state.store()) {
        match notifier.spawn(store, &stop.subscribe()) {
            Ok(notifying) => followers.push(notifying),
            Err(error) => tracing::warn!(
                reason = %crate::indicators::reason(&error),
                "the notifier lane could not start"
            ),
        }
    }
    followers
}

/// One change-feed consumer section that is on, before it starts.
#[derive(Debug, Clone, Copy)]
enum FeedConsumer<'a> {
    /// The events lane.
    Events(&'a events::Settings),
    /// The incremental OMOP load.
    OmopIncremental(&'a config::OmopIncrementalSettings),
    /// The outbound FHIR lane.
    FhirOutbound(&'a crate::outbound::Settings),
}

impl<'a> FeedConsumer<'a> {
    /// Returns every consumer section `settings` turns on, in the order they
    /// start.
    fn all(settings: &'a Settings) -> Vec<Self> {
        [
            settings.events.as_ref().map(Self::Events),
            settings
                .omop_incremental
                .as_ref()
                .map(Self::OmopIncremental),
            settings.fhir_outbound.as_ref().map(Self::FhirOutbound),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// Returns the consumer's name, the reader it follows and its section.
    fn named(self) -> (&'static str, &'a change_feed::ReaderName, &'static str) {
        match self {
            Self::Events(lane) => (events::NAME, &lane.reader, "events"),
            Self::OmopIncremental(load) => (
                crate::etl::incremental::NAME,
                &load.reader,
                "omop_incremental",
            ),
            Self::FhirOutbound(lane) => (crate::outbound::NAME, &lane.reader, "fhir_outbound"),
        }
    }

    /// Starts the consumer, reporting where it stands on `following`.
    async fn start(
        self,
        settings: &Settings,
        state: &AppState,
        client: &cdr::CdrClient,
        following: change_feed::health::Following,
    ) -> anyhow::Result<Arc<dyn change_feed::follow::Consumer>> {
        use anyhow::Context;

        Ok(match self {
            Self::Events(lane) => {
                tracing::info!(
                    lane = events::NAME,
                    reader = %lane.reader,
                    exchange = %lane.exchange,
                    queues = lane.queues.len(),
                    "the events lane publishes the change feed to the AMQP broker"
                );
                Arc::new(
                    events::Publisher::new(Arc::new(events::amqp::AmqpBroker::new(lane.clone())))
                        .with_usage(Arc::clone(state.usage_window()))
                        .with_traffic(Arc::clone(state.traffic()))
                        .with_following(following),
                )
            }
            Self::OmopIncremental(load) => {
                let consumer = crate::etl::incremental::Incremental::start(
                    settings,
                    state.store(),
                    client.clone(),
                )
                .await
                .context("starting the incremental OMOP load")?
                .with_following(following)
                .with_traffic(Arc::clone(state.traffic()));
                tracing::info!(
                    lane = crate::etl::incremental::NAME,
                    reader = %load.reader,
                    "the incremental OMOP load commits each changed composition to the CDM database"
                );
                Arc::new(consumer)
            }
            Self::FhirOutbound(lane) => Arc::new(start_outbound(lane, state, client, following)?),
        })
    }
}

/// Opens the change-feed source over the state store once, and starts every
/// consumer section that is on over it, each under its own reader and lane
/// lease.
async fn start_change_feed(
    settings: &Settings,
    feed_settings: &change_feed::Settings,
    state: &AppState,
) -> anyhow::Result<(Vec<StartedFeed>, change_feed::report::Report)> {
    use anyhow::Context;

    let client = state
        .cdr()
        .cloned()
        .context("the change feed reads the CDR, and [cdr] is not set")?;
    let store = state.store().cloned().context(
        "the change feed keeps its cursors and dead letters in the state store, and [state] is not set",
    )?;
    let feed = change_feed::open(feed_settings, client.clone(), &store);
    let dead_letters = change_feed::dead_letter::DeadLetters::new(store.pool().clone());
    let parking = change_feed::follow::Parking {
        store: dead_letters.clone(),
        max_attempts: feed_settings.max_attempts,
        traffic: Arc::clone(state.traffic()),
    };
    // NOTE: no specification governs this: our own design; only the reference CDR's feed says
    // that events were removed, the AQL source reads the record itself.
    let gaps = matches!(feed_settings.source, change_feed::Source::FerroEhr { .. }).then(|| {
        change_feed::missed::Gaps::new(store.pool().clone(), client.clone(), parking.clone())
    });
    let mut report = change_feed::report::Report::new(feed_settings.source.clone(), dead_letters);
    let map: Option<Arc<dyn crate::identity::store::Store>> = if store.numbers().is_some() {
        let map = crate::identity::state::StateStore::open(&store)
            .await
            .context("opening the identity map an erasure reaches")?;
        Some(Arc::new(map))
    } else {
        None
    };
    let mut started = Vec::new();
    for consumer in FeedConsumer::all(settings) {
        let (name, reader, section) = consumer.named();
        let following = follower(&feed, feed_settings, reader, name, section).await?;
        let (lease, lane) = follower_lane(
            &store,
            feed_settings,
            &parking,
            gaps.as_ref(),
            reader,
            following.clone(),
            state
                .registers()
                .map(|registers| crate::settings::general::Switches::new(Arc::clone(registers))),
        )?;
        let started_consumer = consumer
            .start(settings, state, &client, following.clone())
            .await?;
        let started_consumer: Arc<dyn change_feed::follow::Consumer> = match &map {
            Some(map) => Arc::new(crate::identity::forget::Forgetting::new(
                started_consumer,
                Arc::clone(map),
            )),
            None => started_consumer,
        };
        report = report.with_follower(change_feed::report::Follower {
            name,
            reader: reader.clone(),
            following,
        });
        if let FeedConsumer::Events(lane) = consumer {
            report = report.with_topology(lane.topology());
        }
        started.push(StartedFeed {
            feed: Arc::clone(&feed),
            reader: reader.clone(),
            consumer: started_consumer,
            lease,
            lane,
        });
    }
    Ok((started, report))
}

/// Returns the lease of `reader`'s lane on `store` and how its follower
/// paces, parks and reports.
fn follower_lane(
    store: &crate::store::Store,
    feed_settings: &change_feed::Settings,
    parking: &change_feed::follow::Parking,
    gaps: Option<&change_feed::missed::Gaps>,
    reader: &change_feed::ReaderName,
    following: change_feed::health::Following,
    switches: Option<crate::settings::general::Switches>,
) -> anyhow::Result<(crate::store::lease::Lease, change_feed::follow::Lane)> {
    let name = crate::store::lease::Lane::new(format!("change-feed:{reader}"))?;
    Ok((
        store.lease(name, feed_settings.lease),
        change_feed::follow::Lane {
            polling: feed_settings.polling,
            parking: Some(parking.clone()),
            following,
            switches,
            gaps: gaps.cloned(),
        },
    ))
}

/// Starts the outbound FHIR lane, mapping through the facade of `state`, and
/// warns that it delivers identifiable clinical data.
fn start_outbound(
    lane: &crate::outbound::Settings,
    state: &AppState,
    client: &cdr::CdrClient,
    following: change_feed::health::Following,
) -> anyhow::Result<crate::outbound::Outbound> {
    use anyhow::Context;

    let facade = state
        .facade()
        .cloned()
        .context("the outbound FHIR lane maps through the facade, and the facade is off")?;
    let store = state.store().context(
        "the outbound FHIR lane keeps its delivery record in the state store, and [state] is not set",
    )?;
    let consumer = crate::outbound::Outbound::start(lane, facade, client.clone(), store)
        .with_following(following);
    tracing::warn!(
        lane = crate::outbound::NAME,
        reader = %lane.reader,
        endpoint = startup::host_of(lane.sink.base()).unwrap_or_default(),
        "the outbound FHIR lane delivers identifiable clinical data to this endpoint"
    );
    Ok(consumer)
}

/// Checks the reader `reader` of the consumer `name`, configured under
/// `[section]`, and returns its status with the positions kept for it.
///
/// Over the reference CDR's feed a first read checks the reader: a `404`
/// means the CDR serves no feed for it, and the start is refused. Any other
/// failure leaves the consumer to report degraded, since the events wait at
/// the source (no specification governs this: our own design).
async fn follower(
    feed: &Arc<dyn change_feed::ChangeFeed>,
    feed_settings: &change_feed::Settings,
    reader: &change_feed::ReaderName,
    name: &'static str,
    section: &str,
) -> anyhow::Result<change_feed::health::Following> {
    use anyhow::Context;

    if matches!(feed_settings.source, change_feed::Source::FerroEhr { .. }) {
        let probe = change_feed::PageSize::new(1).context("a page of one event")?;
        match feed.page(reader, probe).await {
            Err(error @ change_feed::FeedError::UnknownReader { .. }) => {
                return Err(error).with_context(|| {
                    format!(
                        "the CDR serves no outbox feed for [{section}] reader; name the reader in the CDR's configuration"
                    )
                });
            }
            Err(error) => tracing::warn!(
                lane = name,
                reason = %crate::indicators::reason(&error),
                "the change feed did not answer at boot; the consumer reports degraded until it does"
            ),
            Ok(_page) => {}
        }
    }
    let following = change_feed::health::Following::new(name);
    match feed.positions(reader).await {
        Ok(positions) => following.acknowledged(&positions),
        Err(error) => tracing::warn!(
            lane = name,
            reason = %crate::indicators::reason(&error),
            "the kept watermark could not be read; the position shows after the first pass"
        ),
    }
    Ok(following)
}
