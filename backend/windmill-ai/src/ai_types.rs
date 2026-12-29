//! Shared AI types used across all providers.
//!
//! This module contains common types for OpenAI-compatible message formats
//! that are used by all AI providers, not just Bedrock.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use windmill_common::flow_status::AgentAction;
use windmill_types::s3::S3Object;

// ============================================================================
// Shared Types for OpenAI-compatible message format
// ============================================================================

/// URL citation annotation for web search results
#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct UrlCitation {
    pub start_index: usize,
    pub end_index: usize,
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentPart {
    Text {
        text: String,
    },
    #[serde(rename = "image_url")]
    ImageUrl {
        image_url: ImageUrlData,
    },
    /// File content block for OpenAI Chat Completions format (PDFs, etc.)
    #[serde(rename = "file")]
    File {
        file: FileData,
    },
    #[serde(rename = "s3_object")]
    S3Object {
        s3_object: S3Object,
    },
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ImageUrlData {
    pub url: String, // data:image/png;base64,... or https://...
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FileData {
    pub filename: String,
    pub file_data: String, // data:application/pdf;base64,...
}

/// Check if a MIME type represents a document (as opposed to an image).
pub fn is_document_mime(mime_type: &str) -> bool {
    matches!(
        mime_type,
        "application/pdf"
            | "text/csv"
            | "text/html"
            | "text/plain"
            | "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
    )
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(untagged)]
pub enum OpenAIContent {
    Text(String),
    Parts(Vec<ContentPart>),
}

#[derive(Serialize, Clone, Debug)]
pub struct ToolDefFunction {
    pub name: String,
    pub description: Option<String>,
    pub parameters: Box<RawValue>,
}

#[derive(Serialize, Clone, Debug)]
pub struct ToolDef {
    pub r#type: String,
    pub function: ToolDefFunction,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct OpenAIFunction {
    pub name: String,
    pub arguments: String,
}

/// Google-specific extra content for thought signatures (Gemini 3 Pro / 2.5)
#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct GoogleExtraContent {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thought_signature: Option<String>,
}

/// Bedrock-specific extra content carrying the Claude reasoning block emitted
/// in the same assistant turn as a tool call. Anthropic requires reasoning
/// blocks (text + signature, unmodified) to be replayed before `toolUse` when
/// thinking is enabled, so the proxy round-trips them through the
/// OpenAI-shaped tool call.
#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct BedrockExtraContent {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    /// Base64 of a redacted (encrypted) reasoning block, when the provider
    /// returned one instead of readable text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redacted_content: Option<String>,
}

/// Native-Anthropic reasoning block emitted in the same assistant turn as a
/// tool call. Like Bedrock, Anthropic requires the thinking block (text +
/// unmodified signature, or redacted bytes) to precede `tool_use` on replay when
/// thinking is enabled, so it is round-tripped through the OpenAI-shaped tool call.
#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct AnthropicExtraContent {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    /// Base64 `data` of a redacted (encrypted) thinking block, when the provider
    /// returned one instead of readable text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redacted_thinking: Option<String>,
}

/// Extra content for provider-specific metadata (e.g., Google thought signatures)
#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct ExtraContent {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub google: Option<GoogleExtraContent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bedrock: Option<BedrockExtraContent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anthropic: Option<AnthropicExtraContent>,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct OpenAIToolCall {
    pub id: String,
    pub function: OpenAIFunction,
    pub r#type: String,
    /// Extra content for provider-specific metadata (e.g., Google Gemini thought signatures)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extra_content: Option<ExtraContent>,
}

/// OpenAI-compatible message format used across all AI providers.
///
/// The `agent_action` field is used by the worker for flow-specific tracking
/// and is never serialized to JSON (skip_serializing, default).
#[derive(Deserialize, Serialize, Clone, Default, Debug)]
pub struct OpenAIMessage {
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<OpenAIContent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<OpenAIToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// Worker-specific field for tracking agent actions in flows.
    /// Never serialized; defaults to None when deserializing.
    #[serde(skip_serializing, default)]
    pub agent_action: Option<AgentAction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub annotations: Option<Vec<UrlCitation>>,
}

/// The agent loop stores a reply's text and its tool calls as two messages, with the thinking on
/// the tool calls. Claude produced `thinking, text, tool_use`, and refuses thinking that comes
/// after content it did not follow, so the pair has to be sent as the one message it was.
pub fn rejoin_split_replies(messages: &[OpenAIMessage]) -> Vec<Cow<'_, OpenAIMessage>> {
    let mut joined: Vec<Cow<'_, OpenAIMessage>> = Vec::with_capacity(messages.len());
    for message in messages {
        let has_thinking = message.role == "assistant"
            && message.content.is_none()
            && message.tool_calls.iter().flatten().any(|call| {
                call.extra_content
                    .as_ref()
                    .is_some_and(|e| e.anthropic.is_some() || e.bedrock.is_some())
            });
        match joined.last_mut() {
            Some(text) if has_thinking && text.role == "assistant" && text.tool_calls.is_none() => {
                text.to_mut().tool_calls = message.tool_calls.clone();
            }
            _ => joined.push(Cow::Borrowed(message)),
        }
    }
    joined
}

