// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `CapabilityStatement` the facade serves at `GET [base]/metadata`.
//!
//! It names exactly what the loaded programs support
//! (<https://hl7.org/fhir/R4/capabilitystatement.html>): one `rest.resource`
//! per resource type a program maps, with the interactions the facade
//! implements and the `$validate` operation, and `$document` on Composition.
//! A type a search declaration answers also names `search-type` and exactly
//! its declared parameters with `_id`; every other type names no search
//! parameter. A type only a `reference` mapping creates names `read` and
//! `vread` alone, because the facade answers it once the resource referencing
//! it is answered. A type no program maps or creates is absent here and
//! answers `404` with `not-supported` on the wire, the status R4 gives a
//! "resource type not supported" (<https://hl7.org/fhir/R4/http.html#create>,
//! §3.1.0.8).
//!
//! The statement declares `updateCreate: false`, because a `PUT` to an
//! unknown id is a `404` rather than a create, `conditionalCreate` true for a
//! type it creates, because `If-None-Exist` is honoured as R4 defines it
//! (<https://hl7.org/fhir/R4/http.html#ccreate>), and `conditionalUpdate`
//! true for one it updates, because `PUT [type]?[search parameters]` is served as R4 defines it
//! (<https://hl7.org/fhir/R4/http.html#cond-update>). `If-Match` on an update
//! is the version-aware update of R4, which `conditionalUpdate` does not name
//! (<https://hl7.org/fhir/R4/http.html#concurrency>).

use fhir_types::r4::capability_statement::CapabilityStatement;
use fhir_types::r4::capability_statement::CapabilityStatementRest;
use fhir_types::r4::capability_statement::CapabilityStatementRestInteraction;
use fhir_types::r4::capability_statement::CapabilityStatementRestResource;
use fhir_types::r4::capability_statement::CapabilityStatementRestResourceInteraction;
use fhir_types::r4::capability_statement::CapabilityStatementRestResourceOperation;
use fhir_types::r4::capability_statement::CapabilityStatementRestResourceSearchParam;
use fhir_types::r4::capability_statement::CapabilityStatementRestSecurity;
use fhir_types::r4::capability_statement::CapabilityStatementSoftware;
use fhir_types::r4::codeable_concept::CodeableConcept;
use fhir_types::r4::coding::Coding;
use fhir_types::r4::extension::Extension;
use fhir_types::r4::extension::ExtensionValue;

use crate::facade::programs::Programs;
use crate::facade::search::Catalog;
use crate::facade::search::declaration;
use crate::facade::search::declaration::ParameterType;
use crate::facade::search::party::PartySearch;
use crate::smart::Security;

/// The date this capability description was published.
///
/// The statement is compiled in and changes with the build, so two calls to
/// `GET [base]/metadata` are byte-identical.
const PUBLISHED: &str = "2026-01-01T00:00:00Z";

/// The versioning every listed type supports.
///
/// Every answer carries `meta.versionId` and an `ETag`, and an update checks
/// `If-Match`, which R4 names `versioned-update`: "the server supports all the
/// versioning features, including using e-tags for version integrity in the
/// API" (<https://hl7.org/fhir/R4/capabilitystatement-definitions.html#CapabilityStatement.rest.resource.versioning>).
const VERSIONING: &str = "versioned-update";

/// The canonical `OperationDefinition` of `$validate`.
const VALIDATE_DEFINITION: &str = "http://hl7.org/fhir/OperationDefinition/Resource-validate";

/// The canonical `OperationDefinition` of `Composition/$document`
/// (<https://hl7.org/fhir/R4/composition-operation-document.html>).
const DOCUMENT_DEFINITION: &str = "http://hl7.org/fhir/OperationDefinition/Composition-document";

/// The type-level interactions this facade implements.
///
/// The codes are of `http://hl7.org/fhir/ValueSet/type-restful-interaction`
/// (<https://hl7.org/fhir/R4/capabilitystatement.html>).
const RESOURCE_INTERACTIONS: [&str; 4] = [CREATE, "read", "vread", UPDATE];

