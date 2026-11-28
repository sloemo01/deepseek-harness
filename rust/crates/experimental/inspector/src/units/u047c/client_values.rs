//! Conversion from Client wire values to realm-neutral Runtime values.

use crate::units::u046a::cdp::{
    ClientRuntimeCompletion, ClientRuntimeExceptionDetails, ClientRuntimePropertyDescriptor,
    RuntimeCompletion, RuntimeConsoleEvent, RuntimeExceptionDetails,
    RuntimeInternalPropertyDescriptor, RuntimePropertyDescriptor, RuntimeRemoteObject,
    RuntimeStackTrace,
};
use crate::units::u046a::ids::{
    ClientRemoteObjectHandle, RuntimeBackendObjectHandle, RuntimeScriptKey,
};
use crate::units::u047b::debugger_types::{RuntimeConsoleBackendEvent, RuntimeExceptionEvent};

/// Maps a Client-local script key into its realm-wide Runtime identity.
pub type ClientScriptKeyMapper = dyn Fn(RuntimeScriptKey) -> RuntimeScriptKey + Send + Sync;

/// Convert one Client completion and all nested objects.
pub fn client_completion(
    completion: &ClientRuntimeCompletion,
    map_script_key: &ClientScriptKeyMapper,
) -> RuntimeCompletion<RuntimeBackendObjectHandle> {
    RuntimeCompletion {
        result: client_remote_object(&completion.result),
        exception_details: completion
            .exception_details
            .as_ref()
            .map(|details| client_exception(details, map_script_key)),
    }
}

/// Convert one Client property descriptor and all nested objects.
pub fn client_property(
    value: &ClientRuntimePropertyDescriptor,
) -> RuntimePropertyDescriptor<RuntimeBackendObjectHandle> {
    RuntimePropertyDescriptor {
        name: value.name.clone(),
        value: value.value.as_ref().map(client_remote_object),
        writable: value.writable,
        get: value.get.as_ref().map(client_remote_object),
        set: value.set.as_ref().map(client_remote_object),
        configurable: value.configurable,
        enumerable: value.enumerable,
        was_thrown: value.was_thrown,
        is_own: value.is_own,
        symbol: value.symbol.as_ref().map(client_remote_object),
    }
}

/// Convert one Client internal property descriptor.
pub fn client_internal_property(
    value: &RuntimeInternalPropertyDescriptor<ClientRemoteObjectHandle>,
) -> RuntimeInternalPropertyDescriptor<RuntimeBackendObjectHandle> {
    RuntimeInternalPropertyDescriptor {
        name: value.name.clone(),
        value: value.value.as_ref().map(client_remote_object),
    }
}

/// Convert Client exception details and their optional object.
pub fn client_exception(
    value: &ClientRuntimeExceptionDetails,
    map_script_key: &ClientScriptKeyMapper,
) -> RuntimeExceptionDetails<RuntimeBackendObjectHandle> {
    RuntimeExceptionDetails {
        text: value.text.clone(),
        line_number: value.line_number,
        column_number: value.column_number,
        url: value.url.clone(),
        stack_trace: value
            .stack_trace
            .as_ref()
            .map(|stack| client_stack_trace(stack, map_script_key)),
        exception: value.exception.as_ref().map(client_remote_object),
    }
}

/// Convert a Client Console event recursively.
pub fn client_console_event(
    value: &RuntimeConsoleBackendEvent<ClientRemoteObjectHandle>,
    map_script_key: &ClientScriptKeyMapper,
) -> RuntimeConsoleBackendEvent<RuntimeBackendObjectHandle> {
    match value {
        RuntimeConsoleBackendEvent::ConsoleApi { event } => {
            RuntimeConsoleBackendEvent::ConsoleApi {
                event: RuntimeConsoleEvent {
                    kind: event.kind,
                    arguments: event.arguments.iter().map(client_remote_object).collect(),
                    timestamp: event.timestamp,
                    context_id: event.context_id,
                    stack_trace: event
                        .stack_trace
                        .as_ref()
                        .map(|stack| client_stack_trace(stack, map_script_key)),
                },
            }
        }
        RuntimeConsoleBackendEvent::Exception { event } => RuntimeConsoleBackendEvent::Exception {
            event: RuntimeExceptionEvent {
                timestamp: event.timestamp,
                context_id: event.context_id,
                details: client_exception(&event.details, map_script_key),
            },
        },
    }
}

