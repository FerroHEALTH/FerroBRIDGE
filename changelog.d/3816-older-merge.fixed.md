- **A merge that is older than the last message about its old number is no longer dropped without a word.** An `A40` or `A47` that
  its sender recorded before that message did nothing, and nobody was told. The sender now reads a warning at MRG-1, and the merge
  is parked as `merge-older-than-applied`, so that an operator has it applied or drops it (#3816).
