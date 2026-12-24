import { byId } from "./elements.ts";
import { search_domains } from "./core/pr3_web.js";
import type { Hit, Search } from "./contracts.ts";

const toggle = byId("research-online", HTMLInputElement);
const keyInput = byId("search-key", HTMLInputElement);
const scope = byId("research-scope");
const websites = byId("research-websites", HTMLInputElement);
const sourcesMenu = byId("chat-sources", HTMLDetailsElement);
let savedDomains: string[] = [];
let key = "";
let permission = new AbortController();

function changed() {
    permission.abort();
    permission = new AbortController();
    byId("message-sources", HTMLDetailsElement).classList.toggle("online", toggle.checked);
    sourcesMenu.hidden = !toggle.checked;
    scope.textContent = !toggle.checked ? "On-device chat" : key ? "Tavily" : "Set a Tavily API key in Settings → Web.";
    byId("search-key-status").textContent = key ? "Tavily key set for this tab." : "No Tavily key set.";
    byId("forget-key").hidden = !key;
}
toggle.checked = false;
toggle.onchange = changed;
byId("search-key-form").onsubmit = event => {
    event.preventDefault();
    key = keyInput.value.trim();
    keyInput.value = "";
    changed();
};
byId("forget-key").onclick = () => { key = ""; toggle.checked = false; changed(); };
export function resetWeb() {
    savedDomains = [];
    websites.value = "";
    toggle.checked = sourcesMenu.open = false;
    changed();
}

async function readResults(body: Response["body"]): Promise<unknown> {
    if (!body) throw Error("Tavily returned an empty response.");
    const reader = body.getReader();
    const decoder = new TextDecoder();
    let text = "", size = 0;
    try {
        while (true) {
            const part = await reader.read();
            if (part.done) break;
            size += part.value.byteLength;
            if (size > 4 * 1024 * 1024) throw Error("Search response was too large. Try a narrower question.");
            text += decoder.decode(part.value, { stream: true });
        }
        return JSON.parse(text + decoder.decode());
    } finally { await reader.cancel().catch(() => {}); }
}

// Use the provider's extracted page text for evidence. Result descriptions alone
// are insufficient. Favor a paragraph containing words from the user's question.
function passage(raw: string, query: string) {
    const words = new Set(query.toLowerCase().match(/[\p{L}\p{N}]{3,}/gu) ?? []);
    let best = "", score = -1;
    for (const line of raw.split(/\n+/)) {
        const value = line.trim();
        if (!value) continue;
        // Extracted articles can arrive as a single line. Include later passages
        // and overlap the windows so a sentence on their boundary is readable.
        for (let start = 0; start < value.length; start += 560) {
            const text = value.slice(start, start + 700);
            const lower = text.toLowerCase();
            let hits = 0;
            for (const word of words) if (lower.includes(word)) hits++;
            if (hits > score) { best = text; score = hits; }
            if (start + 700 >= value.length) break;
        }
    }
    return best;
}

export function searchForTurn(text: string): Search | null {
    if (!toggle.checked) return null;
    const domains = search_domains(savedDomains, text, websites.value);
    savedDomains = domains;
    websites.value = domains.join(", ");
    const allowed = permission.signal;
    return async (message, turnSignal) => {
        allowed.throwIfAborted();
        if (!key) throw Error("Set a Tavily API key in Settings → Web.");
        if (new TextEncoder().encode(message).length > 512) throw Error("Web search supports a message of up to 512 UTF-8 bytes.");
        const signal = AbortSignal.any([turnSignal, allowed, AbortSignal.timeout(20000)]);
        const response = await fetch("https://api.tavily.com/search", {
            method: "POST", redirect: "error", credentials: "omit", referrerPolicy: "no-referrer", signal,
            headers: { "Content-Type": "application/json", Authorization: "Bearer " + key },
            body: JSON.stringify({ query: message, search_depth: "basic", auto_parameters: false,
                ...(domains.length ? { include_domains: domains } : {}),
                max_results: 3, include_answer: false, include_raw_content: "text", include_images: false }),
        });
        if (!response.ok) {
            await response.body?.cancel();
            throw Error("Tavily returned HTTP " + response.status + ". Check the key, quota and connection.");
        }
        const data = await readResults(response.body);
        const sources: Hit[] = [];
        const results = data && typeof data === "object" && "results" in data ? data.results : null;
        for (const row of (Array.isArray(results) ? results : []).slice(0, 3)) {
            if (typeof row?.raw_content !== "string" || typeof row.url !== "string" || !URL.canParse(row.url)) continue;
            const url = new URL(row.url);
            if (url.protocol !== "https:" || url.username || url.password || url.port || url.href.length > 2048) continue;
            if (domains.length && !domains.some(host => url.hostname === host || url.hostname.endsWith("." + host))) continue;
            const excerpt = passage(row.raw_content, message);
            if (excerpt) sources.push({ title: String(row.title || url.hostname).slice(0, 150), url: url.href, excerpt });
        }
        if (!sources.length) throw Error("Search returned no readable source passages.");
        return sources;
    };
}
