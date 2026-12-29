// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The `mappingCode` registry a run is handed.
//!
//! A PROGRAMMED mapping "will not auto-transform between the paths, since the
//! mapping logic is done in the program code"
//! (`docs/specs/fhirconnect/modules/ROOT/pages/types-of-mappings/concept-type/concept-mappings.adoc`,
//! §Programmed mappings), so a function sees the whole FHIR element the
//! mapping's `with.fhir` names and the openEHR values at the ports its
//! signature declares below the mapping's `with.openehr`. The compiler
//! resolves every port against the template at load, so the engine reads and
//! writes a port as it does any other node and never parses a path.

#![expect(
    clippy::disallowed_types,
    reason = "the FHIRconnect engine reads and writes openEHR canonical JSON, the value seam of openehr-mapping-core"
)]

use core::fmt;
use std::collections::BTreeMap;

use fhir_types::codec::DecodeError;
use fhir_types::codec::EncodeError;
use fhir_types::codec::Value;
use openehr_its::json::JsonParseError;

use crate::engine::lens::LensError;
use crate::engine::outcome::Loss;
use crate::engine::subject::SubjectIdentifier;
use crate::engine::terminology::TerminologyError;

/// The port that names the node the mapping's `with.openehr` resolves to.
pub const SELF_PORT: &str = "";

/// One openEHR data value a function reads or writes at one port.
///
/// The value is the canonical JSON of the class (openEHR ITS-JSON), which a
/// function decodes into the `openehr-rm` type it works in; the class decides
/// which value node of a polymorphic `ELEMENT` the engine reads or writes.
#[derive(Debug, Clone, PartialEq)]
pub struct Datum {
    class: String,
    value: serde_json::Value,
}

impl Datum {
    /// Pairs a reference-model class with the canonical JSON of its value.
    #[must_use]
    pub fn new(class: impl Into<String>, value: serde_json::Value) -> Self {
        Self {
            class: class.into(),
            value,
        }
    }

    /// Returns the reference-model class of the value, `DV_DURATION`.
    #[must_use]
    pub fn class(&self) -> &str {
        &self.class
    }

    /// Returns the canonical JSON of the value.
    #[must_use]
    pub const fn value(&self) -> &serde_json::Value {
        &self.value
    }
}

/// The openEHR values of one call, by the port each was read from or is
/// written to.
///
/// A port holds one value, or one per instance of its node when the function
/// declares it repeating ([`crate::model::semantic::MappingCodeRegistry::repeating`]),
/// in instance order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ports {
    /// The values by port.
    values: BTreeMap<String, Vec<Datum>>,
    /// Whether the run makes a resource of one part of an entry that has several.
    one_of_several: bool,
}

impl Ports {
    /// Creates a call with no value at any port.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            values: BTreeMap::new(),
            one_of_several: false,
        }
    }

    /// Returns these ports read for a resource that is `one` part of an entry
    /// that has several, as one medicine of an order.
    #[must_use]
    pub const fn of_several(mut self, one: bool) -> Self {
        self.one_of_several = one;
        self
    }

    /// Returns whether the resource is one part of an entry that has several.
    #[must_use]
    pub const fn is_one_of_several(&self) -> bool {
        self.one_of_several
    }

    /// Returns these ports with `datum` at `port`, replacing what it held.
    #[must_use]
    pub fn with(mut self, port: impl Into<String>, datum: Datum) -> Self {
        self.values.insert(port.into(), vec![datum]);
        self
    }

    /// Returns these ports with `data` at `port`, one per instance in order,
    /// replacing what it held; no value at all leaves the port empty.
    #[must_use]
    pub fn with_each(mut self, port: impl Into<String>, data: Vec<Datum>) -> Self {
        let port = port.into();
        if data.is_empty() {
            self.values.remove(&port);
        } else {
            self.values.insert(port, data);
        }
        self
    }

    /// Returns these ports with `port` stated to hold nothing.
    ///
    /// It writes no value. At a node above the mapping's `with.openehr`, which
    /// several elements share, it refuses beside an element that states one.
    #[must_use]
    pub fn with_none(mut self, port: impl Into<String>) -> Self {
        self.values.insert(port.into(), Vec::new());
        self
    }

    /// Returns the first value at `port`, `None` when the composition holds
    /// none.
    #[must_use]
    pub fn get(&self, port: &str) -> Option<&Datum> {
        self.values.get(port).and_then(|data| data.first())
    }

    /// Returns every value at `port`, in instance order, empty when the
    /// composition holds none.
    #[must_use]
    pub fn all(&self, port: &str) -> &[Datum] {
        self.values.get(port).map_or(&[], Vec::as_slice)
    }

    /// Returns whether no port holds a value.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.values.values().all(Vec::is_empty)
    }

    /// Returns every port and its value, in port order and each port's
    /// values in instance order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Datum)> {
        self.values
            .iter()
            .flat_map(|(port, data)| data.iter().map(move |datum| (port.as_str(), datum)))
    }

    /// Returns every port with its values in instance order, in port order.
    pub fn ports(&self) -> impl Iterator<Item = (&str, &[Datum])> {
        self.values
            .iter()
            .map(|(port, data)| (port.as_str(), data.as_slice()))
    }
}

