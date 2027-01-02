// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The container harness behind the `FERROBRIDGE_E2E` gate.
//!
//! A container-backed test asks [`e2e_enabled`] first and returns without
//! touching Docker when the gate is unset, so the ordinary suite stays offline.
//! Every image is pinned by tag and digest in [`POSTGRES`], [`CDR`],
//! [`CDR_POSTGRES`], [`TERMINOLOGY`], [`FERROSMART`] and [`FERROPIX`], which `docs/VERSIONS.md` repeats and
//! `scripts/checks/versions.sh` compares.
//!
//! No specification governs the harness; it is FerroBRIDGE's own design.

use crate::facility_cdr::Placement;
use crate::tls::TlsMaterial;
use std::sync::atomic::AtomicU32;
use std::time::Duration;
use testcontainers::core::{AccessMode, Healthcheck, IntoContainerPort, Mount, WaitFor};
use testcontainers::runners::AsyncRunner;
use testcontainers::{ContainerAsync, ContainerRequest, GenericImage, ImageExt};

/// The environment variable that admits the container-backed tests.
pub const E2E_GATE: &str = "FERROBRIDGE_E2E";

/// The value of [`E2E_GATE`] that admits them.
pub const E2E_GATE_VALUE: &str = "1";

/// The PostgreSQL port inside a container.
pub(crate) const POSTGRES_PORT: u16 = 5432;

/// The HTTP port the reference CDR listens on inside its container.
pub(crate) const CDR_PORT: u16 = 8080;

/// The HTTP port the reference terminology server listens on inside its
/// container.
const TERMINOLOGY_PORT: u16 = 8080;

/// How long the terminology server may take to load its packages and listen;
/// HL7 Terminology alone holds thousands of code systems.
const TERMINOLOGY_STARTUP: Duration = Duration::from_secs(300);

/// The synthetic terminology fixtures, absolute at compile time, and where
/// they are mounted in the container, for [`terminology`].
pub const TERMINOLOGY_FIXTURES: [(&str, &str); 1] = [(
    concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/terminology"),
    "/data/codesystems",
)];

/// Where the terminology server's image carries what the HL7 v2 face
/// translates through.
///
/// These are HL7's version 2 tables, their maps to FHIR and the corrections of
/// both.
pub const CARRIED_V2: &str = "/usr/share/ferroterm/hl7v2";

/// The vendored packages a terminology server for the HL7 v2 face loads.
///
/// HL7 Terminology holds the v2 tables and the value sets the guide's table
/// maps name as their source, and the second is the v2-to-FHIR guide. Each is
/// a `package` directory with its `package.json`.
pub const V2_PACKAGES: [(&str, &str); 2] = [
    (
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../fhir-codegen/vendor/hl7.terminology/package"
        ),
        "/data/hl7.terminology",
    ),
    (
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../fhir-codegen/vendor/hl7.fhir.uv.v2mappings/package"
        ),
        "/data/hl7.fhir.uv.v2mappings",
    ),
];

/// The script that packs one of FerroBRIDGE's value packages into a FHIR
/// package.
const VALUES_PACKER: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../scripts/terminology/pack-values.sh"
);

/// Where the unpacked value package is mounted in the container.
const VALUES_MOUNT: &str = "/data/value-package";

/// The login role, its password and its database in the PostgreSQL container.
const POSTGRES_ROLE: &str = "ferrobridge";

/// The database the reference CDR image creates for its own role.
pub(crate) const CDR_DATABASE_ROLE: &str = "ferroehr";

/// Where the CA of the CDR database's certificate is copied in the CDR
/// container.
pub(crate) const CDR_DATABASE_CA: &str = "/etc/ferroehr/database-ca.pem";

/// How long the readiness poll of the CDR waits before it gives up.
const READINESS_BUDGET: Duration = Duration::from_secs(120);

/// How long the readiness poll sleeps between two probes.
const READINESS_INTERVAL: Duration = Duration::from_millis(100);

/// How long one readiness probe may take.
const READINESS_PROBE: Duration = Duration::from_secs(2);

/// How often a container's own health check runs, and its per-run budget.
const HEALTH_INTERVAL: Duration = Duration::from_secs(1);

/// How many consecutive health-check failures make a container unhealthy.
const HEALTH_RETRIES: u32 = 30;

