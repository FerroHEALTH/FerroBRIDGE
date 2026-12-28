// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The command line: one binary, one subcommand per job.
//!
//! `serve`, `config check` and `healthcheck` are the family's, from
//! `ferrohealth-server`; the batch jobs share the same configuration and the
//! same run path. No specification governs the command line: our own design.

use clap::{Args, Parser, Subcommand};
use ferrohealth_server::cli::{Common, ConfigArgs};
use std::path::PathBuf;

/// The `ferrobridge` command line.
#[derive(Debug, Parser, PartialEq, Eq)]
#[command(
    name = "ferrobridge",
    version,
    about = "The FerroBRIDGE bridge between openEHR, HL7 FHIR and the OMOP CDM"
)]
pub struct Cli {
    /// The configuration file to read, overriding `FERROBRIDGE_CONFIG`, and
    /// the `--set key=value` pairs applied over it and the environment.
    #[command(flatten)]
    pub config: ConfigArgs,
    /// The job to run.
    #[command(subcommand)]
    pub command: Command,
}

/// What the binary does.
#[derive(Debug, Subcommand, PartialEq, Eq)]
pub enum Command {
    /// `serve`, `config check` and `healthcheck`.
    #[command(flatten)]
    Common(Common),
    /// Asks every server the configuration names whether it has what the bridge
    /// needs, changes nothing, and says what to do for each thing that is missing.
    Check {
        /// How the report is written to stdout.
        #[arg(long, value_enum, default_value_t = ReportFormat::Text)]
        format: ReportFormat,
    },
    /// Runs an OMOP extract, transform and load job.
    Etl {
        /// The job to run.
        #[command(subcommand)]
        command: Etl,
    },
    /// Works on the OMOP CDM database.
    Cdm {
        /// The job to run.
        #[command(subcommand)]
        command: Cdm,
    },
    /// Works on the OHDSI vocabulary.
    Vocab {
        /// The job to run.
        #[command(subcommand)]
        command: Vocab,
    },
    /// Checks the quality of the CDM database.
    Dq {
        /// The job to run.
        #[command(subcommand)]
        command: Dq,
    },
    /// Works on the mapping files.
    Mapping {
        /// The job to run.
        #[command(subcommand)]
        command: Mapping,
    },
    /// Forgets what the bridge keeps of one EHR, composition or patient that was erased,
    /// once the CDR or the patient index says that it is gone.
    Forget {
        /// What was erased.
        #[command(subcommand)]
        command: Forget,
    },
}

/// What the bridge is to forget.
#[derive(Debug, Clone, Subcommand, PartialEq, Eq)]
pub enum Forget {
    /// Forgets an EHR the CDR erased, with every composition in it.
    Ehr {
        /// The `ehr_id` of the EHR.
        #[arg(value_name = "EHR_ID")]
        ehr_id: String,
        /// Who asks for it and why.
        #[command(flatten)]
        order: Order,
        /// An EHR the CDR does hold, which shows that this is the right CDR. Needed when
        /// the bridge keeps no other EHR that the CDR still holds.
        #[arg(long, value_name = "EHR_ID")]
        control_ehr: Option<String>,
    },
    /// Forgets a composition the CDR erased, with every version of it.
    Composition {
        /// The uid of its versioned object, without `::` and what follows.
        #[arg(value_name = "UID")]
        uid: String,
        /// Who asks for it and why.
        #[command(flatten)]
        order: Order,
        /// An EHR the CDR does hold, which shows that this is the right CDR. Needed when
        /// the bridge keeps no EHR that the CDR still holds.
        #[arg(long, value_name = "EHR_ID")]
        control_ehr: Option<String>,
    },
    /// Forgets the number, the death and the patient events of a patient the patient
    /// index deleted.
    Patient {
        /// The identifier system of the number.
        #[arg(long, value_name = "URI")]
        system: String,
        /// The file that holds the number and nothing else, `-` for standard input: a
        /// number on the command line is seen by every user of the machine.
        #[arg(long, value_name = "FILE")]
        number_file: PathBuf,
        /// Who asks for it and why.
        #[command(flatten)]
        order: Order,
    },
}