/// The registry a `mappingCode` resolves against at run time.
///
/// The specification leaves the functions to the engine ("The way how this
/// code is provided and where is up to the vendor", `concept-mappings.adoc`
/// §Programmed mappings), so the registry is a seam rather than a fixed list.
/// [`crate::engine::library::Library`] is the one this crate ships; the
/// default seam registers nothing.
///
/// No method has a default. A registry that wraps another one would otherwise compile
/// without passing a new method on, and answer that the functions of the inner one do
/// nothing special.
pub trait MappingFunctions: fmt::Debug + Send + Sync {
    /// Runs the function `code` names going out of openEHR, over the values
    /// its ports hold.
    ///
    /// Returns the FHIR element written at the mapping's `with.fhir`, merged
    /// into what the element already holds, or `None` when the ports hold
    /// nothing the function writes.
    ///
    /// # Errors
    ///
    /// Returns [`MappingCodeError`] when the registry does not hold `code` or
    /// the function refuses its input.
    fn to_fhir(&self, code: &str, ports: &Ports) -> Result<Option<Value>, MappingCodeError>;

    /// Runs the function `code` names going into openEHR, over the FHIR
    /// element the mapping's `with.fhir` names.
    ///
    /// Returns the value each port is written with; a port the result leaves
    /// out is written nothing.
    ///
    /// # Errors
    ///
    /// Returns [`MappingCodeError`] when the registry does not hold `code` or
    /// the function refuses its input.
    fn to_openehr(&self, code: &str, element: &Value) -> Result<Ports, MappingCodeError>;

    /// Returns `element` as the function `code` names takes it beside `others`,
    /// the other entries of its list, and `None` when it takes it as it stands.
    ///
    /// What one entry states may depend on the rest: a value the record holds
    /// once for all of them is one entry's own when the others state another.
    ///
    /// # Errors
    ///
    /// Returns the function's refusal of an entry.
    fn among(
        &self,
        code: &str,
        element: &Value,
        others: &[&Value],
    ) -> Result<Option<Value>, MappingCodeError>;

    /// Returns whether the function `code` names writes the subject
    /// reference of the EHR rather than template nodes
    /// ([`crate::engine::subject`]).
    ///
    /// Such a function runs into openEHR through
    /// [`MappingFunctions::to_subject`] and has nothing to read coming out,
    /// since a run reads a composition and never the `EHR_STATUS`.
    fn writes_subject(&self, code: &str) -> bool;

    /// Returns whether the function `code` names tells several values in one
    /// element, where the FHIR element it writes takes one
    /// (`join`). Of any other function the last value
    /// stands alone.
    fn joins(&self, code: &str) -> bool;

    /// Returns the one element that says what each of `told` says, in the
    /// order of the composition, and what another mapping wrote there before,
    /// `held`.
    ///
    /// The run writes it in place of `held`, so what it leaves out is gone.
    ///
    /// A function that takes a whole list joins going into openEHR: `held` is the text
    /// other resources wrote into its node, `told` the list of this one, and the answer
    /// the list the function then writes.
    ///
    /// # Errors
    ///
    /// Returns [`MappingCodeError::Unknown`] when the registry holds no such
    /// function, and the function's refusal of its input otherwise.
    fn join(
        &self,
        code: &str,
        held: Option<&Value>,
        told: &[Value],
    ) -> Result<Value, MappingCodeError>;

    /// Returns whether the function `code` names takes every entry of the list
    /// the mapping's `with.fhir` names in one call, as a JSON array, where any
    /// other runs once for each entry. Going out it returns the array of the
    /// entries it writes.
    fn takes_whole_list(&self, code: &str) -> bool;

