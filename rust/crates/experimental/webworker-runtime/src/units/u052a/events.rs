//! Node-compatible EventEmitter core used by worker module proxies.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::Value;

pub type Listener = Arc<dyn Fn(&[Value]) + Send + Sync + 'static>;

#[derive(Default)]
pub struct EventEmitter {
    listeners: Mutex<HashMap<String, Vec<Listener>>>,
    max_listeners: usize,
}

impl EventEmitter {
    pub fn new() -> Self {
        Self {
            listeners: Mutex::new(HashMap::new()),
            max_listeners: 10,
        }
    }

    pub fn on(&self, event: &str, listener: Listener) {
        self.listeners
            .lock()
            .expect("event emitter poisoned")
            .entry(event.into())
            .or_default()
            .push(listener);
    }

    pub fn once(&self, event: &str, listener: Listener) {
        let cell = Arc::new(Mutex::new(Some(listener)));
        let weak = Arc::downgrade(&cell);
        self.on(
            event,
            Arc::new(move |args| {
                if let Some(cell) = weak.upgrade() {
                    if let Some(listener) = cell.lock().expect("once listener poisoned").take() {
                        listener(args);
                    }
                }
            }),
        );
    }

    pub fn off(&self, event: &str) {
        self.listeners
            .lock()
            .expect("event emitter poisoned")
            .remove(event);
    }

    pub fn emit(&self, event: &str, args: &[Value]) -> bool {
        let listeners = self
            .listeners
            .lock()
            .expect("event emitter poisoned")
            .get(event)
            .cloned()
            .unwrap_or_default();
        for listener in &listeners {
            listener(args);
        }
        !listeners.is_empty()
    }

    pub fn listener_count(&self, event: &str) -> usize {
        self.listeners
            .lock()
            .expect("event emitter poisoned")
            .get(event)
            .map_or(0, Vec::len)
    }

    pub fn event_names(&self) -> Vec<String> {
        self.listeners
            .lock()
            .expect("event emitter poisoned")
            .keys()
            .cloned()
            .collect()
    }

    pub fn set_max_listeners(&mut self, value: usize) {
        self.max_listeners = value;
    }
    pub fn max_listeners(&self) -> usize {
        self.max_listeners
    }
}
