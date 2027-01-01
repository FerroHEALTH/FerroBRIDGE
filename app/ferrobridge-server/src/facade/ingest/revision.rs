// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The version and the entry an update is judged on.

use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_rm::v1_2::composition::composition::Composition;

use crate::cdr::ids::EhrId;

/// The composition version one update follows, and the entry of it the
/// update replaces.
#[derive(Debug, Clone, Copy)]
pub struct Revision<'a> {
    /// The EHR the composition lives in.
    pub ehr_id: &'a EhrId,
    /// The version container of the composition.
    pub container: &'a HierObjectId,
    /// The version the write follows, so a concurrent writer meets the `412`
    /// the CDR answers.
    pub preceding: &'a ObjectVersionId,
    /// The composition the CDR holds as `preceding`.
    pub standing: &'a Composition,
    /// The path the identity map binds the updated resource's entry by.
    pub entry_path: &'a str,
    /// Whether what stands may be no resource of the mapping ([`super::Update::withheld`]).
    pub withheld: bool,
}