/// The interaction that makes a record of a resource, which a type takes when one of
/// its programs does.
const CREATE: &str = "create";

/// The interaction that changes a resource where it stands, which a type whose
/// programs only read does not take.
const UPDATE: &str = "update";

/// The type-level interactions a type only a `reference` mapping creates
/// answers.
const CREATED_INTERACTIONS: [&str; 2] = ["read", "vread"];

/// The `rest.resource.documentation` of a type only a `reference` mapping
/// creates.
const CREATED_DOCUMENTATION: &str = "Created by a reference mapping of another resource type when that resource is answered; readable at [base]/<type>/<id> under the id the resource that references it names, and answered by mapping that resource's composition entry again.";

/// The type-level interaction a type with a search declaration adds.
const SEARCH_INTERACTION: &str = "search-type";

/// The canonical `OperationDefinition` of `$tofhir`.
///
/// `ToFhir.fsh` of the FHIRconnect REST API chapter
/// assigns no `url`, so this is the IG convention of canonical base plus
/// `/<ResourceType>/<id>` (<https://hl7.org/fhir/R4/references.html#canonical>,
/// <https://fshschool.org/docs/sushi/configuration/>) over the instance id
/// `ToFhir` and the `canonical: http://fhirconnect.org/fhir` of
/// `docs/specs/fhirconnect/rest/sushi-config.yaml`.
pub const TOFHIR_DEFINITION: &str = "http://fhirconnect.org/fhir/OperationDefinition/ToFhir";

/// The canonical `OperationDefinition` of `$toopenehr`.
///
/// Derived as [`TOFHIR_DEFINITION`] is, from the instance id `ToOpenEhr` of
/// `ToOpenEhr.fsh`.
pub const TOOPENEHR_DEFINITION: &str = "http://fhirconnect.org/fhir/OperationDefinition/ToOpenEhr";

/// Whether the FHIRconnect operations lane answers beside the facade.
///
/// The facade and the operations lane switch independently, so the router
/// tells the statement which of the two it serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operations {
    /// `$tofhir` and `$toopenehr` are served under the same base.
    Served,
    /// No operations lane is configured.
    Absent,
}

/// Whether the HL7 v2 face writes into the CDR beside the facade.
///
/// The statement's implementation description names the face only when it is
/// configured, so a client learns that resources can reach the CDR by another
/// inbound path under the same identity rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hl7v2 {
    /// `[hl7v2]` is configured.
    Configured,
    /// No HL7 v2 face runs.
    Absent,
}

/// The chains the subject search parameters support.
///
/// A `CapabilityStatement.rest.resource.searchParam` has no element naming
/// its chains, and the standard `SearchParameter` it names lists every chain
/// R4 allows, so a supported chain is stated in the entry's `documentation`
/// (no specification governs this: our own design).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chains {
    /// No chained parameter is supported.
    None,
    /// `<subject parameter>.identifier` is supported.
    Identifier,
}

/// Everything beside the programs that shapes the statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shape {
    /// Whether the FHIRconnect operations are served.
    pub operations: Operations,
    /// Whether the HL7 v2 face runs.
    pub hl7v2: Hl7v2,
    /// The authorization server, when inbound authentication is on.
    pub security: Option<Security>,
    /// The URL a person creates, lists and revokes SMART Health Links at,
    /// when `[shl]` is on.
    pub links: Option<String>,
}

/// The `rest` extension naming where a person's SMART Health Links are
/// created.
// NOTE: no specification governs this: our own design; R4 has no element for an endpoint outside
// the FHIR base, so an extension (extensibility.html) names it for a patient app's discovery.
pub const SMART_HEALTH_LINKS: &str = "urn:ferrobridge:extension:smart-health-links";

/// The `oauth-uris` extension of SMART App Launch
/// (<https://hl7.org/fhir/smart-app-launch/1.0.0/conformance/index.html>).
pub const OAUTH_URIS: &str =
    "http://fhir-registry.smarthealthit.org/StructureDefinition/oauth-uris";

