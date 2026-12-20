use axum::body::Bytes;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::Path;
use std::sync::Arc;

const MAX_ASSETS: usize = 256;
const MAX_BUILD_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum AssetFault {
    #[error("the compiled UI entry point is missing")]
    MissingIndex,
    #[error("the compiled UI files could not be read")]
    Unavailable,
    #[error("a compiled UI asset has an unsupported name or type")]
    InvalidAsset,
    #[error("the compiled UI exceeds the static asset limit")]
    TooLarge,
}

#[derive(Clone)]
pub struct StaticAssets(Arc<BTreeMap<String, Asset>>);

#[derive(Clone)]
pub(crate) struct Asset {
    pub(crate) body: Bytes,
    pub(crate) content_type: &'static str,
}

impl StaticAssets {
    /// Preload an installed Vite build on a host worker. HTTP requests never
    /// turn paths supplied by a client into filesystem operations.
    pub fn from_vite_directory(root: &Path) -> Result<Self, AssetFault> {
        let index = read(&root.join("index.html"), MAX_BUILD_BYTES).map_err(|error| {
            if error == AssetFault::Unavailable && !root.join("index.html").is_file() {
                AssetFault::MissingIndex
            } else {
                error
            }
        })?;
        let mut bytes_remaining = MAX_BUILD_BYTES.saturating_sub(index.len());
        let mut files = Vec::new();
        let static_dir = root.join("assets");
        match fs::symlink_metadata(&static_dir) {
            Ok(info) if info.is_dir() => {
                for entry in fs::read_dir(static_dir).map_err(|_| AssetFault::Unavailable)? {
                    let entry = entry.map_err(|_| AssetFault::Unavailable)?;
                    let kind = entry.file_type().map_err(|_| AssetFault::Unavailable)?;
                    let name = entry
                        .file_name()
                        .into_string()
                        .map_err(|_| AssetFault::InvalidAsset)?;
                    if !kind.is_file() || !asset_name(&name) {
                        return Err(AssetFault::InvalidAsset);
                    }
                    if content_type(&name).is_none() {
                        continue;
                    }
                    if files.len() == MAX_ASSETS {
                        return Err(AssetFault::TooLarge);
                    }
                    let data = read(&entry.path(), bytes_remaining)?;
                    bytes_remaining -= data.len();
                    files.push((format!("/assets/{name}"), data));
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(AssetFault::Unavailable),
            Ok(_) => return Err(AssetFault::InvalidAsset),
        }

        for name in ["favicon.svg", "favicon.ico", "THIRD-PARTY-NOTICES.md"] {
            let path = root.join(name);
            match fs::symlink_metadata(&path) {
                Ok(info) if info.is_file() => {
                    let data = read(&path, bytes_remaining)?;
                    bytes_remaining -= data.len();
                    files.push((format!("/{name}"), data));
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(_) => return Err(AssetFault::Unavailable),
                Ok(_) => return Err(AssetFault::InvalidAsset),
            }
        }

        Self::from_entries(index, files)
    }

    /// The host can supply a compiled build from an embedded distribution.
    pub fn from_entries(
        index_html: Vec<u8>,
        files: impl IntoIterator<Item = (String, Vec<u8>)>,
    ) -> Result<Self, AssetFault> {
        if index_html.is_empty() {
            return Err(AssetFault::MissingIndex);
        }
        let mut total = index_html.len();
        if total > MAX_BUILD_BYTES {
            return Err(AssetFault::TooLarge);
        }
        let mut assets = BTreeMap::new();
        assets.insert(
            "/".to_owned(),
            Asset {
                body: Bytes::from(index_html),
                content_type: "text/html; charset=utf-8",
            },
        );
        for (path, data) in files {
            if assets.len() > MAX_ASSETS {
                return Err(AssetFault::TooLarge);
            }
            let name = path
                .strip_prefix("/assets/")
                .or_else(|| {
                    matches!(
                        path.as_str(),
                        "/favicon.svg" | "/favicon.ico" | "/THIRD-PARTY-NOTICES.md"
                    )
                    .then(|| &path[1..])
                })
                .filter(|name| asset_name(name))
                .ok_or(AssetFault::InvalidAsset)?;
            let content_type = content_type(name).ok_or(AssetFault::InvalidAsset)?;
            total = total
                .checked_add(data.len())
                .filter(|size| *size <= MAX_BUILD_BYTES)
                .ok_or(AssetFault::TooLarge)?;
            if assets
                .insert(
                    path,
                    Asset {
                        body: Bytes::from(data),
                        content_type,
                    },
                )
                .is_some()
            {
                return Err(AssetFault::InvalidAsset);
            }
        }
        Ok(Self(Arc::new(assets)))
    }

    pub(crate) fn get(&self, path: &str) -> Option<&Asset> {
        self.0.get(if path == "/index.html" { "/" } else { path })
    }
}

fn asset_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
}

fn content_type(name: &str) -> Option<&'static str> {
    match name.rsplit_once('.')?.1 {
        "js" => Some("text/javascript; charset=utf-8"),
        "css" => Some("text/css; charset=utf-8"),
        "svg" => Some("image/svg+xml"),
        "ico" => Some("image/x-icon"),
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "avif" => Some("image/avif"),
        "woff2" => Some("font/woff2"),
        "woff" => Some("font/woff"),
        "md" if name == "THIRD-PARTY-NOTICES.md" => Some("text/plain; charset=utf-8"),
        _ => None,
    }
}

fn read(path: &Path, remaining: usize) -> Result<Vec<u8>, AssetFault> {
    let source = fs::symlink_metadata(path).map_err(|_| AssetFault::Unavailable)?;
    if !source.is_file() {
        return Err(AssetFault::InvalidAsset);
    }
    if source.len() > remaining as u64 {
        return Err(AssetFault::TooLarge);
    }
    let file = File::open(path).map_err(|_| AssetFault::Unavailable)?;
    let mut bytes = Vec::new();
    file.take(remaining as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| AssetFault::Unavailable)?;
    if bytes.len() > remaining {
        return Err(AssetFault::TooLarge);
    }
    Ok(bytes)
}
