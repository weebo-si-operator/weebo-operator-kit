//! The `SecretStore` of one instance: every target goes to its own
//! backend — the Kubernetes API, or the instance's Vault connection.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use futures::future::BoxFuture;
use tokio::sync::OnceCell;
use weebo_kit_api::{SecretStoreBackend, SecretTarget};
use weebo_kit_application::emit::check_target;
use weebo_kit_application::ports::{SecretOwner, SecretStore, SecretStoreError};
use weebo_kit_domain::vault_paths::Writer;

use crate::secret_k8s::K8sSecretStore;
use crate::secret_vault::{CasWrite, KvMount, PathMetadata, VaultSecretStore};

type VaultResult = Result<Arc<VaultSecretStore>, String>;

/// Resolves the instance's Vault store, on first use only.
pub type VaultResolver = Box<dyn FnOnce() -> BoxFuture<'static, VaultResult> + Send + Sync>;

pub struct RoutingSecretStore {
    kubernetes: Arc<K8sSecretStore>,
    vault: OnceCell<VaultResult>,
    resolve_vault: std::sync::Mutex<Option<VaultResolver>>,
    default_backend: SecretStoreBackend,
}

impl RoutingSecretStore {
    /// `vault`: `Err` holds why Vault is unavailable (not configured, login
    /// failed), reported only when a target actually needs it — a broken
    /// Vault never blocks Kubernetes targets.
    pub fn new(
        kubernetes: Arc<K8sSecretStore>,
        vault: VaultResult,
        default_backend: SecretStoreBackend,
    ) -> Self {
        Self {
            kubernetes,
            vault: OnceCell::new_with(Some(vault)),
            resolve_vault: std::sync::Mutex::new(None),
            default_backend,
        }
    }

    /// Like [`Self::new`], but Vault is only resolved (logged in to) when
    /// a target first needs it: a CR with Kubernetes targets only never
    /// waits on Vault.
    pub fn lazy(
        kubernetes: Arc<K8sSecretStore>,
        resolve_vault: VaultResolver,
        default_backend: SecretStoreBackend,
    ) -> Self {
        Self {
            kubernetes,
            vault: OnceCell::new(),
            resolve_vault: std::sync::Mutex::new(Some(resolve_vault)),
            default_backend,
        }
    }

    async fn vault(&self) -> Result<&VaultSecretStore, SecretStoreError> {
        self.vault
            .get_or_init(|| async {
                let resolve = self
                    .resolve_vault
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .take();
                match resolve {
                    Some(resolve) => resolve().await,
                    None => Err("Vault is not configured".to_string()),
                }
            })
            .await
            .as_deref()
            .map_err(|why| SecretStoreError(why.clone()))
    }

    /// The target's KV path, normalized. An explicit `path` stays under
    /// `<pathPrefix>/<namespace>/` (the owner's namespace, or the one a
    /// cluster-scoped owner's target names) unless the instance's grants
    /// open it to the owner.
    ///
    /// A target naming one of the instance's additional mounts gets that
    /// mount and only that mount's grants: no namespace subtree there.
    fn vault_path<'v>(
        vault: &'v VaultSecretStore,
        target: &'v SecretTarget,
        owner: &SecretOwner<'_>,
    ) -> Result<(KvMount<'v>, String), SecretStoreError> {
        check_target(target, owner).map_err(|e| SecretStoreError(e.to_string()))?;
        let ns = target.namespace.as_deref().or(owner.namespace);
        let writer = match owner.namespace {
            Some(ns) => Writer::Namespaced(ns),
            None => Writer::Cluster,
        };
        let denied =
            |e: &dyn std::fmt::Display| SecretStoreError(format!("target {:?}: {e}", target.name));
        let extra_ns = target.vault_namespace.as_deref();
        match (target.mount.as_deref(), target.path.as_deref()) {
            // An additional mount: another name, or the same in another
            // Vault namespace.
            (Some(mount), Some(path)) if mount != vault.mount() || extra_ns.is_some() => {
                let path = vault
                    .check_mount_path_in(writer, extra_ns, mount, path)
                    .map_err(|e| denied(&e))?;
                return Ok((vault.on_mount_in(extra_ns, mount), path.to_string()));
            }
            (_, Some(path)) => {
                let path = vault.check_path(writer, ns, path).map_err(|e| denied(&e))?;
                return Ok((vault.on_mount(vault.mount()), path.to_string()));
            }
            // A mount without a path: refused by check_target above.
            (_, None) => {}
        }
        let ns = ns.ok_or_else(|| {
            SecretStoreError(format!(
                "Vault target {:?} needs a path or a namespace",
                target.name
            ))
        })?;
        Ok((
            vault.on_mount(vault.mount()),
            vault.default_path(ns, &target.name),
        ))
    }
}