/// How long a container counts as starting, and how often its health check
/// runs until it first passes.
///
/// A PostgreSQL serves within two or three seconds of its start, so a check
/// each [`HEALTH_INTERVAL`] would leave every case waiting for a server that is
/// ready. After its first pass a container is checked at that interval
/// (<https://docs.docker.com/reference/dockerfile/#healthcheck>).
const HEALTH_START: (Duration, Duration) = (Duration::from_secs(30), Duration::from_millis(100));

/// Distinguishes the networks of two harnesses in one process.
pub(crate) static NETWORK_SEQUENCE: AtomicU32 = AtomicU32::new(0);

/// Returns whether the container-backed tests may run.
///
/// They run when `FERROBRIDGE_E2E` is exactly `1`. A test that returns early
/// on a `false` here is reported by `cargo nextest` as passed rather than
/// skipped, which is the deliberate trade: the gate keeps the ordinary suite
/// offline, and the end-to-end lane of `.github/workflows/ci.yml` is the run
/// where these tests have to do their work.
#[must_use]
#[expect(
    clippy::disallowed_methods,
    reason = "a test-run switch is an environment variable of the test runner, which is no configuration"
)]
pub fn e2e_enabled() -> bool {
    std::env::var(E2E_GATE).is_ok_and(|value| value == E2E_GATE_VALUE)
}

/// One container image, pinned by tag and by digest.
///
/// The digest is what Docker resolves; the tag travels beside it so a reader
/// sees which release the digest is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinnedImage {
    /// The repository, registry included for anything but Docker Hub.
    pub repository: &'static str,
    /// The tag the digest was published under.
    pub tag: &'static str,
    /// The `sha256:` digest of the image index.
    pub digest: &'static str,
}

impl PinnedImage {
    /// Returns the reference Docker resolves this image by.
    ///
    /// # Examples
    ///
    /// ```
    /// let reference = ferrobridge_testkit::containers::POSTGRES.reference();
    /// assert!(reference.contains("@sha256:"));
    /// ```
    #[must_use]
    pub fn reference(&self) -> String {
        format!("{}:{}@{}", self.repository, self.tag, self.digest)
    }

    /// Returns the image with the digest in the tag position, which is how
    /// `testcontainers` spells a reference (`name:tag`).
    pub(crate) fn image(&self) -> GenericImage {
        GenericImage::new(
            self.repository.to_owned(),
            format!("{}@{}", self.tag, self.digest),
        )
    }
}

/// The PostgreSQL the CDM catalogue test applies the OHDSI DDL to.
pub const POSTGRES: PinnedImage = PinnedImage {
    repository: "postgres",
    tag: "19.0",
    digest: "sha256:bb6e70add742cd868fb62cb3b2f67d1dd2bdd2b65a521e778420748753687c60",
};

/// The AMQP 0.9.1 broker the events lane publishes to.
pub const RABBITMQ: PinnedImage = PinnedImage {
    repository: "rabbitmq",
    tag: "4.3.7",
    digest: "sha256:bd88985187aa73cd598fa0d8b31d49b2f814a6d9e58f6d5a89bae588669d946a",
};

/// The reference openEHR CDR, which speaks ITS-REST 1.1.0.
pub const CDR: PinnedImage = PinnedImage {
    repository: "ghcr.io/ferrohealth/ferroehr",
    tag: "sha-09c6f03",
    digest: "sha256:353866ba2880857419a98ba963dee84baea5ddf7d673a7ad13ab689f7d0e887f",
};

/// The readers the reference CDR serves its outbox feed to, each named by
/// the `reader` element of a `read_change_feed` grant [`cdr`] commits.
pub const CDR_READERS: [&str; 2] = ["ferrobridge-feed", "ferrobridge-events"];

/// The PostgreSQL the reference CDR image documents as its database.
///
/// The image carries the role, the database, the schemas and the extensions
/// the CDR's own migrations expect to find, so the CDR is started against it
/// rather than against a bare PostgreSQL.
pub const CDR_POSTGRES: PinnedImage = PinnedImage {
    repository: "ghcr.io/ferrohealth/ferroehr-postgres",
    tag: "6.0.0-rc23",
    digest: "sha256:bc8e15251d06c01a1c909a950b4987587f3d43d7a43872354c95f4406836b88a",
};

/// The `FerroHEALTH` SMART App Launch 2.x authorization server.
pub const FERROSMART: PinnedImage = PinnedImage {
    repository: "ghcr.io/ferrohealth/ferrosmart",
    tag: "0.28.2",
    digest: "sha256:83771595b251af96d4515bff323daa80244633dc22c02ae3a7b1e4a3a971eb59",
};

