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
  bridge connect with `sslmode=verify-full` and the CA at
  `/etc/cdm-ca/ca.pem` (`FERROBRIDGE__CDM__TLS_CA_FILE`); the URL the
  quickstart writes into `secrets/cdm_url` changes from `sslmode=disable` to
  `sslmode=verify-full`.
