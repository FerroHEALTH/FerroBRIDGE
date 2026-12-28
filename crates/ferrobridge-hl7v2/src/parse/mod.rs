// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Parsing a message by position and grouping it by its message structure.
//!
//! [`lex`] splits the decoded text by the HL7 encoding rules (HL7 v2.5.1
//! chapter 2 §2.5 and §2.7): segments on the carriage return, fields on the
//! MSH-1 separator, and repetitions, components and subcomponents on the
//! MSH-2 encoding characters, with the escape sequences of §2.7 decoded in
//! each value. [`group`] then places each segment in the segment-group tree
//! of the message structure the generated `hl7v2-types` tables define.
//!
//! A segment the definitions do not know (a Z-segment, a local one), a known
//! segment the structure has no place for, a valued field beyond a
//! segment's table, and a valued repetition, component or subcomponent
//! beyond its definition are counted outcomes ([`Unplaced`]). A missing required
//! segment or field, an RXA the structure has no place for and an escape sequence
//! this crate does not decode are refusals ([`Refusal`]), which the acknowledgment reports as `AE` with one
//! `ERR` segment each.
//!
//! [`lex`]: lex::lex
//! [`group`]: grouping::group

mod arity;
pub mod authority;
pub mod grouping;
pub mod lex;
mod place;
mod precision;
pub mod profile;
mod required;
pub mod structure;

use core::fmt;
use std::borrow::Cow;

use hl7v2_types::model::{Group, Node, SegmentRef, Structure};

use crate::decode::Charset;

/// The delimiters MSH-1 and MSH-2 declare.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Delimiters {
    /// MSH-1, the field separator.
    pub field: char,
    /// The component separator, the first character of MSH-2.
    pub component: char,
    /// The repetition separator, the second character of MSH-2.
    pub repetition: char,
    /// The escape character, the third character of MSH-2.
    pub escape: char,
    /// The subcomponent separator, the fourth character of MSH-2.
    pub subcomponent: char,
    /// The truncation character, the fifth character of MSH-2 from v2.7 on.
    pub truncation: Option<char>,
}

impl Delimiters {
    /// Renders MSH-2 as the delimiters declare it.
    #[must_use]
    pub fn encoding_characters(&self) -> String {
        let mut text = String::new();
        text.push(self.component);
        text.push(self.repetition);
        text.push(self.escape);
        text.push(self.subcomponent);
        if let Some(truncation) = self.truncation {
            text.push(truncation);
        }
        text
    }

    /// Escapes `text` so it travels as one value (HL7 v2.9 chapter 2 §2.7.1):
    /// each delimiter, the truncation character among them when MSH-2
    /// declares one, becomes its escape sequence.
    #[must_use]
    pub fn escape(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for character in text.chars() {
            let code = if character == self.field {
                Some('F')
            } else if character == self.component {
                Some('S')
            } else if character == self.subcomponent {
                Some('T')
            } else if character == self.repetition {
                Some('R')
            } else if character == self.escape {
                Some('E')
            } else if Some(character) == self.truncation {
                Some('P')
            } else {
                None
            };
            match code {
                Some(code) => {
                    out.push(self.escape);
                    out.push(code);
                    out.push(self.escape);
                }
                None => out.push(character),
            }
        }
        out
    }
}

/// One segment of a message, its fields by position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    id: String,
    fields: Vec<Field>,
}

impl Segment {
    /// Returns the segment id, for example `PID`.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Returns the field at `position`, from 1.
    ///
    /// For MSH, field 1 is the field separator and field 2 the encoding
    /// characters, each one value (chapter 2 §2.14.9.1 and §2.14.9.2).
    #[must_use]
    pub fn field(&self, position: usize) -> Option<&Field> {
        self.fields.get(position.checked_sub(1)?)
    }

    /// Returns the fields in position order.
    #[must_use]
    pub fn fields(&self) -> &[Field] {
        &self.fields
    }

    /// Returns the first value of the field at `position`, `None` when it is
    /// not valued.
    #[must_use]
    pub fn text(&self, position: usize) -> Option<&str> {
        self.field(position).and_then(Field::text)
    }
}

