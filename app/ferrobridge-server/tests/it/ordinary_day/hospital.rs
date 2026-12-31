// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The hospital of the ordinary day: the CDR, the patient index and the
//! terminology server beside the bridge, with the configurations
//! `compose.quickstart.yaml` writes, and the addresses of the test in place of
//! its own.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::collections::BTreeMap;
use std::error::Error;
use std::path::Path;
use std::time::Duration;

use ferrobridge_server::boot::serve_settings;
use ferrobridge_server::config::{Config, Process};
use ferrobridge_server::retry::Backoff;
use ferrobridge_testkit::{containers, ferropix, oidc::Provider};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

use super::{Case, Outcome, record};
use crate::inbound::intake::{SECRET, signature};

/// The quickstart, whose configurations the hospital runs with.
const QUICKSTART: &str = include_str!("../../../../../compose.quickstart.yaml");

/// The bridge's usage report, off in a test.
const USAGE_REPORT_OFF: &str = "[usage_report]\nenabled = false\n\n";

/// The messages of the cases.
const MESSAGES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/it/ordinary_day/messages"
);

/// The name the hospital writes in its patient numbers, as a site registers it
/// on its terminology server.
const NAMING: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/it/ordinary_day/naming");

/// The domain of the patient numbers.
pub(super) const PATIENTS: &str = "urn:oid:2.999.1.1";

/// The bridge's client at the token issuer, and its secret.
const CLIENT: (&str, &str) = ("ferrobridge", "quickstart");

/// How long anything awaited may take.
pub(super) const WAIT: Duration = Duration::from_secs(120);

/// How long a change of a person may take to reach the patient index.
const PERSON: Duration = Duration::from_secs(20);

/// How often it is asked for.
pub(super) const PAUSE: Duration = Duration::from_millis(200);

/// The bridge at work, seen from outside it.
pub(super) struct Hospital {
    /// The client of every question.
    http: reqwest::Client,
    /// The openEHR base of the CDR.
    cdr: String,
    /// The FHIR base of the patient index.
    pix: String,
    /// The token endpoint.
    token: String,
    /// The bridge's origin.
    bridge: String,
    /// Where the bridge takes messages.
    mllp: String,
    /// How the bridge reaches the CDR.
    pub(super) client: ferrobridge_server::cdr::config::CdrConfig,
    /// The patient index as the bridge reaches it.
    pub(super) index: std::sync::Arc<ferrobridge_server::identity_source::IdentitySource>,
    /// The record of each patient known so far, by number.
    records: BTreeMap<String, String>,
}

/// Starts the products, serves the bridge over them and runs `day`.
pub(super) async fn open(
    day: impl AsyncFnOnce(&mut Hospital) -> Result<(), Box<dyn Error>>,
) -> Result<(), Box<dyn Error>> {
    open_as("local", day).await
}