/// The R4 code system of `rest.security.service`.
///
/// R4 binds the element to `http://hl7.org/fhir/ValueSet/restful-security-service`,
/// whose codes live in this system (<https://hl7.org/fhir/R4/codesystem-restful-security-service.html>).
pub const SECURITY_SERVICE_SYSTEM: &str =
    "http://terminology.hl7.org/CodeSystem/restful-security-service";

/// The implementation description of a facade with no HL7 v2 face.
const DESCRIPTION: &str = "The FerroBRIDGE FHIR facade over an openEHR CDR";

/// The sentence the implementation description gains with an HL7 v2 face.
const HL7V2_SENTENCE: &str = "An HL7 v2 face over MLLP is another inbound path into the same CDR, under the same identity and replay rules.";

/// Returns the statement the loaded `programs` support, with no HL7 v2 face.
///
/// [`statement_with`] states the face.
#[must_use]
pub fn statement(programs: &Programs, base: &str, operations: Operations) -> CapabilityStatement {
    statement_with(
        programs,
        &Catalog::default(),
        base,
        operations,
        Hl7v2::Absent,
    )
}

/// Returns the statement the loaded `programs` and the `search` declarations
/// support.
///
/// `base` is the absolute URL the facade is reachable at, which the statement
/// records as its implementation description. With [`Operations::Served`],
/// `rest.operation` names `$tofhir` and `$toopenehr`, the two operations the
/// REST API chapter defines with `system = true`
/// (<https://hl7.org/fhir/R4/capabilitystatement.html>,
/// `CapabilityStatement.rest.operation`). Their direct forms are never named:
/// the chapter calls them "a deliberate deviation from the FHIR Operations
/// framework" and keeps them out of its implementation guide. With
/// [`Hl7v2::Configured`], `implementation.description` gains one sentence
/// naming the HL7 v2 face (no specification governs its wording: our own
/// design).
#[must_use]
pub fn statement_with(
    programs: &Programs,
    search: &Catalog,
    base: &str,
    operations: Operations,
    hl7v2: Hl7v2,
) -> CapabilityStatement {
    statement_of(
        programs,
        search,
        base,
        &Shape {
            operations,
            hl7v2,
            security: None,
            links: None,
        },
        Chains::None,
        None,
    )
}

/// Returns the statement the loaded `programs` and the `search` declarations
/// support under `shape`.
///
/// With a [`Shape::security`], `rest.security` names the SMART service and
/// carries the `oauth-uris` extension with the authorization server's
/// endpoints, the form SMART App Launch 1.0.0 defined and 2.x keeps for
/// existing clients while it calls it deprecated
/// (<https://hl7.org/fhir/smart-app-launch/conformance.html>).
#[must_use]
pub fn statement_of(
    programs: &Programs,
    search: &Catalog,
    base: &str,
    shape: &Shape,
    chains: Chains,
    parties: Option<&PartySearch>,
) -> CapabilityStatement {
    let (operations, hl7v2) = (shape.operations, shape.hl7v2);
    let description = match hl7v2 {
        Hl7v2::Absent => String::from(DESCRIPTION),
        Hl7v2::Configured => format!("{DESCRIPTION}. {HL7V2_SENTENCE}"),
    };
    CapabilityStatement {
        status: "active".into(),
        // NOTE: `date` is "the date when the capability statement was
        // published" (<https://hl7.org/fhir/R4/capabilitystatement.html>), and
        // this one is published by the build, so it is not a clock reading.
        date: PUBLISHED.into(),
        kind: "instance".into(),
        fhir_version: crate::build_info::FHIR_VERSION.into(),
        format: vec![
            crate::facade::media::FHIR_JSON.into(),
            crate::facade::media::JSON.into(),
        ],
        software: Some(CapabilityStatementSoftware {
            name: crate::build_info::PRODUCT.into(),
            version: Some(crate::build_info::VERSION.into()),
            ..CapabilityStatementSoftware::default()
        }),
        implementation: Some(
            fhir_types::r4::capability_statement::CapabilityStatementImplementation {
                description: description.into(),
                url: Some(base.into()),
                ..fhir_types::r4::capability_statement::CapabilityStatementImplementation::default()
            },
        ),
        rest: vec![CapabilityStatementRest {
            mode: "server".into(),
            resource: resources(programs, search, chains, parties),
            // NOTE: `transaction` and `batch` are the system-level interactions of
            // `http://hl7.org/fhir/ValueSet/system-restful-interaction` this route answers.
            interaction: ["transaction", "batch"]
                .into_iter()
                .map(|code| CapabilityStatementRestInteraction {
                    code: code.into(),
                    ..CapabilityStatementRestInteraction::default()
                })
                .collect(),
            operation: system_operations(operations),
            security: shape.security.as_ref().map(security),
            extension: shape
                .links
                .iter()
                .map(|url| Extension {
                    url: SMART_HEALTH_LINKS.into(),
                    value: Some(ExtensionValue::Url(url.as_str().into())),
                    ..Extension::default()
                })
                .collect(),
            ..CapabilityStatementRest::default()
        }],
        ..CapabilityStatement::default()
    }
}

