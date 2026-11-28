//! Loud structural refusals for Node builtins unavailable in the worker host.

use serde_json::Value;

use super::super::error::{NodeError, not_available_error, unavailable};

fn refuse<T>(module: &str, symbol: &str) -> Result<T, NodeError> {
    unavailable(module, symbol)
}

// node:dns/promises
pub fn dns_lookup() -> Result<Vec<String>, NodeError> {
    refuse("node:dns/promises", "lookup")
}

// node:https
pub fn https_create_server() -> Result<(), NodeError> {
    Err(not_available_error("node:https", "createServer"))
}

// node:repl
pub fn repl_start() -> Result<(), NodeError> {
    refuse("node:repl", "start")
}

// node:sqlite
pub fn sqlite_database_sync() -> Result<(), NodeError> {
    refuse("node:sqlite", "DatabaseSync")
}
pub fn sqlite_statement_sync() -> Result<(), NodeError> {
    refuse("node:sqlite", "StatementSync")
}
pub fn sqlite_backup() -> Result<(), NodeError> {
    Err(not_available_error("node:sqlite", "backup"))
}

// node:vm
pub fn vm_script() -> Result<(), NodeError> {
    refuse("node:vm", "Script")
}
pub fn vm_create_context() -> Result<(), NodeError> {
    refuse("node:vm", "createContext")
}
pub fn vm_run_in_context() -> Result<Value, NodeError> {
    refuse("node:vm", "runInContext")
}
pub fn vm_run_in_new_context() -> Result<Value, NodeError> {
    refuse("node:vm", "runInNewContext")
}
pub fn vm_run_in_this_context() -> Result<Value, NodeError> {
    refuse("node:vm", "runInThisContext")
}
pub fn vm_is_context() -> Result<bool, NodeError> {
    refuse("node:vm", "isContext")
}

// node:worker_threads. Identity values are real: the host tree is on the main thread.
pub const WORKER_THREADS_IS_MAIN_THREAD: bool = true;
pub const WORKER_THREADS_THREAD_ID: u32 = 0;
pub fn worker_threads_parent_port() -> Option<()> {
    None
}
pub fn worker_threads_worker_data() -> Option<Value> {
    None
}
pub fn worker_threads_worker() -> Result<(), NodeError> {
    refuse("node:worker_threads", "Worker")
}
pub fn worker_threads_message_channel() -> Result<(), NodeError> {
    refuse("node:worker_threads", "MessageChannel")
}
pub fn worker_threads_message_port() -> Result<(), NodeError> {
    refuse("node:worker_threads", "MessagePort")
}
pub fn worker_threads_mark_as_untransferable() -> Result<(), NodeError> {
    refuse("node:worker_threads", "markAsUntransferable")
}
pub fn worker_threads_receive_message_on_port() -> Result<Value, NodeError> {
    refuse("node:worker_threads", "receiveMessageOnPort")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_have_node_platform_code() {
        let error = dns_lookup().unwrap_err();
        assert_eq!(
            error.code.as_deref(),
            Some("ERR_FEATURE_UNAVAILABLE_ON_PLATFORM")
        );
        assert_eq!(
            error.message,
            "web-preview: node:dns/promises.lookup is not available in the worker host"
        );
        assert!(WORKER_THREADS_IS_MAIN_THREAD);
        assert_eq!(WORKER_THREADS_THREAD_ID, 0);
        assert!(worker_threads_parent_port().is_none());
    }
}
