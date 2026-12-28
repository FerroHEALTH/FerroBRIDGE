// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The visit an ADT message tells of: one stay or attendance under one visit
//! number, and what each later message changes of it.
//!
//! [`read`] says what one message states about its visit, and [`plan`] what
//! that does to the visit as the earlier messages left it, [`moments`] which of
//! the times they named is its start and its end, [`places`] where the patient is; [`encounter`] is the
//! resource that is stored then. None of the five reaches a store or the CDR, so
//! every order of arrival is a case of its own. [`stored`] joins them to both.
//! The triggers are those of HL7 v2.4 chapter 3;
//! how a receiver treats a message that is late or tells of an unknown visit is
//! our own design.

pub mod encounter;
pub mod moments;
pub mod places;
pub mod plan;
mod prior;
pub mod read;
pub mod stored;
