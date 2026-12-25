use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Debug, Default)]
struct Inner {
    counters: HashMap<String, u64>,
    gauges: HashMap<String, f64>,
    events: HashMap<String, String>,
}

#[derive(Debug, Clone, Default)]
pub struct Metrics {
    inner: Arc<Mutex<Inner>>,
}

impl Metrics {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn incr(&self, key: &str) {
        if let Ok(mut guard) = self.inner.lock() {
            *guard.counters.entry(key.to_string()).or_insert(0) += 1;
        }
    }

    pub fn set_gauge(&self, key: &str, value: f64) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.gauges.insert(key.to_string(), value);
        }
    }

    pub fn note_event(&self, key: &str, value: impl Into<String>) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.events.insert(key.to_string(), value.into());
        }
    }

    pub fn snapshot(&self) -> Value {
        if let Ok(guard) = self.inner.lock() {
            json!({
                "counters": guard.counters,
                "gauges": guard.gauges,
                "events": guard.events,
            })
        } else {
            json!({})
        }
    }
}
