// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Settling the shipped templates in the CDR over the published Definition
//! API (openEHR ITS-REST 1.1.0, `definition-codegen.openapi.yaml`).
//!
//! A template the CDR lacks is stored when the operator allows it; one it
//! holds is compared with the shipped one and never replaced. The text a former
//! release of the reference CDR shipped counts as the shipped one. Two templates
//! are the same when their Web Templates have the same tree, which is what a
//! mapping is compiled against and a composition is checked by, so a copy
//! that differs in its description alone is the same template. No
//! specification governs the comparison: our own design.

use std::sync::Arc;
use std::time::Duration;

use openehr_mapping_core::index::WebTemplateIndex;

use crate::cdr::CdrClient;
use crate::cdr::template::UploadOutcome;
use crate::config::Settings;
use crate::mappings::Error;
use crate::mappings::shipped::Library;
use crate::mappings::shipped::Template;
use crate::mappings::shipped::holds::Fault;
use crate::mappings::shipped::holds::Holds;

/// The texts former releases of the reference CDR shipped under the id of a
/// definition that has gained something since, as `sha256sum` lines of the text
/// and its file name: the CDR's own record, vendored with the definitions.
///
/// A definition is listed there only when the present text adds to the former one,
/// so a mapping over the present one reads every record under it. What it writes in
/// an added place, such a CDR refuses.
const FORMER: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/templates/ferroehr-patient/former.sha256"
));

/// How often a held template is looked for again.
const AGAIN: Duration = Duration::from_secs(15);

/// The templates the lanes need in the CDR, and how each one stands there.
#[derive(Debug)]
pub struct Keeper {
    /// The templates.
    library: Library,
    /// The CDR.
    client: CdrClient,
    /// Whether the server stores one the CDR lacks.
    store: bool,
    /// The templates the CDR does not serve as shipped.
    holds: Arc<Holds>,
}

impl Keeper {
    /// Returns a keeper of `library` in the CDR `client` reaches, which stores
    /// a template it lacks when `store` allows it.
    #[must_use]
    pub fn new(library: Library, client: CdrClient, store: bool) -> Self {
        Self {
            library,
            client,
            store,
            holds: Arc::default(),
        }
    }

    /// Returns the keeper of the sets `settings` names in `cdr`, or `None`
    /// when no set is named or no lane writes under their templates.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Shipped`] when a shipped template does not build.
    pub fn configured(settings: &Settings, cdr: Option<&CdrClient>) -> Result<Option<Self>, Error> {
        let (Some(client), Some(_), false) =
            (cdr, settings.facade.as_ref(), settings.shipped.is_empty())
        else {
            return Ok(None);
        };
        let library = crate::mappings::shipped::library(&settings.shipped)?;
        Ok(Some(Self::new(
            library,
            client.clone(),
            settings.store_templates,
        )))
    }

    /// Returns the templates.
    #[must_use]
    pub const fn library(&self) -> &Library {
        &self.library
    }

    /// Returns the templates the CDR does not serve as shipped.
    #[must_use]
    pub const fn holds(&self) -> &Arc<Holds> {
        &self.holds
    }

    /// Checks every template in the CDR, and holds each one it does not serve
    /// as shipped.
    ///
    /// # Errors
    ///
    /// Returns the [`Error`] of a CDR that reached no documented answer, which
    /// says nothing about its templates.
    pub async fn settle(&self) -> Result<(), Error> {
        for template in self.library.iter() {
            match self.settle_one(template).await {
                Ok(()) => {
                    if self.holds.release(template.id()) {
                        tracing::info!(
                            template = template.id(),
                            "the CDR serves the shipped template; the mappings that need it run"
                        );
                    }
                }
                Err(error) => {
                    let Some(fault) = Fault::of(&error) else {
                        return Err(error);
                    };
                    let detail = ferrohealth_server::run::chain(&error);
                    if self.holds.hold(template.id(), fault, detail.clone()) {
                        tracing::error!(
                            template = template.id(),
                            error = detail,
                            "the mappings that need this template wait for it; every other one runs"
                        );
                    }
                }
            }
        }
        Ok(())
    }