/// One field: its repetitions, and its text as the message wrote it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Field {
    written: String,
    repetitions: Vec<Repetition>,
}

impl Field {
    /// Returns the field as the message wrote it, its delimiters and escape
    /// sequences included.
    #[must_use]
    pub fn written(&self) -> &str {
        &self.written
    }

    /// Returns the repetitions, in message order.
    #[must_use]
    pub fn repetitions(&self) -> &[Repetition] {
        &self.repetitions
    }

    /// Returns whether any repetition holds a value.
    #[must_use]
    pub fn is_valued(&self) -> bool {
        self.repetitions.iter().any(Repetition::is_valued)
    }

    /// Returns the first subcomponent of the first repetition, `None` when it
    /// is not valued.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        self.repetitions.first().and_then(Repetition::text)
    }
}

/// One repetition of a field: its components.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Repetition {
    components: Vec<Component>,
}

impl Repetition {
    /// Returns the components, from component 1.
    #[must_use]
    pub fn components(&self) -> &[Component] {
        &self.components
    }

    /// Returns the component at `position`, from 1.
    #[must_use]
    pub fn component(&self, position: usize) -> Option<&Component> {
        self.components.get(position.checked_sub(1)?)
    }

    /// Returns whether any subcomponent holds a value.
    #[must_use]
    pub fn is_valued(&self) -> bool {
        self.components.iter().any(Component::is_valued)
    }

    /// Returns the first subcomponent of the first component, `None` when it
    /// is not valued.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        self.components
            .first()
            .and_then(|component| component.subcomponent(1))
    }
}

/// One component: its subcomponents.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Component {
    subcomponents: Vec<String>,
}

impl Component {
    /// Returns the subcomponents, from subcomponent 1.
    #[must_use]
    pub fn subcomponents(&self) -> &[String] {
        &self.subcomponents
    }

    /// Returns the subcomponent at `position`, from 1, `None` when it is not
    /// valued.
    #[must_use]
    pub fn subcomponent(&self, position: usize) -> Option<&str> {
        self.subcomponents
            .get(position.checked_sub(1)?)
            .map(String::as_str)
            .filter(|value| valued(value))
    }

    /// Returns whether any subcomponent holds a value.
    #[must_use]
    pub fn is_valued(&self) -> bool {
        self.subcomponents.iter().any(|value| valued(value))
    }
}

/// Whether a value is present and not the explicit null `""`.
///
/// Chapter 2 §2.5.3 gives `""` the meaning "the value is null", so it carries
/// no value to map.
#[must_use]
pub fn valued(value: &str) -> bool {
    !value.is_empty() && value != "\"\""
}

/// A lexed message: its delimiters and segments, with the character set it
/// was read in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    delimiters: Delimiters,
    charset: Charset,
    segments: Vec<Segment>,
}

impl Message {
    /// Returns the delimiters MSH-1 and MSH-2 declare.
    #[must_use]
    pub const fn delimiters(&self) -> &Delimiters {
        &self.delimiters
    }

    /// Returns the character set the message was read in.
    #[must_use]
    pub const fn charset(&self) -> Charset {
        self.charset
    }

    /// Returns the segments in message order, MSH first.
    #[must_use]
    pub fn segments(&self) -> &[Segment] {
        &self.segments
    }

    /// Returns the fields of the segment `at` names with the place of its field among them,
    /// from zero.
    fn fields_at(&mut self, at: &Location) -> Option<(&mut Vec<Field>, usize)> {
        let mut of_id = (self.segments.iter_mut()).filter(|one| *one.id == *at.segment);
        let segment = of_id.nth(at.sequence.checked_sub(1)?)?;
        Some((&mut segment.fields, at.field?.checked_sub(1)?))
    }

    /// Empties the field at `at`, as if the message left it out.
    fn clear(&mut self, at: &Location) {
        if let Some((fields, position)) = self.fields_at(at)
            && let Some(field) = fields.get_mut(position)
        {
            *field = Field::default();
        }
    }

