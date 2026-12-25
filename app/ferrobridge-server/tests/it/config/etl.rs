// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `[cdm]` and `[etl]` configuration: the schema names, the person
//! policy, and the two queries checked when the configuration loads.

use ferrobridge_server::aql::AqlError;
use ferrobridge_server::config::Config;
use ferrobridge_server::config::DeletionPolicy;
use ferrobridge_server::config::Process;
use ferrobridge_server::config::error::Error;
use ferrobridge_server::structuremap::engine::vocabulary::Systems;
use std::collections::BTreeMap;

/// An `[etl]` section with every required key and a composition query that
/// carries the four projections and an order.
const ETL: &str = r#"
[etl]
aql = "SELECT e/ehr_id/value AS ehr_id, vo/uid/value AS versioned_object_uid, v/uid/value AS version_uid, c AS composition FROM EHR e CONTAINS VERSIONED_OBJECT vo CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c ORDER BY v/uid/value"
type_concept_id = 32817
observation_period_type_concept_id = 32880
time_zone = "UTC"
"#;

/// A visit query with the four projections.
const VISITS: &str = "SELECT e/ehr_id/value AS ehr_id, c/name/value AS visit_source, c/context/start_time/value AS visit_start, c/context/end_time/value AS visit_end, v/uid/value AS visit_version FROM EHR e CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c ORDER BY c/context/start_time/value, v/uid/value";

/// Resolves `text`, returning the refusal.
fn refusal(text: &str) -> Result<Error, Box<dyn std::error::Error>> {
    match Config::from_sources(Some(text), &BTreeMap::new())?.resolve(Process::Server) {
        Ok(_) => Err("the configuration resolved".into()),
        Err(error) => Ok(error),
    }
}

#[test]
fn the_cdm_section_defaults_its_schemas_and_policy() -> Result<(), Box<dyn std::error::Error>> {
    let text = "[cdm]\nurl = \"postgres://127.0.0.1:1/cdm?sslmode=disable\"\n";
    let settings = Config::from_sources(Some(text), &BTreeMap::new())?.resolve(Process::Server)?;
    let cdm = settings.cdm.as_ref().ok_or("the CDM lane is on")?;
    assert_eq!("cdm", cdm.schema.as_str());
    assert_eq!("ferrobridge", cdm.bridge_schema.as_str());
    // OMOP CDM v5.4 `person.year_of_birth` (`OMOP_CDMv5.4_Field_Level.csv`): "If no year
    // of birth is available all the person's data should be dropped from the CDM instance".
    assert_eq!(
        omop_cdm::writer::input::PersonPolicy::Existing,
        cdm.person_policy,
        "the default is the CDM's convention"
    );
    Ok(())
}