/// Returns the `rest.security` of a facade `security` guards.
///
/// The `authorize` and `token` members are the ones the extension requires
/// (SMART App Launch 1.0.0, conformance); a server with no authorization
/// endpoint serves backend services only, and the member is left out rather
/// than invented.
fn security(security: &Security) -> CapabilityStatementRestSecurity {
    let members = [
        ("authorize", security.authorize.as_deref()),
        ("token", Some(security.token.as_str())),
        ("register", security.register.as_deref()),
        ("introspect", security.introspect.as_deref()),
        ("revoke", security.revoke.as_deref()),
    ];
    CapabilityStatementRestSecurity {
        extension: vec![Extension {
            url: OAUTH_URIS.into(),
            extension: members
                .into_iter()
                .filter_map(|(name, uri)| {
                    uri.map(|uri| Extension {
                        url: name.into(),
                        value: Some(ExtensionValue::Uri(uri.into())),
                        ..Extension::default()
                    })
                })
                .collect(),
            ..Extension::default()
        }],
        service: vec![CodeableConcept {
            coding: vec![Coding {
                system: Some(SECURITY_SERVICE_SYSTEM.into()),
                code: Some("SMART-on-FHIR".into()),
                ..Coding::default()
            }],
            ..CodeableConcept::default()
        }],
        description: Some(
            "SMART App Launch 2.x: each request carries a bearer access token of the authorization server named here; discovery at [base]/.well-known/smart-configuration."
                .into(),
        ),
        ..CapabilityStatementRestSecurity::default()
    }
}

/// Returns the system-level `rest.operation` entries `operations` serves.
fn system_operations(operations: Operations) -> Vec<CapabilityStatementRestResourceOperation> {
    match operations {
        Operations::Absent => Vec::new(),
        Operations::Served => [
            ("tofhir", TOFHIR_DEFINITION),
            ("toopenehr", TOOPENEHR_DEFINITION),
        ]
        .into_iter()
        .map(
            |(name, definition)| CapabilityStatementRestResourceOperation {
                name: name.into(),
                definition: definition.into(),
                ..CapabilityStatementRestResourceOperation::default()
            },
        )
        .collect(),
    }
}

