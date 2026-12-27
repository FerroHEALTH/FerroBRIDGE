- A note in which FerroBRIDGE quotes the record, such as "verificationStatus in the record: Refuted", is no longer
  stored as a comment when an application reads a resource, changes something and sends it back. What the note quotes
  stays in the record: a refuted allergy whose status is in words stays refuted, unless the update states another status.
  For a diagnosis, another `verificationStatus` replaces both the certainty and the status the record holds.
  Another `clinicalStatus` replaces in the same way what the record says of how the illness stands.
  Until now the update took the status out and left only the comment. A line that does not quote the version the
  update changes stays a comment, and a new resource keeps every line.
