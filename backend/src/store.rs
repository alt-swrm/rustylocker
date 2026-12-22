//! The files themselves: one directory tree per user under `<data>/blobs/<user id>/`.
//!
//! Every change of a user's tree is committed while holding that user's lock, which makes
//! "create only if missing" atomic and keeps the usage count exact. Uploads are first written
//! to `<data>/tmp/` (outside every tree, on the same file system) and then renamed into place,
//! so a reader never sees half a file.

use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use futures_util::{Stream, StreamExt};
use serde::Serialize;
use tokio::io::AsyncWriteExt;

use crate::error::ApiError;

const MAX_DEPTH: usize = 32;
const MAX_SEGMENT: usize = 255;
const MAX_PATH: usize = 1024;

/// A validated path relative to a user's root, as `/`-separated segments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelPath(Vec<String>);

impl RelPath {
    /// Leading, trailing and doubled slashes are ignored; `.`, `..`, backslashes and control
    /// characters are refused, so the path can never leave the user's tree.
    pub fn parse(raw: &str) -> Result<Self, ApiError> {
        const BAD: ApiError = ApiError::Invalid("invalid_path");
        if raw.len() > MAX_PATH {
            return Err(BAD);
        }
        let segments: Vec<String> = raw
            .split('/')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        let valid = |s: &String| {
            s != "."
                && s != ".."
                && s.len() <= MAX_SEGMENT
                && !s.chars().any(|c| c.is_control() || c == '\\')
        };
        if segments.len() > MAX_DEPTH || !segments.iter().all(valid) {
            return Err(BAD);
        }
        Ok(Self(segments))
    }

    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }

    /// The top-level folder this path is in (an app's namespace), if any.
    pub fn folder(&self) -> Option<&str> {
        self.0.first().map(String::as_str)
    }

    fn parent(&self) -> Self {
        Self(self.0[..self.0.len().saturating_sub(1)].to_vec())
    }

    fn under(&self, root: &Path) -> PathBuf {
        let mut path = root.to_path_buf();
        path.extend(&self.0);
        path
    }
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
}

#[derive(Debug, Serialize)]
pub struct FolderUsage {
    pub name: String,
    pub bytes: u64,
    pub files: u64,
}

pub struct Store {
    blobs: PathBuf,
    tmp: PathBuf,
    max_file: u64,
    locks: Mutex<HashMap<i64, Arc<tokio::sync::Mutex<Option<u64>>>>>,
}

