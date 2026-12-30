// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The subject link the facade and the inbound engine ask through: audited
//! under `[audit]`, and answered through the identity source's pseudonym
//! cache with the holder of the deployment's PMIR subscription under
//! `[identity_source.cache]`. No specification governs the start order: our
//! own design.

use std::sync::Arc;

use crate::config::FacadeSettings;
use crate::failures::uncompared;
use crate::identity_source::holder::WhoHas;
use crate::state::AppState;

/// Makes `lane`'s subject link record every exchange with the identity
/// source in `log`.
pub(super) fn audited(lane: &mut FacadeSettings, log: &crate::audit::AccessLog) {
    let identity = lane.settings.subject.identity().clone();
    lane.settings.subject = crate::identity::subject::SubjectLink::new(Arc::new(
        identity.audited(Arc::clone(log.recorder())),
    ));
}

/// Returns `state` running the pseudonym cache `[identity_source.cache]`
/// configures, with `lane`'s subject link asking through it; `state`
/// unchanged without the table.
///
/// # Errors
/// Returns an error when the table is present and the state store is not,
/// or the store has no sealing keys.
pub(super) fn cached(lane: &mut FacadeSettings, state: AppState) -> anyhow::Result<AppState> {
    use anyhow::Context;

    let identity = lane.settings.subject.identity();
    let Some(settings) = identity.cache_settings() else {
        return Ok(state);
    };
    let store = state.store().context(
        "[identity_source.cache] needs a [state] section: its subscription is held there",
    )?;
    let running = crate::identity_source::Running::start(settings, store)
        .context("starting the identity source's pseudonym cache")?;
    lane.settings.subject = crate::identity::subject::SubjectLink::new(Arc::new(
        identity.clone().with_cache(running.cache.clone()),
    ));
    tracing::info!(
        lane = "identity_source",
        "the identity source's pseudonyms are cached while its PMIR feed is active"
    );
    Ok(state.with_pseudonyms(Arc::new(running)))
}

/// Says at the start when the identity source of `facade` does not say who has a number, since
/// nothing that names its patient is stored then, or everything is without a look at whose it is.
///
/// One that does not answer now is asked again by each message.
pub(super) async fn ask_who_has_a_number(facade: &crate::facade::Facade) {
    let identity = facade.settings().subject.identity();
    let offers = identity.offers_patient_search();
    if let Some(queue) = facade.failures()
        && let Err(error) = uncompared::keep(queue, offers).await
    {
        tracing::warn!(reason = %crate::indicators::reason(&error), "whether patients are compared with the patient index could not be kept in the failures queue");
    }
    if !offers {
        tracing::warn!(
            lane = "identity_source",
            "[identity_source] offers_patient_search is false: no message is compared with the patient index, so what is sent for one person under the number of another is stored in the record of the other"
        );
    }
    for domain in identity.source_domains().accepted() {
        let nobody = secrecy::SecretString::from("ferrobridge-check");
        let Ok(named) = ihe_iti::pixm::identifier::SourceIdentifier::new(domain, nobody) else {
            continue;
        };
        match identity.says_who_has(&named).await {
            Ok(WhoHas::Answered) if offers => {}
            Ok(WhoHas::Answered) => tracing::warn!(
                lane = "identity_source",
                domain = domain.as_str(),
                "the identity source says who has a number (ITI-78): remove offers_patient_search from [identity_source]"
            ),
            Ok(WhoHas::NotOffered) if !offers => {}
            Ok(WhoHas::NotOffered) => tracing::error!(
                lane = "identity_source",
                domain = domain.as_str(),
                "the identity source does not offer the question who has a number (ITI-78), so nothing that names its patient is stored: check the address, or say so with [identity_source] offers_patient_search = false"
            ),
            Ok(WhoHas::Refused(error)) => tracing::error!(
                lane = "identity_source",
                domain = domain.as_str(),
                error = %ferrohealth_server::run::chain(&error),
                "the identity source refuses to say who has a number (ITI-78), so nothing that names its patient is stored: give the client of [identity_source] the right to search patients"
            ),
            Err(error) => tracing::warn!(
                lane = "identity_source",
                domain = domain.as_str(),
                error = %ferrohealth_server::run::chain(&error),
                "the identity source did not say whether it tells who has a number"
            ),
        }
    }
}

/// Says at the start when `facade` cannot search by pseudonym: with no
/// `Patient` party context the id of a `Patient` is a pseudonym, and the
/// identity source has to say which others the person has.
///
/// An identity source that does not answer now is asked again by each search.
pub(super) async fn ask_about_pseudonyms(facade: &crate::facade::Facade) {
    if facade
        .programs()
        .party(crate::identity::subject::PATIENT)
        .is_some()
    {
        return;
    }
    let identity = facade.settings().subject.identity();
    match identity.answers_about_pseudonyms().await {
        Ok(true) => {}
        Ok(false) => tracing::warn!(
            lane = "identity_source",
            "the identity source refuses an ITI-83 question about a pseudonym in its own domain: every search that names a patient by pseudonym (patient=[pseudonym]) will fail, since a second record of a merged patient could not be ruled out. Let the bridge's client ask it, or load a Patient party context"
        ),
        Err(error) => tracing::warn!(
            lane = "identity_source",
            error = %ferrohealth_server::run::chain(&error),
            "the identity source did not say whether it answers questions about a pseudonym"
        ),
    }
}
