//! `FileNetworkProvider` — reads local files for `file://` URLs.
//!
//! Verification-only [`NetworkProvider`] used to exercise the fetch → decode
//! → layout → paint pipeline end to end without a real HTTP client. A real
//! HTTP client is the Consumer's responsibility (see
//! `raikiri_traits::NetworkProvider`'s doc comment) — this type only reads
//! bytes off the local filesystem for `file://` URLs.

use raikiri_traits::{
    FetchOutcome, FetchedResource, NetworkError, NetworkProvider, PolicyViolation, Request,
    ViolationType,
};
use std::io::Read as _;

/// Reads local files for `file://` URLs. Any other scheme is rejected.
#[derive(Debug, Default)]
pub struct FileNetworkProvider;

impl NetworkProvider for FileNetworkProvider {
    fn fetch_one_hop(&self, request: Request) -> Result<FetchOutcome, NetworkError> {
        if request.url.scheme() != "file" {
            return Err(NetworkError::Other(format!(
                "FileNetworkProvider only supports file:// URLs, got: {}",
                request.url
            )));
        }
        let path = request
            .url
            .to_file_path()
            .map_err(|_| NetworkError::Other(format!("invalid file:// URL: {}", request.url)))?;
        let mut bytes = Vec::new();
        let limit = request.max_response_bytes.unwrap_or(u64::MAX);
        std::fs::File::open(&path)
            .and_then(|file| file.take(limit.saturating_add(1)).read_to_end(&mut bytes))
            .map_err(NetworkError::Io)?;
        let actual = bytes.len() as u64;
        if actual > limit {
            return Err(NetworkError::PolicyViolation(Box::new(
                PolicyViolation::new(
                    request.kind,
                    request.url,
                    ViolationType::FetchTooLarge { limit, actual },
                    "file exceeds response byte limit".to_owned(),
                ),
            )));
        }
        // Stylesheet `@import` expansion only inlines responses with a CSS
        // Content-Type. Local `.css` files have no HTTP headers, so infer the
        // type from the extension; every other file keeps the historical
        // image type used by the verification-only image pipeline.
        let content_type = if path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("css"))
        {
            Some("text/css".to_string())
        } else {
            Some("image/png".to_string())
        };
        Ok(FetchOutcome::Body(
            FetchedResource::new(bytes.into(), request.url).content_type(content_type),
        ))
    }
}

#[cfg(test)]
mod tests;
