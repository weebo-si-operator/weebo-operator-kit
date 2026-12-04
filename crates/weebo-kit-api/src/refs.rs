//! References to Kubernetes objects.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A key inside a Kubernetes `Secret` in an explicit namespace — used by
/// cluster-scoped CRDs, which have no namespace of their own to default to.
#[derive(Serialize, Deserialize, Clone, Debug, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[schemars(extend("x-weebo-link" = { "to": [{ "kind": "Secret" }] }))]
pub struct SecretKeyRef {
    /// The `Secret`'s `metadata.name`.
    pub name: String,
    /// The `Secret`'s namespace.
    pub namespace: String,
    /// The key in the `Secret`'s `data` holding the value.
    pub key: String,
}

/// A key of a `Secret` in the referencing CR's own namespace.
#[derive(Serialize, Deserialize, Clone, Debug, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[schemars(extend("x-weebo-link" = { "to": [{ "kind": "Secret" }] }))]
pub struct LocalSecretKeyRef {
    /// The `Secret`'s `metadata.name`, in the CR's own namespace.
    pub name: String,
    /// The key in the `Secret`'s `data` holding the value.
    pub key: String,
}

impl LocalSecretKeyRef {
    /// The same key, in `namespace` (the referencing CR's).
    pub fn in_namespace(&self, namespace: &str) -> SecretKeyRef {
        SecretKeyRef {
            name: self.name.clone(),
            namespace: namespace.to_string(),
            key: self.key.clone(),
        }
    }
}

/// Reference to another CR of this operator, by `metadata.name`. Always a
/// CR, never a raw remote name: a cluster-scoped target is looked up
/// cluster-wide, a namespaced one in the referencing CR's own namespace only.
#[derive(Serialize, Deserialize, Clone, Debug, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ObjectRef {
    pub name: String,
}