    /// Returns the places in `entries` of those the function `code` names
    /// takes, `None` for a function that chooses none. `resource` is the one that holds
    /// the list, for a function that asks what it says of an entry elsewhere.
    ///
    /// Such a function converts nothing itself: the row converts what it chose
    /// as one with no `mappingCode` does, in both directions, and the other
    /// entries are left out by name. Of several references each states its
    /// `type`, where the reference or the resource it names says one, and a patient
    /// or a related person whom the record keeps by the name alone no `reference`.
    fn chosen(&self, code: &str, entries: &[Value], resource: &Value) -> Option<Vec<usize>>;

    /// Returns whether the function `code` names asks if the resource a reference names has a
    /// name of its own. Each entry [`Self::chosen`] gets then has no `display` when it has one.
    fn asks_the_target(&self, code: &str) -> bool;

    /// Returns whether the function `code` names takes the name of a medicine, so that a
    /// `Medication` whose code has no words is given those that name it before the run enters it
    /// ([`crate::engine::medicine`]).
    fn names_a_medicine(&self, code: &str) -> bool;

    /// Returns what the run tells of `entry`, which the function `code` names does not
    /// take among the entries [`Self::chosen`] gave it, `None` where another row does.
    fn aside(&self, code: &str, entry: &Value) -> Option<Loss>;

    /// Returns whether the row of a guard, the function `code` names, runs over the
    /// values its ports hold, `None` for a function that is no guard.
    ///
    /// Such a function converts nothing itself: the row runs as one with no
    /// `mappingCode` does, or not at all, and then the run names what the row would
    /// have carried as left out. Into openEHR the row always runs.
    ///
    /// # Errors
    ///
    /// Returns [`MappingCodeError`] when a port holds a value of another class.
    fn admits(&self, code: &str, ports: &Ports) -> Result<Option<bool>, MappingCodeError>;

    /// Returns whether a whole-list function leaves a list of one entry to the
    /// data-type cell of the row, so that entry is stored as a row with no
    /// `mappingCode` stores it.
    fn leaves_one_to_the_cell(&self, code: &str) -> bool;

    /// Returns the members the function reads of its element, or of each entry
    /// of the list it takes whole, a choice by its name without the type, and
    /// none when it reads the element itself. The run then says of those
    /// members alone that they reached the composition, so any other is still
    /// named as left out.
    fn reads(&self, code: &str) -> &'static [&'static str];

    /// Runs a function that writes the subject reference of the EHR over the
    /// FHIR element the mapping's `with.fhir` names.
    ///
    /// Returns the identifiers the element offers, in the order it holds
    /// them.
    ///
    /// # Errors
    ///
    /// Returns [`MappingCodeError::Unknown`] when the registry holds no such
    /// function, and the function's refusal of its input otherwise.
    fn to_subject(
        &self,
        code: &str,
        element: &Value,
    ) -> Result<Vec<SubjectIdentifier>, MappingCodeError>;
}

/// A registry that holds no function, so every call is refused.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NoMappingFunctions;

impl MappingFunctions for NoMappingFunctions {
    fn to_fhir(&self, code: &str, _ports: &Ports) -> Result<Option<Value>, MappingCodeError> {
        Err(MappingCodeError::Unknown {
            code: String::from(code),
        })
    }

    fn to_openehr(&self, code: &str, _element: &Value) -> Result<Ports, MappingCodeError> {
        Err(MappingCodeError::Unknown {
            code: String::from(code),
        })
    }

    fn among(
        &self,
        _code: &str,
        _element: &Value,
        _others: &[&Value],
    ) -> Result<Option<Value>, MappingCodeError> {
        Ok(None)
    }

    fn writes_subject(&self, _code: &str) -> bool {
        false
    }

    fn joins(&self, _code: &str) -> bool {
        false
    }

    fn join(
        &self,
        code: &str,
        _held: Option<&Value>,
        _told: &[Value],
    ) -> Result<Value, MappingCodeError> {
        Err(MappingCodeError::Unknown {
            code: String::from(code),
        })
    }

    fn takes_whole_list(&self, _code: &str) -> bool {
        false
    }

    fn chosen(&self, _code: &str, _entries: &[Value], _resource: &Value) -> Option<Vec<usize>> {
        None
    }

    fn asks_the_target(&self, _code: &str) -> bool {
        false
    }

    fn names_a_medicine(&self, _code: &str) -> bool {
        false
    }

