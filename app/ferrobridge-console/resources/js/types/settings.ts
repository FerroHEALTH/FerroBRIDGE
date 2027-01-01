// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** One version of a runtime settings register (`registers::RegisterVersion`). */
export type RegisterVersion<D, F> = {
    register: string;
    version: number;
    document: D;
    committer: string | null;
    committed_at: string | null;
    file?: F;
};

/** The `general` register (`registers::General`). */
export type General = {
    display_name: string;
    lanes: { facade: boolean; hl7v2: boolean; change_feed: boolean };
};

/** What the configuration file sets beside `general` (`registers::GeneralFile`). */
export type GeneralFile = {
    bridge_url: string | null;
    change_feed_max_attempts: number | null;
    inbound_max_attempts: number | null;
    usage_report: boolean;
};

/** A level of the bridge's own log lines (`registers::Level`). */
export type Level = 'error' | 'warn' | 'info' | 'debug';

/** The `logging` register (`registers::Logging`). */
export type Logging = { level: Level | null };

/** What the configuration file sets beside `logging` (`registers::LoggingFile`). */
export type LoggingFile = { filter: string; format: 'auto' | 'json' | 'pretty'; otlp: boolean };

/** The events the notifier sends (`registers::Events`). */
export type Events = {
    mapping_refusals: boolean;
    parked: boolean;
    run_refusals: boolean;
    connection_down: boolean;
    withdrawal_refused: boolean;
};

/** The `notifications` register (`registers::Notifications`). */
export type Notifications = { events: Events; email: string[]; webhook: string | null };

/** What the configuration file sets beside `notifications` (`registers::NotificationsFile`). */
export type NotificationsFile = { smtp_host: string | null; smtp_from: string | null };

/** One operator who signed in (`operators::Operator`). */
export type Operator = { subject: string; name: string | null; roles: string[]; last_sign_in: string };
