use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};
use tokio::sync::broadcast;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerEvent {
    pub seq: u64,
    pub event: String,
    pub timestamp_ms: i64,
    pub data: serde_json::Value,
}

pub struct EventBus {
    tx: broadcast::Sender<ServerEvent>,
    seq: AtomicU64,
}

impl EventBus {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity);
        Self {
            tx,
            seq: AtomicU64::new(1),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ServerEvent> {
        self.tx.subscribe()
    }

    pub fn publish_raw(&self, event: &str, data: serde_json::Value) {
        let seq = self.seq.fetch_add(1, Ordering::Relaxed);
        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let _ = self.tx.send(ServerEvent {
            seq,
            event: event.to_string(),
            timestamp_ms,
            data,
        });
    }

    pub fn emit_event<T: Serialize>(&self, app: &AppHandle, event: &str, payload: &T) {
        if let Ok(value) = serde_json::to_value(payload) {
            self.publish_raw(event, value);
        }
        let _ = app.emit(event, payload);
    }
}
