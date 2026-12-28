// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The number of the order of a medicine, which a read shows in `basedOn`: what an update that
//! leaves it out says, and that the name of a record is never stored as one.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use serde_json::json;

use super::annex_x_stored;
use super::group_named;
use super::medicines::order_at;
use super::parts::as_read;
use super::parts::medicine;
use super::parts::sent;
use super::parts::tells_what_went;
use super::shared::Holds;
use super::shared::stored;

#[tokio::test]
async fn an_update_that_leaves_the_order_out_names_its_number() -> Result<(), Box<dyn Error>> {
    let answered = sent(medicine().await?, |_| ()).await?;
    let committed = answered.committed().await?.to_string();
    assert!(!committed.contains("SYN-ORDER"), "{committed}");
    assert!(committed.contains("Invented guidance"), "{committed}");
    let names = ["number of the order"];
    tells_what_went(&answered, &names, "MedicationStatement.basedOn");
    Ok(())
}

#[tokio::test]
async fn an_order_without_a_number_gets_none_when_it_is_sent_back() -> Result<(), Box<dyn Error>> {
    const ENTRY: &str = "0b7d5c3e-0000-4000-8000-000000000002";
    for is_back in [true, false] {
        let harness = annex_x_stored().await?;
        let group = group_named("EHDSMedicationUse")?;
        let mut stood = stored(&harness, &group, Holds::Alone)?;
        let at = order_at(&stood).ok_or("the order")?;
        let order = stood.pointer_mut(&at).ok_or("the order")?;
        order["uid"] = json!({ "_type": "HIER_OBJECT_ID", "value": ENTRY });
        let (stood, read) = as_read((harness, stood, group)).await?;
        let named = read["basedOn"].to_string();
        assert!(named.contains(ENTRY), "the entry names the order: {read}");
        let answered = sent(stood, |statement| {
            if is_back {
                *statement = read;
            }
        })
        .await?;
        let committed = answered.committed().await?;
        let order = committed.pointer(&at).ok_or("the order")?;
        assert_eq!(order["uid"]["value"], ENTRY, "{order}");
        assert!(
            !order["protocol"].to_string().contains("at0004"),
            "no number: {order}"
        );
        tells_what_went(&answered, &[], "");
    }
    Ok(())
}
