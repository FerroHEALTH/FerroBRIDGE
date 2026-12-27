// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `wiremock` responses in the documented upstream shapes.
//!
//! [`its_rest`] carries the openEHR answers ITS-REST 1.1.0 documents and
//! [`terminology`] the FHIR R4 `Parameters` the three terminology operations
//! return, so a client test states which documented answer it stubs instead of
//! rebuilding the body.

#![expect(
    clippy::disallowed_types,
    reason = "test support: the stubs answer with the documented JSON bodies of the ITS-REST and terminology wires"
)]

/// The openEHR ITS-REST 1.1.0 answers, by status.
pub mod its_rest {
    use wiremock::ResponseTemplate;

    /// The canonical JSON media type of ITS-REST 1.1.0.
    const CANONICAL_JSON: &str = "application/json";

    /// Returns the `201` of a resource creation.
    ///
    /// "The `ETag` (i.e. entity tag) response header is the `version_uid`
    /// identifier, enclosed by double quotes"
    /// (`ehr-codegen.openapi.yaml`, `components.headers.ETag_Version`), and
    /// `Location` is the absolute URL of the new resource.
    #[must_use]
    pub fn created(entity_tag: &str, location: &str, body: &str) -> ResponseTemplate {
        ResponseTemplate::new(201)
            .insert_header("ETag", format!("W/\"{entity_tag}\""))
            .insert_header("Location", location)
            .insert_header("Content-Type", CANONICAL_JSON)
            .set_body_string(body.to_owned())
    }

    /// Returns the empty `201` of a contribution commit.
    ///
    /// It is the `return=minimal` answer, whose `ETag` is the
    /// `contribution_uid` (`ehr-codegen.openapi.yaml`, `201_CONTRIBUTION` and
    /// `components.headers.ETag_CONTRIBUTION`).
    #[must_use]
    pub fn contribution_created_minimal(contribution_uid: &str) -> ResponseTemplate {
        ResponseTemplate::new(201).insert_header("ETag", format!("W/\"{contribution_uid}\""))
    }

    /// Returns the `200` of `query_execute_adhoc_query_body`: a `ResultSet`
    /// of `q` whose `columns` name each column and its path and whose `rows`
    /// hold the cells in column order.
    ///
    /// `rows` is the one member the `ResultSet` schema requires
    /// (`query-codegen.openapi.yaml`, `components.schemas.ResultSet`).
    #[must_use]
    pub fn result_set(
        q: &str,
        columns: &[(&str, &str)],
        rows: &[Vec<serde_json::Value>],
    ) -> ResponseTemplate {
        let columns: Vec<serde_json::Value> = columns
            .iter()
            .map(|(name, path)| serde_json::json!({ "name": name, "path": path }))
            .collect();
        let body = serde_json::json!({ "q": q, "columns": columns, "rows": rows });
        ResponseTemplate::new(200)
            .insert_header("Content-Type", CANONICAL_JSON)
            .set_body_string(body.to_string())
    }

    /// Returns the `200` of a read, carrying `body` as canonical JSON.
    #[must_use]
    pub fn retrieved(body: &str) -> ResponseTemplate {
        ResponseTemplate::new(200)
            .insert_header("Content-Type", CANONICAL_JSON)
            .set_body_string(body.to_owned())
    }

    /// Returns a canonical CONTRIBUTION whose `versions` reference each of
    /// `versions` as a COMPOSITION.
    ///
    /// The `Contribution` schema requires `uid`, at least one `versions`
    /// member of `ObjectRefOfObjectVersionId`, and `audit`
    /// (`ehr-codegen.openapi.yaml`, `components.schemas.Contribution`). The
    /// audit is synthetic.
    #[must_use]
    pub fn contribution_body(contribution_uid: &str, versions: &[&str]) -> String {
        let references: Vec<serde_json::Value> = versions
            .iter()
            .map(|version| {
                serde_json::json!({
                    "_type": "OBJECT_REF",
                    "namespace": "local",
                    "type": "COMPOSITION",
                    "id": { "_type": "OBJECT_VERSION_ID", "value": version }
                })
            })
            .collect();
        serde_json::json!({
            "_type": "CONTRIBUTION",
            "uid": { "_type": "HIER_OBJECT_ID", "value": contribution_uid },
            "versions": references,
            "audit": {
                "_type": "AUDIT_DETAILS",
                "system_id": "ferrobridge.test",
                "time_committed": { "_type": "DV_DATE_TIME", "value": "2026-09-25T09:00:00Z" },
                "change_type": {
                    "_type": "DV_CODED_TEXT",
                    "value": "creation",
                    "defining_code": {
                        "_type": "CODE_PHRASE",
                        "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                        "code_string": "249"
                    }
                },
                "committer": { "_type": "PARTY_SELF" }
            }
        })
        .to_string()
    }

