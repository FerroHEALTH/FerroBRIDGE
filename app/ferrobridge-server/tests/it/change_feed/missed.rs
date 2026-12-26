// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A reader whose events the reference CDR removed unread: what it missed is
//! read from the record before the CDR is told to go on, across a restart, a
//! second `410` and a takeover, and what the CDR no longer answers is parked
//! for an operator. The gap lives in the state store, so the cases run only
//! when `FERROBRIDGE_E2E=1` admits the harness.
//!
//! Every row is synthetic: identifiers and instants invented for the test.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::collections::BTreeSet;
use std::error::Error;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::time::Duration;

use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::change_feed::Domain;
use ferrobridge_server::change_feed::Event;
use ferrobridge_server::change_feed::FeedError;
use ferrobridge_server::change_feed::PageSize;
use ferrobridge_server::change_feed::Position;
use ferrobridge_server::change_feed::Seq;
use ferrobridge_server::change_feed::dead_letter::DeadLetters;
use ferrobridge_server::change_feed::ferroehr::FerroEhrFeed;
use ferrobridge_server::change_feed::follow::{
    Consumer, ConsumerError, Cursor, Held, HeldPage, Lane, Parking, Pass, PassError, Polling,
    follow, pass,
};
use ferrobridge_server::change_feed::health::{Following, State};
use ferrobridge_server::change_feed::missed::{Gaps, Missed};
use ferrobridge_server::retry::{Decided, Decision};
use ferrobridge_server::store::Store;
use ferrobridge_server::store::lease::Term;
use ferrobridge_server::traffic::Traffic;
use ferrobridge_testkit::containers;
use ferrobridge_testkit::stubs::its_rest;
use serde_json::json;
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

use super::client;
use super::led;
use super::reader;

/// The EHR the CDR answers.
const EHR: &str = "7d44b88c-4199-4bad-97dc-d78268e01398";

/// The EHR the CDR no longer answers.
const GONE: &str = "7d44b88c-4199-4bad-97dc-d78268e01399";

/// The feed path of the test reader.
const FEED: &str = "/ext/admin/outbox/ferrobridge-test";

/// The columns of the source's projection.
const COLUMNS: [(&str, &str); 6] = [
    ("#0", "/ehr_id/value"),
    ("#1", "/uid/value"),
    ("#2", "/contribution/id/value"),
    ("#3", "/commit_audit/time_committed/value"),
    ("#4", "/commit_audit/change_type/defining_code/code_string"),
    ("#5", "/archetype_details/template_id/value"),
];

/// What the stub CDR holds.
#[derive(Debug, Default)]
struct Cdr {
    /// The highest clinical number its retention removed.
    pruned: u64,
    /// The highest party number its retention removed.
    pruned_party: u64,
    /// The highest clinical number it wrote.
    last: u64,
    /// The reader's cursor in each outbox, clinical first.
    cursors: [u64; 2],
    /// Every acknowledgement it took.
    acknowledged: Vec<(String, u64)>,
    /// The compositions deleted.
    deleted: BTreeSet<u32>,
    /// The `since` of each query it answered.
    since: Vec<Option<String>>,
    /// Whether it answers the existence query.
    silent: bool,
}

/// The stub's state, shared with its responders.
type Shared = Arc<Mutex<Cdr>>;

/// Returns the state behind `shared`.
fn held(shared: &Shared) -> MutexGuard<'_, Cdr> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Returns the versioned object of the composition `object`.
fn container(object: u32) -> String {
    format!("8849182c-82ad-4088-a07f-{object:012}")
}

/// Returns the contribution of the composition `object`.
fn contribution(object: u32) -> String {
    format!("0d4a3c52-5b51-4b4b-9e0e-{object:012}")
}

/// Returns when the composition `object` was committed.
fn committed(object: u32) -> String {
    format!("2026-11-02T10:00:{object:02}Z")
}

