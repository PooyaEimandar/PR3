// JSON exchanged with BrowserCore. The core validates tool arguments before
// returning a call or proposal. Only display actions reach the renderer.
export interface ToolSpec {
    name: string;
    description: string;
    parameters: string;
    requires_confirmation?: boolean;
    untrusted_output?: boolean;
}
interface Proposal { name: string; arguments: string }
interface Call extends Proposal { id: string }
interface Message {
    role: "user" | "assistant" | "system" | "tool" | "context";
    content: string;
    tool_calls?: Call[];
    tool_call_id?: string;
}
export interface Inference {
    type: "infer";
    id: number;
    messages: Message[];
    tools: ToolSpec[];
}
interface Generation {
    model: string;
    engine: string;
    prompt_tokens: number;
    completion_tokens: number;
    /** The answer reached its length limit before the model ended it. */
    truncated?: boolean;
}
export interface Answer { content: string; tool_calls: Proposal[]; info: Generation }
export interface Hit { title: string; url: string; excerpt: string }
export type Search = (message: string, signal: AbortSignal) => Promise<Hit[]>;
interface Evidence { hits: Hit[]; format: (hits: Hit[]) => string }
export interface ChatModel {
    validateInput?(text: string, tools: ToolSpec[]): Promise<void>;
    routeSearch(text: string, signal: AbortSignal): Promise<{ search: boolean; info: Generation }>;
    infer(request: Inference, signal: AbortSignal, evidence?: Evidence): Promise<Answer>;
}
export interface WorkbookPrompt { system: string; evidence: string[]; question: string }
export interface LocalModel extends ChatModel {
    name: string;
    digest: string | null;
    close(): Promise<void>;
    fileReply(kind: "Workbook" | "PDF", prompt: WorkbookPrompt, signal: AbortSignal): Promise<string>;
}
type Display =
    | { type: "reply"; content: string }
    | { type: "failed"; reason: string; model_required?: boolean }
    | { type: "trace"; steps: unknown[]; total_tokens: number };
export type Action = Display | Inference | (Call & { type: "call_tool" | "propose" });
export type View = Display
    | { type: "held"; name: string; args: { note?: string } }
    | { type: "searching" }
    | { type: "cut" }
    | { type: "sources"; hits: Hit[] };
export type Input =
    | { type: "utterance"; session: number; content: string; notes: string[] }
    | { type: "abort"; session: number; reason: string }
    | { type: "tool_outcome"; call_id: string; output: string; success: boolean; sources: string[] }
    | { type: "model_failed"; request: number; reason: string }
    | (Answer & { type: "model_output"; request: number });

export function messageOf(error: unknown): string {
    return error instanceof Error ? error.message : String(error);
}