/// Convert a Client RemoteObject into the backend-neutral handle slot.
pub fn client_remote_object(
    value: &RuntimeRemoteObject<ClientRemoteObjectHandle>,
) -> RuntimeRemoteObject<RuntimeBackendObjectHandle> {
    RuntimeRemoteObject {
        descriptor: value.descriptor.clone(),
        object: value.object.as_ref().map(|reference| {
            crate::units::u046a::cdp::RuntimeBackendObjectReference {
                handle: backend_handle(reference.handle.as_str()),
            }
        }),
        semantic_reference: value.semantic_reference.clone(),
    }
}

/// Rebrand a common backend handle for the Client transport that owns it.
pub fn client_handle(value: &str) -> ClientRemoteObjectHandle {
    ClientRemoteObjectHandle::new(value)
        .expect("validated backend handles satisfy the shared opaque-id shape")
}

fn backend_handle(value: &str) -> RuntimeBackendObjectHandle {
    RuntimeBackendObjectHandle::new(value)
        .expect("validated Client handles satisfy the shared opaque-id shape")
}

fn client_stack_trace(
    value: &RuntimeStackTrace,
    map_script_key: &ClientScriptKeyMapper,
) -> RuntimeStackTrace {
    RuntimeStackTrace {
        description: value.description.clone(),
        call_frames: value
            .call_frames
            .iter()
            .map(|frame| crate::units::u046a::cdp::RuntimeCallFrame {
                function_name: frame.function_name.clone(),
                script_key: frame.script_key.clone().map(|key| map_script_key(key)),
                url: frame.url.clone(),
                line_number: frame.line_number,
                column_number: frame.column_number,
            })
            .collect(),
        parent: value
            .parent
            .as_ref()
            .map(|parent| Box::new(client_stack_trace(parent, map_script_key))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u046a::cdp::{
        RuntimeBackendObjectReference, RuntimeRemoteObjectDescriptor, RuntimeRemoteObjectType,
    };

    #[test]
    fn converts_nested_object_handles_and_script_keys() {
        let client_handle = ClientRemoteObjectHandle::new("object-1").expect("id");
        let local_key = RuntimeScriptKey::new("local").expect("id");
        let remote = RuntimeRemoteObject {
            descriptor: RuntimeRemoteObjectDescriptor {
                kind: RuntimeRemoteObjectType::Object,
                subtype: None,
                class_name: None,
                value: None,
                unserializable_value: None,
                description: None,
                preview: None,
            },
            object: Some(RuntimeBackendObjectReference {
                handle: client_handle,
            }),
            semantic_reference: None,
        };
        let converted = client_remote_object(&remote);
        assert_eq!(
            converted.object.expect("object").handle.as_str(),
            "object-1"
        );

        let mapper =
            |key: RuntimeScriptKey| RuntimeScriptKey::new(format!("public-{key}")).expect("id");
        let stack = RuntimeStackTrace {
            description: None,
            call_frames: vec![crate::units::u046a::cdp::RuntimeCallFrame {
                function_name: "f".to_owned(),
                script_key: Some(local_key),
                url: "u".to_owned(),
                line_number: 1,
                column_number: 2,
            }],
            parent: None,
        };
        let converted = client_stack_trace(&stack, &mapper);
        assert_eq!(
            converted.call_frames[0]
                .script_key
                .as_ref()
                .expect("key")
                .as_str(),
            "public-local"
        );
    }
}
