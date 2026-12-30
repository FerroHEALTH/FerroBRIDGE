// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! FHIR search over AQL projections declared beside the context mappings.
//!
//! FHIRconnect "does not focus specifically on AQL and `FHIRsearch`", so the
//! whole surface is FerroBRIDGE's own design.
//! A context answers search only when a [`declaration`] file names it; the
//! declaration is checked and every query it can build is parsed with
//! `openehr-query` when the server boots, so a declaration that does not
//! parse refuses the start. A request is read into [`criteria`], run as one
//! AQL query per declaration over `POST /query/aql` with the CDR's own paging,
//! and each row is mapped back through the context's compiled program.
//!
//! One resource type answers one parameter set: every declaration of a type
//! states the same parameters, and the `CapabilityStatement` names exactly
//! those. Two declarations of one type over one template are refused, so a
//! composition is never found twice and a searchset carries each entry of
//! the context's archetype in a matching composition once.

pub mod aql;
pub mod bundle;
pub mod criteria;
pub mod cursor;
pub mod declaration;
pub mod identifier;
pub mod names;
pub mod party;
pub mod plan;
pub mod template;
pub mod value;

use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;

use crate::facade::engine;
use crate::facade::programs::Programs;
use crate::facade::search::aql::Conditions;
use crate::facade::search::aql::OrderKey;
use crate::facade::search::declaration::DeclarationError;
use crate::facade::search::declaration::Include;
use crate::facade::search::declaration::Parameter;
use crate::facade::search::declaration::ParameterType;
use crate::facade::search::template::Placement;
use crate::mappings::tree::Tree;
use fhirconnect::resolve::versions::reads;
use openehr_query::ast::IdentifiedPath;
use openehr_query::lexer::CompOp;

/// The page sizes and the count budget a deployment configured.
///
/// "Servers SHALL NOT return more resources than requested … but may return
/// less than the client requested" (<https://hl7.org/fhir/R4/search.html>,
/// §3.1.1.5.3), so a `_count` above `max` is answered with `max` and the page
/// links name the size used. "The `Bundle.total` element is still optional,
/// and the servers can ignore the `_total` parameter" (§3.1.1.5.2), so a
/// count that would read more than `max_total_rows` rows leaves it out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The page size of a search that names no `_count`.
    pub default_count: u32,
    /// The largest page one search answers.
    pub max_count: u32,
    /// The most CDR rows one count reads before it leaves `Bundle.total`
    /// out.
    pub max_total_rows: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            default_count: 20,
            max_count: 100,
            max_total_rows: 1000,
        }
    }
}

/// The reference parameters that scope a search to the EHR of one subject.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatientScope {
    /// The parameter names, in declaration order.
    names: Vec<String>,
    /// Whether a search without one of them is refused.
    required: bool,
}

impl PatientScope {
    /// Returns the parameter names, in declaration order.
    #[must_use]
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// Whether a search without one of them is refused.
    #[must_use]
    pub const fn required(&self) -> bool {
        self.required
    }
}

/// One checked declaration, bound to the program it searches.
#[derive(Debug, Clone, PartialEq)]
pub struct Declared {
    /// The file it was read from.
    file: PathBuf,
    /// The `metadata.name` of the context it searches.
    context: String,
    /// The resource type that context maps.
    resource_type: String,
    /// The template that context maps.
    template_id: String,
    /// The subject parameters, when any.
    patient: Option<PatientScope>,
    /// The total order every page is read in, each path parsed at load.
    order: Vec<IdentifiedPath>,
    /// The declared parameters, by name.
    parameters: BTreeMap<String, Parameter>,
    /// Where the template places the context's entry, which an entry count
    /// reads.
    placement: Option<Placement>,
    /// The reference parameters `_include` may name, by code.
    includes: BTreeMap<String, Include>,
}

impl Declared {
    /// Returns the file it was read from.
    #[must_use]
    pub fn file(&self) -> &Path {
        &self.file
    }

