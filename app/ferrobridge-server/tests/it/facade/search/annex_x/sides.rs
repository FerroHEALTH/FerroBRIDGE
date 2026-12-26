// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The side of a structured body site through a client's hands. Against the
//! reference CDR behind the `FERROBRIDGE_E2E` gate, a diagnosis (#3226) and an
//! operation (#3310) are read, sent back and read again, and the side is there
//! once. The CDR checks each composition against the template. An operation and
//! an implant are held to the same over the stub.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::sync::Arc;

use axum::body::Body;
use ferrobridge_server::facade::Facade;
use ferrobridge_testkit::containers;
use http::Request;
use http::StatusCode;
use http::header;
use serde_json::{Value, json};

use super::super::SUBJECT;
use super::super::get;
use super::super::matches;
use super::super::mount_rows;
use super::Group;
use super::annex_x;
use super::composition_of;
use super::entry_row;
use super::group_named;
use super::groups::group_device_use;
use super::groups::group_procedure;
use super::written::about;
use super::written::shipped_facade;
use crate::facade::Harness;
use crate::facade::app_over;
use crate::facade::call;
use crate::support::PATIENT_SYSTEM;

/// An entry that holds a structured body site.
struct Entry {
    /// The data group it is served as.
    group: &'static str,
    /// Its archetype.
    archetype: &'static str,
    /// The pointer of the items that hold the site.
    items: &'static str,
}

/// A diagnosis.
const DIAGNOSIS: Entry = Entry {
    group: "EHDSCondition",
    archetype: "openEHR-EHR-EVALUATION.problem_diagnosis.v1",
    items: "/data/items",
};

/// An operation.
const OPERATION: Entry = Entry {
    group: "EHDSProcedure",
    archetype: "openEHR-EHR-ACTION.procedure.v1",
    items: "/description/items",
};

/// The archetype of a structured body site.
const SITE: &str = "openEHR-EHR-CLUSTER.anatomical_location.v1";

/// The release of it that CKM published and the template is built against.
const SITE_RELEASE: &str = "openEHR-EHR-CLUSTER.anatomical_location.v1.5.1";

/// An element at `node` named `name` holding `value`.
pub(super) fn element(node: &str, name: &str, value: &Value) -> Value {
    json!({
        "_type": "ELEMENT", "name": { "_type": "DV_TEXT", "value": name },
        "archetype_node_id": node, "value": value
    })
}

/// The wrist on the side `(code, words)` names, its archetype named as `archetype`.
fn wrist(archetype: &str, (code, words): (&str, &str)) -> Value {
    let side = json!({
        "_type": "DV_CODED_TEXT", "value": words,
        "defining_code": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
            "code_string": code
        }
    });
    json!({
        "_type": "CLUSTER", "name": { "_type": "DV_TEXT", "value": "Structured body site" },
        "archetype_node_id": archetype,
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
            "rm_version": "1.1.0"
        },
        "items": [
            element("at0001", "Body site name", &json!({ "_type": "DV_TEXT", "value": "Wrist" })),
            element("at0002", "Laterality", &side)
        ]
    })
}

/// The first entry of `archetype` in `node`.
fn entry_in<'node>(node: &'node mut Value, archetype: &str) -> Option<&'node mut Value> {
    // NOTE: an ADL 2 template's data names the archetype with its full version,
    // `<id>.v2.0.0`, which the major version `<id>.v2` identifies.
    if node["archetype_node_id"]
        .as_str()
        .and_then(|id| id.strip_prefix(archetype))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    {
        return Some(node);
    }
    match node {
        Value::Array(members) => members
            .iter_mut()
            .find_map(|member| entry_in(member, archetype)),
        Value::Object(members) => members
            .values_mut()
            .find_map(|member| entry_in(member, archetype)),
        _ => None,
    }
}

/// Adds the wrist on `side` to the items at `pointer` of the entry of
/// `archetype` in `composition`, as the EHR a clinician works in does.
fn put_on_the_wrist(
    composition: &mut Value,
    archetype: &str,
    pointer: &str,
    side: (&str, &str),
) -> Result<(), Box<dyn Error>> {
    let entry = entry_in(composition, archetype).ok_or("the entry")?;
    // One composition names its archetypes in one form.
    let form = if entry["archetype_node_id"] == archetype {
        SITE
    } else {
        SITE_RELEASE
    };
    entry
        .pointer_mut(pointer)
        .and_then(Value::as_array_mut)
        .ok_or("the items")?
        .push(wrist(form, side));
    Ok(())
}

/// The record of one synthetic patient in the reference CDR.
struct Record {
    /// The facade a client talks to.
    facade: Arc<Facade>,
    /// The CDR's client and the patient's EHR below its base URL.
    http: reqwest::Client,
    ehr: String,
    /// The kind of entry the record holds.
    entry: &'static Entry,
    /// The resource type and the logical id it is served under.
    kind: &'static str,
    id: String,
}