    /// Makes `text` the one value of the field at `at`, also in a segment that ends before it,
    /// with `written` as what the sender wrote there.
    fn write(&mut self, at: &Location, (text, written): (&str, &str)) {
        let Some((fields, position)) = self.fields_at(at) else {
            return;
        };
        while fields.len() <= position {
            fields.push(Field::default());
        }
        let component = Component {
            subcomponents: vec![text.to_owned()],
        };
        let repetition = Repetition {
            components: vec![component],
        };
        if let Some(field) = fields.get_mut(position) {
            *field = Field {
                written: written.to_owned(),
                repetitions: vec![repetition],
            };
        }
    }

    /// Returns the MSH segment.
    #[must_use]
    pub fn header(&self) -> Option<&Segment> {
        self.segments.first().filter(|segment| segment.id == "MSH")
    }

    /// Returns the component at `component` of MSH-9, from 1: the message
    /// code (1), the trigger event (2) or the message structure (3).
    #[must_use]
    pub fn message_type(&self, component: usize) -> Option<&str> {
        self.header()?
            .field(9)?
            .repetitions()
            .first()?
            .component(component)?
            .subcomponent(1)
    }

    /// Returns MSH-10, the message control id.
    #[must_use]
    pub fn control_id(&self) -> Option<&str> {
        self.header()?.text(10)
    }

    /// Returns MSH-11.1, the processing id.
    #[must_use]
    pub fn processing_id(&self) -> Option<&str> {
        self.header()?.text(11)
    }

    /// Returns MSH-12.1, the version id.
    #[must_use]
    pub fn version(&self) -> Option<&str> {
        // NOTE: HL7 v2.5.1 §2.A.1.74: an `ST` has "trailing blanks optional", so they say nothing.
        self.header()?
            .text(12)
            .map(|version| version.trim_end_matches(' '))
    }
}

/// The error codes of HL7 table 0357 a refusal carries
/// (`CodeSystem/v2-0357` in the vendored `hl7.terminology` package).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ErrorCode {
    /// `0`, message accepted: something the sender has to know of a message
    /// that was taken.
    Accepted,
    /// `100`, segment sequence error.
    SegmentSequence,
    /// `101`, required field missing.
    RequiredFieldMissing,
    /// `102`, data type error.
    DataType,
    /// `103`, table value not found.
    TableValue,
    /// `200`, unsupported message type.
    UnsupportedMessageType,
    /// `201`, unsupported event code.
    UnsupportedEventCode,
    /// `202`, unsupported processing id.
    UnsupportedProcessingId,
    /// `203`, unsupported version id.
    UnsupportedVersion,
    /// `204`, unknown key identifier: a query names an identifier or a
    /// domain the application does not hold.
    UnknownKeyIdentifier,
    /// `205`, duplicate key identifier.
    DuplicateKeyIdentifier,
    /// `207`, application error.
    Application,
}

impl ErrorCode {
    /// Returns the table 0357 code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Accepted => "0",
            Self::SegmentSequence => "100",
            Self::RequiredFieldMissing => "101",
            Self::DataType => "102",
            Self::TableValue => "103",
            Self::UnsupportedMessageType => "200",
            Self::UnsupportedEventCode => "201",
            Self::UnsupportedProcessingId => "202",
            Self::UnsupportedVersion => "203",
            Self::UnknownKeyIdentifier => "204",
            Self::DuplicateKeyIdentifier => "205",
            Self::Application => "207",
        }
    }

    /// Returns the table 0357 display.
    ///
    /// The text is that of the version a message names in MSH-12, which its
    /// answer repeats: 207 reads alike from v2.3.1 to v2.8.
    // NOTE: HL7 v2.5.1 chapter 2, table 0357: 207 is "Application internal error"; the CodeSystem v2-0357 of
    // HL7 Terminology 3.0.0 shortens it to "Application error", so a display is not taken from there.
    #[must_use]
    pub const fn display(self) -> &'static str {
        match self {
            Self::Accepted => "Message accepted",
            Self::SegmentSequence => "Segment sequence error",
            Self::RequiredFieldMissing => "Required field missing",
            Self::DataType => "Data type error",
            Self::TableValue => "Table value not found",
            Self::UnsupportedMessageType => "Unsupported message type",
            Self::UnsupportedEventCode => "Unsupported event code",
            Self::UnsupportedProcessingId => "Unsupported processing id",
            Self::UnsupportedVersion => "Unsupported version id",
            Self::UnknownKeyIdentifier => "Unknown key identifier",
            Self::DuplicateKeyIdentifier => "Duplicate key identifier",
            Self::Application => "Application internal error",
        }
    }
}

