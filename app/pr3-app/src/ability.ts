// Abilities (docs RFC-004): what Settings and the composer say about one. Its files and
// its rules are the app's (ability.rs).

/** ability.rs's View. */
export interface AbilityView {
  id: string;
  name: string;
  about: string;
  /** The version on this device. */
  installed: number | null;
  /** The version to download, if this device does not have it. */
  offered: number | null;
  size: number;
  permissions: string[];
  /** Of these, the ones the version here does not have. */
  added: string[];
  device: "any" | "desktop" | "mac";
  memory_gb: number;
  /** It needs a model that offers deep work. */
  deep: boolean;
  usable: boolean;
  problem: string | null;
  /** Its files here are not what was installed; downloading it again mends that. */
  damaged: boolean;
  downloading: boolean;
  waiting: boolean;
  bytes: number;
  error: string | null;
}

const permissions: Record<string, string> = {
  "workspace.read": "Read the files in the folder you choose for it",
  "workspace.write": "Change files in its own copy of that folder",
  "program.run": "Run programs on this device, without network access",
};

/** A permission in words. One without words shows its name, never nothing. */
export const permissionText = (name: string): string => permissions[name] ?? name;

/** 950 → "1 KB", 4_200_000 → "4.2 MB". */
export function fileSize(bytes: number): string {
  return bytes >= 1e6 ? `${(bytes / 1e6).toFixed(1)} MB` : `${Math.max(1, Math.round(bytes / 1e3))} KB`;
}

/** The line under the name: its version, its size and what it needs. */
export function abilityState(a: AbilityView): string {
  const parts: string[] = [];
  if (a.installed !== null) {
    parts.push(`Version ${a.installed} on this device`);
    if (a.offered !== null) {
      parts.push(a.offered === a.installed ? "Corrected files available" : `Version ${a.offered} available`);
    }
  }
  if (a.offered !== null) parts.push(`${fileSize(a.size)} download`);
  if (a.device !== "any") parts.push(a.device === "mac" ? "Mac only" : "Computers only");
  if (a.memory_gb > 0) parts.push(`Needs ${a.memory_gb} GB of memory`);
  if (a.deep) parts.push("Needs a model with deep work");
  return parts.join(" · ");
}

export type AbilityAction = "download_ability" | "cancel_ability" | "remove_ability";

/** The buttons of its card, in order. */
export function abilityChoices(a: AbilityView): { label: string; action: AbilityAction }[] {
  if (a.downloading) return [{ label: "Stop", action: "cancel_ability" }];
  const choices: { label: string; action: AbilityAction }[] = [];
  // What cannot run here is not worth a download, but damaged files and a permission taken
  // back are mended by one.
  if (a.offered !== null && (a.problem === null || a.installed !== null || a.damaged)) {
    const label = a.error !== null ? "Try again"
      : a.bytes > 0 && a.bytes < a.size ? "Resume"
      : a.installed === null ? "Download"
      : a.added.length > 0 ? "Allow and update" : "Update";
    choices.push({ label, action: "download_ability" });
  }
  if (a.installed !== null || a.damaged) choices.push({ label: "Remove", action: "remove_ability" });
  else if (a.bytes > 0) choices.push({ label: "Discard download", action: "remove_ability" });
  return choices;
}

/** How far a download is. */
export function abilityProgress(a: AbilityView): string {
  const far = `${fileSize(a.bytes)} of ${fileSize(a.size)}`;
  return a.waiting ? `Waiting for Wi-Fi · ${far}. Enable mobile data in Models to resume.` : `Downloading · ${far}`;
}

/** What the composer offers: every ability that works now, and why one does not go yet. */
export function abilityOptions(list: AbilityView[], deepOffered: boolean): { id: string; text: string; disabled: boolean }[] {
  return list.filter((a) => a.usable).map((a) => {
    const disabled = a.deep && !deepOffered;
    return { id: a.id, text: disabled ? `${a.name} (needs a model with deep work)` : a.name, disabled };
  });
}

/** Whether it works on a folder the user chooses. */
export const usesFolder = (a: AbilityView | undefined): boolean => a?.permissions.some((p) => p.startsWith("workspace.")) ?? false;

/** The chat's row for a use of an ability, from the host's record of it. */
export function abilityUse(argumentsJson: string): string {
  try {
    const { name, version } = JSON.parse(argumentsJson) as { name?: unknown; version?: unknown };
    if (typeof name === "string" && typeof version === "number") return `Used ${name}, version ${version}.`;
  } catch { /* An unreadable record still shows that one was used. */ }
  return "Used an ability.";
}

/** PR3's record as the chat shows it, without the name of a tool the user never sees. */
export const recordWords = (record: string): string => record.replace(/\brun_check\b/g, "the project’s check");

/** Whether PR3's record says that an ability's work did not pass its check. */
export const unchecked = (record: string): boolean => /(?:^| · )(?:Not checked: |Checked: \S+ failed)/.test(record);
