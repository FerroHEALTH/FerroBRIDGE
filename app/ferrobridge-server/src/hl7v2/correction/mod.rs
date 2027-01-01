// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A result that corrects or completes one sent before.
//!
//! OBX-11 `C` says that "the record coming over is a correction and thus
//! replaces a final result" (HL7 table 0085), and a preliminary result is
//! followed by the final one. Such a result takes the place of the one that
//! stands, in a new version of its composition, and the other results of the
//! report stay as they are. A result the laboratory takes back (`D`, `W`)
//! leaves the report ([`withdrawn`]).

pub(super) mod answer;
pub(super) mod bundle;
mod changes;
mod completed;
mod devices;
pub(super) mod disputed;
pub mod fault;
pub mod held;
pub(super) mod inactive;
pub mod kin;
pub(super) mod listed;
pub(super) mod marker;
mod matching;
mod meant;
mod moment;
mod numbered;
pub(in crate::hl7v2) mod overwritten;
pub(super) mod patient;
pub mod placing;
pub mod plan;
mod quantity;
pub mod read;
mod recorded;
pub mod refusal;
mod sent;
pub(crate) mod sentence;
pub mod settle;
pub mod signed;
mod standing;
pub mod stored;
pub mod told;
mod twice;
pub mod withdrawn;