/// Where in a message a refusal or an outcome is, the components of the ERL
/// data type ERR-2 carries.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Location {
    /// The segment id, borrowed from the generated tables for a segment they define.
    pub segment: Cow<'static, str>,
    /// The segment's sequence among the segments with that id, from 1.
    pub sequence: usize,
    /// The field position, from 1.
    pub field: Option<usize>,
    /// The field repetition, from 1.
    pub repetition: Option<usize>,
    /// The component, from 1.
    pub component: Option<usize>,
    /// The subcomponent, from 1.
    pub subcomponent: Option<usize>,
}

impl Location {
    /// Creates the location of a whole segment.
    #[must_use]
    pub fn segment(id: &str, sequence: usize) -> Self {
        Self {
            segment: hl7v2_types::segment::find(id).map_or_else(
                || Cow::Owned(String::from(id)),
                |definition| Cow::Borrowed(definition.id),
            ),
            sequence,
            ..Self::default()
        }
    }

    /// Returns this location narrowed to `field`.
    #[must_use]
    pub fn with_field(mut self, field: usize) -> Self {
        self.field = Some(field);
        self
    }

    /// Renders the location as the ERL components with `separator` between
    /// them, the trailing unknown ones omitted.
    #[must_use]
    pub fn erl(&self, separator: char) -> String {
        self.components().join(&separator.to_string())
    }

    /// Returns the ERL components, the trailing unknown ones omitted.
    #[must_use]
    pub fn components(&self) -> Vec<String> {
        let mut parts = vec![self.segment.to_string(), self.sequence.to_string()];
        for part in [
            self.field,
            self.repetition,
            self.component,
            self.subcomponent,
        ] {
            match part {
                Some(value) => parts.push(value.to_string()),
                None => break,
            }
        }
        parts
    }
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}[{}]", self.segment, self.sequence)?;
        if let Some(field) = self.field {
            write!(f, "-{field}")?;
        }
        if let Some(repetition) = self.repetition {
            write!(f, "({repetition})")?;
        }
        if let Some(component) = self.component {
            write!(f, ".{component}")?;
        }
        if let Some(subcomponent) = self.subcomponent {
            write!(f, ".{subcomponent}")?;
        }
        Ok(())
    }
}

/// A refusal the acknowledgment reports as `AE`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// Where.
    pub location: Location,
    /// The table 0357 code.
    pub code: ErrorCode,
    /// What was refused, without message content.
    pub detail: String,
}

