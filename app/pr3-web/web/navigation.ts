import { byId } from "./elements.ts";
import { renderLicences } from "./licences.ts";
renderLicences(byId("licences"), "browser");
const settings = byId("settings");
const history = byId("tasks");
const log = byId("log");
const messageSources = byId("message-sources", HTMLDetailsElement);
const settingsTrigger = byId("settings-button");

function settingsPane(name?: string) {
    for (const pane of settings.querySelectorAll<HTMLElement>(".pane")) pane.hidden = pane.id !== name;
    byId("settings-home").hidden = Boolean(name);
    byId("settings-back").hidden = !name;
    byId("settings-heading").hidden = Boolean(name);
    settings.classList.toggle("detail", Boolean(name));
    if (name) byId(name).dispatchEvent(new Event("pane-open"));
}

function closeSettings(restoreFocus = true) {
    settings.hidden = true;
    settingsTrigger.setAttribute("aria-expanded", "false");
    if (restoreFocus) settingsTrigger.focus();
}

function openSettings() {
    messageSources.open = false;
    settingsPane();
    settings.hidden = false;
    settingsTrigger.setAttribute("aria-expanded", "true");
    settings.querySelector<HTMLElement>("[data-tab]")?.focus();
}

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
    if (!settings.hidden && !settings.contains(target) && !settingsTrigger.contains(target)) closeSettings(false);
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

const notice = byId("privacy-note");
try { notice.hidden = sessionStorage.getItem("pr3.privacyDismissed") === "1"; }
catch { notice.hidden = false; }
byId("privacy-close").onclick = () => {
    notice.hidden = true;
    try { sessionStorage.setItem("pr3.privacyDismissed", "1"); } catch { /* Dismiss for this page. */ }
    const next = history.hidden ? byId("attach-file", HTMLButtonElement) : byId("tasks-button");
    next.focus({ preventScroll: true });
};
