// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Two medicines of one patient summary, one asserted on a date and one with no
//! date: the date is that of the one medicine alone (#3338).

use std::error::Error;

use http::StatusCode;

use super::Group;
use super::VERSION_ONE;
use super::annex_x;
use super::composition_of;
use super::entry_row;
use super::get;
use super::group_named;
use super::matches;
use super::mount_read;
use super::mount_rows;

/// The date the one medicine was asserted on.
const ASSERTED: &str = "2019-03-01";

/// Returns the medicine with the SNOMED CT code `code`, asserted on `date`.
fn medicine(code: &str, date: Option<&str>) -> Result<Group, Box<dyn Error>> {
    let mut group = group_named("EHDSMedicationUse")?;
    group.resource["contained"][0]["code"]["coding"][0]["code"] = code.into();
    if let Some(date) = date {
        group.resource["dateAsserted"] = date.into();
    }
    Ok(group)
}

#[tokio::test]
async fn the_date_of_one_medicine_is_neither_that_of_another_nor_of_the_summary()
-> Result<(), Box<dyn Error>> {
    for dates in [[Some(ASSERTED), None], [None, Some(ASSERTED)]] {
        let harness = annex_x().await?;
        let codes = ["387517004", "387458008"];
        let first = medicine(codes[0], dates[0])?;
        let second = composition_of(&harness, &medicine(codes[1], dates[1])?);
        let mut composition = composition_of(&harness, &first);
        for built in [&composition, &second] {
            let start = &built["context"]["start_time"]["value"];
            assert!(
                start
                    .as_str()
                    .is_some_and(|start| !start.starts_with(ASSERTED)),
                "the summary has a time of its own: {start}"
            );
        }
        composition["content"][0]["items"]
            .as_array_mut()
            .ok_or("the summary holds its medicines")?
            .push(second["content"][0]["items"][0].clone());
        mount_rows(&harness.cdr, &[entry_row(&composition, first.archetype)?]).await;
        mount_read(&harness.cdr, VERSION_ONE, &composition).await;
        let (status, body) = get(
            &harness,
            "MedicationStatement?patient=Patient/p-1&_include=MedicationStatement:medication",
        )
        .await?;
        assert_eq!(StatusCode::OK, status, "{body}");
        let mut read: Vec<Option<&str>> = matches(&body)
            .iter()
            .map(|entry| entry["resource"]["dateAsserted"].as_str())
            .collect();
        read.sort_unstable();
        assert_eq!(vec![None, Some(ASSERTED)], read, "{body}");
        // Each one alone says which medicine the date is of.
        for (code, date) in codes.into_iter().zip(dates) {
            let read = super::serve(&medicine(code, date)?).await?;
            assert_eq!(date, read["dateAsserted"].as_str(), "{read}");
        }
    }
    Ok(())
}
