// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Where in the Bundle each field of a message went.
//!
//! A receiver that accepts a message has to know what of it is stored
//! (HL7 v2.5.1 §2.9.2.2), so the run says for each field which element holds
//! it. No specification governs this: our own design.

use std::borrow::Cow;
use std::sync::Arc;

/// One element of the Bundle that holds something of a field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Carried {
    /// The id of the segment, such as `AL1`.
    pub segment: Cow<'static, str>,
    /// The place of the segment among those of its id, from 1.
    pub sequence: usize,
    /// The position of the field, from 1.
    pub field: usize,
    /// The `fullUrl` of the resource.
    pub full_url: Arc<str>,
    /// The path of the element in the resource, with no index, such as
    /// `Condition.code.coding.code`.
    pub path: String,
}
