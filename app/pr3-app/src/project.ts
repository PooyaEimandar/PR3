// The folder an ability works on (docs RFC-004, Sec. 5): what the chat says about it. PR3
// changes only its own copy; the user reads the changes here and applies or discards them.

/** project.rs's View. */
export interface ProjectView {
  id: string;
  name: string;
  path: string;
  /** Files that differ from the user's folder. */
  changed: number;
  can_undo: boolean;
  /** What PR3 did not copy, with the reason. */
  left_out: string[];
}

export interface DiffLine { mark: "same" | "removed" | "added"; text: string }
export interface Hunk { old: number; new: number; lines: DiffLine[] }

/** pr3-workspace's Change. */
export interface Change {
  path: string;
  kind: "added" | "changed" | "removed";
  added: number;
  removed: number;
  /** An existing test. */
  test: boolean;
  /** Null for a file that is not text. */
  hunks: Hunk[] | null;
  cut: boolean;
}

const count = (n: number, one: string): string => `${n} ${n === 1 ? one : `${one}s`}`;

/** The line under the card's title. */
export function projectState(p: ProjectView): string {
  if (p.changed > 0) return `${count(p.changed, "file")} changed in PR3’s copy. Your folder is as it was until you apply this.`;
  return p.can_undo ? "PR3’s changes are in your folder." : "Nothing is waiting for your review.";
}

/** "+12 −3" for text, nothing for a file that cannot be compared. */
export const changeSize = (c: Change): string => (c.hunks === null ? "" : `+${c.added} −${c.removed}`);

const kinds: Record<Change["kind"], string> = { added: "New", changed: "Changed", removed: "Removed" };
export const changeKind = (c: Change): string => kinds[c.kind];

/** What the user should look at first: a test that was made easier proves nothing. */
export function testWarning(changes: Change[]): string | null {
  const tests = changes.filter((c) => c.test).map((c) => visible(c.path));
  return tests.length ? `PR3 changed existing tests: ${tests.join(", ")}. Check that they still test what you want.` : null;
}

/** Text as it is stored: marks that show nothing, or that turn the order of what follows
    around, could make a change look like another one. The two joiners stay as they are,
    since Persian, Arabic and emoji need them. */
export const visible = (text: string): string => text.replace(
  /[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u00ad\u061c\u180e\u200b\u200e\u200f\u2028-\u202e\u2060-\u206f\ufeff\ufff9-\ufffb]|[\u{e0000}-\u{e007f}]/gu,
  (mark) => `⟨U+${(mark.codePointAt(0) ?? 0).toString(16).toUpperCase().padStart(4, "0")}⟩`,
);

/** A difference as rows with the line number on the side it belongs to. */
export function diffRows(hunk: Hunk): { mark: DiffLine["mark"]; number: number; text: string }[] {
  let { old, new: fresh } = hunk;
  return hunk.lines.map(({ mark, text }) => {
    const number = mark === "removed" ? old : fresh;
    if (mark !== "added") old += 1;
    if (mark !== "removed") fresh += 1;
    return { mark, number, text: visible(text) };
  });
}

/** A use of one of the project tools in words, or null for any other tool. */
export function projectStep(t: { name: string; arguments: string; success: boolean }): string | null {
  let path = "a file", words = "";
  try {
    const given = JSON.parse(t.arguments) as { path?: unknown; text?: unknown };
    if (typeof given?.path === "string") path = given.path;
    if (typeof given?.text === "string") words = given.text;
  } catch { /* An unreadable record still shows what was done. */ }
  const steps = new Map<string, [string, string]>([
    ["list_files", ["Looked through the project", "Could not look through the project"]],
    ["search_files", [`Searched the project for “${words}”`, `Could not search the project for “${words}”`]],
    ["read_file", [`Read ${path}`, `Could not read ${path}`]],
    ["replace_text", [`Changed ${path} in PR3’s copy`, `Could not change ${path}`]],
    ["write_file", [`Wrote ${path} in PR3’s copy`, `Could not write ${path}`]],
    ["delete_file", [`Deleted ${path} from PR3’s copy`, `Could not delete ${path}`]],
    ["run_check", ["Ran the project’s check: it passed", "Ran the project’s check: it did not pass"]],
  ]);
  return steps.get(t.name)?.[t.success ? 0 : 1] ?? null;
}