impl Store {
    /// `max_file`: the largest single upload, in bytes.
    pub fn open(data: &Path, max_file: u64) -> io::Result<Self> {
        let blobs = data.join("blobs");
        let tmp = data.join("tmp");
        std::fs::create_dir_all(&blobs)?;
        // Anything left here was an upload cut short by a restart.
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp)?;
        Ok(Self {
            blobs,
            tmp,
            max_file,
            locks: Mutex::default(),
        })
    }

    fn root(&self, user: i64) -> PathBuf {
        self.blobs.join(user.to_string())
    }

    /// The user's lock; it guards the cached usage in bytes (None until first counted).
    fn lock(&self, user: i64) -> Arc<tokio::sync::Mutex<Option<u64>>> {
        self.locks.lock().unwrap().entry(user).or_default().clone()
    }

    async fn usage_locked(&self, user: i64, cached: &mut Option<u64>) -> Result<u64, ApiError> {
        if let Some(bytes) = *cached {
            return Ok(bytes);
        }
        let root = self.root(user);
        let bytes = blocking(move || Ok(tree_size(&root)?.0)).await?;
        *cached = Some(bytes);
        Ok(bytes)
    }

    /// Bytes stored by the user.
    pub async fn usage(&self, user: i64) -> Result<u64, ApiError> {
        let lock = self.lock(user);
        let mut cached = lock.lock().await;
        self.usage_locked(user, &mut cached).await
    }

    pub async fn list(&self, user: i64, path: &RelPath) -> Result<Vec<Entry>, ApiError> {
        let dir = path.under(&self.root(user));
        let is_root = path.is_root();
        blocking(move || {
            let read = match std::fs::read_dir(&dir) {
                Err(e) if e.kind() == io::ErrorKind::NotFound && is_root => return Ok(Vec::new()),
                Err(e) if e.kind() == io::ErrorKind::NotADirectory => return Err(ApiError::NotFound),
                other => other?,
            };
            let mut entries = Vec::new();
            for entry in read {
                let entry = entry?;
                let meta = entry.metadata()?;
                entries.push(Entry {
                    name: entry.file_name().to_string_lossy().into_owned(),
                    size: if meta.is_dir() { 0 } else { meta.len() },
                    is_dir: meta.is_dir(),
                });
            }
            entries.sort_by(|a, b| a.name.cmp(&b.name));
            Ok(entries)
        })
        .await
    }

    /// An open file and its length.
    pub async fn open_file(&self, user: i64, path: &RelPath) -> Result<(tokio::fs::File, u64), ApiError> {
        if path.is_root() {
            return Err(ApiError::NotFound);
        }
        let file = tokio::fs::File::open(path.under(&self.root(user))).await?;
        let meta = file.metadata().await?;
        if meta.is_dir() {
            return Err(ApiError::NotFound);
        }
        Ok((file, meta.len()))
    }

    /// Stores a file. With `create_only`, fails with [`ApiError::Exists`] if it is already
    /// there. The parent directory must exist.
    pub async fn write<S, E>(
        &self,
        user: i64,
        quota: Option<u64>,
        path: &RelPath,
        body: S,
        create_only: bool,
    ) -> Result<(), ApiError>
    where
        S: Stream<Item = Result<axum::body::Bytes, E>> + Unpin,
        E: std::fmt::Display,
    {
        if path.is_root() {
            return Err(ApiError::Invalid("invalid_path"));
        }
        let root = self.root(user);
        let target = path.under(&root);
        let parent = path.parent();
        if !parent.is_root() && !is_dir(&parent.under(&root)).await {
            return Err(ApiError::Conflict("parent_missing"));
        }

        let staged = Staged::new(&self.tmp)?;
        let size = self.receive(&staged.0, body).await?;

        let lock = self.lock(user);
        let mut cached = lock.lock().await;
        let used = self.usage_locked(user, &mut cached).await?;
        let old = match tokio::fs::metadata(&target).await {
            Ok(meta) if meta.is_dir() => return Err(ApiError::Conflict("is_directory")),
            Ok(_) if create_only => return Err(ApiError::Exists),
            Ok(meta) => meta.len(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => 0,
            Err(e) => return Err(e.into()),
        };
        let after = used - old.min(used) + size;
        if quota.is_some_and(|quota| after > quota && size > old) {
            return Err(ApiError::QuotaExceeded);
        }
        tokio::fs::create_dir_all(&root).await?;
        // The parent may have been deleted while the upload was arriving.
        if !is_dir(&target.parent().unwrap_or(&root).to_path_buf()).await {
            return Err(ApiError::Conflict("parent_missing"));
        }
        tokio::fs::rename(&staged.0, &target).await?;
        staged.keep();
        *cached = Some(after);
        Ok(())
    }

    async fn receive<S, E>(&self, file: &Path, mut body: S) -> Result<u64, ApiError>
    where
        S: Stream<Item = Result<axum::body::Bytes, E>> + Unpin,
        E: std::fmt::Display,
    {
        let mut out = tokio::fs::File::create(file).await?;
        let mut size = 0u64;
        while let Some(chunk) = body.next().await {
            let chunk = chunk.map_err(|_| ApiError::Invalid("upload_interrupted"))?;
            size += chunk.len() as u64;
            if size > self.max_file {
                return Err(ApiError::TooLarge);
            }
            out.write_all(&chunk).await?;
        }
        out.sync_all().await?;
        Ok(size)
    }

    /// Creates the directory and its parents; existing ones are fine.
    pub async fn make_dir(&self, user: i64, path: &RelPath) -> Result<(), ApiError> {
        let dir = path.under(&self.root(user));
        match tokio::fs::create_dir_all(&dir).await {
            Ok(()) => Ok(()),
            Err(e) if matches!(e.kind(), io::ErrorKind::NotADirectory | io::ErrorKind::AlreadyExists) => {
                Err(ApiError::Conflict("is_file"))
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Deletes a file, or a directory with everything in it. Missing is fine.
    /// Returns whether anything was deleted.
    pub async fn delete(&self, user: i64, path: &RelPath) -> Result<bool, ApiError> {
        if path.is_root() {
            return Err(ApiError::Invalid("invalid_path"));
        }
        let target = path.under(&self.root(user));
        let lock = self.lock(user);
        let mut cached = lock.lock().await;
        let used = self.usage_locked(user, &mut cached).await?;
        let freed = blocking(move || {
            let meta = match std::fs::symlink_metadata(&target) {
                Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => {
                    return Ok(None);
                }
                other => other?,
            };
            if meta.is_dir() {
                let (bytes, _) = tree_size(&target)?;
                std::fs::remove_dir_all(&target)?;
                Ok(Some(bytes))
            } else {
                std::fs::remove_file(&target)?;
                Ok(Some(meta.len()))
            }
        })
        .await?;
        if let Some(bytes) = freed {
            *cached = Some(used.saturating_sub(bytes));
        }
        Ok(freed.is_some())
    }

    /// Size of each top-level folder, for the web UI.
    pub async fn folders(&self, user: i64) -> Result<Vec<FolderUsage>, ApiError> {
        let root = self.root(user);
        blocking(move || {
            let read = match std::fs::read_dir(&root) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
                other => other?,
            };
            let mut out = Vec::new();
            for entry in read {
                let entry = entry?;
                let (bytes, files) = tree_size(&entry.path())?;
                out.push(FolderUsage {
                    name: entry.file_name().to_string_lossy().into_owned(),
                    bytes,
                    files,
                });
            }
            out.sort_by(|a, b| a.name.cmp(&b.name));
            Ok(out)
        })
        .await
    }

    /// Removes everything the user stored.
    pub async fn remove_user(&self, user: i64) -> Result<(), ApiError> {
        let lock = self.lock(user);
        let mut cached = lock.lock().await;
        let root = self.root(user);
        blocking(move || match std::fs::remove_dir_all(&root) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            other => Ok(other?),
        })
        .await?;
        *cached = Some(0);
        Ok(())
    }
}

/// An upload in `tmp/`, removed unless it was moved into place.
struct Staged(PathBuf, bool);

impl Staged {
    fn new(tmp: &Path) -> Result<Self, ApiError> {
        Ok(Self(tmp.join(crate::auth::new_token()?), true))
    }

    fn keep(mut self) {
        self.1 = false;
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if self.1 {
            let _ = std::fs::remove_file(&self.0);
        }
    }
}

async fn is_dir(path: &PathBuf) -> bool {
    tokio::fs::metadata(path).await.is_ok_and(|m| m.is_dir())
}

/// Bytes and number of files below `path` (or of `path` itself, if it is a file).
fn tree_size(path: &Path) -> io::Result<(u64, u64)> {
    let meta = match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((0, 0)),
        other => other?,
    };
    if !meta.is_dir() {
        return Ok((meta.len(), 1));
    }
    let mut total = (0, 0);
    for entry in std::fs::read_dir(path)? {
        let (bytes, files) = tree_size(&entry?.path())?;
        total.0 += bytes;
        total.1 += files;
    }
    Ok(total)
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(ApiError::internal)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_inside_the_tree() {
        assert_eq!(RelPath::parse("/a//b/").unwrap().0, ["a", "b"]);
        assert!(RelPath::parse("").unwrap().is_root());
        assert_eq!(RelPath::parse("RustyBucket/x").unwrap().folder(), Some("RustyBucket"));
        for bad in ["..", "a/../b", "a/./b", "a\\b", "a\0b", "a\nb"] {
            assert!(RelPath::parse(bad).is_err(), "{bad:?}");
        }
        assert!(RelPath::parse(&"x/".repeat(MAX_DEPTH + 1)).is_err());
        assert!(RelPath::parse(&"x".repeat(MAX_SEGMENT + 1)).is_err());
    }
}
