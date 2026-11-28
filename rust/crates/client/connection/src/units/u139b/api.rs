//! Browser-safe Connection protocol and shared application value exports.

use serde_json::Value;

use crate::units::u139a::{ConnectionRpcResult, RpcId};

pub use crate::units::u139a::{RpcMessage, transport_error};

/// Narrow response form used by direct fixture adapters.
#[derive(Clone, Debug, PartialEq)]
pub struct RpcResponse<T = Value> {
    pub rpc_id: RpcId,
    pub result: ConnectionRpcResult<T>,
}

/// Return the business result carried by an RPC response.
pub fn result_of<T>(response: RpcResponse<T>) -> ConnectionRpcResult<T> {
    response.result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unwraps_result_slot() {
        let response = RpcResponse {
            rpc_id: "r".to_owned(),
            result: ConnectionRpcResult::success(Value::from(7)),
        };
        assert_eq!(
            result_of(response),
            ConnectionRpcResult::success(Value::from(7))
        );
    }
}
