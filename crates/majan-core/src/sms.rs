//! Local SMS providers (Unifonic, Taqnyat): pure request building and
//! response reading. The server adapter sends the request; credentials come
//! from the environment and never appear in errors or `Debug` output.

use std::fmt;

use serde_json::{Value, json};

use crate::error::{CoreError, CoreResult};

pub const UNIFONIC_URL: &str = "https://el.cloud.unifonic.com";
pub const TAQNYAT_URL: &str = "https://api.taqnyat.sa";
/// Longest text sent (providers split it into parts; this bounds the cost).
pub const MAX_TEXT_CHARS: usize = 1000;

/// Which gateway sends text messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    /// The framework's senders (`log`, `telnyx`).
    Framework,
    Unifonic,
    Taqnyat,
}

impl Provider {
    /// Reads `SMS_PROVIDER` (falls back to the framework when unset).
    pub fn parse(name: Option<&str>) -> CoreResult<Self> {
        match name.map(str::trim).filter(|s| !s.is_empty()) {
            None | Some("framework") => Ok(Self::Framework),
            Some("unifonic") => Ok(Self::Unifonic),
            Some("taqnyat") => Ok(Self::Taqnyat),
            Some(other) => Err(CoreError::InvalidConfig(format!(
                "unknown SMS_PROVIDER `{other}` (use unifonic or taqnyat)"
            ))),
        }
    }
}

/// An HTTP request to send. Holds the credential, so `Debug` hides it.
#[derive(Clone, PartialEq)]
pub struct Outgoing {
    pub url: String,
    pub bearer: Option<String>,
    pub form: Vec<(&'static str, String)>,
    pub json: Option<Value>,
}

impl fmt::Debug for Outgoing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let form: Vec<&str> = self.form.iter().map(|(k, _)| *k).collect();
        f.debug_struct("Outgoing")
            .field("url", &self.url)
            .field("form_fields", &form)
            .finish_non_exhaustive()
    }
}

/// `+9665…` (already normalized) to the digits-only international form both
/// providers expect.
pub fn recipient(phone: &str) -> CoreResult<String> {
    let digits = phone.strip_prefix('+').unwrap_or(phone);
    if !(8..=15).contains(&digits.len()) || !digits.bytes().all(|b| b.is_ascii_digit()) || digits.starts_with('0') {
        return Err(CoreError::InvalidValue {
            field: "to".into(),
            reason: "the phone number must be in international format".into(),
        });
    }
    Ok(digits.to_owned())
}

fn text(body: &str) -> CoreResult<String> {
    let t = body.trim();
    if t.is_empty() {
        return Err(CoreError::InvalidValue {
            field: "body".into(),
            reason: "the message is empty".into(),
        });
    }
    if t.chars().count() > MAX_TEXT_CHARS {
        return Err(CoreError::InvalidValue {
            field: "body".into(),
            reason: format!("longer than {MAX_TEXT_CHARS} characters"),
        });
    }
    Ok(t.to_owned())
}

/// A sender name: letters, digits, spaces, `.`, `-`, `_`, up to 11 characters
/// (alphanumeric sender IDs) or a number up to 15 digits.
pub fn valid_sender(s: &str) -> bool {
    let digits = s.bytes().all(|b| b.is_ascii_digit());
    let max = if digits { 15 } else { 11 };
    !s.is_empty()
        && s.chars().count() <= max
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '-' | '_'))
}

/// Base URL override (tests, regional endpoints): https only, except for
/// local addresses used in development.
pub fn base_url(configured: Option<&str>, default: &str) -> CoreResult<String> {
    let Some(raw) = configured.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(default.to_owned());
    };
    let url = url::Url::parse(raw).map_err(|_| CoreError::InvalidConfig("SMS provider URL is not a URL".into()))?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
        || url.host_str().is_some_and(|h| h.ends_with(".test"));
    if url.scheme() != "https" && !(url.scheme() == "http" && local) {
        return Err(CoreError::InvalidConfig("SMS provider URL must use https".into()));
    }
    if url.query().is_some() || url.fragment().is_some() || !url.username().is_empty() {
        return Err(CoreError::InvalidConfig(
            "SMS provider URL must be a plain base URL".into(),
        ));
    }
    Ok(raw.trim_end_matches('/').to_owned())
}

/// Credentials and sender for one provider, read from the environment.
pub struct Account<'a> {
    pub base: &'a str,
    /// Unifonic `AppSid` or Taqnyat bearer token.
    pub secret: &'a str,
    pub sender: &'a str,
}