/// `FerroPIX`, the `FerroHEALTH` patient identity source: a `PIXm` Manager and
/// PMIR Patient Identity Registry.
pub const FERROPIX: PinnedImage = PinnedImage {
    repository: "ghcr.io/ferrohealth/ferropix",
    tag: "0.0.80",
    digest: "sha256:a3eb3bbd44b70f6ad59d1129d7b61c4f270dc71d649785865b482f465f710a13",
};

/// The reference FHIR terminology server.
///
/// It serves each FHIR release under its own path prefix (`/r4`, `/r4b`,
/// `/r5`, `/r6`), which is why [`Terminology::base_url`] takes the release.
pub const TERMINOLOGY: PinnedImage = PinnedImage {
    repository: "ghcr.io/ferrohealth/ferroterm",
    tag: "0.8.6",
    digest: "sha256:4bf813e57e35b3a5ccca2db2a1be1f8252e754750ec3528203b240b77d9aeed5",
};

/// A container could not be started, or did not become usable.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum HarnessError {
    /// Docker refused to start or to inspect a container.
    #[error("the {image} container could not be started")]
    Container {
        /// The image that was being started.
        image: &'static str,
        /// What Docker reported.
        #[source]
        source: testcontainers::TestcontainersError,
    },
    /// The readiness probe could not be sent.
    #[error("the readiness probe of {url} could not be sent")]
    Probe {
        /// The endpoint that was probed.
        url: String,
        /// What the HTTP stack reported.
        #[source]
        source: reqwest::Error,
    },
    /// The service did not answer its readiness probe inside the budget.
    #[error("{url} did not become ready within {}s", budget.as_secs())]
    NotReady {
        /// The endpoint that was probed.
        url: String,
        /// How long the probe waited.
        budget: Duration,
    },
    /// A started container did not serve; its log says why.
    #[error("the {image} container did not serve; its log:\n{log}")]
    Unserved {
        /// The image of the container.
        image: &'static str,
        /// Why it was found not serving.
        #[source]
        source: Box<HarnessError>,
        /// What the container wrote on stdout and stderr.
        log: String,
    },
    /// The TLS material of a database could not be generated.
    #[error("the TLS material of the {image} database could not be generated")]
    Tls {
        /// The image of the database.
        image: &'static str,
        /// Why.
        #[source]
        source: crate::tls::TlsError,
    },
    /// A step of packing the value package could not run.
    #[error("could not {step}")]
    Pack {
        /// The step.
        step: &'static str,
        /// What the system reported.
        #[source]
        source: std::io::Error,
    },
    /// A step of packing the value package failed.
    #[error("could not {step}: {status}: {stderr}")]
    PackRefused {
        /// The step.
        step: &'static str,
        /// How it exited.
        status: std::process::ExitStatus,
        /// What it printed on stderr.
        stderr: String,
    },
    /// The reference CDR refused a grant the harness commits.
    #[error("the reference CDR refused the grant of {what}: {stderr}")]
    GrantRefused {
        /// What the grant was for.
        what: String,
        /// What `ferroehr party-binding grant` printed on stderr.
        stderr: String,
    },
    /// The reference CDR did not serve a granted reader's outbox feed.
    #[error("the reference CDR answered {status} to the outbox feed {url}")]
    FeedRefused {
        /// The feed URL.
        url: String,
        /// The status it answered.
        status: reqwest::StatusCode,
    },
}

/// A started PostgreSQL, torn down when it is dropped.
#[derive(Debug)]
pub struct Postgres {
    /// The container, owned so that its lifetime is this value's.
    container: ContainerAsync<GenericImage>,
    /// The connection URL of the login role.
    url: String,
}

impl Postgres {
    /// Returns the connection URL of the login role.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Returns the container, for a caller that needs to inspect it.
    #[must_use]
    pub fn container(&self) -> &ContainerAsync<GenericImage> {
        &self.container
    }
}

/// A started reference CDR with its own PostgreSQL, torn down when it is
/// dropped.
///
/// The two containers are fields, so dropping this value stops both.
#[derive(Debug)]
pub struct Cdr {
    /// The server itself.
    pub(crate) server: ContainerAsync<GenericImage>,
    /// The database it was started against.
    pub(crate) database: ContainerAsync<GenericImage>,
    /// The openEHR REST API root, the path `/ehr` and `/query` live under.
    pub(crate) base_url: String,
    /// The root of the CDR's extensions, the outbox feed among them.
    pub(crate) extensions_url: String,
}

