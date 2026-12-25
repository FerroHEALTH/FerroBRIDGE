// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A dose given, one begun and stopped, and one never given.
//!
//! `ACTION.medication.v1` has a careflow step for each, and a reader has to
//! tell them apart: what a patient got in part is in the body.

use std::error::Error;

use super::annex_x;
use super::composition_of;
use super::groups::doses;
use super::node_of;
use super::serve;

#[tokio::test]
async fn each_dose_is_stored_at_its_own_step() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    for (group, step, name) in doses() {
        let composition = composition_of(&harness, &group);
        let action = node_of(&composition, group.archetype).ok_or("the action")?;
        let careflow = &action["ism_transition"]["careflow_step"];
        assert_eq!(
            Some(step),
            careflow["defining_code"]["code_string"].as_str(),
            "{}",
            group.name
        );
        assert_eq!(Some(name), careflow["value"].as_str(), "{}", group.name);
    }
    Ok(())
}

#[tokio::test]
async fn each_dose_is_read_back_as_it_was_sent() -> Result<(), Box<dyn Error>> {
    for (group, _, _) in doses() {
        let read = serve(&group).await?;
        for member in ["status", "isSubpotent", "subpotentReason"] {
            assert_eq!(
                group.resource.get(member),
                read.get(member),
                "{}: {member}",
                group.name
            );
        }
    }
    Ok(())
}
