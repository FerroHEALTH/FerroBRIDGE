#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Logs the runner's memory, swap and free disk once a minute until killed, so
# a runner that shuts down mid-build leaves its last reading in the job log.
# No specification governs this: our own design.
set -euo pipefail
while true; do
  free -m | awk 'NR == 2 { printf "perf-gate: memory used %s of %s MB, ", $3, $2 }
    NR == 3 { printf "swap used %s of %s MB, ", $3, $2 }'
  df -m . | awk 'NR == 2 { printf "disk free %s MB\n", $4 }'
  sleep 60
done
