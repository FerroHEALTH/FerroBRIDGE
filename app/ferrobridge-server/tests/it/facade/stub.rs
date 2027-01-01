// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The stub CDR the facade cases run over: the mounted routes and the
//! `wiremock` responders that echo, take and read back a commit.

use std::sync::Arc;
use std::time::Duration;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::CONTAINER;
use super::CONTRIBUTION;
use super::EHR_ID;
use super::Harness;
use super::VERSION_TWO;
use super::ehr_body;

/// Mounts the EHR lookup that answers with [`EHR_ID`].
pub(super) async fn mount_ehr(cdr: &MockServer) {
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/ehr"))
        .respond_with(ResponseTemplate::new(200).set_body_string(ehr_body()))
        .mount(cdr)
        .await;
}

/// Mounts the composition create that answers `201` with `body`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) async fn mount_create(cdr: &MockServer, version: &str, body: &serde_json::Value) {
    Mock::given(matchers::method("POST"))
        .and(matchers::path(format!("/ehr/{EHR_ID}/composition")))
        .respond_with(
            ResponseTemplate::new(201)
                .insert_header("ETag", format!("W/\"{version}\""))
                .insert_header("Content-Type", "application/json")
                .set_body_string(body.to_string()),
        )
        .mount(cdr)
        .await;
}

/// The commit time every revision a stub history lists records.
pub(super) const COMMITTED: &str = "2026-09-25T09:00:00Z";

/// [`COMMITTED`] as the HTTP-date a `Last-Modified` carries.
pub(super) const LAST_MODIFIED: &str = "Fri, 25 Sep 2026 09:00:00 GMT";

/// Returns the read of a `VERSION` on `route` that answers `version` in the
/// lifecycle state `state`, committed at `committed`, unmounted.
///
/// `route` is `version` for the latest one, and `version/<uid>` for one by its
/// uid (`ehr-codegen.openapi.yaml`).
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) fn version_mock(
    route: &str,
    (version, state, committed): (&str, &str, &str),
    body: Option<&serde_json::Value>,
) -> Mock {
    let container = version.split("::").next().unwrap_or_default();
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!(
            "/ehr/{EHR_ID}/versioned_composition/{container}/{route}"
        )))
        .respond_with(ferrobridge_testkit::stubs::its_rest::retrieved(
            &ferrobridge_testkit::stubs::its_rest::version_body(version, state, committed, body),
        ))
}

/// The lifecycle state of a finished version (openEHR terminology, group
/// `version lifecycle state`).
pub(super) const COMPLETE: &str = "532";

/// The lifecycle state of a draft.
pub(super) const INCOMPLETE: &str = "553";

/// Mounts the deletion `version` as the latest version of its composition and
/// by its uid: a `VERSION` with no data, and the `204` of `composition_get`.
pub(super) async fn mount_deleted(cdr: &MockServer, version: &str) {
    let container = version.split("::").next().unwrap_or_default();
    for (route, named) in [
        (String::from("version"), container),
        (format!("version/{version}"), version),
    ] {
        version_mock(&route, (version, "523", COMMITTED), None)
            .mount(cdr)
            .await;
        Mock::given(matchers::method("GET"))
            .and(matchers::path(format!("/ehr/{EHR_ID}/composition/{named}")))
            .respond_with(ResponseTemplate::new(204))
            .mount(cdr)
            .await;
    }
}

/// Whether a request is a query of the drafts among what a lane reads, and of
/// nothing else.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn asks_for_drafts(request: &wiremock::Request) -> bool {
    serde_json::from_slice::<serde_json::Value>(&request.body)
        .ok()
        .and_then(|body| {
            body["q"].as_str().map(|text| {
                text.contains(" AS draft_uid") || text.contains("MATCHES {'553', '801', '800'}")
            })
        })
        .unwrap_or(false)
}

/// Mounts the query of the drafts answering `drafts`, version uids of
/// `incomplete` versions, ahead of every other query.
pub(crate) async fn mount_drafts(cdr: &MockServer, drafts: &[&str], priority: u8) {
    let drafts: Vec<(&str, &str)> = drafts.iter().map(|draft| (*draft, INCOMPLETE)).collect();
    mount_latest(cdr, &drafts, priority).await;
}

