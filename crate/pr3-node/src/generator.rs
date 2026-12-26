//! The model the node lends: it completes the chats devices shape, written in PR3's own
//! prompts, with the same answer guard, grammars and output filters as on the devices,
//! and SGLang only writing the tokens.

use std::path::Path;

use pr3_core::{GenerationInfo, InferenceRequest, ProposedToolCall};
use pr3_hybrid::Generator;
use pr3_prompt::{
    AnswerSettings, Budget, Chat, ChatMessage, ChatOutput, EngineError, Output, PromptFormat,
    ToolDef,
};
use pr3_protocol::{Generated, ShapedChat};

use crate::config::{Config, Sampling};
use crate::sglang::{Finish, Request, Sglang};
use crate::tokenizer::{Token, Tokenizer};

/// What the devices show runs the model.
pub const ENGINE: &str = "sglang";

/// How much of the model's window an answer may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub context: u32,
    pub answer: u32,
    pub answer_limit: u32,
    pub thinking: bool,
}

pub struct ServerGenerator {
    model: String,
    format: PromptFormat,
    tokenizer: Tokenizer,
    sglang: Sglang,
    limits: Limits,
    sampling: Sampling,
}

impl ServerGenerator {
    /// The model in `config`: its chat format and tokenizer are read and checked now, so
    /// a model PR3 cannot prompt safely never starts serving.
    pub fn open(config: &Config) -> Result<Self, String> {
        let format = template_format(&config.model.path)?;
        let tokenizer = Tokenizer::open_for(&config.model.path, format)?;
        let sglang = Sglang::new(&config.sglang.url, config.api_key()?, config.stall());
        let limits = Limits {
            context: config.model.context,
            answer: config.model.answer,
            answer_limit: config.model.answer_limit,
            thinking: config.model.thinking,
        };
        Ok(Self::new(
            config.model_name(),
            format,
            tokenizer,
            sglang,
            limits,
            config.sampling,
        ))
    }

    pub fn new(
        model: String,
        format: PromptFormat,
        tokenizer: Tokenizer,
        sglang: Sglang,
        limits: Limits,
        sampling: Sampling,
    ) -> Self {
        Self {
            model,
            format,
            tokenizer,
            sglang,
            limits,
            sampling,
        }
    }

    pub fn format(&self) -> PromptFormat {
        self.format
    }

    pub fn tokenizer(&self) -> &Tokenizer {
        &self.tokenizer
    }

    pub fn sglang(&self) -> &Sglang {
        &self.sglang
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// Answers `chat` as the device's own engine would: through the answer guard when it
    /// holds tool results. `on_text` gets the visible answer, and "" while text is held
    /// back or SGLang is quiet; it ends the answer by returning `false`.
    pub fn answer(
        &self,
        chat: &Chat,
        on_text: &mut dyn FnMut(&str) -> bool,
    ) -> Result<ChatOutput, EngineError> {
        pr3_prompt::answer(
            &chat.messages,
            &chat.tools,
            chat.grammar.as_deref(),
            chat.settings,
            on_text,
            &mut |messages, tools, grammar, settings, emit| {
                self.once(messages, tools, grammar, settings, emit)
            },
        )
    }

    /// One generation: the conversation fitted to the window, rendered and tokenized piece
    /// by piece, and SGLang's tokens read back through PR3's output filters.
    fn once(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDef],
        grammar: Option<&str>,
        settings: AnswerSettings,
        emit: &mut dyn FnMut(&str) -> bool,
    ) -> Result<ChatOutput, EngineError> {
        let limits = self.limits;
        let budget = Budget {
            n_ctx: limits.context,
            max_new_tokens: limits.answer,
            thinking: limits.thinking,
            outline: false,
        };
        let mut failed = None;
        let fitted =
            pr3_prompt::fit(
                self.format,
                messages,
                tools,
                budget,
                &mut |rendered| match self.tokenizer.encode(rendered) {
                    Ok(ids) => {
                        let n = ids.len();
                        (ids, n)
                    }
                    Err(e) => {
                        failed = Some(e);
                        (Vec::new(), limits.context as usize + 1)
                    }
                },
            );
        if let Some(e) = failed {
            return Err(EngineError::Template(e));
        }
        let fitted = fitted?;
        let window: Vec<&ChatMessage> = fitted.window.iter().collect();
        // As on the devices: a report is constrained to the sources it was given, unless
        // the device asked for a grammar of its own.
        let report = pr3_prompt::report_grammar(&window, tools, self.format, limits.thinking);
        let grammar = grammar.or(report.as_deref());
        let prompt = fitted.prompt;
        let prompt_tokens = count(prompt.len());
        let max_new_tokens = settings
            .max_new_tokens
            .unwrap_or(limits.answer)
            .min(limits.answer_limit)
            .min(limits.context.saturating_sub(prompt_tokens));
        let request = Request {
            input_ids: &prompt,
            max_new_tokens,
            temperature: settings.temperature.unwrap_or(self.sampling.temperature),
            top_p: self.sampling.top_p,
            top_k: self.sampling.top_k,
            presence_penalty: settings
                .presence_penalty
                .unwrap_or(self.sampling.presence_penalty),
            stop_token_ids: self.tokenizer.stops(),
            grammar,
        };

        // Token bytes → UTF-8 → hide a leading <think> block → pull out <tool_call>s.
        let mut output = Output::new(self.format, limits.thinking);
        let mut answer = String::new();
        let mut completion_tokens = 0u32;
        let finish = if max_new_tokens == 0 {
            Finish {
                truncated: true,
                ..Finish::default()
            }
        } else {
            self.sglang
                .generate(&request, &mut |ids| {
                    if ids.is_empty() {
                        return emit("");
                    }
                    for &id in ids {
                        // A turn marker or any other stop token ends the answer and
                        // never reaches the text, as on the devices.
                        let Token::Bytes(bytes) = self.tokenizer.token(id) else {
                            return false;
                        };
                        completion_tokens += 1;
                        let visible = output.push(&bytes);
                        answer.push_str(&visible);
                        if !emit(&visible) {
                            return false;
                        }
                    }
                    true
                })
                .map_err(EngineError::Decode)?
        };
        for rest in output.finish() {
            answer.push_str(&rest);
            let _ = emit(&rest);
        }
        let reused = finish.cached_tokens.min(prompt_tokens);
        Ok(ChatOutput {
            text: answer.trim().to_string(),
            tool_calls: output.calls(tools),
            prompt_tokens,
            reused_tokens: reused,
            completion_tokens,
            truncated: finish.truncated,
            inference_passes: 1,
            first_pass_prompt_tokens: prompt_tokens,
            first_pass_reused_tokens: reused,
            prompt_evidence: Vec::new(),
        })
    }
}