    /// Checks one template in the CDR, storing it when it is missing and the
    /// operator allows it.
    async fn settle_one(&self, template: &Template) -> Result<(), Error> {
        let held = match crate::mappings::template_index(&self.client, template.id()).await {
            // No party can stand under a definition the CDR lacks, so nothing waits for one
            // that only reads.
            Err(Error::TemplateNotHeld { .. }) if self.reads_alone(template.id()) => return Ok(()),
            Err(Error::TemplateNotHeld { .. }) if !self.store => {
                return Err(Error::TemplateMissing {
                    template: template.id().to_owned(),
                });
            }
            Err(Error::TemplateNotHeld { .. }) => {
                self.upload(template).await?;
                crate::mappings::template_index(&self.client, template.id()).await?
            }
            held => held?,
        };
        if same(&held, template.served()) || self.is_former(template.id()).await? {
            return Ok(());
        }
        Err(Error::TemplateDiffers {
            template: template.id().to_owned(),
        })
    }

    /// Whether the CDR stored under `id` the text a former release of it shipped
    /// ([`FORMER`]).
    async fn is_former(&self, id: &str) -> Result<bool, Error> {
        let former: Vec<&str> = FORMER
            .lines()
            .filter_map(|line| line.split_once("  "))
            .filter(|(_, file)| file.strip_suffix(".adls") == Some(id))
            .map(|(former, _)| former)
            .collect();
        if former.is_empty() {
            return Ok(false);
        }
        let fetched = |source| Error::TemplateFetch {
            template: id.to_owned(),
            source: Box::new(source),
        };
        let name = crate::cdr::ids::template_id(id).map_err(|source| Error::TemplateName {
            template: id.to_owned(),
            source: Box::new(source),
        })?;
        let text = self.client.template_text(&name).await.map_err(fetched)?;
        let digest = text.map(|text| crate::mappings::files::sha256(&text));
        Ok(digest.is_some_and(|digest| former.contains(&digest.as_str())))
    }

    /// Whether `id` is an earlier major version of a definition the library ships a
    /// later one of, which reads what stands under it and writes nothing.
    fn reads_alone(&self, id: &str) -> bool {
        self.library
            .iter()
            .any(|other| crate::cdr::versions::succeeds(other.id(), id))
    }

    /// Stores `template` in the CDR. A replica that stored it first is no
    /// refusal: the caller compares what the CDR holds.
    async fn upload(&self, template: &Template) -> Result<(), Error> {
        let outcome = self
            .client
            .upload_template(template.form())
            .await
            .map_err(|source| Error::TemplateStore {
                template: template.id().to_owned(),
                source: Box::new(source),
            })?;
        match outcome {
            UploadOutcome::Stored => {
                tracing::info!(
                    template = template.id(),
                    "stored a shipped template in the CDR"
                );
                Ok(())
            }
            UploadOutcome::AlreadyHeld => Ok(()),
            UploadOutcome::Refused(upstream) => Err(Error::TemplateNotStored {
                template: template.id().to_owned(),
                upstream: Box::new(upstream),
            }),
        }
    }

    /// Looks for the held templates again until `stop` reads `true`.
    #[must_use]
    pub fn spawn(
        self: Arc<Self>,
        stop: &tokio::sync::watch::Receiver<bool>,
    ) -> tokio::task::JoinHandle<()> {
        let mut stop = stop.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = stop.wait_for(|stopped| *stopped) => return,
                    () = tokio::time::sleep(AGAIN) => {}
                }
                if self.holds.all().is_empty() {
                    continue;
                }
                if let Err(error) = self.settle().await {
                    tracing::warn!(
                        error = ferrohealth_server::run::chain(&error),
                        "the held templates could not be looked for; they are again later"
                    );
                }
            }
        })
    }
}

/// Whether `held` and `shipped` have the same Web Template tree.
fn same(held: &WebTemplateIndex, shipped: &WebTemplateIndex) -> bool {
    let tree = |index: &WebTemplateIndex| serde_json::to_string(&index.web_template().tree);
    matches!((tree(held), tree(shipped)), (Ok(held), Ok(shipped)) if held == shipped)
}
