//! The FHIR XML representation shared by every version module, over the
//! version's element schema.
//!
//! XML carries the same element tree as JSON, in the definition's element
//! order: a primitive's value is the `value` attribute, an element id the `id`
//! attribute, `Extension.url` an attribute, a choice element is named with its
//! type, a resource is an element named by its type in the
//! `http://hl7.org/fhir` namespace, a nested resource sits inside its wrapper
//! element, and `Narrative.div` is XHTML passed through
//! (<https://hl7.org/fhir/R4B/xml.html>). The conversion runs between XML and
//! the FHIR JSON object model, so the JSON codec's strictness applies to both.

use std::borrow::Cow;

use quick_xml::events::attributes::Attribute;
use quick_xml::events::{BytesEnd, BytesStart, BytesText, Event};
use quick_xml::name::{Namespace, QName, ResolveResult};
use quick_xml::{NsReader, Writer, XmlVersion};

use super::codec::{DecodeError, DecodeErrorKind, EncodeError, Number, Object, Path, Value};
use super::schema::{FieldSchema, Kind, Schemas, TypeSchema, ValueKind};

/// The FHIR XML namespace.
pub const FHIR_NAMESPACE: &str = "http://hl7.org/fhir";

/// The XHTML namespace, the one the narrative `div` is in.
const XHTML_NAMESPACE: &str = "http://www.w3.org/1999/xhtml";

/// The XML Schema instance namespace, which a resource never declares.
const XML_SCHEMA_INSTANCE_NAMESPACE: &str = "http://www.w3.org/2001/XMLSchema-instance";

/// Writes `object`, a resource in the JSON object model, as FHIR XML.
///
/// # Errors
///
/// Returns [`EncodeError`] when the object names no resource type the schema
/// knows, or a value has no XML form, a narrative `div` that is no well-formed
/// XHTML `div` in the XHTML namespace among them, named by its element path.
pub fn to_xml(schemas: &Schemas, object: &Object) -> Result<String, EncodeError> {
    let mut writer = Writer::new(Vec::new());
    let root = match object.get("resourceType") {
        Some(Value::String(name)) => name.as_str(),
        _ => "Resource",
    };
    write_resource(schemas, &mut writer, object, true, &mut Path::root(root))?;
    String::from_utf8(writer.into_inner()).map_err(|_| EncodeError::Xml {
        reason: String::from("the writer produced invalid UTF-8"),
    })
}

fn xml_error(reason: impl std::fmt::Display) -> EncodeError {
    EncodeError::Xml {
        reason: reason.to_string(),
    }
}

fn write_resource(
    schemas: &Schemas,
    writer: &mut Writer<Vec<u8>>,
    object: &Object,
    root: bool,
    path: &mut Path,
) -> Result<(), EncodeError> {
    let name = match object.get("resourceType") {
        Some(Value::String(name)) => name.as_str(),
        _ => {
            return Err(EncodeError::Xml {
                reason: String::from("the resource names no resourceType"),
            });
        }
    };
    let schema = schemas
        .type_named(name)
        .filter(|_| schemas.is_resource(name))
        .ok_or_else(|| EncodeError::Xml {
            reason: format!("no schema for the resource type `{name}`"),
        })?;
    let mut start = BytesStart::new(name);
    if root {
        start.push_attribute(("xmlns", FHIR_NAMESPACE));
    }
    write_complex(
        schemas,
        writer,
        schema,
        object,
        start,
        &["resourceType"],
        path,
    )
}

/// Whether `object` carries `field`, so an element with no child is written
/// empty rather than opened and closed.
///
/// A primitive is present under its own name or under the `_name` object that
/// carries its id and extensions, and a choice is present under any of its
/// suffixed names.
fn present(field: &FieldSchema, object: &Object) -> bool {
    match field.kind {
        Kind::Attribute => false,
        Kind::Choice(variants) => variants.iter().any(|(suffix, _)| {
            with_key(&[field.name, suffix], |key| object.contains_key(key))
                || with_key(&["_", field.name, suffix], |key| object.contains_key(key))
        }),
        Kind::Primitive(_) => {
            object.contains_key(field.name)
                || with_key(&["_", field.name], |key| object.contains_key(key))
        }
        _ => object.contains_key(field.name),
    }
}

/// The longest key [`with_key`] joins on the stack.
const KEY_BYTES: usize = 128;

/// Runs `f` over `parts` joined into one key, joined on the stack when it
/// fits, so looking up a key the object may not carry allocates nothing.
fn with_key<R>(parts: &[&str], f: impl FnOnce(&str) -> R) -> R {
    let mut buffer = [0_u8; KEY_BYTES];
    let mut len = 0_usize;
    for part in parts {
        let end = len.saturating_add(part.len());
        match buffer.get_mut(len..end) {
            Some(slot) => slot.copy_from_slice(part.as_bytes()),
            None => return f(&parts.concat()),
        }
        len = end;
    }
    match buffer.get(..len).map(std::str::from_utf8) {
        Some(Ok(key)) => f(key),
        _ => f(&parts.concat()),
    }
}

/// Writes one complex element: its attributes on the start tag, then its
/// children in schema order.
fn write_complex(
    schemas: &Schemas,
    writer: &mut Writer<Vec<u8>>,
    schema: &TypeSchema,
    object: &Object,
    mut start: BytesStart<'_>,
    skip: &[&str],
    path: &mut Path,
) -> Result<(), EncodeError> {
    for field in schema.fields {
        if field.kind == Kind::Attribute
            && let Some(Value::String(text)) = object.get(field.name)
        {
            start.push_attribute((field.name, text.as_str()));
        }
    }
    let children = schema
        .fields
        .iter()
        .any(|field| !skip.contains(&field.name) && present(field, object));
    if !children {
        writer.write_event(Event::Empty(start)).map_err(xml_error)?;
        return Ok(());
    }
    let name = start.name().as_ref().to_owned();
    writer.write_event(Event::Start(start)).map_err(xml_error)?;
    for field in schema.fields {
        if skip.contains(&field.name) {
            continue;
        }
        write_field(schemas, writer, field, field.name, field.kind, object, path)?;
    }
    writer
        .write_event(Event::End(BytesEnd::new(name)))
        .map_err(xml_error)
}