// ============================================================================
// Model pricing
// ============================================================================

/// Far above any real per-million-token rate, so a value beyond it is a unit
/// mistake rather than a price. The floor matters more: a negative rate would make
/// spend subtract, and NaN/infinity would poison every total derived from it.
pub const MAX_MODEL_RATE: f64 = 1000.0;

/// Bound the `model_pricing` map of an AI config that is only available untyped —
/// the instance config is stored through the generic global-settings endpoint,
/// which never deserializes it into `AIConfig`, so the typed check on the
/// workspace path does not cover it.
pub fn validate_model_pricing_json(ai_config: &serde_json::Value) -> Result<(), String> {
    // The container itself has to be checked too: a non-object `ai_config` persists
    // here and then fails to deserialize as `AIConfig`, which drops the whole
    // instance config back to its default for every workspace inheriting it.
    if !ai_config.is_null() && !ai_config.is_object() {
        return Err("ai_config must be an object".to_string());
    }
    let pricing = match ai_config.get("model_pricing") {
        None | Some(serde_json::Value::Null) => return Ok(()),
        // A present-but-wrong shape must be rejected, not skipped: it would persist
        // and then fail to deserialize as `AIConfig`, which silently drops the whole
        // instance config back to its default for every workspace inheriting it.
        Some(v) => v
            .as_object()
            .ok_or_else(|| "model_pricing must be an object".to_string())?,
    };
    for (key, price) in pricing {
        let Some(price) = price.as_object() else {
            return Err(format!("Price override for {} is not an object", key));
        };
        for field in ["input", "output", "cache_read", "cache_write"] {
            let Some(rate) = price.get(field) else {
                continue;
            };
            let rate = rate
                .as_f64()
                .filter(|r| r.is_finite() && *r >= 0.0 && *r <= MAX_MODEL_RATE);
            if rate.is_none() {
                return Err(format!(
                    "Price override for {}: {} must be between 0 and {}",
                    key, field, MAX_MODEL_RATE
                ));
            }
        }
        for required in ["input", "output"] {
            if !price.contains_key(required) {
                return Err(format!(
                    "Price override for {} is missing {}",
                    key, required
                ));
            }
        }
    }
    Ok(())
}

// ============================================================================
// Per-model token maps
// ============================================================================

/// One `provider:model` -> tokens map of the AI config, with the bounds the API
/// documents for it. Both maps are validated the same way, so the bounds live here
/// rather than at each call site.
pub struct TokenMap {
    pub field: &'static str,
    pub label: &'static str,
    pub min: i64,
    pub max: i64,
}

/// The chat compacts its history as it nears the window, so a value below any real
/// model's window would compact every turn; the ceiling is far above any shipped
/// model and only catches typos.
pub const CONTEXT_WINDOWS: TokenMap = TokenMap {
    field: "context_window_per_model",
    label: "Context window",
    min: 1024,
    max: 10_000_000,
};

/// The completion cap the chat asks the provider for.
pub const OUTPUT_LIMITS: TokenMap =
    TokenMap { field: "max_tokens_per_model", label: "Output limit", min: 1, max: 2_000_000 };

pub const TOKEN_MAPS: [TokenMap; 2] = [CONTEXT_WINDOWS, OUTPUT_LIMITS];

pub fn validate_token_limit(map: &TokenMap, key: &str, tokens: i64) -> Result<(), String> {
    if (map.min..=map.max).contains(&tokens) {
        Ok(())
    } else {
        Err(format!(
            "{} for {} must be between {} and {} tokens",
            map.label, key, map.min, map.max
        ))
    }
}

/// Bound these maps in the untyped instance AI config, for the reason given on
/// `validate_model_pricing_json`.
pub fn validate_token_maps_json(ai_config: &serde_json::Value) -> Result<(), String> {
    for map in TOKEN_MAPS.iter() {
        let entries = match ai_config.get(map.field) {
            None | Some(serde_json::Value::Null) => continue,
            Some(v) => v
                .as_object()
                .ok_or_else(|| format!("{} must be an object", map.field))?,
        };
        for (key, tokens) in entries {
            let tokens = tokens
                .as_i64()
                .ok_or_else(|| format!("{} for {} must be an integer", map.label, key))?;
            validate_token_limit(map, key, tokens)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn instance_token_maps_are_bounded_integers() {
        assert!(validate_token_maps_json(&json!({})).is_ok());
        for map in TOKEN_MAPS.iter() {
            let entry = |value| json!({ map.field: { "customai:m": value } });
            assert!(validate_token_maps_json(&entry(json!(map.min))).is_ok());
            assert!(validate_token_maps_json(&entry(json!(map.max))).is_ok());
            for bad in [
                json!(map.min - 1),
                json!(map.max + 1),
                json!(4096.5),
                json!("4096"),
            ] {
                assert!(validate_token_maps_json(&entry(bad)).is_err());
            }
            assert!(validate_token_maps_json(&json!({ map.field: [4096] })).is_err());
        }
    }
}