/// Mounts the query of the versions that are not given out as they stand answering `latest`, each
/// with its lifecycle state, ahead of every other query.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) async fn mount_latest(cdr: &MockServer, latest: &[(&str, &str)], priority: u8) {
    let rows: Vec<serde_json::Value> = latest
        .iter()
        .map(|(version, state)| serde_json::json!([version, state]))
        .collect();
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/query/aql"))
        .and(asks_for_drafts)
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({ "q": "synthetic", "rows": rows })),
        )
        .with_priority(priority)
        .mount(cdr)
        .await;
}

/// Mounts the query of the versions below a draft answering each of
/// `versions` with its lifecycle state.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) async fn mount_versions(cdr: &MockServer, versions: &[(&str, &str)]) {
    let rows: Vec<serde_json::Value> = versions
        .iter()
        .map(|(version, state)| serde_json::json!([version, state]))
        .collect();
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/query/aql"))
        .and(matchers::body_string_contains("WHERE vo/uid/value MATCHES"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({ "q": "synthetic", "rows": rows })),
        )
        .with_priority(1)
        .mount(cdr)
        .await;
}

/// Mounts the reads of the latest version that answer `200` with `body`, and
/// the revision history that lists every version up to `version`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) async fn mount_read(cdr: &MockServer, version: &str, body: &serde_json::Value) {
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!(
            "/ehr/{EHR_ID}/composition/{CONTAINER}"
        )))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("ETag", format!("W/\"{version}\""))
                .insert_header("Content-Type", "application/json")
                .set_body_string(body.to_string()),
        )
        .mount(cdr)
        .await;
    version_mock("version", (version, COMPLETE, COMMITTED), Some(body))
        .mount(cdr)
        .await;
    let listed = versions_up_to(version);
    let listed: Vec<&str> = listed.iter().map(String::as_str).collect();
    mount_history(cdr, &listed, COMMITTED).await;
}

/// Returns `version` and every version of its container before it, in order.
fn versions_up_to(version: &str) -> Vec<String> {
    version
        .rsplit_once("::")
        .and_then(|(head, tree)| Some((head, tree.parse::<u32>().ok()?)))
        .map_or_else(
            || vec![version.to_owned()],
            |(head, last)| (1..=last).map(|n| format!("{head}::{n}")).collect(),
        )
}

/// Mounts the revision history of [`CONTAINER`] listing `versions` in order,
/// each committed at `committed`.
pub(super) async fn mount_history(cdr: &MockServer, versions: &[&str], committed: &str) {
    history_mock(versions, committed).mount(cdr).await;
}

/// Returns the revision history of [`CONTAINER`] listing `versions` in order,
/// each committed at `committed`, unmounted.
pub(super) fn history_mock(versions: &[&str], committed: &str) -> Mock {
    let revisions: Vec<(&str, &str)> = versions.iter().map(|v| (*v, committed)).collect();
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!(
            "/ehr/{EHR_ID}/versioned_composition/{CONTAINER}/revision_history"
        )))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("Content-Type", "application/json")
                .set_body_string(ferrobridge_testkit::stubs::its_rest::revision_history_body(
                    &revisions,
                )),
        )
}

/// Mounts the reads of the composition version `version` names, answering
/// `200` with `body`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) async fn mount_version_read(cdr: &MockServer, version: &str, body: &serde_json::Value) {
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!(
            "/ehr/{EHR_ID}/composition/{version}"
        )))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("ETag", format!("W/\"{version}\""))
                .insert_header("Content-Type", "application/json")
                .set_body_string(body.to_string()),
        )
        .mount(cdr)
        .await;
    version_mock(
        &format!("version/{version}"),
        (version, COMPLETE, COMMITTED),
        Some(body),
    )
    .mount(cdr)
    .await;
}

/// Returns the version uid the last segment of `request` names among
/// `committed`, or the latest of the container the path names, with its content.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn named_version<'c>(
    committed: &'c Committed,
    wanted: &str,
) -> Option<&'c (String, serde_json::Value)> {
    committed
        .versions
        .iter()
        .rev()
        .find(|(version, _)| version == wanted || version.split("::").next() == Some(wanted))
}

