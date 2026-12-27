- An entry of a `batch` Bundle is now processed as the same request on its own in every case. The deletion of a
  person, a professional or an organisation answered `405` in a batch, and its history `404`. SMART App State
  (`Basic`) and SMART launch requests (`Task`) were not found there at all. Each has the scope check, the refusals and
  the audit line of the single request: a person a health record is about is not deleted in a batch either (#3540).
