// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a result says of the others it belongs to: an organism and its antibiotics.

use std::collections::BTreeMap;

use ferrobridge_hl7v2::parse::{Field, Message, Segment};

use super::read::{WHAT, identifier};
use crate::hl7v2::blocks::{Blocks, is_long_text};
use crate::hl7v2::groups::{group_of, has_code, has_words};
use crate::hl7v2::said::digest;
use crate::hl7v2::unsaid;
use crate::identity::block::{Block, Tie};
use crate::identity::placed::Digest;
use crate::identity::result::Measured;
use crate::identity::store::Store;

/// What the digest of a sub-ID is taken for.
const GROUP: &str = "placed.result.group";

/// What a result says of the others it belongs to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Kin {
    /// The block its message puts it in.
    pub block: Option<Block>,
    /// The group its sub-ID (OBX-4) is of, `None` without one.
    pub group: Option<Digest>,
    /// Its sub-ID (OBX-4) as it was sent, `None` without one.
    pub id: Option<String>,
    /// What its test is known by in a result without a sub-ID.
    pub plain: Option<Digest>,
    /// Its own time (OBX-14) when it is stored at another one, that of the results it stands with.
    pub own_time: Option<Measured>,
    /// The time of its order (OBR-7), `None` when nobody states one.
    pub ordered: Option<Measured>,
    /// Whether it is a code or a name, which can be that of an organism.
    pub is_name: bool,
    /// Whether it answers an antibiotic or is a number, which can be about an organism.
    pub is_measure: bool,
    /// Whether each line of it is a result by itself: a code or an answer to an antibiotic,
    /// and no text a laboratory writes in several lines.
    pub is_one_line: bool,
}

/// Returns what tells the test of `result` without a sub-ID.
fn plain(store: &dyn Store, result: &Segment) -> Digest {
    digest(store, WHAT, [identifier(result, 3), String::new()])
}

/// Returns what each OBX of `message` says of the others, in message order.
pub(super) fn each(message: &Message, store: &dyn Store) -> Vec<Kin> {
    let blocks = Blocks::of(message);
    let results: Vec<&Segment> = message
        .segments()
        .iter()
        .filter(|segment| segment.id() == "OBX")
        .collect();
    // The test of the organism of each block, by its order and its sub-ID.
    let mut organisms: BTreeMap<(Option<&usize>, &str), Digest> = BTreeMap::new();
    for (place, placed) in blocks.placed.iter().filter(|(_, placed)| placed.is_head) {
        if let Some(result) = place.checked_sub(1).and_then(|at| results.get(at)) {
            let key = (blocks.orders.get(place), placed.group.as_str());
            organisms.insert(key, plain(store, result));
        }
    }
    (1_usize..)
        .zip(&results)
        .map(|(place, result)| {
            let answers = unsaid::answers(result);
            let block = blocks.placed.get(&place).map(|placed| Block {
                group: digest(store, GROUP, [&placed.group]),
                test: placed
                    .is_sure
                    .then(|| {
                        organisms
                            .get(&(blocks.orders.get(&place), placed.group.as_str()))
                            .cloned()
                    })
                    .flatten(),
                own: Some(plain(store, result)),
                ordered: None,
                tie: if placed.is_sure {
                    Tie::Organism
                } else {
                    Tie::Unsaid
                },
                is_head: placed.is_head,
            });
            Kin {
                block,
                group: (result.text(4)).map(|id| digest(store, GROUP, [group_of(id)])),
                id: result.text(4).map(str::to_owned),
                plain: Some(plain(store, result)),
                own_time: None,
                ordered: None,
                is_name: result.field(5).is_some_and(Field::is_valued)
                    && !answers
                    && !is_long_text(result)
                    && (has_code(result) || has_words(result)),
                is_measure: answers || matches!(result.text(2), Some("NM" | "SN")),
                is_one_line: answers || has_code(result),
            }
        })
        .collect()
}
