use memory_core::Error;
use relate::Value;
use std::collections::BTreeMap;
use std::sync::Arc;

pub fn str_val(s: impl Into<String>) -> Value {
    Value::String(Arc::from(s.into()))
}

pub fn opt_str(v: Option<String>) -> Value {
    match v {
        Some(s) => str_val(s),
        None => Value::Null,
    }
}

pub fn bool_val(b: bool) -> Value {
    Value::Bool(b)
}

pub fn int_val(n: i64) -> Value {
    Value::Int(n)
}

pub fn list_str(items: &[String]) -> Value {
    Value::List(Arc::new(items.iter().map(|s| str_val(s.clone())).collect()))
}

pub fn as_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.to_string()),
        Value::Null => None,
        other => Some(other.to_string()),
    }
}

pub fn as_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Float(f) => Some(*f),
        Value::Int(i) => Some(*i as f64),
        _ => None,
    }
}

pub fn as_i64(v: &Value) -> Option<i64> {
    match v {
        Value::Int(i) => Some(*i),
        Value::Float(f) => Some(*f as i64),
        _ => None,
    }
}

pub fn as_bool(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        _ => None,
    }
}

pub fn row_map(columns: &[String], row: &[Value]) -> BTreeMap<String, Value> {
    columns
        .iter()
        .zip(row.iter())
        .map(|(c, v)| (c.clone(), v.clone()))
        .collect()
}

pub fn map_err(e: relate::Error) -> Error {
    let msg = e.to_string();
    if msg.contains("storage locked") {
        Error::Locked
    } else if msg.contains("not found") || msg.contains("NotFound") {
        Error::NotFound(msg)
    } else {
        Error::Store(msg)
    }
}
