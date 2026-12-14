// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The configuration tree read from its JSON Schema: one [`Section`] per
//! table, each holding its leaf [`Key`]s in the order the schema declares
//! them. No specification governs this reading: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the configuration reference is read from the JSON Schema the server generates"
)]

use serde_json::{Map, Value};

/// How a section is written in TOML.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    /// `[path]`: one table.
    Table,
    /// `[[path]]`: an array of tables.
    Array,
    /// `[path.<name>]`: one table per name the operator chooses.
    Named,
}

/// One table of the configuration tree.
#[derive(Debug, Clone)]
pub(crate) struct Section {
    /// The dotted path, `<name>` standing for an operator-chosen key.
    pub(crate) path: String,
    /// How the section is written.
    pub(crate) shape: Shape,
    /// The first paragraph of the table's description.
    pub(crate) description: String,
    /// Whether the table may be left out, which leaves its lane off.
    pub(crate) optional: bool,
    /// Whether an environment variable can reach the table's keys: a key
    /// under an array of tables has no single name.
    pub(crate) addressable: bool,
    /// The leaf keys, in declaration order.
    pub(crate) keys: Vec<Key>,
}

/// One leaf key.
#[derive(Debug, Clone)]
pub(crate) struct Key {
    /// The key as written.
    pub(crate) name: String,
    /// The key's type, as the page names it.
    pub(crate) kind: String,
    /// The default as TOML, `None` when the key has none.
    pub(crate) default: Option<String>,
    /// The first paragraph of the key's description.
    pub(crate) description: String,
}

/// The sections of the tree `root` describes, every table before the tables
/// it holds.
///
/// # Errors
/// A message naming the `$ref` the schema does not define.
pub(crate) fn sections(root: &Value) -> Result<Vec<Section>, String> {
    let defs = root
        .get("$defs")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let walker = Walker { defs: &defs };
    let mut out = Vec::new();
    let place = Place {
        path: String::new(),
        shape: Shape::Table,
        optional: false,
        addressable: true,
        described: None,
        inherited: None,
    };
    walker.table(root, &place, &mut out)?;
    out.retain(|section| !section.path.is_empty() || !section.keys.is_empty());
    Ok(out)
}

/// Where a table sits.
struct Place<'a> {
    /// The dotted path.
    path: String,
    /// How the table is written.
    shape: Shape,
    /// Whether the table may be left out.
    optional: bool,
    /// Whether an environment variable reaches its keys.
    addressable: bool,
    /// The holder's description of the table.
    described: Option<&'a str>,
    /// The holder's default of the table.
    inherited: Option<&'a Value>,
}

/// A table one table holds.
struct Child<'a> {
    /// The dotted path.
    path: String,
    /// The table's schema.
    node: &'a Value,
    /// How it is written.
    shape: Shape,
    /// Whether it may be left out.
    optional: bool,
    /// The holder's member schema.
    member: &'a Value,
}

/// Reads schemas against the `$defs` of one root.
struct Walker<'a> {
    /// The root's `$defs`.
    defs: &'a Map<String, Value>,
}