impl RoutingSecretStore {
    /// Merges `data` into `path` for `owner`, the owner and its keys
    /// recorded with it: the keys `owner` wrote there before are replaced
    /// by `data`'s, the path's other keys (written by Terraform, by hand…)
    /// are kept. A path without recorded keys (written by an older kit, or
    /// never claimed) counts all its keys as the owner's, so it behaves as
    /// before: replaced whole.
    ///
    /// Several objects may target one path (a grant opens it to a whole
    /// namespace pattern), and the Vault calls (read the owner, write,
    /// record the owner) are not atomic; so:
    ///
    /// 1. a path owned by another object is refused;
    /// 2. a path not yet `owner`'s (free, or holding a value written before
    ///    owners were recorded: adopted) is claimed first — the owner
    ///    recorded, then read back: of two concurrent claims, the one read
    ///    back wins, the other is refused like in 1;
    /// 3. the merged value is written with check-and-set on the version
    ///    read with the owner (`0` on a new path), the data it merges into
    ///    read after it: a writer that raced past 2, or any write in
    ///    between, loses here, reads the owner again and is refused (or,
    ///    owner unchanged, gets a conflict error retried on its next
    ///    reconcile);
    /// 4. after the write, the owner is read once more: a claim taken over
    ///    in the meantime is reported as the refusal of 1 (the new owner's
    ///    next write replaces the value).
    ///
    /// The keys recorded before the write cover the old and the new ones,
    /// narrowed to the new ones after it: a write cut in between never
    /// leaves a key of `owner`'s counted as someone else's.
    ///
    /// Without `read` on `<mount>/metadata/*` neither ownership nor the
    /// owner's keys are known: the value replaces the path, the owner
    /// recorded best effort.
    async fn vault_write(
        vault: KvMount<'_>,
        path: &str,
        owner: &SecretOwner<'_>,
        data: &BTreeMap<String, String>,
    ) -> Result<(), SecretStoreError> {
        let id = owner.id();
        let keys: BTreeSet<String> = data.keys().cloned().collect();
        let refused = |other: &str| {
            SecretStoreError(format!("Vault path {path} belongs to {other}, not {id}"))
        };
        let (recorded, recorded_keys, version) = match vault.metadata(path).await? {
            // The owner can't be read back: recorded with each new
            // version only, an unchanged value writes nothing at all.
            PathMetadata::Unreadable => {
                if vault.write_path(path, data).await? {
                    vault.set_owner(path, Some((&id, &keys))).await?;
                }
                return Ok(());
            }
            PathMetadata::Present {
                owner: Some(other), ..
            } if !owner.is(&other) => return Err(refused(&other)),
            PathMetadata::Present {
                owner,
                owner_keys,
                current_version,
            } => (owner, owner_keys, current_version),
            PathMetadata::Absent => (None, None, 0),
        };
        let current = vault.read_path(path).await?.unwrap_or_default();
        let previous = match (&recorded, &recorded_keys) {
            (_, Some(keys)) => keys.clone(),
            // Recorded as `owner`'s before its keys were: the whole path.
            (Some(_), None) => current.keys().cloned().collect(),
            // Nobody's: the keys there are kept, `owner`'s added.
            (None, None) => BTreeSet::new(),
        };
        let merged = merge(&current, &previous, data);
        let covering: BTreeSet<String> = previous.union(&keys).cloned().collect();
        if recorded.as_deref() != Some(id.as_str()) {
            vault.set_owner(path, Some((&id, &covering))).await?;
            if let PathMetadata::Present {
                owner: Some(other), ..
            } = vault.metadata(path).await?
                && !owner.is(&other)
            {
                return Err(refused(&other));
            }
        } else if recorded_keys.as_ref() != Some(&covering) {
            vault.set_owner(path, Some((&id, &covering))).await?;
        }
        let taken_over = |recorded: Option<String>| match recorded {
            Some(other) if !owner.is(&other) => Some(other),
            _ => None,
        };
        let outcome = if merged == current {
            CasWrite::Unchanged
        } else {
            vault.write_path_cas(path, &merged, version).await?
        };
        match outcome {
            CasWrite::Unchanged => {}
            CasWrite::Written => {
                if let Some(other) = taken_over(vault.owner_of(path).await?) {
                    return Err(refused(&other));
                }
            }
            CasWrite::Conflict => {
                return Err(match taken_over(vault.owner_of(path).await?) {
                    Some(other) => refused(&other),
                    None => SecretStoreError(format!(
                        "Vault path {path} was written by someone else while {id} wrote it; retrying"
                    )),
                });
            }
        }
        if covering != keys {
            vault.set_owner(path, Some((&id, &keys))).await?;
        }
        Ok(())
    }

