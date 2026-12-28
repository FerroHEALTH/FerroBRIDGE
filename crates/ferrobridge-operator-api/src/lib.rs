// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The documents of the FerroBRIDGE health and operator surfaces, as serde
//! types the bridge serializes and its operator console decodes.
//!
//! [`health`] holds `GET /health/info` and `GET /health/readiness`;
//! [`operator`] holds `GET /operator/state`, the `GET /operator/mappings`
//! listing, and the report a check, a save and a reload answer with;
//! [`configuration`] holds `GET /operator/configuration`, the running
//! configuration with every secret by reference alone; [`events`] holds
//! `GET /operator/events`, the change-feed consumers and the AMQP topology;
//! [`etl`] holds `GET /operator/etl/runs` and one run of it, the OMOP ETL
//! runs the bridge schema keeps, with Run now and a retry; [`failures`] holds
//! `GET /operator/failures`, the one queue of every record a lane could not
//! map or deliver; [`hl7v2`] holds `GET /operator/hl7v2/concept-maps`, the HL7 v2 face's
//! `ConceptMap` directory; [`revisions`] holds `GET /operator/revisions`
//! and one revision with its diff against the running one, the mapping-set
//! history; [`sources`] holds `GET /operator/sources`, the inbound sources
//! with their versions; [`templates`] holds `GET /operator/templates`, the
//! operational templates of the running set; [`notifications`] holds what the notifier's test
//! answers; [`operators`] holds `GET /operator/operators`, who signed in to
//! the console; [`capability`] holds
//! the facade's `CapabilityStatement` reduced to what the console draws;
//! [`programs`] holds `GET /operator/programs/{path}` and its graph, what one
//! mapping file compiled to; [`samples`] holds the OMOP dry run and the
//! validation of a sample; [`test_cases`] holds the test cases and a run of
//! one; [`trial`] holds what one tried message would bring into the record;
//! [`registers`] holds the runtime settings registers the console
//! changes; [`problem`] holds the RFC 9457 problem details every operator refusal
//! answers with. A change to a document is a compile error on both sides,
//! never a field one side reads by a name the other stopped writing. The
//! crate holds types and nothing else. No specification governs these
//! surfaces: our own design.
#![doc(test(attr(deny(warnings))))]

pub mod audit;
pub mod capability;
pub mod configuration;
pub mod connections;
pub mod etl;
pub mod events;
pub mod facade;
pub mod failures;
pub mod health;
pub mod hl7v2;
pub mod inbound;
pub mod notifications;
pub mod omop;
pub mod operator;
pub mod operators;
pub mod overview;
pub mod problem;
pub mod programs;
pub mod registers;
pub mod revisions;
pub mod samples;
pub mod sources;
pub mod templates;
pub mod test_cases;
pub mod trial;
pub mod words;
