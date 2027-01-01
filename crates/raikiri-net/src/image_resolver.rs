//! `ImageResolver` — the `<img>` adapter over resource loading and decoding.

use std::sync::Arc;

use raikiri_traits::vector::VectorImage;
use raikiri_traits::{
    DecodedImage, ImageIntrinsicSize, ImagePixelSource, ImageRasterSize, ImageVectorRequest,
    IntrinsicBox, NetworkProvider, ReplacedResolver, ResolveDisposition, ResolvedIntrinsic,
    ResolverError, ResolverRequest,
};
use url::Url;

use crate::resource_loader::{ResourceLoader, default_object_size};

/// `ReplacedResolver` + `ImagePixelSource` for `<img>` elements.
///
/// Resource loading, URL-scheme handling, source caching, and raster decoding
/// are delegated to separate internal layers. JPEG, GIF, PNG, and WebP bytes
/// are normalized to the shared RGBA8 image contract; SVG sources retain
/// natural metadata and rasterize on demand at the requested paint size.
///
/// When the request carries a [`raikiri_traits::ResourcePolicy`]
/// ([`ResolverRequest::with_policy`]), the fetch goes through
/// the policy checks. The URL and every redirect hop are
/// checked before they are requested, and the response's size and MIME type
/// after; a `data:` URL meets the same scheme, host, size and MIME checks. A
/// policy refusal is a [`ResolverError::Network`] holding a
/// [`raikiri_traits::NetworkError::PolicyViolation`]. The cache below is
/// shared, but each resolve checks cached destinations, MIME and byte
/// counts against the requesting policy. Paint lookups require a successful
/// resolve. Deferred SVG rasters honor the tightest decoded limit seen
/// for that source. Use independent resolvers for independent SVG ceilings.
///
/// Fetch + decode happen synchronously inside [`ReplacedResolver::resolve`];
/// results are cached by URL so later metadata and paint lookups are cache hits.
/// HTTP(S) raster images share a source across absent, empty, or simple ASCII
/// token fragments (letters, digits, `.`, `_`, `~`, `-`). Provider requests keep
/// their original URL; successful raster responses are reused across these aliases.
/// SVG, structured or encoded fragments, other schemes, and redirects ending
/// at such a URL keep their full display identity. Redirect entry URLs remain
/// distinct. Original-URL metadata and paint lookups reach the shared source.
/// Up to four distinct cold URL loads can overlap their network waits. Raster
/// decoding, SVG parsing, and cache publication share the byte budget and are
/// serialized. Duplicate requests share a successful source without consuming
/// another in-flight slot. Pending URL keys count toward the byte budget.
/// Each resolver retains at most 256 sources and accounts for at most 128 MiB
/// of RGBA pixels, URL keys, and SVG source bytes. New resources that exceed
/// either limit return [`ResolverError::Decode`]; existing cache entries remain
/// available. Encoded image inputs are limited to 32 MiB, and SVG rasterization
/// shares the same cache byte budget. An SVG source also answers
/// [`ImagePixelSource::get_vector`] with its scene, kept under that budget too. Parsed SVG trees are temporary, so SVG
/// reference expansion does not create unaccounted retained trees.
pub struct ImageResolver<N> {
    resources: ResourceLoader<N>,
}

impl<N: NetworkProvider> ImageResolver<N> {
    /// Use a fixed font set for both vector and raster SVG images.
    /// Create a fresh resolver for a different font set. The provider
    /// must not call back into this resolver during font selection.
    pub fn new_with_svg_fonts(network: N, fonts: Arc<dyn raikiri_svg::SvgFontSource>) -> Self {
        Self {
            resources: ResourceLoader::with_svg_fonts(network, fonts),
        }
    }

    /// Wraps `network` with raster and SVG image resource loading.
    pub fn new(network: N) -> Self {
        Self {
            resources: ResourceLoader::new(network),
        }
    }
}

impl<N: NetworkProvider> ReplacedResolver for ImageResolver<N> {
    fn resolve(&self, req: ResolverRequest<'_>) -> Result<ResolvedIntrinsic, ResolverError> {
        let source = self.resources.load_source_under(req.url(), req.policy())?;
        let size = default_object_size(source.intrinsic);
        let mut intrinsic = IntrinsicBox::new(size.width, size.height);
        intrinsic.aspect_ratio = source.intrinsic.aspect_ratio;
        Ok(ResolvedIntrinsic::new(intrinsic, ResolveDisposition::Ok))
    }
}

impl<N: NetworkProvider> ImagePixelSource for ImageResolver<N> {
    fn get_decoded(&self, url: &Url) -> Option<Arc<DecodedImage>> {
        let source = self.resources.cached_source(url)?;
        let size = default_object_size(source.intrinsic);
        source.rasterize(size, None)
    }

    fn intrinsic_size(&self, url: &Url) -> Option<ImageIntrinsicSize> {
        Some(self.resources.cached_source(url)?.intrinsic)
    }

    fn decoded_byte_len(&self, url: &Url) -> Option<u64> {
        self.resources.cached_source(url)?.decoded_byte_len()
    }

    fn get_decoded_at_size(
        &self,
        url: &Url,
        size: ImageRasterSize,
        max_output_bytes: Option<u64>,
    ) -> Option<Arc<DecodedImage>> {
        self.resources
            .cached_source(url)?
            .rasterize(size, max_output_bytes)
    }

    fn get_vector(&self, url: &Url, request: &ImageVectorRequest) -> Option<Arc<VectorImage>> {
        self.resources.cached_source(url)?.scene(request.size)
    }
}

#[cfg(test)]
mod tests;