/// Writes a primitive field: its value, its `_name` id and extensions, or both.
///
/// A repeating primitive writes one element per position, and the two arrays
/// need not be the same length, so the longer decides how many elements there
/// are (<https://hl7.org/fhir/R4B/json.html#primitive>).
fn write_primitive_field(
    schemas: &Schemas,
    writer: &mut Writer<Vec<u8>>,
    field: &FieldSchema,
    name: &str,
    object: &Object,
    path: &mut Path,
) -> Result<(), EncodeError> {
    let values = object.get(name);
    let elements = with_key(&["_", name], |key| object.get(key));
    if values.is_none() && elements.is_none() {
        return Ok(());
    }
    if !field.many {
        return path.with(name, |path| {
            write_primitive(
                schemas,
                writer,
                name,
                values.filter(|v| !v.is_null()),
                elements.and_then(Value::as_object),
                path,
            )
        });
    }
    let values = values.and_then(Value::as_array);
    let elements = elements.and_then(Value::as_array);
    let len = values
        .map_or(0, <[Value]>::len)
        .max(elements.map_or(0, <[Value]>::len));
    for index in 0..len {
        let value = values.and_then(|v| v.get(index)).filter(|v| !v.is_null());
        let element = elements
            .and_then(|e| e.get(index))
            .and_then(Value::as_object);
        path.with_index(name, index, |path| {
            write_primitive(schemas, writer, name, value, element, path)
        })?;
    }
    Ok(())
}

/// Writes a complex field: one element per item, each over the named type's
/// own schema.
fn write_complex_field(
    schemas: &Schemas,
    writer: &mut Writer<Vec<u8>>,
    field: &FieldSchema,
    name: &str,
    type_name: &str,
    object: &Object,
    path: &mut Path,
) -> Result<(), EncodeError> {
    let schema = schemas
        .type_named(type_name)
        .ok_or_else(|| EncodeError::Xml {
            reason: format!("no schema for the type `{type_name}`"),
        })?;
    for (index, item) in items(object.get(name), field.many).into_iter().enumerate() {
        let item = item.as_object().ok_or_else(|| EncodeError::Xml {
            reason: format!("`{name}` is not an object"),
        })?;
        at(path, name, field.many, index, |path| {
            write_complex(
                schemas,
                writer,
                schema,
                item,
                BytesStart::new(name),
                &[],
                path,
            )
        })?;
    }
    Ok(())
}

/// Runs `write` with `path` stepped into the item `index` of the field
/// `name`, the index named only for a repeating field.
fn at<T>(
    path: &mut Path,
    name: &str,
    many: bool,
    index: usize,
    write: impl FnOnce(&mut Path) -> Result<T, EncodeError>,
) -> Result<T, EncodeError> {
    if many {
        path.with_index(name, index, write)
    } else {
        path.with(name, write)
    }
}

fn write_field(
    schemas: &Schemas,
    writer: &mut Writer<Vec<u8>>,
    field: &FieldSchema,
    name: &str,
    kind: Kind,
    object: &Object,
    path: &mut Path,
) -> Result<(), EncodeError> {
    match kind {
        Kind::Attribute => Ok(()),
        Kind::Choice(variants) => {
            for (suffix, kind) in variants {
                with_key(&[name, suffix], |key| {
                    write_field(schemas, writer, field, key, *kind, object, path)
                })?;
            }
            Ok(())
        }
        Kind::Primitive(_) => write_primitive_field(schemas, writer, field, name, object, path),
        Kind::Complex(type_name) => {
            write_complex_field(schemas, writer, field, name, type_name, object, path)
        }
        Kind::Resource => {
            for (index, item) in items(object.get(name), field.many).into_iter().enumerate() {
                let item = item.as_object().ok_or_else(|| EncodeError::Xml {
                    reason: format!("`{name}` is not an object"),
                })?;
                writer
                    .write_event(Event::Start(BytesStart::new(name)))
                    .map_err(xml_error)?;
                at(path, name, field.many, index, |path| {
                    write_resource(schemas, writer, item, false, path)
                })?;
                writer
                    .write_event(Event::End(BytesEnd::new(name)))
                    .map_err(xml_error)?;
            }
            Ok(())
        }
        Kind::Xhtml => {
            if with_key(&["_", name], |key| object.contains_key(key)) {
                return Err(EncodeError::Xml {
                    reason: format!(
                        "`_{name}`: an XHTML element carries no id or extension in XML"
                    ),
                });
            }
            match object.get(name) {
                None => Ok(()),
                Some(Value::String(raw)) => {
                    path.with(name, |path| xhtml_div(raw, path))?;
                    writer
                        .write_event(Event::Text(BytesText::from_escaped(raw.as_str())))
                        .map_err(xml_error)
                }
                Some(_) => Err(EncodeError::Xml {
                    reason: format!("`{name}` is not a string"),
                }),
            }
        }
    }
}

/// Refuses a narrative `div` string the XML form cannot carry, located at
/// `path`.
///
/// The JSON form is "a single escaped string of XHTML" whose root "needs to be
/// a `<div>` in the xhtml namespace" (R4 json.html §2.6.2.1 and §2.6.2.4), and
/// the XML form writes that `div` as an element of the document, so a string
/// that is no well-formed `div` in the XHTML namespace would make the document
/// malformed. The string is read by the rules [`read_xhtml`] holds an XML
/// narrative to, with nothing but whitespace around the one `div`.
fn xhtml_div(raw: &str, path: &mut Path) -> Result<(), EncodeError> {
    let refused = |path: &Path, reason: &dyn std::fmt::Display| EncodeError::Xml {
        reason: format!(
            "{}: the narrative is no well-formed XHTML div in the XHTML namespace: {reason}",
            path.location()
        ),
    };
    let mut reader = NsReader::from_str(raw);
    reader.config_mut().trim_text(true);
    let mut seen = false;
    loop {
        let event = reader.read_event().map_err(|e| refused(path, &e))?;
        let (start, empty) = match event {
            Event::Eof if seen => return Ok(()),
            Event::Eof => return Err(refused(path, &"it holds no element")),
            Event::Start(start) if !seen => (start, false),
            Event::Empty(start) if !seen => (start, true),
            _ => return Err(refused(path, &"it holds content beside one root element")),
        };
        if local_name(start.name().as_ref()) != "div" {
            return Err(refused(path, &"its root element is no div"));
        }
        read_xhtml(&mut reader, &start, empty, path).map_err(|e| refused(path, &e.kind))?;
        seen = true;
    }
}