impl Walker<'_> {
    /// `node` with its `$ref` followed.
    fn resolve<'b>(&'b self, node: &'b Value) -> Result<&'b Value, String> {
        match node.get("$ref").and_then(Value::as_str) {
            Some(target) => {
                let name = target.trim_start_matches("#/$defs/");
                let def = self
                    .defs
                    .get(name)
                    .ok_or_else(|| format!("the schema defines no {target}"))?;
                self.resolve(def)
            }
            None => Ok(node),
        }
    }

    /// The schema `node` stands for once a `null` alternative is dropped, and
    /// whether it had one.
    fn unwrap<'b>(&'b self, node: &'b Value) -> Result<(&'b Value, bool), String> {
        let node = self.resolve(node)?;
        if let Some(Value::Array(types)) = node.get("type") {
            return Ok((node, types.iter().any(|t| t == "null")));
        }
        if let Some(Value::Array(branches)) = node.get("anyOf").or_else(|| node.get("oneOf")) {
            let (nulls, rest): (Vec<&Value>, Vec<&Value>) = branches
                .iter()
                .partition(|branch| branch.get("type").is_some_and(|t| t == "null"));
            if let ([_, ..], [one]) = (nulls.as_slice(), rest.as_slice()) {
                let (inner, _) = self.unwrap(one)?;
                return Ok((inner, true));
            }
        }
        Ok((node, false))
    }

    /// Whether `node` is a table with named members.
    fn is_table(node: &Value) -> bool {
        node.get("properties")
            .and_then(Value::as_object)
            .is_some_and(|members| !members.is_empty())
    }

    /// The table among the alternatives of `node`, when every alternative is
    /// a table or an array of tables.
    fn table_alternative<'b>(&'b self, node: &'b Value) -> Result<Option<&'b Value>, String> {
        let Some(Value::Array(branches)) = node.get("anyOf").or_else(|| node.get("oneOf")) else {
            return Ok(None);
        };
        let mut table = None;
        for branch in branches {
            let branch = self.resolve(branch)?;
            if branch.get("type").is_some_and(|t| t == "null") {
                continue;
            }
            if Self::is_table(branch) {
                table = table.or(Some(branch));
                continue;
            }
            let items = match branch.get("items") {
                Some(items) => Some(self.resolve(items)?),
                None => None,
            };
            if !items.is_some_and(Self::is_table) {
                return Ok(None);
            }
        }
        Ok(table)
    }

    /// The table a member holds, when it holds one.
    fn child<'b>(
        &'b self,
        path: String,
        member: &'b Value,
    ) -> Result<Result<Child<'b>, (&'b Value, bool)>, String> {
        let (target, nullable) = self.unwrap(member)?;
        if Self::is_table(target) {
            let (node, shape, optional) = (target, Shape::Table, nullable);
            return Ok(Ok(Child {
                path,
                node,
                shape,
                optional,
                member,
            }));
        }
        if let Some(items) = target.get("items") {
            let (item, _) = self.unwrap(items)?;
            if Self::is_table(item) {
                let (node, shape, optional) = (item, Shape::Array, true);
                return Ok(Ok(Child {
                    path,
                    node,
                    shape,
                    optional,
                    member,
                }));
            }
        }
        if let Some(table) = self.table_alternative(target)? {
            let (node, shape, optional) = (table, Shape::Table, true);
            return Ok(Ok(Child {
                path,
                node,
                shape,
                optional,
                member,
            }));
        }
        if let Some(value) = target
            .get("additionalProperties")
            .filter(|value| value.is_object())
        {
            let (value, _) = self.unwrap(value)?;
            if Self::is_table(value) {
                let path = join(&path, "<name>");
                let (node, shape, optional) = (value, Shape::Named, true);
                return Ok(Ok(Child {
                    path,
                    node,
                    shape,
                    optional,
                    member,
                }));
            }
        }
        Ok(Err((target, nullable)))
    }

    /// Adds the section at `place` described by `node`, then the sections of
    /// the tables it holds.
    fn table(&self, node: &Value, place: &Place<'_>, out: &mut Vec<Section>) -> Result<(), String> {
        // NOTE: no specification governs this: our own design; members are
        // sorted by name, since whether serde_json keeps the schema's order
        // depends on a feature another crate of the build may turn on.
        let mut members: Vec<(&String, &Value)> = node
            .get("properties")
            .and_then(Value::as_object)
            .map(|members| members.iter().collect())
            .unwrap_or_default();
        members.sort_by(|left, right| left.0.cmp(right.0));
        let mut keys = Vec::new();
        let mut children = Vec::new();
        for (name, member) in members {
            match self.child(join(&place.path, name), member)? {
                Ok(child) => children.push(child),
                Err((target, nullable)) => {
                    if target.get("deprecated").is_some_and(|d| d == true) {
                        continue;
                    }
                    // NOTE: no specification governs this: our own design; a
                    // holder's own default wins, as serde's container `default`
                    // fills a missing table from the holder.
                    let default = place
                        .inherited
                        .and_then(|table| table.get(name))
                        .or_else(|| member.get("default"))
                        .filter(|d| !d.is_null())
                        .map(toml_value);
                    keys.push(Key {
                        name: name.clone(),
                        kind: self.kind(target, nullable)?,
                        default,
                        description: first_paragraph(member.get("description")),
                    });
                }
            }
        }
        out.push(Section {
            path: place.path.clone(),
            shape: place.shape,
            description: first_paragraph(
                place
                    .described
                    .map(Value::from)
                    .as_ref()
                    .or_else(|| node.get("description")),
            ),
            optional: place.optional,
            addressable: place.addressable,
            keys,
        });
        for child in children {
            let name = child.path.rsplit('.').next().unwrap_or_default();
            let inherited = match child.shape {
                Shape::Table => place
                    .inherited
                    .and_then(|holder| holder.get(name))
                    .or_else(|| child.member.get("default"))
                    .filter(|d| d.is_object()),
                Shape::Array | Shape::Named => None,
            };
            let below = Place {
                path: child.path.clone(),
                shape: child.shape,
                optional: child.optional,
                addressable: place.addressable && child.shape != Shape::Array,
                described: child.member.get("description").and_then(Value::as_str),
                inherited,
            };
            self.table(child.node, &below, out)?;
        }
        Ok(())
    }

    /// The type of a leaf key, as the page names it.
    fn kind(&self, node: &Value, nullable: bool) -> Result<String, String> {
        let base = self.base_kind(node)?;
        Ok(if nullable {
            format!("{base}, optional")
        } else {
            base
        })
    }

    /// The type of `node` without its `null` alternative.
    fn base_kind(&self, node: &Value) -> Result<String, String> {
        let node = self.resolve(node)?;
        if let Some(values) = node.get("enum").and_then(Value::as_array) {
            return Ok(one_of(values.iter()));
        }
        if let Some(value) = node.get("const") {
            return Ok(one_of(std::iter::once(value)));
        }
        for alternatives in ["oneOf", "anyOf"] {
            if let Some(Value::Array(branches)) = node.get(alternatives) {
                let mut consts = Vec::new();
                let mut kinds = Vec::new();
                for branch in branches {
                    let branch = self.resolve(branch)?;
                    if branch.get("type").is_some_and(|t| t == "null") {
                        continue;
                    }
                    if let Some(value) = branch.get("const") {
                        consts.push(value.clone());
                    } else if let Some(values) = branch.get("enum").and_then(Value::as_array) {
                        consts.extend(values.iter().cloned());
                    } else {
                        kinds.push(self.base_kind(branch)?);
                    }
                }
                if kinds.is_empty() && !consts.is_empty() {
                    return Ok(one_of(consts.iter()));
                }
                if !consts.is_empty() {
                    kinds.push(one_of(consts.iter()));
                }
                kinds.dedup();
                return Ok(kinds.join(" or "));
            }
        }
        let primary = match node.get("type") {
            Some(Value::String(one)) => one.clone(),
            Some(Value::Array(many)) => many
                .iter()
                .filter_map(Value::as_str)
                .filter(|t| *t != "null")
                .collect::<Vec<_>>()
                .join(" or "),
            _ => String::from("value"),
        };
        if primary == "array"
            && let Some(items) = node.get("items")
        {
            let (item, _) = self.unwrap(items)?;
            return Ok(format!("array of {}", self.base_kind(item)?));
        }
        if primary == "object"
            && let Some(values) = node
                .get("additionalProperties")
                .filter(|value| value.is_object())
        {
            let (value, _) = self.unwrap(values)?;
            return Ok(format!("table of {}", self.base_kind(value)?));
        }
        Ok(primary)
    }
}