/// Builds the send request for `provider`.
pub fn request(provider: Provider, account: &Account<'_>, phone: &str, body: &str) -> CoreResult<Outgoing> {
    if account.secret.trim().is_empty() {
        return Err(CoreError::InvalidConfig(
            "the SMS provider credential is not configured".into(),
        ));
    }
    if !valid_sender(account.sender) {
        return Err(CoreError::InvalidConfig(
            "the SMS sender name is missing or invalid".into(),
        ));
    }
    let to = recipient(phone)?;
    let body = text(body)?;
    match provider {
        // POST {base}/rest/SMS/messages, form fields AppSid, SenderID, Recipient, Body.
        Provider::Unifonic => Ok(Outgoing {
            url: format!("{}/rest/SMS/messages", account.base),
            bearer: None,
            form: vec![
                ("AppSid", account.secret.to_owned()),
                ("SenderID", account.sender.to_owned()),
                ("Recipient", to),
                ("Body", body),
                ("responseType", "JSON".into()),
            ],
            json: None,
        }),
        // POST {base}/v1/messages with a bearer token and a JSON body.
        Provider::Taqnyat => Ok(Outgoing {
            url: format!("{}/v1/messages", account.base),
            bearer: Some(account.secret.to_owned()),
            form: vec![],
            json: Some(json!({ "recipients": [to], "body": body, "sender": account.sender })),
        }),
        Provider::Framework => Err(CoreError::InvalidConfig("the framework sender sends by itself".into())),
    }
}

fn truthy(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::Bool(true))) || matches!(v.and_then(Value::as_str), Some("true" | "True"))
}

