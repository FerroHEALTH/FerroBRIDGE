- **Two messages about one patient at two instances of FerroBRIDGE at one moment no longer leave
  a wrong death in the patient index.** An A08 without PID-30 beside an A03 that states the death
  could both be read before either was written, and the index lost the death. The second message now
  waits for the first, whichever instance takes it. One that waited longer than ten seconds is
  answered `AR`, with an `ERR` that says so, and the sender sends it again.