/// Starts the products, the patient index holding the numbers as `kind`, and runs `day`.
pub(super) async fn open_as(
    kind: &str,
    day: impl AsyncFnOnce(&mut Hospital) -> Result<(), Box<dyn Error>>,
) -> Result<(), Box<dyn Error>> {
    let cdr = containers::cdr().await?;
    let state = containers::postgres().await?;
    let term =
        containers::terminology(&[(NAMING, "/data/hospital")], &[containers::CARRIED_V2]).await?;
    let provider = Provider::start().await?;
    provider.publish_metadata().await;
    let origin = ferropix::origin_on(free_port()?);
    let port = origin.rsplit(':').next().ok_or("a port")?.parse()?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let bridge = format!("http://{}", listener.local_addr()?);
    let audience = format!("{origin}/fhir");
    provider
        .issue_client_credentials(&[CLIENT], &[audience.as_str()])
        .await;
    let issuer = provider.issuer();
    let index = replaced(
        &quickstart("ferropix-toml")?,
        &[
            ("http://localhost:8070", &origin),
            ("http://localhost:8180/quickstart", &issuer),
            ("kind = \"local\"", &format!("kind = {kind:?}")),
            // The harness writes the table of the database itself. A data steward answers over the
            // operator API.
            (
                "[db]\nurl_file = \"/run/ferropix/db-url\"\ndata_key_file = \"/run/ferropix/data-key\"\n",
                "[operator]\nenabled = true\n",
            ),
        ],
    )?;
    let pix = ferropix::start(port, &index).await?;
    let mllp = format!("127.0.0.1:{}", free_port()?);
    let text = replaced(
        &quickstart("ferrobridge-toml")?,
        &[
            (
                "http://localhost:8081/ferroehr/rest/openehr/v1",
                cdr.base_url(),
            ),
            ("http://localhost:8083", term.origin()),
            ("http://localhost:8070", &origin),
            ("http://localhost:8180/quickstart", &issuer),
            ("http://localhost:8080", &bridge),
            ("127.0.0.1:2576", &mllp),
            (
                "url_file = \"/run/state/url\"",
                &format!("url = {:?}", state.url()),
            ),
            (
                "lookup_key_file = \"/run/state/lookup_key\"",
                &format!("lookup_key = {:?}", key('A')),
            ),
            (
                "key_file = \"/run/state/seal_key\"",
                &format!("key = {:?}", key('B')),
            ),
            (
                "key_file = \"/run/state/numbers_key\"",
                &format!("key = {:?}", key('C')),
            ),
        ],
    )?;
    let secrets = tempfile::tempdir()?;
    let text = with_secrets(&text, secrets.path())?;
    let settings = Config::from_sources(Some(&text), &BTreeMap::new())?.resolve(Process::Server)?;
    let mut hospital = Hospital {
        http: reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()?,
        cdr: cdr.base_url().to_owned(),
        pix: pix.fhir_base(),
        token: provider.token_endpoint(),
        bridge,
        mllp,
        client: settings.cdr.clone().ok_or("a CDR")?,
        index: settings.identity_source.clone().ok_or("an index")?,
        records: BTreeMap::new(),
    };
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let serving = Box::pin(serve_settings(
        &settings,
        move || async move { Ok(listener) },
        Backoff::default(),
        async move {
            let _closed = stopped.await.is_err();
        },
    ));
    let working = async {
        let worked = async {
            hospital.starts().await?;
            day(&mut hospital).await
        }
        .await;
        drop(stop);
        worked
    };
    let (served, worked) = tokio::join!(serving, working);
    let served = served.map_err(|error| format!("{error:#}"));
    worked.map_err(|error| format!("{error}\nthe bridge: {served:?}"))?;
    served?;
    Ok(())
}

impl Hospital {
    /// Waits for the bridge and names the hospital as a sender, with what a
    /// site says of itself: its time zone, whose numbers have no authority and what
    /// its senders call a PDF.
    async fn starts(&mut self) -> Result<(), Box<dyn Error>> {
        let ready = format!("{}/health/readiness", self.bridge);
        let deadline = tokio::time::Instant::now() + WAIT;
        while !matches!(self.http.get(&ready).send().await, Ok(answer) if answer.status().is_success())
        {
            if tokio::time::Instant::now() >= deadline {
                return Err("the bridge is not ready".into());
            }
            tokio::time::sleep(PAUSE).await;
        }
        let route = |application: &str| {
            json!({"sending_application": application, "sending_facility": "EXAMPLE",
                "source_cidrs": ["127.0.0.1/32"]})
        };
        let source = json!({
            "routes": [route("ADT"), route("LAB"), route("DOC"), route("VAX")],
            "patient_domains": [PATIENTS],
            "patient_number_system": PATIENTS,
            "facility_identifier_issuer": "urn:oid:2.999.7.1",
            "time_zone": "Europe/Amsterdam",
            "media_types": {"AP^PDF": "application/pdf"},
        });
        self.source("mllp", source).await?;
        // A sender repeats what is answered AR, as while the tables are read.
        let first = "PID|1||4700001^^^&2.999.1.1&ISO^PI||Eerste^Persoon||19700101|F";
        loop {
            let ack = self.registered(first, "").await?;
            if ack.contains("\rMSA|AA|") {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(format!("no first registration is taken: {ack}").into());
            }
            tokio::time::sleep(PAUSE).await;
        }
        let known = self.new_record().await?.ok_or("the first record")?;
        self.records.insert(String::from("4700001"), known);
        Ok(())
    }

