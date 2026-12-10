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

const FRIENDS_PER_SEND = 5;
const DEFAULT_RETRY_MS = 5_000;
const MAX_DELAY_MS = 10_000;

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
    progress: { done: number; total: number; stopped?: boolean; };
}

type Scope = "new" | "all";

interface Run {
    controller: AbortController;
    done: number;
    total: number;
    delay: number;
    rateLimitedUntil: number | null;
}

let activeRun: Run | null = null;
const statusListeners = new Set<() => void>();

function notifyStatus() {
    statusListeners.forEach(listener => listener());
}

function statusText(): string {
    if (!activeRun) return "Not collecting.";
    if (activeRun.controller.signal.aborted) return "Stopping…";
    if (activeRun.rateLimitedUntil !== null) {
        const seconds = Math.max(1, Math.ceil((activeRun.rateLimitedUntil - Date.now()) / 1000));
        return `Discord is limiting requests. Continuing with friend ${activeRun.done + 1} of ${activeRun.total} in ${seconds} s…`;
    }
    return `Collecting friend ${activeRun.done} of ${activeRun.total}…`;
}

function pause(signal: AbortSignal, ms: number): Promise<void> {
    const { promise, resolve } = Promise.withResolvers<void>();
    if (signal.aborted) {
        resolve();
        return promise;
    }
    const finish = () => {
        clearTimeout(timer);
        signal.removeEventListener("abort", finish);
        resolve();
    };
    const timer = setTimeout(finish, ms);
    signal.addEventListener("abort", finish, { once: true });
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

interface Profile {
    user?: { username?: string; global_name?: string | null; avatar?: string | null; };
    mutual_friends?: { id: string; }[];
    mutual_guilds?: { id: string; nick?: string | null; }[];
}

interface ProfileResponse {
    body?: Profile;
}

interface RestError {
    status?: number;
    retryAfter?: number;
    body?: { retry_after?: number; };
}

function retryDelay(error: RestError): number {
    const seconds = error.body?.retry_after ?? error.retryAfter;
    return typeof seconds === "number" && seconds > 0 ? seconds * 1000 : DEFAULT_RETRY_MS;
}

function slowDown(run: Run) {
    if (run.delay < MAX_DELAY_MS) run.delay = Math.min(MAX_DELAY_MS, Math.max(1_000, run.delay * 2));
}

async function fetchProfile(run: Run, id: string): Promise<Profile | null> {
    const { signal } = run.controller;
    while (!signal.aborted) {
        const request = {
            url: `/users/${id}/profile`,
            query: { with_mutual_guilds: true, with_mutual_friends: true },
            signal,
            failImmediatelyWhenRateLimited: true
        };
        try {
            const response: ProfileResponse = await RestAPI.get(request);
            return response.body ?? {};
        } catch (e) {
            if (signal.aborted) return null;
            const error = e as RestError | undefined;
            if (error?.status !== 429) {
                logger.warn(`Could not load profile for ${id}`, e);
                return null;
            }

            const waitMs = retryDelay(error);
            slowDown(run);
            logger.info(`Rate limited, waiting ${waitMs} ms, then ${run.delay} ms between requests`);
            run.rateLimitedUntil = Date.now() + waitMs;
            notifyStatus();
            await pause(signal, waitMs);
            run.rateLimitedUntil = null;
            notifyStatus();
        }
    }
    return null;
}

function toNode(id: string, profile: Profile): GraphNode {
    const user = UserStore.getUser(id);
    const username = user?.username ?? profile.user?.username ?? id;
    return {
        id,
        username,
        display_name: user?.globalName ?? profile.user?.global_name ?? username,
        avatar: avatarUrl(id, user ? user.avatar : profile.user?.avatar),
        mutuals: (profile.mutual_friends ?? []).map(friend => friend.id),
        guilds: (profile.mutual_guilds ?? []).map(guild => ({ id: guild.id, nick: guild.nick ?? null }))
    };
}

function withCurrentUser(node: GraphNode): GraphNode {
    const user = UserStore.getUser(node.id);
    if (!user) return node;
    return {
        ...node,
        username: user.username,
        display_name: user.globalName ?? user.username,
        avatar: avatarUrl(node.id, user.avatar)
    };
}

async function loadCollected(friendIds: Set<string>): Promise<GraphNode[]> {
    const result = await Native.loadGraph(settings.store.port);
    if (!result.ok) throw new Error(result.error);
    const snapshot = JSON.parse(result.json) as { nodes?: GraphNode[]; };
    return (snapshot.nodes ?? []).filter(node => friendIds.has(node.id)).map(withCurrentUser);
}

async function send(payload: Payload) {
    const result = await Native.sendGraph(settings.store.port, JSON.stringify(payload));
    if (!result.ok) throw new Error(result.error);
}

async function collectFriendGraph(scope: Scope) {
    if (activeRun) {
        showToast({ text: "Already collecting your friend graph." });
        return;
    }

    const friendIds = RelationshipStore.getFriendIDs();
    if (friendIds.length === 0) {
        showToast({ text: "You have no friends to collect.", variant: "critical" });
        return;
    }

    const run: Run = {
        controller: new AbortController(),
        done: 0,
        total: friendIds.length,
        delay: settings.store.requestDelay,
        rateLimitedUntil: null
    };
    const { signal } = run.controller;
    activeRun = run;
    notifyStatus();

    const payload: Payload = {
        nodes: [],
        servers: collectServers(),
        progress: { done: 0, total: run.total }
    };
    let failed = 0;

    try {
        if (scope === "new") payload.nodes = await loadCollected(new Set(friendIds));
        const collected = new Set(payload.nodes.map(node => node.id));
        const pending = friendIds.filter(id => !collected.has(id));
        run.done = run.total - pending.length;
        payload.progress = { done: run.done, total: run.total };
        notifyStatus();
        await send(payload);

        if (pending.length === 0) {
            showToast({ text: "No new friends to collect.", variant: "success" });
            return;
        }
        showToast({ text: `Collecting ${pending.length} of ${run.total} friends…` });

        let shownQuarter = Math.floor(run.done * 4 / run.total);
        for (const [index, id] of pending.entries()) {
            if (index > 0) await pause(signal, run.delay);
            if (signal.aborted) break;

            const profile = await fetchProfile(run, id);
            if (signal.aborted) break;

            if (profile) payload.nodes.push(toNode(id, profile));
            else failed++;

            run.done++;
            payload.progress = { done: run.done, total: run.total };
            notifyStatus();

            if (run.done === run.total || (index + 1) % FRIENDS_PER_SEND === 0)
                await send(payload);

            const quarter = Math.floor(run.done * 4 / run.total);
            if (quarter > shownQuarter && run.done < run.total) {
                shownQuarter = quarter;
                showToast({ text: `Collected ${run.done} of ${run.total} friends.` });
            }
        }

        if (signal.aborted) {
            showToast({ text: `Stopped after ${run.done} of ${run.total} friends.` });
        } else if (failed > 0) {
            showToast({ text: `Sent ${run.total - failed} friends to Dischound. ${failed} could not be loaded; collect new friends to try them again.` });
        } else {
            showToast({ text: `Sent ${run.total} friends to Dischound.`, variant: "success" });
        }
    } catch (e) {
        logger.error("Could not collect the friend graph", e);
        showToast({ text: `Collecting failed: ${e instanceof Error ? e.message : String(e)}`, variant: "critical" });
    } finally {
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
    activeRun.controller.abort();
    notifyStatus();
}

function CollectControls() {
    const [status, setStatus] = useState(statusText);
    const [collecting, setCollecting] = useState(activeRun !== null);

    useEffect(() => {
        const listener = () => {
            setStatus(statusText());
            setCollecting(activeRun !== null);
        };
        statusListeners.add(listener);
        const timer = setInterval(listener, 1000);
        return () => {
            statusListeners.delete(listener);
            clearInterval(timer);
        };
    }, []);

    return (
        <Flex flexDirection="column" gap="0.5em">
            <Paragraph>{status}</Paragraph>
            <Flex gap="0.5em">
                <Button disabled={collecting} onClick={() => void collectFriendGraph("new")}>Collect new friends</Button>
                <Button variant="secondary" disabled={collecting} onClick={() => void collectFriendGraph("all")}>Collect all friends</Button>
                <Button variant="dangerSecondary" disabled={!collecting} onClick={stopCollecting}>Stop</Button>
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
        description: "Delay between profile requests in milliseconds; it doubles after each rate limit, up to 10 seconds",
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
        "Collect new friends": () => void collectFriendGraph("new"),
        "Collect all friends": () => void collectFriendGraph("all"),
        "Stop collecting": stopCollecting
    },

    stop() {
        activeRun?.controller.abort();
    }
});
