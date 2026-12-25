// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The OMOCL sets of the server itself: the published library runs when a load
//! is set up and no OMOCL file is named, and every refusal.

use ferrobridge_server::config::Config;
use ferrobridge_server::config::Process;
use ferrobridge_server::config::error::Error;
use ferrobridge_server::mappings::shipped::omop::OmoclSet;
use std::collections::BTreeMap;

use super::refusal;

/// An `[etl]` section with the composition query of a load from the CDR.
const LOAD: &str = "[etl]\naql = \"SELECT e/ehr_id/value AS ehr_id, v/uid/value AS version_uid, c AS composition FROM EHR e CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c ORDER BY v/uid/value\"\ntype_concept_id = 32817\nobservation_period_type_concept_id = 32817\ntime_zone = \"UTC\"\n\n";

/// Returns the shipped sets the configuration `text` runs.
fn sets(text: &str) -> Result<Vec<OmoclSet>, Box<dyn std::error::Error>> {
    Ok(Config::from_sources(Some(text), &BTreeMap::new())?
        .resolve(Process::Server)?
        .shipped_omocl)
}

#[test]
fn a_load_that_names_no_file_runs_the_published_library() -> Result<(), Box<dyn std::error::Error>>
{
    assert_eq!(vec![OmoclSet::Library], sets(LOAD)?);
    Ok(())
}

#[test]
fn a_named_directory_an_empty_list_or_no_load_runs_no_shipped_set()
-> Result<(), Box<dyn std::error::Error>> {
    for text in [
        format!("{LOAD}[mappings]\nomocl = \"/srv/omocl\"\n"),
        format!("{LOAD}[mappings]\nshipped_omocl = []\n"),
        String::new(),
    ] {
        assert!(sets(&text)?.is_empty(), "{text}");
    }
    Ok(())
}

#[test]
fn the_named_sets_run_in_the_order_written() -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(
        vec![OmoclSet::Library, OmoclSet::KdsPerson],
        sets("[mappings]\nshipped_omocl = [\"library\", \"kds-person\"]\n")?
    );
    Ok(())
}

#[test]
fn an_unknown_set_and_a_set_named_twice_are_refused() -> Result<(), Box<dyn std::error::Error>> {
    for (names, refused) in [
        ("\"corpus\"", "corpus"),
        ("\"library\", \"library\"", "library"),
    ] {
        let error = refusal(&format!("[mappings]\nshipped_omocl = [{names}]\n"))?;
        assert!(
            matches!(&error, Error::ShippedOmocl { name, known, .. }
                if name == refused && known == "kds-person, library"),
            "{error:?}"
        );
    }
    Ok(())
}