    /// Creates the source of `kind` that `document` describes, and returns its id.
    pub(super) async fn source(
        &self,
        kind: &str,
        document: Value,
    ) -> Result<String, Box<dyn Error>> {
        let named = self
            .http
            .post(format!("{}/operator/sources", self.bridge))
            .basic_auth("demo", Some("demo"))
            .header("Ferrobridge-Reason", "the hospital of the ordinary day")
            .json(
                &json!({"name": format!("example-{kind}"), "kind": kind, "enabled": true,
                "document": document}),
            )
            .send()
            .await?;
        let status = named.status();
        let body = named.text().await?;
        if status != reqwest::StatusCode::CREATED {
            return Err(format!("the {kind} source is answered {status}: {body}").into());
        }
        let source: Value = serde_json::from_str(&body)?;
        Ok(source["id"]
            .as_str()
            .ok_or("the id of the source")?
            .to_owned())
    }

    /// Returns what the operator API answers to a `GET` of `path`.
    pub(super) async fn operator(&self, path: &str) -> Result<Value, Box<dyn Error>> {
        let request = self.http.get(format!("{}/operator/{path}", self.bridge));
        let answered = request.basic_auth("demo", Some("demo")).send().await?;
        Ok(answered.error_for_status()?.json().await?)
    }

    /// Sends the decision `body` to the operator API's `path`.
    pub(super) async fn settled(&self, path: &str, body: &Value) -> Result<(), Box<dyn Error>> {
        let request = self.http.post(format!("{}/operator/{path}", self.bridge));
        let request = request.basic_auth("demo", Some("demo")).json(body);
        request.send().await?.error_for_status()?;
        Ok(())
    }

    /// Sends the notification `body` to the webhook source, signed under its secret.
    pub(super) async fn notified(&self, body: Vec<u8>) -> Result<(), Box<dyn Error>> {
        let sent = self
            .http
            .post(format!("{}/inbound/example-webhook", self.bridge))
            .header("Content-Type", "application/json")
            .header("X-Signature-SHA512", signature(&body))
            .body(body);
        sent.send().await?.error_for_status()?;
        Ok(())
    }

    /// Sends the message of `case`, after its patient is registered, and
    /// returns what came of it and the texts of its `ERR` segments.
    pub(super) async fn sent(&mut self, case: &Case) -> Result<(Outcome, String), Box<dyn Error>> {
        let path = Path::new(MESSAGES).join(format!("{}.hl7", case.name));
        let message = std::fs::read_to_string(path)?;
        let segment = |id: &str| message.lines().find(|line| line.starts_with(id));
        let pid = segment("PID|").ok_or("a patient")?;
        let header = segment("MSH|").ok_or("a header")?;
        let set = header.split('|').nth(17).unwrap_or_default();
        let number = pid
            .split('|')
            .nth(3)
            .and_then(|numbers| numbers.split('^').next())
            .ok_or("a patient number")?;
        if !header.contains("|ADT^") && !self.records.contains_key(number) {
            // One that is refused leaves the patient without a record, as the case then says.
            let ack = self.registered(pid, set).await?;
            if ack.contains("\rMSA|AA|") {
                let record = self.new_record().await?.ok_or("no record of the patient")?;
                self.records.insert(number.to_owned(), record);
            }
        }
        let ack = self.exchange(&encoded(&message, set)).await?;
        if !self.records.contains_key(number)
            && let Some(record) = self.new_record().await?
        {
            self.records.insert(number.to_owned(), record);
        }
        let lines = match self.records.get(number) {
            Some(record) => self.lines(record).await?,
            None => vec![String::from("no record")],
        };
        let person = if case.person.is_empty() {
            String::new()
        } else {
            self.person(pid, case.person).await?
        };
        let (answer, told) = answered(&ack);
        let mut lines = lines;
        lines.sort();
        let outcome = Outcome {
            answer,
            record: lines,
            person,
        };
        Ok((outcome, told))
    }

