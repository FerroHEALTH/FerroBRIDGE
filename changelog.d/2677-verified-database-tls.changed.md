- `[cdm] url` and `[state] url` to a database host on the network must say
  `sslmode=verify-full`: `disable`, `require` and `verify-ca` are refused at
  start, naming the key and the mode, since only `verify-full` checks both the
  certificate chain and the host name (PostgreSQL 19 documentation, section
  32.19.1). A loopback host or a Unix socket keeps all four modes. The new
  `unverified_transport` key of each section accepts a weaker mode as an
  operator's escape hatch, and the server warns at every start while it is on.
- The compose quickstart's `cdm` database serves TLS 1.3 alone under a
  development CA the new one-shot `cdm-tls` service makes with no network, and
  its `pg_hba.conf` admits TCP over TLS only. `cdm-init`, `vocab-load` and the
  bridge connect with `sslmode=verify-full&sslrootcert=/etc/cdm-ca/ca.pem`,
  the URL the quickstart now writes into `secrets/cdm_url` in place of
  `sslmode=disable`. Each mounts a 1 MB `noexec,nosuid` tmpfs at `/tmp` for
  the socket of the TLS relay its connection pool goes through, so the root
  filesystem stays read-only.
- `[cdm] url` and `[state] url` take the CA file in `sslrootcert`, as libpq
  and the other family products do. `sslrootcert` named twice, naming a file
  that cannot be read, or naming `system` is refused at start.
