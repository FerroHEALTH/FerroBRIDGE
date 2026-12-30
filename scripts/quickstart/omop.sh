#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
#
# omop.sh: a first OMOP load from your CDR, with the compose file of a release
# and nothing else (no specification governs this: our own design).
#
#   scripts/quickstart/omop.sh   run every step in the current directory
#
# The book's page about the OMOP load includes the lines between each `ANCHOR:`
# and `ANCHOR_END:`, and the family demo runs this script as its lane `omop`,
# so a step the page shows is a step CI ran.
#
# Run it in a directory that holds compose.yaml, with these in the environment:
#   FERROBRIDGE__CDR__ENDPOINT__URL and its credentials, as the page says
#   CDR_PASSWORD            the CDR's password, empty when it takes a token
#   FERROBRIDGE_VOCAB_DIR   the unpacked Athena download

set -euo pipefail

[[ -f compose.yaml ]] || { echo "omop: no compose.yaml in $PWD" >&2; exit 2; }

# ANCHOR: secrets
mkdir -p secrets config && chmod 700 secrets
PASSWORD="$(openssl rand -hex 24)"
printf '%s' "$PASSWORD" > secrets/cdm_password
printf 'postgresql://ferrobridge:%s@cdm:5432/omop?sslmode=verify-full&sslrootcert=/etc/cdm-ca/ca.pem' \
  "$PASSWORD" > secrets/cdm_url
printf '%s' "$CDR_PASSWORD" > secrets/cdr_password
chmod 644 secrets/*
# ANCHOR_END: secrets

# ANCHOR: settings
cat > config/etl.toml <<'TOML'
[etl]
# The zone every date and time in the database is written in.
time_zone = "Europe/Amsterdam"
# How the CDM records where a row comes from: 32817 is "EHR".
type_concept_id = 32817
observation_period_type_concept_id = 32817
# Every composition of the CDR at its latest version.
aql = """
SELECT e/ehr_id/value AS ehr_id, v/uid/value AS version_uid,
       c AS composition, v/commit_audit/time_committed/value AS committed
FROM EHR e CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c
ORDER BY v/commit_audit/time_committed/value, v/uid/value
"""
TOML
# ANCHOR_END: settings

# ANCHOR: database
docker compose --profile etl run --rm cdm-init
docker compose --profile etl run --rm vocab-load
# ANCHOR_END: database

# ANCHOR: load
docker compose --profile etl run --rm etl-run
# ANCHOR_END: load

# ANCHOR: placeholders
cat >> config/etl.toml <<'TOML'

[cdm]
person_policy = "create_on_first_sight"
TOML
docker compose --profile etl run --rm etl-run
# ANCHOR_END: placeholders

# ANCHOR: look
docker compose --profile etl exec -T cdm psql -U ferrobridge -d omop -c "
  SELECT person_id, measurement_date, measurement_source_value,
         value_as_number, unit_source_value, range_low, range_high
  FROM cdm.measurement"
# ANCHOR_END: look
