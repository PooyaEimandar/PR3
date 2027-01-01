import { byId } from "./elements.ts";
import { showDownloads } from "./downloads.ts";
import { renderLicences } from "./licences.ts";
renderLicences(byId("licences"), "browser");
byId("downloads").addEventListener("pane-open", showDownloads);
const settings = byId("settings");
const history = byId("tasks");
const log = byId("log");
const messageSources = byId("message-sources", HTMLDetailsElement);
const settingsTrigger = byId("settings-button");
const shortcuts = [byId("open-downloads"), byId("open-models")];
let settingsOpener = settingsTrigger;

function settingsPane(name?: string) {
    for (const pane of settings.querySelectorAll<HTMLElement>(".pane")) pane.hidden = pane.id !== name;
    byId("settings-home").hidden = Boolean(name);
    byId("settings-back").hidden = !name;
    byId("settings-heading").hidden = Boolean(name);
    settings.classList.toggle("detail", Boolean(name));
    for (const shortcut of shortcuts) {
        shortcut.setAttribute("aria-expanded", String(name === shortcut.getAttribute("aria-controls")));
    }
    if (name) byId(name).dispatchEvent(new Event("pane-open"));
}

function closeSettings(restoreFocus = true) {
    settings.hidden = true;
    settingsTrigger.setAttribute("aria-expanded", "false");
    for (const shortcut of shortcuts) shortcut.setAttribute("aria-expanded", "false");
    if (restoreFocus) (settingsOpener.getClientRects().length ? settingsOpener : settingsTrigger).focus();
}

export function openSettings(shortcut?: HTMLElement) {
    messageSources.open = false;
    settingsOpener = shortcut ?? settingsTrigger;
    const pane = shortcut?.getAttribute("aria-controls") ?? undefined;
    settings.hidden = false;
    settingsPane(pane);
    settingsTrigger.setAttribute("aria-expanded", "true");
    if (pane) byId("settings-back").focus();
    else settings.querySelector<HTMLElement>("[data-tab]")?.focus();
}

for (const shortcut of shortcuts) shortcut.onclick = () => openSettings(shortcut);
settingsTrigger.onclick = () => {
    if (settings.hidden) openSettings();
    else closeSettings();
};
byId("attach-file", HTMLButtonElement).onclick = () => byId("attachment-picker", HTMLInputElement).click();
byId("settings-close").onclick = () => closeSettings();
byId("settings-back").onclick = () => {
    const row = settings.querySelector<HTMLElement>('[data-tab="' + settings.querySelector(".pane:not([hidden])")?.id + '"]');
    settingsPane();
    row?.focus();
};
for (const row of settings.querySelectorAll<HTMLElement>("[data-tab]")) {
    row.onclick = () => { settingsPane(row.dataset.tab); byId("settings-back").focus(); };
}

export function closeHistory() {
    history.hidden = true;
    log.hidden = false;
    byId("composer").hidden = false;
    byId("tasks-button").setAttribute("aria-expanded", "false");
}

byId("tasks-button").onclick = () => {
    closeSettings(false);
    messageSources.open = false;
    if (!history.hidden) { closeHistory(); return; }
    const list = byId("history-list");
    list.replaceChildren();
    const messages = log.querySelectorAll<HTMLElement>(".msg.user");
    if (!messages.length) {
        const empty = document.createElement("p");
        empty.className = "empty";
        empty.textContent = "Your messages will appear here.";
        list.append(empty);
    }
    for (const message of Array.from(messages).reverse()) {
        const row = document.createElement("button");
        row.type = "button";
        row.className = "history-row";
        row.textContent = message.querySelector(".content")?.textContent ?? "";
        row.setAttribute("aria-label", row.textContent);
        row.onclick = () => {
            closeHistory();
            message.focus({ preventScroll: true });
            message.scrollIntoView({ block: "start" });
        };
        list.append(row);
    }
    history.hidden = false;
    log.hidden = true;
    byId("composer").hidden = true;
    byId("tasks-button").setAttribute("aria-expanded", "true");
};

document.addEventListener("click", ({ target }) => {
    if (!(target instanceof Node)) return;
    if (!settings.hidden && !settings.contains(target) && !settingsTrigger.contains(target)
        && !settingsOpener.contains(target) && !shortcuts.some(shortcut => shortcut.contains(target))) closeSettings(false);
    if (messageSources.open && !messageSources.contains(target)) messageSources.open = false;
});
document.addEventListener("keydown", event => {
    if (event.key !== "Escape") return;
    if (!settings.hidden) closeSettings();
    else if (messageSources.open) { messageSources.open = false; messageSources.querySelector("summary")?.focus(); }
    else if (!history.hidden) { closeHistory(); byId("tasks-button").focus(); }
});

const appearance = matchMedia("(prefers-color-scheme: dark)");
const themes = Array.from(document.querySelectorAll<HTMLInputElement>("input[name=theme]"));
try {
    const saved = themes.find(radio => radio.value === localStorage.getItem("pr3.theme"));
    if (saved) saved.checked = true;
} catch { /* System appearance is available even with storage disabled. */ }
function applyTheme() {
    const choice = themes.find(radio => radio.checked)?.value ?? "system";
    document.documentElement.dataset.palette = choice === "dark" || (choice === "system" && appearance.matches)
        ? "dark" : "white";
}
applyTheme();
appearance.addEventListener("change", applyTheme);
for (const radio of themes) radio.onchange = () => {
    applyTheme();
    try { localStorage.setItem("pr3.theme", radio.value); } catch { /* This page still uses the choice. */ }
};

function setupNotice(name: "privacy" | "model" | "downloads") {
    const panel = byId(name + "-note");
    const key = "pr3." + name + "Dismissed";
    try { panel.hidden = sessionStorage.getItem(key) === "1"; }
    catch { panel.hidden = false; }
    byId(name + "-close").onclick = () => {
        panel.hidden = true;
        try { sessionStorage.setItem(key, "1"); } catch { /* Dismiss for this page. */ }
        const attach = byId("attach-file", HTMLButtonElement);
        const next = !history.hidden ? byId("tasks-button") : attach.disabled ? settingsTrigger : attach;
        next.focus({ preventScroll: true });
    };
}

setupNotice("downloads");
setupNotice("model");
setupNotice("privacy");

export function updateModelNotice(name: string | null, loading = false) {
    byId("model-state").textContent = loading ? `Loading ${name}…`
        : name ? `${name} is loaded.` : "No model is currently loaded.";
    byId("model-note").toggleAttribute("data-loaded", !!name && !loading);
}