/// The items of a field's value: the array's entries when it repeats, else
/// the value itself.
fn items(value: Option<&Value>, many: bool) -> Vec<&Value> {
    match value {
        None => Vec::new(),
        Some(Value::Array(items)) if many => items.iter().collect(),
        Some(value) => vec![value],
    }
}

fn write_primitive(
    schemas: &Schemas,
    writer: &mut Writer<Vec<u8>>,
    name: &str,
    value: Option<&Value>,
    element: Option<&Object>,
    path: &mut Path,
) -> Result<(), EncodeError> {
    let mut start = BytesStart::new(name);
    if let Some(Value::String(id)) = element.and_then(|e| e.get("id")) {
        start.push_attribute(("id", id.as_str()));
    }
    if let Some(value) = value {
        let text = match value {
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => n.to_string(),
            Value::String(s) => s.clone(),
            _ => {
                return Err(EncodeError::Xml {
                    reason: format!("`{name}` is not a primitive value"),
                });
            }
        };
        start.push_attribute(("value", text.as_str()));
    }
    let extensions = element
        .and_then(|e| e.get("extension"))
        .and_then(Value::as_array);
    match extensions {
        Some(extensions) if !extensions.is_empty() => {
            let schema = schemas
                .type_named("Extension")
                .ok_or_else(|| EncodeError::Xml {
                    reason: String::from("no schema for the type `Extension`"),
                })?;
            writer.write_event(Event::Start(start)).map_err(xml_error)?;
            for (index, extension) in extensions.iter().enumerate() {
                let extension = extension.as_object().ok_or_else(|| EncodeError::Xml {
                    reason: format!("`_{name}.extension` is not an object"),
                })?;
                path.with_index("extension", index, |path| {
                    write_complex(
                        schemas,
                        writer,
                        schema,
                        extension,
                        BytesStart::new("extension"),
                        &[],
                        path,
                    )
                })?;
            }
            writer
                .write_event(Event::End(BytesEnd::new(name)))
                .map_err(xml_error)
        }
        _ => writer.write_event(Event::Empty(start)).map_err(xml_error),
    }
}

/// Reads FHIR XML into the JSON object model of the resource it carries.
///
/// # Errors
///
/// Returns [`DecodeError`] for malformed XML, a root element that is no
/// resource the schema knows, an unknown element or attribute, an element
/// outside the FHIR namespace or a prefixed attribute outside it (R4 xml.html
/// §2.6.1), a narrative `div` outside the XHTML namespace, a declaration of the XML Schema instance namespace (R4 xml.html
/// §2.6.1.1) anywhere, the narrative included, text where an element belongs, or a `value` that is not of the
/// primitive's kind.
pub fn from_xml(schemas: &Schemas, text: &str) -> Result<Object, DecodeError> {
    let mut reader = NsReader::from_str(text);
    reader.config_mut().trim_text(true);
    let mut path = Path::root("Resource");
    let malformed = |path: &Path, e: quick_xml::Error| {
        path.error(DecodeErrorKind::MalformedXml {
            reason: e.to_string(),
        })
    };
    let object = loop {
        match reader.read_event().map_err(|e| malformed(&path, e))? {
            Event::Decl(_) | Event::Comment(_) | Event::PI(_) | Event::DocType(_) => {}
            Event::Start(start) => {
                break read_resource(schemas, &mut reader, &start, false, &mut path)?;
            }
            Event::Empty(start) => {
                break read_resource(schemas, &mut reader, &start, true, &mut path)?;
            }
            Event::Eof => return Err(path.error(DecodeErrorKind::WrongRoot)),
            _ => return Err(path.error(DecodeErrorKind::UnexpectedText)),
        }
    };
    loop {
        match reader.read_event().map_err(|e| malformed(&path, e))? {
            Event::Eof => return Ok(object),
            Event::Comment(_) | Event::PI(_) => {}
            _ => return Err(path.error(DecodeErrorKind::UnexpectedText)),
        }
    }
}

fn local_name(name: &str) -> String {
    name.rsplit(':').next().unwrap_or(name).to_owned()
}

/// Whether `start`, the element the reader has just read, is in `namespace`
/// once its prefix, or the default namespace in scope, is resolved.
///
/// The namespace decides and the prefix never does: `<f:Patient
/// xmlns:f="http://hl7.org/fhir">` is a FHIR element, and `<x:Patient
/// xmlns:x="http://example.org">` or an unprefixed element with no default
/// namespace in scope is not (R4 xml.html §2.6.1,
/// <https://hl7.org/fhir/R4/xml.html>).
fn in_namespace(reader: &NsReader<&[u8]>, start: &BytesStart<'_>, namespace: &str) -> bool {
    matches!(
        reader.resolver().resolve_element(start.name()).0,
        ResolveResult::Bound(Namespace(bound)) if bound == namespace
    )
}

/// Refuses `start`, an element the reader has just read, at the child `name`
/// of `path` when its prefix has no namespace declaration in scope
/// ([`unbound_prefix`]).
fn refuse_unbound_element(
    reader: &NsReader<&[u8]>,
    start: &BytesStart<'_>,
    name: Option<&str>,
    path: &mut Path,
) -> Result<(), DecodeError> {
    let ResolveResult::Unknown(prefix) = reader.resolver().resolve_element(start.name()).0 else {
        return Ok(());
    };
    match name {
        Some(name) => path.with(name, |path| Err(unbound_prefix(&prefix, path))),
        None => Err(unbound_prefix(&prefix, path)),
    }
}