/// Returns the `rest.resource.searchParam` entries of one searchable type:
/// `_id`, then the declared parameters in name order.
///
/// A parameter that takes the code of a standard R4 parameter of the type
/// `name` carries that parameter's canonical as `definition`, which "SHALL be
/// populated if the search parameter refers to a `SearchParameter`"; any other
/// is one of the "additional ones defined for/by the implementation" and
/// carries none
/// (<https://hl7.org/fhir/R4/capabilitystatement-definitions.html#CapabilityStatement.rest.resource.searchParam>).
/// The search loader refuses a declared standard code of another type. Under
/// [`Chains::Identifier`] every subject parameter, the one reference type a
/// declaration states, documents the `identifier` chain.
fn search_params(
    name: &str,
    surface: &std::collections::BTreeMap<String, ParameterType>,
    chains: Chains,
) -> Vec<CapabilityStatementRestResourceSearchParam> {
    std::iter::once(("_id", ParameterType::Token))
        .chain(surface.iter().map(|(code, kind)| (code.as_str(), *kind)))
        .map(|(code, kind)| CapabilityStatementRestResourceSearchParam {
            name: code.into(),
            definition: declaration::standard(name, code).map(|standard| standard.url.into()),
            r#type: kind.as_str().into(),
            documentation: match (chains, kind) {
                (Chains::Identifier, ParameterType::Reference) => Some(
                    format!(
                        "Chains: {code}.identifier, the patient's identifier resolved through the {}",
                        crate::facade::search::identifier::EXTENSION
                    )
                    .into(),
                ),
                _ => None,
            },
            ..CapabilityStatementRestResourceSearchParam::default()
        })
        .collect()
}

/// Returns the `rest.resource` entries, in type order: every type a program
/// maps, and every type only a `reference` mapping creates.
fn resources(
    programs: &Programs,
    search: &Catalog,
    chains: Chains,
    parties: Option<&PartySearch>,
) -> Vec<CapabilityStatementRestResource> {
    let mut entries: std::collections::BTreeMap<String, CapabilityStatementRestResource> = programs
        .resource_types()
        .into_iter()
        .map(|name| {
            let writes = Writes {
                create: programs.creates(&name),
                update: !programs.read_only(&name),
            };
            let entry = resource(&name, search, chains, writes);
            (name, entry)
        })
        .collect();
    for name in programs.created_types() {
        let entry = created_resource(&name);
        entries.insert(name, entry);
    }
    for loaded in programs.parties() {
        let name = String::from(loaded.program().resource().as_str());
        let entry = party_resource(&name, parties);
        entries.insert(name, entry);
    }
    entries.into_values().collect()
}

/// The type-level interactions a party type answers, over the ITS-REST 1.1.0
/// Demographic API, DEVELOPMENT.
///
/// The Demographic API has no search or list operation, so no `search-type`
/// is declared (no specification governs a party context: our own design).
const PARTY_INTERACTIONS: [&str; 6] = [
    "read",
    "vread",
    "history-instance",
    "create",
    "update",
    "delete",
];

/// Returns the `rest.resource` entry of a type a party program serves.
///
/// A type `parties` searches also takes `search-type` with exactly the
/// parameters its queries answer (`_id` always, `identifier` and `name` when
/// configured), each carrying the standard R4 parameter's canonical; the two
/// a query answers name the extension the search runs through.
/// A create of it may be conditional, since `If-None-Exist` runs that search, but for `name`.
fn party_resource(name: &str, parties: Option<&PartySearch>) -> CapabilityStatementRestResource {
    let queries = parties.and_then(|search| search.of_type(name));
    let searched = queries.is_some();
    let (documentation, search_param) = match queries {
        Some(queries) => (
            crate::facade::party::SEARCHED_DOCUMENTATION,
            queries
                .parameters()
                .into_iter()
                .map(|code| party_parameter(name, code))
                .collect(),
        ),
        None => (crate::facade::party::DOCUMENTATION, Vec::new()),
    };
    CapabilityStatementRestResource {
        r#type: name.into(),
        documentation: Some(documentation.into()),
        interaction: interactions(
            PARTY_INTERACTIONS
                .iter()
                .copied()
                .chain(searched.then_some(SEARCH_INTERACTION)),
        ),
        search_param,
        versioning: Some(VERSIONING.into()),
        read_history: Some(true.into()),
        update_create: Some(false.into()),
        conditional_create: Some(searched.into()),
        ..CapabilityStatementRestResource::default()
    }
}