impl Cdr {
    /// Returns the openEHR REST API root of the started CDR.
    #[must_use]
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Returns the root of the started CDR's extensions, the path
    /// `/admin/outbox` lives under.
    #[must_use]
    pub fn extensions_url(&self) -> &str {
        &self.extensions_url
    }

    /// Returns the CDR container.
    #[must_use]
    pub fn container(&self) -> &ContainerAsync<GenericImage> {
        &self.server
    }

    /// Returns the database container the CDR was started against.
    #[must_use]
    pub fn database(&self) -> &ContainerAsync<GenericImage> {
        &self.database
    }
}

/// A started reference terminology server, torn down when it is dropped.
#[derive(Debug)]
pub struct Terminology {
    /// The server itself, owned so that its lifetime is this value's.
    container: ContainerAsync<GenericImage>,
    /// The origin the server is reachable at, with no path.
    origin: String,
    /// The scratch directory the value package was packed and unpacked in, held
    /// while the container mounts it.
    packed: Option<tempfile::TempDir>,
}

impl Terminology {
    /// Returns the FHIR service base URL of `release`.
    ///
    /// `release` is the path segment the server serves that FHIR release
    /// under, for example `r4` or `r4b`.
    #[must_use]
    pub fn base_url(&self, release: &str) -> String {
        format!("{}/{release}", self.origin)
    }

    /// Returns the origin the server is reachable at, with no path.
    #[must_use]
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// Returns the server container.
    #[must_use]
    pub fn container(&self) -> &ContainerAsync<GenericImage> {
        &self.container
    }
}

/// Starts the reference terminology server over one of FerroBRIDGE's value
/// packages beside other content.
///
/// The host directories `directories` are mounted, and `carried` names paths of
/// the server's own image.
///
/// The server reads the package in its packed form: the tarball
/// `scripts/terminology/pack-values.sh` writes, unpacked, as an operator loads
/// it. It is returned once its readiness endpoint answers.
///
/// # Errors
///
/// Returns [`HarnessError::Pack`] or [`HarnessError::PackRefused`] when the
/// value package cannot be packed or unpacked, and the errors of
/// [`terminology`].
pub async fn terminology_with_values(
    package: &str,
    directories: &[(&str, &str)],
    carried: &[&str],
) -> Result<Terminology, HarnessError> {
    let packed = tempfile::tempdir().map_err(|source| HarnessError::Pack {
        step: "make a scratch directory",
        source,
    })?;
    let tarball = run_pack_step(
        "pack the value package",
        tokio::process::Command::new("bash")
            .arg(VALUES_PACKER)
            .arg(package)
            .arg(packed.path().join("packed")),
    )
    .await?;
    let unpacked = packed.path().join("unpacked");
    tokio::fs::create_dir_all(&unpacked)
        .await
        .map_err(|source| HarnessError::Pack {
            step: "make the directory the tarball is unpacked into",
            source,
        })?;
    run_pack_step(
        "unpack the value package",
        tokio::process::Command::new("tar")
            .arg("-xzf")
            .arg(tarball.trim())
            .arg("-C")
            .arg(&unpacked),
    )
    .await?;
    let values = unpacked.join("package").display().to_string();
    let mut directories = directories.to_vec();
    directories.push((values.as_str(), VALUES_MOUNT));
    let mut server = terminology(&directories, carried).await?;
    server.packed = Some(packed);
    Ok(server)
}