fn id_of(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Reads the provider's answer: the message id, or a short reason (never the
/// request, so no credential leaks into logs).
pub fn read_response(provider: Provider, status: u16, body: &str) -> Result<Option<String>, String> {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let reason = |fallback: &str| {
        let msg = v
            .get("message")
            .and_then(Value::as_str)
            .filter(|m| !m.is_empty())
            .unwrap_or(fallback);
        let code = v
            .get("errorCode")
            .map(|c| c.as_str().map(str::to_owned).unwrap_or_else(|| c.to_string()));
        let msg: String = msg.chars().take(200).collect();
        match code {
            Some(c) => format!("{status} {c}: {msg}"),
            None => format!("{status}: {msg}"),
        }
    };
    match provider {
        Provider::Unifonic => {
            if (200..300).contains(&status) && truthy(v.get("success")) {
                Ok(id_of(v.pointer("/data/MessageID")))
            } else {
                Err(reason("request failed"))
            }
        }
        Provider::Taqnyat => {
            let code = v.get("statusCode").and_then(Value::as_u64);
            if (200..300).contains(&status) && code.is_none_or(|c| (200..300).contains(&c)) {
                Ok(id_of(v.get("messageId")))
            } else {
                Err(reason("request failed"))
            }
        }
        Provider::Framework => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account() -> Account<'static> {
        Account {
            base: "https://sms.test",
            secret: "s3cret-value",
            sender: "Majan",
        }
    }

    #[test]
    fn provider_names() {
        assert_eq!(Provider::parse(None).unwrap(), Provider::Framework);
        assert_eq!(Provider::parse(Some(" ")).unwrap(), Provider::Framework);
        assert_eq!(Provider::parse(Some("unifonic")).unwrap(), Provider::Unifonic);
        assert_eq!(Provider::parse(Some("taqnyat")).unwrap(), Provider::Taqnyat);
        assert!(Provider::parse(Some("twilio")).is_err());
    }

    #[test]
    fn recipients_are_international_digits() {
        assert_eq!(recipient("+966551234567").unwrap(), "966551234567");
        assert_eq!(recipient("966551234567").unwrap(), "966551234567");
        for bad in ["0551234567", "+9665512345678901", "+96655abc", "", "+", "+1234567"] {
            assert!(recipient(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn unifonic_request() {
        let r = request(Provider::Unifonic, &account(), "+966551234567", " رمز التحقق: 1234 ").unwrap();
        assert_eq!(r.url, "https://sms.test/rest/SMS/messages");
        assert_eq!(r.bearer, None);
        let get = |k: &str| r.form.iter().find(|(n, _)| *n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("AppSid"), Some("s3cret-value"));
        assert_eq!(get("SenderID"), Some("Majan"));
        assert_eq!(get("Recipient"), Some("966551234567"));
        assert_eq!(get("Body"), Some("رمز التحقق: 1234"));
        assert!(!format!("{r:?}").contains("s3cret"), "Debug must hide the credential");
    }

    #[test]
    fn taqnyat_request() {
        let r = request(Provider::Taqnyat, &account(), "+966551234567", "hi").unwrap();
        assert_eq!(r.url, "https://sms.test/v1/messages");
        assert_eq!(r.bearer.as_deref(), Some("s3cret-value"));
        assert_eq!(
            r.json,
            Some(json!({ "recipients": ["966551234567"], "body": "hi", "sender": "Majan" }))
        );
        assert!(!format!("{r:?}").contains("s3cret"));
    }

    #[test]
    fn request_checks() {
        let a = account();
        assert!(request(Provider::Taqnyat, &Account { secret: " ", ..a }, "+966551234567", "hi").is_err());
        for sender in ["", "Sender\nX", "TooLongSenderName", "a/b"] {
            assert!(
                request(
                    Provider::Taqnyat,
                    &Account { sender, ..account() },
                    "+966551234567",
                    "hi"
                )
                .is_err(),
                "{sender:?}"
            );
        }
        assert!(valid_sender("966500000000"));
        assert!(request(Provider::Taqnyat, &account(), "+966551234567", "  ").is_err());
        assert!(
            request(
                Provider::Taqnyat,
                &account(),
                "+966551234567",
                &"x".repeat(MAX_TEXT_CHARS + 1)
            )
            .is_err()
        );
        assert!(
            request(
                Provider::Taqnyat,
                &account(),
                "+966551234567",
                &"ع".repeat(MAX_TEXT_CHARS)
            )
            .is_ok()
        );
        assert!(request(Provider::Framework, &account(), "+966551234567", "hi").is_err());
    }

    #[test]
    fn base_urls() {
        assert_eq!(base_url(None, TAQNYAT_URL).unwrap(), TAQNYAT_URL);
        assert_eq!(
            base_url(Some("https://eu.example.com/"), TAQNYAT_URL).unwrap(),
            "https://eu.example.com"
        );
        assert_eq!(
            base_url(Some("http://localhost:9000"), TAQNYAT_URL).unwrap(),
            "http://localhost:9000"
        );
        assert_eq!(
            base_url(Some("http://sms-mock.test:9000"), TAQNYAT_URL).unwrap(),
            "http://sms-mock.test:9000"
        );
        for bad in [
            "http://evil.example.com",
            "ftp://x",
            "https://x/?a=1",
            "https://u@x",
            "not a url",
        ] {
            assert!(base_url(Some(bad), TAQNYAT_URL).is_err(), "{bad}");
        }
    }

    #[test]
    fn unifonic_responses() {
        let ok = r#"{"success":true,"message":"","errorCode":"ER-00","data":{"MessageID":"4100154","Status":"Sent"}}"#;
        assert_eq!(read_response(Provider::Unifonic, 200, ok), Ok(Some("4100154".into())));
        let ok_str = r#"{"success":"true","data":{"MessageID":41}}"#;
        assert_eq!(read_response(Provider::Unifonic, 200, ok_str), Ok(Some("41".into())));
        let bad = r#"{"success":false,"message":"Invalid AppSid","errorCode":"ER-01"}"#;
        assert_eq!(
            read_response(Provider::Unifonic, 200, bad),
            Err("200 ER-01: Invalid AppSid".into())
        );
        assert!(read_response(Provider::Unifonic, 500, "oops").is_err());
    }

    #[test]
    fn taqnyat_responses() {
        let ok = r#"{"statusCode":201,"messageId":5452899970,"cost":0.026,"currency":"SAR","totalCount":1}"#;
        assert_eq!(read_response(Provider::Taqnyat, 201, ok), Ok(Some("5452899970".into())));
        let bad = r#"{"statusCode":400,"message":"Mobile(s) number(s) is not specified or incorrect"}"#;
        assert_eq!(
            read_response(Provider::Taqnyat, 400, bad),
            Err("400: Mobile(s) number(s) is not specified or incorrect".into())
        );
        assert!(
            read_response(
                Provider::Taqnyat,
                401,
                r#"{"statusCode":401,"message":"invalid credentials information"}"#
            )
            .is_err()
        );
        assert!(
            read_response(
                Provider::Taqnyat,
                200,
                r#"{"statusCode":400,"message":"x","errorCode":13}"#
            )
            .is_err()
        );
    }
}