/// The stub CDR half that answers a committed version as a `VERSION`, by its
/// uid or the latest of its container.
struct ReadVersion {
    /// What was committed.
    committed: Arc<std::sync::Mutex<Committed>>,
}

impl wiremock::Respond for ReadVersion {
    fn respond(&self, request: &wiremock::Request) -> ResponseTemplate {
        let Ok(committed) = self.committed.lock() else {
            return ResponseTemplate::new(500);
        };
        let path = request.url.path();
        let wanted = match path.rsplit_once("/version/") {
            Some((_, version)) => version,
            None => path
                .strip_suffix("/version")
                .and_then(|path| path.rsplit('/').next())
                .unwrap_or_default(),
        };
        match named_version(&committed, wanted) {
            Some((version, composition)) => {
                let (state, content) = if composition.is_null() {
                    ("523", None)
                } else {
                    (COMPLETE, Some(composition))
                };
                ferrobridge_testkit::stubs::its_rest::retrieved(
                    &ferrobridge_testkit::stubs::its_rest::version_body(
                        version, state, COMMITTED, content,
                    ),
                )
            }
            None => ferrobridge_testkit::stubs::its_rest::not_found("no such version"),
        }
    }
}

/// Mounts the composition update that answers with `response`.
pub(super) async fn mount_update(cdr: &MockServer, response: ResponseTemplate) {
    Mock::given(matchers::method("PUT"))
        .and(matchers::path(format!(
            "/ehr/{EHR_ID}/composition/{CONTAINER}"
        )))
        .respond_with(response)
        .mount(cdr)
        .await;
}

/// Returns the `201` a contribution commit answers under
/// `Prefer: return=representation`: the CONTRIBUTION, whose `versions`
/// reference each committed version (`ehr-codegen.openapi.yaml`,
/// `201_CONTRIBUTION` and the `Contribution` schema).
pub(crate) fn contribution_created(contribution: &str, versions: &[&str]) -> ResponseTemplate {
    let body = ferrobridge_testkit::stubs::its_rest::contribution_body(contribution, versions);
    ResponseTemplate::new(201)
        .insert_header("ETag", format!("W/\"{contribution}\""))
        .insert_header("Content-Type", "application/json")
        .set_body_string(body)
}

/// How the echo CDR answers what a contribution committed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Echo {
    /// The version list in the order the versions were sent.
    Sent,
    /// An empty `201`, as a CDR that does not honour
    /// `Prefer: return=representation` answers, with the CONTRIBUTION served
    /// on its read.
    Minimal,
    /// The version list reversed, which ITS-REST does not forbid.
    Reversed,
    /// The versions in order, each read back naming an item no entry sent.
    Foreign,
    /// The empty `201` of [`Echo::Minimal`], each stored composition giving
    /// its `content` items a `LOCATABLE.uid` the sender did not send, so the
    /// stored composition differs from the built one in an identity input.
    MinimalAssigningUids,
    /// The commit is taken, its answer is lost (`504`) and the CONTRIBUTION
    /// cannot be read until the message comes again, which is refused (`409`)
    /// for a uid that is taken (ITS-REST 1.1.0, `contribution_create`).
    Lost,
    /// The answers of so many contributions, the first ones, are lost (`504`). Each
    /// contribution is taken, is answered with the uid it named and can be read under it,
    /// and that uid is refused (`409`) from then on.
    Losing(usize),
}

/// The `LOCATABLE.uid` [`Echo::MinimalAssigningUids`] gives the first
/// `content` item of every composition it stores.
pub(super) const ASSIGNED_ENTRY_UID: &str = "6f1c0a52-0000-4000-8000-000000000001";

