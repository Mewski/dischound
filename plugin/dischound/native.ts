/*
 * Vencord, a Discord client mod
 * Copyright (c) 2026 Mewski
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { IpcMainInvokeEvent } from "electron";

export type SendResult = { ok: true; } | { ok: false; error: string; };
export type LoadResult = { ok: true; json: string; } | { ok: false; error: string; };

const TIMEOUT_MS = 15_000;

function describeFetchFailure(e: unknown): string {
    if (!(e instanceof Error)) return String(e);
    const underlyingCause = e.cause as { code?: string; message?: string; } | undefined;
    return underlyingCause?.code ?? underlyingCause?.message ?? e.message;
}

function ingestUrl(port: number): string | null {
    return Number.isInteger(port) && port >= 1 && port <= 65535 ? `http://127.0.0.1:${port}/api/ingest` : null;
}

export async function sendGraph(_: IpcMainInvokeEvent, port: number, json: string): Promise<SendResult> {
    const url = ingestUrl(port);
    if (!url) return { ok: false, error: `Invalid port: ${port}` };

    try {
        const res = await fetch(url, {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: json,
            signal: AbortSignal.timeout(TIMEOUT_MS)
        });

        if (!res.ok)
            return { ok: false, error: `Dischound responded with HTTP ${res.status}` };

        return { ok: true };
    } catch (e) {
        return { ok: false, error: `Could not reach Dischound on port ${port} (${describeFetchFailure(e)})` };
    }
}

export async function loadGraph(_: IpcMainInvokeEvent, port: number): Promise<LoadResult> {
    const url = ingestUrl(port);
    if (!url) return { ok: false, error: `Invalid port: ${port}` };

    try {
        const res = await fetch(url, { signal: AbortSignal.timeout(TIMEOUT_MS) });
        if (!res.ok)
            return { ok: false, error: `Dischound responded with HTTP ${res.status}` };

        return { ok: true, json: await res.text() };
    } catch (e) {
        return { ok: false, error: `Could not reach Dischound on port ${port} (${describeFetchFailure(e)})` };
    }
}
