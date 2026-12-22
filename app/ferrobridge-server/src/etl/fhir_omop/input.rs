// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The input of `etl fhir`: a FHIR R4 Bundle, one resource, or an NDJSON
//! file of resources.

#![expect(
    clippy::disallowed_types,
    reason = "the input is FHIR JSON, read as it is written"
)]

use std::path::{Path, PathBuf};

use serde_json::Value;

/// An input the run cannot read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum InputError {
    /// The file could not be read.
    #[error("{path} could not be read")]
    Read {
        /// The file.
        path: PathBuf,
        /// What the file system reported.
        #[source]
        source: std::io::Error,
    },
    /// A line of an NDJSON file is no JSON.
    #[error("line {line} of {path} is no JSON")]
    Json {
        /// The file.
        path: PathBuf,
        /// The line, counted from 1.
        line: usize,
        /// What the parser reported.
        #[source]
        source: serde_json::Error,
    },
    /// A document of the input is no FHIR resource.
    #[error("item {item} of {path} is no FHIR resource: it carries no `resourceType`")]
    NotAResource {
        /// The file.
        path: PathBuf,
        /// The resource, counted from 1.
        item: usize,
    },
}

/// Reads the resources of a FHIR R4 Bundle, of one resource, or of an NDJSON
/// file of resources at `path`, in input order.
///
/// A document that parses whole is a Bundle, whose entries' resources are
/// read one by one (section 5.6), or one resource; anything else is read as
/// NDJSON, one resource per non-blank line (the FHIR Bulk Data format,
/// <https://hl7.org/fhir/uv/bulkdata/>).
///
/// # Errors
///
/// Returns [`InputError`] naming the file and the item that does not read.
pub fn read(path: &Path) -> Result<Vec<Value>, InputError> {
    let text = std::fs::read_to_string(path).map_err(|source| InputError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    let resources: Vec<Value> = match serde_json::from_str::<Value>(&text) {
        // NOTE: FHIR R4 Bundle.entry.resource is 0..1; an entry without one holds nothing to load.
        Ok(document) if resource_type(&document) == Some("Bundle") => document
            .get("entry")
            .and_then(Value::as_array)
            .map_or_default(|entries| {
                entries
                    .iter()
                    .filter_map(|entry| entry.get("resource").cloned())
                    .collect()
            }),
        Ok(document) => vec![document],
        Err(_whole) => {
            let mut resources = Vec::new();
            for (index, line) in text.lines().enumerate() {
                if line.trim().is_empty() {
                    continue;
                }
                resources.push(
                    serde_json::from_str(line).map_err(|source| InputError::Json {
                        path: path.to_path_buf(),
                        line: index.saturating_add(1),
                        source,
                    })?,
                );
            }
            resources
        }
    };
    for (index, resource) in resources.iter().enumerate() {
        if resource_type(resource).is_none() {
            return Err(InputError::NotAResource {
                path: path.to_path_buf(),
                item: index.saturating_add(1),
            });
        }
    }
    Ok(resources)
}

/// Returns the `resourceType` of `resource`.
#[must_use]
pub fn resource_type(resource: &Value) -> Option<&str> {
    resource.get("resourceType").and_then(Value::as_str)
}