/// Who asks the bridge to forget something, and why.
#[derive(Debug, Clone, Args, PartialEq, Eq)]
pub struct Order {
    /// Who asks for it, as the record of the operators' steps names them.
    #[arg(long, value_name = "NAME")]
    pub operator: String,
    /// Why, for the same record. Name no patient in it.
    #[arg(long, value_name = "TEXT")]
    pub reason: String,
    /// Removes it. Without this the command says what it would remove, and changes
    /// nothing.
    #[arg(long)]
    pub confirm: bool,
}

/// The `etl` jobs.
#[derive(Debug, Subcommand, PartialEq, Eq)]
pub enum Etl {
    /// Loads compositions from the CDR into the CDM database.
    Run {
        /// Skips every composition whose watermark names the version the
        /// query answers.
        #[arg(long)]
        resume: bool,
        /// Binds the value to the composition query's `$since` parameter.
        #[arg(long, value_name = "TIME")]
        since: Option<String>,
    },
    /// Loads FHIR R4 resources, Bundles or NDJSON files, into the CDM
    /// database through the HL7 FHIR to OMOP guide's R4 maps, with no CDR.
    Fhir {
        /// The Bundles, resources or NDJSON files to load, read as one input.
        #[arg(value_name = "PATH", required = true)]
        input: Vec<PathBuf>,
        /// The day the resources left their source. A patient still admitted
        /// and a medication still taken are written up to it. Today when it is
        /// not given.
        #[arg(long, value_name = "YYYY-MM-DD")]
        extracted: Option<jiff::civil::Date>,
    },
}

/// The `cdm` jobs.
#[derive(Debug, Subcommand, PartialEq, Eq)]
pub enum Cdm {
    /// Applies the OMOP CDM v5.4 DDL and the bridge schema to the configured
    /// database, and reports a schema that already holds them.
    Init {
        /// Applies OHDSI's foreign keys after the tables, primary keys and
        /// indices.
        #[arg(long)]
        with_constraints: bool,
    },
}

/// The `vocab` jobs.
#[derive(Debug, Subcommand, PartialEq, Eq)]
pub enum Vocab {
    /// Loads an OHDSI vocabulary export into the configured database.
    Load {
        /// The directory holding the export.
        #[arg(value_name = "DIR")]
        directory: PathBuf,
        /// The schema the vocabulary tables live in.
        #[arg(long, value_name = "NAME")]
        schema: String,
    },
}

/// The `dq` jobs.
#[derive(Debug, Subcommand, PartialEq, Eq)]
pub enum Dq {
    /// Runs the ported Data Quality Dashboard checks against the configured
    /// database and exits non-zero when a check fails or cannot be evaluated.
    Check {
        /// How the result is written to stdout.
        #[arg(long, value_enum, default_value_t = ReportFormat::Text)]
        format: ReportFormat,
    },
}

/// The `mapping` jobs.
#[derive(Debug, Subcommand, PartialEq, Eq)]
pub enum Mapping {
    /// Validates the configured mapping files and reports every diagnostic.
    Check {
        /// How the report is written to stdout.
        #[arg(long, value_enum, default_value_t = ReportFormat::Text)]
        format: ReportFormat,
        /// Also checks every literal concept id of the OMOCL files against the
        /// vocabulary loaded in the `[cdm]` database.
        #[arg(long)]
        vocabulary: bool,
    },
    /// Writes the templates of the mapping sets the server ships to files, for
    /// the administrator of the CDR to load.
    Templates {
        /// The directory to write them into, made when it is missing.
        #[arg(long, value_name = "DIR")]
        directory: PathBuf,
        /// The sets, by the names `[mappings] shipped` takes.
        #[arg(value_name = "SET", required = true)]
        names: Vec<String>,
    },
    /// Writes the logical model of one schema of an `OpenAPI` document, a
    /// `StructureDefinition` of `kind = logical`, to stdout.
    LogicalModel {
        /// The `OpenAPI` document, JSON.
        #[arg(long, value_name = "FILE")]
        openapi: PathBuf,
        /// The schema under `components/schemas`.
        #[arg(long, value_name = "NAME")]
        schema: String,
        /// The canonical URL of the model.
        #[arg(long, value_name = "URL")]
        url: String,
    },
}

