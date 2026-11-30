//! Hardened same-origin static mount for the Module #4 portal (`/app`).
//!
//! The handler never trusts the request path. It pre-checks raw and percent-decoded
//! segments before touching the disk (S1), re-checks canonical containment after resolving
//! (S2), refuses to disguise a missing asset as the SPA shell (S3), marks only hashed
//! assets immutable (S4), and degrades to a clean 404 when the tree or `index.html` is
//! absent (S5). `/api/*`, `/healthz` and `/readyz` are untouched.

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};

use tokio::io::AsyncReadExt;

use crate::api::state::ApiState;
use crate::assets::WINDOWS_RESERVED_NAMES;

/// URL prefix owned by the portal. API routes never live below it.
pub const PORTAL_PREFIX: &str = "/app";

/// Upper bound for a single static file; the portal ships hashed bundles far below this.
pub const MAX_STATIC_BYTES: u64 = 16 * 1024 * 1024;

/// One static file must be read within this budget; a slow disk never hangs a request.
pub const STATIC_READ_TIMEOUT: Duration = Duration::from_secs(5);

/// Baseline policy for every `/app` response, including 404s.
pub const PORTAL_CSP: &str = "default-src 'self'; img-src 'self' blob:; style-src 'self'; script-src 'self'; connect-src 'self'; font-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

/// Only files under `/app/assets/` are content-addressed by the bundler.
pub const IMMUTABLE_CACHE: &str = "public, max-age=31536000, immutable";

/// The SPA shell and every 404 are never cached.
pub const NO_STORE_CACHE: &str = "no-store";

/// Non-hashed files outside `/app/assets/` may be revalidated cheaply.
pub const NO_CACHE: &str = "no-cache";

const HTML_CONTENT_TYPE: &str = "text/html; charset=utf-8";

/// Extensions treated as static files: a miss returns 404 instead of the SPA shell (S3).
const STATIC_EXTENSIONS: [&str; 23] = [
    "html",
    "htm",
    "js",
    "mjs",
    "css",
    "json",
    "map",
    "svg",
    "png",
    "jpg",
    "jpeg",
    "gif",
    "webp",
    "ico",
    "woff2",
    "woff",
    "ttf",
    "otf",
    "avif",
    "wasm",
    "txt",
    "xml",
    "webmanifest",
];

/// Percent-encoded metacharacters that must never survive a single decode (double encoding).
const ENCODED_FORBIDDEN: [&str; 5] = ["%2e", "%5c", "%00", "%2f", "%3a"];

/// Axum handler shared by `/app`, `/app/` and `/app/{*path}`.
pub async fn serve_portal(State(state): State<ApiState>, uri: Uri) -> Response {
    match state.portal_static_dir.as_deref() {
        Some(root) => serve_from(root, uri.path()).await,
        None => not_found(),
    }
}

async fn serve_from(root: &Path, request_path: &str) -> Response {
    let Some(raw_relative) = portal_relative(request_path) else {
        return not_found();
    };
    // S1: reject traversal markers and Windows/NUL bytes before any disk access.
    if raw_relative_is_unsafe(raw_relative) {
        return not_found();
    }
    let Some(decoded) = percent_decode(raw_relative) else {
        return not_found();
    };
    if decoded_relative_is_unsafe(&decoded) {
        return not_found();
    }
    let Some(relative) = relative_path(&decoded) else {
        return not_found();
    };
    let Ok(canonical_root) = tokio::fs::canonicalize(root).await else {
        // S5: a missing tree is a clean 404, never a panic.
        return not_found();
    };
    let candidate = canonical_root.join(&relative);
    if let Some((path, length)) = resolved_file(&canonical_root, &candidate).await {
        if length > MAX_STATIC_BYTES {
            return not_found();
        }
        let content_type = mime_for(&path);
        let cache = cache_control(&relative, content_type);
        return read_response(&path, content_type, cache).await;
    }
    if expects_file(&relative) {
        // S3: a missing asset must not be answered with the HTML shell.
        return not_found();
    }
    let index = canonical_root.join("index.html");
    let Some((index_path, index_length)) = resolved_file(&canonical_root, &index).await else {
        return not_found();
    };
    if index_length > MAX_STATIC_BYTES {
        return not_found();
    }
    read_response(&index_path, HTML_CONTENT_TYPE, NO_STORE_CACHE).await
}

/// Maps a request path to its portal-relative form, or `None` when outside `/app`.
fn portal_relative(request_path: &str) -> Option<&str> {
    if request_path == PORTAL_PREFIX {
        return Some("");
    }
    request_path.strip_prefix(PORTAL_PREFIX)?.strip_prefix('/')
}

