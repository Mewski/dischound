/*
 * Vencord, a Discord client mod
 * Copyright (c) 2026 Mewski
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { IpcMainInvokeEvent } from "electron";

export type SendResult = { ok: true; } | { ok: false; error: string; };

function describeFetchFailure(e: unknown): string {
    if (!(e instanceof Error)) return String(e);
    const underlyingCause = e.cause as { code?: string; message?: string; } | undefined;
    return underlyingCause?.code ?? underlyingCause?.message ?? e.message;
}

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
        return { ok: false, error: `Could not reach Dischound on port ${port} (${describeFetchFailure(e)})` };
    }
}
