- **etl:** the OMOP load runs from the compose file, with no mapping file to find.
  The published OMOCL library ships with FerroBRIDGE, unchanged and with its
  licence, and `etl run` uses it when you name no OMOCL file. `[mappings]
  shipped_omocl` chooses the sets, and a file of your own at the same path takes
  the place of a shipped one. The new `etl` profile holds the job, and the book
  shows every step from an empty folder to the first rows. A run that wrote
  nothing because no person has a year of birth now opens with that and names the
  setting (#3096).