    /// `owner`'s keys at `path`: `None` when the path is absent, another
    /// owner's, or holds none of them. A path without recorded keys (or
    /// unreadable metadata) is read whole, as [`Self::vault_write`] counts
    /// it.
    async fn vault_read(
        vault: KvMount<'_>,
        path: &str,
        owner: &SecretOwner<'_>,
    ) -> Result<Option<BTreeMap<String, String>>, SecretStoreError> {
        let Some(current) = vault.read_path(path).await? else {
            return Ok(None);
        };
        let mine = match vault.metadata(path).await? {
            PathMetadata::Present {
                owner: Some(other), ..
            } if !owner.is(&other) => return Ok(None),
            // Nobody's: none of it is `owner`'s.
            PathMetadata::Present { owner: None, .. } => return Ok(None),
            PathMetadata::Present {
                owner_keys: Some(keys),
                ..
            } => current
                .into_iter()
                .filter(|(k, _)| keys.contains(k))
                .collect(),
            _ => current,
        };
        Ok(Some(mine).filter(|m: &BTreeMap<_, _>| !m.is_empty()))
    }

    /// Removes `owner`'s keys from `path`: the path is deleted (metadata
    /// included) once nothing else is left, otherwise the rest is written
    /// back (check-and-set) and the owner record cleared. Another owner's
    /// path is left alone.
    async fn vault_delete(
        vault: KvMount<'_>,
        path: &str,
        owner: &SecretOwner<'_>,
    ) -> Result<(), SecretStoreError> {
        let (keys, version) = match vault.metadata(path).await? {
            PathMetadata::Present {
                owner: Some(other), ..
            } if !owner.is(&other) => {
                tracing::info!(%path, owner = %other, "leaving a Vault value this CR does not own");
                return Ok(());
            }
            // Nobody's: nothing of `owner`'s to remove.
            PathMetadata::Present { owner: None, .. } | PathMetadata::Absent => return Ok(()),
            PathMetadata::Present {
                owner_keys: Some(keys),
                current_version,
                ..
            } => (keys, current_version),
            // No keys recorded: the whole path is the owner's, as before.
            _ => return vault.delete_path(path).await,
        };
        let current = vault.read_path(path).await?.unwrap_or_default();
        let rest = merge(&current, &keys, &BTreeMap::new());
        if rest.is_empty() {
            // Unless a key was added since the read: kept, written below.
            if let PathMetadata::Present {
                current_version: now,
                ..
            } = vault.metadata(path).await?
                && now != version
            {
                return Err(SecretStoreError(format!(
                    "Vault path {path} was written by someone else while {} deleted its keys; retrying",
                    owner.id()
                )));
            }
            return vault.delete_path(path).await;
        }
        if rest != current
            && vault.write_path_cas(path, &rest, version).await? == CasWrite::Conflict
        {
            return Err(SecretStoreError(format!(
                "Vault path {path} was written by someone else while {} deleted its keys; retrying",
                owner.id()
            )));
        }
        vault.set_owner(path, None).await
    }
}

/// `current` without the keys in `previous`, plus `data`.
fn merge(
    current: &BTreeMap<String, String>,
    previous: &BTreeSet<String>,
    data: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    current
        .iter()
        .filter(|(k, _)| !previous.contains(*k))
        .chain(data)
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

#[async_trait::async_trait]
impl SecretStore for RoutingSecretStore {
    fn default_backend(&self) -> SecretStoreBackend {
        self.default_backend
    }

    async fn write(
        &self,
        target: &SecretTarget,
        owner: &SecretOwner<'_>,
        data: &BTreeMap<String, String>,
    ) -> Result<(), SecretStoreError> {
        match target.backend {
            SecretStoreBackend::Kubernetes => self.kubernetes.write(target, owner, data).await,
            SecretStoreBackend::Vault => {
                let vault = self.vault().await?;
                let (kv, path) = Self::vault_path(vault, target, owner)?;
                Self::vault_write(kv, &path, owner, data).await
            }
        }
    }

    async fn exists(
        &self,
        target: &SecretTarget,
        owner: &SecretOwner<'_>,
    ) -> Result<bool, SecretStoreError> {
        match target.backend {
            SecretStoreBackend::Kubernetes => self.kubernetes.exists(target, owner).await,
            SecretStoreBackend::Vault => {
                let vault = self.vault().await?;
                let (kv, path) = Self::vault_path(vault, target, owner)?;
                Ok(Self::vault_read(kv, &path, owner).await?.is_some())
            }
        }
    }

    async fn read(
        &self,
        target: &SecretTarget,
        owner: &SecretOwner<'_>,
    ) -> Result<Option<BTreeMap<String, String>>, SecretStoreError> {
        match target.backend {
            SecretStoreBackend::Kubernetes => self.kubernetes.read(target, owner).await,
            SecretStoreBackend::Vault => {
                let vault = self.vault().await?;
                let (kv, path) = Self::vault_path(vault, target, owner)?;
                Self::vault_read(kv, &path, owner).await
            }
        }
    }

    async fn delete(
        &self,
        target: &SecretTarget,
        owner: &SecretOwner<'_>,
    ) -> Result<(), SecretStoreError> {
        match target.backend {
            SecretStoreBackend::Kubernetes => self.kubernetes.delete(target, owner).await,
            SecretStoreBackend::Vault => {
                let vault = self.vault().await?;
                let (kv, path) = Self::vault_path(vault, target, owner)?;
                Self::vault_delete(kv, &path, owner).await
            }
        }
    }
}