    /// Returns the `metadata.name` of the context it searches.
    #[must_use]
    pub fn context(&self) -> &str {
        &self.context
    }

    /// Returns the resource type it answers.
    #[must_use]
    pub fn resource_type(&self) -> &str {
        &self.resource_type
    }

    /// Returns the template it reads.
    #[must_use]
    pub fn template_id(&self) -> &str {
        &self.template_id
    }

    /// Returns the subject parameters, when any.
    #[must_use]
    pub const fn patient(&self) -> Option<&PatientScope> {
        self.patient.as_ref()
    }

    /// Returns the total order, first key first.
    #[must_use]
    pub fn order(&self) -> &[IdentifiedPath] {
        &self.order
    }

    /// Returns the declared parameters, by name.
    #[must_use]
    pub const fn parameters(&self) -> &BTreeMap<String, Parameter> {
        &self.parameters
    }

    /// Returns where the template places the context's entry, when it places
    /// it with one RM class.
    #[must_use]
    pub const fn placement(&self) -> Option<&Placement> {
        self.placement.as_ref()
    }

    /// Returns the reference parameters `_include` may name, by code.
    #[must_use]
    pub const fn includes(&self) -> &BTreeMap<String, Include> {
        &self.includes
    }

    /// Returns the parameter names with their types, the patient section
    /// included, which the `CapabilityStatement` declares.
    #[must_use]
    pub fn surface(&self) -> BTreeMap<String, ParameterType> {
        let mut surface: BTreeMap<String, ParameterType> = self
            .parameters
            .iter()
            .map(|(name, parameter)| (name.clone(), parameter.kind()))
            .collect();
        for name in self.patient.iter().flat_map(|patient| patient.names.iter()) {
            surface.insert(name.clone(), ParameterType::Reference);
        }
        surface
    }
}

/// Every declaration this deployment loaded, by resource type.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Catalog {
    /// The declarations of each type, in context-name order.
    by_type: BTreeMap<String, Vec<Declared>>,
}

impl Catalog {
    /// Returns the declarations of `resource_type`, in context-name order.
    #[must_use]
    pub fn of_type(&self, resource_type: &str) -> &[Declared] {
        self.by_type.get(resource_type).map_or(&[], Vec::as_slice)
    }

    /// Whether no declaration was loaded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_type.is_empty()
    }

    /// Returns the parameter set `resource_type` answers, when it answers
    /// search.
    #[must_use]
    pub fn surface(&self, resource_type: &str) -> Option<BTreeMap<String, ParameterType>> {
        self.of_type(resource_type).first().map(Declared::surface)
    }
}

/// Reads the declarations of each of `shipped` and every one under
/// `directory`, and binds each to its program.
///
/// # Errors
///
/// Returns what [`load`] returns.
pub fn load_sets(
    shipped: &[crate::mappings::shipped::Shipped],
    directory: Option<&Path>,
    programs: &Programs,
) -> Result<Catalog, DeclarationError> {
    let mut tree = directory.map_or_else(|| Ok(Tree::default()), declarations)?;
    for set in shipped {
        tree.append(set.searches());
    }
    load_tree(&tree, programs)
}

/// Returns the search declarations under `directory`.
fn declarations(directory: &Path) -> Result<Tree, DeclarationError> {
    crate::walk::files(directory, crate::walk::is_declaration)
        .and_then(Tree::read)
        .map_err(
            |crate::walk::Error { path, source }| DeclarationError::Read { file: path, source },
        )
}

/// Reads every declaration under `directory` and binds each to its program.
///
/// # Errors
///
/// Returns the [`DeclarationError`] naming the first file refused: one that
/// does not read or parse, names an unknown context, declares a parameter or
/// a path the checks refuse, builds a query that does not parse, repeats a
/// type and template another declaration answers, or states another parameter
/// set than its type's first declaration.
pub fn load(directory: &Path, programs: &Programs) -> Result<Catalog, DeclarationError> {
    load_tree(&declarations(directory)?, programs)
}