/// Returns the `searchParam` entry of the party search parameter `code` on
/// the type `name`.
fn party_parameter(name: &str, code: &'static str) -> CapabilityStatementRestResourceSearchParam {
    let kind = if code == crate::facade::search::party::NAME {
        ParameterType::String
    } else {
        ParameterType::Token
    };
    let documentation = (code != crate::facade::search::party::ID).then(|| {
        format!(
            "Resolved through the {}",
            crate::facade::search::identifier::EXTENSION
        )
    });
    CapabilityStatementRestResourceSearchParam {
        name: code.into(),
        definition: declaration::standard(name, code).map(|standard| standard.url.into()),
        r#type: kind.as_str().into(),
        documentation: documentation.map(Into::into),
        ..CapabilityStatementRestResourceSearchParam::default()
    }
}

/// Returns the `rest.resource` entry of a type only a `reference` mapping
/// creates.
///
/// The facade answers such a resource on its own once the resource that
/// references it is answered, so the type takes `read` and `vread` and no
/// other interaction (no specification governs this: our own design).
fn created_resource(name: &str) -> CapabilityStatementRestResource {
    CapabilityStatementRestResource {
        r#type: name.into(),
        documentation: Some(CREATED_DOCUMENTATION.into()),
        interaction: interactions(CREATED_INTERACTIONS),
        versioning: Some(VERSIONING.into()),
        read_history: Some(true.into()),
        ..CapabilityStatementRestResource::default()
    }
}

/// Returns the `rest.resource.interaction` entries of `codes`, in order.
#[must_use]
pub fn interactions<'a>(
    codes: impl IntoIterator<Item = &'a str>,
) -> Vec<CapabilityStatementRestResourceInteraction> {
    codes
        .into_iter()
        .map(|code| CapabilityStatementRestResourceInteraction {
            code: code.into(),
            ..CapabilityStatementRestResourceInteraction::default()
        })
        .collect()
}

/// Returns the `rest.resource.searchParam` entries of `parameters`, each a
/// name, the canonical of its definition and its type, in order.
#[must_use]
pub fn declared_params(
    parameters: &[(&str, &str, &str)],
) -> Vec<CapabilityStatementRestResourceSearchParam> {
    parameters
        .iter()
        .map(
            |(name, definition, kind)| CapabilityStatementRestResourceSearchParam {
                name: (*name).into(),
                definition: Some((*definition).into()),
                r#type: (*kind).into(),
                ..CapabilityStatementRestResourceSearchParam::default()
            },
        )
        .collect()
}

/// The writes the programs of a type take.
#[derive(Clone, Copy)]
struct Writes {
    /// Whether a resource of the type can be created.
    create: bool,
    /// Whether one can be updated where it stands.
    update: bool,
}

