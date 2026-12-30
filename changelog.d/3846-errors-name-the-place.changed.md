- **An error names the place of a fault, and holds no value of a record.** A CDR call that does not complete is reported by its
  kind, a row that the OMOP database refuses by the SQLSTATE, the table and the constraint, and a composition that its template
  does not accept by the path and the kind of each finding.
  - **Set `log_error_verbosity = terse` on the PostgreSQL of your OMOP database** and reload it, so that its own log names a refused
    row in the same way. The compose files set it. It works for a log to `stderr` or `syslog`. A `csvlog` or `jsonlog` holds the
    values all the same: change `log_destination` there, or keep that log as patient data. The run report of an OMOP load names the
    code of a record it could not place: keep these reports as patient data too.
