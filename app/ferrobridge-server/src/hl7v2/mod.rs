// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The HL7 v2 face: an MLLP listener whose messages enter the facade's ingest
//! service.
//!
//! Each frame runs through `ferrobridge_hl7v2::inbound` (decode, parse,
//! group) and `ferrobridge_hl7v2::map` (the v2-to-FHIR `ConceptMaps`) into
//! an R4 message `Bundle`. The Bundle's entries then go through
//! [`crate::facade::ingest::Ingest::ingest_bundle`] as one transaction: the
//! programs are selected as the facade selects them, every composition's
//! `FEEDER_AUDIT` names the message by MSH-10 and its type, and the rule for
//! an entry no program maps is the configured one. The acknowledgment is
//! written only once the ingest settled, so `AA` means the CDR holds the
//! message's compositions ([`answer`]). No specification governs the
//! hand-off from a message Bundle to a transaction: our own design.
//!
//! Each message is routed by MSH-3 and MSH-4 to its MLLP source in the state
//! store (HL7 v2.9 §2.14.9), whose document says how the message is read and
//! committed; the route must agree with the connection, its client
//! certificate's subject on the TLS listener or its peer's network on the
//! plain one, and a message no enabled route takes, or one that disagrees,
//! is answered `AR`.
//!
//! No byte of a message reaches a log line. The span of a message names its
//! MSH-10 and its type, and the events name the acknowledgment code and
//! counts. The usage report's window takes each message's latency and its
//! acknowledgment code, nothing of its content.

pub(crate) mod absent;
mod administered;
pub mod answer;
pub mod author;
pub mod beside;
pub(crate) mod blocks;
mod checked;
mod collection;
pub mod control;
pub mod correction;
pub mod death;
pub mod directory;
pub mod disposition;
pub mod document;
pub mod dry_run;
pub mod edit;
mod envelope;
mod exchange;
mod failed;
mod file;
pub mod groups;
mod holder;
pub mod intake;
mod kept;
pub mod known;
mod labels;
mod layout;
mod line_feed;
mod local_codes;
mod local_values;
mod measured;
pub mod messages;
pub mod number;
pub mod origin;
mod panels;
mod parted;
mod parties;
mod patient;
mod pending;
pub mod plain;
mod remarks;
mod repeat;
mod results;
mod routing;
pub mod said;
mod spelled;
mod stamped;
pub mod status;
pub mod tables;
pub mod times;
pub mod trial;
mod uncoded;
mod undated;
pub mod unitless;
mod units;
mod unsaid;
pub mod untold;
pub mod vaccination;
pub mod visit;
pub mod wait;

use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ferrobridge_hl7v2::inbound::Inbound;
use ferrobridge_hl7v2::map::maps::Maps;
use ferrobridge_hl7v2::mllp::Codec;
use ferrobridge_hl7v2::mllp::listener::{self, Timeouts};
use ferrobridge_hl7v2::parse::Message;
use fhirconnect::engine::origin::MessageType;
use tokio::net::TcpListener;

use crate::audit::AccessLog;
use crate::config::Hl7v2Settings;
use crate::config::hl7v2::Sender;
use crate::facade::Facade;
use crate::hl7v2::plain::Lane;
use crate::sources::Routes;
use crate::sources::document::{Document, Mllp, Route};
use crate::sources::unitless::UnitlessTests;
use ferrohealth_usage_report::window::Window;

/// The face: what one frame's answer is built from.
#[derive(Debug, Clone)]
pub struct Face {
    /// The facade whose ingest service the messages enter.
    facade: Arc<Facade>,
    /// The directory of the maps, with the messages each one served.
    directory: Arc<directory::Directory>,
    /// The terminology server the table maps are translated on, with the
    /// assigning authorities it resolved.
    terminology: Option<ferrobridge_hl7v2::map::terminology::Terminology>,
    /// Where each message's MLLP source is found.
    routes: Arc<dyn Routes>,
    /// The listener this face answers on.
    lane: Lane,
    /// The usage report's window each message and acknowledgment is counted
    /// in.
    usage: Arc<Window>,
    /// The traffic record each acknowledged message is counted in.
    traffic: Arc<crate::traffic::Traffic>,
    /// The message record each acknowledged message is counted in by type.
    messages: Arc<messages::Messages>,
    /// The failures queue each message answered `AE` or `AR` enters, when
    /// the bridge keeps one.
    failures: Option<Arc<crate::failures::queue::Queue>>,
    /// The access-record lane each committed message is recorded through,
    /// with the address the face listens at.
    access_log: Option<(Arc<AccessLog>, SocketAddr)>,
    /// The inbound intake an ADT patient trigger's patient is stored in.
    inbox: Option<crate::inbound::store::InboxStore>,
    /// How long a message waits for the registration of its patient.
    registration_wait: Duration,
    /// How long a message waits for the ones about the same document, vaccinations or
    /// allergies.
    order_wait: Duration,
    /// The face's switch in the `general` register, when the bridge keeps
    /// one.
    switches: Option<crate::settings::general::Switches>,
    /// The table maps the terminology server holds, asked for before the
    /// first message is read.
    tables: Option<tables::Tables>,
    /// Where the tests that came without a unit are kept, when the bridge
    /// keeps the sources.
    unitless: Option<UnitlessTests>,
}