    /// Returns a canonical `ORIGINAL_VERSION`: the version `version` of a
    /// composition in the lifecycle state `state`, committed at `committed`,
    /// with the content `composition`, or none for a deletion.
    ///
    /// The `200` of `versioned_composition_version_get_at_time` and
    /// `versioned_composition_version_get_by_id` carries a `VERSION`
    /// (`ehr-codegen.openapi.yaml`, `200_VERSION_of_COMPOSITION_at_time`), whose
    /// `data` is Void when it is a deletion (openEHR RM Common, `VERSION.data`).
    #[must_use]
    pub fn version_body(
        version: &str,
        state: &str,
        committed: &str,
        composition: Option<&serde_json::Value>,
    ) -> String {
        let coded = |code: &str| {
            serde_json::json!({
                "_type": "DV_CODED_TEXT",
                "value": "synthetic",
                "defining_code": {
                    "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                    "code_string": code
                }
            })
        };
        let mut body = serde_json::json!({
            "_type": "ORIGINAL_VERSION",
            "uid": { "_type": "OBJECT_VERSION_ID", "value": version },
            "contribution": {
                "_type": "OBJECT_REF",
                "namespace": "local",
                "type": "CONTRIBUTION",
                "id": {
                    "_type": "HIER_OBJECT_ID",
                    "value": "0d4a3c52-5b51-4b4b-9e0e-000000000001"
                }
            },
            "commit_audit": {
                "_type": "AUDIT_DETAILS",
                "system_id": "ferrobridge.test",
                "time_committed": { "_type": "DV_DATE_TIME", "value": committed },
                "change_type": coded(if composition.is_some() { "249" } else { "523" }),
                "committer": { "_type": "PARTY_SELF" }
            },
            "lifecycle_state": coded(state)
        });
        if let (Some(content), Some(members)) = (composition, body.as_object_mut()) {
            let mut content = content.clone();
            if let Some(members) = content.as_object_mut() {
                members
                    .entry("_type")
                    .or_insert_with(|| serde_json::json!("COMPOSITION"));
            }
            members.insert(String::from("data"), content);
        }
        body.to_string()
    }

    /// Returns a canonical `REVISION_HISTORY` listing each `(version_uid,
    /// time_committed)` of `revisions` in order, each with one synthetic
    /// commit audit.
    ///
    /// The `200` of `versioned_composition_revision_history` carries a
    /// `REVISION_HISTORY` (`ehr-codegen.openapi.yaml`, `200_REVISION_HISTORY`),
    /// whose items each hold a `version_id` and at least one audit.
    #[must_use]
    pub fn revision_history_body(revisions: &[(&str, &str)]) -> String {
        let items: Vec<serde_json::Value> = revisions
            .iter()
            .map(|(version, committed)| {
                serde_json::json!({
                    "_type": "REVISION_HISTORY_ITEM",
                    "version_id": { "_type": "OBJECT_VERSION_ID", "value": version },
                    "audits": [{
                        "_type": "AUDIT_DETAILS",
                        "system_id": "ferrobridge.test",
                        "time_committed": { "_type": "DV_DATE_TIME", "value": committed },
                        "change_type": {
                            "_type": "DV_CODED_TEXT",
                            "value": "creation",
                            "defining_code": {
                                "_type": "CODE_PHRASE",
                                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                                "code_string": "249"
                            }
                        },
                        "committer": { "_type": "PARTY_SELF" }
                    }]
                })
            })
            .collect();
        serde_json::json!({ "_type": "REVISION_HISTORY", "items": items }).to_string()
    }

