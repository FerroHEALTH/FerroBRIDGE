// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The parts the template definitions are made of.

use indexmap::IndexMap;
use openehr_base::v1_3::base_types::identification::archetype_id::ArchetypeId;
use openehr_base::v1_3::base_types::identification::template_id::TemplateId;
use openehr_base::v1_3::base_types::identification::terminology_id::TerminologyId;
use openehr_base::v1_3::base_types::terminology::code_phrase::CodePhrase;
use openehr_its::opt14::types::{
    CAttribute, CComplexObject, CObject, CPrimitive, CPrimitiveObject, CSingleAttribute, CString,
    Intervalofinteger, ResourceDescription, ResourceDescriptionItem,
};
use openehr_its::opt14_writer::{ArchetypeUse, Narrowing, NodeClone, SlotFill, TemplateDefinition};

/// A media file: a document, an image or a text as it was sent.
pub(crate) const MEDIA_FILE: &str = "openEHR-EHR-CLUSTER.media_file.v1";

/// What a template says of itself.
pub(crate) struct About {
    /// The template's id, which every composition of it names.
    pub(crate) id: &'static str,
    /// What it is for.
    pub(crate) purpose: &'static str,
    /// The words it is found by.
    pub(crate) keywords: [&'static str; 2],
    /// When to use it.
    pub(crate) use_: &'static str,
    /// When not to.
    pub(crate) misuse: &'static str,
}

impl About {
    /// Returns the definition of the template this describes, rooted at `root`.
    pub(crate) fn definition(self, root: ArchetypeUse) -> TemplateDefinition {
        TemplateDefinition {
            template_id: TemplateId {
                value: self.id.to_owned(),
            },
            concept: self.id.to_owned(),
            language: english(),
            description: Some(self.description()),
            uid: None,
            root,
        }
    }

    /// Who wrote the template, what it is for and its licence.
    fn description(&self) -> ResourceDescription {
        ResourceDescription {
            original_author: IndexMap::from([(
                "organisation".to_owned(),
                "Cadasto B.V.".to_owned(),
            )]),
            other_contributors: Vec::new(),
            lifecycle_state: "unmanaged".to_owned(),
            resource_package_uri: None,
            other_details: Some(IndexMap::from([(
                "licence".to_owned(),
                "Creative Commons Attribution-ShareAlike 4.0 International, as the archetypes of \
                 the openEHR Foundation it is adapted from. \
                 https://creativecommons.org/licenses/by-sa/4.0/"
                    .to_owned(),
            )])),
            details: vec![ResourceDescriptionItem {
                language: english(),
                purpose: self.purpose.to_owned(),
                keywords: self.keywords.map(str::to_owned).to_vec(),
                use_: Some(self.use_.to_owned()),
                misuse: Some(self.misuse.to_owned()),
                copyright: Some(
                    "Cadasto B.V.; the archetypes are copyright of the openEHR Foundation."
                        .to_owned(),
                ),
                original_resource_uri: None,
                other_details: None,
            }],
            parent_resource: None,
        }
    }
}

/// English, the language of the templates.
fn english() -> CodePhrase {
    CodePhrase {
        terminology_id: TerminologyId {
            value: "ISO_639-1".to_owned(),
        },
        code_string: "en".to_owned(),
        preferred_term: None,
    }
}

/// The interval `lower..upper`.
pub(crate) fn between(lower: i32, upper: i32) -> Intervalofinteger {
    Intervalofinteger {
        lower_included: Some(true),
        upper_included: Some(true),
        lower_unbounded: false,
        upper_unbounded: false,
        lower: Some(lower),
        upper: Some(upper),
    }
}

/// `filler` placed at `path` as often as the slot admits.
pub(crate) fn placed(path: &str, filler: ArchetypeUse) -> SlotFill {
    SlotFill {
        path: path.to_owned(),
        occurrences: None,
        filler,
    }
}

/// A use of the archetype `id`.
pub(crate) fn using(id: &str) -> ArchetypeUse {
    ArchetypeUse::new(ArchetypeId {
        value: id.to_owned(),
    })
}

/// The classes of a text that may be coded.
pub(crate) const TEXTS: [&str; 2] = ["DV_CODED_TEXT", "DV_TEXT"];

/// One unconstrained object of each of `classes`.
fn objects(classes: &[&str]) -> Vec<CObject> {
    classes
        .iter()
        .map(|class| {
            CObject::CComplexObject(CComplexObject {
                rm_type_name: (*class).to_owned(),
                occurrences: between(1, 1),
                node_id: String::new(),
                attributes: Vec::new(),
            })
        })
        .collect()
}

/// The `value` of the element at `path` held to `classes`.
///
/// An `ELEMENT` with a null flavour has no value, so the value stays optional.
pub(crate) fn valued(path: &str, classes: &[&str]) -> Narrowing {
    Narrowing::Constrain {
        path: path.to_owned(),
        attribute: CAttribute::CSingleAttribute(CSingleAttribute {
            rm_attribute_name: "value".to_owned(),
            existence: between(0, 1),
            children: objects(classes),
        }),
    }
}

/// The `name` attribute fixed to `name`.
fn name_attribute(name: &str) -> CAttribute {
    let single = |attribute: &str, child: CObject| {
        CAttribute::CSingleAttribute(CSingleAttribute {
            rm_attribute_name: attribute.to_owned(),
            existence: between(1, 1),
            children: vec![child],
        })
    };
    let text = CObject::CPrimitiveObject(CPrimitiveObject {
        rm_type_name: "STRING".to_owned(),
        occurrences: between(1, 1),
        node_id: String::new(),
        item: Some(Box::new(CPrimitive::CString(CString {
            pattern: None,
            list: vec![name.to_owned()],
            list_open: None,
            assumed_value: None,
        }))),
    });
    single(
        "name",
        CObject::CComplexObject(CComplexObject {
            rm_type_name: "DV_TEXT".to_owned(),
            occurrences: between(1, 1),
            node_id: String::new(),
            attributes: vec![single("value", text)],
        }),
    )
}

/// The node at `path` held to the name `name`, which tells it apart from its
/// [`copied`] siblings.
pub(crate) fn named(path: &str, name: &str) -> Narrowing {
    Narrowing::Constrain {
        path: path.to_owned(),
        attribute: name_attribute(name),
    }
}

/// A copy of the node at `path` under the name `name`, as often as
/// `occurrences` says or the node itself where it says nothing, with
/// `narrowings` relative to the copy.
pub(crate) fn copied(
    path: &str,
    name: &str,
    occurrences: Option<Intervalofinteger>,
    narrowings: Vec<Narrowing>,
) -> Narrowing {
    let mut copy = NodeClone::new(path, name_attribute(name));
    copy.occurrences = occurrences;
    copy.narrowings = narrowings;
    Narrowing::Clone(copy)
}

/// The `value` of the element at `path`, a text in the archetype, coded or not.
///
/// A sender may name a code, which an application then finds as the `defining_code`
/// of a `DV_CODED_TEXT`, a subtype of the archetype's `DV_TEXT`.
pub(crate) fn coded_or_text(path: &str) -> Narrowing {
    Narrowing::Redefine {
        path: format!("{path}/value"),
        objects: objects(&TEXTS),
    }
}
