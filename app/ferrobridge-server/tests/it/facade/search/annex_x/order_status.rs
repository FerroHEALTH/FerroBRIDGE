// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A laboratory order in each status R4 gives a request: it is written, stored
//! with that status and read back with it (#3237).

use std::error::Error;

use super::annex_x;
use super::composition_of;
use super::groups::group_service_request;
use super::node_of;
use super::serve;

#[tokio::test]
async fn each_status_of_an_order_is_stored_and_read_back() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    for status in [
        "draft",
        "active",
        "on-hold",
        "revoked",
        "completed",
        "entered-in-error",
        "unknown",
    ] {
        let mut group = group_service_request();
        group.resource["status"] = status.into();
        let composition = composition_of(&harness, &group);
        let stored = node_of(&composition, "at0127").ok_or("the status")?;
        assert_eq!(
            Some(status),
            stored["value"]["defining_code"]["code_string"].as_str(),
            "{stored}"
        );
        let read = serve(&group).await?;
        assert_eq!(Some(status), read["status"].as_str(), "{read}");
    }
    Ok(())
}