/// Parses the declarations of `tree`, in path order, and binds each to its
/// program.
///
/// # Errors
///
/// Returns what [`load`] returns, a file that is not UTF-8 as
/// [`DeclarationError::Read`].
pub fn load_tree(tree: &Tree, programs: &Programs) -> Result<Catalog, DeclarationError> {
    let mut catalog = Catalog::default();
    for (file, bytes) in tree.iter() {
        let text = std::str::from_utf8(bytes).map_err(|error| DeclarationError::Read {
            file: file.to_path_buf(),
            source: std::io::Error::new(std::io::ErrorKind::InvalidData, error),
        })?;
        let written = declaration::file::parse(file, text)?;
        let declared = bind(file, written, programs)?;
        insert(&mut catalog, declared)?;
    }
    tracing::info!(
        lane = "facade",
        types = catalog
            .by_type
            .keys()
            .cloned()
            .collect::<Vec<String>>()
            .join(","),
        "the FHIR facade searches these resource types"
    );
    Ok(catalog)
}

/// Checks one parsed declaration and binds it to its program.
///
/// # Errors
///
/// Returns the [`DeclarationError`] naming the first fault.
pub fn bind(
    file: &Path,
    written: declaration::DeclarationFile,
    programs: &Programs,
) -> Result<Declared, DeclarationError> {
    let loaded =
        programs
            .by_context(&written.context)
            .ok_or_else(|| DeclarationError::UnknownContext {
                file: file.to_path_buf(),
                context: written.context.clone(),
            })?;
    let patient = match written.patient {
        Some(section) => Some(check_patient(file, section)?),
        None => None,
    };
    let patient_names = patient.as_ref().map_or_default(|scope| scope.names.clone());
    let parameters =
        declaration::check_parameters(file, &written.parameters, &patient_names, loaded.index())?;
    let resource_type = loaded.program().resource().as_str();
    for (name, parameter) in &parameters {
        declaration::check_standard(file, resource_type, name, parameter.kind())?;
    }
    for name in &patient_names {
        declaration::check_standard(file, resource_type, name, ParameterType::Reference)?;
    }
    let includes = declaration::check_includes(file, resource_type, &written.include)?;
    let written_order = written.order.unwrap_or_else(|| {
        aql::DEFAULT_ORDER
            .iter()
            .map(|path| (*path).to_owned())
            .collect()
    });
    if written_order.is_empty() {
        return Err(DeclarationError::Path {
            file: file.to_path_buf(),
            name: String::from("order"),
            path: String::new(),
            reason: String::from("a declared order names at least one path"),
        });
    }
    let order = written_order
        .iter()
        .map(|path| {
            aql::check_path(path).map_err(|reason| DeclarationError::Path {
                file: file.to_path_buf(),
                name: String::from("order"),
                path: path.clone(),
                reason,
            })
        })
        .collect::<Result<Vec<IdentifiedPath>, DeclarationError>>()?;
    let declared = Declared {
        file: file.to_path_buf(),
        context: written.context,
        resource_type: String::from(loaded.program().resource().as_str()),
        template_id: String::from(loaded.program().template().id().as_str()),
        patient,
        order,
        parameters,
        placement: engine::entry::archetype_of(loaded.program())
            .and_then(|archetype| template::placement(loaded.index(), &archetype)),
        includes,
    };
    check_paths(&declared)?;
    Ok(declared)
}

/// Checks the `patient` section.
fn check_patient(
    file: &Path,
    section: declaration::PatientFile,
) -> Result<PatientScope, DeclarationError> {
    if section.parameters.is_empty() {
        return Err(DeclarationError::Name {
            file: file.to_path_buf(),
            name: String::from("patient"),
            reason: "the patient section names at least one parameter",
        });
    }
    let mut seen: Vec<&String> = Vec::new();
    for name in &section.parameters {
        declaration::check_name(file, name)?;
        if seen.contains(&name) {
            return Err(DeclarationError::Name {
                file: file.to_path_buf(),
                name: name.clone(),
                reason: "the patient section names it twice",
            });
        }
        seen.push(name);
    }
    Ok(PatientScope {
        names: section.parameters,
        required: section.required,
    })
}

