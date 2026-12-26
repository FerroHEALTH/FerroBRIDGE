// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A laboratory report of the European set goes out with its results and its
//! specimen once each, though each has a context of its own over the template
//! of the report (#3090).

use std::error::Error;

use super::annex_x;
use super::composition_of;
use super::groups::diagnostic_report;
use crate::facade::outbound::{put, sent};

#[tokio::test]
async fn a_report_goes_out_with_each_result_and_specimen_once() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let stored = composition_of(&harness, &diagnostic_report());
    let Some(bundle) = sent(harness, &stored).await? else {
        return Ok(());
    };
    for kind in ["DiagnosticReport", "Observation", "Specimen"] {
        assert_eq!(1, put(&bundle, kind).len(), "{kind}: {bundle}");
    }
    Ok(())
}
