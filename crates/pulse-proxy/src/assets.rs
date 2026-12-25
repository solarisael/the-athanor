use std::{
    io::{self, Read},
    path::Path,
    sync::Arc,
};

use anyhow::{Result, ensure};
use axum::{
    extract::State,
    http::{StatusCode, Uri, header},
    response::IntoResponse,
};
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::{
    ambient_authority,
    fs::{Dir, OpenOptions},
};

use crate::{MAX_OUTPUT, Proxy};

pub(super) fn open(path: &Path) -> Result<Dir> {
    ensure!(
        path.symlink_metadata()?.is_dir(),
        "Pulse assets must be a directory, not a link"
    );
    Ok(Dir::open_ambient_dir(
        path.canonicalize()?,
        ambient_authority(),
    )?)
}

pub(super) async fn serve(
    State(proxy): State<Arc<Proxy>>,
    uri: Uri,
) -> Result<impl IntoResponse, StatusCode> {
    let missing = StatusCode::NOT_FOUND;
    let relative = match uri.path() {
        "/" => "index.html",
        path => path.strip_prefix('/').ok_or(missing)?,
    };
    let mime = match relative.rsplit_once('.') {
        Some((_, "html")) => "text/html; charset=utf-8",
        Some((_, "css")) => "text/css; charset=utf-8",
        Some((_, "js" | "mjs")) => "text/javascript; charset=utf-8",
        Some((_, "svg")) => "image/svg+xml",
        Some((_, "png")) => "image/png",
        _ => return Err(missing),
    };

    if relative.starts_with("api/")
        || relative.contains(['%', '\\', ':'])
        || relative
            .split('/')
            .any(|part| part.is_empty() || part.starts_with('.'))
    {
        return Err(missing);
    }

    let path = relative.to_owned();
    let bytes = tokio::task::spawn_blocking(move || read_asset(&proxy.assets, &path))
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .map_err(|_| missing)?;
    Ok(([(header::CONTENT_TYPE, mime)], bytes))
}

// Open relative to each directory handle, never re-open a checked path by name.
fn read_asset(root: &Dir, path: &str) -> io::Result<Vec<u8>> {
    let mut parts = path.split('/');
    let file = parts.next_back().ok_or(io::ErrorKind::NotFound)?;
    let mut dir = root.try_clone()?;

    for part in parts {
        dir = dir.open_dir_nofollow(part)?;
    }

    if !dir.symlink_metadata(file)?.is_file() {
        return Err(io::ErrorKind::NotFound.into());
    }

    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    let input = dir.open_with(file, &options)?;
    let mut bytes = Vec::new();
    input.take(MAX_OUTPUT as u64 + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}