/// A segment or field the parse does not carry, counted on the result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unplaced {
    /// A segment the definitions do not know: a Z-segment or a local one.
    UnknownSegment {
        /// Where.
        location: Location,
    },
    /// A segment the definitions know but the message structure has no place
    /// for at this point of the message.
    OutOfStructure {
        /// Where.
        location: Location,
    },
    /// A valued field beyond the segment's field table.
    ExtraField {
        /// Where.
        location: Location,
    },
    /// A valued repetition of a field beyond the field's cardinality.
    ExtraRepetition {
        /// Where: the field and the repetition.
        location: Location,
        /// The field's element id, for example `PID.8-administrativeSex`.
        field: &'static str,
    },
    /// A valued component beyond the components of the field's data type,
    /// or past the first of a primitive.
    ExtraComponent {
        /// Where: the field, the repetition and the component.
        location: Location,
        /// The data type code, for example `CX`.
        data_type: &'static str,
    },
    /// A valued subcomponent beyond the components of the component's data
    /// type, or past the first of a primitive.
    ExtraSubcomponent {
        /// Where: down to the subcomponent.
        location: Location,
        /// The component's data type code, for example `HD`.
        data_type: &'static str,
    },
    /// A degree of precision (TS.2) that is no code of HL7 table 0529, or a finer one than
    /// its time has, so the time is read as its digits state it.
    UnreadPrecision {
        /// Where: the component or the subcomponent of the degree.
        location: Location,
    },
    /// The message declares an earlier version than the definitions, and is
    /// parsed against them: the legacy tables carry no tree of the structure
    /// at that version.
    EarlierVersion {
        /// MSH-12.1 as the message wrote it.
        declared: String,
    },
    /// A field the selected definition marks required (`R`) is empty; the
    /// message is parsed and mapped all the same.
    MissingRequiredField {
        /// Where: the field.
        location: Location,
        /// The field's element id, for example `DG1.2` or `PID.5-patientName`.
        field: &'static str,
        /// The segment definition id, for example `DG1`.
        segment: &'static str,
        /// The version of the tables the structure comes from.
        version: &'static str,
    },
    /// The message is parsed against the tree and segment tables of the
    /// version named here, which MSH-12 selects ([`structure_for`]): its own
    /// version where the legacy tables carry the structure there, and v2.9.1
    /// otherwise. Not counted for a v2.9.1 message parsed against v2.9.1.
    ///
    /// [`structure_for`]: structure::structure_for
    VersionSelected {
        /// The structure id, for example `VXU_V04`.
        structure: &'static str,
        /// The version of the tables the tree comes from.
        version: &'static str,
        /// MSH-12.1 as the message wrote it.
        declared: Option<String>,
    },
    /// MSH-9.3 names a structure other than the one the message is grouped
    /// by: one the definitions lack, where the message definition of MSH-9.1
    /// and MSH-9.2 names the structure ([`structure_for`]).
    ///
    /// [`structure_for`]: structure::structure_for
    OtherStructure {
        /// MSH-9.3 as the message wrote it.
        declared: String,
        /// The id of the structure the message is grouped by.
        structure: &'static str,
    },
    /// The message is parsed against a structure the v2.9.1 definitions no
    /// longer carry, from the tables of an earlier version.
    WithdrawnStructure {
        /// The structure id, for example `ORM_O01`.
        structure: &'static str,
        /// The version of the tables the tree comes from.
        version: &'static str,
        /// The first version the sources carry without the structure.
        withdrawn_as_of: &'static str,
        /// MSH-12.1 as the message wrote it.
        declared: Option<String>,
    },
}

impl Unplaced {
    /// Returns where the parse left something out, `None` for an outcome that
    /// only names the definitions the message was read by.
    #[must_use]
    pub const fn location(&self) -> Option<&Location> {
        match self {
            Self::UnknownSegment { location }
            | Self::OutOfStructure { location }
            | Self::ExtraField { location }
            | Self::ExtraRepetition { location, .. }
            | Self::ExtraComponent { location, .. }
            | Self::ExtraSubcomponent { location, .. }
            | Self::UnreadPrecision { location }
            | Self::MissingRequiredField { location, .. } => Some(location),
            Self::EarlierVersion { .. }
            | Self::VersionSelected { .. }
            | Self::OtherStructure { .. }
            | Self::WithdrawnStructure { .. } => None,
        }
    }

    /// Returns a short name of the outcome's kind, for a count.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::UnknownSegment { .. } => "unknown-segment",
            Self::OutOfStructure { .. } => "out-of-structure",
            Self::ExtraField { .. } => "extra-field",
            Self::ExtraRepetition { .. } => "extra-repetition",
            Self::ExtraComponent { .. } => "extra-component",
            Self::ExtraSubcomponent { .. } => "extra-subcomponent",
            Self::UnreadPrecision { .. } => "unread-precision",
            Self::EarlierVersion { .. } => "earlier-version",
            Self::VersionSelected { .. } => "version-selected",
            Self::MissingRequiredField { .. } => "missing-required-field",
            Self::OtherStructure { .. } => "other-structure",
            Self::WithdrawnStructure { .. } => "withdrawn-structure",
        }
    }
}