impl Sender {
    /// Returns whether MSH-4 of `message` names this facility.
    #[must_use]
    pub fn names(&self, message: &Message) -> bool {
        let facility = message
            .header()
            .and_then(|header| header.field(4))
            .and_then(|field| field.repetitions().first());
        let component = |position: usize| {
            facility
                .and_then(|facility| facility.component(position))
                .and_then(|component| component.subcomponent(1))
        };
        match self {
            Self::Namespace(namespace) => component(1) == Some(namespace.as_str()),
            Self::Universal { id, kind } => {
                component(2) == Some(id.as_str()) && component(3) == Some(kind.as_str())
            }
        }
    }
}

/// Returns the namespace id MSH-4 of `message` names, HD.1, when it names one.
fn sending_facility(message: &Message) -> Option<&str> {
    message
        .header()
        .and_then(|header| header.field(4))
        .and_then(|field| field.repetitions().first())
        .and_then(|facility| facility.component(1))
        .and_then(|component| component.subcomponent(1))
}

/// Returns MSH-3 and MSH-4 of the message `bytes` holds, each as a route
/// names it: its namespace id, or `^<universal id>^<type>` (HL7 v2.5.1
/// chapter 2, `HD` data type); `None` when no header reads.
///
/// The route is read before the message is decoded, since the source names
/// the character set an empty MSH-18 is read in; MSH-3 and MSH-4 are read as
/// ASCII.
#[must_use]
pub fn route_of(bytes: &[u8]) -> Option<(String, String)> {
    let text = String::from_utf8_lossy(bytes);
    let segment = text
        .split(['\r', '\n'])
        .find(|segment| segment.starts_with("MSH"))?;
    let mut characters = segment.chars().skip(3);
    let field = characters.next()?;
    let component = characters.next()?;
    let fields: Vec<&str> = segment.split(field).collect();
    let hd = |value: &str| {
        let first = value.split('~').next().unwrap_or_default();
        let parts: Vec<&str> = first.split(component).collect();
        match parts.first() {
            Some(namespace) if !namespace.is_empty() => (*namespace).to_owned(),
            _ => format!(
                "^{}^{}",
                parts.get(1).copied().unwrap_or_default(),
                parts.get(2).copied().unwrap_or_default()
            ),
        }
    };
    Some((hd(fields.get(2)?), hd(fields.get(3)?)))
}

/// What a message is routed to: its source's MLLP document and the route
/// that names its sender.
#[derive(Debug, Clone)]
struct Routed {
    /// The source.
    source: Arc<crate::sources::Source>,
    /// The route of the sender.
    route: Route,
}

impl Routed {
    /// Returns the source's MLLP document.
    fn mllp(&self) -> &Mllp {
        match &self.source.parsed {
            Document::Mllp(mllp) => mllp,
            Document::Webhook(_) | Document::FhirSubscription(_) => &EMPTY,
        }
    }
}

/// Returns MSH-9.1 and MSH-9.2 of `inbound` as its message type, or its
/// structure's name when the parse let MSH-9 through empty.
fn message_type_of(inbound: &Inbound) -> Option<MessageType> {
    let message = inbound.parsed().message();
    let type_code = [message.message_type(1), message.message_type(2)]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<&str>>()
        .join("^");
    // NOTE: no specification governs this: our own design; MSH-9 is
    // required, so a type the parse let through empty is named by the structure.
    MessageType::new(type_code)
        .or_else(|_| MessageType::new(inbound.parsed().structure_name()))
        .ok()
}