/// Checks every path one declaration names, alone and inside the widest
/// query it can build.
fn check_paths(declared: &Declared) -> Result<(), DeclarationError> {
    let mut conditions = Conditions::new(&declared.template_id);
    let mut order: Vec<OrderKey> = Vec::new();
    for parameter in declared.parameters.values() {
        let alias = conditions.alias(parameter.node());
        for path in parameter.paths(&alias) {
            let bound = conditions.bind("probe");
            conditions.push(aql::compare(path.clone(), CompOp::Eq, &bound));
            conditions.push(aql::not(aql::exists(path)));
        }
        let terminology = conditions.bind("probe");
        if let Some(path) = parameter.mapped_code(&alias, Some(&terminology)) {
            conditions.push(aql::compare(path, CompOp::Eq, &terminology));
        }
        if parameter.sortable()
            && let Some(path) = parameter.value_path("c")
        {
            order.push(OrderKey {
                path,
                descending: true,
            });
        }
    }
    order.extend(declared.order.iter().map(|path| OrderKey {
        path: path.clone(),
        descending: false,
    }));
    let refuse_query = |source| DeclarationError::Query {
        file: declared.file.clone(),
        source,
    };
    aql::parses(&aql::rows_text(&conditions, &order)).map_err(refuse_query)?;
    let entry = declared
        .placement
        .as_ref()
        .map(|placement| &placement.entry);
    aql::parses(&aql::count_text(&conditions, entry)).map_err(refuse_query)?;
    aql::parses(&aql::count_text(
        &Conditions::new(&declared.template_id),
        entry,
    ))
    .map_err(refuse_query)
}

/// Files `declared` under its type, refusing a second declaration over one
/// template that could answer the same entry and a parameter set that
/// differs from the type's first.
///
/// Two contexts of one type over one template answer disjoint entries only
/// when each places its entry at an archetype of its own, so any other pair
/// would answer one entry twice (no specification governs this: our own
/// design).
fn insert(catalog: &mut Catalog, declared: Declared) -> Result<(), DeclarationError> {
    let entries = catalog
        .by_type
        .entry(declared.resource_type.clone())
        .or_default();
    let disjoint = |entry: &Declared| match (&entry.placement, &declared.placement) {
        (Some(held), Some(placed)) => held.entry.archetype != placed.entry.archetype,
        _ => false,
    };
    if let Some(twin) = entries
        .iter()
        .find(|entry| reads(&entry.template_id, &declared.template_id) && !disjoint(entry))
    {
        return Err(DeclarationError::Duplicate {
            first: twin.file.clone(),
            second: declared.file,
            resource_type: declared.resource_type,
            template: declared.template_id,
        });
    }
    if let Some(first) = entries.first()
        && (first.surface() != declared.surface()
            || sortability(first) != sortability(&declared)
            || first.includes.keys().ne(declared.includes.keys())
            || first.patient.as_ref().map(PatientScope::required)
                != declared.patient.as_ref().map(PatientScope::required))
    {
        return Err(DeclarationError::Inconsistent {
            first: first.file.clone(),
            second: declared.file,
            resource_type: declared.resource_type,
        });
    }
    entries.push(declared);
    entries.sort_by(|left, right| left.context.cmp(&right.context));
    Ok(())
}

/// Returns which declared parameters `_sort` may order by, by name.
fn sortability(declared: &Declared) -> BTreeMap<&str, bool> {
    declared
        .parameters
        .iter()
        .map(|(name, parameter)| (name.as_str(), parameter.sortable()))
        .collect()
}
