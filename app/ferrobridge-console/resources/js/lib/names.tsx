// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { KeyText } from '@ferrohealth/ui';
import { Fragment } from 'react';

/**
 * The names of mappings, templates, files or tables in `text`, one or a list with spaces between.
 *
 * Each wraps before an underscore, a dot or a slash, so no word of it breaks where it fits on a line.
 */
export function Names({ text }: Readonly<{ text: string }>) {
    return text.split(/(\s+)/).map((part, index) => (
        // The parts of one text never change places.
        <Fragment key={`${index}-${part}`}>
            <KeyText text={part} />
        </Fragment>
    ));
}
