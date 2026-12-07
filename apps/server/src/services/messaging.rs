//! Outgoing messages for flow steps and sign-in: email, SMS, WhatsApp and Claude (AI).
//!
//! Credentials come from the environment only, never from flow definitions,
//! so a flow editor cannot exfiltrate or swap them.

use majan_core::sms;
use laravel::http::client;
use laravel::mail::{self, Message};
use laravel::time::ToSpan;
use serde_json::{Value, json};

const MAX_EMAIL_RECIPIENTS: usize = 50;

fn env(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

/// Text of a rendered template value: strings as-is, anything else as JSON.
pub fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn list_of(v: &Value) -> Vec<String> {
    match v {
        Value::Array(items) => items
            .iter()
            .map(text_of)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect(),
        // "a@x.com, b@y.com" is accepted too.
        other => text_of(other)
            .split(',')
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect(),
    }
}

// ---- email -------------------------------------------------------------------

/// Sends a plain-text email through the configured mailer (`MAIL_MAILER`).
/// Addresses are validated by the mailer, which also rejects header injection.
pub async fn send_email(to: &Value, subject: &Value, body: &Value) -> laravel::Result<Value> {
    if let Some(skipped) = super::branches::mute("email") {
        return Ok(skipped);
    }
    let recipients = list_of(to);
    if recipients.is_empty() {
        return Err(laravel::abort_with(422, "`to` needs at least one email address"));
    }
    if recipients.len() > MAX_EMAIL_RECIPIENTS {
        return Err(laravel::abort_with(
            422,
            format!("at most {MAX_EMAIL_RECIPIENTS} recipients per email"),
        ));
    }
    let subject = text_of(subject);
    if subject.trim().is_empty() {
        return Err(laravel::abort_with(422, "`subject` is required"));
    }
    let mut message = Message::new()
        .subject(subject.chars().take(250).collect::<String>())
        .text(text_of(body));
    // The sender chosen in the settings; the mailer's own default otherwise.
    let from = super::settings::mail_from(super::engine::shared()?).await?;
    if let Some(address) = from.address {
        let a = mail::Address::new(address);
        message = message.from(match from.name {
            Some(n) => a.with_name(n),
            None => a,
        });
    }
    mail::to(recipients.clone()).send(message).await?;
    Ok(json!({ "to": recipients }))
}

// ---- SMS ---------------------------------------------------------------------

/// The configured SMS gateway (`SMS_PROVIDER`): the framework's senders
/// (`SMS_SENDER=log|telnyx`) unless a local provider is chosen.
pub fn sms_provider() -> laravel::Result<sms::Provider> {
    sms::Provider::parse(env("SMS_PROVIDER").as_deref()).map_err(crate::http::error::core)
}

/// True when no text message leaves the server (development `log` sender).
pub fn sms_is_logged_only() -> bool {
    matches!(sms_provider(), Ok(sms::Provider::Framework)) && env("SMS_SENDER").is_none_or(|s| s == "log")
}

/// Sends a text message to a normalized phone number (`+9665…`).
/// Unifonic: `UNIFONIC_APP_SID`, `UNIFONIC_SENDER_ID`. Taqnyat: `TAQNYAT_TOKEN`,
/// `TAQNYAT_SENDER`. Both fall back to `SMS_FROM` for the sender name.
pub async fn send_sms(phone: &str, text: &str) -> laravel::Result<Value> {
    if let Some(skipped) = super::branches::mute("sms") {
        return Ok(skipped);
    }
    let provider = sms_provider()?;
    let (secret, sender, base, default) = match provider {
        sms::Provider::Framework => {
            let sent = laravel::sms::to(phone).send(text.to_owned()).await?;
            return Ok(json!({ "to": phone, "id": sent.id() }));
        }
        sms::Provider::Unifonic => ("UNIFONIC_APP_SID", "UNIFONIC_SENDER_ID", "UNIFONIC_URL", sms::UNIFONIC_URL),
        sms::Provider::Taqnyat => ("TAQNYAT_TOKEN", "TAQNYAT_SENDER", "TAQNYAT_URL", sms::TAQNYAT_URL),
    };
    let base = sms::base_url(env(base).as_deref(), default).map_err(crate::http::error::core)?;
    let secret = env(secret).unwrap_or_default();
    let sender = env(sender).or_else(|| env("SMS_FROM")).unwrap_or_default();
    let account = sms::Account { base: &base, secret: &secret, sender: &sender };
    let out = sms::request(provider, &account, phone, text).map_err(crate::http::error::core)?;
    let mut req = client::post(out.url).accept_json().timeout(15.seconds());
    if let Some(token) = &out.bearer {
        req = req.token(token);
    }
    req = match &out.json {
        Some(body) => req.json(body),
        None => req.form(&out.form),
    };
    let res = req.await.map_err(|e| {
        tracing::warn!(provider = ?provider, error = %e, "SMS request failed");
        laravel::abort_with(502, "the SMS provider could not be reached")
    })?;
    match sms::read_response(provider, res.status().as_u16(), &res.text()) {
        Ok(id) => Ok(json!({ "to": phone, "id": id })),
        Err(reason) => {
            tracing::warn!(provider = ?provider, reason = %reason, "SMS refused by the provider");
            Err(laravel::abort_with(502, format!("the SMS provider refused the message ({reason})")))
        }
    }
}

// ---- WhatsApp ----------------------------------------------------------------

/// Sends an approved WhatsApp template through the WhatsApp Cloud API.
/// `WHATSAPP_SENDER=log` logs instead (development).
pub async fn send_whatsapp(phone: &str, template: &str, params: &Value, timeout_secs: i64) -> laravel::Result<Value> {
    if let Some(skipped) = super::branches::mute("whatsapp") {
        return Ok(skipped);
    }
    if template.is_empty() || template.len() > 512 || !template.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(laravel::abort_with(
            422,
            "`template` must be a WhatsApp template name (letters, digits, _)",
        ));
    }
    let language = env("WHATSAPP_LANGUAGE").unwrap_or_else(|| "ar".into());
    let to = phone.trim_start_matches('+');
    let body_params: Vec<Value> = match params {
        Value::Null => vec![],
        Value::Array(items) => items
            .iter()
            .map(|p| json!({ "type": "text", "text": text_of(p) }))
            .collect(),
        other => vec![json!({ "type": "text", "text": text_of(other) })],
    };
    let mut tpl = json!({ "name": template, "language": { "code": language } });
    if !body_params.is_empty() {
        tpl["components"] = json!([{ "type": "body", "parameters": body_params }]);
    }
    let payload = json!({ "messaging_product": "whatsapp", "to": to, "type": "template", "template": tpl });

    if env("WHATSAPP_SENDER").as_deref() == Some("log") {
        tracing::info!(to = %to, template = %template, "whatsapp (log sender)");
        return Ok(json!({ "to": to, "template": template, "logged": true }));
    }
    let token = env("WHATSAPP_TOKEN").ok_or_else(|| laravel::abort_with(422, "WHATSAPP_TOKEN is not configured"))?;
    let number_id = env("WHATSAPP_PHONE_NUMBER_ID")
        .ok_or_else(|| laravel::abort_with(422, "WHATSAPP_PHONE_NUMBER_ID is not configured"))?;
    if !number_id.chars().all(|c| c.is_ascii_digit()) {
        return Err(laravel::abort_with(422, "WHATSAPP_PHONE_NUMBER_ID must be numeric"));
    }
    let base = env("WHATSAPP_BASE_URL").unwrap_or_else(|| "https://graph.facebook.com".into());
    let version = env("WHATSAPP_API_VERSION").unwrap_or_else(|| "v23.0".into());
    let url = format!("{}/{version}/{number_id}/messages", base.trim_end_matches('/'));
    let res = client::post(url)
        .header("authorization", format!("Bearer {token}"))
        .json(payload)
        .timeout(timeout_secs.seconds())
        .await?;
    let status = res.status().as_u16();
    let data: Value = serde_json::from_str(&res.text()).unwrap_or(Value::Null);
    if !(200..300).contains(&status) {
        let reason = data["error"]["message"].as_str().unwrap_or("request failed");
        return Err(laravel::abort_with(422, format!("WhatsApp API {status}: {reason}")));
    }
    Ok(json!({ "to": to, "template": template, "id": data["messages"][0]["id"] }))
}