/// Returns the `rest.resource` entry of one supported type, which declares
/// the writes its programs take and no other.
fn resource(
    name: &str,
    search: &Catalog,
    chains: Chains,
    writes: Writes,
) -> CapabilityStatementRestResource {
    let surface = search.surface(name);
    let searched = surface.as_ref().map(|_surface| SEARCH_INTERACTION);
    let interacting = RESOURCE_INTERACTIONS
        .iter()
        .copied()
        .filter(|code| match *code {
            CREATE => writes.create,
            UPDATE => writes.update,
            _ => true,
        });
    CapabilityStatementRestResource {
        r#type: name.into(),
        interaction: interactions(interacting.chain(searched)),
        search_param: surface.map_or_default(|surface| search_params(name, &surface, chains)),
        search_include: search.of_type(name).first().map_or_default(|declared| {
            declared
                .includes()
                .keys()
                .map(|code| format!("{name}:{code}").into())
                .collect()
        }),
        versioning: Some(VERSIONING.into()),
        read_history: Some(true.into()),
        update_create: Some(false.into()),
        conditional_create: Some(writes.create.into()),
        conditional_update: Some(writes.update.into()),
        operation: std::iter::once(("validate", VALIDATE_DEFINITION))
            .chain(
                (name == crate::facade::handlers::read::COMPOSITION)
                    .then_some(("document", DOCUMENT_DEFINITION)),
            )
            .map(
                |(code, definition)| CapabilityStatementRestResourceOperation {
                    name: code.into(),
                    definition: definition.into(),
                    ..CapabilityStatementRestResourceOperation::default()
                },
            )
            .collect(),
        ..CapabilityStatementRestResource::default()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Hl7v2, Operations, TOFHIR_DEFINITION, TOOPENEHR_DEFINITION, statement, statement_with,
    };
    use crate::facade::programs::Programs;

    /// Returns the implementation description of the statement `hl7v2` shapes.
    fn description(hl7v2: Hl7v2) -> Option<String> {
        statement_with(
            &Programs::default(),
            &crate::facade::search::Catalog::default(),
            "http://localhost:8080/fhir",
            Operations::Absent,
            hl7v2,
        )
        .implementation
        .and_then(|implementation| implementation.description.value)
    }

    #[test]
    fn the_hl7v2_face_is_named_only_when_it_is_configured() {
        let with = description(Hl7v2::Configured).expect("a description");
        assert!(with.contains("HL7 v2 face"), "{with}");
        assert!(with.contains("same identity"), "{with}");
        let without = description(Hl7v2::Absent).expect("a description");
        assert!(!without.contains("HL7 v2"), "{without}");
        assert!(
            with.starts_with(&without),
            "the sentence follows the description"
        );
    }

    #[test]
    fn an_empty_registry_names_no_resource_type() {
        let built = statement(
            &Programs::default(),
            "http://localhost:8080/fhir",
            Operations::Absent,
        );
        let rest = built.rest.first().expect("one rest entry");
        assert!(
            rest.resource.is_empty(),
            "a facade with no program names a resource type"
        );
        assert_eq!(Some("server"), rest.mode.value.as_deref());
    }

    #[test]
    fn the_statement_pins_the_release_and_the_media_types() {
        let built = statement(
            &Programs::default(),
            "http://localhost:8080/fhir",
            Operations::Absent,
        );
        assert_eq!(
            Some(crate::build_info::FHIR_VERSION),
            built.fhir_version.value.as_deref()
        );
        let formats: Vec<&str> = built
            .format
            .iter()
            .filter_map(|code| code.value.as_deref())
            .collect();
        assert!(formats.contains(&"application/fhir+json"), "{formats:?}");
    }

    #[test]
    fn the_system_level_interactions_are_transaction_and_batch() {
        let built = statement(
            &Programs::default(),
            "http://localhost:8080/fhir",
            Operations::Absent,
        );
        let codes: Vec<&str> = built
            .rest
            .first()
            .expect("one rest entry")
            .interaction
            .iter()
            .filter_map(|entry| entry.code.value.as_deref())
            .collect();
        assert_eq!(vec!["transaction", "batch"], codes);
    }

    #[test]
    fn two_readings_of_the_statement_are_identical() {
        let first = statement(
            &Programs::default(),
            "http://localhost:8080/fhir",
            Operations::Absent,
        );
        let second = statement(
            &Programs::default(),
            "http://localhost:8080/fhir",
            Operations::Absent,
        );
        assert_eq!(first, second);
    }

    /// Returns the names and definitions of the system-level operations.
    fn system_operations(operations: Operations) -> Vec<(String, String)> {
        statement(
            &Programs::default(),
            "http://localhost:8080/fhir",
            operations,
        )
        .rest
        .first()
        .expect("one rest entry")
        .operation
        .iter()
        .map(|entry| {
            (
                entry.name.value.clone().unwrap_or_default(),
                entry.definition.value.clone().unwrap_or_default(),
            )
        })
        .collect()
    }

    #[test]
    fn a_served_operations_lane_declares_both_system_level_operations() {
        assert_eq!(
            vec![
                (String::from("tofhir"), String::from(TOFHIR_DEFINITION)),
                (
                    String::from("toopenehr"),
                    String::from(TOOPENEHR_DEFINITION)
                ),
            ],
            system_operations(Operations::Served)
        );
    }

    #[test]
    fn an_absent_operations_lane_declares_no_system_level_operation() {
        assert_eq!(
            system_operations(Operations::Absent),
            Vec::<(String, String)>::new()
        );
    }
}