/// Reads one resource element.
///
/// A root or nested resource element outside the FHIR namespace is refused
/// as [`DecodeErrorKind::WrongRoot`]: "FHIR elements are always in the
/// namespace `http://hl7.org/fhir`" (R4 xml.html §2.6.1, the same rule in STU3
/// §2.6.1 and R5 §2.1.6.3, <https://hl7.org/fhir/R4/xml.html>).
fn read_resource(
    schemas: &Schemas,
    reader: &mut NsReader<&[u8]>,
    start: &BytesStart<'_>,
    empty: bool,
    path: &mut Path,
) -> Result<Object, DecodeError> {
    let name = local_name(start.name().as_ref());
    refuse_unbound_element(reader, start, None, path)?;
    let schema = schemas
        .type_named(&name)
        .filter(|_| schemas.is_resource(&name))
        .filter(|_| in_namespace(reader, start, FHIR_NAMESPACE))
        .ok_or_else(|| path.error(DecodeErrorKind::WrongRoot))?;
    let mut object = read_complex(schemas, reader, schema, start, empty, path)?;
    object.insert(String::from("resourceType"), Value::String(name));
    Ok(object)
}

/// The attribute's local name and unescaped value; `None` for a namespace
/// declaration.
///
/// A declaration of the XML Schema instance namespace is refused as
/// [`DecodeErrorKind::UnknownProperty`] at the declaring attribute's name:
/// exchanged content "SHALL NOT specify the schema or even contain the schema
/// instance namespace in the resource itself" (R4 xml.html §2.6.1.1, the same
/// rule in STU3 §2.6.1.1 and R5 §2.1.6.3.4,
/// <https://hl7.org/fhir/R4/xml.html>). An `xsi:` attribute such as
/// `xsi:schemaLocation` cannot be written without that declaration, so it is
/// refused with it.
///
/// FHIR's own attributes (`value`, `id`, `url`) are unprefixed; a prefixed
/// attribute is read only when its prefix resolves to the FHIR namespace, and
/// one in any other namespace is refused as
/// [`DecodeErrorKind::UnknownProperty`] at its local name: "the
/// only other namespace that occurs in FHIR resources is the XHTML namespace"
/// (R4 xml.html §2.6.1), and XHTML belongs only inside the narrative. One
/// under a prefix with no declaration in scope is malformed XML before any of
/// that ([`unbound_prefix`]).
fn attribute(
    reader: &NsReader<&[u8]>,
    attribute: Result<Attribute<'_>, quick_xml::events::attributes::AttrError>,
    path: &mut Path,
) -> Result<Option<(String, String)>, DecodeError> {
    let attribute = attribute.map_err(|e| {
        path.error(DecodeErrorKind::MalformedXml {
            reason: e.to_string(),
        })
    })?;
    let key = attribute.key.as_ref();
    let value = attribute
        .normalized_value(XmlVersion::Explicit1_0)
        .map_err(|e| {
            path.error(DecodeErrorKind::MalformedXml {
                reason: e.to_string(),
            })
        })?;
    if namespace_declaration(key, &value, path)? {
        return Ok(None);
    }
    match reader.resolver().resolve_attribute(QName(key)).0 {
        ResolveResult::Unbound => {}
        ResolveResult::Bound(Namespace(bound)) if bound == FHIR_NAMESPACE => {}
        ResolveResult::Unknown(prefix) => {
            return path.with(&local_name(key), |path| Err(unbound_prefix(&prefix, path)));
        }
        ResolveResult::Bound(_) => {
            return path.with(&local_name(key), |path| {
                Err(path.error(DecodeErrorKind::UnknownProperty))
            });
        }
    }
    Ok(Some((local_name(key), value.into_owned())))
}

/// Whether the attribute `key` with the unescaped `value` is a namespace
/// declaration, refusing a declaration of the XML Schema instance namespace
/// as [`DecodeErrorKind::UnknownProperty`] at `key` (R4 xml.html §2.6.1.1).
fn namespace_declaration(key: &str, value: &str, path: &mut Path) -> Result<bool, DecodeError> {
    if key != "xmlns" && !key.starts_with("xmlns:") {
        return Ok(false);
    }
    if value == XML_SCHEMA_INSTANCE_NAMESPACE {
        return path.with(
            key,
            |path| Err(path.error(DecodeErrorKind::UnknownProperty)),
        );
    }
    Ok(true)
}

fn read_complex(
    schemas: &Schemas,
    reader: &mut NsReader<&[u8]>,
    schema: &TypeSchema,
    start: &BytesStart<'_>,
    empty: bool,
    path: &mut Path,
) -> Result<Object, DecodeError> {
    let mut object = Object::new();
    well_formed_attributes(start, path)?;
    for attr in start.attributes() {
        let Some((key, value)) = attribute(reader, attr, path)? else {
            continue;
        };
        let known = schema
            .fields
            .iter()
            .any(|f| f.kind == Kind::Attribute && f.name == key);
        if !known {
            return path.with(&key, |path| {
                Err(path.error(DecodeErrorKind::UnknownProperty))
            });
        }
        object.insert(key, Value::String(value));
    }
    if empty {
        return Ok(object);
    }
    let mut collector = Collector::default();
    loop {
        let event = reader.read_event().map_err(|e| {
            path.error(DecodeErrorKind::MalformedXml {
                reason: e.to_string(),
            })
        })?;
        match event {
            Event::End(_) => break,
            Event::Eof => {
                return Err(path.error(DecodeErrorKind::MalformedXml {
                    reason: String::from("the document ends inside an element"),
                }));
            }
            Event::Comment(_) | Event::PI(_) => {}
            Event::Start(child) => {
                let child = child.into_owned();
                read_child(schemas, reader, schema, &child, false, path, &mut collector)?;
            }
            Event::Empty(child) => {
                let child = child.into_owned();
                read_child(schemas, reader, schema, &child, true, path, &mut collector)?;
            }
            _ => return Err(path.error(DecodeErrorKind::UnexpectedText)),
        }
    }
    collector.finish(schema, &mut object, path)?;
    Ok(object)
}

/// The children read so far, by element name, in arrival order.
#[derive(Default)]
struct Collector {
    /// Complex, resource, and XHTML values by name.
    values: Vec<(String, Value)>,
    /// Primitive positions by name: the value and the element object.
    primitives: Vec<(String, Option<Value>, Option<Value>)>,
}