/// The document of a source no route takes, which no message reaches.
static EMPTY: std::sync::LazyLock<Mllp> = std::sync::LazyLock::new(Mllp::default);

impl Face {
    /// Returns the face over `facade` and `terminology` routing each message
    /// through `routes`, running the v2-to-FHIR maps with FerroBRIDGE's
    /// corrections ([`Maps::corrected`]).
    #[must_use]
    pub fn new(
        facade: Arc<Facade>,
        terminology: Option<ferrobridge_hl7v2::map::terminology::Terminology>,
        routes: Arc<dyn Routes>,
    ) -> Self {
        let directory = Arc::new(directory::Directory::new(
            Maps::corrected(),
            jiff::Timestamp::now(),
        ));
        Self {
            facade,
            directory,
            terminology,
            routes,
            lane: Lane::Tls,
            usage: Arc::new(crate::usage_report::window()),
            traffic: Arc::new(crate::traffic::Traffic::new(jiff::tz::TimeZone::UTC)),
            messages: Arc::default(),
            failures: None,
            access_log: None,
            inbox: None,
            registration_wait: Duration::ZERO,
            order_wait: correction::stored::ORDER_WAIT,
            switches: None,
            tables: None,
            unitless: None,
        }
    }

    /// Returns the face that takes no message while `switches` switch it
    /// off, when the bridge keeps the register.
    #[must_use]
    pub fn with_switches(mut self, switches: Option<crate::settings::general::Switches>) -> Self {
        self.switches = switches;
        self
    }

    /// Returns the face that reads a message only once the terminology server
    /// has said which of `tables` it holds.
    #[must_use]
    pub fn with_tables(mut self, tables: tables::Tables) -> Self {
        self.tables = Some(tables);
        self
    }

    /// Returns the face that keeps the tests its sources send a number of
    /// without a unit in `tests`.
    #[must_use]
    pub fn with_unitless_tests(mut self, tests: Option<UnitlessTests>) -> Self {
        self.unitless = tests;
        self
    }

    /// Returns the face storing each ADT patient trigger's patient in
    /// `inbox`, the inbound intake's rows, when the intake runs.
    #[must_use]
    pub fn with_inbox(mut self, inbox: Option<crate::inbound::store::InboxStore>) -> Self {
        self.inbox = inbox;
        self
    }

    /// Returns the face whose messages wait at most `bound` for a registration
    /// of their patient that is on its way.
    #[must_use]
    pub const fn with_registration_wait(mut self, bound: Duration) -> Self {
        self.registration_wait = bound;
        self
    }

    /// Returns the face whose messages wait at most `bound` for the ones about the same
    /// document, or the vaccinations or allergies of the same patient, in place of ten
    /// seconds.
    #[must_use]
    pub const fn with_order_wait(mut self, bound: Duration) -> Self {
        self.order_wait = bound;
        self
    }

    /// Returns the directory of the face's maps, with the messages each one
    /// served.
    #[must_use]
    pub const fn directory(&self) -> &Arc<directory::Directory> {
        &self.directory
    }

    /// Returns the face counting its messages in `usage`, the window the
    /// server's usage report takes.
    #[must_use]
    pub fn with_usage(mut self, usage: Arc<Window>) -> Self {
        self.usage = usage;
        self
    }

    /// Returns the face counting each acknowledged message in `traffic`.
    #[must_use]
    pub fn with_traffic(mut self, traffic: Arc<crate::traffic::Traffic>) -> Self {
        self.traffic = traffic;
        self
    }

    /// Returns the face counting each acknowledged message by type in
    /// `messages`.
    #[must_use]
    pub fn with_messages(mut self, messages: Arc<messages::Messages>) -> Self {
        self.messages = messages;
        self
    }

    /// Returns the face keeping each message it answers `AE` or `AR` in the
    /// failures `queue`, when there is one.
    #[must_use]
    pub fn with_failures(mut self, queue: Option<Arc<crate::failures::queue::Queue>>) -> Self {
        self.failures = queue;
        self
    }

    /// Returns the face recording each message it commits through `log`, when
    /// one is on, naming `listen` as the address the messages arrive at.
    #[must_use]
    pub fn with_access_log(mut self, log: Option<Arc<AccessLog>>, listen: SocketAddr) -> Self {
        self.access_log = log.map(|log| (log, listen));
        self
    }
}

/// Whether the MLLP listener is accepting, for the readiness probe.
#[derive(Debug, Clone, Default)]
pub struct Listening(Arc<AtomicBool>);