impl Record {
    /// Stores the resource of `entry` about the patient `number` through the
    /// facade.
    async fn of(
        entry: &'static Entry,
        cdr: &containers::Cdr,
        facade: &Arc<Facade>,
        number: &str,
    ) -> Result<Self, Box<dyn Error>> {
        let group = group_named(entry.group)?;
        let mut resource = about(group.resource.clone(), number);
        resource["meta"] = json!({ "profile": [group.profile] });
        let (status, created) = call(
            app_over(facade),
            Request::post(format!("/fhir/{}", group.resource_type))
                .header(header::CONTENT_TYPE, "application/fhir+json")
                .body(Body::from(resource.to_string()))?,
        )
        .await?;
        assert_eq!(StatusCode::CREATED, status, "{created}");
        let http = reqwest::Client::new();
        let base = cdr.base_url().trim_end_matches('/');
        let person = crate::support::pseudonym_of(PATIENT_SYSTEM, number);
        let ehr: Value = http
            .get(format!(
                "{base}/ehr?subject_id={person}&subject_namespace={}",
                crate::support::PSEUDONYM_DOMAIN
            ))
            .header("Accept", "application/json")
            .send()
            .await?
            .json()
            .await?;
        let ehr = ehr["ehr_id"]["value"].as_str().ok_or("the EHR's id")?;
        Ok(Self {
            facade: Arc::clone(facade),
            http,
            ehr: format!("{base}/ehr/{ehr}"),
            entry,
            kind: group.resource_type,
            id: created["id"].as_str().ok_or("an id")?.to_owned(),
        })
    }

    /// Reads the resource as a client does.
    async fn read(&self) -> Result<Value, Box<dyn Error>> {
        let (status, read) = call(
            app_over(&self.facade),
            Request::get(format!("/fhir/{}/{}", self.kind, self.id)).body(Body::empty())?,
        )
        .await?;
        assert_eq!(StatusCode::OK, status, "{read}");
        Ok(read)
    }

    /// Sends `resource` back as a client does.
    async fn send(&self, resource: &Value) -> Result<(), Box<dyn Error>> {
        let (status, body) = call(
            app_over(&self.facade),
            Request::put(format!("/fhir/{}/{}", self.kind, self.id))
                .header(header::CONTENT_TYPE, "application/fhir+json")
                .body(Body::from(resource.to_string()))?,
        )
        .await?;
        assert_eq!(StatusCode::OK, status, "{body}");
        Ok(())
    }

    /// Returns the version and the composition that `resource` was read
    /// from.
    async fn composition(&self, resource: &Value) -> Result<(String, Value), Box<dyn Error>> {
        let version = resource["meta"]["source"]
            .as_str()
            .and_then(|source| source.rsplit_once("/composition/"))
            .map(|(_, version)| version.to_owned())
            .ok_or("the composition's version")?;
        let held = self
            .http
            .get(format!("{}/composition/{version}", self.ehr))
            .header("Accept", "application/json")
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok((version, held))
    }

    /// Adds the wrist on `side` to the entry in the CDR.
    async fn place(&self, side: (&str, &str)) -> Result<(), Box<dyn Error>> {
        let (version, mut held) = self.composition(&self.read().await?).await?;
        put_on_the_wrist(&mut held, self.entry.archetype, self.entry.items, side)?;
        let container = version.split("::").next().ok_or("the container")?;
        let stored = self
            .http
            .put(format!("{}/composition/{container}", self.ehr))
            .header("Content-Type", "application/json")
            .header("If-Match", format!("\"{version}\""))
            .body(held.to_string())
            .send()
            .await?;
        let status = stored.status();
        assert!(status.is_success(), "{status}: {}", stored.text().await?);
        Ok(())
    }
}

#[tokio::test]
async fn a_side_that_is_read_and_sent_back_is_there_once() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let (_pix, facade) = shipped_facade(&cdr).await?;
    for (entry, number, side) in [
        (&DIAGNOSIS, "SYN-SIDE-1", ("at0003", "Left")),
        (&DIAGNOSIS, "SYN-SIDE-2", ("at0004", "Right")),
        (&DIAGNOSIS, "SYN-SIDE-3", ("at0083", "Right and left")),
        (&OPERATION, "SYN-SIDE-4", ("at0003", "Left")),
        (&OPERATION, "SYN-SIDE-5", ("at0004", "Right")),
        (&OPERATION, "SYN-SIDE-6", ("at0083", "Right and left")),
    ] {
        let record = Record::of(entry, &cdr, &facade, number).await?;
        record.place(side).await?;
        let told = json!([{ "text": format!("Wrist, {}", side.1) }]);
        let read = record.read().await?;
        assert_eq!(told, read["bodySite"], "{read}");

        record.send(&read).await?;
        let again = record.read().await?;
        assert_eq!(told, again["bodySite"], "once, and not twice: {again}");

        // A side the client corrects leaves nothing of the old one in the record.
        let mut corrected = again;
        corrected["bodySite"] = json!([{ "text": "Ankle, Left" }]);
        record.send(&corrected).await?;
        let last = record.read().await?;
        assert_eq!(
            json!([{ "text": "Ankle, Left" }]),
            last["bodySite"],
            "{last}"
        );
        let (_, held) = record.composition(&last).await?;
        assert!(
            !held.to_string().contains("Wrist"),
            "the record holds the corrected site alone"
        );
    }
    Ok(())
}