/// How a job writes its report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum ReportFormat {
    /// One line per diagnostic and a summary line.
    Text,
    /// One JSON document.
    Json,
}

#[cfg(test)]
mod tests {
    use super::{Cdm, Cli, Command, Etl, Forget, Mapping, Order, ReportFormat, Vocab};
    use clap::Parser;
    use ferrohealth_server::cli::{Common, ConfigCommand};
    use std::path::PathBuf;

    #[test]
    fn the_logical_model_job_names_its_document_schema_and_url() {
        let cli = Cli::try_parse_from([
            "ferrobridge",
            "mapping",
            "logical-model",
            "--openapi",
            "ons.json",
            "--schema",
            "Client",
            "--url",
            "urn:m",
        ])
        .expect("the subcommand parses");
        assert_eq!(
            Command::Mapping {
                command: Mapping::LogicalModel {
                    openapi: PathBuf::from("ons.json"),
                    schema: String::from("Client"),
                    url: String::from("urn:m"),
                },
            },
            cli.command
        );
    }

    #[test]
    fn a_patient_is_forgotten_by_a_file_and_never_by_a_number() {
        let argv = [
            "ferrobridge",
            "forget",
            "patient",
            "--system",
            "urn:oid:2.999.1",
            "--operator",
            "operator-1",
            "--reason",
            "request 12",
        ];
        assert!(Cli::try_parse_from(argv).is_err(), "no number is named");
        let named = argv.into_iter().chain(["--number-file", "-", "--confirm"]);
        let cli = Cli::try_parse_from(named).expect("the subcommand parses");
        assert_eq!(
            Command::Forget {
                command: Forget::Patient {
                    system: String::from("urn:oid:2.999.1"),
                    number_file: PathBuf::from("-"),
                    order: Order {
                        operator: String::from("operator-1"),
                        reason: String::from("request 12"),
                        confirm: true,
                    },
                },
            },
            cli.command
        );
    }

    #[test]
    fn a_step_that_forgets_names_who_and_why() {
        for left_out in ["--operator", "--reason"] {
            let argv = ["--operator", "--reason"]
                .into_iter()
                .filter(|name| *name != left_out)
                .flat_map(|name| [name, "said"]);
            let argv = ["ferrobridge", "forget", "ehr", "e-1"]
                .into_iter()
                .chain(argv);
            assert!(Cli::try_parse_from(argv).is_err(), "{left_out}");
        }
    }

    #[test]
    fn every_documented_subcommand_parses() {
        let cases: [(&[&str], Command); 10] = [
            (&["ferrobridge", "serve"], Command::Common(Common::Serve)),
            (
                &["ferrobridge", "etl", "run"],
                Command::Etl {
                    command: Etl::Run {
                        resume: false,
                        since: None,
                    },
                },
            ),
            (
                &["ferrobridge", "etl", "run", "--resume"],
                Command::Etl {
                    command: Etl::Run {
                        resume: true,
                        since: None,
                    },
                },
            ),
            (
                &[
                    "ferrobridge",
                    "etl",
                    "run",
                    "--since",
                    "2026-09-01T00:00:00Z",
                ],
                Command::Etl {
                    command: Etl::Run {
                        resume: false,
                        since: Some(String::from("2026-09-01T00:00:00Z")),
                    },
                },
            ),
            (
                &["ferrobridge", "cdm", "init"],
                Command::Cdm {
                    command: Cdm::Init {
                        with_constraints: false,
                    },
                },
            ),
            (
                &["ferrobridge", "cdm", "init", "--with-constraints"],
                Command::Cdm {
                    command: Cdm::Init {
                        with_constraints: true,
                    },
                },
            ),
            (
                &[
                    "ferrobridge",
                    "vocab",
                    "load",
                    "/srv/athena",
                    "--schema",
                    "cdm",
                ],
                Command::Vocab {
                    command: Vocab::Load {
                        directory: PathBuf::from("/srv/athena"),
                        schema: String::from("cdm"),
                    },
                },
            ),
            (
                &["ferrobridge", "mapping", "check"],
                Command::Mapping {
                    command: Mapping::Check {
                        format: ReportFormat::Text,
                        vocabulary: false,
                    },
                },
            ),
            (
                &["ferrobridge", "mapping", "check", "--vocabulary"],
                Command::Mapping {
                    command: Mapping::Check {
                        format: ReportFormat::Text,
                        vocabulary: true,
                    },
                },
            ),
            (
                &["ferrobridge", "mapping", "check", "--format", "json"],
                Command::Mapping {
                    command: Mapping::Check {
                        format: ReportFormat::Json,
                        vocabulary: false,
                    },
                },
            ),
        ];
        for (argv, expected) in cases {
            let cli = Cli::try_parse_from(argv).expect("the subcommand parses");
            assert_eq!(expected, cli.command, "{argv:?}");
            assert_eq!(None, cli.config.config, "no --config was given");
        }
    }

