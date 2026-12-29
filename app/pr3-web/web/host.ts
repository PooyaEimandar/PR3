import initCore, { BrowserCore } from "./core/pr3_web.js";
import { coreModule } from "./core-module.ts";
import { runWasmTool } from "./tools/index.js";
import {
    messageOf, type Action, type Answer, type ChatModel, type Hit, type Inference,
    type Input, type Search, type ToolSpec, type View,
} from "./contracts.ts";

const specs: ToolSpec[] = [
    { name: "calculate", description: "Evaluate an arithmetic expression.",
        field: "expression", requires_confirmation: false },
    { name: "share_note", description: "Preview a note for sharing. This browser can only show the proposal.",
        field: "note", requires_confirmation: true },
].map(({ field, ...spec }) => ({ ...spec, parameters: JSON.stringify({
    type: "object", properties: { [field]: { type: "string" } }, required: [field],
    additionalProperties: false,
}) }));
specs.push({ name: "search_web", description: "Search the current user message for public information.",
    parameters: JSON.stringify({ type: "object", properties: {}, additionalProperties: false }),
    untrusted_output: true });

export async function openSession() {
    await initCore({ module_or_path: coreModule });
    return new BrowserCore(JSON.stringify(specs));
}

function demoResponse(request: Inference): Answer {
    const last = request.messages.findLast(message => message.role !== "system");
    let content = "Load a model in Settings → Models to chat and search the web.";
    let tool_calls: Answer["tool_calls"] = [];
    if (last?.role === "tool") {
        content = "Sharing requires approval on your native PR3 device. The note stayed in this tab.";
    } else if (last?.role === "user") {
        const match = /^preview sharing:\s*(.+)$/is.exec(last.content);
        if (match) {
            content = "";
            tool_calls = [{ name: "share_note", arguments: JSON.stringify({ note: match[1] }) }];
        }
    }
    return { content, tool_calls, info: { model: "No model loaded", engine: "scripted", prompt_tokens: 0, completion_tokens: 0 } };
}

function formatPassages(hits: Hit[]) {
    return hits.map((hit, i) => "[" + (i + 1) + "] " + hit.title + "\n" + hit.excerpt).join("\n\n");
}

/** Drive each correlated action through the core, including tool errors and cancellation. */
export async function runTurn(core: BrowserCore, text: string, model: ChatModel | null, signal: AbortSignal,
    show: (action: View) => void, search: Search | null = null) {
    const step = (input: Input): Action[] => JSON.parse(core.step(JSON.stringify({ ...input, at: Date.now() })));
    // Validate the current question before the core adds it to conversation history.
    await model?.validateInput?.(text, specs.filter(spec => spec.name !== "search_web"));
    signal.throwIfAborted();
    const arithmetic = /^[\d\s.eE+\-*/×÷%^()]+$/u.test(text) && /\d/.test(text);
    const actions: Action[] = !model && arithmetic
        ? JSON.parse(core.calculate(text, BigInt(Date.now())))
        : step({ type: "utterance", session: 1, content: text, notes: [] });
    let routePending = !!search;
    let authorizedSearch = false, searched = false, searchError = "";
    let evidence;
    let truncated = false;
    try {
        while (actions.length) {
            signal.throwIfAborted();
            const action = actions.shift()!;
            if (action.type === "infer") {
                let input: Input;
                try {
                    if (searchError) throw Error(searchError);
                    let routing;
                    if (routePending && model) {
                        routePending = false;
                        routing = /^research online:\s*\S/i.test(text)
                            ? { search: true, info: { model: "Research online", engine: "command", prompt_tokens: 0, completion_tokens: 0 } }
                            : await model.routeSearch(text, signal);
                        authorizedSearch = routing.search;
                    }
                    // Ordinary inference cannot send chat history to search. Only
                    // the current message's local routing decision can issue this call.
                    action.tools = searched ? [] : action.tools.filter(tool => tool.name !== "search_web");
                    const answer = routing?.search
                        ? { content: "", tool_calls: [{ name: "search_web", arguments: "{}" }], info: routing.info }
                        : model ? await model.infer(action, signal, evidence) : demoResponse(action);
                    if (routing && !routing.search) {
                        answer.info.prompt_tokens += routing.info.prompt_tokens;
                        answer.info.completion_tokens += routing.info.completion_tokens;
                    }
                    if (evidence) {
                        show({ type: "sources", hits: evidence.hits });
                        evidence = undefined;
                    }
                    if (searched && answer.tool_calls.length) throw Error("The model did not return a source-based answer.");
                    truncated = !!answer.info.truncated && !answer.tool_calls.length;
                    input = { type: "model_output", request: action.id, ...answer };
                } catch (error) {
                    signal.throwIfAborted();
                    input = { type: "model_failed", request: action.id, reason: messageOf(error) };
                }
                signal.throwIfAborted();
                actions.push(...step(input));
            } else if (action.type === "call_tool" || action.type === "propose") {
                const args: { note?: string; expression?: string } = JSON.parse(action.arguments);
                let success = false;
                let output;
                let sources: string[] = [];
                if (action.name === "search_web") {
                    try {
                        if (!search || !authorizedSearch || searched) throw Error("Web search was not authorized for this turn.");
                        searched = true;
                        show({ type: "searching" });
                        const hits = await search(text, signal);
                        sources = hits.map(hit => hit.url);
                        output = formatPassages(hits);
                        evidence = { hits, format: formatPassages };
                        success = true;
                    } catch (error) {
                        signal.throwIfAborted();
                        searchError = "Web search failed. " + messageOf(error);
                        output = searchError;
                    }
                } else if (action.type === "propose") {
                    show({ type: "held", name: action.name, args });
                    output = "Requires native approval. Nothing was shared.";
                } else {
                    try {
                        output = await runWasmTool(action.name, args, { signal });
                        success = true;
                    } catch (error) {
                        signal.throwIfAborted();
                        output = messageOf(error);
                    }
                }
                signal.throwIfAborted();
                actions.push(...step({ type: "tool_outcome", call_id: action.id, success, output, sources }));
            } else if (action.type === "reply" || action.type === "failed" || action.type === "trace") {
                show(action);
                if (action.type === "reply" && truncated) show({ type: "cut" });
            }
        }
    } catch (error) {
        for (const action of step({ type: "abort", session: 1,
            reason: signal.aborted ? "Turn stopped." : messageOf(error) })) {
            if (action.type === "failed" || action.type === "trace" || action.type === "reply") show(action);
        }
    }
}