    /// Returns the `422` of content that is well formed and fails semantic
    /// validation, with the `Error` body of the `OpenAPI` schema.
    ///
    /// The schema requires `message` and `validationErrors`
    /// (`ehr-codegen.openapi.yaml`, `components.schemas.Error`).
    #[must_use]
    pub fn unprocessable(message: &str, validation_errors: &[&str]) -> ResponseTemplate {
        ResponseTemplate::new(422)
            .insert_header("Content-Type", CANONICAL_JSON)
            .set_body_string(error_body(message, validation_errors))
    }

    /// Returns the `204` a `DELETE` answers, naming the deleting version in
    /// its `ETag`.
    #[must_use]
    pub fn deleted(version_id: &str) -> ResponseTemplate {
        ResponseTemplate::new(204).insert_header("ETag", format!("W/\"{version_id}\""))
    }

    /// Returns the `404` of a resource that does not exist.
    #[must_use]
    pub fn not_found(message: &str) -> ResponseTemplate {
        ResponseTemplate::new(404)
            .insert_header("Content-Type", CANONICAL_JSON)
            .set_body_string(error_body(message, &[]))
    }

    /// Returns the `422` of content that fails semantic validation, as RFC
    /// 9457 problem details.
    ///
    /// The body is `application/problem+json` with the §3.1 members and, as a
    /// write that asked for `Prefer: return=representation` gets it, the
    /// `errors` extension member of one `{path, detail}` per violation
    /// (<https://www.rfc-editor.org/rfc/rfc9457>).
    #[must_use]
    pub fn unprocessable_problem(detail: &str, violations: &[(&str, &str)]) -> ResponseTemplate {
        let errors: Vec<serde_json::Value> = violations
            .iter()
            .map(|(path, detail)| serde_json::json!({ "path": path, "detail": detail }))
            .collect();
        ResponseTemplate::new(422)
            .insert_header("Content-Type", "application/problem+json")
            .set_body_string(
                serde_json::json!({
                    "type": "https://cdr.example.org/problems#validation-failed",
                    "title": "Validation failed",
                    "status": 422,
                    "detail": detail,
                    "instance": "urn:uuid:4d6f1c2a-0000-4000-8000-000000000001",
                    "errors": errors,
                })
                .to_string(),
            )
    }

    /// Returns the `Error` body of the `OpenAPI` schema as canonical JSON.
    fn error_body(message: &str, validation_errors: &[&str]) -> String {
        serde_json::json!({
            "message": message,
            "validationErrors": validation_errors,
        })
        .to_string()
    }
}

/// The FHIR `Parameters`, `OperationOutcome` and `Bundle` the terminology
/// operations return.
///
/// R4 and R4B write these bodies identically, so one set of shapes stubs both
/// releases; only the base path a server serves them under differs.
pub mod terminology {
    use wiremock::ResponseTemplate;

    /// The FHIR JSON media type (<https://hl7.org/fhir/R4/http.html#mime-type>).
    const FHIR_JSON: &str = "application/fhir+json";

    /// The `tx-issue-type` code system of the FHIR tools implementation guide
    /// (<https://build.fhir.org/ig/FHIR/fhir-tools-ig/CodeSystem-tx-issue-type.html>).
    pub const TX_ISSUE_TYPE: &str = "http://hl7.org/fhir/tools/CodeSystem/tx-issue-type";

    /// One `designation` part of a `CodeSystem/$lookup` answer, as a language
    /// and its text value.
    pub type Designation<'a> = (&'a str, &'a str);

    /// One `property` part of a `CodeSystem/$lookup` answer, as a code, the
    /// `value[x]` member name, and the value that member carries.
    pub type Property<'a> = (&'a str, &'a str, serde_json::Value);

    /// Returns the `Parameters` of `CodeSystem/$lookup`.
    ///
    /// `name` and `display` are the two mandatory out parameters
    /// (`OperationDefinition-CodeSystem-lookup`, R4).
    #[must_use]
    pub fn lookup(name: &str, display: &str, version: Option<&str>) -> ResponseTemplate {
        fhir_parameters(&lookup_body(name, display, version, &[], &[]))
    }

