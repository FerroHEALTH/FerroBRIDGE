// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The FHIR Mapping Language: the grammar of FHIR R5 `mapping.g4` and the
//! tutorial's rules (`docs/specs/fhir-mapping-language/`), the engine over
//! logical models with `translate` through a terminology server, and a
//! synthetic source rendered as an R4 `Patient`.

mod engine;
mod limits;
pub(crate) mod omop_guide;
mod omop_run;
mod ons;
mod parse;
mod translate;
mod vocabulary;