fn raw_relative_is_unsafe(relative: &str) -> bool {
    let lower = relative.to_ascii_lowercase();
    lower.contains("..")
        || lower.contains("%2e")
        || lower.contains("%25")
        || contains_forbidden(relative)
}

fn decoded_relative_is_unsafe(decoded: &str) -> bool {
    let lower = decoded.to_ascii_lowercase();
    decoded.contains("..")
        || contains_forbidden(decoded)
        || ENCODED_FORBIDDEN
            .iter()
            .any(|needle| lower.contains(needle))
}

/// Backslash (U+005C), NUL (U+0000) and colon never belong in a portal path.
fn contains_forbidden(value: &str) -> bool {
    value.contains('\\') || value.contains('\u{0}') || value.contains(':')
}

fn percent_decode(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = hex_value(*bytes.get(index + 1)?)?;
            let low = hex_value(*bytes.get(index + 2)?)?;
            out.push(high * 16 + low);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Keeps only plain file components: no root, no `..`, no `.`, no dotfiles, no device names.
fn relative_path(decoded: &str) -> Option<PathBuf> {
    let mut relative = PathBuf::new();
    for component in Path::new(decoded).components() {
        let Component::Normal(part) = component else {
            return None;
        };
        let name = part.to_str()?;
        if name.starts_with('.') || is_reserved_device_name(name) {
            return None;
        }
        relative.push(part);
    }
    Some(relative)
}

/// `NUL.js` still names the Windows device `NUL`, so the stem decides.
fn is_reserved_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    let stem = stem.to_ascii_lowercase();
    WINDOWS_RESERVED_NAMES.contains(&stem.as_str())
}

/// S2: canonicalise, then require containment inside the canonical root and a regular file.
async fn resolved_file(root: &Path, candidate: &Path) -> Option<(PathBuf, u64)> {
    let canonical = tokio::fs::canonicalize(candidate).await.ok()?;
    if !canonical.starts_with(root) {
        return None;
    }
    let metadata = tokio::fs::metadata(&canonical).await.ok()?;
    if metadata.is_file() {
        Some((canonical, metadata.len()))
    } else {
        None
    }
}

fn expects_file(relative: &Path) -> bool {
    let under_assets = relative
        .components()
        .next()
        .is_some_and(|component| component.as_os_str() == "assets");
    if under_assets {
        return true;
    }
    let Some(extension) = relative.extension().and_then(|value| value.to_str()) else {
        return false;
    };
    let extension = extension.to_ascii_lowercase();
    STATIC_EXTENSIONS.contains(&extension.as_str())
}

/// S4 (v2): HTML is always `no-store`; hashed assets are immutable; the rest revalidates.
fn cache_control(relative: &Path, content_type: &str) -> &'static str {
    if content_type.starts_with("text/html") {
        return NO_STORE_CACHE;
    }
    let under_assets = relative
        .components()
        .next()
        .is_some_and(|component| component.as_os_str() == "assets");
    if under_assets {
        IMMUTABLE_CACHE
    } else {
        NO_CACHE
    }
}

fn mime_for(path: &Path) -> &'static str {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "html" | "htm" => HTML_CONTENT_TYPE,
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// Opens the canonical path once, re-checks it is a regular file of acceptable size, then
/// reads at most `MAX_STATIC_BYTES + 1` inside a timeout. This closes the TOCTOU window left
/// by "stat then read" and never buffers an unbounded file.
async fn read_response(path: &Path, content_type: &'static str, cache: &'static str) -> Response {
    let Ok(file) = tokio::fs::File::open(path).await else {
        return not_found();
    };
    let Ok(metadata) = file.metadata().await else {
        return not_found();
    };
    if !metadata.is_file() || metadata.len() > MAX_STATIC_BYTES {
        return not_found();
    }
    let mut bytes = Vec::new();
    let mut bounded = file.take(MAX_STATIC_BYTES + 1);
    match tokio::time::timeout(STATIC_READ_TIMEOUT, bounded.read_to_end(&mut bytes)).await {
        Ok(Ok(_)) if bytes.len() as u64 <= MAX_STATIC_BYTES => {}
        _ => return not_found(),
    }
    let mut response = Response::new(Body::from(bytes));
    apply_headers(&mut response, content_type, cache);
    response
}

fn not_found() -> Response {
    let mut response = StatusCode::NOT_FOUND.into_response();
    apply_headers(&mut response, "text/plain; charset=utf-8", NO_STORE_CACHE);
    response
}

fn apply_headers(response: &mut Response, content_type: &'static str, cache: &'static str) {
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    headers.insert(
        "content-security-policy",
        HeaderValue::from_static(PORTAL_CSP),
    );
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
}