impl Collector {
    fn finish(
        self,
        schema: &TypeSchema,
        object: &mut Object,
        path: &mut Path,
    ) -> Result<(), DecodeError> {
        Self::place_values(self.values, schema, object, path)?;
        Self::place_primitives(self.primitives, schema, object, path)?;
        drop_null_arrays(object);
        Ok(())
    }

    /// Places the complex and resource children, one key per element name.
    fn place_values(
        values: Vec<(String, Value)>,
        schema: &TypeSchema,
        object: &mut Object,
        path: &mut Path,
    ) -> Result<(), DecodeError> {
        for (name, value) in values {
            let many = field_of(schema, &name).is_some_and(|(f, _, _)| f.many);
            match object.get_mut(&name) {
                None if many => {
                    object.insert(name, Value::Array(vec![value]));
                }
                None => {
                    object.insert(name, value);
                }
                Some(Value::Array(items)) if many => items.push(value),
                Some(_) => {
                    return path.with(&name, |path| {
                        Err(path.error(DecodeErrorKind::WrongCardinality))
                    });
                }
            }
        }
        Ok(())
    }

    /// Places the primitive children: the value under its name, the id and
    /// extensions under `_name`.
    fn place_primitives(
        primitives: Vec<(String, Option<Value>, Option<Value>)>,
        schema: &TypeSchema,
        object: &mut Object,
        path: &mut Path,
    ) -> Result<(), DecodeError> {
        let mut seen: Vec<String> = Vec::new();
        for (name, value, element) in primitives {
            let many = field_of(schema, &name).is_some_and(|(f, _, _)| f.many);
            if many {
                push_primitive(object, &name, value, element, path)?;
                continue;
            }
            if seen.contains(&name) {
                return path.with(&name, |path| {
                    Err(path.error(DecodeErrorKind::WrongCardinality))
                });
            }
            seen.push(name.clone());
            if let Some(element) = element {
                object.insert(format!("_{name}"), element);
            }
            if let Some(value) = value {
                object.insert(name, value);
            }
        }
        Ok(())
    }
}

/// Appends one occurrence of a repeating primitive to both its arrays, so the
/// value and its `_name` element stay at the same position.
fn push_primitive(
    object: &mut Object,
    name: &str,
    value: Option<Value>,
    element: Option<Value>,
    path: &mut Path,
) -> Result<(), DecodeError> {
    let wrong = |path: &mut Path| {
        path.with(name, |path| {
            Err(path.error(DecodeErrorKind::WrongCardinality))
        })
    };
    if !object.contains_key(name) {
        object.insert(name.to_owned(), Value::Array(Vec::new()));
    }
    match object.get_mut(name) {
        Some(Value::Array(values)) => values.push(value.unwrap_or(Value::Null)),
        _ => return wrong(path),
    }
    let element = element.unwrap_or(Value::Null);
    match with_key(&["_", name], |key| object.get_mut(key)) {
        Some(Value::Array(elements)) => elements.push(element),
        Some(_) => return wrong(path),
        None => {
            object.insert(format!("_{name}"), Value::Array(vec![element]));
        }
    }
    Ok(())
}

/// Drops the arrays a repeating primitive left all null.
///
/// A repeating primitive without any value keeps only its `_name` array, and
/// without any element only its values
/// (<https://hl7.org/fhir/R4B/json.html#primitive>).
fn drop_null_arrays(object: &mut Object) {
    let names: Vec<String> = object
        .keys()
        .filter(|k| k.starts_with('_'))
        .cloned()
        .collect();
    for element_key in names {
        let all_null = |v: &Value| v.as_array().is_some_and(|a| a.iter().all(Value::is_null));
        if object.get(&element_key).is_some_and(all_null) {
            object.remove(&element_key);
        }
        let name = element_key.trim_start_matches('_').to_owned();
        if object.get(&name).is_some_and(all_null) {
            object.remove(&name);
        }
    }
}

/// The field a child element belongs to, with the JSON key and the kind of
/// the form it arrived in (a choice's variant).
fn field_of(schema: &TypeSchema, name: &str) -> Option<(&'static FieldSchema, String, Kind)> {
    for field in schema.fields {
        match field.kind {
            Kind::Attribute => {}
            Kind::Choice(variants) => {
                for (suffix, kind) in variants {
                    if name.strip_prefix(field.name) == Some(*suffix) {
                        return Some((field, name.to_owned(), *kind));
                    }
                }
            }
            kind if field.name == name => return Some((field, name.to_owned(), kind)),
            _ => {}
        }
    }
    None
}

fn read_child(
    schemas: &Schemas,
    reader: &mut NsReader<&[u8]>,
    schema: &TypeSchema,
    child: &BytesStart<'static>,
    empty: bool,
    path: &mut Path,
    collector: &mut Collector,
) -> Result<(), DecodeError> {
    let name = local_name(child.name().as_ref());
    refuse_unbound_element(reader, child, Some(&name), path)?;
    // NOTE: R4 xml.html §2.6.1: "FHIR elements are always in the namespace
    // http://hl7.org/fhir"; the narrative `div` is XHTML and `read_xhtml` reads it.
    let field = field_of(schema, &name)
        .filter(|(_, _, kind)| *kind == Kind::Xhtml || in_namespace(reader, child, FHIR_NAMESPACE));
    let Some((_, key, kind)) = field else {
        return path.with(&name, |path| {
            Err(path.error(DecodeErrorKind::UnknownElement))
        });
    };
    path.with(&key, |path| match kind {
        Kind::Attribute | Kind::Choice(_) => Err(path.error(DecodeErrorKind::UnknownElement)),
        Kind::Primitive(value_kind) => {
            let (value, element) = read_primitive(schemas, reader, child, empty, value_kind, path)?;
            collector.primitives.push((key.clone(), value, element));
            Ok(())
        }
        Kind::Complex(type_name) => {
            let nested = schemas
                .type_named(type_name)
                .ok_or_else(|| path.error(DecodeErrorKind::UnknownElement))?;
            let value = read_complex(schemas, reader, nested, child, empty, path)?;
            collector.values.push((key.clone(), Value::Object(value)));
            Ok(())
        }
        Kind::Resource => {
            let value = read_wrapped_resource(schemas, reader, empty, path)?;
            collector.values.push((key.clone(), Value::Object(value)));
            Ok(())
        }
        Kind::Xhtml => {
            let raw = read_xhtml(reader, child, empty, path)?;
            collector.values.push((key.clone(), Value::String(raw)));
            Ok(())
        }
    })
}