/// The one resource of `group` a search answers over `composition`.
async fn searched(
    harness: &Harness,
    group: &Group,
    composition: &Value,
) -> Result<Value, Box<dyn Error>> {
    mount_rows(&harness.cdr, &[entry_row(composition, group.archetype)?]).await;
    let (status, body) = get(
        harness,
        &format!("{}?patient={SUBJECT}", group.resource_type),
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let found = matches(&body);
    let [held] = found.as_slice() else {
        return Err(format!("{} resources: {body}", found.len()).into());
    };
    Ok(held["resource"].clone())
}

/// The pointer of the items that hold the site in `entry`, whose items are at
/// `items`: a device has its site in its own details.
fn site_items(entry: &Value, items: &str) -> String {
    let details = entry
        .pointer(items)
        .and_then(Value::as_array)
        .and_then(|items| {
            items
                .iter()
                .position(|item| item["archetype_node_id"] == "at0022")
        });
    details.map_or_else(
        || String::from(items),
        |place| format!("{items}/{place}/items"),
    )
}

#[tokio::test]
async fn an_implant_tells_every_site_and_keeps_each_when_it_is_sent_back()
-> Result<(), Box<dyn Error>> {
    let (left, right) = (("at0003", "Left"), ("at0004", "Right"));
    for (simple, sides, told) in [
        (Some("Left hip"), vec![None], "Left hip; Hip"),
        (None, vec![Some(left), Some(right)], "Hip, Left; Hip, Right"),
    ] {
        let mut group = group_device_use();
        if let Some(simple) = simple {
            group.resource["bodySite"] = json!({ "text": simple });
        }
        let harness = annex_x().await?;
        let mut stored = composition_of(&harness, &group);
        let entry = entry_in(&mut stored, group.archetype).ok_or("the entry")?;
        let items = site_items(entry, "/data/items");
        for side in sides {
            put_on_the_wrist(&mut stored, group.archetype, &items, side.unwrap_or(left))?;
            let site = entry_in(&mut stored, group.archetype)
                .and_then(|entry| entry.pointer_mut(&items))
                .and_then(Value::as_array_mut)
                .and_then(|items| items.last_mut())
                .ok_or("the site")?;
            site["items"][0]["value"]["value"] = json!("Hip");
            if side.is_none() {
                site["items"].as_array_mut().ok_or("the parts")?.truncate(1);
            }
        }
        let read = searched(&harness, &group, &stored).await?;
        assert_eq!(json!({ "text": told }), read["bodySite"], "{read}");

        group.resource["bodySite"] = read["bodySite"].clone();
        let harness = annex_x().await?;
        let again = composition_of(&harness, &group);
        let read = searched(&harness, &group, &again).await?;
        assert_eq!(json!({ "text": told }), read["bodySite"], "{read}");
    }
    Ok(())
}

#[tokio::test]
async fn an_operation_and_an_implant_keep_their_side() -> Result<(), Box<dyn Error>> {
    for side in [
        ("at0003", "Left"),
        ("at0004", "Right"),
        ("at0083", "Right and left"),
    ] {
        let text = json!({ "text": format!("Wrist, {}", side.1) });
        // R4 Procedure.bodySite is a list, and DeviceUseStatement.bodySite one concept.
        for (mut group, items, told) in [
            (
                group_procedure(),
                "/description/items",
                json!([text.clone()]),
            ),
            (group_device_use(), "/data/items", text.clone()),
        ] {
            let harness = annex_x().await?;
            let mut stored = composition_of(&harness, &group);
            let entry = entry_in(&mut stored, group.archetype).ok_or("the entry")?;
            let items = site_items(entry, items);
            put_on_the_wrist(&mut stored, group.archetype, &items, side)?;
            let read = searched(&harness, &group, &stored).await?;
            assert_eq!(told, read["bodySite"], "{read}");

            // What was read and is sent back is stored as the one simple site.
            group.resource["bodySite"] = told.clone();
            let harness = annex_x().await?;
            let again = composition_of(&harness, &group);
            let read = searched(&harness, &group, &again).await?;
            assert_eq!(told, read["bodySite"], "once, and not twice: {read}");
        }
    }
    Ok(())
}