// ---- Claude ------------------------------------------------------------------

pub struct AiRequest<'a> {
    pub prompt: String,
    pub system: Option<String>,
    pub json: bool,
    pub schema: Option<&'a Value>,
    pub model: Option<String>,
    pub timeout_secs: i64,
}

/// Builds the Messages API body. Pure, so it is unit tested.
pub fn ai_body(r: &AiRequest<'_>) -> laravel::Result<Value> {
    if r.prompt.trim().is_empty() {
        return Err(laravel::abort_with(422, "`prompt` is required"));
    }
    let model = r
        .model
        .clone()
        .filter(|m| !m.is_empty())
        .or_else(|| env("MAJAN_AI_MODEL"))
        .unwrap_or_else(|| "claude-opus-5-5".into());
    if model.len() > 100
        || !model
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | ':' | '@'))
    {
        return Err(laravel::abort_with(422, "invalid model name"));
    }
    let max_tokens: u32 = env("MAJAN_AI_MAX_TOKENS")
        .and_then(|v| v.parse().ok())
        .unwrap_or(16_000)
        .clamp(256, 64_000);
    let effort = env("MAJAN_AI_EFFORT")
        .filter(|e| matches!(e.as_str(), "low" | "medium" | "high" | "xhigh" | "max"))
        .unwrap_or_else(|| "medium".into());
    let mut output_config = json!({ "effort": effort });
    if let Some(schema) = r.schema.filter(|s| !s.is_null()) {
        if !schema.is_object() {
            return Err(laravel::abort_with(422, "`schema` must be a JSON Schema object"));
        }
        output_config["format"] = json!({ "type": "json_schema", "schema": schema });
    }
    let mut prompt = r.prompt.clone();
    if r.json && r.schema.is_none_or(Value::is_null) {
        prompt.push_str("\n\nReply with a single JSON value only, without code fences or commentary.");
    }
    let mut body = json!({
        "model": model,
        "max_tokens": max_tokens,
        "output_config": output_config,
        "fallbacks": "default",
        "messages": [{ "role": "user", "content": prompt }],
    });
    if let Some(system) = r.system.as_ref().filter(|s| !s.trim().is_empty()) {
        body["system"] = Value::String(system.clone());
    }
    Ok(body)
}