    /// Registers the patient of `pid` with an `A28` in the character set `set`.
    async fn registered(&self, pid: &str, set: &str) -> Result<String, Box<dyn Error>> {
        let id = pid.split(['|', '^']).nth(3).unwrap_or_default();
        let message = format!(
            "MSH|^~\\&|ADT|EXAMPLE|EHR|EXAMPLE|20261130120000||ADT^A28^ADT_A05|REG-{id}|P|2.5.1||||||{set}\nEVN||20261130120000\n{pid}\nPV1|1|N\n"
        );
        self.exchange(&encoded(&message, set)).await
    }

    /// Sends `message` in one MLLP frame and returns the answer.
    pub(super) async fn exchange(&self, message: &[u8]) -> Result<String, Box<dyn Error>> {
        let mut stream = TcpStream::connect(&self.mllp).await?;
        stream
            .write_all(&[&[0x0B], message, &[0x1C, 0x0D]].concat())
            .await?;
        let mut answer = Vec::new();
        while !answer.ends_with(&[0x1C, 0x0D]) {
            let read = tokio::time::timeout(WAIT, stream.read_buf(&mut answer)).await??;
            if read == 0 {
                return Err("the connection closed without an answer".into());
            }
        }
        Ok(String::from_utf8_lossy(&answer).into_owned())
    }

    /// Returns the rows of `query`.
    pub(super) async fn rows(&self, query: &str) -> Result<Vec<Value>, Box<dyn Error>> {
        let answered = self
            .http
            .post(format!("{}/query/aql", self.cdr))
            .json(&json!({ "q": query }))
            .send()
            .await?;
        let status = answered.status();
        let body: Value = answered.json().await?;
        if !status.is_success() {
            return Err(format!("the query is answered {status}: {body}").into());
        }
        Ok(body["rows"].as_array().ok_or("rows")?.clone())
    }

    /// Waits for a record no patient so far has, `None` when none appears.
    async fn new_record(&self) -> Result<Option<String>, Box<dyn Error>> {
        let deadline = tokio::time::Instant::now() + PERSON;
        loop {
            let rows = self.rows("SELECT e/ehr_id/value FROM EHR e").await?;
            let new = rows
                .iter()
                .filter_map(|row| row[0].as_str())
                .find(|id| !self.records.values().any(|known| known == id));
            if let Some(new) = new {
                return Ok(Some(new.to_owned()));
            }
            if tokio::time::Instant::now() >= deadline {
                return Ok(None);
            }
            tokio::time::sleep(PAUSE).await;
        }
    }

    /// Returns what the record `ehr` holds.
    async fn lines(&self, ehr: &str) -> Result<Vec<String>, Box<dyn Error>> {
        let query =
            format!("SELECT c FROM EHR e CONTAINS COMPOSITION c WHERE e/ehr_id/value = '{ehr}'");
        let rows = self.rows(&query).await?;
        Ok(rows.iter().flat_map(|row| record::lines(&row[0])).collect())
    }

    /// Returns the person of `pid` as the patient index has them, once it is
    /// `expected` or the time to become so is over.
    pub(super) async fn person(&self, pid: &str, expected: &str) -> Result<String, Box<dyn Error>> {
        self.person_within(pid, expected, PERSON).await
    }

    /// Returns the person of `number` as the patient index has them now.
    pub(super) async fn now(&self, number: &str) -> Result<String, Box<dyn Error>> {
        let pid = format!("PID|1||{number}^^^&2.999.1.1&ISO^PI");
        self.person_within(&pid, "", Duration::ZERO).await
    }

    /// Returns every record of the CDR with its lines.
    pub(super) async fn everything(&self) -> Result<BTreeMap<String, Vec<String>>, Box<dyn Error>> {
        let mut all = BTreeMap::new();
        for row in self.rows("SELECT e/ehr_id/value FROM EHR e").await? {
            let id = row[0].as_str().ok_or("an id")?;
            all.insert(id.to_owned(), self.lines(id).await?);
        }
        Ok(all)
    }