impl Listening {
    /// Returns whether the listener is accepting.
    #[must_use]
    pub fn is_up(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    /// Records whether the listener is accepting.
    pub(crate) fn set(&self, up: bool) {
        self.0.store(up, Ordering::Release);
    }
}

/// How the MLLP listener runs.
#[derive(Debug, Clone)]
pub struct Listener {
    /// The frame codec, with its ceiling.
    pub codec: Codec,
    /// The TLS the listener serves, requiring a client certificate; `None`
    /// when every sender is plain.
    pub tls: Option<crate::config::hl7v2::Tls>,
    /// How long a connection and a frame may wait on the peer.
    pub timeouts: Timeouts,
    /// The permits an open connection holds, one semaphore that every clone
    /// of this listener shares, so the TLS and the plain listener are
    /// bounded together.
    pub connections: Arc<tokio::sync::Semaphore>,
    /// How long the drain may take after the stop signal.
    pub drain: Duration,
}

impl Listener {
    /// Returns the listener `settings` describe, draining within `drain`.
    #[must_use]
    pub fn of(settings: &Hl7v2Settings, drain: Duration) -> Self {
        Self {
            codec: Codec::new(settings.frame_limit),
            tls: settings.tls.clone(),
            timeouts: settings.timeouts,
            connections: Arc::new(tokio::sync::Semaphore::new(settings.max_connections.get())),
            drain,
        }
    }
}

/// Serves `face` on an already-bound listener, over TLS or plain as its
/// [`Lane`] says, until `shutdown` completes,
/// then lets every connection finish the message it is answering within the
/// drain.
///
/// A message in flight when the signal arrives is mapped, committed and
/// acknowledged; a connection still open when the drain elapses is dropped,
/// as the HTTP server's are ([`crate::serve_until`]). `listening` reads up
/// from the first accept until the signal.
///
/// # Errors
///
/// Returns an `InvalidInput` error for a face on the TLS lane whose
/// listener has no TLS.
pub async fn serve_until<F>(
    socket: TcpListener,
    face: Arc<Face>,
    listener: Listener,
    listening: Listening,
    shutdown: F,
) -> std::io::Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    let tls = match face.lane() {
        Lane::Tls => Some(listener.tls.clone().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "the TLS listener has no TLS configured",
            )
        })?),
        Lane::Plain => None,
    };
    let signalled = Arc::new(tokio::sync::Notify::new());
    let inner = Arc::clone(&signalled);
    let flag = listening.clone();
    listening.set(true);
    let stopping = async move {
        shutdown.await;
        flag.set(false);
        inner.notify_one();
    };
    let server: std::pin::Pin<Box<dyn Future<Output = ()> + Send>> = match tls {
        Some(tls) => Box::pin(listener::serve_tls(
            socket,
            move || tls.acceptor(),
            face,
            listener.codec,
            listener.timeouts,
            listener.connections,
            stopping,
        )),
        None => Box::pin(listener::serve_with(
            socket,
            face,
            listener.codec,
            listener.timeouts,
            listener.connections,
            stopping,
        )),
    };
    let mut server = std::pin::pin!(server);
    let ended = tokio::select! {
        () = &mut server => true,
        () = signalled.notified() => false,
    };
    if ended {
        listening.set(false);
        return Ok(());
    }
    if tokio::time::timeout(listener.drain, server).await.is_ok() {
        return Ok(());
    }
    tracing::warn!(
        drain_ms = listener.drain.as_millis(),
        "the MLLP drain did not finish in time; the remaining connections are dropped"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::route_of;

    #[test]
    fn a_route_reads_msh_3_and_msh_4_by_namespace_id_or_universal_id() {
        let message = b"MSH|^~\\&|MONITOR|WARD-1|EHR|SOUTH|20260925120000+0200||ORU^R01^ORU_R01|MSG-1|P|2.5.1\r";
        assert_eq!(
            Some((String::from("MONITOR"), String::from("WARD-1"))),
            route_of(message)
        );
        let universal =
            b"MSH|^~\\&|^1.2.3^ISO|^4.5.6^ISO|EHR|SOUTH|20260925120000||ORU^R01|MSG-2|P|2.5.1\r";
        assert_eq!(
            Some((String::from("^1.2.3^ISO"), String::from("^4.5.6^ISO"))),
            route_of(universal)
        );
        assert_eq!(None, route_of(b"PID|1"));
    }
}
