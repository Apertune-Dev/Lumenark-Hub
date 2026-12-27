//! Rendition file storage for Lumenark Hub (M2 design §3, ADR-010).
//!
//! Web-sized renditions are uploaded pre-rendered by the Lumenark app and
//! stored behind the [`RenditionStore`] trait; this crate provides the
//! local-filesystem implementation. An S3-compatible object store can be
//! added later as another implementation without changing the API layer.
//! Original photo files are never stored here (privacy requirement PRIV-01).

use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;

use uuid::Uuid;

/// Boxed future used by [`RenditionStore`] so the trait stays object-safe:
/// the application can hold `Arc<dyn RenditionStore>` and tests can
/// substitute an in-memory implementation.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Error type for storage operations.
#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    /// The storage key was rejected (empty, absolute, or traversing).
    #[error("invalid storage key: {0}")]
    InvalidKey(String),
    /// Underlying filesystem failure.
    #[error("storage I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Build the storage key for a photo rendition:
/// `renditions/<collection_id>/<photo_id>.<format>` (M2 design §3).
pub fn rendition_key(collection_id: Uuid, photo_id: Uuid, format: &str) -> String {
    format!("renditions/{collection_id}/{photo_id}.{format}")
}

/// Build the storage key for a relayed file-request blob:
/// `relay/<request_id>` (M4 design §4). Relay copies live under the same
/// data root as renditions, in their own prefix, and are deleted after
/// delivery, cancellation, or housekeeping.
pub fn relay_key(request_id: Uuid) -> String {
    format!("relay/{request_id}")
}

/// Validate a storage key: relative, non-empty, no parent or prefix components.
fn validate_key(key: &str) -> Result<(), StorageError> {
    if key.is_empty() {
        return Err(StorageError::InvalidKey("empty key".to_string()));
    }
    let path = Path::new(key);
    if path.is_absolute() {
        return Err(StorageError::InvalidKey(format!("absolute path: {key}")));
    }
    for component in path.components() {
        if !matches!(component, Component::Normal(_)) {
            return Err(StorageError::InvalidKey(format!(
                "non-normal component in: {key}"
            )));
        }
    }
    Ok(())
}

/// Storage backend for web-sized renditions (ADR-010) and relayed
/// file-request blobs (M4 design §4).
pub trait RenditionStore: Send + Sync {
    /// Store `bytes` under `key`, creating parent directories as needed.
    fn put<'a>(&'a self, key: &'a str, bytes: &'a [u8]) -> BoxFuture<'a, Result<(), StorageError>>;
    /// Read the bytes stored under `key`; `Ok(None)` when absent.
    fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<Vec<u8>>, StorageError>>;
    /// Whether `key` exists.
    fn exists<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<bool, StorageError>>;
    /// Delete the bytes stored under `key`; absent keys are not an error
    /// (relay copies are deleted after delivery, M4 design §4).
    fn delete<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<(), StorageError>>;
}

/// Local-filesystem [`RenditionStore`] rooted at a data directory
/// (`HUB_DATA_DIR`; default `./var`).
pub struct FilesystemStore {
    root: PathBuf,
}

impl FilesystemStore {
    /// Create a store rooted at `root`. Directories are created on first put.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn path_for(&self, key: &str) -> Result<PathBuf, StorageError> {
        validate_key(key)?;
        Ok(self.root.join(key))
    }
}

impl RenditionStore for FilesystemStore {
    fn put<'a>(&'a self, key: &'a str, bytes: &'a [u8]) -> BoxFuture<'a, Result<(), StorageError>> {
        Box::pin(async move {
            let path = self.path_for(key)?;
            if let Some(parent) = path.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }
            // Write to a unique temporary sibling and rename, so readers
            // never observe a partially written rendition.
            let tmp = path.with_extension(format!("tmp-{}", Uuid::new_v4().simple()));
            tokio::fs::write(&tmp, bytes).await?;
            tokio::fs::rename(&tmp, &path).await?;
            Ok(())
        })
    }

    fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<Vec<u8>>, StorageError>> {
        Box::pin(async move {
            let path = self.path_for(key)?;
            match tokio::fs::read(&path).await {
                Ok(bytes) => Ok(Some(bytes)),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(err) => Err(StorageError::Io(err)),
            }
        })
    }

    fn exists<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<bool, StorageError>> {
        Box::pin(async move {
            let path = self.path_for(key)?;
            Ok(tokio::fs::try_exists(&path).await?)
        })
    }

    fn delete<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<(), StorageError>> {
        Box::pin(async move {
            let path = self.path_for(key)?;
            match tokio::fs::remove_file(&path).await {
                Ok(()) => Ok(()),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(err) => Err(StorageError::Io(err)),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root() -> PathBuf {
        std::env::temp_dir().join(format!("lumenark-hub-storage-test-{}", Uuid::new_v4()))
    }

    #[tokio::test]
    async fn put_get_exists_roundtrip() {
        let root = temp_root();
        let store = FilesystemStore::new(&root);
        let key = rendition_key(Uuid::new_v4(), Uuid::new_v4(), "webp");

        assert!(!store.exists(&key).await.unwrap());
        assert_eq!(store.get(&key).await.unwrap(), None);

        store.put(&key, b"fake-webp-bytes").await.unwrap();
        assert!(store.exists(&key).await.unwrap());
        assert_eq!(
            store.get(&key).await.unwrap(),
            Some(b"fake-webp-bytes".to_vec())
        );

        // Re-put replaces the object.
        store.put(&key, b"new-bytes").await.unwrap();
        assert_eq!(store.get(&key).await.unwrap(), Some(b"new-bytes".to_vec()));

        let _ = tokio::fs::remove_dir_all(&root).await;
    }

    #[tokio::test]
    async fn delete_removes_bytes_and_is_idempotent() {
        let root = temp_root();
        let store = FilesystemStore::new(&root);
        let key = relay_key(Uuid::new_v4());

        // Deleting an absent key is not an error.
        store.delete(&key).await.unwrap();

        store.put(&key, b"relay-bytes").await.unwrap();
        assert!(store.exists(&key).await.unwrap());
        store.delete(&key).await.unwrap();
        assert!(!store.exists(&key).await.unwrap());
        assert_eq!(store.get(&key).await.unwrap(), None);
        // Idempotent.
        store.delete(&key).await.unwrap();

        let _ = tokio::fs::remove_dir_all(&root).await;
    }

    #[tokio::test]
    async fn traversal_and_absolute_keys_are_rejected() {
        let root = temp_root();
        let store = FilesystemStore::new(&root);
        for bad in ["", "../escape", "/abs/path", "a/../../b", "./rel"] {
            assert!(
                matches!(store.put(bad, b"x").await, Err(StorageError::InvalidKey(_))),
                "put should reject key {bad:?}"
            );
            assert!(
                matches!(store.get(bad).await, Err(StorageError::InvalidKey(_))),
                "get should reject key {bad:?}"
            );
        }
        // Nothing was written outside (or inside) the root.
        assert!(!tokio::fs::try_exists(&root).await.unwrap());
    }

    #[test]
    fn rendition_key_layout_matches_design() {
        let collection = Uuid::nil();
        let photo = Uuid::nil();
        assert_eq!(
            rendition_key(collection, photo, "webp"),
            format!("renditions/{collection}/{photo}.webp")
        );
    }
}
