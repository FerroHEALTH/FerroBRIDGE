<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Departures from the FHIR to OMOP guide

**Audience:** data stewards and researchers who have to judge what a load did.

`ferrobridge etl fhir` runs the R4 maps of the
[HL7 FHIR to OMOP guide 2.0.0](https://hl7.org/fhir/uv/omop/2.0.0/en/). The guide
asks you to record every departure from its maps with the reason (§f2o-092) and to
say which tables a load fills (§f2o-122). This page does both, so you can hand it to
the people who use the database.

## Changes to the maps

FerroBRIDGE changes a map only where it contradicts the guide, the CDM or the
language it is written in, or drops data they keep. Each change is a patch on the
guide's own file, with an issue that quotes the sources.

| Issue | What is changed | Why |
|---|---|---|
| [#2927](https://github.com/FerroHEALTH/FerroBRIDGE/issues/2927) | The description of each map is quoted with single quotes. | The mapping language admits no double-quoted value there, so no map would load. |
| [#2930](https://github.com/FerroHEALTH/FerroBRIDGE/issues/2930) | The date of a measurement taken at an instant names its column. | The rule wrote a date into no column. |
| [#2936](https://github.com/FerroHEALTH/FerroBRIDGE/issues/2936) | A unit, a coded value and other codes go through the vocabulary. | The maps wrote the code itself into a concept column. |
| [#2937](https://github.com/FerroHEALTH/FerroBRIDGE/issues/2937) | The concept of a vital sign goes to `measurement_concept_id`. | It went to the type column, and the display text to the concept column. |
| [#2938](https://github.com/FerroHEALTH/FerroBRIDGE/issues/2938) | Required columns no map writes get concept 0, the EHR type 32817 or the patient. | The CDM requires them, so the rows would be refused. |
| [#2939](https://github.com/FerroHEALTH/FerroBRIDGE/issues/2939) | The categories of an observation are compared as a list. | The test compared one value with seven, which has no result. |
| [#2940](https://github.com/FerroHEALTH/FerroBRIDGE/issues/2940) | The reason for taking a medicine is no longer written to `stop_reason`. | That column holds why a medicine was stopped. |
| [#2941](https://github.com/FerroHEALTH/FerroBRIDGE/issues/2941) | The end time of a procedure is written. | The rule named the column and gave it no value. |
| [#2946](https://github.com/FerroHEALTH/FerroBRIDGE/issues/2946) | Two maps run when one of their two dates is present. | The condition failed when exactly one was. |
| [#2947](https://github.com/FerroHEALTH/FerroBRIDGE/issues/2947) | A patient with no gender gets the source value `unknown`. | The text was read as the name of a variable. |
| [#2950](https://github.com/FerroHEALTH/FerroBRIDGE/issues/2950) | The year, month and day of birth are written as numbers. | The maps wrote text into integer columns. |
| [#2953](https://github.com/FerroHEALTH/FerroBRIDGE/issues/2953) | The lot number of a vaccine is copied. | The rule gave the column no value. |
| [#2954](https://github.com/FerroHEALTH/FerroBRIDGE/issues/2954) | The source value of a vital sign is its code. | The map wrote the free-text note of the observation there. |
| [#2958](https://github.com/FerroHEALTH/FerroBRIDGE/issues/2958) | A condition starts at its onset, and on the day it was recorded only without one. | The recorded date replaced the onset. |
| [#2969](https://github.com/FerroHEALTH/FerroBRIDGE/issues/2969) | A medication statement needs no business identifier. | FHIR leaves the identifier optional, and the map wrote no row without it. |
| [#2983](https://github.com/FerroHEALTH/FerroBRIDGE/issues/2983) | The source value of a condition is its code, and an allergy may be coded in any system. | The guide requires the code (§f2o-033); the map wrote the display text and read SNOMED CT alone. |
| [#2984](https://github.com/FerroHEALTH/FerroBRIDGE/issues/2984) | Vital signs and medications name their visit. | Their maps read no encounter. |
| [#2985](https://github.com/FerroHEALTH/FerroBRIDGE/issues/2985) | Repeated elements write one value per column. | The last of several codings or performers replaced the others. |
| [#3001](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3001) | No row key is read from a business identifier. | A record number with letters refused the resource, and the guide keeps identifiers out (§f2o-020). |
| [#3028](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3028) | A result with a bound, such as "< 5 mg/L", gets its operator. | The maps read the number alone, so 5 was written as an exact result. |

## What the load adds or decides itself

The guide leaves these open, or asks for them in its text and has no map that does
them. [Loading FHIR into the CDM](omop-fhir-load.md) describes each.

| Subject | What the load does | Why |
|---|---|---|
| Row ids | It assigns each id and keeps it for the next run. | The maps leave the ids to the implementer. |
| Status | A resource that did not happen reaches no map. | The guide asks for it (§f2o-060 to §f2o-063); its maps read no status. |
| Someone other than the patient | An observation with another `focus` is left out. | The database has no column for whom a row is about, and the guide has no rule for `focus`. |
| Uncertain diagnoses | A provisional, differential or refuted condition is left out. | The guide asks for an `OBSERVATION` with a qualifier and has no map for one. |
| Conditions that are over | They stay in `CONDITION_OCCURRENCE`. | The guide's text sends them to `OBSERVATION` and calls that provisional; its map does what the load does. |
| Table of a row | The domain of the concept decides it. | The guide asks for it (§f2o-037); each map has a fixed table. |
| Dates and times | All are written in one time zone. | The guide asks for one (§f2o-072); the maps cut the day out of the text. |
| Missing ends | The end of a visit or a medication is derived by rule, and counted. | The CDM requires one, and the maps write only a stated end. |
| Race and ethnicity | They are read from the US Core extensions. | The guide gives the rules, and no map reads them. |
| Deaths | A date of death writes `DEATH`. | No map writes that table. |
| Providers | A performer gets a `PROVIDER` row of its own. | The maps name a provider and write none. |
| Results with a bound in `OBSERVATION` | "< 5" is written as text, and the number stays empty. | The table has no column for the operator, and 5 alone reads as an exact result. |
| Long results | A text that does not fit goes whole to `NOTE`. | The CDM column is short, and a cut result is a wrong one. |
| `RecordSetMapV4` | It does not run; the maps it names run on each resource. | It leaves out the observations of the other categories. |

## Which tables a load fills

| Table | Filled |
|---|---|
| `PERSON` | In part: no location, provider or care site. |
| `VISIT_OCCURRENCE` | In part: no provider or care site, and no preceding visit. |
| `CONDITION_OCCURRENCE`, `PROCEDURE_OCCURRENCE`, `DRUG_EXPOSURE`, `MEASUREMENT`, `OBSERVATION` | In part: from the resource types the guide has maps for. A medication order or administration is not one of them. |
| `DEVICE_EXPOSURE` | In part: only from a code whose concept is a device. |
| `DEATH` | In part: the date, without the cause. |
| `NOTE` | In part: only results too long for their column. |
| `PROVIDER` | In part: only the id and the source value. |
| `OBSERVATION_PERIOD`, `CONDITION_ERA`, `DRUG_ERA` | Whole, computed from the rows above. |
| Every other table | Not at all. |
