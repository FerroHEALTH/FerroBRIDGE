// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { ConsoleMessages } from './en';

/** The console's own words in Dutch. */
export const nl: ConsoleMessages = {
    product: 'FerroBRIDGE',
    provider: 'FerroSMART',
    signInHint: 'De console bereikt de bridge met uw eigen toegangstoken en toont geen klinische waarde.',
    signedOutLine: 'U bent afgemeld bij de console. Uw FerroSMART-sessie kan nog open zijn.',
    expiredLine:
        'U deed te lang geen verzoek, daarom heeft de console uw sessie beëindigd. Niets wat u bewaarde is verloren.',
    nav: {
        bridge: 'Bridge',
        overview: 'Overzicht',
        connections: 'Verbindingen',
        allConnections: 'Alle verbindingen',
        fhir: 'FHIR-server',
        omop: 'OMOP-database',
        hl7v2: 'HL7 v2',
        changeFeed: 'Wijzigingsfeed',
        mapping: 'Mapping',
        mappings: 'Mappings',
        templates: 'Templates',
        test: 'Testen',
        versions: 'Versies',
        operations: 'Beheer',
        runs: 'Runs',
        failures: 'Fouten',
        audit: 'Audittrail',
    },
    role: 'Bridge-operator',
    notices: { 'page-expired': 'De pagina is verlopen. Probeer het opnieuw.' },
    status: {
        up: 'Bridge actief',
        degraded: 'Bridge beperkt',
        down: 'Bridge niet gereed',
        unreachable: 'Bridge onbereikbaar',
    },
    error: {
        forbidden: 'U hebt geen toegang tot deze pagina',
        forbiddenLine: 'Uw rol staat het niet toe. Vraag een bridge-beheerder om de toegang die u nodig hebt.',
        notFound: 'Pagina niet gevonden',
        notFoundLine:
            'Op dit adres staat geen pagina van de console. Het kan verkeerd getypt zijn, of het mappingbestand bestaat niet meer.',
        unavailable: 'De bridge antwoordt niet',
        unavailableLine: 'De console kon de bridge niet bereiken. Er is niets verloren. Probeer het zo opnieuw.',
        back: 'Terug naar overzicht',
        retry: 'Opnieuw proberen',
    },
    overview: {
        title: 'Overzicht',
        compiles: 'De actieve set compileert.',
        errors: (count) => (count === 1 ? 'De actieve set heeft 1 fout.' : `De actieve set heeft ${count} fouten.`),
        attention: (count) => (count === 1 ? '1 punt vraagt uw aandacht.' : `${count} punten vragen uw aandacht.`),
        mappingsRunning: 'Actieve mappings',
        mappingsLine: (fhirconnect, omocl) => `${fhirconnect} FHIRconnect, ${omocl} OMOCL`,
        connectionsUp: 'Verbindingen actief',
        connectionsLine: (up, total) => `${up} van ${total}`,
        lanes: 'Lanes',
        mappingErrors: (count) => (count === 1 ? '1 mappingfout' : `${count} mappingfouten`),
        mappingWarnings: (count) => (count === 1 ? '1 mappingwaarschuwing' : `${count} mappingwaarschuwingen`),
        mapping: 'Mapping',
        connection: 'Verbinding',
    },
    lanes: {
        facade: { name: 'FHIR-facade', line: 'Biedt FHIR R4 aan op /fhir' },
        hl7v2: { name: 'HL7 v2-listener', line: 'Neemt HL7 v2 aan over MLLP' },
        operations: { name: 'Operator-API', line: 'Bewerkt en herlaadt de mappingbestanden' },
        etl: { name: 'OMOP-ETL', line: 'Schrijft de OMOP CDM' },
        terminology: { name: 'Terminologie', line: 'Vertaalt codes via de terminologieserver' },
    },
    laneStates: { on: 'Aan', off: 'Uit', up: 'Actief', down: 'Niet actief', listening: (at) => `Luistert op ${at}` },
    checks: {
        cdr: 'openEHR-CDR',
        cdm: 'OMOP-database',
        terminology: 'Terminologieserver',
        state: 'Statusopslag',
        'identity-store': 'Identiteitsopslag',
    },
    states: { up: 'Actief', degraded: 'Beperkt', down: 'Niet actief' },
};
