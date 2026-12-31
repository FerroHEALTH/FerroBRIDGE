// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What tells one received message from another, and a repeat from a message
//! that reuses a number.
//!
//! A message control id (MSH-10) is unique within the system that sent it
//! (HL7 v2.4 §2.16.9.10), so the key names the sender beside it, and the
//! device a result came from, since several devices can share one sender
//! name. The digest of the content tells a message sent again from another
//! one under the same number. No specification governs how a receiver
//! recognises a repeat: our own design.

use crate::identity::record::{MESSAGE_TYPE_PREFIX, SourceVersion};
use crate::identity::store::Store;
use crate::identity::{ExternalResourceId, IdError};

/// What the digest a contribution is named by is taken for.
const CONTRIBUTION: &str = "message.contribution";

/// The sender of one message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MessageSender<'a> {
    /// The sending application (MSH-3), as its route names it.
    pub application: &'a str,
    /// The sending facility (MSH-4), as its route names it.
    pub facility: &'a str,
    /// The device the results came from, when the message names one.
    pub device: Option<&'a str>,
}

/// The key of one received message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageKey {
    /// The message type, as `ORU^R01`.
    message_type: ExternalResourceId,
    /// The sender and its message control id.
    id: ExternalResourceId,
    /// The digest of the content, in lower-case hexadecimal.
    digest: String,
    /// The entry its CONTRIBUTION is named by: the first one, or for the rest of a message
    /// that was stored in part the first one of the rest.
    named_by: usize,
}

impl MessageKey {
    /// Returns the key of the message `control_id` of `sender`, of
    /// `message_type`, whose content has `digest`.
    ///
    /// Each part of the sender is framed by its length, so no two senders
    /// spell one key.
    ///
    /// # Errors
    ///
    /// Returns [`IdError`] when a part carries a control character or the
    /// message type is empty.
    pub fn new(
        message_type: &str,
        sender: MessageSender<'_>,
        control_id: &str,
        digest: &[u8],
    ) -> Result<Self, IdError> {
        let framed = |part: &str| format!("{}:{part}", part.len());
        let id = format!(
            "{}{}{}{control_id}",
            framed(sender.application),
            framed(sender.facility),
            framed(sender.device.unwrap_or_default())
        );
        Ok(Self {
            message_type: ExternalResourceId::new(message_type)?,
            id: ExternalResourceId::new(&id)?,
            digest: digest
                .iter()
                .flat_map(|byte| [byte >> 4, byte & 0x0f])
                .filter_map(|nibble| char::from_digit(u32::from(nibble), 16))
                .collect(),
            named_by: 0,
        })
    }

    /// Returns the key of what is left of the message, of which `position` is the first
    /// entry, so that the CDR takes it in a CONTRIBUTION beside the one it holds.
    #[must_use]
    pub fn of_the_rest(&self, position: usize) -> Self {
        Self {
            named_by: position,
            ..self.clone()
        }
    }

    /// Whether it names what is left of a message that was stored in part.
    #[must_use]
    pub const fn is_of_the_rest(&self) -> bool {
        self.named_by != 0
    }

    /// Returns the sender with its message control id.
    #[must_use]
    pub fn id(&self) -> &str {
        self.id.as_str()
    }

    /// Returns the digest of the content.
    #[must_use]
    pub fn digest(&self) -> &str {
        &self.digest
    }

    /// Returns the uid of the CONTRIBUTION the message, or what is left of it, is stored in,
    /// the same one each time it is sent.
    ///
    /// The CDR takes a uid once (ITS-REST 1.1.0, `contribution_create`: a `409`
    /// for one it holds), so a message whose answer was lost is found again and
    /// never stored twice.
    #[must_use]
    pub fn contribution(&self, store: &dyn Store) -> String {
        own_uid(
            store,
            CONTRIBUTION,
            &self.entry(self.named_by).storage_key(),
        )
    }

    /// Returns the source key of the entry at `position` of the Bundle the
    /// message stands for.
    ///
    /// One message can carry several resources, so the version slot holds
    /// the digest with the entry's position: a repeat meets the keys its
    /// first delivery recorded, and another message under the same number
    /// is another version of the same id. The type slot carries a colon no
    /// FHIR resource type has, so a message key never meets a resource key.
    #[must_use]
    pub fn entry(&self, position: usize) -> SourceVersion {
        SourceVersion::new(
            format!("{MESSAGE_TYPE_PREFIX}{}", self.message_type),
            self.id.clone(),
            Some(format!("{}:entry-{position}", self.digest)),
        )
    }
}

/// Returns the UUID `store` makes of `name` for `purpose`, the same one each
/// time.
pub(crate) fn own_uid(store: &dyn Store, purpose: &str, name: &str) -> String {
    let mut bytes = [0_u8; 16];
    for (byte, from) in bytes.iter_mut().zip(store.digest(purpose, name)) {
        *byte = from;
    }
    // NOTE: RFC 9562 §5.8: version 8 is for a value whose making is the implementation's own.
    uuid::Builder::from_custom_bytes(bytes)
        .into_uuid()
        .hyphenated()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::{MessageKey, MessageSender};

    const LAB: MessageSender<'_> = MessageSender {
        application: "LAB",
        facility: "NORTHLAB",
        device: None,
    };

    fn key(sender: MessageSender<'_>, digest: &[u8]) -> MessageKey {
        MessageKey::new("ORU^R01", sender, "MSG-0001", digest).expect("a legal key")
    }

    #[test]
    fn the_entries_of_one_message_have_keys_of_their_own() {
        let key = key(LAB, &[0x0a, 0xff]);
        assert_eq!(
            "message:ORU^R01\u{1f}3:LAB8:NORTHLAB0:MSG-0001\u{1f}0aff:entry-2",
            key.entry(2).storage_key()
        );
        assert_ne!(key.entry(2).once_key(), key.entry(3).once_key());
    }

    #[test]
    fn one_number_of_two_senders_or_two_devices_is_two_messages() {
        let device = |device| MessageSender {
            device: Some(device),
            ..LAB
        };
        let shifted = MessageSender {
            application: "LAB8:NORTHLAB",
            facility: "",
            device: None,
        };
        let resource = |sender| key(sender, &[1]).entry(0).resource_key();
        assert_ne!(resource(device("AF1")), resource(device("AF2")));
        assert_ne!(resource(LAB), resource(device("AF1")));
        assert_ne!(resource(LAB), resource(shifted));
    }

    #[test]
    fn other_content_under_one_number_is_another_version_of_one_id() {
        let (first, second) = (key(LAB, &[1]).entry(0), key(LAB, &[2]).entry(0));
        assert_eq!(first.resource_key(), second.resource_key());
        assert_ne!(first.storage_key(), second.storage_key());
    }

    #[test]
    fn a_part_with_a_control_character_is_refused() {
        assert!(MessageKey::new("ORU\u{1f}R01", LAB, "MSG-0001", &[1]).is_err());
        assert!(MessageKey::new("ORU^R01", LAB, "MSG\u{1f}1", &[1]).is_err());
    }
}