/// A segment placed in the structure.
#[derive(Debug, Clone)]
pub struct Placed {
    /// The index of the segment in [`Message::segments`].
    pub index: usize,
    /// The node of the structure the segment fills.
    pub node: &'static SegmentRef,
    /// The segment's occurrence at that node, from 0.
    pub occurrence: usize,
}

/// One instance of a segment group.
#[derive(Debug, Clone)]
pub struct Instance {
    /// The group definition.
    pub group: &'static Group,
    /// The instance's occurrence at its node, from 0.
    pub occurrence: usize,
    /// The segments and group instances inside it, in message order.
    pub items: Vec<Item>,
}

/// One entry of a grouped message.
#[derive(Debug, Clone)]
pub enum Item {
    /// A placed segment.
    Segment(Placed),
    /// A group instance.
    Group(Instance),
}

/// A message grouped by its structure.
#[derive(Debug, Clone)]
pub struct Parsed {
    message: Message,
    structure: &'static Structure,
    items: Vec<Item>,
    unplaced: Vec<Unplaced>,
    refusals: Vec<Refusal>,
}

impl Parsed {
    /// Returns the message.
    #[must_use]
    pub const fn message(&self) -> &Message {
        &self.message
    }

    /// Returns this message with each field `places` names left empty, for a
    /// receiver that reads the rest of a message without them.
    ///
    /// The segments keep their places, and nothing is parsed or refused anew.
    #[must_use]
    pub fn without(mut self, places: &[Location]) -> Self {
        for at in places {
            self.message.clear(at);
        }
        self
    }

    /// Returns this message with `text` as the one value of each field `places` names, for a
    /// receiver that reads a segment as saying something else than its sender wrote.
    ///
    /// A delimiter in `text` is a character of the value. The segments keep their places, and
    /// nothing is parsed or refused anew.
    #[must_use]
    pub fn with_text(mut self, places: &[Location], text: &str) -> Self {
        for at in places {
            self.message.write(at, (text, text));
        }
        self
    }

    /// Returns this message with `text` as the one value of each field `places` names, for a
    /// receiver that knows what its sender left out.
    ///
    /// It is [`Parsed::with_text`] but for what [`Field::written`] returns of these fields,
    /// which is empty: the sender wrote nothing there.
    #[must_use]
    pub fn with_unwritten(mut self, places: &[Location], text: &str) -> Self {
        for at in places {
            self.message.write(at, (text, ""));
        }
        self
    }

    /// Returns the structure the message was grouped by.
    #[must_use]
    pub const fn structure(&self) -> &'static Structure {
        self.structure
    }

    /// Returns the structure's name without its variant suffix, for example
    /// `ORU_R01` for `ORU_R01-A`.
    #[must_use]
    pub fn structure_name(&self) -> &'static str {
        base_name(self.structure.id)
    }

    /// Returns the top-level segments and group instances.
    #[must_use]
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// Returns the segments and fields the parse does not carry.
    #[must_use]
    pub fn unplaced(&self) -> &[Unplaced] {
        &self.unplaced
    }

    /// Returns the refusals, lexical ones first.
    #[must_use]
    pub fn refusals(&self) -> &[Refusal] {
        &self.refusals
    }

    /// Returns the location of the segment at `index` of the message.
    #[must_use]
    pub fn location(&self, index: usize) -> Location {
        let segments = self.message.segments();
        let Some(segment) = segments.get(index) else {
            return Location::default();
        };
        let sequence = segments
            .iter()
            .take(index.saturating_add(1))
            .filter(|other| other.id == segment.id)
            .count();
        Location::segment(&segment.id, sequence)
    }
}

/// The name of a structure id without its variant suffix.
fn base_name(id: &'static str) -> &'static str {
    match id.rsplit_once('-') {
        Some((base, variant)) if variant.len() == 1 => base,
        _ => id,
    }
}

/// One open group instance while the segments are placed.
struct Frame {
    profile: &'static profile::Profile,
    version: &'static str,
    nodes: &'static [Node],
    group: Option<&'static Group>,
    occurrence: usize,
    at: usize,
    counts: Vec<usize>,
    items: Vec<Item>,
}
