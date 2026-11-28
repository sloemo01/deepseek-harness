//! Exact decoders for Host, Worker, and injected Client lifecycle values.
//!
//! `shared/bridge/control-codec.ts` is owned by this unit in the migration manifest.
//! The exact implementation already landed in `u046b::control` (the worker store lane
//! needed the config decoder to boot its state machines). This module re-exports the
//! single implementation so this unit's contract surface is complete; there is one
//! owner of the logic and the integrator has nothing to deduplicate.

pub use crate::units::u046b::control::{
    InspectorClientBootstrap, InspectorHostControl, InspectorWorkerConfig, InspectorWorkerControl,
    parse_inspector_client_bootstrap, parse_inspector_host_control, parse_inspector_worker_config,
    parse_inspector_worker_control,
};

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn worker_config_decoder_is_the_exact_shared_one() {
        let config = parse_inspector_worker_config(&json!({
            "host": "127.0.0.1",
            "startPort": 9230,
            "targetId": "t",
            "clientToken": "token",
            "clientOrigins": [],
            "maxSourceFrameBytes": 128 * 1024,
            "maxSourceRecordsPerFrame": 128,
            "maxRetainedRequests": 2000,
            "maxJournalBytes": 1024,
            "clientRuntimeTimeoutMs": 30000,
            "maxCordisNodes": 2048,
            "maxDisconnectedCordisTrees": 8,
            "maxClientSourceBytes": 1024
        }))
        .unwrap();
        assert_eq!(config.host, "127.0.0.1");
        assert!(
            parse_inspector_worker_config(&json!({
                "host": "0.0.0.0",
                "startPort": 9230,
                "targetId": "t",
                "clientToken": "token",
                "clientOrigins": [],
                "maxSourceFrameBytes": 128 * 1024,
                "maxSourceRecordsPerFrame": 128,
                "maxRetainedRequests": 2000,
                "maxJournalBytes": 1024,
                "clientRuntimeTimeoutMs": 30000,
                "maxCordisNodes": 2048,
                "maxDisconnectedCordisTrees": 8,
                "maxClientSourceBytes": 1024
            }))
            .is_err()
        );
    }
}
