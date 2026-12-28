// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The words of an allergy a failure asks about: `GET /operator/failures/{id}/words`, and
//! the answer of a person, `POST /operator/failures/{id}/words`.
//!
//! The words are patient data. The bridge reads them from the CDR for each request and
//! keeps them nowhere, and no `Debug` rendering here shows them. No specification governs
//! these documents: our own design.

use serde::{Deserialize, Serialize};

/// What `GET /operator/failures/{id}/words` answers with: the words a person has not
/// answered for yet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Words {
    /// The words, one for each question.
    pub asked: Vec<Asked>,
}

/// One allergy whose allergen came in words.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asked {
    /// The composition the words were read from, by id, which an answer names.
    pub composition: String,
    /// Every composition an answer is about, one for each patient with these words.
    pub compositions: Vec<String>,
    /// The words as the record holds them, `None` when the composition is deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<String>,
    /// The code of the sender beside them, when the record holds one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

impl core::fmt::Debug for Asked {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Asked")
            .field("composition", &self.composition)
            .field("compositions", &self.compositions.len())
            .finish_non_exhaustive()
    }
}

/// What a person says of the words of an allergy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Says {
    /// They name an allergen, also when the same allergy stands in the record under a code.
    /// The allergy stays, and the same words of this sender are asked about for no patient.
    NamesAnAllergen,
    /// They say that there is no allergy, and the allergy was deleted from the record. The
    /// next patient with these words is asked about.
    SaysThereIsNone,
}

/// The body of `POST /operator/failures/{id}/words`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    /// The composition of the words, as [`Asked`] names it.
    pub composition: String,
    /// What the words say.
    pub says: Says,
    /// Why, in the operator's words.
    pub reason: String,
}

/// What an answer became.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answered {
    /// Whether the answer closed the failure.
    pub is_closed: bool,
    /// The compositions that have to be deleted from the record first, by id. The answer is
    /// not recorded while there is one.
    pub standing: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::{Answer, Asked, Says};

    #[test]
    fn only_the_two_answers_are_read() {
        for (word, says) in [
            ("names-an-allergen", Some(Says::NamesAnAllergen)),
            ("says-there-is-none", Some(Says::SaysThereIsNone)),
            ("dismissed", None),
        ] {
            let body = format!(r#"{{"composition":"c-1","says":"{word}","reason":"seen"}}"#);
            let read = serde_json::from_str::<Answer>(&body);
            assert_eq!(says, read.ok().map(|answer| answer.says), "{word}");
        }
    }

    #[test]
    fn no_rendering_shows_the_words() {
        let asked = Asked {
            composition: String::from("c-1"),
            compositions: vec![String::from("c-1")],
            words: Some(String::from("Synthetic words")),
            code: Some(String::from("SYNTH")),
        };
        let shown = format!("{asked:?}");
        assert!(!shown.contains("Synthetic") && !shown.contains("SYNTH"));
    }
}