/// Returns the value of the query parameter `name` of `request`.
fn parameter(request: &Request, name: &str) -> String {
    request
        .url
        .query_pairs()
        .find(|(key, _)| key == name)
        .map_or_default(|(_, value)| value.into_owned())
}

/// Answers a read of the feed as the CDR does: `410` below a removed event,
/// else the events after the cursor, each the commit of the composition with
/// its number.
fn read(shared: &Shared, request: &Request) -> ResponseTemplate {
    let cdr = held(shared);
    let clinical = parameter(request, "domain") == "clinical";
    let [at, party] = cdr.cursors;
    let (cursor, pruned) = if clinical {
        (at, cdr.pruned)
    } else {
        (party, cdr.pruned_party)
    };
    if cursor < pruned {
        return ResponseTemplate::new(410)
            .set_body_json(json!({ "status": 410, "pruned_through": pruned, "oldest_seq": null }));
    }
    let events: Vec<serde_json::Value> = (cursor + 1..=cdr.last)
        .filter(|_| clinical)
        .filter_map(|seq| u32::try_from(seq).ok())
        .map(|object| {
            json!({
                "seq": object,
                "contribution_id": contribution(object),
                "ehr_id": EHR,
                "committed_at": committed(object),
                "versions": [{
                    "vo_id": container(object),
                    "kind": "COMPOSITION",
                    "sys_version": 1,
                    "change_type": "249",
                    "template_id": "Synthetic vital signs"
                }]
            })
        })
        .collect();
    ResponseTemplate::new(200)
        .set_body_json(json!({ "reader": "ferrobridge-test", "events": events }))
}

/// Takes an acknowledgement as the CDR does.
fn acknowledge(shared: &Shared, request: &Request) -> ResponseTemplate {
    let mut cdr = held(shared);
    let domain = parameter(request, "domain");
    let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap_or_default();
    let last = body["last_seq"].as_u64().unwrap_or_default();
    let [clinical, party] = &mut cdr.cursors;
    let cursor = if domain == "clinical" {
        clinical
    } else {
        party
    };
    if last < *cursor {
        return ResponseTemplate::new(409);
    }
    *cursor = last;
    cdr.acknowledged.push((domain, last));
    ResponseTemplate::new(204)
}

/// Answers the existence query with the compositions 1 to 9 that stand, and
/// the change query with every commit at or after its `since`.
fn query(shared: &Shared, request: &Request) -> ResponseTemplate {
    let mut cdr = held(shared);
    let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap_or_default();
    let parameters = &body["query_parameters"];
    if body["q"]
        .as_str()
        .is_some_and(|q| q.contains("present_versioned_object_uid"))
    {
        if cdr.silent {
            return ResponseTemplate::new(503);
        }
        let asked: BTreeSet<&str> = parameters
            .as_object()
            .into_iter()
            .flat_map(|named| named.values().filter_map(serde_json::Value::as_str))
            .collect();
        let rows: Vec<Vec<serde_json::Value>> = (1..=9)
            .filter(|object| !cdr.deleted.contains(object))
            .map(container)
            .filter(|uid| asked.contains(uid.as_str()))
            .map(|uid| vec![json!(uid)])
            .collect();
        return its_rest::result_set("SELECT synthetic", &[("#0", "/uid/value")], &rows);
    }
    let since = parameters["since"].as_str().map(str::to_owned);
    let rows: Vec<Vec<serde_json::Value>> = (1..=u32::try_from(cdr.last).unwrap_or(0))
        .filter(|object| {
            since
                .as_ref()
                .is_none_or(|since| committed(*object).as_str() >= since.as_str())
        })
        .map(|object| {
            vec![
                json!(EHR),
                json!(format!("{}::synthetic.cdr::1", container(object))),
                json!(contribution(object)),
                json!(committed(object)),
                json!("249"),
                json!("Synthetic vital signs"),
            ]
        })
        .collect();
    let fetch = body["fetch"]
        .as_u64()
        .and_then(|fetch| usize::try_from(fetch).ok())
        .unwrap_or(usize::MAX);
    cdr.since.push(since);
    let page: Vec<Vec<serde_json::Value>> = rows.into_iter().take(fetch).collect();
    its_rest::result_set("SELECT synthetic", &COLUMNS, &page)
}