/// Reads the reply: refusals and truncation are errors; JSON is parsed when asked.
pub fn ai_output(res: &Value, want_json: bool) -> laravel::Result<Value> {
    match res["stop_reason"].as_str() {
        Some("refusal") => return Err(laravel::abort_with(422, "the model declined this request")),
        Some("max_tokens") => {
            return Err(laravel::abort_with(
                422,
                "the reply was cut off (raise MAJAN_AI_MAX_TOKENS)",
            ));
        }
        _ => {}
    }
    let text: String = res["content"]
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter(|b| b["type"] == "text")
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default();
    let output = if want_json {
        let trimmed = text
            .trim()
            .trim_start_matches("```json")
            .trim_start_matches("```")
            .trim_end_matches("```")
            .trim();
        serde_json::from_str(trimmed).map_err(|_| laravel::abort_with(422, "the reply is not valid JSON"))?
    } else {
        Value::String(text)
    };
    Ok(json!({
        "output": output,
        "model": res["model"],
        "usage": { "input_tokens": res["usage"]["input_tokens"], "output_tokens": res["usage"]["output_tokens"] },
    }))
}

/// Calls the Claude Messages API (`ANTHROPIC_API_KEY`).
pub async fn ask_claude(r: AiRequest<'_>) -> laravel::Result<Value> {
    let key =
        env("ANTHROPIC_API_KEY").ok_or_else(|| laravel::abort_with(422, "ANTHROPIC_API_KEY is not configured"))?;
    let body = ai_body(&r)?;
    let want_json = r.json || r.schema.is_some_and(|s| !s.is_null());
    let data = claude_messages(&key, body, r.timeout_secs).await?;
    ai_output(&data, want_json)
}

/// True when a Claude API key is configured.
pub fn claude_configured() -> bool {
    env("ANTHROPIC_API_KEY").is_some()
}

/// The model, output cap and effort for panel features (same env as the `ai` step).
pub fn claude_defaults() -> (String, u32, String) {
    let model = env("MAJAN_AI_MODEL")
        .filter(|m| m.len() <= 100 && m.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | ':' | '@')))
        .unwrap_or_else(|| "claude-opus-5-5".into());
    let max_tokens: u32 = env("MAJAN_AI_MAX_TOKENS")
        .and_then(|v| v.parse().ok())
        .unwrap_or(16_000)
        .clamp(256, 64_000);
    let effort = env("MAJAN_AI_EFFORT")
        .filter(|e| matches!(e.as_str(), "low" | "medium" | "high" | "xhigh" | "max"))
        .unwrap_or_else(|| "medium".into());
    (model, max_tokens, effort)
}