/// Runs one step of packing the value package and returns what it printed.
async fn run_pack_step(
    step: &'static str,
    command: &mut tokio::process::Command,
) -> Result<String, HarnessError> {
    let output = command
        .output()
        .await
        .map_err(|source| HarnessError::Pack { step, source })?;
    if !output.status.success() {
        return Err(HarnessError::PackRefused {
            step,
            status: output.status,
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Starts the reference terminology server and waits for its readiness
/// endpoint.
///
/// It serves the host directories `directories`, each mounted read-only at its
/// container path, and the paths `carried` of its own image.
///
/// The image reads each directory `terminology.code_systems` names as FHIR
/// resources: [`TERMINOLOGY_FIXTURES`] serves the synthetic `CodeSystem`,
/// `ValueSet` and `ConceptMap` through the ordinary operations. The server
/// enforces no authentication of its own, so the returned base URL needs no
/// credentials.
///
/// # Errors
///
/// Returns [`HarnessError::Container`] when Docker refuses the container,
/// [`HarnessError::Probe`] when the readiness probe cannot be sent, and
/// [`HarnessError::NotReady`] when the server does not answer it in time.
pub async fn terminology(
    directories: &[(&str, &str)],
    carried: &[&str],
) -> Result<Terminology, HarnessError> {
    let container = terminology_request(directories, carried)
        .start()
        .await
        .map_err(|source| HarnessError::Container {
            image: TERMINOLOGY.repository,
            source,
        })?;
    let host = container
        .get_host()
        .await
        .map_err(|source| HarnessError::Container {
            image: TERMINOLOGY.repository,
            source,
        })?;
    let port = container
        .get_host_port_ipv4(TERMINOLOGY_PORT.tcp())
        .await
        .map_err(|source| HarnessError::Container {
            image: TERMINOLOGY.repository,
            source,
        })?;
    let origin = format!("http://{host}:{port}");
    await_readiness(&format!("{origin}/health")).await?;
    Ok(Terminology {
        container,
        origin,
        packed: None,
    })
}

/// Starts a PostgreSQL and returns it with the URL of its login role.
///
/// The role, its password and its database are all `ferrobridge`. The
/// server offers no TLS, so the URL says `sslmode=disable`, the mode the CDM
/// clients need named.
///
/// # Errors
///
/// Returns [`HarnessError::Container`] when Docker refuses the container or
/// the mapped port cannot be read.
pub async fn postgres() -> Result<Postgres, HarnessError> {
    let container = POSTGRES
        .image()
        .with_wait_for(WaitFor::healthcheck())
        .with_exposed_port(POSTGRES_PORT.tcp())
        .with_health_check(postgres_health_check(POSTGRES_ROLE, POSTGRES_ROLE))
        .with_env_var("POSTGRES_USER", POSTGRES_ROLE)
        .with_env_var("POSTGRES_PASSWORD", POSTGRES_ROLE)
        .with_env_var("POSTGRES_DB", POSTGRES_ROLE)
        .with_env_var(INITDB_ARGS.0, INITDB_ARGS.1)
        .with_cmd(std::iter::once("postgres").chain(NON_DURABLE))
        .start()
        .await
        .map_err(|source| HarnessError::Container {
            image: POSTGRES.repository,
            source,
        })?;
    let host = container
        .get_host()
        .await
        .map_err(|source| HarnessError::Container {
            image: POSTGRES.repository,
            source,
        })?;
    let port = container
        .get_host_port_ipv4(POSTGRES_PORT.tcp())
        .await
        .map_err(|source| HarnessError::Container {
            image: POSTGRES.repository,
            source,
        })?;
    let url = format!(
        "postgres://{POSTGRES_ROLE}:{POSTGRES_ROLE}@{host}:{port}/{POSTGRES_ROLE}?sslmode=disable"
    );
    Ok(Postgres { container, url })
}

/// The server settings every throwaway PostgreSQL of the harness starts with.
///
/// PostgreSQL 19 §14.5, "Non-Durable Settings"
/// (<https://www.postgresql.org/docs/19/non-durability.html>): "Turn off
/// fsync", "Turn off `synchronous_commit`" and "Turn off `full_page_writes`"
/// where a cluster "does not require such a guarantee". A test cluster lives
/// for one case and no case restarts or crashes it, and dozens of them
/// committing durably at once stall a shared runner for seconds.
pub(crate) const NON_DURABLE: [&str; 6] = [
    "-c",
    "fsync=off",
    "-c",
    "synchronous_commit=off",
    "-c",
    "full_page_writes=off",
];

/// The `initdb` arguments of a throwaway cluster, which the image's
/// entrypoint reads from `POSTGRES_INITDB_ARGS`.
///
/// `initdb --no-sync` returns without waiting for the files to reach disk,
/// which its documentation calls "useful for testing, but should not be used
/// when creating a production installation"
/// (<https://www.postgresql.org/docs/19/app-initdb.html>).
pub(crate) const INITDB_ARGS: (&str, &str) = ("POSTGRES_INITDB_ARGS", "--no-sync");

/// The shell line the TLS-only PostgreSQL starts with.
///
/// The server key must belong to the server's own user with mode `0600`
/// (<https://www.postgresql.org/docs/current/ssl-tcp.html>), which a file
/// copied into the container does not, so the line installs the copies
/// before it hands over to the image's entrypoint. The `pg_hba.conf` it
/// writes admits TCP connections over TLS only.
pub(crate) const TLS_ENTRYPOINT: &str = "set -e; \
    install -d -o postgres -g postgres -m 700 /run/ferrobridge-tls; \
    install -o postgres -g postgres -m 600 /tls/server.key /run/ferrobridge-tls/server.key; \
    install -o postgres -g postgres -m 644 /tls/server.crt /run/ferrobridge-tls/server.crt; \
    printf 'local all all trust\\nhostssl all all all scram-sha-256\\n' \
      > /run/ferrobridge-tls/pg_hba.conf; \
    chown postgres:postgres /run/ferrobridge-tls/pg_hba.conf; \
    exec docker-entrypoint.sh postgres -c ssl=on \
      -c ssl_cert_file=/run/ferrobridge-tls/server.crt \
      -c ssl_key_file=/run/ferrobridge-tls/server.key \
      -c hba_file=/run/ferrobridge-tls/pg_hba.conf \
      -c fsync=off -c synchronous_commit=off -c full_page_writes=off";

/// Starts a PostgreSQL that accepts TCP connections over TLS only, with the
/// server certificate of `material`, and returns it with the URL of its
/// login role.
///
/// The URL carries no `sslmode`; the caller appends the one under test.
///
/// # Errors
///
/// Returns [`HarnessError::Container`] when Docker refuses the container or
/// the mapped port cannot be read.
pub async fn postgres_tls(material: &TlsMaterial) -> Result<Postgres, HarnessError> {
    let container = POSTGRES
        .image()
        .with_entrypoint("/bin/sh")
        .with_wait_for(WaitFor::healthcheck())
        .with_exposed_port(POSTGRES_PORT.tcp())
        .with_health_check(postgres_health_check(POSTGRES_ROLE, POSTGRES_ROLE))
        .with_env_var("POSTGRES_USER", POSTGRES_ROLE)
        .with_env_var("POSTGRES_PASSWORD", POSTGRES_ROLE)
        .with_env_var("POSTGRES_DB", POSTGRES_ROLE)
        .with_copy_to("/tls/server.key", material.server_key().to_vec())
        .with_copy_to("/tls/server.crt", material.server_certificate().to_vec())
        .with_env_var(INITDB_ARGS.0, INITDB_ARGS.1)
        .with_cmd(["-c", TLS_ENTRYPOINT])
        .start()
        .await
        .map_err(|source| HarnessError::Container {
            image: POSTGRES.repository,
            source,
        })?;
    let port = container
        .get_host_port_ipv4(POSTGRES_PORT.tcp())
        .await
        .map_err(|source| HarnessError::Container {
            image: POSTGRES.repository,
            source,
        })?;
    // NOTE: no specification governs this: our own design. The certificate
    // names `localhost`, so the URL does too, whatever host Docker reports.
    let url =
        format!("postgres://{POSTGRES_ROLE}:{POSTGRES_ROLE}@localhost:{port}/{POSTGRES_ROLE}");
    Ok(Postgres { container, url })
}

/// Starts the reference CDR with its own PostgreSQL and waits for its
/// readiness endpoint.
///
/// Authentication is switched off (`FERROEHR__AUTH__ENABLED=false`), which the
/// image documents as its development posture, so the returned base URL needs
/// no credentials. The CDR reaches its database by container name on a network
/// this function creates.
///
/// # Errors
///
/// Returns [`HarnessError::Container`] when Docker refuses a container,
/// [`HarnessError::Probe`] when the readiness probe cannot be sent,
/// [`HarnessError::NotReady`] when the CDR does not answer it in time,
/// [`HarnessError::GrantRefused`] when it refuses a reader's grant, and
/// [`HarnessError::FeedRefused`] when it does not serve a reader's feed.
pub async fn cdr() -> Result<Cdr, HarnessError> {
    let (database, placement) = crate::facility_cdr::database(CDR_POSTGRES).await?;
    let request = cdr_request(placement);
    let cdr = crate::facility_cdr::serve(database, request).await?;
    crate::facility_cdr::grant_readers(&cdr).await?;
    crate::facility_cdr::open_feeds(&cdr).await?;
    Ok(cdr)
}

/// Returns the request that starts the reference terminology server.
///
/// It serves the host directories `directories`, each mounted read-only at its
/// container path, and the paths `carried` of its own image. Each is named in
/// `terminology.code_systems`.
///
/// The usage report is switched off for the reason [`cdr_request`] gives.
fn terminology_request(
    directories: &[(&str, &str)],
    carried: &[&str],
) -> ContainerRequest<GenericImage> {
    let listed: Vec<String> = directories
        .iter()
        .map(|(_, mounted)| mounted)
        .chain(carried)
        .map(|path| format!("\"{path}\""))
        .collect();
    let mut request = TERMINOLOGY
        .image()
        .with_wait_for(WaitFor::message_on_stdout("listening"))
        .with_exposed_port(TERMINOLOGY_PORT.tcp())
        .with_env_var(
            "FERROTERM__TERMINOLOGY__CODE_SYSTEMS",
            format!("[{}]", listed.join(",")),
        )
        .with_env_var("FERROTERM__USAGE_REPORT__ENABLED", "false")
        .with_startup_timeout(TERMINOLOGY_STARTUP);
    for (host, mounted) in directories {
        request = request
            .with_mount(Mount::bind_mount(*host, *mounted).with_access_mode(AccessMode::ReadOnly));
    }
    request
}

/// Returns the request that starts the released reference CDR against the
/// database of `placement`, with the party store admitted to grant the
/// [`CDR_READERS`] their outbox feed.
pub(crate) fn cdr_request(placement: Placement) -> ContainerRequest<GenericImage> {
    cdr_of(CDR, placement).with_env_var(
        "FERROEHR__AUTHZ__GRANTS__ALLOWED",
        "commit_composition,read_change_feed",
    )
}

/// Returns the request that starts the reference CDR of `image` against the
/// database of `placement`, with the CA that database's certificate chains to.
///
/// The usage report is switched off: a container does not inherit the CI
/// runner's environment, so the CDR's own CI detection cannot see that it runs
/// in a test, and every run would report itself as an installation. The EHR
/// index is the CDR's own, since the harness runs no patient identity source.
fn cdr_of(image: PinnedImage, placement: Placement) -> ContainerRequest<GenericImage> {
    image
        .image()
        .with_exposed_port(CDR_PORT.tcp())
        .with_network(placement.network)
        .with_copy_to(CDR_DATABASE_CA, placement.ca)
        .with_env_var("FERROEHR__DATABASE__URL", placement.dsn)
        .with_env_var("FERROEHR__AUTH__ENABLED", "false")
        .with_env_var("FERROEHR__RECORD__SUBJECT_INDEX", "local")
        .with_env_var("FERROEHR__USAGE_REPORT__ENABLED", "false")
}

/// Returns the health check that answers when PostgreSQL accepts TCP
/// connections.
///
/// `pg_isready` is PostgreSQL's own readiness utility
/// (<https://www.postgresql.org/docs/18/app-pg-isready.html>), and the host is
/// named explicitly because the entrypoint's initialisation server listens on
/// the Unix socket alone; a socket probe would report ready before the port
/// the harness hands out serves anything.
pub(crate) fn postgres_health_check(role: &str, database: &str) -> Healthcheck {
    Healthcheck::cmd(["pg_isready", "-h", "127.0.0.1", "-U", role, "-d", database])
        .with_interval(HEALTH_INTERVAL)
        .with_timeout(HEALTH_INTERVAL)
        .with_retries(HEALTH_RETRIES)
        .with_start_period(HEALTH_START.0)
        .with_start_interval(HEALTH_START.1)
}

/// Returns what `container` wrote on stdout and stderr, as far as Docker
/// still holds it.
pub(crate) async fn log_of(container: &ContainerAsync<GenericImage>) -> String {
    // NOTE: no specification governs this: a log that cannot be read leaves
    // the failure it explains reported without it.
    let stdout = container.stdout_to_vec().await.unwrap_or_default();
    let stderr = container.stderr_to_vec().await.unwrap_or_default();
    format!(
        "{}{}",
        String::from_utf8_lossy(&stdout),
        String::from_utf8_lossy(&stderr)
    )
}

/// Polls `url` until it answers `200`, or the budget runs out.
pub(crate) async fn await_readiness(url: &str) -> Result<(), HarnessError> {
    let client = reqwest::Client::builder()
        .timeout(READINESS_PROBE)
        .build()
        .map_err(|source| HarnessError::Probe {
            url: url.to_owned(),
            source,
        })?;
    let deadline = std::time::Instant::now().checked_add(READINESS_BUDGET);
    loop {
        if let Ok(response) = client.get(url).send().await
            && response.status() == reqwest::StatusCode::OK
        {
            return Ok(());
        }
        let expired = deadline.is_none_or(|deadline| std::time::Instant::now() >= deadline);
        if expired {
            return Err(HarnessError::NotReady {
                url: url.to_owned(),
                budget: READINESS_BUDGET,
            });
        }
        tokio::time::sleep(READINESS_INTERVAL).await;
    }
}

/// The AMQP port of the broker image.
const AMQP_PORT: u16 = 5672;

/// A started `RabbitMQ` broker, torn down when it is dropped.
#[derive(Debug)]
pub struct RabbitMq {
    /// The container, owned so that its lifetime is this value's.
    container: ContainerAsync<GenericImage>,
    /// The AMQP URL of the default user and virtual host.
    url: String,
}

impl RabbitMq {
    /// Returns the AMQP URL of the default user and virtual host.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Returns the container, for a caller that needs to inspect it.
    #[must_use]
    pub fn container(&self) -> &ContainerAsync<GenericImage> {
        &self.container
    }
}

/// Starts the pinned `RabbitMQ` and waits until it accepts AMQP connections.
///
/// The image's default user, `guest`, may connect from outside the container
/// only through the mapped port of a test broker.
///
/// # Errors
///
/// Returns [`HarnessError::Container`] when Docker refuses the container or
/// the mapped port cannot be read.
pub async fn rabbitmq() -> Result<RabbitMq, HarnessError> {
    let failed = |source| HarnessError::Container {
        image: RABBITMQ.repository,
        source,
    };
    let container = RABBITMQ
        .image()
        .with_wait_for(WaitFor::message_on_stdout("Server startup complete"))
        .with_exposed_port(AMQP_PORT.tcp())
        .start()
        .await
        .map_err(failed)?;
    let host = container.get_host().await.map_err(failed)?;
    let port = container
        .get_host_port_ipv4(AMQP_PORT.tcp())
        .await
        .map_err(failed)?;
    Ok(RabbitMq {
        url: format!("amqp://guest:guest@{host}:{port}/%2f"),
        container,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        CDR, CDR_POSTGRES, FERROPIX, FERROSMART, POSTGRES, PinnedImage, Placement, TERMINOLOGY,
        TERMINOLOGY_FIXTURES, cdr_request, terminology_request,
    };

    #[test]
    fn every_pin_names_a_tag_and_a_digest() {
        for image in [
            POSTGRES,
            CDR,
            CDR_POSTGRES,
            TERMINOLOGY,
            FERROSMART,
            FERROPIX,
        ] {
            assert!(!image.tag.is_empty(), "{} has no tag", image.repository);
            assert!(
                image.digest.starts_with("sha256:"),
                "{} is not pinned by a sha256 digest",
                image.repository
            );
        }
    }

    #[test]
    fn a_reference_is_the_repository_tag_and_digest() {
        let image = PinnedImage {
            repository: "postgres",
            tag: "16.15",
            digest: "sha256:0000",
        };
        assert_eq!("postgres:16.15@sha256:0000", image.reference());
    }

    #[test]
    fn the_cdr_starts_with_its_usage_report_off() {
        let request = cdr_request(Placement {
            network: "net".to_owned(),
            dsn: "postgres://cdr".to_owned(),
            ca: Vec::new(),
        });
        let usage_report = request
            .env_vars()
            .find(|(name, _)| name == "FERROEHR__USAGE_REPORT__ENABLED")
            .map(|(_, value)| value.into_owned());
        assert_eq!(
            Some("false".to_owned()),
            usage_report,
            "a test CDR must not send a usage report"
        );
    }

    #[test]
    fn the_terminology_server_starts_with_its_usage_report_off() {
        let request = terminology_request(&TERMINOLOGY_FIXTURES, &[]);
        let usage_report = request
            .env_vars()
            .find(|(name, _)| name == "FERROTERM__USAGE_REPORT__ENABLED")
            .map(|(_, value)| value.into_owned());
        assert_eq!(
            Some("false".to_owned()),
            usage_report,
            "a test terminology server must not send a usage report"
        );
    }
}