/// Answers the read of a composition the existence query did not answer:
/// `204` for a deleted one, `404` for the rest.
fn composition(shared: &Shared, request: &Request) -> ResponseTemplate {
    let cdr = held(shared);
    let gone = cdr
        .deleted
        .iter()
        .any(|object| request.url.path().ends_with(&container(*object)));
    ResponseTemplate::new(if gone { 204 } else { 404 })
}

/// Serves `cdr` on a stub.
async fn serve(cdr: Cdr) -> (MockServer, Shared) {
    let shared: Shared = Arc::new(Mutex::new(cdr));
    let server = MockServer::start().await;
    let state = Arc::clone(&shared);
    Mock::given(method("GET"))
        .and(path(FEED))
        .respond_with(move |request: &Request| read(&state, request))
        .mount(&server)
        .await;
    let state = Arc::clone(&shared);
    Mock::given(method("POST"))
        .and(path(format!("{FEED}/ack")))
        .respond_with(move |request: &Request| acknowledge(&state, request))
        .mount(&server)
        .await;
    let state = Arc::clone(&shared);
    Mock::given(method("POST"))
        .and(path("/v1/query/aql"))
        .respond_with(move |request: &Request| query(&state, request))
        .mount(&server)
        .await;
    let state = Arc::clone(&shared);
    Mock::given(method("GET"))
        .and(path_regex("^/v1/ehr/[^/]+/composition/[^/]+$"))
        .respond_with(move |request: &Request| composition(&state, request))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/v1/ehr/{GONE}")))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    (server, shared)
}

/// A consumer that records what it is offered and told, and holds what a case
/// gives it.
#[derive(Debug, Default)]
struct Keeping {
    /// The compositions it holds.
    holds: Vec<Held>,
    /// The contribution, or the object, of each event it finished, with
    /// whether the event was an erasure.
    finished: Mutex<Vec<(String, bool)>>,
    /// The gaps it was told of.
    told: Mutex<Vec<Missed>>,
}

