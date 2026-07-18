//! Pure OTLP/HTTP JSON serialization — no I/O, fully unit-testable.
use serde_json::{json, Value};

/// One OTLP key/value attribute with a string value.
pub fn kv(key: &str, value: &str) -> Value {
    json!({ "key": key, "value": { "stringValue": value } })
}