    /// Returns the `Parameters` of `CodeSystem/$lookup` with its `designation`
    /// and `property` parts.
    #[must_use]
    pub fn lookup_detailed(
        name: &str,
        display: &str,
        version: Option<&str>,
        designations: &[Designation<'_>],
        properties: &[Property<'_>],
    ) -> ResponseTemplate {
        fhir_parameters(&lookup_body(
            name,
            display,
            version,
            designations,
            properties,
        ))
    }

    /// Returns the `Parameters` of `CodeSystem/$lookup` with one `warning`
    /// out parameter per entry of `warnings`, the output the terminology
    /// ecosystem IG adds to the operation (`icd-11.html`, Display Terms).
    #[must_use]
    pub fn lookup_warned(name: &str, display: &str, warnings: &[&str]) -> ResponseTemplate {
        let mut parameters = lookup_body(name, display, None, &[], &[]);
        parameters.extend(
            warnings
                .iter()
                .map(|warning| serde_json::json!({"name": "warning", "valueString": warning})),
        );
        fhir_parameters(&parameters)
    }

    /// Returns the out parameters of `CodeSystem/$lookup`.
    #[must_use]
    pub fn lookup_body(
        name: &str,
        display: &str,
        version: Option<&str>,
        designations: &[Designation<'_>],
        properties: &[Property<'_>],
    ) -> Vec<serde_json::Value> {
        let mut parameters = vec![
            serde_json::json!({"name": "name", "valueString": name}),
            serde_json::json!({"name": "display", "valueString": display}),
        ];
        if let Some(version) = version {
            parameters.push(serde_json::json!({"name": "version", "valueString": version}));
        }
        for (language, value) in designations {
            parameters.push(serde_json::json!({
                "name": "designation",
                "part": [
                    {"name": "language", "valueCode": language},
                    {"name": "value", "valueString": value},
                ],
            }));
        }
        for (code, member, value) in properties {
            let mut held = serde_json::Map::new();
            held.insert("name".to_owned(), serde_json::Value::from("value"));
            held.insert((*member).to_owned(), value.clone());
            parameters.push(serde_json::json!({
                "name": "property",
                "part": [{"name": "code", "valueCode": code}, held],
            }));
        }
        parameters
    }

    /// Returns the `Parameters` of `ConceptMap/$translate` with one match.
    ///
    /// `result` is mandatory and each `match` carries `equivalence` and
    /// `concept` (`OperationDefinition-ConceptMap-translate`, R4).
    #[must_use]
    pub fn translate(
        equivalence: &str,
        target_system: &str,
        target_code: &str,
        target_display: &str,
    ) -> ResponseTemplate {
        fhir_parameters(&translate_body(&[(
            equivalence,
            target_system,
            target_code,
            target_display,
        )]))
    }

    /// Returns the out parameters of `ConceptMap/$translate`, one `match` per
    /// entry of `matches`.
    #[must_use]
    pub fn translate_body(matches: &[(&str, &str, &str, &str)]) -> Vec<serde_json::Value> {
        let mut parameters = vec![serde_json::json!({"name": "result", "valueBoolean": true})];
        for (equivalence, system, code, display) in matches {
            parameters.push(serde_json::json!({
                "name": "match",
                "part": [
                    {"name": "equivalence", "valueCode": equivalence},
                    {"name": "concept", "valueCoding": {
                        "system": system,
                        "code": code,
                        "display": display,
                    }},
                ],
            }));
        }
        parameters
    }

    /// Returns the `Parameters` of `ConceptMap/$translate` with several
    /// matches, so a caller can check one equivalence per match.
    #[must_use]
    pub fn translate_matches(matches: &[(&str, &str, &str, &str)]) -> ResponseTemplate {
        fhir_parameters(&translate_body(matches))
    }

    /// Returns the `Parameters` of `ConceptMap/$translate` with no match.
    ///
    /// A `result` of `false` with a `message` is the documented shape of a
    /// translation that found nothing
    /// (`OperationDefinition-ConceptMap-translate`, R4).
    #[must_use]
    pub fn translate_no_match(message: &str) -> ResponseTemplate {
        fhir_parameters(&[
            serde_json::json!({"name": "result", "valueBoolean": false}),
            serde_json::json!({"name": "message", "valueString": message}),
        ])
    }

    /// Returns the `Parameters` of `ValueSet/$validate-code`.
    ///
    /// `result` is mandatory, `message` and `display` are optional
    /// (`OperationDefinition-ValueSet-validate-code`, R4).
    #[must_use]
    pub fn validate_code(
        result: bool,
        display: Option<&str>,
        message: Option<&str>,
    ) -> ResponseTemplate {
        fhir_parameters(&validate_code_body(result, display, message, None))
    }

    /// Returns the out parameters of `ValueSet/$validate-code`.
    ///
    /// `issues` is the itemised `OperationOutcome` the terminology ecosystem
    /// asks for beside a false `result`
    /// (<https://hl7.org/fhir/uv/tx-ecosystem/requirements.html>).
    #[must_use]
    pub fn validate_code_body(
        result: bool,
        display: Option<&str>,
        message: Option<&str>,
        issues: Option<serde_json::Value>,
    ) -> Vec<serde_json::Value> {
        let mut parameters = vec![serde_json::json!({"name": "result", "valueBoolean": result})];
        if let Some(display) = display {
            parameters.push(serde_json::json!({"name": "display", "valueString": display}));
        }
        if let Some(message) = message {
            parameters.push(serde_json::json!({"name": "message", "valueString": message}));
        }
        if let Some(issues) = issues {
            parameters.push(serde_json::json!({"name": "issues", "resource": issues}));
        }
        parameters
    }

    /// Returns the `Parameters` of a `ValueSet/$validate-code` that refused
    /// the code, with the `issues` outcome beside the message.
    #[must_use]
    pub fn validate_code_invalid(message: &str, tx_issue_type: &str) -> ResponseTemplate {
        let issues = outcome_body("code-invalid", Some(tx_issue_type), message);
        fhir_parameters(&validate_code_body(
            false,
            None,
            Some(message),
            Some(issues),
        ))
    }

    /// Returns one `ValueSet.expansion.contains` entry with the entries
    /// nested under it.
    ///
    /// `abstract`, `inactive` and `designation` are set on the returned value
    /// by a test that needs them
    /// (<https://hl7.org/fhir/R4/valueset-definitions.html#ValueSet.expansion.contains>).
    #[must_use]
    pub fn expansion_contains(
        system: &str,
        code: &str,
        display: &str,
        nested: Vec<serde_json::Value>,
    ) -> serde_json::Value {
        let mut entry = serde_json::Map::new();
        entry.insert("system".to_owned(), serde_json::Value::from(system));
        entry.insert("code".to_owned(), serde_json::Value::from(code));
        entry.insert("display".to_owned(), serde_json::Value::from(display));
        if !nested.is_empty() {
            entry.insert("contains".to_owned(), serde_json::Value::Array(nested));
        }
        serde_json::Value::Object(entry)
    }

    /// Returns the expanded `ValueSet` a `ValueSet/$expand` answers with.
    ///
    /// The operation's one `out` parameter is the resource named `return`,
    /// so the answer is the `ValueSet` itself
    /// (<https://hl7.org/fhir/R4/operations.html#response>). The expansion
    /// carries `timestamp`, mandatory in every release, and `identifier`,
    /// mandatory in STU3
    /// (<https://hl7.org/fhir/STU3/valueset-definitions.html#ValueSet.expansion.identifier>).
    #[must_use]
    pub fn expansion_body(
        url: &str,
        total: Option<u32>,
        offset: Option<u32>,
        contains: Vec<serde_json::Value>,
    ) -> serde_json::Value {
        let mut expansion = serde_json::Map::new();
        expansion.insert(
            "identifier".to_owned(),
            serde_json::Value::from("urn:uuid:7d1c0a52-6f2b-4c3e-9a51-0e5b3f6c2d10"),
        );
        expansion.insert(
            "timestamp".to_owned(),
            serde_json::Value::from("2026-01-01T00:00:00Z"),
        );
        if let Some(total) = total {
            expansion.insert("total".to_owned(), serde_json::Value::from(total));
        }
        if let Some(offset) = offset {
            expansion.insert("offset".to_owned(), serde_json::Value::from(offset));
        }
        if !contains.is_empty() {
            expansion.insert("contains".to_owned(), serde_json::Value::Array(contains));
        }
        serde_json::json!({
            "resourceType": "ValueSet",
            "url": url,
            "status": "active",
            "expansion": expansion,
        })
    }

    /// Returns a `200` carrying the expanded `ValueSet` of
    /// [`expansion_body`].
    #[must_use]
    pub fn expansion(
        url: &str,
        total: Option<u32>,
        offset: Option<u32>,
        contains: Vec<serde_json::Value>,
    ) -> ResponseTemplate {
        fhir_resource(&expansion_body(url, total, offset, contains))
    }

    /// Returns the out parameters of `CodeSystem/$subsumes`.
    ///
    /// `outcome` is the one mandatory out parameter, a code of the
    /// `ConceptSubsumptionOutcome` value set
    /// (`OperationDefinition-CodeSystem-subsumes`, R4).
    #[must_use]
    pub fn subsumes_body(outcome: &str) -> Vec<serde_json::Value> {
        vec![serde_json::json!({"name": "outcome", "valueCode": outcome})]
    }

    /// Returns the `Parameters` of `CodeSystem/$subsumes`.
    #[must_use]
    pub fn subsumes(outcome: &str) -> ResponseTemplate {
        fhir_parameters(&subsumes_body(outcome))
    }

    /// Returns the `searchset` `Bundle` a search with `_summary=count`
    /// answers with: the `total` and no entries
    /// (<https://hl7.org/fhir/R4/search.html#summary>).
    #[must_use]
    pub fn search_count(total: u32) -> ResponseTemplate {
        fhir_resource(&serde_json::json!({
            "resourceType": "Bundle",
            "type": "searchset",
            "total": total,
        }))
    }

    /// Returns the `searchset` `Bundle` of a `NamingSystem` search.
    ///
    /// It holds one active identifier `NamingSystem` per `(unique id, uri)`
    /// pair: the `other` unique id and the preferred `uri` unique id
    /// (<https://hl7.org/fhir/R4/namingsystem.html>).
    #[must_use]
    pub fn naming_systems(registered: &[(&str, &str)]) -> ResponseTemplate {
        naming_systems_of("identifier", registered)
    }

    /// Returns the `searchset` `Bundle` of a `NamingSystem` search for code
    /// systems: one active `NamingSystem` per `(unique id, uri)` pair, as
    /// [`naming_systems`] builds them.
    #[must_use]
    pub fn code_system_names(registered: &[(&str, &str)]) -> ResponseTemplate {
        naming_systems_of("codesystem", registered)
    }

    /// Returns the `searchset` `Bundle` of the `NamingSystem`s of `kind`.
    fn naming_systems_of(kind: &str, registered: &[(&str, &str)]) -> ResponseTemplate {
        let entries: Vec<serde_json::Value> = registered
            .iter()
            .enumerate()
            .map(|(index, (unique, uri))| {
                serde_json::json!({
                    "fullUrl": format!("urn:uuid:00000000-0000-4000-8000-{index:012}"),
                    "resource": {
                        "resourceType": "NamingSystem",
                        "name": format!("Registered{index}"),
                        "status": "active",
                        "kind": kind,
                        "date": "2026-01-01",
                        "uniqueId": [
                            {"type": "other", "value": unique},
                            {"type": "uri", "value": uri, "preferred": true}
                        ]
                    },
                    "search": {"mode": "match"}
                })
            })
            .collect();
        let mut bundle = serde_json::Map::new();
        bundle.insert("resourceType".into(), "Bundle".into());
        bundle.insert("type".into(), "searchset".into());
        bundle.insert("total".into(), entries.len().into());
        if !entries.is_empty() {
            bundle.insert("entry".into(), serde_json::Value::Array(entries));
        }
        fhir_resource(&serde_json::Value::Object(bundle))
    }

    /// Returns the `OperationOutcome` body of a refused operation.
    ///
    /// A failed operation answers "an `OperationOutcome` resource with error
    /// details" (<https://hl7.org/fhir/R4/operations.html>), and a terminology
    /// server classifies the failure with a [`TX_ISSUE_TYPE`] coding in
    /// `issue.details.coding`.
    #[must_use]
    pub fn outcome_body(
        issue_code: &str,
        tx_issue_type: Option<&str>,
        diagnostics: &str,
    ) -> serde_json::Value {
        let mut details = serde_json::json!({"text": diagnostics});
        if let Some(tx_issue_type) = tx_issue_type {
            details = serde_json::json!({
                "coding": [{"system": TX_ISSUE_TYPE, "code": tx_issue_type}],
                "text": diagnostics,
            });
        }
        serde_json::json!({
            "resourceType": "OperationOutcome",
            "issue": [{
                "severity": "error",
                "code": issue_code,
                "details": details,
                "diagnostics": diagnostics,
            }],
        })
    }

    /// Returns `status` carrying the `OperationOutcome` of a refused
    /// operation.
    #[must_use]
    pub fn outcome(
        status: u16,
        issue_code: &str,
        tx_issue_type: Option<&str>,
        diagnostics: &str,
    ) -> ResponseTemplate {
        let body = outcome_body(issue_code, tx_issue_type, diagnostics);
        ResponseTemplate::new(status)
            .insert_header("Content-Type", FHIR_JSON)
            .set_body_string(body.to_string())
    }

    /// Returns the `batch-response` `Bundle` of a batch, one entry per
    /// request in the order they were sent.
    ///
    /// Each entry carries "the status code returned by processing this entry"
    /// as an HTTP status line and the resource that request would have
    /// answered on its own
    /// (<https://hl7.org/fhir/R4/bundle-definitions.html#Bundle.entry.response.status>).
    #[must_use]
    pub fn batch_response(entries: &[(&str, serde_json::Value)]) -> ResponseTemplate {
        let entry: Vec<serde_json::Value> = entries
            .iter()
            .map(|(status, resource)| {
                serde_json::json!({
                    "resource": resource,
                    "response": {"status": status},
                })
            })
            .collect();
        let body = serde_json::json!({
            "resourceType": "Bundle",
            "type": "batch-response",
            "entry": entry,
        });
        ResponseTemplate::new(200)
            .insert_header("Content-Type", FHIR_JSON)
            .set_body_string(body.to_string())
    }

    /// Answers an operation's `Parameters` or a `batch` of them.
    ///
    /// `answer` gives each `Parameters` its status and resource: on its own
    /// as the operation's answer, in a `batch` as the entries of its
    /// `batch-response`, in request order
    /// (<https://hl7.org/fhir/R4/http.html#transaction>). An entry's status
    /// is its three-digit code, which is all `Bundle.entry.response.status`
    /// must start with.
    #[must_use]
    pub fn each_parameters(
        request: &wiremock::Request,
        answer: impl Fn(&serde_json::Value) -> (u16, serde_json::Value),
    ) -> ResponseTemplate {
        let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap_or_default();
        if body.get("resourceType").and_then(serde_json::Value::as_str) != Some("Bundle") {
            let (status, resource) = answer(&body);
            return ResponseTemplate::new(status)
                .insert_header("Content-Type", FHIR_JSON)
                .set_body_string(resource.to_string());
        }
        let answered: Vec<(String, serde_json::Value)> = body
            .get("entry")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .map(|entry| {
                let resource = entry.get("resource").unwrap_or(&serde_json::Value::Null);
                let (status, resource) = answer(resource);
                (status.to_string(), resource)
            })
            .collect();
        let entries: Vec<(&str, serde_json::Value)> = answered
            .iter()
            .map(|(status, resource)| (status.as_str(), resource.clone()))
            .collect();
        batch_response(&entries)
    }

    /// Returns a `Parameters` resource carrying `parameters`, the body an
    /// operation answers with.
    #[must_use]
    pub fn parameters_resource(parameters: &[serde_json::Value]) -> serde_json::Value {
        serde_json::json!({
            "resourceType": "Parameters",
            "parameter": parameters,
        })
    }

    /// Returns a `200` carrying `parameters` as a FHIR `Parameters`.
    fn fhir_parameters(parameters: &[serde_json::Value]) -> ResponseTemplate {
        fhir_resource(&parameters_resource(parameters))
    }

    /// Returns a `200` carrying `resource` as FHIR JSON.
    fn fhir_resource(resource: &serde_json::Value) -> ResponseTemplate {
        ResponseTemplate::new(200)
            .insert_header("Content-Type", FHIR_JSON)
            .set_body_string(resource.to_string())
    }
}
