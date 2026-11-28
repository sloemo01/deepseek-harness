//! Resource resolution for non-owner access decisions.
//!
//! Every call touches the `global` resource plus one resource per identity of
//! a declared kind. Identities are read from wire arguments before any lookup
//! runs, so a denied call never resolves a lookup.

use serde_json::{Map, Value, json};

/// One resource a call or event touches.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum RemoteAccessResource {
    Global,
    Kind { kind: String, id: String },
}

impl RemoteAccessResource {
    pub fn kind(&self) -> &str {
        match self {
            Self::Global => "global",
            Self::Kind { kind, .. } => kind,
        }
    }

    pub fn to_value(&self) -> Value {
        match self {
            Self::Global => json!({ "kind": "global" }),
            Self::Kind { kind, id } => json!({ "kind": kind, "id": id }),
        }
    }
}

/// Reads one resource identity of a kind from a method's named arguments.
pub trait CallResourceReader: Send + Sync {
    fn kind(&self) -> &str;
    /// `Some(None)` when the argument is absent and the kind is not touched; `None` when invalid.
    fn read(&self, args: &Map<String, Value>) -> Option<Option<String>>;
}

/// Reader taking a non-empty string identity from one named argument.
#[derive(Clone, Debug)]
pub struct ArgumentResource {
    pub kind: String,
    pub argument: String,
    /// When false, a missing argument is invalid.
    pub optional: bool,
}

impl CallResourceReader for ArgumentResource {
    fn kind(&self) -> &str {
        &self.kind
    }

    fn read(&self, args: &Map<String, Value>) -> Option<Option<String>> {
        match args.get(&self.argument) {
            None if self.optional => Some(None),
            None => None,
            Some(value) => value
                .as_str()
                .filter(|id| !id.is_empty())
                .map(|id| Some(id.to_owned())),
        }
    }
}

/// Resources of one call: `global` first, then each read identity in reader
/// order, deduplicated. `None` means an identity was invalid; the policy
/// layer denies it as `resource-invalid`.
pub fn call_resources(
    readers: &[&dyn CallResourceReader],
    args: &Map<String, Value>,
) -> Option<Vec<RemoteAccessResource>> {
    let mut out = vec![RemoteAccessResource::Global];
    for reader in readers {
        if let Some(id) = reader.read(args)? {
            let resource = RemoteAccessResource::Kind {
                kind: reader.kind().to_owned(),
                id,
            };
            if !out.contains(&resource) {
                out.push(resource);
            }
        }
    }
    Some(out)
}

/// Resources of one forwarded event from `(kind, id)` pairs read off its
/// positional arguments; empty means it touches only `global`.
pub fn event_resources<'a>(
    pairs: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
) -> Option<Vec<RemoteAccessResource>> {
    let mut out = Vec::new();
    for (kind, id) in pairs {
        let id = id.filter(|id| !id.is_empty())?;
        let resource = RemoteAccessResource::Kind {
            kind: kind.to_owned(),
            id: id.to_owned(),
        };
        if !out.contains(&resource) {
            out.push(resource);
        }
    }
    if out.is_empty() {
        out.push(RemoteAccessResource::Global);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn call_resources_read_arguments() {
        let session = ArgumentResource {
            kind: "session".into(),
            argument: "sessionId".into(),
            optional: false,
        };
        let workspace = ArgumentResource {
            kind: "workspace".into(),
            argument: "workspaceId".into(),
            optional: true,
        };
        let args = json!({"sessionId": "s"}).as_object().cloned().unwrap();
        let resources = call_resources(&[&session, &workspace], &args).unwrap();
        assert_eq!(
            resources,
            vec![
                RemoteAccessResource::Global,
                RemoteAccessResource::Kind {
                    kind: "session".into(),
                    id: "s".into()
                },
            ]
        );
        assert!(call_resources(&[&session], &Map::new()).is_none());
        assert_eq!(
            event_resources([]),
            Some(vec![RemoteAccessResource::Global])
        );
        assert!(event_resources([("session", Some(""))]).is_none());
    }
}