/// The constants `values` as a choice: `` `a`, `b` or `c` ``.
fn one_of<'a>(values: impl Iterator<Item = &'a Value>) -> String {
    let names: Vec<String> = values
        .map(|value| format!("`{}`", toml_value(value).trim_matches('"')))
        .collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        Some((last, _)) => last.clone(),
        None => String::from("value"),
    }
}

/// `path` and `name`, dotted.
fn join(path: &str, name: &str) -> String {
    if path.is_empty() {
        name.to_owned()
    } else {
        format!("{path}.{name}")
    }
}

/// The first paragraph of the description `text`, on one line, with
/// rustdoc's intra-doc links reduced to their text.
fn first_paragraph(text: Option<&Value>) -> String {
    let text = text.and_then(Value::as_str).unwrap_or_default();
    let first = text.split("\n\n").next().unwrap_or_default();
    unlink(&first.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// `text` with every `[label](target)` written as `label`, and every
/// `[label]` whose label is code written as the label alone.
fn unlink(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let (before, after) = rest.split_at(open);
        out.push_str(before);
        let Some(close) = after.find(']') else {
            out.push_str(after);
            return out;
        };
        let (label, tail) = after.split_at(close);
        let label = label.trim_start_matches('[');
        let tail = tail.trim_start_matches(']');
        if let Some(target) = tail.strip_prefix('(')
            && let Some(end) = target.find(')')
        {
            out.push_str(label);
            rest = target.split_at(end).1.trim_start_matches(')');
        } else if label.starts_with('`') && label.ends_with('`') {
            out.push_str(label);
            rest = tail;
        } else {
            out.push('[');
            out.push_str(label);
            out.push(']');
            rest = tail;
        }
    }
    out.push_str(rest);
    out
}

/// `value` as a TOML value: a JSON string is a valid TOML basic string, since
/// every JSON escape is a TOML one (TOML 1.0.0 §String).
pub(crate) fn toml_value(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => Value::String(s.clone()).to_string(),
        Value::Array(items) => format!(
            "[{}]",
            items.iter().map(toml_value).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(members) => {
            if members.is_empty() {
                return "{}".to_owned();
            }
            let mut members: Vec<(&String, &Value)> = members.iter().collect();
            members.sort_by(|left, right| left.0.cmp(right.0));
            format!(
                "{{ {} }}",
                members
                    .into_iter()
                    .filter(|(_, v)| !v.is_null())
                    .map(|(k, v)| format!("{} = {}", bare(k), toml_value(v)))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    }
}

/// `key` bare when TOML allows it, quoted otherwise (TOML 1.0.0 §Keys).
fn bare(key: &str) -> String {
    if !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        key.to_owned()
    } else {
        Value::String(key.to_owned()).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn a_nested_optional_table_and_its_keys_are_read_with_their_defaults() {
        let root = json!({
            "type": "object",
            "properties": {
                "server": {
                    "description": "The HTTP surface.",
                    "$ref": "#/$defs/Server",
                    "default": { "listen": "127.0.0.1:8080" }
                },
                "cdr": {
                    "description": "The CDR, when one is configured.",
                    "anyOf": [{ "$ref": "#/$defs/Cdr" }, { "type": "null" }]
                }
            },
            "$defs": {
                "Server": {
                    "type": "object",
                    "properties": {
                        "listen": { "type": "string", "description": "The socket address to bind." }
                    }
                },
                "Cdr": {
                    "type": "object",
                    "properties": {
                        "format": { "enum": ["json", "xml"], "default": "json" },
                        "timeout": { "type": ["integer", "null"] }
                    }
                }
            }
        });
        let sections = sections(&root).expect("the schema reads");
        let paths: Vec<&str> = sections.iter().map(|s| s.path.as_str()).collect();
        // The members are read sorted by name.
        assert_eq!(vec!["cdr", "server"], paths);
        let server = &sections[1];
        assert!(!server.optional);
        assert_eq!("The HTTP surface.", server.description);
        assert_eq!(
            Some("\"127.0.0.1:8080\""),
            server.keys[0].default.as_deref()
        );
        let cdr = &sections[0];
        assert!(cdr.optional);
        assert_eq!("`json` or `xml`", cdr.keys[0].kind);
        assert_eq!("integer, optional", cdr.keys[1].kind);
        assert_eq!(None, cdr.keys[1].default);
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn an_array_of_tables_is_not_addressable_by_the_environment() {
        let root = json!({
            "type": "object",
            "properties": {
                "users": { "type": "array", "items": { "$ref": "#/$defs/User" } }
            },
            "$defs": {
                "User": { "type": "object", "properties": { "id": { "type": "string" } } }
            }
        });
        let sections = sections(&root).expect("the schema reads");
        assert_eq!(Shape::Array, sections[0].shape);
        assert!(!sections[0].addressable);
    }

    #[test]
    fn an_intra_doc_link_reads_as_its_label() {
        assert_eq!(
            "Takes `Foo` from the page and the label",
            unlink("Takes [`Foo`] from the [page and the label](x)")
        );
    }
}