fn read_primitive(
    schemas: &Schemas,
    reader: &mut NsReader<&[u8]>,
    start: &BytesStart<'_>,
    empty: bool,
    kind: ValueKind,
    path: &mut Path,
) -> Result<(Option<Value>, Option<Value>), DecodeError> {
    let mut value = None;
    let mut element = Object::new();
    well_formed_attributes(start, path)?;
    for attr in start.attributes() {
        let Some((key, text)) = attribute(reader, attr, path)? else {
            continue;
        };
        match key.as_str() {
            "value" => value = Some(primitive_value(kind, &text, path)?),
            "id" => {
                element.insert(String::from("id"), Value::String(text));
            }
            other => {
                return path.with(other, |path| {
                    Err(path.error(DecodeErrorKind::UnknownProperty))
                });
            }
        }
    }
    if !empty {
        let schema = schemas
            .type_named("Extension")
            .ok_or_else(|| path.error(DecodeErrorKind::UnknownElement))?;
        let mut extensions = Vec::new();
        loop {
            let event = reader.read_event().map_err(|e| {
                path.error(DecodeErrorKind::MalformedXml {
                    reason: e.to_string(),
                })
            })?;
            match event {
                Event::End(_) => break,
                Event::Comment(_) | Event::PI(_) => {}
                Event::Start(child) => {
                    let child = child.into_owned();
                    let extension = read_extension(
                        schemas,
                        reader,
                        schema,
                        &child,
                        false,
                        path,
                        extensions.len(),
                    )?;
                    extensions.push(Value::Object(extension));
                }
                Event::Empty(child) => {
                    let child = child.into_owned();
                    let extension = read_extension(
                        schemas,
                        reader,
                        schema,
                        &child,
                        true,
                        path,
                        extensions.len(),
                    )?;
                    extensions.push(Value::Object(extension));
                }
                Event::Eof => {
                    return Err(path.error(DecodeErrorKind::MalformedXml {
                        reason: String::from("the document ends inside an element"),
                    }));
                }
                _ => return Err(path.error(DecodeErrorKind::UnexpectedText)),
            }
        }
        if !extensions.is_empty() {
            element.insert(String::from("extension"), Value::Array(extensions));
        }
    }
    if value.is_none() && element.is_empty() {
        return Err(path.error(DecodeErrorKind::Empty));
    }
    Ok((
        value,
        (!element.is_empty()).then_some(Value::Object(element)),
    ))
}

/// Reads one `extension` child of a primitive element.
fn read_extension(
    schemas: &Schemas,
    reader: &mut NsReader<&[u8]>,
    schema: &TypeSchema,
    child: &BytesStart<'static>,
    empty: bool,
    path: &mut Path,
    index: usize,
) -> Result<Object, DecodeError> {
    let name = local_name(child.name().as_ref());
    refuse_unbound_element(reader, child, Some(&name), path)?;
    if name != "extension" || !in_namespace(reader, child, FHIR_NAMESPACE) {
        return path.with(&name, |path| {
            Err(path.error(DecodeErrorKind::UnknownElement))
        });
    }
    path.with_index("extension", index, |path| {
        read_complex(schemas, reader, schema, child, empty, path)
    })
}

fn primitive_value(kind: ValueKind, text: &str, path: &Path) -> Result<Value, DecodeError> {
    match kind {
        ValueKind::Boolean => match text {
            "true" => Ok(Value::Bool(true)),
            "false" => Ok(Value::Bool(false)),
            _ => Err(path.error(DecodeErrorKind::BadValue)),
        },
        ValueKind::Integer => text
            .parse::<i64>()
            .map(|i| Value::Number(Number::from(i)))
            .map_err(|_| path.error(DecodeErrorKind::BadValue)),
        ValueKind::Decimal => text
            .parse::<Number>()
            .map(Value::Number)
            .map_err(|_| path.error(DecodeErrorKind::BadValue)),
        ValueKind::Text => Ok(Value::String(text.to_owned())),
    }
}

/// Reads the one resource inside a wrapper element such as `contained`.
fn read_wrapped_resource(
    schemas: &Schemas,
    reader: &mut NsReader<&[u8]>,
    empty: bool,
    path: &mut Path,
) -> Result<Object, DecodeError> {
    if empty {
        return Err(path.error(DecodeErrorKind::Empty));
    }
    let mut resource = None;
    loop {
        let event = reader.read_event().map_err(|e| {
            path.error(DecodeErrorKind::MalformedXml {
                reason: e.to_string(),
            })
        })?;
        match event {
            Event::End(_) => break,
            Event::Comment(_) | Event::PI(_) => {}
            Event::Start(inner) => {
                let inner = inner.into_owned();
                if resource.is_some() {
                    return Err(path.error(DecodeErrorKind::WrongCardinality));
                }
                resource = Some(read_resource(schemas, reader, &inner, false, path)?);
            }
            Event::Empty(inner) => {
                let inner = inner.into_owned();
                if resource.is_some() {
                    return Err(path.error(DecodeErrorKind::WrongCardinality));
                }
                resource = Some(read_resource(schemas, reader, &inner, true, path)?);
            }
            Event::Eof => {
                return Err(path.error(DecodeErrorKind::MalformedXml {
                    reason: String::from("the document ends inside an element"),
                }));
            }
            _ => return Err(path.error(DecodeErrorKind::UnexpectedText)),
        }
    }
    resource.ok_or_else(|| path.error(DecodeErrorKind::Empty))
}

