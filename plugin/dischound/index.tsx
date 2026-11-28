/*
 * Vencord, a Discord client mod
 * Copyright (c) 2026 Mewski
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { definePluginSettings } from "@api/Settings";
import { Button } from "@components/Button";
import { Flex } from "@components/Flex";
import { Paragraph } from "@components/Paragraph";
import { Logger } from "@utils/Logger";
import definePlugin, { OptionType, PluginNative } from "@utils/types";
import { GuildStore, RelationshipStore, RestAPI, showToast, useEffect, UserStore, useState } from "@webpack/common";

const Native = VencordNative.pluginHelpers.Dischound as PluginNative<typeof import("./native")>;
const logger = new Logger("Dischound");

/** Send the accumulated data after this many friends. */
const SEND_EVERY = 5;

interface GraphNode {
    id: string;
    username: string;
    display_name: string;
    avatar: string | null;
    mutuals: string[];
    guilds: { id: string; nick: string | null; }[];
}

interface GraphServer {
    name: string;
    icon: string | null;
}

interface Payload {
    nodes: GraphNode[];
    servers: Record<string, GraphServer>;
    /** `stopped` is set when a run ends before every friend was collected. */
    progress: { done: number; total: number; stopped?: boolean; };
}

interface Run {
    cancelled: boolean;
    done: number;
    total: number;
    /** Ends the current pause early so a stop takes effect immediately. */
    wake: (() => void) | null;
}

let activeRun: Run | null = null;
const statusListeners = new Set<() => void>();

function notifyStatus() {
    statusListeners.forEach(listener => listener());
}

function statusText(): string {
    if (!activeRun) return "Not collecting.";
    if (activeRun.cancelled) return "Stopping…";
    return `Collecting friend ${activeRun.done} of ${activeRun.total}…`;
}

function pause(run: Run, ms: number): Promise<void> {
    const { promise, resolve } = Promise.withResolvers<void>();
    const finish = () => {
        clearTimeout(timer);
        run.wake = null;
        resolve();
    };
    const timer = setTimeout(finish, ms);
    run.wake = finish;
    return promise;
}

function avatarUrl(id: string, hash: string | null | undefined): string {
    return hash
        ? `https://cdn.discordapp.com/avatars/${id}/${hash}.png?size=128`
        : `https://cdn.discordapp.com/embed/avatars/${(BigInt(id) >> 22n) % 6n}.png`;
}

function collectServers(): Record<string, GraphServer> {
    const servers: Record<string, GraphServer> = {};
    for (const guild of Object.values(GuildStore.getGuilds())) {
        servers[guild.id] = {
            name: guild.name,
            icon: guild.icon ? `https://cdn.discordapp.com/icons/${guild.id}/${guild.icon}.png?size=64` : null
        };
    }
    return servers;
}

/** The parts of Discord's `/users/{id}/profile` response that are used here. */
interface ProfileResponse {
    user?: { username?: string; global_name?: string | null; avatar?: string | null; };
    mutual_friends?: { id: string; }[];
    mutual_guilds?: { id: string; nick?: string | null; }[];
}

/** Shape of the error Discord's REST client rejects with. */
interface RestError {
    status?: number;
    body?: { retry_after?: number; };
}

async function fetchProfile(run: Run, id: string): Promise<ProfileResponse> {
    while (true) {
        try {
            const { body } = await RestAPI.get({
                url: `/users/${id}/profile`,
                query: { with_mutual_guilds: true, with_mutual_friends: true }
            });
            return body ?? {};
        } catch (e) {
            const error = e as RestError | undefined;
            if (error?.status === 429 && !run.cancelled) {
                const seconds = Number(error.body?.retry_after);
                const waitMs = (Number.isFinite(seconds) && seconds > 0 ? seconds : 5) * 1000;
                logger.info(`Rate limited, waiting ${waitMs} ms`);
                await pause(run, waitMs + 250);
                if (run.cancelled) return {};
                continue;
            }

            logger.warn(`Could not load profile for ${id}`, e);
            return {};
        }
    }
}

async function send(payload: Payload) {
    const result = await Native.sendGraph(settings.store.port, JSON.stringify(payload));
    if (!result.ok) throw new Error(result.error);
}

