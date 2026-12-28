// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the bridge does otherwise than the cases expect.

use super::Differs;

/// The rows, each with its issue. Take a row out once its case goes right, and
/// never add one to get a change through.
pub(super) const DIFFERS: &[Differs] = &[];