    /// Returns the open entries of the failures queue.
    pub(super) async fn queue(&self) -> Result<String, Box<dyn Error>> {
        let answered = self
            .http
            .get(format!("{}/operator/failures?limit=200", self.bridge))
            .basic_auth("demo", Some("demo"))
            .send()
            .await?;
        Ok(answered.text().await?)
    }

    /// Returns a token of the bridge for the patient index, which grants `scope`.
    async fn granted(&self, scope: &str) -> Result<String, Box<dyn Error>> {
        let token: Value = self
            .http
            .post(&self.token)
            .basic_auth(CLIENT.0, Some(CLIENT.1))
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(format!("grant_type=client_credentials&scope={scope}"))
            .send()
            .await?
            .json()
            .await?;
        Ok(token["access_token"].as_str().ok_or("a token")?.to_owned())
    }

    /// Returns what the patient index answers a data steward at `path` of its operator API, who
    /// sends `body` when there is one.
    pub(super) async fn steward(
        &self,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, Box<dyn Error>> {
        let origin = self.pix.strip_suffix("/fhir").ok_or("the FHIR base")?;
        let at = format!("{origin}/operator/{path}");
        let request = match body {
            Some(body) => self.http.post(at).json(body),
            None => self.http.get(at),
        };
        let token = self.granted("__ferropix.steward").await?;
        let answered = request.bearer_auth(token).send().await?;
        let status = answered.status();
        let text = answered.text().await?;
        if !status.is_success() {
            return Err(format!("{path} is answered {status}: {text}").into());
        }
        Ok(serde_json::from_str(&text)?)
    }

    /// Returns the person of `pid` once it is `expected` or `patience` is over.
    async fn person_within(
        &self,
        pid: &str,
        expected: &str,
        patience: Duration,
    ) -> Result<String, Box<dyn Error>> {
        let number = pid
            .split(['|', '~'])
            .find(|number| number.contains("2.999.1.1"))
            .and_then(|number| number.split('^').next())
            .ok_or("a number of the hospital")?;
        let token = self.granted("system%2FPatient.rs").await?;
        let deadline = tokio::time::Instant::now() + patience;
        loop {
            let answered = self
                .http
                .get(format!(
                    "{}/Patient?identifier={PATIENTS}%7C{number}",
                    self.pix
                ))
                .bearer_auth(&token)
                .header("Accept", "application/fhir+json")
                .send()
                .await?;
            let status = answered.status();
            let body: Value = answered.json().await?;
            let found = if status.is_success() {
                shown(&body)
            } else {
                format!("the index answers {status}: {body}")
            };
            if found == expected || tokio::time::Instant::now() >= deadline {
                return Ok(found);
            }
            tokio::time::sleep(PAUSE).await;
        }
    }
}

/// Returns `text` as the configuration of a bridge that reports no usage and reads the secret of a
/// webhook source in `dir`, where this writes it.
fn with_secrets(text: &str, dir: &Path) -> Result<String, Box<dyn Error>> {
    std::fs::write(dir.join("webhook-key"), SECRET)?;
    let dir = dir.to_str().ok_or("a path in UTF-8")?;
    Ok(format!(
        "{USAGE_REPORT_OFF}[secrets]\ndir = {dir:?}\n\n{text}"
    ))
}

/// Returns each person of a search as their name, birth date and sex.
fn shown(found: &Value) -> String {
    let word = |value: &Value| value.as_str().unwrap_or("?").to_owned();
    let entries = found["entry"].as_array().into_iter().flatten();
    let people: Vec<String> = entries
        .map(|entry| &entry["resource"])
        .filter(|resource| resource["resourceType"] == "Patient")
        .map(|person| {
            let name = &person["name"][0];
            let mut words: Vec<String> = name["given"]
                .as_array()
                .into_iter()
                .flatten()
                .map(word)
                .collect();
            words.push(word(&name["family"]));
            words.push(word(&person["birthDate"]));
            words.push(word(&person["gender"]));
            words.join(" ")
        })
        .collect();
    people.join(" and ")
}

/// Returns the code of `ack` with the severity and place of each `ERR`, and the
/// texts of them.
pub(super) fn answered(ack: &str) -> (String, String) {
    let field =
        |segment: &str, at: usize| segment.split('|').nth(at).unwrap_or_default().to_owned();
    let segments = |id: &str| {
        ack.split('\r')
            .map(|segment| segment.trim_start_matches('\u{b}'))
            .filter(|segment| segment.starts_with(id))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let code = segments("MSA|")
        .first()
        .map_or_else(|| String::from("no answer"), |msa| field(msa, 1));
    let errors = segments("ERR|");
    let mut places: Vec<String> = errors
        .iter()
        .flat_map(|error| {
            let severity = field(error, 4);
            field(error, 2)
                .split('~')
                .map(|at| format!("{severity}@{}", place(at)))
                .collect::<Vec<_>>()
        })
        .collect();
    places.sort();
    places.dedup();
    let told: Vec<String> = errors.iter().map(|error| field(error, 8)).collect();
    places.insert(0, code);
    (places.join(" "), told.join("\n"))
}

/// Returns an `ERL` as its segment, its number when it is not the first, and
/// its field.
fn place(at: &str) -> String {
    let mut parts = at.split('^');
    let segment = parts.next().unwrap_or_default();
    let number = parts.next().unwrap_or_default();
    let field = parts.next().unwrap_or_default();
    let number = if matches!(number, "" | "1") {
        String::new()
    } else {
        format!("[{number}]")
    };
    let field = if field.is_empty() {
        String::new()
    } else {
        format!("-{field}")
    };
    format!("{segment}{number}{field}")
}

/// Returns `message` as it goes over the wire, in the character set `set`
/// (HL7 table 0211), with a carriage return after each segment. One message
/// ends its segments as a text file of Windows does, as some senders do.
fn encoded(message: &str, set: &str) -> Vec<u8> {
    let end = if message.contains("|OD-LAB-34|") {
        "\r\n"
    } else {
        "\r"
    };
    let text = message.replace('\n', end);
    if set == "8859/1" {
        // NOTE: ISO/IEC 8859-1 numbers its characters as Unicode's first 256.
        text.chars()
            .map(|character| u8::try_from(u32::from(character)).unwrap_or(b'?'))
            .collect()
    } else {
        text.into_bytes()
    }
}

/// Returns the content the quickstart writes for its configuration `name`.
fn quickstart(name: &str) -> Result<String, Box<dyn Error>> {
    let (_, rest) = QUICKSTART
        .split_once(&format!("\n  {name}:\n    content: |\n"))
        .ok_or_else(|| format!("the quickstart writes no {name}"))?;
    let block: Vec<&str> = rest
        .lines()
        .take_while(|line| line.is_empty() || line.starts_with("      "))
        .map(|line| line.strip_prefix("      ").unwrap_or(line))
        .collect();
    // Compose reads `$$` as one dollar sign.
    Ok(format!("{}\n", block.join("\n").replace("$$", "$")))
}

/// Returns `text` with each pair of `changes` applied, every one of which has to
/// find its place.
fn replaced(text: &str, changes: &[(&str, &str)]) -> Result<String, Box<dyn Error>> {
    changes
        .iter()
        .try_fold(text.to_owned(), |text, (from, to)| {
            if !text.contains(from) {
                return Err(format!("the quickstart no longer writes {from}").into());
            }
            Ok(text.replace(from, to))
        })
}

/// Returns a port nothing listens on.
fn free_port() -> std::io::Result<u16> {
    Ok(std::net::TcpListener::bind("127.0.0.1:0")?
        .local_addr()?
        .port())
}

/// Returns a key of 32 times `letter`, made for the test.
fn key(letter: char) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(letter.to_string().repeat(32))
}