    #[test]
    fn the_check_of_the_set_up_writes_text_unless_told_otherwise() {
        for (argv, format) in [
            (["ferrobridge", "check"].as_slice(), ReportFormat::Text),
            (
                ["ferrobridge", "check", "--format", "json"].as_slice(),
                ReportFormat::Json,
            ),
        ] {
            let cli = Cli::try_parse_from(argv).expect("the subcommand parses");
            assert_eq!(Command::Check { format }, cli.command);
        }
    }

    #[test]
    fn the_family_subcommands_parse_beside_the_jobs() {
        for (argv, expected) in [
            (
                ["ferrobridge", "config", "check"].as_slice(),
                Command::Common(Common::Config {
                    command: ConfigCommand::Check,
                }),
            ),
            (
                ["ferrobridge", "healthcheck"].as_slice(),
                Command::Common(Common::Healthcheck),
            ),
        ] {
            let cli = Cli::try_parse_from(argv).expect("the subcommand parses");
            assert_eq!(expected, cli.command, "{argv:?}");
        }
    }

    #[test]
    fn the_templates_job_takes_its_sets_beside_the_global_set_option() {
        let cli = Cli::try_parse_from([
            "ferrobridge",
            "mapping",
            "templates",
            "--directory",
            "out",
            "--set",
            "telemetry.format=json",
            "annex-x",
            "mpd",
        ])
        .expect("the subcommand parses");
        assert_eq!(1, cli.config.sets.len());
        assert_eq!(
            Command::Mapping {
                command: Mapping::Templates {
                    directory: PathBuf::from("out"),
                    names: vec![String::from("annex-x"), String::from("mpd")],
                },
            },
            cli.command
        );
    }

    #[test]
    fn the_config_flag_is_global_and_reads_a_path() {
        let cli = Cli::try_parse_from(["ferrobridge", "serve", "--config", "/etc/fb.toml"])
            .expect("--config parses after the subcommand");
        assert_eq!(Some(PathBuf::from("/etc/fb.toml")), cli.config.config);
    }

    #[test]
    fn a_set_pair_is_global_and_repeats() {
        let cli = Cli::try_parse_from([
            "ferrobridge",
            "config",
            "check",
            "--set",
            "server.listen=0.0.0.0:8080",
            "--set",
            "telemetry.format=json",
        ])
        .expect("--set parses after the subcommand");
        assert_eq!(2, cli.config.sets.len());
        assert_eq!(
            Command::Common(Common::Config {
                command: ConfigCommand::Check,
            }),
            cli.command
        );
    }

    #[test]
    fn a_subcommand_is_required_and_an_unknown_one_is_refused() {
        assert!(
            Cli::try_parse_from(["ferrobridge"]).is_err(),
            "the binary does nothing without a job"
        );
        assert!(
            Cli::try_parse_from(["ferrobridge", "run"]).is_err(),
            "an unknown word must not fall through to serving"
        );
        assert!(
            Cli::try_parse_from(["ferrobridge", "etl"]).is_err(),
            "a job group needs its job"
        );
        assert!(
            Cli::try_parse_from(["ferrobridge", "vocab", "load"]).is_err(),
            "the loader needs a directory and a schema"
        );
    }
}
