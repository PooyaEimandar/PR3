// Shared by both frontends and the offline worker. No DOM dependencies.
export type PhotoCell = { text: string; x: number; y: number; width: number; height: number };
export type Grid = PhotoCell[][];
export type PhotoRow = { photo: number; cells: string[] };
export type Pixels = { gray: Uint8Array; width: number; height: number };

export interface WorkbookAnswer {
  sheet: string;
  sheets: string[];
  row_count: number;
  columns: string[];
  title: string;
  summary: string;
  headers: string[];
  rows: string[][];
  notes: string[];
  metric: string | null;
  chart: number | null;
  reply?: string;
  model_required?: boolean;
  edits?: Edit[];
  unchanged?: string[];
}
export type Edit = { sheet: string; cell: string; before: string; value: string; formula?: boolean };
export type Exchange = { question: string; answer: string };
export type Question = { question: string; sheet: string | null; metric: string | null; history: Exchange[] };