async function collectFriendGraph() {
    if (activeRun) {
        showToast({ text: "Already collecting your friend graph." });
        return;
    }

    const friendIds = RelationshipStore.getFriendIDs();
    if (friendIds.length === 0) {
        showToast({ text: "You have no friends to collect.", variant: "critical" });
        return;
    }

    const run: Run = { cancelled: false, done: 0, total: friendIds.length, wake: null };
    activeRun = run;
    notifyStatus();

    const payload: Payload = {
        nodes: [],
        servers: collectServers(),
        progress: { done: 0, total: run.total }
    };

    try {
        // Fails fast if the Dischound app is not running, before any profile requests are made.
        await send(payload);
        showToast({ text: `Sending ${run.total} friends to Dischound…` });

        let shownQuarter = 0;
        for (const id of friendIds) {
            if (run.cancelled) break;
            if (run.done > 0) {
                await pause(run, settings.store.requestDelay);
                if (run.cancelled) break;
            }

            const profile = await fetchProfile(run, id);
            if (run.cancelled) break;

            const user = UserStore.getUser(id);
            const username = user?.username ?? profile.user?.username ?? id;

            payload.nodes.push({
                id,
                username,
                display_name: user?.globalName ?? profile.user?.global_name ?? username,
                avatar: avatarUrl(id, user ? user.avatar : profile.user?.avatar),
                mutuals: (profile.mutual_friends ?? []).map(friend => friend.id),
                guilds: (profile.mutual_guilds ?? []).map(guild => ({ id: guild.id, nick: guild.nick ?? null }))
            });

            run.done++;
            payload.progress = { done: run.done, total: run.total };
            notifyStatus();

            if (run.done === run.total || run.done % SEND_EVERY === 0)
                await send(payload);

            const quarter = Math.floor(run.done * 4 / run.total);
            if (quarter > shownQuarter && run.done < run.total) {
                shownQuarter = quarter;
                showToast({ text: `Collected ${run.done} of ${run.total} friends.` });
            }
        }

        if (run.cancelled) {
            showToast({ text: `Stopped after ${run.done} of ${run.total} friends.` });
        } else {
            showToast({ text: `Sent ${run.total} friends to Dischound.`, variant: "success" });
        }
    } catch (e) {
        logger.error("Collecting the friend graph failed", e);
        showToast({ text: `Collecting failed: ${e instanceof Error ? e.message : String(e)}`, variant: "critical" });
    } finally {
        // Let the app know this run is over so it stops showing progress.
        if (run.done < run.total) {
            payload.progress = { done: run.done, total: run.total, stopped: true };
            await send(payload).catch(e => logger.warn("Could not report the stopped run", e));
        }
        activeRun = null;
        notifyStatus();
    }
}

function stopCollecting() {
    if (!activeRun) {
        showToast({ text: "Not collecting right now." });
        return;
    }
    activeRun.cancelled = true;
    activeRun.wake?.();
    notifyStatus();
}

function CollectControls() {
    const [status, setStatus] = useState(statusText);

    useEffect(() => {
        const listener = () => setStatus(statusText());
        statusListeners.add(listener);
        return () => void statusListeners.delete(listener);
    }, []);

    return (
        <Flex flexDirection="column" gap="0.5em">
            <Paragraph>{status}</Paragraph>
            <Flex gap="0.5em">
                <Button onClick={() => void collectFriendGraph()}>Collect friend graph</Button>
                <Button variant="dangerSecondary" onClick={stopCollecting}>Stop</Button>
            </Flex>
        </Flex>
    );
}

const settings = definePluginSettings({
    port: {
        type: OptionType.NUMBER,
        description: "Port the Dischound app listens on",
        default: 7331,
        isValid: (value: number) => Number.isInteger(value) && value >= 1 && value <= 65535 || "Enter a whole number from 1 to 65535"
    },
    requestDelay: {
        type: OptionType.NUMBER,
        description: "Delay between profile requests in milliseconds (lower is faster but more likely to be rate limited)",
        default: 1200,
        isValid: (value: number) => Number.isFinite(value) && value >= 0 || "Enter a number of 0 or more"
    },
    collect: {
        type: OptionType.COMPONENT,
        component: () => <CollectControls />
    }
});

export default definePlugin({
    name: "Dischound",
    description: "Collects your friends, mutual friends and mutual servers and sends them to the Dischound desktop app running on this computer.",
    authors: [{ name: "Dischound", id: 0n }],
    settings,

    toolboxActions: {
        "Collect friend graph": () => void collectFriendGraph(),
        "Stop collecting": stopCollecting
    },

    stop() {
        if (activeRun) {
            activeRun.cancelled = true;
            activeRun.wake?.();
        }
    }
});
