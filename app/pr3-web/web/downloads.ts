import { byId } from "./elements.ts";
import { copyText } from "./message-actions.ts";

const platforms = new Map<string, [string, string]>([
    ["android", ["Android", "APK · ARM64"]],
    ["macos", ["macOS", "DMG · Apple silicon"]],
    ["windows", ["Windows", "EXE · x64"]],
    ["appimage", ["Linux", "AppImage · x64"]],
    ["deb", ["Linux", "DEB · x64"]],
    ["ios-simulator", ["iOS Simulator", "ZIP · Apple silicon Mac"]],
]);

interface Manifest {
    channel: "nightly" | "release";
    version: string;
    run_id?: string;
    packages: {
        platform: string;
        size: number;
        url: string;
        expires?: string;
    }[];
}

function packageLink(url: string, nightly: boolean) {
    const path = /^https:\/\/github\.com\/[\w.-]+\/[\w.-]+\/(.+)$/.exec(url)?.[1];
    if (!path) return false;
    return nightly ? /^actions\/runs\/\d+\/artifacts\/\d+$/.test(path)
        : /^releases\/download\/v[\d.]+\/pr3-[\w.-]+$/.test(path);
}

let request: AbortController | undefined;

function nightlyRun(id: string) {
    const run = document.createElement("span");
    run.className = "nightly-run";
    const copy = document.createElement("button");
    copy.type = "button";
    copy.textContent = "Copy ID";
    copy.title = "Copy nightly run ID";
    let timer: number | undefined;
    copy.addEventListener("click", async () => {
        window.clearTimeout(timer);
        try {
            await copyText(id);
            copy.textContent = "Copied";
        } catch {
            copy.textContent = "Copy failed";
        }
        timer = window.setTimeout(() => { copy.textContent = "Copy ID"; }, 2500);
    });
    run.append("Run " + id, copy);
    return run;
}

// Read only the current site's catalog. GitHub is contacted when a link is followed.
export async function showDownloads() {
    request?.abort();
    request = new AbortController();
    const { signal } = request;
    const list = byId("download-list");
    const status = byId("downloads-status");
    const fallback = byId("download-fallback");
    const template = byId("download-row", HTMLTemplateElement);
    list.replaceChildren();
    fallback.hidden = true;
    status.textContent = "Checking downloads…";
    try {
        const response = await fetch(new URL("./downloads.json", import.meta.url), {
            cache: "no-store", credentials: "omit", mode: "same-origin", signal,
        });
        if (!response.ok) throw Error("Downloads unavailable");
        const manifest: Manifest = await response.json();
        signal.throwIfAborted();
        const nightly = manifest.channel === "nightly";
        let expiry = Infinity;
        for (const file of manifest.packages) {
            const labels = platforms.get(file.platform);
            if (!labels || !packageLink(file.url, nightly) || !(file.size > 0)) continue;
            if (nightly) {
                const expires = Date.parse(file.expires ?? "");
                if (!(expires > Date.now())) continue;
                expiry = Math.min(expiry, expires);
            }
            const link = template.content.querySelector("a")!.cloneNode(true) as HTMLAnchorElement;
            link.href = file.url;
            link.querySelector("strong")!.textContent = labels[0];
            link.querySelector("small")!.textContent = labels[1];
            link.querySelector(".download-size")!.textContent = Math.round(file.size / 1_000_000) + " MB";
            list.append(link);
        }
        status.replaceChildren();
        if (nightly) {
            status.append(`Nightly ${manifest.version}`);
            const id = manifest.run_id;
            if (typeof id === "string" && /^[1-9]\d*$/.test(id)) status.append(nightlyRun(id));
            status.append("\n");
        }
        if (!list.childElementCount) {
            status.append("No downloads are available for this build.");
            fallback.hidden = false;
        } else if (nightly) {
            const date = new Date(expiry).toLocaleDateString(undefined, { month: "short", day: "numeric" });
            status.append(`GitHub sign-in required · Links expire ${date}`);
        } else {
            status.textContent = `Release ${manifest.version}`;
        }
    } catch {
        if (signal.aborted) return;
        list.replaceChildren();
        status.textContent = "Couldn’t load downloads. Check GitHub for available builds.";
        fallback.hidden = false;
    }
}
