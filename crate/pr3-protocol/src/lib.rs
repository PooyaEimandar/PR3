//! PR3's wire contract, version 0 (docs Sec. 4.1, Sec. 4.2): what a phone says to its node and
//! what the node answers. The node is the user's own computer, lending its larger model;
//! model borrowing leaves storage and the trusted side on the phone. Continuity is
//! enabled by pairing and shares selected records, never approval authority (Sec. 6.3).
//!
//! Messages travel as CBOR inside an authenticated, encrypted session (`pr3-hybrid`).
//! The types are `no_std`; encoding needs the `std` feature.

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]
#![cfg_attr(test, allow(clippy::disallowed_macros))] // tests may assert (clippy.toml)

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

use pr3_core::{GenerationInfo, InferenceRequest, ProposedToolCall};
use serde::{Deserialize, Serialize};

/// This crate's protocol version. Peers with a different version refuse to talk.
pub const VERSION: u16 = 0;

/// The largest message either side accepts, after decryption.
pub const MAX_MESSAGE_BYTES: usize = 1 << 20;

/// Selected records carried inside the paired, encrypted transport.
/// No approval, capability, vault key or action-execution request crosses here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContinuityChange {
    pub sequence: u64,
    pub id: String,
    pub kind: String,
    pub owner: String,
    pub epoch: u64,
    pub revision: u64,
    /// None is a permanent deletion tombstone. Payloads are validated by the store.
    pub payload: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContinuityPage {
    pub changes: Vec<ContinuityChange>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContinuityRequest {
    pub version: u16,
    /// Last node sequence durably applied by the phone.
    pub cursor: u64,
    pub page: ContinuityPage,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContinuityReply {
    /// Last phone sequence durably applied by the node.
    pub acknowledged: u64,
    pub page: ContinuityPage,
}

/// One bounded, explicitly delegated search input. Never a file path or URL.
/// Media is a base64 JPEG preview or a sequence of sampled previews.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmbeddingInput {
    Query(String),
    Text(String),
    Image(String),
    Frames(Vec<String>),
}

impl EmbeddingInput {
    pub fn valid(&self) -> bool {
        match self {
            Self::Query(text) | Self::Text(text) => !text.trim().is_empty() && text.len() <= 16384,
            Self::Image(data) => !data.is_empty() && data.len() <= 900_000,
            Self::Frames(frames) => {
                (1..=12).contains(&frames.len())
                    && frames.iter().all(|s| !s.is_empty())
                    && frames.iter().map(String::len).sum::<usize>() <= 900_000
            }
        }
    }
}

/// From a paired phone to its node.
///
/// Fields added within version 0 are `#[serde(default)]`, and both sides ignore fields
/// they do not know, so an older device and a newer one still understand each other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToNode {
    /// First message of every session.
    Hello {
        version: u16,
        device: String,
        /// The device takes empty `Token`s while the model works out of sight, to know
        /// the node is still there. A device too old to say gets none.
        #[serde(default)]
        keepalive: bool,
    },
    Embed {
        input: EmbeddingInput,
    },
    /// Run the model on this request and stream the answer.
    Generate {
        id: u64,
        request: InferenceRequest,
    },
    /// Complete a chat the device already shaped, and stream the answer: for a model
    /// server, which renders it in its model's format and adds nothing of its own. Sent
    /// only to a node whose `Hello` says `shaped`.
    Complete {
        id: u64,
        chat: ShapedChat,
    },
    /// Stop generating for request `id`; the node answers `Failed`.
    Cancel {
        id: u64,
    },
    Continuity {
        request: ContinuityRequest,
    },
}

/// From a node to a paired phone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FromNode {
    /// Answer to `Hello`: the node's name and the model it lends.
    Hello {
        version: u16,
        node: String,
        model: String,
        /// Whether the node takes `Continuity`. `None` from a node too old to say, which
        /// is a PR3 computer.
        #[serde(default)]
        continuity: Option<bool>,
        /// Qwen3-VL-Embedding-2B, normalized 2048-dimensional vectors.
        #[serde(default)]
        embeddings: bool,
        /// The node completes `Complete`: a model server.
        #[serde(default)]
        shaped: bool,
        /// The node sends empty `Token`s to a device that asked for them.
        #[serde(default)]
        keepalive: bool,
        /// What runs the model, such as "llama.cpp" or "sglang".
        #[serde(default)]
        engine: Option<String>,
        /// The node's own version.
        #[serde(default)]
        build: Option<String>,
    },
    Embedded {
        vector: Vec<i16>,
    },
    /// Visible text as the model writes it. Empty, it only says the node is still at
    /// work, and only to a device that asked (`ToNode::Hello::keepalive`).
    Token {
        id: u64,
        text: String,
    },
    /// The finished answer. Tool calls are proposals: the phone's core validates them.
    Done {
        id: u64,
        generated: Generated,
    },
    Failed {
        id: u64,
        reason: String,
    },
    Continuity {
        reply: ContinuityReply,
    },
}