/// The compositions a stub CDR committed, by version and by container.
#[derive(Debug, Default)]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) struct Committed {
    /// Every committed composition, in commit order.
    versions: Vec<(String, serde_json::Value)>,
    /// How many version containers the commits created.
    created: usize,
    /// The versions the latest contribution committed, in commit order.
    latest: Vec<String>,
    /// Each contribution that named its uid, by that uid, with its versions.
    named: Vec<(String, Vec<String>)>,
    /// The uid the contribution that lost its answer named.
    lost: Option<serde_json::Value>,
    /// Whether that contribution can be read.
    readable: bool,
}

impl Committed {
    /// Records `composition` as `version`, committed before the case runs, in
    /// a container already created.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    pub(super) fn seed(&mut self, version: &str, composition: serde_json::Value) {
        self.versions.push((version.to_owned(), composition));
        self.created = self.created.saturating_add(1);
    }

    /// Returns the distinct version containers committed, in commit order.
    pub(super) fn containers(&self) -> Vec<&str> {
        let mut seen = Vec::new();
        for (version, _) in &self.versions {
            let container = version.split("::").next().unwrap_or_default();
            if !seen.contains(&container) {
                seen.push(container);
            }
        }
        seen
    }
}

/// The stub CDR half that takes a contribution and remembers its versions.
struct TakeContribution {
    /// What was committed.
    committed: Arc<std::sync::Mutex<Committed>>,
    /// The version containers handed out, in order.
    containers: &'static [&'static str],
    /// How the answer lists the versions.
    echo: Echo,
    /// How long the answer waits after the commit is taken.
    delay: Duration,
}

impl wiremock::Respond for TakeContribution {
    fn respond(&self, request: &wiremock::Request) -> ResponseTemplate {
        self.answer(request).set_delay(self.delay)
    }
}

impl TakeContribution {
    /// Takes the contribution `request` carries and answers it.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn answer(&self, request: &wiremock::Request) -> ResponseTemplate {
        let Ok(body) = serde_json::from_slice::<serde_json::Value>(&request.body) else {
            return ResponseTemplate::new(400);
        };
        let Ok(mut committed) = self.committed.lock() else {
            return ResponseTemplate::new(500);
        };
        if self.echo == Echo::Lost {
            if body["uid"].is_object() && committed.lost.as_ref() == Some(&body["uid"]) {
                committed.readable = true;
                return ResponseTemplate::new(409);
            }
            committed.lost = Some(body["uid"].clone());
        }
        let uid = body["uid"]["value"].as_str().map(str::to_owned);
        let is_taken = |uid: &String| committed.named.iter().any(|(of, _)| of == uid);
        if matches!(self.echo, Echo::Losing(_)) && uid.as_ref().is_some_and(is_taken) {
            return ResponseTemplate::new(409);
        }
        let mut named = Vec::new();
        for data in body["versions"].as_array().into_iter().flatten() {
            // A version that names its `preceding_version_uid` is the next
            // version of that container (`ehr-codegen.openapi.yaml`,
            // `UpdateVersion`); any other opens the next container.
            let version = if let Some(prior) = data["preceding_version_uid"]["value"].as_str() {
                let mut parts = prior.split("::");
                let container = parts.next().unwrap_or_default();
                let tree = parts.nth(1).and_then(|tree| tree.parse::<u32>().ok());
                let Some(tree) = tree else {
                    return ResponseTemplate::new(400);
                };
                format!("{container}::ferrobridge.test::{}", tree + 1)
            } else {
                let Some(container) = self.containers.get(committed.created) else {
                    return ResponseTemplate::new(500);
                };
                committed.created += 1;
                format!("{container}::ferrobridge.test::1")
            };
            let mut stored = data["data"].clone();
            if self.echo == Echo::Foreign {
                stored["feeder_audit"]["originating_system_item_ids"][0]["id"] =
                    serde_json::json!("an-item-no-entry-sent");
            }
            if self.echo == Echo::MinimalAssigningUids
                && let Some(first) = stored["content"].get_mut(0)
            {
                first["uid"] =
                    serde_json::json!({ "_type": "HIER_OBJECT_ID", "value": ASSIGNED_ENTRY_UID });
            }
            committed.versions.push((version.clone(), stored));
            named.push(version);
        }
        committed.latest.clone_from(&named);
        committed
            .named
            .extend(uid.clone().map(|uid| (uid, named.clone())));
        if matches!(self.echo, Echo::Losing(lost) if committed.named.len() <= lost) {
            return ResponseTemplate::new(504);
        }
        if self.echo == Echo::Reversed {
            named.reverse();
        }
        if self.echo == Echo::Lost {
            return ResponseTemplate::new(504);
        }
        if matches!(self.echo, Echo::Minimal | Echo::MinimalAssigningUids) {
            return ferrobridge_testkit::stubs::its_rest::contribution_created_minimal(
                CONTRIBUTION,
            );
        }
        let named: Vec<&str> = named.iter().map(String::as_str).collect();
        let own = uid.filter(|_| matches!(self.echo, Echo::Losing(_)));
        contribution_created(own.as_deref().unwrap_or(CONTRIBUTION), &named)
    }
}

