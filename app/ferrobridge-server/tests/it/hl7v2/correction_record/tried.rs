// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A correction that is tried: it shows the report as a delivery would leave
//! it, and the record stays as it is.

use std::error::Error;

use ferrobridge_operator_api::trial::Tried;
use ihe_atna::user::OnBehalfOf;
use serde_json::Value;

use super::{CORRECTED, Laboratory, Oru, PANEL, POTASSIUM, SODIUM, analyte, analytes};

impl Laboratory {
    /// Tries `oru` and returns what the trial found.
    pub(super) async fn tried(&self, oru: Oru<'_>) -> Result<Tried, Box<dyn Error>> {
        Ok(self
            .serving
            .face
            .try_message(&self.source, oru.message().as_bytes(), &OnBehalfOf::System)
            .await?)
    }
}

#[tokio::test]
async fn a_tried_correction_shows_the_whole_report_and_changes_nothing()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let before = laboratory.report().await?;

    let found = laboratory.tried(CORRECTED).await?;
    assert!(found.refused.is_none(), "{found:?}");
    let [composed] = found.compositions.as_slice() else {
        return Err(format!("{} compositions, not one", found.compositions.len()).into());
    };
    let composition: Value = serde_json::from_str(composed.composition.get())?;
    assert_eq!(
        vec![
            analyte(POTASSIUM, 4.5, "Corrected"),
            analyte(SODIUM, 140.0, "Final"),
        ],
        analytes(&composition)?
    );
    assert_eq!(
        before,
        laboratory.report().await?,
        "the record is as it was"
    );

    laboratory.accepted(CORRECTED).await?;
    assert_eq!(
        "2",
        laboratory.report().await?.0,
        "the delivery still makes it"
    );
    let again = laboratory
        .tried(Oru {
            control: "ORU-3",
            ..CORRECTED
        })
        .await?;
    assert!(again.refused.is_none(), "{again:?}");
    assert!(again.repeated, "the record says it already");
    Ok(())
}