impl Generator for ServerGenerator {
    fn model(&self) -> String {
        self.model.clone()
    }

    fn generate(
        &self,
        _request: &InferenceRequest,
        _on_token: &mut dyn FnMut(&str) -> bool,
    ) -> Result<Generated, String> {
        Err("this is a model server: it completes the chats PR3 shapes for it".to_string())
    }

    fn shaped(&self) -> bool {
        true
    }

    fn serves_requests(&self) -> bool {
        false
    }

    fn engine(&self) -> Option<String> {
        Some(ENGINE.to_string())
    }

    fn complete(
        &self,
        chat: &ShapedChat,
        on_token: &mut dyn FnMut(&str) -> bool,
    ) -> Result<Generated, String> {
        let out = self
            .answer(&Chat::from(chat.clone()), on_token)
            .map_err(|e| e.to_string())?;
        Ok(Generated {
            content: out.text,
            tool_calls: out
                .tool_calls
                .into_iter()
                .map(|c| ProposedToolCall {
                    name: c.name,
                    arguments: c.arguments,
                })
                .collect(),
            info: GenerationInfo {
                model: self.model.clone(),
                engine: ENGINE.to_string(),
                prompt_tokens: out.prompt_tokens,
                completion_tokens: out.completion_tokens,
                truncated: out.truncated,
            },
        })
    }
}

/// The model's chat format, from its template: `chat_template.jinja`, or the template in
/// `tokenizer_config.json`.
pub fn template_format(model: &Path) -> Result<PromptFormat, String> {
    let template = match std::fs::read_to_string(model.join("chat_template.jinja")) {
        Ok(template) => template,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let path = model.join("tokenizer_config.json");
            let text = std::fs::read_to_string(&path).map_err(|e| {
                format!(
                    "{}: no chat_template.jinja, and {}: {e}",
                    model.display(),
                    path.display()
                )
            })?;
            config_template(&text).ok_or_else(|| format!("{}: no chat template", path.display()))?
        }
        Err(e) => return Err(format!("chat_template.jinja: {e}")),
    };
    PromptFormat::detect(&template).ok_or_else(|| {
        "this model's chat template is not one PR3 writes prompts for (Qwen3, Qwen3.5, Qwen3.8 and Qwen4)"
            .to_string()
    })
}

/// `chat_template` in `tokenizer_config.json`: a string, or named templates, of which the
/// default.
fn config_template(json: &str) -> Option<String> {
    let config: serde_json::Value = serde_json::from_str(json).ok()?;
    match &config["chat_template"] {
        serde_json::Value::String(template) => Some(template.clone()),
        serde_json::Value::Array(named) => named
            .iter()
            .find(|t| t["name"] == "default")
            .or_else(|| named.first())
            .and_then(|t| t["template"].as_str())
            .map(str::to_string),
        _ => None,
    }
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_template_is_found_in_either_file_and_must_be_qwen() {
        let dir = crate::tests::Temp::new("template");
        assert!(template_format(dir.path()).is_err());
        std::fs::write(
            dir.path().join("tokenizer_config.json"),
            r#"{"chat_template": "<|im_start|>{{ x }}<tool_call>"}"#,
        )
        .unwrap();
        assert_eq!(template_format(dir.path()).unwrap(), PromptFormat::Qwen3);
        std::fs::write(
            dir.path().join("chat_template.jinja"),
            "<|im_start|><function=preserve_thinking",
        )
        .unwrap();
        assert_eq!(
            template_format(dir.path()).unwrap(),
            PromptFormat::Qwen35 {
                preserve_thinking: true
            }
        );
        std::fs::write(dir.path().join("chat_template.jinja"), "[INST] {{ x }}").unwrap();
        assert!(template_format(dir.path()).is_err());
        assert_eq!(
            config_template(
                r#"{"chat_template": [{"name": "tool_use", "template": "a"},
                    {"name": "default", "template": "b"}]}"#
            )
            .as_deref(),
            Some("b")
        );
        assert_eq!(config_template(r#"{"chat_template": 3}"#), None);
    }
}