/// The stub CDR half that answers a CONTRIBUTION on its read
/// (`ehr-codegen.openapi.yaml`, `contribution_get`): the one that named the uid, or
/// the latest one under [`CONTRIBUTION`], which every answer but that of
/// [`Echo::Losing`] names.
struct ReadContribution {
    /// What was committed.
    committed: Arc<std::sync::Mutex<Committed>>,
}

impl wiremock::Respond for ReadContribution {
    fn respond(&self, request: &wiremock::Request) -> ResponseTemplate {
        let Ok(committed) = self.committed.lock() else {
            return ResponseTemplate::new(500);
        };
        let segments = request.url.path_segments();
        let wanted = segments.and_then(Iterator::last).unwrap_or_default();
        let of_uid = committed.named.iter().find(|(uid, _)| uid == wanted);
        let versions = match of_uid {
            Some((_, versions)) => versions.as_slice(),
            None if wanted == CONTRIBUTION => committed.latest.as_slice(),
            None => &[],
        };
        let named: Vec<&str> = versions.iter().map(String::as_str).collect();
        if committed.lost.is_some() && !committed.readable {
            return ResponseTemplate::new(503);
        }
        if named.is_empty() {
            return ferrobridge_testkit::stubs::its_rest::not_found(
                "no contribution was committed",
            );
        }
        ferrobridge_testkit::stubs::its_rest::retrieved(
            &ferrobridge_testkit::stubs::its_rest::contribution_body(wanted, &named),
        )
    }
}

/// The stub CDR half that answers a committed composition by its version, or
/// by its container at the latest version.
struct ReadCommitted {
    /// What was committed.
    committed: Arc<std::sync::Mutex<Committed>>,
}

impl wiremock::Respond for ReadCommitted {
    fn respond(&self, request: &wiremock::Request) -> ResponseTemplate {
        let Ok(committed) = self.committed.lock() else {
            return ResponseTemplate::new(500);
        };
        let wanted = request
            .url
            .path_segments()
            .and_then(Iterator::last)
            .map_or_default(str::to_owned);
        match named_version(&committed, &wanted) {
            // NOTE: ITS-REST 1.1.0 `composition_get`, `204_deleted`: a version with no data is
            // the deletion of its composition.
            Some((_, composition)) if composition.is_null() => ResponseTemplate::new(204),
            Some((version, composition)) => ResponseTemplate::new(200)
                .insert_header("ETag", format!("W/\"{version}\""))
                .insert_header("Content-Type", "application/json")
                .set_body_string(composition.to_string()),
            None => ResponseTemplate::new(404),
        }
    }
}

/// Mounts a stub CDR that takes contributions, handing out `containers` in
/// order, and reads back what it committed.
pub(crate) async fn mount_echo(cdr: &MockServer, containers: &'static [&'static str], echo: Echo) {
    mount_echo_after(cdr, containers, echo, Duration::ZERO).await;
}

/// Mounts the echo CDR of [`mount_echo`], whose contribution answer waits
/// `delay` after the commit is taken.
pub(super) async fn mount_echo_after(
    cdr: &MockServer,
    containers: &'static [&'static str],
    echo: Echo,
    delay: Duration,
) {
    mount_echo_tracked(cdr, containers, echo, delay).await;
}