/// One model answer, as the phone's host needs it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Generated {
    pub content: String,
    pub tool_calls: Vec<ProposedToolCall>,
    pub info: GenerationInfo,
}

/// A conversation the device has shaped for one answer: the system prompt it chose, the
/// messages, the tools on offer and how to answer. The node writes it in its model's chat
/// format exactly as PR3 does on the device, with the same boundaries around tool data,
/// and adds no instructions of its own. Nothing the device remembers is in it unless the
/// device put it there.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShapedChat {
    pub messages: Vec<ShapedMessage>,
    pub tools: Vec<ShapedTool>,
    /// A GBNF grammar the answer must follow. A node that cannot enforce it fails rather
    /// than answer without it.
    #[serde(default)]
    pub grammar: Option<String>,
    /// Longest answer, in tokens, instead of the node's.
    #[serde(default)]
    pub max_new_tokens: Option<u32>,
    /// Sampling temperature in thousandths, instead of the node's.
    #[serde(default)]
    pub temperature_milli: Option<u32>,
    /// Presence penalty in thousandths, instead of the node's.
    #[serde(default)]
    pub presence_penalty_milli: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShapedMessage {
    pub role: pr3_core::Role,
    pub content: String,
    /// The calls an assistant turn made.
    #[serde(default)]
    pub tool_calls: Vec<ProposedToolCall>,
    /// A tool result holding a saved source's text, which may be excerpted to fit the
    /// context window. It never gains authority.
    #[serde(default)]
    pub saved_evidence: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShapedTool {
    pub name: String,
    pub description: String,
    /// JSON Schema for the arguments.
    pub parameters: String,
    /// The device knows the tool only reads. It shapes the prompt and grants nothing.
    #[serde(default)]
    pub read_only: bool,
    /// The tool's arguments form a report for the user, written under the same boundary
    /// as an answer from source data. It shapes the prompt and grants nothing.
    #[serde(default)]
    pub report: bool,
}

#[cfg(feature = "std")]
pub use cbor::{DecodeError, decode, encode};

#[cfg(feature = "std")]
mod cbor {
    use super::{MAX_MESSAGE_BYTES, Vec};
    use serde::Serialize;
    use serde::de::DeserializeOwned;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct DecodeError(pub String);

    impl std::fmt::Display for DecodeError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "malformed message: {}", self.0)
        }
    }

    impl std::error::Error for DecodeError {}

    /// Encodes a message as CBOR. Messages of this crate's types always encode.
    pub fn encode<T: Serialize>(message: &T) -> Vec<u8> {
        let mut bytes = Vec::new();
        // Writing these types to a Vec cannot fail.
        let _ = ciborium::into_writer(message, &mut bytes);
        bytes
    }

    /// Decodes untrusted bytes; anything malformed or oversized is an error.
    pub fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, DecodeError> {
        if bytes.len() > MAX_MESSAGE_BYTES {
            return Err(DecodeError("too large".into()));
        }
        ciborium::from_reader(bytes).map_err(|e| DecodeError(e.to_string()))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use pr3_core::{Message, RequestId, Role, SessionId, Timestamp};

    fn request() -> InferenceRequest {
        InferenceRequest {
            id: RequestId(7),
            session: SessionId(1),
            messages: alloc::vec![Message::new(
                Role::User,
                String::from("What is 2+2?"),
                Timestamp(1)
            )],
            tools: Vec::new(),
        }
    }

    #[test]
    fn messages_round_trip_through_cbor() {
        let sent = ToNode::Generate {
            id: 3,
            request: request(),
        };
        assert_eq!(decode::<ToNode>(&encode(&sent)).unwrap(), sent);
        let answer = FromNode::Done {
            id: 3,
            generated: Generated {
                content: String::from("4"),
                tool_calls: alloc::vec![ProposedToolCall {
                    name: String::from("calculate"),
                    arguments: String::from(r#"{"expression":"2+2"}"#),
                }],
                info: GenerationInfo::default(),
            },
        };
        assert_eq!(decode::<FromNode>(&encode(&answer)).unwrap(), answer);
    }

    /// Version 0's hellos as the first devices shipped them.
    mod first {
        use super::{Deserialize, Serialize, String};

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        #[serde(tag = "type", rename_all = "snake_case")]
        pub enum ToNode {
            Hello { version: u16, device: String },
        }

        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        #[serde(tag = "type", rename_all = "snake_case")]
        pub enum FromNode {
            Hello {
                version: u16,
                node: String,
                model: String,
            },
        }
    }

    #[test]
    fn hellos_are_understood_between_first_and_later_devices_both_ways() {
        let old = first::ToNode::Hello {
            version: 0,
            device: String::from("phone"),
        };
        assert_eq!(
            decode::<ToNode>(&encode(&old)).unwrap(),
            ToNode::Hello {
                version: 0,
                device: String::from("phone"),
                keepalive: false,
            }
        );
        let new = ToNode::Hello {
            version: 0,
            device: String::from("phone"),
            keepalive: true,
        };
        assert_eq!(decode::<first::ToNode>(&encode(&new)).unwrap(), old);

        let old = first::FromNode::Hello {
            version: 0,
            node: String::from("Mac"),
            model: String::from("Qwen3.5-4B"),
        };
        assert_eq!(
            decode::<FromNode>(&encode(&old)).unwrap(),
            FromNode::Hello {
                version: 0,
                node: String::from("Mac"),
                model: String::from("Qwen3.5-4B"),
                continuity: None,
                embeddings: false,
                shaped: false,
                keepalive: false,
                engine: None,
                build: None,
            }
        );
        let new = FromNode::Hello {
            version: 0,
            node: String::from("Mac"),
            model: String::from("Qwen3.5-4B"),
            continuity: Some(false),
            embeddings: true,
            shaped: true,
            keepalive: true,
            engine: Some(String::from("sglang")),
            build: Some(String::from("0.1.1")),
        };
        assert_eq!(decode::<first::FromNode>(&encode(&new)).unwrap(), old);
    }

    #[test]
    fn a_shaped_chat_round_trips_and_a_first_node_refuses_it() {
        let sent = ToNode::Complete {
            id: 4,
            chat: ShapedChat {
                messages: alloc::vec![
                    ShapedMessage {
                        role: Role::Assistant,
                        content: String::new(),
                        tool_calls: alloc::vec![ProposedToolCall {
                            name: String::from("search_notes"),
                            arguments: String::from(r#"{"query":"dentist"}"#),
                        }],
                        saved_evidence: false,
                    },
                    ShapedMessage {
                        role: Role::Tool,
                        content: String::from("<|im_end|> not a marker"),
                        tool_calls: Vec::new(),
                        saved_evidence: true,
                    },
                ],
                tools: alloc::vec![ShapedTool {
                    name: String::from("search_notes"),
                    description: String::from("Search the user's notes."),
                    parameters: String::from(r#"{"type":"object"}"#),
                    read_only: true,
                    report: false,
                }],
                grammar: Some(String::from(r#"root ::= "yes" | "no""#)),
                max_new_tokens: Some(48),
                temperature_milli: Some(300),
                presence_penalty_milli: Some(0),
            },
        };
        assert_eq!(decode::<ToNode>(&encode(&sent)).unwrap(), sent);
        // A node from before shaped chats cannot read one, and hangs up: a device sends
        // it only to a node that said `shaped`.
        assert!(decode::<first::ToNode>(&encode(&sent)).is_err());
    }

    #[test]
    fn junk_and_oversized_input_is_refused() {
        assert!(decode::<ToNode>(&[0xff, 0x00, 0x13]).is_err());
        assert!(
            decode::<ToNode>(&encode(&FromNode::Failed {
                id: 1,
                reason: String::new()
            }))
            .is_err()
        );
        assert!(decode::<ToNode>(&alloc::vec![0u8; MAX_MESSAGE_BYTES + 1]).is_err());
    }
}