impl Keeping {
    /// Returns the names of the events finished.
    fn finished(&self) -> Vec<(String, bool)> {
        self.finished
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Returns the gaps it was told of.
    fn told(&self) -> Vec<Missed> {
        self.told
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

#[async_trait::async_trait]
impl Consumer for Keeping {
    fn name(&self) -> &'static str {
        "change-feed-missed"
    }

    async fn process(&self, event: &Event) -> Result<(), ConsumerError> {
        let name = event
            .contribution_id
            .as_ref()
            .map_or_else(|| event.position.to_string(), ToString::to_string);
        self.finished
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((name, event.erasure));
        Ok(())
    }

    async fn held(&self, after: Option<&str>) -> Result<HeldPage, ConsumerError> {
        // One composition a page, so a case sees the pages.
        let next = self
            .holds
            .iter()
            .find(|one| after.is_none_or(|after| one.composition.to_string().as_str() > after));
        Ok(HeldPage {
            compositions: next.cloned().into_iter().collect(),
            next: next
                .filter(|one| Some(*one) != self.holds.last())
                .map(|one| one.composition.to_string()),
        })
    }

    async fn missed(&self, missed: &Missed) -> Result<(), ConsumerError> {
        self.told
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(missed.clone());
        Ok(())
    }
}

/// The state store of a case and the feed over its stub CDR.
struct Case {
    /// The container, held for the case.
    postgres: containers::Postgres,
    /// The store.
    store: Store,
    /// The lease.
    term: Term,
    /// The stub CDR.
    server: MockServer,
    /// What it holds.
    cdr: Shared,
}

impl Case {
    /// Returns a case over `cdr`, `None` unless `FERROBRIDGE_E2E=1`.
    async fn over(cdr: Cdr) -> Result<Option<Self>, Box<dyn Error>> {
        if !containers::e2e_enabled() {
            return Ok(None);
        }
        let postgres = containers::postgres().await?;
        let (store, term) = led(postgres.url()).await?;
        let (server, cdr) = serve(cdr).await;
        Ok(Some(Self {
            postgres,
            store,
            term,
            server,
            cdr,
        }))
    }

    /// Returns the feed.
    fn feed(&self) -> Result<FerroEhrFeed, Box<dyn Error>> {
        Ok(FerroEhrFeed::new(
            client(&self.server)?,
            format!("{}/ext", self.server.uri()).parse()?,
        ))
    }

    /// Returns where a follower of this case parks an event.
    fn parking(&self) -> Parking {
        Parking {
            store: DeadLetters::new(self.store.pool().clone()),
            max_attempts: NonZeroU32::MIN,
            traffic: Arc::new(Traffic::new(jiff::tz::TimeZone::UTC)),
        }
    }

    /// Returns the gaps of this case.
    fn gaps(&self) -> Result<Gaps, Box<dyn Error>> {
        Ok(Gaps::new(
            self.store.pool().clone(),
            client(&self.server)?,
            self.parking(),
        ))
    }

    /// Returns the cursor a follower starts with.
    fn cursor(&self) -> Result<Cursor, Box<dyn Error>> {
        Ok(Cursor::parking(self.parking()).with_gaps(Some(self.gaps()?)))
    }

    /// Runs one pass of `consumer` on `cursor`.
    async fn step(&self, consumer: &Keeping, cursor: &mut Cursor) -> Result<Pass, PassError> {
        let feed = self.feed().expect("a feed");
        let limit = PageSize::new(2).expect("a page size in range");
        pass(&feed, &reader(), consumer, limit, cursor, &self.term).await
    }

    /// Runs passes until the feed has nothing more to offer.
    async fn drain(&self, consumer: &Keeping, cursor: &mut Cursor) -> Result<(), PassError> {
        let mut ended = false;
        for _ in 0..40 {
            let done = self.step(consumer, cursor).await?;
            if done.read == 0 && done.acknowledged.is_empty() && cursor.missed().is_none() {
                ended = true;
                break;
            }
        }
        assert!(ended, "the reader never came to the end of the feed");
        Ok(())
    }
}

/// Returns the contributions of the compositions `objects`, none an erasure.
fn commits(objects: impl IntoIterator<Item = u32>) -> Vec<(String, bool)> {
    objects
        .into_iter()
        .map(|object| (contribution(object), false))
        .collect()
}

#[tokio::test]
async fn what_was_missed_is_read_from_the_record_before_the_cdr_is_told_to_go_on()
-> Result<(), Box<dyn Error>> {
    let Some(case) = Case::over(Cdr {
        pruned: 3,
        last: 5,
        ..Cdr::default()
    })
    .await?
    else {
        return Ok(());
    };
    let consumer = Keeping::default();
    let mut cursor = case.cursor()?;
    while consumer.told().is_empty() {
        assert!(
            held(&case.cdr).acknowledged.is_empty(),
            "nothing is acknowledged before the gap is made up for"
        );
        case.step(&consumer, &mut cursor).await?;
    }
    case.drain(&consumer, &mut cursor).await?;
    assert_eq!(
        vec![Missed {
            domain: Domain::Clinical,
            pruned_through: Seq::new(3),
            since: None,
        }],
        consumer.told()
    );
    assert_eq!(
        commits([1, 2, 3, 4, 5, 4, 5]),
        consumer.finished(),
        "the record, then the events the outbox still holds"
    );
    let cdr = held(&case.cdr);
    assert_eq!(
        Some(&(String::from("clinical"), 3)),
        cdr.acknowledged.first()
    );
    assert_eq!([5, 0], cdr.cursors);
    Ok(())
}

#[tokio::test]
async fn a_reader_that_followed_before_reads_only_from_a_day_before_its_last_event()
-> Result<(), Box<dyn Error>> {
    let Some(case) = Case::over(Cdr {
        last: 1,
        ..Cdr::default()
    })
    .await?
    else {
        return Ok(());
    };
    let consumer = Keeping::default();
    let mut cursor = case.cursor()?;
    case.drain(&consumer, &mut cursor).await?;
    {
        let mut cdr = held(&case.cdr);
        assert!(cdr.since.is_empty(), "no gap, no query");
        cdr.last = 5;
        cdr.pruned = 4;
    }
    case.drain(&consumer, &mut cursor).await?;
    let first = held(&case.cdr).since.first().cloned();
    assert_eq!(
        Some(Some(String::from("2026-11-01T10:00:01.000000Z"))),
        first
    );
    assert_eq!(1, consumer.told().len());
    Ok(())
}

#[tokio::test]
async fn a_restart_in_the_middle_goes_on_where_it_stopped() -> Result<(), Box<dyn Error>> {
    let Some(case) = Case::over(Cdr {
        pruned: 5,
        last: 5,
        ..Cdr::default()
    })
    .await?
    else {
        return Ok(());
    };
    let before = Keeping::default();
    let mut cursor = case.cursor()?;
    case.step(&before, &mut cursor).await?;
    case.step(&before, &mut cursor).await?;
    assert_eq!(commits([1, 2]), before.finished(), "one page of two");
    drop(cursor);
    let after = Keeping::default();
    case.drain(&after, &mut case.cursor()?).await?;
    assert_eq!(commits([3, 4, 5]), after.finished());
    assert_eq!(
        vec![(String::from("clinical"), 5)],
        held(&case.cdr).acknowledged
    );
    Ok(())
}

#[tokio::test]
async fn a_second_410_while_catching_up_is_made_up_for_too() -> Result<(), Box<dyn Error>> {
    let Some(case) = Case::over(Cdr {
        pruned: 3,
        last: 3,
        ..Cdr::default()
    })
    .await?
    else {
        return Ok(());
    };
    let consumer = Keeping::default();
    let mut cursor = case.cursor()?;
    while cursor.missed().is_none() || consumer.finished().len() < 3 {
        case.step(&consumer, &mut cursor).await?;
    }
    {
        let mut cdr = held(&case.cdr);
        cdr.last = 7;
        cdr.pruned = 6;
    }
    case.drain(&consumer, &mut cursor).await?;
    let told: Vec<u64> = consumer
        .told()
        .iter()
        .map(|missed| missed.pruned_through.get())
        .collect();
    assert_eq!(vec![3, 6], told, "each gap is told of");
    let finished = consumer.finished();
    for commit in commits(1..=7) {
        assert!(finished.contains(&commit), "{commit:?} in {finished:?}");
    }
    assert_eq!([7, 0], held(&case.cdr).cursors);
    Ok(())
}

#[tokio::test]
async fn a_second_410_after_a_restart_reads_the_open_gap_again() -> Result<(), Box<dyn Error>> {
    let Some(case) = Case::over(Cdr {
        pruned: 3,
        last: 3,
        ..Cdr::default()
    })
    .await?
    else {
        return Ok(());
    };
    let mut cursor = case.cursor()?;
    case.step(&Keeping::default(), &mut cursor).await?;
    case.step(&Keeping::default(), &mut cursor).await?;
    drop(cursor);
    {
        let mut cdr = held(&case.cdr);
        cdr.last = 6;
        cdr.pruned = 6;
    }
    let after = Keeping::default();
    case.drain(&after, &mut case.cursor()?).await?;
    assert_eq!(commits(1..=6), after.finished());
    assert_eq!(
        vec![(String::from("clinical"), 6)],
        held(&case.cdr).acknowledged
    );
    Ok(())
}

#[tokio::test]
async fn a_former_leader_neither_moves_the_gap_nor_acknowledges_it() -> Result<(), Box<dyn Error>> {
    let Some(mut case) = Case::over(Cdr {
        pruned: 5,
        last: 5,
        ..Cdr::default()
    })
    .await?
    else {
        return Ok(());
    };
    let former = Keeping::default();
    let mut old = case.cursor()?;
    case.step(&former, &mut old).await?;
    case.step(&former, &mut old).await?;
    sqlx::query("UPDATE lane_lease SET leased_until = now() - interval '1 second'")
        .execute(case.store.pool())
        .await?;
    let (store, term) = led(case.postgres.url()).await?;
    let stale = std::mem::replace(&mut case.term, term);
    case.store = store;
    let refused = pass(
        &case.feed()?,
        &reader(),
        &former,
        PageSize::new(2).ok_or("a page size")?,
        &mut old,
        &stale,
    )
    .await;
    assert!(
        matches!(refused, Err(PassError::Feed(FeedError::Lease(_)))),
        "{refused:?}"
    );
    assert_eq!(0, held(&case.cdr).acknowledged.len());
    let taking = Keeping::default();
    case.drain(&taking, &mut case.cursor()?).await?;
    assert_eq!(
        commits([3, 4, 5]),
        taking.finished(),
        "what the former leader did not record is offered again"
    );
    assert_eq!(1, held(&case.cdr).acknowledged.len());
    Ok(())
}

#[tokio::test]
async fn a_deletion_nobody_told_of_is_found_and_a_lost_record_waits_for_an_operator()
-> Result<(), Box<dyn Error>> {
    let Some(case) = Case::over(Cdr {
        pruned: 3,
        last: 3,
        deleted: BTreeSet::from([2, 3]),
        ..Cdr::default()
    })
    .await?
    else {
        return Ok(());
    };
    let holds = [
        (1, EHR, false),
        (2, EHR, false),
        (3, EHR, true),
        (11, GONE, false),
    ]
    .into_iter()
    .map(|(object, ehr, outlives_deletion)| {
        Ok(Held {
            ehr_id: EhrId::new(ehr)?,
            composition: container(object).parse()?,
            outlives_deletion,
        })
    })
    .collect::<Result<Vec<Held>, Box<dyn Error>>>()?;
    let consumer = Keeping {
        holds,
        ..Keeping::default()
    };
    let mut cursor = case.cursor()?;
    case.drain(&consumer, &mut cursor).await?;
    let mut expected = commits([1, 2, 3]);
    expected.push((
        format!(
            "COMPOSITION {}, unanswered after clinical seq 3",
            container(2)
        ),
        false,
    ));
    assert_eq!(expected, consumer.finished());

    let letters = DeadLetters::new(case.store.pool().clone());
    let parked = letters.parked(&reader()).await?;
    let [lost] = parked.as_slice() else {
        return Err(format!("one parked record, got {parked:?}").into());
    };
    assert!(lost.event.erasure);
    assert_eq!(Some(GONE), lost.event.ehr_id.as_ref().map(EhrId::as_str));
    assert!(lost.cause.contains("retry removes"), "{}", lost.cause);
    let queued: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM failure WHERE lane = 'change-feed' AND state = 'parked'",
    )
    .fetch_one(case.store.pool())
    .await?;
    assert_eq!(1, queued, "the failures queue shows it");

    letters
        .decide(
            &reader(),
            lost.id,
            &Decided {
                decision: Decision::Retry,
                by: String::from("operator-test"),
                reason: String::from("the record was erased"),
            },
        )
        .await?;
    held(&case.cdr).last = 4;
    case.drain(&consumer, &mut cursor).await?;
    assert!(
        consumer
            .finished()
            .contains(&(format!("EHR {GONE}, unanswered after clinical seq 3"), true)),
        "a retry offers the erasure"
    );
    assert!(letters.parked(&reader()).await?.is_empty());
    Ok(())
}

#[tokio::test]
async fn a_cdr_that_does_not_say_what_became_of_a_composition_keeps_the_gap_open()
-> Result<(), Box<dyn Error>> {
    let Some(case) = Case::over(Cdr {
        pruned: 1,
        last: 1,
        silent: true,
        ..Cdr::default()
    })
    .await?
    else {
        return Ok(());
    };
    let consumer = Keeping {
        holds: vec![Held {
            ehr_id: EhrId::new(EHR)?,
            composition: container(1).parse()?,
            outlives_deletion: false,
        }],
        ..Keeping::default()
    };
    let mut cursor = case.cursor()?;
    let refused = case.drain(&consumer, &mut cursor).await;
    assert!(
        matches!(refused, Err(PassError::Unsaid { .. })),
        "{refused:?}"
    );
    assert_eq!(0, held(&case.cdr).acknowledged.len());
    held(&case.cdr).silent = false;
    case.drain(&consumer, &mut cursor).await?;
    assert_eq!([1, 0], held(&case.cdr).cursors);
    Ok(())
}

#[tokio::test]
async fn a_gap_in_the_party_outbox_is_told_and_acknowledged() -> Result<(), Box<dyn Error>> {
    let Some(case) = Case::over(Cdr {
        pruned_party: 9,
        ..Cdr::default()
    })
    .await?
    else {
        return Ok(());
    };
    let consumer = Keeping::default();
    let mut cursor = case.cursor()?;
    case.drain(&consumer, &mut cursor).await?;
    assert_eq!(
        vec![Missed {
            domain: Domain::Party,
            pruned_through: Seq::new(9),
            since: None,
        }],
        consumer.told()
    );
    assert_eq!(
        vec![(String::from("party"), 9)],
        held(&case.cdr).acknowledged
    );
    assert_eq!(
        Some(&Position::Outbox {
            domain: Domain::Party,
            seq: Seq::new(9),
        }),
        cursor.acknowledged(ferrobridge_server::change_feed::Stream::Outbox(
            Domain::Party
        ))
    );
    Ok(())
}

#[tokio::test]
async fn a_follower_goes_on_by_itself_and_keeps_the_gap_as_its_last_failure()
-> Result<(), Box<dyn Error>> {
    let Some(case) = Case::over(Cdr {
        pruned: 3,
        last: 4,
        ..Cdr::default()
    })
    .await?
    else {
        return Ok(());
    };
    let following = Following::new("change-feed-missed");
    let lane = Lane {
        polling: Polling {
            idle: Duration::from_millis(1),
            max_idle: Duration::from_millis(1),
            ..Polling::default()
        },
        parking: Some(case.parking()),
        following: following.clone(),
        switches: None,
        gaps: Some(case.gaps()?),
    };
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let feed = case.feed()?;
    let name = reader();
    let consumer = Keeping::default();
    let lease = case.store.lease(
        ferrobridge_server::store::lease::Lane::new("change-feed:missed-follower")?,
        Duration::from_secs(30),
    );
    let follower = follow(&feed, &name, &consumer, Arc::new(lease), lane, stopped);
    let waiter = async {
        for _ in 0..1000 {
            if held(&case.cdr).cursors == [4, 0] && following.status().state == State::Following {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        stop.send_replace(true);
    };
    tokio::join!(follower, waiter);
    assert_eq!([4, 0], held(&case.cdr).cursors);
    let status = following.status();
    assert_eq!(State::Following, status.state);
    assert!(
        status
            .last_failure
            .is_some_and(|failure| failure.cause.contains("clinical events through seq 3")),
        "the operator still reads that events were missed"
    );
    Ok(())
}
