// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The console's own words in English; the shell's words come from `@ferrohealth/ui`. */
export const en = {
    product: 'FerroBRIDGE',
    provider: 'FerroSMART',
    signInHint: 'The console reaches the bridge with your own access token and shows no clinical value.',
    signedOutLine: 'You are signed out of the console. Your FerroSMART session may still be open.',
    expiredLine: 'You made no request for too long, so the console ended your session. Nothing you saved is lost.',
    nav: {
        bridge: 'Bridge',
        overview: 'Overview',
        connections: 'Connections',
        allConnections: 'All connections',
        fhir: 'FHIR server',
        omop: 'OMOP database',
        hl7v2: 'HL7 v2',
        changeFeed: 'Change feed',
        mapping: 'Mapping',
        mappings: 'Mappings',
        templates: 'Templates',
        test: 'Test',
        versions: 'Versions',
        operations: 'Operations',
        runs: 'Runs',
        failures: 'Failures',
        audit: 'Audit trail',
    },
    role: 'Bridge operator',
    notices: { 'page-expired': 'The page expired. Please try again.' } as Record<string, string>,
    status: {
        up: 'Bridge up',
        degraded: 'Bridge degraded',
        down: 'Bridge not ready',
        unreachable: 'Bridge unreachable',
    },
    error: {
        forbidden: 'You do not have access to this page',
        forbiddenLine: 'Your role does not allow it. Ask a bridge administrator for the access you need.',
        notFound: 'Page not found',
        notFoundLine:
            'No page of the console is at this address. It may be mistyped, or the mapping file it names is gone.',
        unavailable: 'The bridge does not answer',
        unavailableLine: 'The console could not reach the bridge. Nothing was lost. Try again in a moment.',
        back: 'Back to overview',
        retry: 'Try again',
    },
    overview: {
        title: 'Overview',
        compiles: 'The running set compiles.',
        errors: (count: number) =>
            count === 1 ? 'The running set has 1 error.' : `The running set has ${count} errors.`,
        attention: (count: number) => (count === 1 ? '1 thing needs you.' : `${count} things need you.`),
        mappingsRunning: 'Mappings running',
        mappingsLine: (fhirconnect: string, omocl: string) => `${fhirconnect} FHIRconnect, ${omocl} OMOCL`,
        connectionsUp: 'Connections up',
        connectionsLine: (up: string, total: string) => `${up} of ${total}`,
        lanes: 'Lanes',
        mappingErrors: (count: number) => (count === 1 ? '1 mapping error' : `${count} mapping errors`),
        mappingWarnings: (count: number) => (count === 1 ? '1 mapping warning' : `${count} mapping warnings`),
        mapping: 'Mapping',
        connection: 'Connection',
    },
    lanes: {
        facade: { name: 'FHIR facade', line: 'Serves FHIR R4 at /fhir' },
        hl7v2: { name: 'HL7 v2 listener', line: 'Takes HL7 v2 over MLLP' },
        operations: { name: 'Operator API', line: 'Edits and reloads the mapping files' },
        etl: { name: 'OMOP ETL', line: 'Writes the OMOP CDM' },
        terminology: { name: 'Terminology', line: 'Translates codes through the terminology server' },
    } as Record<string, { name: string; line: string }>,
    laneStates: { on: 'On', off: 'Off', up: 'Up', down: 'Down', listening: (at: string) => `Listening on ${at}` },
    checks: {
        cdr: 'openEHR CDR',
        cdm: 'OMOP database',
        terminology: 'Terminology server',
        state: 'State store',
        'identity-store': 'Identity store',
    } as Record<string, string>,
    states: { up: 'Up', degraded: 'Degraded', down: 'Down' },
};

/** The shape every language's words take. */
export type ConsoleMessages = typeof en;
