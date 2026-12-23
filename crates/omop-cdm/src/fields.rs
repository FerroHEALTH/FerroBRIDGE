// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The concepts that name a table's key column, which an
//! `*_event_field_concept_id` column holds beside the id of the linked row.
//!
//! CDM v5.4 asks for "the `CONCEPT_ID` that identifies which table and field" the
//! linked id came from. OHDSI builds those concepts from the CDM's own DDL as the
//! vocabulary `CDM`, class `Field`, each named `table.column`
//! (<https://github.com/OHDSI/Vocabulary-v5.0/blob/fd0ca46c1b41f0fd60972bf8427b6a9c8ad01eb3/CDM/load_stage.sql>),
//! so the loaded vocabulary answers them and no id is written from memory.

use std::collections::BTreeMap;

use crate::database::CdmPool;
use crate::graph::row::primary_key;
use crate::vocabulary::{ConceptId, LookupError};

/// The concept of the key column of each CDM table the vocabulary names one
/// for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyFields(BTreeMap<String, ConceptId>);

impl KeyFields {
    /// Reads the concepts from the vocabulary `pool` binds; a vocabulary
    /// loaded without `CDM` answers none.
    ///
    /// # Errors
    ///
    /// Returns [`LookupError::Query`] when the database fails the query and
    /// [`LookupError::Ambiguous`] when two concepts name one column.
    pub async fn read(pool: &CdmPool) -> Result<Self, LookupError> {
        let keys: BTreeMap<String, &str> = crate::generated::TABLES
            .iter()
            .filter_map(|table| {
                let key = primary_key(table)?;
                Some((format!("{}.{}", table.name, key.name), table.name))
            })
            .collect();
        let names: Vec<&str> = keys.keys().map(String::as_str).collect();
        let rows: Vec<(String, i32)> = sqlx::query_as(
            "SELECT lower(concept_name)::text, concept_id FROM concept
             WHERE vocabulary_id = 'CDM' AND concept_class_id = 'Field'
               AND standard_concept = 'S' AND invalid_reason IS NULL
               AND lower(concept_name) = ANY($1)
             ORDER BY concept_id",
        )
        .bind(names)
        .fetch_all(pool.pool())
        .await
        .map_err(|source| LookupError::Query {
            what: String::from("the concepts of the CDM's key columns"),
            source: Box::new(source),
        })?;
        let mut fields = BTreeMap::new();
        for (name, id) in rows {
            let Some(table) = keys.get(&name) else {
                continue;
            };
            let concept = ConceptId::new(id);
            if let Some(other) = fields.insert((*table).to_owned(), concept) {
                return Err(LookupError::Ambiguous {
                    what: format!("the column `{name}`"),
                    concept_ids: vec![other, concept],
                });
            }
        }
        Ok(Self(fields))
    }

    /// Returns the concept of the key column of `table`.
    #[must_use]
    pub fn of(&self, table: &str) -> Option<ConceptId> {
        self.0.get(table).copied()
    }
}