/// Reads the narrative `div` as the self-contained XHTML string FHIR JSON
/// carries.
///
/// The JSON form is "a single escaped string of XHTML" whose root "needs to be
/// a `<div>` in the xhtml namespace" (R4 json.html §2.6.2.1 and §2.6.2.4,
/// <https://hl7.org/fhir/R4/json.html>), and the characters between its first
/// `>` and last `<` are the content a browser takes as `innerHTML` (R4
/// narrative.html §2.4.0, <https://hl7.org/fhir/R4/narrative.html#xhtml>).
/// The string is therefore written in the default-namespace form the R4 JSON
/// example shows, `<div xmlns="http://www.w3.org/1999/xhtml">`: every element
/// loses its prefix, every prefixed namespace declaration is dropped, and the
/// root declares the XHTML namespace when the source declared it on an
/// ancestor. Each attribute value keeps its escaped source text and is written
/// in double quotes, with a `"` it held escaped as `&quot;` (XML 1.0 §2.3
/// `AttValue`, §4.6, <https://www.w3.org/TR/xml/#NT-AttValue>). Text,
/// references, CDATA sections and comments are copied verbatim.
///
/// An element outside the XHTML namespace, the `div` or any element inside
/// it, is refused as [`DecodeErrorKind::UnknownElement`]: "the only other
/// namespace that occurs in FHIR resources is the XHTML namespace" (R4 xml.html
/// §2.6.1), and the narrative is "a root `<div>` element in the xhtml
/// namespace" (R5 xml.html §2.1.6.3.3). A prefixed attribute other than one in
/// the `xml` namespace is refused as [`DecodeErrorKind::UnknownProperty`] for
/// the same reason. A declaration of the XML Schema instance namespace on any
/// of these elements is refused as in the rest of the resource (R4 xml.html
/// §2.6.1.1). An element or attribute name under a prefix with no declaration
/// in scope is refused as [`DecodeErrorKind::MalformedXml`] before either rule
/// ([`unbound_prefix`]). The content rules `txt-1` and `txt-2` are invariants
/// of `Narrative.div` (R4 narrative.html#Narrative), which the profile
/// validator evaluates; the reader holds the div to well-formed XML alone.
fn read_xhtml(
    reader: &mut NsReader<&[u8]>,
    start: &BytesStart<'_>,
    empty: bool,
    path: &mut Path,
) -> Result<String, DecodeError> {
    let mut raw = String::new();
    write_xhtml_tag(reader, start, true, empty, &mut raw, path)?;
    if empty {
        return Ok(raw);
    }
    // NOTE: R4 narrative.html §2.4.0: the content is the characters between
    // the first `>` and the last `<`, so its whitespace is carried untrimmed.
    reader.config_mut().trim_text(false);
    let copied = copy_xhtml_content(reader, &mut raw, path);
    reader.config_mut().trim_text(true);
    copied.map(|()| raw)
}

/// Copies the content of the XHTML element whose start tag `raw` holds, up to
/// and including its end tag.
fn copy_xhtml_content(
    reader: &mut NsReader<&[u8]>,
    raw: &mut String,
    path: &mut Path,
) -> Result<(), DecodeError> {
    let mut depth: usize = 1;
    loop {
        let event = reader.read_event().map_err(|e| {
            path.error(DecodeErrorKind::MalformedXml {
                reason: e.to_string(),
            })
        })?;
        match event {
            Event::Start(element) => {
                write_xhtml_tag(reader, &element, false, false, raw, path)?;
                depth = depth.saturating_add(1);
            }
            Event::Empty(element) => write_xhtml_tag(reader, &element, false, true, raw, path)?,
            Event::End(element) => {
                raw.push_str("</");
                raw.push_str(&local_name(element.name().as_ref()));
                raw.push('>');
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Ok(());
                }
            }
            Event::Text(text) => raw.push_str(&text),
            Event::GeneralRef(reference) => {
                raw.push('&');
                raw.push_str(&reference);
                raw.push(';');
            }
            Event::CData(data) => {
                raw.push_str("<![CDATA[");
                raw.push_str(&data);
                raw.push_str("]]>");
            }
            Event::Comment(comment) => {
                raw.push_str("<!--");
                raw.push_str(&comment);
                raw.push_str("-->");
            }
            Event::PI(instruction) => {
                raw.push_str("<?");
                raw.push_str(&instruction);
                raw.push_str("?>");
            }
            Event::Decl(_) | Event::DocType(_) => {
                return Err(path.error(DecodeErrorKind::UnexpectedText));
            }
            Event::Eof => {
                return Err(path.error(DecodeErrorKind::MalformedXml {
                    reason: String::from("the document ends inside an element"),
                }));
            }
        }
    }
}

/// Writes the start tag of `element`, an XHTML element the reader has just
/// read, in the default-namespace form [`read_xhtml`] describes.
fn write_xhtml_tag(
    reader: &NsReader<&[u8]>,
    element: &BytesStart<'_>,
    root: bool,
    empty: bool,
    raw: &mut String,
    path: &mut Path,
) -> Result<(), DecodeError> {
    well_formed_attributes(element, path)?;
    let mut attributes = Vec::new();
    for attr in element.attributes() {
        let attr = attr.map_err(|e| {
            path.error(DecodeErrorKind::MalformedXml {
                reason: e.to_string(),
            })
        })?;
        refuse_schema_instance(&attr, path)?;
        attributes.push(attr);
    }
    if let ResolveResult::Unknown(prefix) = reader.resolver().resolve_element(element.name()).0 {
        return Err(unbound_prefix(&prefix, path));
    }
    for attr in &attributes {
        if let ResolveResult::Unknown(prefix) = reader.resolver().resolve_attribute(attr.key).0 {
            let key = attr.key.as_ref();
            return path.with(key, |path| Err(unbound_prefix(&prefix, path)));
        }
    }
    if !in_namespace(reader, element, XHTML_NAMESPACE) {
        return Err(path.error(DecodeErrorKind::UnknownElement));
    }
    let mut tag = String::new();
    let mut declared = false;
    for attr in &attributes {
        let key = attr.key.as_ref();
        if key == "xmlns" {
            if attribute_value(attr, path)? != XHTML_NAMESPACE {
                continue;
            }
            declared = true;
        } else if key.starts_with("xmlns:") {
            continue;
        } else if key.contains(':') && !key.starts_with("xml:") {
            return path.with(
                key,
                |path| Err(path.error(DecodeErrorKind::UnknownProperty)),
            );
        }
        tag.push(' ');
        tag.push_str(key);
        tag.push_str("=\"");
        tag.push_str(&attr.value.replace('"', "&quot;"));
        tag.push('"');
    }
    raw.push('<');
    raw.push_str(&local_name(element.name().as_ref()));
    if root && !declared {
        raw.push_str(" xmlns=\"");
        raw.push_str(XHTML_NAMESPACE);
        raw.push('"');
    }
    raw.push_str(&tag);
    raw.push_str(if empty { "/>" } else { ">" });
    Ok(())
}