/// One Messages API request with the configured key; the parsed response.
/// The key is passed in so callers check it before doing other work.
pub async fn claude_messages(key: &str, body: Value, timeout_secs: i64) -> laravel::Result<Value> {
    let base = env("ANTHROPIC_BASE_URL").unwrap_or_else(|| "https://api.anthropic.com".into());
    let res = client::post(format!("{}/v1/messages", base.trim_end_matches('/')))
        .header("x-api-key", key)
        .header("anthropic-version", "2026-10-21")
        .header("anthropic-beta", "server-side-fallback-2026-07-01")
        .json(body)
        .timeout(timeout_secs.seconds())
        .await?;
    let status = res.status().as_u16();
    let data: Value = serde_json::from_str(&res.text()).unwrap_or(Value::Null);
    if !(200..300).contains(&status) {
        let reason = data["error"]["message"].as_str().unwrap_or("request failed");
        return Err(laravel::abort_with(422, format!("Claude API {status}: {reason}")));
    }
    Ok(data)
}

/// The configured key, or 422 when there is none.
pub fn claude_key() -> laravel::Result<String> {
    env("ANTHROPIC_API_KEY").ok_or_else(|| laravel::abort_with(422, "ANTHROPIC_API_KEY is not configured"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req<'a>(schema: Option<&'a Value>, json: bool) -> AiRequest<'a> {
        AiRequest {
            prompt: "Classify".into(),
            system: Some("Be brief".into()),
            json,
            schema,
            model: Some("claude-opus-5-5".into()),
            timeout_secs: 60,
        }
    }

    #[test]
    fn body_uses_structured_output_when_a_schema_is_given() {
        let schema = json!({ "type": "object", "properties": { "label": { "type": "string" } }, "required": ["label"], "additionalProperties": false });
        let b = ai_body(&req(Some(&schema), false)).unwrap();
        assert_eq!(b["output_config"]["format"]["type"], "json_schema");
        assert_eq!(b["output_config"]["format"]["schema"], schema);
        assert_eq!(b["fallbacks"], "default");
        assert_eq!(b["system"], "Be brief");
        assert!(b.get("thinking").is_none());
        assert_eq!(b["messages"][0]["content"], "Classify");
    }

    #[test]
    fn body_rejects_bad_models_and_empty_prompts() {
        let mut r = req(None, false);
        r.model = Some("x\" , \"evil".into());
        assert!(ai_body(&r).is_err());
        let mut r = req(None, false);
        r.prompt = "  ".into();
        assert!(ai_body(&r).is_err());
        let bad = json!("not an object");
        assert!(ai_body(&req(Some(&bad), false)).is_err());
    }

    #[test]
    fn output_handles_text_json_and_refusals() {
        let res = json!({ "model": "m", "stop_reason": "end_turn", "content": [{ "type": "thinking", "thinking": "" }, { "type": "text", "text": "{\"a\":1}" }], "usage": { "input_tokens": 3, "output_tokens": 4 } });
        assert_eq!(ai_output(&res, true).unwrap()["output"]["a"], 1);
        assert_eq!(ai_output(&res, false).unwrap()["output"], "{\"a\":1}");
        assert!(ai_output(&json!({ "stop_reason": "refusal", "content": [] }), false).is_err());
        assert!(ai_output(&json!({ "stop_reason": "max_tokens", "content": [] }), false).is_err());
        let fenced =
            json!({ "stop_reason": "end_turn", "content": [{ "type": "text", "text": "```json\n[1,2]\n```" }] });
        assert_eq!(ai_output(&fenced, true).unwrap()["output"], json!([1, 2]));
    }

    #[test]
    fn recipients_accept_arrays_and_comma_lists() {
        assert_eq!(list_of(&json!(["a@x.com", " b@y.com "])), vec!["a@x.com", "b@y.com"]);
        assert_eq!(list_of(&json!("a@x.com, b@y.com")), vec!["a@x.com", "b@y.com"]);
    }
}
