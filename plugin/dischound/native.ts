/*
 * Vencord, a Discord client mod
 * Copyright (c) 2026 Mewski
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { IpcMainInvokeEvent } from "electron";

export type SendResult = { ok: true; } | { ok: false; error: string; };

function describeError(e: unknown): string {
    if (!(e instanceof Error)) return String(e);
    // Node's fetch reports connection failures as "fetch failed" with the real reason in `cause`.
    const cause = e.cause as { code?: string; message?: string; } | undefined;
    return cause?.code ?? cause?.message ?? e.message;
}

// Runs in the main process, so the request is not subject to Discord's CSP or CORS rules.
export async function sendGraph(_: IpcMainInvokeEvent, port: number, json: string): Promise<SendResult> {
    if (!Number.isInteger(port) || port < 1 || port > 65535)
        return { ok: false, error: `Invalid port: ${port}` };

    try {
        const res = await fetch(`http://127.0.0.1:${port}/api/ingest`, {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: json,
            signal: AbortSignal.timeout(15_000)
        });

        if (!res.ok)
            return { ok: false, error: `Dischound responded with HTTP ${res.status}` };

        return { ok: true };
    } catch (e) {
        return { ok: false, error: `Could not reach Dischound on port ${port} (${describeError(e)})` };
    }
}
