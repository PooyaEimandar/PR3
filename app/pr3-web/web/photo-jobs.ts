import type { Edit, Grid, PhotoRow, Pixels, Question, WorkbookAnswer } from "./attachment-types.ts";
import type { WorkbookPrompt } from "./contracts.ts";

export type Payload =
    | { kind: "scan"; image: Pixels }
    | { kind: "save"; rows: PhotoRow[] | string[][]; numbers: boolean; report: boolean }
    | ({ kind: "analyze"; bytes: Uint8Array<ArrayBuffer> } & Question)
    | { kind: "revise"; bytes: Uint8Array<ArrayBuffer>; edits: Edit[] };
export interface Results {
    scan: Grid;
    save: Uint8Array;
    analyze: WorkbookAnswer & { prompt?: WorkbookPrompt };
    revise: Uint8Array;
}
export type Reply = { ready: boolean } | { id: number; error: string } | { id: number; result: Results[keyof Results] };