/// Refuses a start tag whose attributes are not well-formed XML.
///
/// "STag ::= '<' Name (S Attribute)* S? '>'", "Attribute ::= Name Eq
/// AttValue" and "AttValue ::= '\"' (\[^<&\"\] | Reference)* '\"' | \"'\" (\[^<&'\]
/// | Reference)* \"'\"" (XML 1.0 §3.1 \[40\] \[41\] and §2.3 \[10\],
/// <https://www.w3.org/TR/xml/#NT-STag>): each attribute follows whitespace,
/// its name starts with a `NameStartChar` and goes on with `NameChar`s (§2.3
/// \[4\] \[4a\]), and its value holds no `<`. The parser's attribute iterator
/// accepts `a="1"b="2"` and a name such as `%title`, so the raw text of the
/// tag is read here, for the resource's elements and the narrative's alike.
fn well_formed_attributes(start: &BytesStart<'_>, path: &Path) -> Result<(), DecodeError> {
    let malformed = |reason: &str| {
        path.error(DecodeErrorKind::MalformedXml {
            reason: format!(
                "the start tag {}: {reason}",
                local_name(start.name().as_ref())
            ),
        })
    };
    let raw = start.attributes_raw();
    let mut chars = raw.chars().peekable();
    loop {
        let mut spaced = false;
        while chars.next_if(|c| is_xml_space(*c)).is_some() {
            spaced = true;
        }
        match chars.peek() {
            None | Some('/') => return Ok(()),
            Some(_) if !spaced => {
                return Err(malformed("an attribute does not follow whitespace"));
            }
            Some(_) => {}
        }
        let mut name = String::new();
        while let Some(c) = chars.next_if(|c| *c != '=' && !is_xml_space(*c)) {
            name.push(c);
        }
        let mut name_chars = name.chars();
        let named =
            name_chars.next().is_some_and(is_name_start_char) && name_chars.all(is_name_char);
        if !named {
            return Err(malformed(&format!("`{name}` is no XML name")));
        }
        while chars.next_if(|c| is_xml_space(*c)).is_some() {}
        if chars.next() != Some('=') {
            return Err(malformed(&format!("the attribute `{name}` has no `=`")));
        }
        while chars.next_if(|c| is_xml_space(*c)).is_some() {}
        let Some(quote @ ('"' | '\'')) = chars.next() else {
            return Err(malformed(&format!("the value of `{name}` is not quoted")));
        };
        loop {
            match chars.next() {
                Some(c) if c == quote => break,
                Some('<') => {
                    return Err(malformed(&format!("the value of `{name}` holds a `<`")));
                }
                Some(_) => {}
                None => return Err(malformed(&format!("the value of `{name}` is not closed"))),
            }
        }
    }
}

/// Whether `c` is XML whitespace, "S ::= (#x20 | #x9 | #xD | #xA)+" (XML 1.0
/// §2.3 \[3\]).
fn is_xml_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

/// Whether `c` may start an XML name (XML 1.0 §2.3 \[4\] `NameStartChar`).
fn is_name_start_char(c: char) -> bool {
    matches!(c,
        ':' | 'A'..='Z' | '_' | 'a'..='z'
        | '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}' | '\u{F8}'..='\u{2FF}'
        | '\u{370}'..='\u{37D}' | '\u{37F}'..='\u{1FFF}' | '\u{200C}'..='\u{200D}'
        | '\u{2070}'..='\u{218F}' | '\u{2C00}'..='\u{2FEF}' | '\u{3001}'..='\u{D7FF}'
        | '\u{F900}'..='\u{FDCF}' | '\u{FDF0}'..='\u{FFFD}' | '\u{10000}'..='\u{EFFFF}')
}

/// Whether `c` may go on an XML name (XML 1.0 §2.3 \[4a\] `NameChar`).
fn is_name_char(c: char) -> bool {
    is_name_start_char(c)
        || matches!(c,
            '-' | '.' | '0'..='9' | '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}')
}

/// The refusal of an element or attribute name, in the resource or in its
/// narrative, whose prefix has no namespace declaration in scope.
///
/// Such a document is not namespace-well-formed: "The namespace prefix,
/// unless it is `xml` or `xmlns`, MUST have been declared in a namespace
/// declaration attribute" (Namespaces in XML 1.0 §5, Namespace constraint:
/// Prefix Declared, <https://www.w3.org/TR/xml-names/#nsc-NSDeclared>), so the
/// reader refuses it as malformed XML before any FHIR rule applies.
fn unbound_prefix(prefix: &str, path: &Path) -> DecodeError {
    path.error(DecodeErrorKind::MalformedXml {
        reason: format!("the prefix {prefix} has no namespace declaration in scope"),
    })
}

/// The unescaped, normalized value of `attribute`.
fn attribute_value<'a>(
    attribute: &'a Attribute<'_>,
    path: &Path,
) -> Result<Cow<'a, str>, DecodeError> {
    attribute
        .normalized_value(XmlVersion::Explicit1_0)
        .map_err(|e| {
            path.error(DecodeErrorKind::MalformedXml {
                reason: e.to_string(),
            })
        })
}

/// Refuses `attribute` when it declares the XML Schema instance namespace.
fn refuse_schema_instance(attribute: &Attribute<'_>, path: &mut Path) -> Result<(), DecodeError> {
    let value = attribute_value(attribute, path)?;
    namespace_declaration(attribute.key.as_ref(), &value, path).map(drop)
}