#[test]
fn a_schema_that_is_no_identifier_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>> {
    let error = refusal(
        "[cdm]\nurl = \"postgres://127.0.0.1:1/cdm?sslmode=disable\"\nbridge_schema = \"bridge; drop\"\n",
    )?;
    match &error {
        Error::Schema { key, .. } => assert_eq!("cdm.bridge_schema", key),
        other => return Err(format!("expected a schema error, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn an_unknown_person_policy_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>> {
    let error = refusal(
        "[cdm]\nurl = \"postgres://127.0.0.1:1/cdm?sslmode=disable\"\nperson_policy = \"merge\"\n",
    )?;
    assert!(matches!(error, Error::PersonPolicy { .. }), "{error:?}");
    Ok(())
}

#[test]
fn an_etl_section_resolves_with_its_query_checked() -> Result<(), Box<dyn std::error::Error>> {
    let settings = Config::from_sources(Some(ETL), &BTreeMap::new())?.resolve(Process::Server)?;
    let etl = settings.etl.as_ref().ok_or("the ETL is configured")?;
    assert_eq!(32817, etl.type_concept_id);
    assert_eq!(32880, etl.observation_period_type_concept_id);
    assert_eq!(
        Some(2),
        etl.compositions
            .as_ref()
            .and_then(|query| query.column("version_uid"))
    );
    assert_eq!(100, etl.page_size.rows(), "the default page");
    assert!(etl.visits.is_none());
    Ok(())
}

#[test]
fn a_composition_query_without_its_projections_refuses_to_boot()
-> Result<(), Box<dyn std::error::Error>> {
    for (alias, projection) in [
        ("AS ehr_id", "ehr_id"),
        ("AS version_uid", "version_uid"),
        ("AS composition", "composition"),
    ] {
        let error = refusal(&ETL.replace(alias, "AS other"))?;
        match &error {
            Error::Aql { key, source } => {
                assert_eq!("etl.aql", key);
                assert!(
                    matches!(**source, AqlError::Missing { projection: missing, .. } if missing == projection),
                    "{projection}: {source:?}"
                );
            }
            other => return Err(format!("expected an AQL refusal, got {other:?}").into()),
        }
    }
    Ok(())
}

#[test]
fn a_composition_query_without_the_versioned_object_uid_boots()
-> Result<(), Box<dyn std::error::Error>> {
    let text = ETL.replace("vo/uid/value AS versioned_object_uid, ", "");
    let settings = Config::from_sources(Some(&text), &BTreeMap::new())?.resolve(Process::Server)?;
    let etl = settings.etl.as_ref().ok_or("the ETL is configured")?;
    assert_eq!(
        None,
        etl.compositions
            .as_ref()
            .and_then(|query| query.column("versioned_object_uid"))
    );
    assert_eq!(
        Some(1),
        etl.compositions
            .as_ref()
            .and_then(|query| query.column("version_uid"))
    );
    Ok(())
}

#[test]
fn a_composition_query_without_an_order_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>>
{
    let error = refusal(&ETL.replace(" ORDER BY v/uid/value", ""))?;
    match &error {
        Error::Aql { source, .. } => {
            assert!(matches!(**source, AqlError::Unordered { .. }), "{source:?}");
        }
        other => return Err(format!("expected an AQL refusal, got {other:?}").into()),
    }
    Ok(())
}

// NOTE: QUERY AQL 1.1.0 §6 leaves a query's version scope open without
// LATEST_VERSION, and a deletion is a version with Void data (RM Common §6.2.5).
// NOTE: openEHR RM Common 1.1.0 §6 (Contributions): every version of one
// contribution carries its commit time, so that order alone leaves ties.
#[test]
fn a_composition_query_ordered_by_the_commit_instant_alone_refuses_to_boot()
-> Result<(), Box<dyn std::error::Error>> {
    let error = refusal(&ETL.replace(
        " ORDER BY v/uid/value",
        " ORDER BY v/commit_audit/time_committed/value",
    ))?;
    match &error {
        Error::Aql { key, source } => {
            assert_eq!("etl.aql", key);
            assert!(matches!(**source, AqlError::Unkeyed { .. }), "{source:?}");
            assert!(source.to_string().contains("v/uid/value"), "{source}");
        }
        other => return Err(format!("expected an AQL refusal, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn a_composition_query_over_every_version_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>>
{
    let error = refusal(&ETL.replace("VERSION v[LATEST_VERSION]", "VERSION v"))?;
    match &error {
        Error::Aql { key, source } => {
            assert_eq!("etl.aql", key);
            assert!(matches!(**source, AqlError::Unscoped { .. }), "{source:?}");
        }
        other => return Err(format!("expected an AQL refusal, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn a_visit_query_over_every_version_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>> {
    let query = VISITS.replace("CONTAINS VERSION v[LATEST_VERSION] ", "");
    let error = refusal(&format!(
        "{ETL}\n[etl.visits]\naql = \"{query}\"\nvisit_concept_id = 9201\nvisit_type_concept_id = 32817\n"
    ))?;
    match &error {
        Error::Aql { key, source } => {
            assert_eq!("etl.visits.aql", key);
            assert!(matches!(**source, AqlError::Unscoped { .. }), "{source:?}");
        }
        other => return Err(format!("expected an AQL refusal, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn a_visit_query_naming_since_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>> {
    let query = VISITS.replace(
        " ORDER BY",
        " WHERE v/commit_audit/time_committed/value > $since ORDER BY",
    );
    let error = refusal(&format!(
        "{ETL}\n[etl.visits]\naql = \"{query}\"\nvisit_concept_id = 9201\nvisit_type_concept_id = 32817\n"
    ))?;
    match &error {
        Error::Aql { key, source } => {
            assert_eq!("etl.visits.aql", key);
            assert!(matches!(**source, AqlError::Windowed { .. }), "{source:?}");
            assert!(source.to_string().contains("$since"), "{source}");
        }
        other => return Err(format!("expected an AQL refusal, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn a_visit_query_naming_no_since_boots() -> Result<(), Box<dyn std::error::Error>> {
    let text = format!(
        "{ETL}\n[etl.visits]\naql = \"{VISITS}\"\nvisit_concept_id = 9201\nvisit_type_concept_id = 32817\n"
    );
    let settings = Config::from_sources(Some(&text), &BTreeMap::new())?.resolve(Process::Server)?;
    let etl = settings.etl.as_ref().ok_or("the ETL is configured")?;
    let visits = etl.visits.as_ref().ok_or("the visits are configured")?;
    assert_eq!(Some(0), visits.query.column("ehr_id"));
    Ok(())
}

#[test]
fn a_visit_query_that_does_not_parse_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>> {
    let error = refusal(&format!(
        "{ETL}\n[etl.visits]\naql = \"SELECT FROM\"\nvisit_concept_id = 9201\nvisit_type_concept_id = 32817\n"
    ))?;
    match &error {
        Error::Aql { key, source } => {
            assert_eq!("etl.visits.aql", key);
            assert!(matches!(**source, AqlError::Parse { .. }), "{source:?}");
        }
        other => return Err(format!("expected an AQL refusal, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn a_visit_query_without_its_four_projections_refuses_to_boot()
-> Result<(), Box<dyn std::error::Error>> {
    for (alias, projection) in [
        ("AS ehr_id", "ehr_id"),
        ("AS visit_source", "visit_source"),
        ("AS visit_start", "visit_start"),
        ("AS visit_end", "visit_end"),
    ] {
        let query = VISITS.replace(alias, "AS other");
        let error = refusal(&format!(
            "{ETL}\n[etl.visits]\naql = \"{query}\"\nvisit_concept_id = 9201\nvisit_type_concept_id = 32817\n"
        ))?;
        match &error {
            Error::Aql { source, .. } => assert!(
                matches!(**source, AqlError::Missing { projection: missing, .. } if missing == projection),
                "{projection}: {source:?}"
            ),
            other => return Err(format!("expected an AQL refusal, got {other:?}").into()),
        }
    }
    Ok(())
}

#[test]
fn a_visit_section_without_its_concepts_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>>
{
    let error = refusal(&format!("{ETL}\n[etl.visits]\naql = \"{VISITS}\"\n"))?;
    match &error {
        Error::Missing { key } => assert_eq!("etl.visits.visit_concept_id", key),
        other => return Err(format!("expected a missing key, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn an_etl_section_without_a_type_concept_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>>
{
    let error = refusal(&ETL.replace("\ntype_concept_id = 32817", ""))?;
    match &error {
        Error::Missing { key } => assert_eq!("etl.type_concept_id", key),
        other => return Err(format!("expected a missing key, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn a_page_size_of_zero_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>> {
    let error = refusal(&format!("{ETL}page_size = 0\n"))?;
    assert!(matches!(error, Error::PageSize { .. }), "{error:?}");
    Ok(())
}

#[test]
fn the_deletion_policy_defaults_to_remove() -> Result<(), Box<dyn std::error::Error>> {
    let settings = Config::from_sources(Some(ETL), &BTreeMap::new())?.resolve(Process::Server)?;
    let etl = settings.etl.as_ref().ok_or("the ETL is configured")?;
    assert_eq!(DeletionPolicy::Remove, etl.deletions);
    Ok(())
}

#[test]
fn the_report_deletion_policy_resolves() -> Result<(), Box<dyn std::error::Error>> {
    let text = format!("{ETL}deletions = \"report\"\n");
    let settings = Config::from_sources(Some(&text), &BTreeMap::new())?.resolve(Process::Server)?;
    let etl = settings.etl.as_ref().ok_or("the ETL is configured")?;
    assert_eq!(DeletionPolicy::Report, etl.deletions);
    Ok(())
}

#[test]
fn an_unknown_deletion_policy_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>> {
    let error = refusal(&format!("{ETL}deletions = \"ignore\"\n"))?;
    match &error {
        Error::Deletions { key, value } => {
            assert_eq!("etl.deletions", key);
            assert_eq!("ignore", value);
        }
        other => return Err(format!("expected a deletion policy refusal, got {other:?}").into()),
    }
    Ok(())
}

/// Returns `ETL` with `table` under `[etl.vocabulary_aliases]`.
fn with_aliases(table: &str) -> String {
    format!("{ETL}[etl.vocabulary_aliases]\n{table}\n")
}

#[test]
fn the_default_aliases_read_the_terminologies_the_laboratory_compositions_name()
-> Result<(), Box<dyn std::error::Error>> {
    let settings = Config::from_sources(Some(ETL), &BTreeMap::new())?.resolve(Process::Server)?;
    let etl = settings.etl.as_ref().ok_or("the ETL is configured")?;
    assert_eq!("LOINC", etl.aliases.vocabulary_of("LOINC"));
    assert_eq!("SNOMED", etl.aliases.vocabulary_of("SNOMED-CT"));
    assert_eq!("FB-SOURCE", etl.aliases.vocabulary_of("FB-SOURCE"));
    Ok(())
}

#[test]
fn a_table_of_aliases_resolves_over_the_defaults() -> Result<(), Box<dyn std::error::Error>> {
    let text = with_aliases(
        "\"http://terminology.hl7.org/CodeSystem/v2-0001\" = \"Gender\"\n\
         \"urn:oid:2.16.840.1.113883.6.1\" = \"LOINC\"\n\
         \"SNOMED-CT\" = \"FB-SNOMED\"",
    );
    let settings = Config::from_sources(Some(&text), &BTreeMap::new())?.resolve(Process::Server)?;
    let aliases = &settings
        .etl
        .as_ref()
        .ok_or("the ETL is configured")?
        .aliases;
    assert_eq!(
        "Gender",
        aliases.vocabulary_of("http://terminology.hl7.org/CodeSystem/v2-0001")
    );
    assert_eq!(
        "LOINC",
        aliases.vocabulary_of("urn:oid:2.16.840.1.113883.6.1")
    );
    assert_eq!("FB-SNOMED", aliases.vocabulary_of("SNOMED-CT"));
    assert_eq!("LOINC", aliases.vocabulary_of("LOINC"), "a default stays");
    Ok(())
}

#[test]
fn the_site_states_the_vocabularies_of_a_code_system() -> Result<(), Box<dyn std::error::Error>> {
    let bare = Config::from_sources(Some(ETL), &BTreeMap::new())?.resolve(Process::Server)?;
    let etl = bare.etl.as_ref().ok_or("the ETL is configured")?;
    assert_eq!(
        Systems::default(),
        etl.code_systems,
        "the bridge holds no list of its own"
    );
    let text = format!(
        "{ETL}[etl.code_systems]\n\"https://example.org/a\" = [\"A\", \"B\"]\n\"https://example.org/none\" = []\n"
    );
    let settings = Config::from_sources(Some(&text), &BTreeMap::new())?.resolve(Process::Server)?;
    let etl = settings.etl.as_ref().ok_or("the ETL is configured")?;
    assert_eq!(
        Systems::default()
            .with("https://example.org/a", "A")
            .with("https://example.org/a", "B")
            .without("https://example.org/none"),
        etl.code_systems
    );
    Ok(())
}

#[test]
fn a_code_system_that_states_nothing_usable_refuses_to_boot()
-> Result<(), Box<dyn std::error::Error>> {
    let error = |row: &str| refusal(&format!("{ETL}[etl.code_systems]\n{row}\n"));
    assert!(matches!(
        error("\"\" = [\"A\"]")?,
        Error::AliasTerminology { key } if key == "etl.code_systems"
    ));
    assert!(matches!(
        error("\"https://example.org/a\" = [\"\"]")?,
        Error::Missing { key } if key == "etl.code_systems.\"https://example.org/a\""
    ));
    // OMOP CDM v5.4 `VOCABULARY.vocabulary_id` is `varchar(20)`.
    assert!(matches!(
        error("\"https://example.org/a\" = [\"A-VOCABULARY-OF-21-CH\"]")?,
        Error::AliasVocabulary { value, .. } if value == "A-VOCABULARY-OF-21-CH"
    ));
    Ok(())
}

#[test]
fn an_alias_with_an_empty_terminology_id_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>>
{
    let error = refusal(&with_aliases("\"\" = \"Gender\""))?;
    match &error {
        Error::AliasTerminology { key } => assert_eq!("etl.vocabulary_aliases", key),
        other => return Err(format!("expected an alias refusal, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn an_alias_with_an_empty_vocabulary_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>> {
    let error = refusal(&with_aliases("\"urn:oid:2.16.840.1.113883.6.1\" = \"\""))?;
    match &error {
        Error::Missing { key } => {
            assert_eq!(
                "etl.vocabulary_aliases.\"urn:oid:2.16.840.1.113883.6.1\"",
                key
            );
        }
        other => return Err(format!("expected a missing vocabulary, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn an_alias_to_a_vocabulary_wider_than_the_cdm_column_refuses_to_boot()
-> Result<(), Box<dyn std::error::Error>> {
    // OMOP CDM v5.4 `VOCABULARY.vocabulary_id` is `varchar(20)`.
    let error = refusal(&with_aliases("\"LOCAL\" = \"A-VOCABULARY-OF-21-CH\""))?;
    match &error {
        Error::AliasVocabulary { key, value, .. } => {
            assert_eq!("etl.vocabulary_aliases.\"LOCAL\"", key);
            assert_eq!("A-VOCABULARY-OF-21-CH", value);
        }
        other => return Err(format!("expected an alias refusal, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn an_alias_that_is_no_string_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>> {
    let error = Config::from_sources(Some(&with_aliases("\"LOCAL\" = 7")), &BTreeMap::new())
        .err()
        .ok_or("an alias of 7 resolved")?;
    let Error::Parse { source } = &error else {
        return Err(format!("expected a parse error, got {error:?}").into());
    };
    assert!(source.to_string().contains("LOCAL"), "{source}");
    Ok(())
}

#[test]
fn the_quality_checks_are_off_by_default_and_switch_on() -> Result<(), Box<dyn std::error::Error>> {
    let settings = Config::from_sources(Some(ETL), &BTreeMap::new())?.resolve(Process::Server)?;
    let etl = settings.etl.as_ref().ok_or("the ETL is configured")?;
    assert!(!etl.quality_checks);
    let text = format!("{ETL}quality_checks = true\n");
    let settings = Config::from_sources(Some(&text), &BTreeMap::new())?.resolve(Process::Server)?;
    let etl = settings.etl.as_ref().ok_or("the ETL is configured")?;
    assert!(etl.quality_checks);
    Ok(())
}

/// A `[cdm]` section with `pseudonymisation` as its pseudonymisation table.
fn pseudonymised(pseudonymisation: &str) -> String {
    format!(
        "[cdm]\nurl = \"postgres://127.0.0.1:1/cdm?sslmode=disable\"\n\
         [cdm.pseudonymisation]\n{pseudonymisation}"
    )
}

#[test]
fn the_pseudonymisation_is_off_until_its_section_is_present()
-> Result<(), Box<dyn std::error::Error>> {
    let text = "[cdm]\nurl = \"postgres://127.0.0.1:1/cdm?sslmode=disable\"\n";
    let settings = Config::from_sources(Some(text), &BTreeMap::new())?.resolve(Process::Server)?;
    let cdm = settings.cdm.as_ref().ok_or("the CDM lane is on")?;
    assert!(cdm.pseudonymiser.is_none());
    Ok(())
}

#[test]
fn a_pseudonymisation_key_file_is_read_and_its_pseudonyms_follow_the_key()
-> Result<(), Box<dyn std::error::Error>> {
    let mut file = tempfile::NamedTempFile::new()?;
    std::io::Write::write_all(&mut file, b"ferrobridge-synthetic-test-key-1\n")?;
    let text = pseudonymised(&format!(
        "key_file = {:?}\ndate_shift_days = 30\n",
        file.path()
    ));
    let settings = Config::from_sources(Some(&text), &BTreeMap::new())?.resolve(Process::Server)?;
    let cdm = settings.cdm.as_ref().ok_or("the CDM lane is on")?;
    let pseudonymiser = cdm.pseudonymiser.as_ref().ok_or("pseudonymisation is on")?;
    let expected =
        omop_cdm::writer::pseudonym::Pseudonymiser::new(b"ferrobridge-synthetic-test-key-1", 30)?;
    assert_eq!(
        expected.pseudonym("ehr-1"),
        pseudonymiser.pseudonym("ehr-1")
    );
    assert_eq!(expected.shift("ehr-1"), pseudonymiser.shift("ehr-1"));
    Ok(())
}

#[test]
fn the_derived_tables_rebuild_the_owned_persons_unless_the_whole_table_is_named()
-> Result<(), Box<dyn std::error::Error>> {
    let settings = Config::from_sources(Some(ETL), &BTreeMap::new())?.resolve(Process::Server)?;
    let etl = settings.etl.as_ref().ok_or("the ETL is configured")?;
    assert_eq!(omop_cdm::derived::Scope::OwnedPersons, etl.derived_tables);
    let text = format!("{ETL}derived_tables = \"whole_table\"\n");
    let settings = Config::from_sources(Some(&text), &BTreeMap::new())?.resolve(Process::Server)?;
    let etl = settings.etl.as_ref().ok_or("the ETL is configured")?;
    assert_eq!(omop_cdm::derived::Scope::WholeTable, etl.derived_tables);
    Ok(())
}

#[test]
fn a_short_pseudonymisation_key_refuses_to_boot_naming_the_section()
-> Result<(), Box<dyn std::error::Error>> {
    let error = refusal(&pseudonymised("key = \"too-short\"\n"))?;
    match &error {
        Error::Pseudonymisation { key, .. } => assert_eq!("cdm.pseudonymisation", key),
        other => return Err(format!("expected a pseudonymisation error, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn a_pseudonymisation_section_with_no_key_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>>
{
    let error = refusal(&pseudonymised("date_shift_days = 10\n"))?;
    match &error {
        Error::Missing { key } => assert_eq!("cdm.pseudonymisation.key", key),
        other => return Err(format!("expected a missing key, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn an_unknown_derived_tables_scope_is_refused_naming_the_key()
-> Result<(), Box<dyn std::error::Error>> {
    let text = format!("{ETL}derived_tables = \"everything\"\n");
    let refusal = Config::from_sources(Some(&text), &BTreeMap::new())?
        .resolve(Process::Server)
        .err()
        .ok_or("the scope is refused")?;
    assert!(
        refusal
            .to_string()
            .contains("etl.derived_tables is `everything`"),
        "{refusal}"
    );
    Ok(())
}

#[test]
fn etl_fhir_names_the_source_it_lacks() -> Result<(), Box<dyn std::error::Error>> {
    let settings = Config::from_sources(Some(ETL), &BTreeMap::new())?.resolve(Process::Server)?;
    let missing = ferrobridge_server::etl::job::missing_fhir_section(&settings)
        .ok_or("the source is missing")?;
    assert!(
        missing.contains("[etl] source") && missing.contains("\"clinic-a\""),
        "{missing}"
    );
    let text = format!("{ETL}source = \"clinic-a\"\n");
    let settings = Config::from_sources(Some(&text), &BTreeMap::new())?.resolve(Process::Server)?;
    assert_eq!(
        Some("a [cdm] section"),
        ferrobridge_server::etl::job::missing_fhir_section(&settings),
        "the source is there, and the next section is named"
    );
    Ok(())
}

#[test]
fn a_blank_source_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>> {
    let error = refusal(&format!("{ETL}source = \"  \"\n"))?;
    assert!(
        matches!(&error, Error::Missing { key } if key == "etl.source"),
        "{error:?}"
    );
    Ok(())
}

#[test]
fn a_time_zone_the_iana_database_lacks_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>> {
    let error = refusal(&ETL.replace("\"UTC\"", "\"Europe/Atlantis\""))?;
    assert!(
        matches!(&error, Error::TimeZone { key, .. } if key == "etl.time_zone"),
        "{error:?}"
    );
    Ok(())
}

#[test]
fn an_etl_section_with_no_time_zone_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>> {
    let error = refusal(&ETL.replace("time_zone = \"UTC\"\n", ""))?;
    assert!(
        matches!(&error, Error::Missing { key } if key == "etl.time_zone"),
        "{error:?}"
    );
    Ok(())
}