/// Mounts the echo CDR of [`mount_echo_after`], and returns what it commits
/// so a case can count the containers.
pub(super) async fn mount_echo_tracked(
    cdr: &MockServer,
    containers: &'static [&'static str],
    echo: Echo,
    delay: Duration,
) -> Arc<std::sync::Mutex<Committed>> {
    mount_echo_of(cdr, EHR_ID, (containers, echo), delay).await
}

/// Mounts the echo CDR of [`mount_echo_tracked`] for the record `ehr`, beside that of any other.
pub(crate) async fn mount_echo_of(
    cdr: &MockServer,
    ehr: &str,
    (containers, echo): (&'static [&'static str], Echo),
    delay: Duration,
) -> Arc<std::sync::Mutex<Committed>> {
    let committed = Arc::new(std::sync::Mutex::new(Committed::default()));
    Mock::given(matchers::method("POST"))
        .and(matchers::path(format!("/ehr/{ehr}/contribution")))
        .respond_with(TakeContribution {
            committed: Arc::clone(&committed),
            containers,
            echo,
            delay,
        })
        .mount(cdr)
        .await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path_regex(format!(
            "^/ehr/{ehr}/contribution/[^/]+$"
        )))
        .respond_with(ReadContribution {
            committed: Arc::clone(&committed),
        })
        .mount(cdr)
        .await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path_regex(format!("^/ehr/{ehr}/composition/.+$")))
        .respond_with(ReadCommitted {
            committed: Arc::clone(&committed),
        })
        .mount(cdr)
        .await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path_regex(format!(
            "^/ehr/{ehr}/versioned_composition/[^/]+/version(/.+)?$"
        )))
        .respond_with(ReadVersion {
            committed: Arc::clone(&committed),
        })
        .mount(cdr)
        .await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path_regex(format!(
            "^/ehr/{ehr}/versioned_composition/[^/]+/revision_history$"
        )))
        .respond_with(ReadHistory {
            committed: Arc::clone(&committed),
        })
        .mount(cdr)
        .await;
    committed
}

/// The stub CDR half that answers the revision history of a committed
/// container: every version committed into it, in commit order.
struct ReadHistory {
    /// What was committed.
    committed: Arc<std::sync::Mutex<Committed>>,
}

impl wiremock::Respond for ReadHistory {
    fn respond(&self, request: &wiremock::Request) -> ResponseTemplate {
        let Ok(committed) = self.committed.lock() else {
            return ResponseTemplate::new(500);
        };
        let container = request
            .url
            .path_segments()
            .and_then(|segments| segments.rev().nth(1))
            .unwrap_or_default();
        let revisions: Vec<(&str, &str)> = committed
            .versions
            .iter()
            .filter(|(version, _)| version.split("::").next() == Some(container))
            .map(|(version, _)| (version.as_str(), COMMITTED))
            .collect();
        if revisions.is_empty() {
            return ferrobridge_testkit::stubs::its_rest::not_found("no such container");
        }
        ferrobridge_testkit::stubs::its_rest::retrieved(
            &ferrobridge_testkit::stubs::its_rest::revision_history_body(&revisions),
        )
    }
}

/// The containers the echo CDR hands out for a transaction.
pub(super) const ECHOED: &[&str] = &[
    CONTAINER,
    "5f0e2b1a-0000-4000-8000-00000000000d",
    "6a1f3c2b-0000-4000-8000-00000000000f",
];

/// Mounts the composition update that answers `200` with [`VERSION_TWO`].
pub(super) async fn mount_version_two(harness: &Harness) {
    mount_update(
        &harness.cdr,
        ResponseTemplate::new(200)
            .insert_header("ETag", format!("W/\"{VERSION_TWO}\""))
            .insert_header("Content-Type", "application/json")
            .set_body_string(harness.composition().to_string()),
    )
    .await;
}

/// Mounts the EHR lookup that finds no EHR for any subject.
pub(super) async fn mount_no_ehr(cdr: &MockServer) {
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/ehr"))
        .respond_with(ferrobridge_testkit::stubs::its_rest::not_found(
            "no EHR for the subject",
        ))
        .mount(cdr)
        .await;
}