    fn aside(&self, _code: &str, _entry: &Value) -> Option<Loss> {
        Some(Loss::NotStored)
    }

    fn admits(&self, _code: &str, _ports: &Ports) -> Result<Option<bool>, MappingCodeError> {
        Ok(None)
    }

    fn leaves_one_to_the_cell(&self, _code: &str) -> bool {
        false
    }

    fn reads(&self, _code: &str) -> &'static [&'static str] {
        &[]
    }

    fn to_subject(
        &self,
        code: &str,
        _element: &Value,
    ) -> Result<Vec<SubjectIdentifier>, MappingCodeError> {
        Err(MappingCodeError::Unknown {
            code: String::from(code),
        })
    }
}

/// Why a registered function did not produce a value.
#[derive(Debug, thiserror::Error)]
pub enum MappingCodeError {
    /// The registry holds no function of that name.
    #[error("no registered function is named {code}")]
    Unknown {
        /// The name the mapping wrote.
        code: String,
    },
    /// The function refused its input.
    #[error("the function {code} refused its input: {reason}")]
    Refused {
        /// The name the mapping wrote.
        code: String,
        /// What the function refused.
        reason: String,
    },
    /// The function refuses every element it is asked about, since the record has no
    /// place for it.
    #[error("{reason}")]
    NotAdmitted {
        /// Why, and what is stored instead, in the words the sender reads.
        reason: &'static str,
    },
    /// The record holds a date of death and says that the person has not died,
    /// so neither is given.
    #[error(
        "the function {code} gives no death: the record holds a date of death and says that the person has not died"
    )]
    DeathUnclear {
        /// The name the mapping wrote.
        code: String,
    },
    /// The FHIR element does not decode as the type the function reads.
    #[error("the function {code} cannot read the FHIR element as {element}")]
    FhirDecode {
        /// The name the mapping wrote.
        code: String,
        /// The FHIR type the function reads.
        element: &'static str,
        /// The refusal of the generated codec.
        #[source]
        source: Box<DecodeError>,
    },
    /// The FHIR element the function built has no JSON form.
    #[error("the function {code} built a FHIR element with no JSON form")]
    FhirEncode {
        /// The name the mapping wrote.
        code: String,
        /// The refusal of the generated codec.
        #[source]
        source: Box<EncodeError>,
    },
    /// A port's canonical JSON does not decode as the class it names.
    #[error("the function {code} cannot read the {class} at port `{port}`")]
    RmDecode {
        /// The name the mapping wrote.
        code: String,
        /// The port the value was read from.
        port: String,
        /// The class the value names.
        class: String,
        /// The refusal of the ITS-JSON reader.
        #[source]
        source: Box<JsonParseError>,
    },
    /// The data-type cell a function converts a value through refused it.
    #[error("the function {code} could not convert a value")]
    Cell {
        /// The name the mapping wrote.
        code: String,
        /// The refusal of the cell.
        #[source]
        source: Box<LensError>,
    },
    /// The terminology server did not translate a code the function needs.
    #[error("the function {code} could not translate a code through {map}")]
    Translation {
        /// The name the mapping wrote.
        code: String,
        /// The canonical URL of the concept map.
        map: &'static str,
        /// The failure the seam reported.
        #[source]
        source: Box<TerminologyError>,
    },
    /// The function wrote a port its signature does not declare.
    #[error("the function {code} wrote the port `{port}` its signature does not declare")]
    UndeclaredPort {
        /// The name the mapping wrote.
        code: String,
        /// The port the function named.
        port: String,
    },
    /// The template admits no value of the class at the port.
    #[error("the template admits no {class} at the port `{port}` of {code}")]
    UnadmittedClass {
        /// The name the mapping wrote.
        code: String,
        /// The port the function wrote.
        port: String,
        /// The class the function wrote.
        class: String,
    },
    /// The function wrote more than one value at a port whose node holds one.
    #[error("the function {code} wrote {count} values at the port `{port}`, whose node holds one")]
    RepeatedPort {
        /// The name the mapping wrote.
        code: String,
        /// The port the function wrote.
        port: String,
        /// How many values it wrote there.
        count: usize,
    },
    /// Two elements of one resource state different values for the one node
    /// they share.
    #[error(
        "the function {code} writes the port `{port}` for every element at once, and two of them \
         state different values, so the record could not say which belongs to which"
    )]
    Shared {
        /// The name the mapping wrote.
        code: String,
        /// The port both elements write.
        port: String,
    },
}
