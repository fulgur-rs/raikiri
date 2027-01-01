//! Renderer-neutral resource configuration shared by parse and render entry points.

use std::collections::HashMap;
use std::fmt;
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use raikiri_style::{
    MAX_PAINTED_BACKGROUND_LAYERS, PageCascadeResult,
    property::{BackgroundImage, DisplayValue, PropertyKey, PropertyValue, Visibility},
};
use raikiri_svg::{SvgDocument, SvgResources, SvgRootStyle, SvgViewport};
use raikiri_traits::vector::VectorImage;
use raikiri_traits::{
    AbortSignal, DecodedImage, ImageIntrinsicSize, ImageRasterSize, ImageVectorRequest,
    NetworkError, NetworkProvider, PolicyViolation, RenderLimits, RenderWarning, ResourceKind,
    ResourcePolicy, ViolationType, WarningKind,
};
use url::Url;

use raikiri_traits::{ImagePixelSource, ReplacedResolver};

use crate::fetch::{
    authored_image_url, get_request, mime_essence, min_limit, policy_violation_warning_kind,
    redacted_url, sanitize_policy_violation, url_policy_violation, url_without_fragment,
};
use crate::svg_fonts::PageSvgFonts;
use crate::{HtmlDocument, ParseOptions};

mod decode;
mod image_cache;
#[cfg(feature = "cache-accounting-diagnostics")]
pub use image_cache::probe::{CacheAccountingCase, CacheAccountingProbe, CacheAccountingResult};
mod network;
mod svg_images;

use decode::{
    BackgroundImageDecodeError, decode_background_raster, default_background_raster_size,
    image_intrinsic_size, push_image_fallback_warning, push_image_limit_warning,
    svg_intrinsic_size,
};
use image_cache::{
    BackgroundInflight, CachedBackgroundImage, CachedBackgroundSource, DecodedImageCache,
    InflightOutcome, InlineImageLease, ProcessDecodeGuard, ProcessImageBudget, SvgDraw,
};
pub(crate) use network::{NetworkFontFaceLoader, ResourceNetworkProvider, SharedFetches};
pub use svg_images::RenderSvgImages;

/// Default maximum response size accepted through [`RenderResources`].
pub const DEFAULT_MAX_RESOURCE_BYTES: u64 = 32 * 1024 * 1024;
/// Default maximum combined response bytes accepted through [`RenderResources`].
pub const DEFAULT_MAX_AGGREGATE_RESOURCE_BYTES: u64 = 128 * 1024 * 1024;
/// Maximum accounted background and SVG data-image bytes retained per resource set.
const DEFAULT_MAX_DECODED_IMAGE_CACHE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_BACKGROUND_IMAGE_ATTEMPTS: usize = 256;

/// The CSS image requests of a document, shared by every layout of it: how
/// many were sent, and the warnings of those that failed.
///
/// A streamed document is laid out again at every checkpoint, and each layout
/// preloads the images of the whole document. Keeping the count and the
/// failures here makes the request limit span the document, and a failed URL
/// is not requested again: a later layout reports the same warnings instead.
///
/// Every layout cascades the document received so far, so a request can be
/// spent on an image that only an earlier, partial cascade selected (for
/// example through `:last-child`). A stream can thus reach the limit sooner
/// than a layout of the whole document at once.
#[derive(Default)]
pub(crate) struct ImageRequests {
    ledger: Mutex<ImageRequestLedger>,
}

#[derive(Default)]
struct ImageRequestLedger {
    attempts: usize,
    failed: HashMap<Url, Vec<RenderWarning>>,
}

impl ImageRequests {
    fn ledger(&self) -> std::sync::MutexGuard<'_, ImageRequestLedger> {
        self.ledger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Whether a request fits the document's request limit.
pub(crate) enum RequestSlot {
    Granted,
    /// The limit was reached; `first` is set for the first refusal of the
    /// layout, which reports it.
    Refused {
        first: bool,
    },
}

/// Whether `warnings`, those of a fetch that left no image, describe a
/// failure that fetching the same URL again would repeat: the request
/// failed, policy refused the URL or its response, or the bytes are not a
/// picture. A limit or time that depends on what else is loading is not
/// lasting.
fn lasting_failure(warnings: &[RenderWarning]) -> bool {
    !warnings.is_empty()
        && warnings.iter().all(|warning| match &warning.kind {
            WarningKind::NetworkFallback { .. } | WarningKind::ResourceFallback { .. } => true,
            WarningKind::PolicyWarning { violation } => !matches!(
                violation.violation_type,
                ViolationType::Timeout | ViolationType::DecodedTooLarge { .. }
            ),
            _ => false,
        })
}

/// The warning kind that reports the image request limit.
pub(crate) fn request_limit_kind() -> WarningKind {
    WarningKind::ResourceLimitExceeded {
        kind: ResourceKind::Image,
        limit: MAX_BACKGROUND_IMAGE_ATTEMPTS as u64,
        actual: MAX_BACKGROUND_IMAGE_ATTEMPTS as u64 + 1,
    }
}

/// The CSS images one layout has preloaded: the URLs it tried, whether it
/// reported the request limit, and the requests of the document it counts
/// with.
#[derive(Default)]
pub(crate) struct ImagePreloads {
    seen: std::collections::HashSet<Url>,
    limit_reported: bool,
    requests: Arc<ImageRequests>,
}

impl ImagePreloads {
    /// Preloads that count with `requests`, which other layouts share.
    pub(crate) fn sharing(requests: Arc<ImageRequests>) -> Self {
        Self {
            requests,
            ..Self::default()
        }
    }

    /// Count one more request against the document's limit.
    pub(crate) fn take_request(&mut self) -> RequestSlot {
        let mut ledger = self.requests.ledger();
        if ledger.attempts < MAX_BACKGROUND_IMAGE_ATTEMPTS {
            ledger.attempts += 1;
            return RequestSlot::Granted;
        }
        let first = !self.limit_reported;
        self.limit_reported = true;
        RequestSlot::Refused { first }
    }

    /// How many requests the document has sent so far.
    #[cfg(test)]
    pub(crate) fn attempts(&self) -> usize {
        self.requests.ledger().attempts
    }

    #[cfg(test)]
    pub(crate) fn set_attempts(&mut self, attempts: usize) {
        self.requests.ledger().attempts = attempts;
    }
}
const MAX_SVG_IMAGE_BYTES: usize = 32 * 1024 * 1024;
/// Network response byte limits for one render operation.
///
/// Each fetch reserves up to its per-request limit from the remaining
/// aggregate budget. A provider should enforce [`raikiri_traits::Request::max_response_bytes`]
/// while reading. The adapter also checks returned bodies and charges their
/// size even on rejection. Requests without remaining capacity fail before I/O.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ResourceLimits {
    /// Maximum response bytes for one request. Defaults to 32 MiB.
    pub max_resource_bytes: Option<u64>,
    /// Maximum response bytes across the stylesheet, font, and image
    /// requests of one document (its parse and its layouts), one streaming
    /// layout, or one [`RenderSvgImages`], together with their inline `data:`
    /// images. Defaults to 128 MiB. Each starts with the whole budget,
    /// however many came before it on the same resource set.
    pub max_aggregate_resource_bytes: Option<u64>,
}

impl Default for ResourceLimits {
    fn default() -> Self {
        Self {
            max_resource_bytes: Some(DEFAULT_MAX_RESOURCE_BYTES),
            max_aggregate_resource_bytes: Some(DEFAULT_MAX_AGGREGATE_RESOURCE_BYTES),
        }
    }
}

impl ResourceLimits {
    /// Create limits with the fail-closed defaults.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the maximum response size. `None` disables this cap.
    pub fn max_resource_bytes(mut self, limit: Option<u64>) -> Self {
        self.max_resource_bytes = limit;
        self
    }

    /// Set the total response-byte budget. `None` disables this cap.
    pub fn max_aggregate_resource_bytes(mut self, limit: Option<u64>) -> Self {
        self.max_aggregate_resource_bytes = limit;
        self
    }
}

/// Consumer-supplied inputs and resource policy shared by parse and render.
///
/// Use the same value with [`crate::parse_html_with_resources`] and
/// [`crate::LayoutOptions::resources`] so both phases share stylesheet
/// sources, base URL, network provider, policy, fonts, resolver, and limits.
/// CSS background sources fetched during rendering are kept in an image cache
/// shared by clones, bounded to 128 MiB of decoded raster data per resource
/// set and 256 MiB retained process-wide across all live sets. An SVG
/// background is kept as its source and parsed again for every size it is
/// drawn at, so each image starts at most 1024 draws in the life of the set,
/// shared by every render that uses it; past that a raster is served from
/// the kept size stretched least to the one asked for, and no further scene
/// is built. One spare raster is drawn for a size no kept raster can stand
/// in for.
///
/// Concurrent renders sharing one security context (clones with the same
/// provider, policy, and limits) coordinate same-URL background fetches through
/// a shared in-flight map keyed by the fragment-stripped URL, so only one
/// provider request runs per URL. Unrelated URLs decode concurrently through a
/// process-wide semaphore with four slots instead of one exclusive mutex.
/// A synchronous decode cannot be interrupted mid-flight: an abort checked
/// before decoding skips the work, while an abort that fires mid-decode runs
/// to completion and may still cache (harmless content-addressed bytes; the
/// overall render still reports aborted). [`ResourcePolicy::decode_timeout`]
/// is enforced by discarding the result after the decode returns. In both
/// timed-out and aborted-during-decode cases the decoder slot is held until
/// that return, so work retains its budget until it stops. Fetch timeouts stay
/// with the consumer provider, which receives the same abort signal on every
/// background request.
///
/// Each document counts the response bytes of its parse and its layouts
/// against its own [`ResourceLimits::max_aggregate_resource_bytes`] budget,
/// and so does each streaming layout and each [`RenderSvgImages`], so one
/// document cannot spend the budget of later or concurrent renders on the
/// same set. A render that waits on a background fetch another render could
/// not afford fetches the image itself under its own budget.
///
/// Renders with the same set also share the decoded forms of `@font-face`
/// WOFF and WOFF2 files, found by their encoded bytes, so a document reuses
/// a font file an earlier render already decoded. Each document still
/// fetches its sources.
///
/// Reconfiguring the provider, policy, replaced-resource source, or resource
/// limits replaces the caches, aggregate budget, and in-flight map, preserving
/// cache and policy isolation; the process-wide decode and retained budgets
/// stay shared because they bound the process, not one security context.
///
/// # Fonts
///
/// Text is laid out with the installed fonts
/// (`raikiri_dom::system_font_collection`) unless a font set is given with
/// [`fonts`](Self::fonts). Paragraphs are only built on several threads with
/// a font set built from bundled fonts only. For deterministic rendering,
/// build the fonts with [`crate::FontCollectionBuilder`], which disables
/// system font discovery by default and applies bundled fonts in a stable
/// fallback order.
#[derive(Clone)]
pub struct RenderResources<'a> {
    /// Shared with the per-operation copies, which never change them.
    extra_stylesheets: Arc<Vec<String>>,
    network: Option<&'a dyn NetworkProvider>,
    policy: Option<&'a dyn ResourcePolicy>,
    base_url: Option<Url>,
    font_collection: Option<shodo::font::FontCollection>,
    /// The faces the SVG images of this set were set in, shared with the font
    /// set given to [`fonts`](Self::fonts).
    svg_faces: Arc<crate::svg_fonts::FaceCache>,
    resolver: Option<&'a (dyn ReplacedResolver + Send + Sync)>,
    image_pixel_source: Option<&'a (dyn ImagePixelSource + Send + Sync)>,
    pub(crate) element_hook: Option<&'a dyn raikiri_traits::ElementHook>,
    render_limits: RenderLimits,
    resource_limits: ResourceLimits,
    border_width_device_scale: Option<f32>,
    budget: Arc<Mutex<u64>>,
    image_cache: Arc<Mutex<DecodedImageCache>>,
    background_inflight: Arc<Mutex<HashMap<Url, Arc<BackgroundInflight>>>>,
    /// Decoded `@font-face` files shared by the renders of this set.
    decoded_fonts: Arc<raikiri_dom::fonts::DecodedFontCache>,
    process_budget: Arc<ProcessImageBudget>,
}

impl fmt::Debug for RenderResources<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RenderResources")
            .field("extra_stylesheet_count", &self.extra_stylesheets.len())
            .field("has_network_provider", &self.network.is_some())
            .field("has_network_policy", &self.policy.is_some())
            .field("base_url", &self.base_url)
            .field("has_font_collection", &self.font_collection.is_some())
            .field("has_replaced_resolver", &self.resolver.is_some())
            .field("has_image_pixel_source", &self.image_pixel_source.is_some())
            .field("has_element_hook", &self.element_hook.is_some())
            .field("render_limits", &self.render_limits)
            .field("resource_limits", &self.resource_limits)
            .field("border_width_device_scale", &self.border_width_device_scale)
            .finish()
    }
}

impl<'a> Default for RenderResources<'a> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a> RenderResources<'a> {
    /// Create a resource configuration with no extra stylesheets or network
    /// provider, default render/resource limits, and the platform font context.
    pub fn new() -> Self {
        let process_budget = ProcessImageBudget::global();
        Self {
            extra_stylesheets: Arc::default(),
            network: None,
            policy: None,
            base_url: None,
            font_collection: None,
            svg_faces: Arc::default(),
            resolver: None,
            image_pixel_source: None,
            element_hook: None,
            render_limits: RenderLimits::default(),
            resource_limits: ResourceLimits::default(),
            border_width_device_scale: None,
            budget: Arc::new(Mutex::new(0)),
            image_cache: Arc::new(Mutex::new(DecodedImageCache::new(Arc::clone(
                &process_budget,
            )))),
            background_inflight: Arc::new(Mutex::new(HashMap::new())),
            decoded_fonts: Arc::default(),
            process_budget,
        }
    }

    fn reset_resource_state(&mut self) {
        self.budget = Arc::new(Mutex::new(0));
        self.image_cache = Arc::new(Mutex::new(DecodedImageCache::new(Arc::clone(
            &self.process_budget,
        ))));
        self.background_inflight = Arc::new(Mutex::new(HashMap::new()));
        self.decoded_fonts = Arc::default();
    }

    #[cfg(test)]
    pub(crate) fn with_test_process_budget(mut self, budget: Arc<ProcessImageBudget>) -> Self {
        self.process_budget = Arc::clone(&budget);
        self.image_cache = Arc::new(Mutex::new(DecodedImageCache::new(budget)));
        self.background_inflight = Arc::new(Mutex::new(HashMap::new()));
        self.budget = Arc::new(Mutex::new(0));
        self
    }

    /// Append a stylesheet source as a user stylesheet.
    pub fn stylesheet(mut self, source: impl Into<String>) -> Self {
        Arc::make_mut(&mut self.extra_stylesheets).push(source.into());
        self
    }

    /// Provide the consumer's synchronous network provider.
    pub fn network_provider(mut self, provider: &'a dyn NetworkProvider) -> Self {
        self.reset_resource_state();
        self.network = Some(provider);
        self
    }

    /// Apply this consumer policy to requests made through this configuration.
    ///
    /// Scheme, host, per-hop redirect, MIME, per-resource-size, and
    /// aggregate-size checks are applied around stylesheet, font, and CSS
    /// background image provider calls. Redirects are driven hop by hop via
    /// [`NetworkProvider::fetch_one_hop`] (not [`NetworkProvider::fetch`],
    /// which would already have followed every hop by the time it returns):
    /// each hop's target is checked against scheme/host policy and
    /// `allow_redirect`/`max_redirect_hops` *before* a request is made to
    /// it. The same scheme/host policy is checked before replaced-resource
    /// resolution, and the resolver is handed the policy through
    /// [`raikiri_traits::ResolverRequest::policy`]: `raikiri_net::ImageResolver`
    /// then checks every redirect hop, the response size and its MIME type
    /// as above, and a refusal it reports ends in the same fallback as a
    /// denied URL. A custom resolver that fetches is expected to do the same.
    /// `max_decoded_bytes(Image)` is checked before paint pixels are
    /// returned. The provider and any custom replaced-resource resolver
    /// remain responsible for transfer-time byte limits and fetch/decode
    /// timeouts because they materialize data before returning.
    pub fn network_policy(mut self, policy: &'a dyn ResourcePolicy) -> Self {
        self.reset_resource_state();
        self.policy = Some(policy);
        self
    }

    /// Offer every element of the parsed document to `hook`, before the
    /// cascade: each element it matches becomes an `<img>` showing the SVG
    /// the hook draws for it, in the element's place. Raikiri gives the
    /// element's attributes and content no meaning of its own; the hook
    /// decides.
    ///
    /// The image keeps the element's `id`, `class`, `style`, `title`, `lang`,
    /// `dir`, `width`, `height` and `aria-label`, and takes its `alt` from
    /// `aria-label`, so selectors and the tagged-PDF alternative text apply
    /// to the picture; `alt` falls back to `title`. The SVG is admitted as an
    /// inline `data:` image is: within [`ResourceLimits`] and the policy's
    /// image byte cap and MIME types (`image/svg+xml`). An element the hook
    /// fails on, or whose picture is not admitted, stays as it is and is
    /// reported as a warning of the parsed document.
    ///
    /// [`parse_html_with_resources`], [`parse_xhtml_with_resources`] and a
    /// [`StreamingLayout`](crate::StreamingLayout) call the hook. A stream
    /// draws an element once its end tag has arrived, and holds the pages
    /// from the element on until then.
    pub fn element_hook(mut self, hook: &'a dyn raikiri_traits::ElementHook) -> Self {
        self.element_hook = Some(hook);
        self
    }

    /// Set the fallback base URL for document-relative resources.
    ///
    /// A valid HTML `<base href>` takes precedence, consistently for stylesheets,
    /// `@font-face`, and replaced elements.
    pub fn base_url(mut self, base_url: Url) -> Self {
        self.base_url = Some(base_url);
        self
    }

    /// Use a font set built from bundled fonts for layout and paint.
    ///
    /// The images cached so far are dropped, because SVG images are set in
    /// these fonts: a clone of a set that changes its fonts neither reuses the
    /// scenes of the original nor lets the original reuse its own.
    pub fn fonts(mut self, fonts: crate::RenderFonts) -> Self {
        self.reset_resource_state();
        self.svg_faces = fonts.svg_faces_shared();
        self.font_collection = Some(fonts.into_collection());
        self
    }

    /// The root fonts for external SVG images. A resolver holding these
    /// fonts should be recreated whenever the font set changes.
    pub fn svg_fonts(&self) -> crate::RenderFonts {
        crate::RenderFonts::from_parts(self.inline_engine_fonts(), self.svg_faces.clone())
    }

    /// The font layer text is laid out with: the layer of the font set given
    /// to [`fonts`](Self::fonts), or the process-wide layer of the installed
    /// fonts (`raikiri_dom::system_font_collection`).
    pub fn inline_engine_fonts(&self) -> shodo::font::FontCollection {
        self.font_collection
            .clone()
            .unwrap_or_else(raikiri_dom::system_font_collection)
    }

    /// Set the limits used when parsing HTML.
    pub fn render_limits(mut self, limits: RenderLimits) -> Self {
        self.render_limits = limits;
        self
    }

    /// Set response-size limits for stylesheet, font, and image requests.
    pub fn resource_limits(mut self, limits: ResourceLimits) -> Self {
        self.reset_resource_state();
        self.resource_limits = limits;
        self
    }

    /// Set the raster output scale used when computing border widths and table spacing.
    ///
    /// For example, `1.0` means one device pixel per CSS pixel and `2.0`
    /// means two device pixels per CSS pixel. `None` preserves fractional
    /// lengths for output-neutral and vector consumers. Table gaps may round
    /// down to zero; border widths use their separate minimum-pixel rule.
    pub fn border_width_device_scale(mut self, scale: Option<f32>) -> Self {
        self.border_width_device_scale = scale;
        self
    }

    /// Use one cache/provider object for replaced-element sizing and paint pixels.
    ///
    /// The same object is retained as both the layout resolver and the
    /// paint-time pixel source. This matches the intended cache lifetime across
    /// layout and downstream page-fragment painting.
    pub fn replaced_resource_provider<R>(mut self, provider: &'a R) -> Self
    where
        R: ReplacedResolver + ImagePixelSource + Send + Sync + 'a,
    {
        self.reset_resource_state();
        self.resolver = Some(provider);
        self.image_pixel_source = Some(provider);
        self
    }

    /// Set the intrinsic-size resolver when paint pixels are supplied elsewhere.
    pub fn replaced_resolver<R>(mut self, resolver: &'a R) -> Self
    where
        R: ReplacedResolver + Send + Sync + 'a,
    {
        self.resolver = Some(resolver);
        self
    }

    /// Set a separate paint-time image source.
    pub fn image_pixel_source<I>(mut self, source: &'a I) -> Self
    where
        I: ImagePixelSource + Send + Sync + 'a,
    {
        self.reset_resource_state();
        self.image_pixel_source = Some(source);
        self
    }

    /// The font layer given with [`fonts`](Self::fonts); `None` when text is
    /// laid out with the installed fonts.
    pub fn font_collection_ref(&self) -> Option<&shodo::font::FontCollection> {
        self.font_collection.as_ref()
    }

    /// The combined configured image source and CSS background cache for painting.
    ///
    /// This source is always available because it also exposes the shared
    /// CSS background cache, including data URLs preloaded without a network
    /// provider.
    pub fn image_pixel_source_ref(&self) -> Option<&dyn ImagePixelSource> {
        Some(self as &dyn ImagePixelSource)
    }

    pub(crate) fn extra_stylesheets(&self) -> Vec<&str> {
        self.extra_stylesheets.iter().map(String::as_str).collect()
    }

    pub(crate) fn parse_options<'b>(
        &'b self,
        extra_stylesheets: &'b [&'b str],
        network: Option<&'b dyn NetworkProvider>,
    ) -> ParseOptions<'b> {
        ParseOptions {
            extra_stylesheets,
            network,
            base_url: self.base_url.clone(),
        }
    }

    /// The font layer given to [`fonts`](Self::fonts), if any.
    pub(crate) fn configured_fonts(&self) -> Option<shodo::font::FontCollection> {
        self.font_collection.clone()
    }

    pub(crate) fn parse_limits(&self) -> RenderLimits {
        self.render_limits.clone()
    }

    pub(crate) fn configured_border_width_device_scale(&self) -> Option<f32> {
        self.border_width_device_scale
    }

    pub(crate) fn fallback_base_url(&self) -> Option<&Url> {
        self.base_url.as_ref()
    }

    pub(crate) fn policy(&self) -> Option<&dyn ResourcePolicy> {
        self.policy
    }

    pub(crate) fn resolver(&self) -> Option<&(dyn ReplacedResolver + Send + Sync)> {
        self.resolver
    }

    pub(crate) fn raw_image_pixel_source(&self) -> Option<&(dyn ImagePixelSource + Send + Sync)> {
        self.image_pixel_source
    }

    /// A copy for one document, stream, or SVG picture source: it keeps this
    /// set's configuration, image cache, and in-flight fetches, and counts
    /// response bytes against a budget of its own.
    pub(crate) fn for_operation(&self) -> Self {
        self.sharing_budget(Arc::default())
    }

    /// A copy that counts response bytes against `budget`.
    pub(crate) fn sharing_budget(&self, budget: Arc<Mutex<u64>>) -> Self {
        let mut operation = self.clone();
        operation.budget = budget;
        operation
    }

    /// Decoded `@font-face` files kept across the renders of this set.
    pub(crate) fn decoded_fonts(&self) -> Arc<raikiri_dom::fonts::DecodedFontCache> {
        Arc::clone(&self.decoded_fonts)
    }

    pub(crate) fn network_adapter(&self) -> Option<ResourceNetworkProvider<'a>> {
        self.network.map(|inner| ResourceNetworkProvider {
            inner,
            policy: self.policy,
            limits: self.resource_limits,
            budget: Arc::clone(&self.budget),
        })
    }

    fn acquire_decode_permit(&self) -> ProcessDecodeGuard {
        self.process_budget.acquire()
    }

    fn cache_image_source(
        &self,
        url: Url,
        source: CachedBackgroundSource,
    ) -> Result<(), (u64, u64)> {
        self.image_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert_source(url, source)
    }

    fn cache_image_raster(
        &self,
        url: Url,
        source: CachedBackgroundSource,
        size: ImageRasterSize,
        image: Arc<DecodedImage>,
    ) -> Result<(), (u64, u64)> {
        self.image_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert_raster(url, source, size, image)
    }

    fn image_cache_effective_remaining(&self, url: &Url) -> u64 {
        let (per_available, prior, entry) = {
            let cache = self
                .image_cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (
                cache.remaining_for(url),
                cache.prior_bytes(url),
                cache.new_raster_entry_bytes(url),
            )
        };
        // A new entry also pays for its key and metadata when it is kept.
        per_available
            .min(self.process_budget.available_for(prior))
            .saturating_sub(entry)
    }

    fn inline_image_remaining(&self) -> u64 {
        let remaining = self
            .image_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .inline_remaining();
        remaining.min(self.process_budget.available_for(0))
    }

    fn cached_scene(&self, url: &Url, size: ImageRasterSize) -> Option<Arc<VectorImage>> {
        self.image_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .scene(url, size)
    }

    fn is_raster_only(&self, url: &Url) -> bool {
        self.image_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_raster_only(url)
    }

    fn take_svg_draw(&self, url: &Url, raster: Option<(ImageRasterSize, Option<u64>)>) -> SvgDraw {
        self.image_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take_svg_draw(url, raster)
    }

    fn mark_raster_only(&self, url: Url) {
        self.image_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .mark_raster_only(url);
    }

    fn cache_image_scene(&self, url: Url, size: ImageRasterSize, scene: Arc<VectorImage>) {
        self.image_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert_scene(url, size, scene);
    }

    fn cached_background_image(&self, url: &Url) -> Option<CachedBackgroundImage> {
        self.image_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entries
            .get(url)
            .cloned()
    }

    fn image_policy_limit(&self) -> Option<u64> {
        self.policy
            .and_then(|policy| policy.max_decoded_bytes(ResourceKind::Image))
    }

    fn decode_deadline(&self) -> Option<std::time::Duration> {
        self.policy
            .map(|policy| policy.decode_timeout(ResourceKind::Image))
    }

    fn join_background_inflight(&self, url: &Url) -> (Arc<BackgroundInflight>, bool) {
        let mut map = self
            .background_inflight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(entry) = map.get(url) {
            return (Arc::clone(entry), false);
        }
        let entry = Arc::new(BackgroundInflight::new());
        map.insert(url.clone(), Arc::clone(&entry));
        (entry, true)
    }

    fn finish_background_inflight(
        &self,
        url: &Url,
        entry: &Arc<BackgroundInflight>,
        outcome: InflightOutcome,
    ) {
        // Leave the map before waking the waiters: a waiter that has to fetch
        // the image itself looks the URL up again at once, and must not find
        // this finished entry and wait on it again.
        self.background_inflight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(url);
        entry.finish(outcome);
    }

    fn decode_timed_out(&self, elapsed: std::time::Duration) -> bool {
        self.decode_deadline()
            .is_some_and(|timeout| elapsed >= timeout)
    }

    fn abort_warning(&self, url: &Url) -> RenderWarning {
        RenderWarning::new(
            WarningKind::ResourceFallback {
                kind: ResourceKind::Image,
                url: Some(redacted_url(url)),
            },
            "CSS background image decode was aborted; the image was skipped".into(),
        )
    }

    fn timeout_warning(&self, url: &Url) -> RenderWarning {
        let violation = PolicyViolation::new(
            ResourceKind::Image,
            url.clone(),
            ViolationType::Timeout,
            "CSS background image decode exceeded its time budget".to_owned(),
        );
        RenderWarning::new(
            WarningKind::PolicyWarning {
                violation: sanitize_policy_violation(violation),
            },
            "CSS background image decode timed out; the image was skipped".into(),
        )
    }

    /// Preload the element and page-context background images of one full
    /// cascade, in that order.
    #[cfg(test)]
    pub(crate) fn preload_background_images(
        &self,
        cascade: &raikiri_style::CascadeResult,
        warnings: &SharedRenderWarnings,
        preloads: &mut ImagePreloads,
        signal: Option<&AbortSignal>,
    ) {
        self.preload_element_background_images(cascade, None, warnings, preloads, signal);
        self.preload_page_context_background_images(
            &cascade.page,
            None,
            warnings,
            preloads,
            signal,
        );
    }

    /// Preload the CSS background and border images of rendered elements and
    /// their generated pseudo-elements.
    ///
    /// Element computed values do not depend on the page query, so a paged
    /// caller scans them once and then calls
    /// [`Self::preload_page_context_background_images`] per page. `preloads`
    /// is shared across those calls so deduplication and the request limit
    /// span the whole document.
    pub(crate) fn preload_element_background_images(
        &self,
        cascade: &raikiri_style::CascadeResult,
        base_url: Option<&Url>,
        warnings: &SharedRenderWarnings,
        preloads: &mut ImagePreloads,
        signal: Option<&AbortSignal>,
    ) {
        // Generated pseudo-elements carry their own styles; visit them by
        // owner node and pseudo name so attempt order stays deterministic.
        // A pseudo-element that generates no box paints nothing, so its
        // images are not fetched.
        let mut pseudo: Vec<_> = cascade
            .pseudo
            .iter()
            .filter(|((node, pseudo), computed)| {
                pseudo_generates_box(cascade, node.0, *pseudo, computed)
            })
            .collect();
        pseudo.sort_by_cached_key(|((node, pseudo), _)| (*node, format!("{pseudo:?}")));
        let raw_urls = cascade
            .computed
            .iter()
            .chain(pseudo.into_iter().map(|(_, computed)| computed.as_ref()))
            .filter(|computed| {
                !matches!(
                    computed.display,
                    DisplayValue::None | DisplayValue::Contents
                ) && computed.opacity > 0.0
            })
            // Every painted background layer, top first, then the border
            // image, of a visible box, and the mask image of any box: a mask
            // also applies to the visible descendants of a hidden box.
            // Layers under the painted ones are never drawn, so they do not
            // spend the shared request budget.
            .flat_map(|computed| {
                let visible = computed.visibility == Visibility::Visible;
                computed
                    .background_images()
                    .take(if visible {
                        MAX_PAINTED_BACKGROUND_LAYERS
                    } else {
                        0
                    })
                    .chain(visible.then_some(&computed.border_image.source))
                    .chain(computed.mask_images().take(MAX_PAINTED_BACKGROUND_LAYERS))
            })
            .filter_map(background_url)
            // A fragment alone names a `<mask>` element of the document, not
            // an image to fetch.
            .filter(|url| !url.starts_with('#'));
        self.preload_background_urls(raw_urls, base_url, warnings, preloads, signal);
    }

    /// Fetch image markers and the images of in-flow `::before` and `::after`
    /// content before layout because their dimensions affect lines.
    pub(crate) fn preload_list_marker_images(
        &self,
        cascade: &raikiri_style::CascadeResult,
        base_url: Option<&Url>,
        warnings: &SharedRenderWarnings,
        preloads: &mut ImagePreloads,
        signal: Option<&AbortSignal>,
    ) {
        let urls: Vec<String> = cascade
            .computed
            .iter()
            .enumerate()
            .filter(|(element, _)| {
                raikiri_dom::generated_content::marker_is_enabled(cascade, *element)
                    && cascade
                        .pseudo
                        .get(&(
                            raikiri_style::StyleNodeId::new(*element as u64),
                            raikiri_style::PseudoElem::Marker,
                        ))
                        .is_none_or(|marker| marker.content.is_empty())
            })
            .filter_map(|(_, cv)| {
                let raw = cv.list_style_image.url()?;
                authored_image_url(raw, base_url).map(|url| url.to_string())
            })
            .collect();
        // Generated content in owner and pseudo order, so attempt order stays
        // deterministic.
        let mut pseudos: Vec<_> = cascade
            .pseudo
            .iter()
            .filter(|((node, pseudo), _)| {
                matches!(
                    pseudo,
                    raikiri_style::PseudoElem::Before | raikiri_style::PseudoElem::After
                ) && usize::try_from(node.0).is_ok_and(|element| {
                    raikiri_dom::generated_content::is_laid_out_generated_content(
                        cascade, element, *pseudo,
                    )
                })
            })
            .collect();
        pseudos.sort_by_key(|((node, pseudo), _)| {
            (*node, *pseudo == raikiri_style::PseudoElem::After)
        });
        let content_urls = pseudos.into_iter().flat_map(|(_, computed)| {
            computed
                .content
                .iter()
                .filter_map(|component| match component {
                    raikiri_style::property::ContentComponent::Image { url, .. } => {
                        Some(url.as_str())
                    }
                    _ => None,
                })
                .take(raikiri_dom::generated_content::MAX_GENERATED_IMAGES)
        });
        // The images that give floats their shapes.
        let shape_urls = cascade
            .computed
            .iter()
            .filter_map(|cv| match &cv.shape_outside {
                raikiri_style::property::ShapeOutside::Image(image)
                    if cv.float != raikiri_style::property::FloatValue::None =>
                {
                    image.url().map(|url| url.as_str())
                }
                _ => None,
            });
        self.preload_background_urls(
            urls.iter()
                .map(String::as_str)
                .chain(content_urls)
                .chain(shape_urls),
            base_url,
            warnings,
            preloads,
            signal,
        );
    }

    /// Preload the page-context and page-margin-box background images of one
    /// page, and its border image, then the images the margin boxes show with
    /// `content`. Returns the authored URLs of the latter, which the document
    /// needs to size them (see `Document::prepare_margin_box_image_urls`).
    pub(crate) fn preload_page_context_background_images(
        &self,
        page: &PageCascadeResult,
        base_url: Option<&Url>,
        warnings: &SharedRenderWarnings,
        preloads: &mut ImagePreloads,
        signal: Option<&AbortSignal>,
    ) -> Vec<String> {
        // The cascaded rule of each margin box slot, with `var()` substituted.
        let mut margin_box_rules: Vec<raikiri_style::PageMarginBoxCascadeResult> = Vec::new();
        for rule in page.margin_boxes() {
            if !margin_box_rules
                .iter()
                .any(|cascaded| cascaded.slot == rule.slot)
            {
                margin_box_rules.extend(page.cascade_margin_box(rule.slot));
            }
        }
        let mut raw_urls: Vec<&str> = Vec::new();
        if let Some(PropertyValue::BackgroundImage(images)) =
            page.declarations().get(&PropertyKey::BackgroundImage)
        {
            raw_urls.extend(
                images
                    .iter()
                    .take(MAX_PAINTED_BACKGROUND_LAYERS)
                    .filter_map(background_url),
            );
        }
        if let Some(PropertyValue::BorderImageSource(image)) =
            page.declarations().get(&PropertyKey::BorderImageSource)
        {
            raw_urls.extend(background_url(image));
        }
        for rule in &margin_box_rules {
            let winning_background = rule
                .declarations
                .iter()
                .rfind(|declaration| declaration.value().key() == PropertyKey::BackgroundImage);
            if let Some(PropertyValue::BackgroundImage(images)) =
                winning_background.map(|declaration| declaration.value())
            {
                raw_urls.extend(
                    images
                        .iter()
                        .take(MAX_PAINTED_BACKGROUND_LAYERS)
                        .filter_map(background_url),
                );
            }
        }
        // Content images follow the backgrounds, so they do not change which
        // backgrounds the request limit lets through.
        let content_urls = raikiri_dom::margin_box_content_image_urls(&margin_box_rules);
        self.preload_background_urls(
            raw_urls
                .into_iter()
                .chain(content_urls.iter().map(String::as_str)),
            base_url,
            warnings,
            preloads,
            signal,
        );
        content_urls
    }

    /// Fetch and decode CSS background images ahead of paint.
    ///
    /// Callers pass every layer's URL; the shared request limit and decode
    /// budgets bound the work however many layers a declaration lists.
    ///
    /// Computed `url()` values are kept as authored, so a relative URL is
    /// resolved here against the document base URL, as list-marker images
    /// are. Paint looks the image up by the same absolute URL.
    fn preload_background_urls<'u>(
        &self,
        raw_urls: impl IntoIterator<Item = &'u str>,
        base_url: Option<&Url>,
        warnings: &SharedRenderWarnings,
        preloads: &mut ImagePreloads,
        signal: Option<&AbortSignal>,
    ) {
        for raw_url in raw_urls {
            if signal.is_some_and(|signal| signal.is_aborted()) {
                break;
            }
            let Some(original_url) = authored_image_url(raw_url, base_url) else {
                continue;
            };
            if original_url.cannot_be_a_base() && original_url.scheme() != "data" {
                continue;
            }
            let url = url_without_fragment(&original_url);
            if !preloads.seen.insert(url.clone()) {
                continue;
            }
            if let Some(violation_type) = self
                .policy
                .and_then(|policy| url_policy_violation(policy, &original_url, ResourceKind::Image))
            {
                let violation = PolicyViolation::new(
                    ResourceKind::Image,
                    original_url.clone(),
                    violation_type,
                    "CSS background image URL denied by resource policy".to_owned(),
                );
                push_resource_warning(
                    warnings,
                    RenderWarning::new(
                        WarningKind::PolicyWarning {
                            violation: sanitize_policy_violation(violation),
                        },
                        "CSS background image was denied by the resource policy".into(),
                    ),
                );
                continue;
            }
            if self
                .image_pixel_source
                .is_some_and(|source| source.intrinsic_size(&original_url).is_some())
            {
                continue;
            }
            if self.cached_background_image(&url).is_some() {
                continue;
            }
            // An earlier layout of the document requested this URL and it
            // failed: report what it reported rather than ask again.
            if let Some(earlier) = preloads.requests.ledger().failed.get(&url) {
                for warning in earlier {
                    push_resource_warning(warnings, warning.clone());
                }
                continue;
            }
            match preloads.take_request() {
                RequestSlot::Granted => {}
                RequestSlot::Refused { first } => {
                    if first {
                        push_resource_warning(
                            warnings,
                            RenderWarning::new(
                                request_limit_kind(),
                                "CSS background image request limit was reached".into(),
                            ),
                        );
                    }
                    continue;
                }
            }
            let fetch_warnings = SharedRenderWarnings::default();
            let own = self.fetch_background_image(url.clone(), &fetch_warnings, signal);
            let reported = std::mem::take(
                &mut *fetch_warnings
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            );
            for warning in &reported {
                push_resource_warning(warnings, warning.clone());
            }
            // Only a failure that asking again would repeat is kept. An
            // aborted fetch, one that ran under another caller's signal, or
            // one that ran out of a shared budget or time says nothing lasting
            // about the URL, so a later layout may ask again; the request
            // limit still bounds how often.
            let aborted = signal.is_some_and(|signal| signal.is_aborted());
            if own
                && !aborted
                && lasting_failure(&reported)
                && self.cached_background_image(&url).is_none()
            {
                preloads.requests.ledger().failed.insert(url, reported);
            }
        }
    }

    /// Fetch and decode one background image unless the cache holds it.
    /// Returns false when the outcome came from a fetch that another caller
    /// had in flight, which ran under that caller's signal.
    fn fetch_background_image(
        &self,
        url: Url,
        warnings: &SharedRenderWarnings,
        signal: Option<&AbortSignal>,
    ) -> bool {
        // A render waiting on a fetch that another budget refused goes round
        // again: this budget may afford the image, and the waiters take turns
        // owning the next fetch.
        let entry = loop {
            if self.cached_background_image(&url).is_some() {
                return true;
            }
            if url.scheme() == "data" {
                let Some((bytes, content_type)) = self.decode_data_background_image(&url, warnings)
                else {
                    return true;
                };
                if let Some(warning) =
                    self.decode_and_cache_bytes(url, bytes, Some(content_type), signal)
                {
                    push_resource_warning(warnings, warning);
                }
                return true;
            }
            let (entry, is_owner) = self.join_background_inflight(&url);
            if is_owner {
                break entry;
            }
            let warning = match entry.wait_for_done() {
                InflightOutcome::Done(warning) => warning,
                InflightOutcome::OverBudget { budget, .. }
                    if !Arc::ptr_eq(&budget, &self.budget) =>
                {
                    continue;
                }
                InflightOutcome::OverBudget { warning, .. } => Some(warning),
            };
            if let Some(warning) = warning {
                push_resource_warning(warnings, warning);
            }
            return false;
        };
        let (warning, over_budget) = self.fetch_and_decode_network_owned(url.clone(), signal);
        if let Some(warning) = &warning {
            push_resource_warning(warnings, warning.clone());
        }
        let outcome = match warning {
            Some(warning) if over_budget => InflightOutcome::OverBudget {
                warning,
                budget: Arc::clone(&self.budget),
            },
            warning => InflightOutcome::Done(warning),
        };
        self.finish_background_inflight(&url, &entry, outcome);
        true
    }

    /// Fetch and decode one network background image, returning the warning
    /// that explains a skipped image, which the caller reports, and whether
    /// this operation's response byte budget refused it.
    fn fetch_and_decode_network_owned(
        &self,
        url: Url,
        signal: Option<&AbortSignal>,
    ) -> (Option<RenderWarning>, bool) {
        if signal.is_some_and(|signal| signal.is_aborted()) {
            return (Some(self.abort_warning(&url)), false);
        }
        let Some(network) = self.network_adapter() else {
            let warning = RenderWarning::new(
                WarningKind::NetworkFallback {
                    url: redacted_url(&url),
                },
                "CSS background image was skipped because no network provider is configured".into(),
            );
            return (Some(warning), false);
        };
        let fetched = match network.fetch(get_request(url.clone(), ResourceKind::Image, signal)) {
            Ok(fetched) => fetched,
            Err(NetworkError::PolicyViolation(violation)) => {
                let warning = RenderWarning::new(
                    policy_violation_warning_kind(&violation, ResourceKind::Image),
                    "CSS background image was denied by the resource policy".into(),
                );
                return (
                    Some(warning),
                    violation.details == network::AGGREGATE_REFUSAL,
                );
            }
            Err(NetworkError::Aborted) => {
                return (
                    Some(RenderWarning::new(
                        WarningKind::NetworkFallback {
                            url: redacted_url(&url),
                        },
                        "CSS background image fetch was aborted; the image was skipped".into(),
                    )),
                    false,
                );
            }
            Err(_) => {
                return (
                    Some(RenderWarning::new(
                        WarningKind::NetworkFallback {
                            url: redacted_url(&url),
                        },
                        "CSS background image fetch failed; the image was skipped".into(),
                    )),
                    false,
                );
            }
        };
        let warning =
            self.decode_and_cache_bytes(url, fetched.bytes.to_vec(), fetched.content_type, signal);
        (warning, false)
    }

    /// Decode and cache one background image, returning the warning that
    /// explains a skipped image; the caller reports it.
    fn decode_and_cache_bytes(
        &self,
        url: Url,
        bytes: Vec<u8>,
        content_type: Option<String>,
        signal: Option<&AbortSignal>,
    ) -> Option<RenderWarning> {
        if signal.is_some_and(|signal| signal.is_aborted()) {
            return Some(self.abort_warning(&url));
        }
        let is_svg = content_type.as_deref().is_some_and(|content_type| {
            mime_essence(content_type).eq_ignore_ascii_case("image/svg+xml")
        }) || url.path().to_ascii_lowercase().ends_with(".svg");
        let start = Instant::now();
        let _permit = self.acquire_decode_permit();
        if is_svg {
            self.decode_svg_background(url, &bytes, start)
        } else {
            self.decode_raster_background(url, &bytes, start)
        }
    }

    /// Parse and cache one SVG background image, returning the warning that
    /// explains a skipped image. `start` is when its decode began, for the
    /// decode timeout.
    fn decode_svg_background(
        &self,
        url: Url,
        bytes: &[u8],
        start: Instant,
    ) -> Option<RenderWarning> {
        if bytes.len() > MAX_SVG_IMAGE_BYTES {
            return Some(RenderWarning::new(
                WarningKind::ResourceLimitExceeded {
                    kind: ResourceKind::Image,
                    limit: MAX_SVG_IMAGE_BYTES as u64,
                    actual: bytes.len() as u64,
                },
                "SVG background image exceeded its input byte limit".into(),
            ));
        }
        match SvgDocument::parse(bytes) {
            Ok(document) => {
                if self.decode_timed_out(start.elapsed()) {
                    return Some(self.timeout_warning(&url));
                }
                self.cache_image_source(url, CachedBackgroundSource::Svg(Arc::new(document)))
                    .err()
                    .map(|(limit, actual)| {
                        RenderWarning::new(
                            WarningKind::ResourceLimitExceeded {
                                kind: ResourceKind::Image,
                                limit,
                                actual,
                            },
                            "SVG background source exceeded its cache byte budget".into(),
                        )
                    })
            }
            Err(_) => Some(RenderWarning::new(
                WarningKind::ResourceFallback {
                    kind: ResourceKind::Image,
                    url: Some(redacted_url(&url)),
                },
                "CSS background SVG could not be parsed; the image was skipped".into(),
            )),
        }
    }

    /// Decode and cache one raster background image, returning the warning
    /// that explains a skipped image. `start` is when its decode began, for the
    /// decode timeout.
    fn decode_raster_background(
        &self,
        url: Url,
        bytes: &[u8],
        start: Instant,
    ) -> Option<RenderWarning> {
        let effective = self.image_cache_effective_remaining(&url);
        let output_limit = self.image_policy_limit().unwrap_or(u64::MAX).min(effective);
        match decode_background_raster(bytes, output_limit) {
            Ok(image) => {
                if self.decode_timed_out(start.elapsed()) {
                    return Some(self.timeout_warning(&url));
                }
                let width = image.width as f32;
                let height = image.height as f32;
                let image = Arc::new(image);
                if let Err((limit, actual)) = self.cache_image_raster(
                    url.clone(),
                    CachedBackgroundSource::Raster(image.clone()),
                    ImageRasterSize { width, height },
                    image,
                ) {
                    return Some(RenderWarning::new(
                        WarningKind::ResourceLimitExceeded {
                            kind: ResourceKind::Image,
                            limit,
                            actual,
                        },
                        "decoded CSS background image exceeded its cache byte limit".into(),
                    ));
                }
                None
            }
            Err(error) => Some(self.decode_failure_warning(&url, error, start)),
        }
    }

    /// The warning that explains an image whose decode failed with `error`,
    /// or that was too slow to decode. `start` is when its decode began.
    fn decode_failure_warning(
        &self,
        url: &Url,
        error: BackgroundImageDecodeError,
        start: Instant,
    ) -> RenderWarning {
        match error {
            BackgroundImageDecodeError::DecodedTooLarge { limit, actual } => RenderWarning::new(
                WarningKind::ResourceLimitExceeded {
                    kind: ResourceKind::Image,
                    limit,
                    actual,
                },
                "decoded CSS background image exceeded its per-image or cache byte limit".into(),
            ),
            BackgroundImageDecodeError::Decode => {
                if self.decode_timed_out(start.elapsed()) {
                    return self.timeout_warning(url);
                }
                RenderWarning::new(
                    WarningKind::ResourceFallback {
                        kind: ResourceKind::Image,
                        url: Some(redacted_url(url)),
                    },
                    "CSS background image could not be decoded; the image was skipped".into(),
                )
            }
        }
    }

    /// Decode one raster image of at most `output_limit` decoded bytes,
    /// returning the (boxed, as warnings are large) warning that explains an
    /// image that is skipped. `start` is when its decode began, for the
    /// decode timeout. Nothing is cached.
    fn decode_raster_image(
        &self,
        url: &Url,
        bytes: &[u8],
        start: Instant,
        output_limit: u64,
    ) -> Result<Arc<DecodedImage>, Box<RenderWarning>> {
        let image = decode_background_raster(bytes, output_limit)
            .map_err(|error| Box::new(self.decode_failure_warning(url, error, start)))?;
        if self.decode_timed_out(start.elapsed()) {
            return Err(Box::new(self.timeout_warning(url)));
        }
        Ok(Arc::new(image))
    }

    /// Decode the payload of one inline `data:` background image, pushing a
    /// warning and returning `None` when a check refuses it.
    fn decode_data_background_image(
        &self,
        url: &Url,
        warnings: &SharedRenderWarnings,
    ) -> Option<(Vec<u8>, String)> {
        self.check_inline_image_url(url, warnings)?;
        let (bytes, mime) = decode_inline_image_payload(url, warnings)?;
        let actual = bytes.len() as u64;
        self.check_inline_image_size(actual, warnings)?;
        self.check_inline_image_mime(url, &mime, warnings)?;
        self.charge_inline_image_budget(actual, warnings)?;
        Some((bytes, mime))
    }

    /// `None` after a warning when the resource policy denies the inline
    /// image URL.
    fn check_inline_image_url(&self, url: &Url, warnings: &SharedRenderWarnings) -> Option<()> {
        let violation_type = self
            .policy
            .and_then(|policy| url_policy_violation(policy, url, ResourceKind::Image));
        if let Some(violation_type) = violation_type {
            let violation = PolicyViolation::new(
                ResourceKind::Image,
                url.clone(),
                violation_type,
                "inline image URL denied by resource policy".to_owned(),
            );
            push_resource_warning(
                warnings,
                RenderWarning::new(
                    WarningKind::PolicyWarning {
                        violation: sanitize_policy_violation(violation),
                    },
                    "CSS background image was denied by the resource policy".into(),
                ),
            );
            return None;
        }
        Some(())
    }

    /// `None` after a warning when the decoded payload is over the per-response
    /// byte limit.
    fn check_inline_image_size(&self, actual: u64, warnings: &SharedRenderWarnings) -> Option<()> {
        let limit = min_limit(
            self.resource_limits.max_resource_bytes,
            self.policy
                .and_then(|policy| policy.max_fetch_bytes(ResourceKind::Image)),
        );
        if let Some(limit) = limit
            && actual > limit
        {
            push_image_limit_warning(
                warnings,
                limit,
                actual,
                "inline CSS background image exceeded its response byte limit",
            );
            return None;
        }
        Some(())
    }

    /// `None` after a warning when the resource policy does not allow the
    /// inline image's MIME type.
    fn check_inline_image_mime(
        &self,
        url: &Url,
        mime: &str,
        warnings: &SharedRenderWarnings,
    ) -> Option<()> {
        let mime_denied = self.policy.is_some_and(|policy| {
            let allowed_mimes = policy.allowed_mime_types(ResourceKind::Image);
            !allowed_mimes.is_empty()
                && !allowed_mimes
                    .iter()
                    .any(|allowed| allowed.eq_ignore_ascii_case(mime))
        });
        if mime_denied {
            let violation = PolicyViolation::new(
                ResourceKind::Image,
                url.clone(),
                ViolationType::MimeNotAllowed {
                    mime: mime.to_owned(),
                },
                "inline image MIME type denied by resource policy".to_owned(),
            );
            push_resource_warning(
                warnings,
                RenderWarning::new(
                    WarningKind::PolicyWarning {
                        violation: sanitize_policy_violation(violation),
                    },
                    "CSS background image MIME type was denied by the resource policy".into(),
                ),
            );
            return None;
        }
        Some(())
    }

    /// Admit an image of `bytes` bytes of type `mime` that this crate made
    /// itself (a picture a script hook drew) as an inline `data:` image is admitted:
    /// within the per-resource byte limit and the policy's image byte cap,
    /// of a MIME type the policy allows, and within the aggregate budget,
    /// which it is charged to.
    pub(crate) fn admit_generated_image(
        &self,
        url: &Url,
        mime: &str,
        bytes: u64,
    ) -> Result<(), Box<RenderWarning>> {
        let limit = min_limit(
            self.resource_limits.max_resource_bytes,
            self.policy
                .and_then(|policy| policy.max_fetch_bytes(ResourceKind::Image)),
        );
        if let Some(limit) = limit
            && bytes > limit
        {
            return Err(Box::new(RenderWarning::new(
                WarningKind::ResourceLimitExceeded {
                    kind: ResourceKind::Image,
                    limit,
                    actual: bytes,
                },
                "generated image exceeded its byte limit".into(),
            )));
        }
        if let Some(policy) = self.policy {
            let allowed = policy.allowed_mime_types(ResourceKind::Image);
            let violation_type =
                url_policy_violation(policy, url, ResourceKind::Image).or_else(|| {
                    (!allowed.is_empty() && !allowed.iter().any(|a| a.eq_ignore_ascii_case(mime)))
                        .then(|| ViolationType::MimeNotAllowed {
                            mime: mime.to_owned(),
                        })
                });
            if let Some(violation_type) = violation_type {
                let violation = PolicyViolation::new(
                    ResourceKind::Image,
                    url.clone(),
                    violation_type,
                    "generated image denied by resource policy".to_owned(),
                );
                return Err(Box::new(RenderWarning::new(
                    WarningKind::PolicyWarning {
                        violation: sanitize_policy_violation(violation),
                    },
                    "generated image was denied by the resource policy".into(),
                )));
            }
        }
        let mut budget = self
            .budget
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let total = budget.saturating_add(bytes);
        if let Some(limit) = self.resource_limits.max_aggregate_resource_bytes
            && total > limit
        {
            return Err(Box::new(RenderWarning::new(
                WarningKind::ResourceLimitExceeded {
                    kind: ResourceKind::Image,
                    limit,
                    actual: total,
                },
                "aggregate image bytes exceeded their limit".into(),
            )));
        }
        *budget = total;
        Ok(())
    }

    /// Add the inline image to the aggregate image budget; `None` after a
    /// warning when that would exceed the aggregate byte limit.
    fn charge_inline_image_budget(
        &self,
        actual: u64,
        warnings: &SharedRenderWarnings,
    ) -> Option<()> {
        let mut budget = self
            .budget
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let total = budget.saturating_add(actual);
        if let Some(limit) = self.resource_limits.max_aggregate_resource_bytes
            && total > limit
        {
            push_image_limit_warning(
                warnings,
                limit,
                total,
                "aggregate image responses exceeded their byte limit",
            );
            return None;
        }
        *budget = total;
        Some(())
    }
}

/// Decode the payload of an inline `data:` URL into its bytes and MIME type,
/// pushing a warning and returning `None` when the URL is malformed or invalid.
fn decode_inline_image_payload(
    url: &Url,
    warnings: &SharedRenderWarnings,
) -> Option<(Vec<u8>, String)> {
    let raw = url.as_str();
    let Some(metadata) = raw
        .strip_prefix("data:")
        .and_then(|raw| raw.split_once(',').map(|(metadata, _)| metadata))
    else {
        push_image_fallback_warning(
            warnings,
            url,
            "inline CSS background image data URL was malformed",
        );
        return None;
    };
    let mime = Some(mime_essence(metadata))
        .filter(|mime| !mime.is_empty())
        .unwrap_or("text/plain")
        .to_owned();
    let data_url = match data_url::DataUrl::process(raw) {
        Ok(data_url) => data_url,
        Err(_) => {
            push_image_fallback_warning(
                warnings,
                url,
                "inline CSS background image data URL was invalid",
            );
            return None;
        }
    };
    let (bytes, _) = match data_url.decode_to_vec() {
        Ok(decoded) => decoded,
        Err(_) => {
            push_image_fallback_warning(
                warnings,
                url,
                "inline CSS background image data URL payload was invalid",
            );
            return None;
        }
    };
    Some((bytes, mime))
}

impl ImagePixelSource for RenderResources<'_> {
    fn get_decoded(&self, url: &Url) -> Option<Arc<DecodedImage>> {
        if !self.image_url_allowed(url) {
            return None;
        }
        let canonical = url_without_fragment(url);
        if let Some(cached) = self.cached_background_image(&canonical) {
            match cached.source {
                CachedBackgroundSource::Raster(image) => return Some(image),
                CachedBackgroundSource::Svg(document) => {
                    let size = default_background_raster_size(svg_intrinsic_size(&document));
                    return self.get_decoded_at_size(url, size, None);
                }
            }
        }
        let image = self.image_pixel_source?.get_decoded(url)?;
        self.image_within_policy(image)
    }

    fn intrinsic_size(&self, url: &Url) -> Option<ImageIntrinsicSize> {
        if !self.image_url_allowed(url) {
            return None;
        }
        let canonical = url_without_fragment(url);
        if let Some(cached) = self.cached_background_image(&canonical) {
            return Some(match cached.source {
                CachedBackgroundSource::Raster(image) => image_intrinsic_size(&image),
                CachedBackgroundSource::Svg(document) => svg_intrinsic_size(&document),
            });
        }
        self.image_pixel_source?.intrinsic_size(url)
    }

    fn decoded_byte_len(&self, url: &Url) -> Option<u64> {
        if !self.image_url_allowed(url) {
            return None;
        }
        let canonical = url_without_fragment(url);
        if let Some(cached) = self.cached_background_image(&canonical) {
            return match cached.source {
                CachedBackgroundSource::Raster(image) => Some(image.rgba.len() as u64),
                CachedBackgroundSource::Svg(_) => cached
                    .rasters
                    .last()
                    .map(|(_, image)| image.rgba.len() as u64),
            };
        }
        self.image_pixel_source?.decoded_byte_len(url)
    }

    fn get_decoded_at_size(
        &self,
        url: &Url,
        size: ImageRasterSize,
        max_output_bytes: Option<u64>,
    ) -> Option<Arc<DecodedImage>> {
        if !self.image_url_allowed(url) {
            return None;
        }
        let policy_limit = self
            .policy
            .and_then(|policy| policy.max_decoded_bytes(ResourceKind::Image));
        let effective_limit = match (max_output_bytes, policy_limit) {
            (Some(requested), Some(policy)) => Some(requested.min(policy)),
            (Some(requested), None) => Some(requested),
            (None, limit) => limit,
        };
        let canonical = url_without_fragment(url);
        if let Some(cached) = self.cached_background_image(&canonical) {
            match cached.source {
                CachedBackgroundSource::Raster(image) => {
                    if effective_limit.is_some_and(|limit| image.rgba.len() as u64 > limit) {
                        return None;
                    }
                    return Some(image);
                }
                CachedBackgroundSource::Svg(_) => {
                    if let Some(image) = cached.raster(size)
                        && effective_limit.is_none_or(|limit| image.rgba.len() as u64 <= limit)
                    {
                        return Some(image);
                    }
                    let start = Instant::now();
                    let _permit = self.acquire_decode_permit();
                    let cached = self.cached_background_image(&canonical)?;
                    if let Some(image) = cached.raster(size)
                        && effective_limit.is_none_or(|limit| image.rgba.len() as u64 <= limit)
                    {
                        return Some(image);
                    }
                    let document = match cached.source {
                        CachedBackgroundSource::Svg(document) => document,
                        CachedBackgroundSource::Raster(image) => {
                            if effective_limit.is_some_and(|limit| image.rgba.len() as u64 > limit)
                            {
                                return None;
                            }
                            return Some(image);
                        }
                    };
                    // Every draw parses the source again: once the image has
                    // used up its draws, paint the nearest size it has.
                    if let SvgDraw::StandIn(image) =
                        self.take_svg_draw(&canonical, Some((size, effective_limit)))
                    {
                        return image;
                    }
                    let cache_limit = self.image_cache_effective_remaining(&canonical);
                    let limit = effective_limit.unwrap_or(u64::MAX).min(cache_limit);
                    let image = document
                        .rasterize_with_fonts(
                            SvgViewport {
                                width: size.width,
                                height: size.height,
                            },
                            SvgRootStyle::default(),
                            Some(&self.svg_fonts()),
                            1.0,
                            Some(limit),
                        )
                        .ok()?;
                    if self.decode_timed_out(start.elapsed()) {
                        return None;
                    }
                    let image = Arc::new(image);
                    self.cache_image_raster(
                        canonical,
                        CachedBackgroundSource::Svg(document),
                        size,
                        image.clone(),
                    )
                    .ok()?;
                    return Some(image);
                }
            }
        }
        let image = self
            .image_pixel_source?
            .get_decoded_at_size(url, size, effective_limit)?;
        if effective_limit.is_some_and(|limit| image.rgba.len() as u64 > limit) {
            return None;
        }
        Some(image)
    }

    fn get_vector(&self, url: &Url, request: &ImageVectorRequest) -> Option<Arc<VectorImage>> {
        if !self.image_url_allowed(url) {
            return None;
        }
        let canonical = url_without_fragment(url);
        let Some(cached) = self.cached_background_image(&canonical) else {
            return self.image_pixel_source?.get_vector(url, request);
        };
        match cached.source {
            CachedBackgroundSource::Svg(document) => {
                self.svg_image_scene(&canonical, &document, request.size)
            }
            CachedBackgroundSource::Raster(_) => None,
        }
    }
}

impl RenderResources<'_> {
    /// The scene of the cached SVG image `document` for a box of `size`, built
    /// once and kept while the cache has room for it.
    ///
    /// `None` when the document needs the raster path (the scene builder
    /// signals that), cannot be drawn, or took longer to build than the
    /// decode time budget allows.
    fn svg_image_scene(
        &self,
        canonical: &Url,
        document: &SvgDocument,
        size: ImageRasterSize,
    ) -> Option<Arc<VectorImage>> {
        if let Some(scene) = self.cached_scene(canonical, size) {
            return Some(scene);
        }
        if self.is_raster_only(canonical) {
            return None;
        }
        let start = Instant::now();
        let _permit = self.acquire_decode_permit();
        // Another thread may have built it while this one waited for a slot.
        if let Some(scene) = self.cached_scene(canonical, size) {
            return Some(scene);
        }
        if let SvgDraw::StandIn(_) = self.take_svg_draw(canonical, None) {
            return None;
        }
        let collection = self.inline_engine_fonts();
        let fonts = PageSvgFonts::new(&collection, &self.svg_faces);
        let scene = match document.scene_with_resources(
            SvgViewport {
                width: size.width,
                height: size.height,
            },
            SvgRootStyle::default(),
            None,
            SvgResources::new().with_fonts(&fonts),
        ) {
            Ok(scene) => scene,
            Err(error) => {
                if error.falls_back_to_raster() {
                    self.mark_raster_only(canonical.clone());
                }
                return None;
            }
        };
        if self.decode_timed_out(start.elapsed()) {
            return None;
        }
        let scene = Arc::new(scene);
        self.cache_image_scene(canonical.clone(), size, Arc::clone(&scene));
        Some(scene)
    }

    fn image_url_allowed(&self, url: &Url) -> bool {
        self.policy
            .is_none_or(|policy| url_policy_violation(policy, url, ResourceKind::Image).is_none())
    }

    fn image_within_policy(&self, image: Arc<DecodedImage>) -> Option<Arc<DecodedImage>> {
        self.image_policy_limit()
            .is_none_or(|limit| image.rgba.len() as u64 <= limit)
            .then_some(image)
    }
}

/// Warnings collected while resolving CSS `@font-face` sources.
pub(crate) type SharedRenderWarnings = Arc<Mutex<Vec<RenderWarning>>>;

pub(crate) fn push_resource_warning(warnings: &SharedRenderWarnings, warning: RenderWarning) {
    warnings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(warning);
}

/// Parse HTML using the same renderer-neutral resource configuration later
/// accepted by [`crate::LayoutOptions::resources`].
pub fn parse_html_with_resources<R: Read>(
    input: R,
    resources: &RenderResources<'_>,
) -> Result<HtmlDocument, raikiri_traits::RenderError> {
    parse_cascaded_with_resources(input, resources, crate::parse::parse_with_budgets)
}

/// Parse XHTML using the same renderer-neutral resource configuration as
/// [`parse_html_with_resources`], and return the cascaded [`HtmlDocument`] a
/// layout of the document takes.
///
/// This is the batch counterpart of [`crate::StreamingLayout::new_xhtml`]:
/// the pages of a [`crate::layout`] of the returned document are those the
/// streaming layout delivers for the same bytes and resources, apart from the
/// content a streaming layout leaves out and reports as
/// [`WarningKind::StreamingContentIgnored`]. The input is
/// read as [`crate::parse_xhtml`] reads it, so malformed markup is repaired
/// and recorded as a parse warning, the DOCTYPE's internal subset is ignored,
/// and elements nested deeper than 256 levels return
/// [`LimitKind::DomDepth`](raikiri_traits::LimitKind::DomDepth), and tags
/// with more than 2^30 attribute pairs return
/// [`LimitKind::AttributePairs`](raikiri_traits::LimitKind::AttributePairs). The input
/// byte, DOM node and parse warning budgets, the extra stylesheets, the fonts
/// and the border width device scale are those of `resources`, as they are
/// for [`parse_html_with_resources`].
///
/// A document served as `text/html` takes [`parse_html_with_resources`]
/// whatever its markup looks like; the syntax is the caller's choice.
///
/// # Errors
///
/// The errors of [`parse_html_with_limits`](crate::parse_html_with_limits),
/// except that the parser is the XML one: invalid UTF-8, input I/O failures,
/// an exceeded input, DOM node or element depth budget, and a cascade that
/// passed one of its limits.
///
/// ```
/// use raikiri_html::{
///     LayoutConfig, LayoutOptions, LayoutStatus, PageDefaults, RenderResources, layout,
///     parse_xhtml_with_resources,
/// };
/// let xhtml = r#"<html xmlns="http://www.w3.org/1999/xhtml"><body><p>Hello</p></body></html>"#;
/// let document = parse_xhtml_with_resources(xhtml.as_bytes(), &RenderResources::new())?;
/// let LayoutStatus::Completed(result) = layout(
///     &document, PageDefaults::default(), LayoutConfig::default(), LayoutOptions::new(),
/// )? else {
///     unreachable!("no abort signal is set");
/// };
/// assert_eq!(result.pages().count(), 1);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn parse_xhtml_with_resources<R: Read>(
    input: R,
    resources: &RenderResources<'_>,
) -> Result<HtmlDocument, raikiri_traits::RenderError> {
    parse_cascaded_with_resources(input, resources, crate::xhtml::parse_with_limits)
}

/// Parse `input` with `parse` under the parse options and limits of
/// `resources`, then cascade it with the fonts and border width device scale
/// they configure.
fn parse_cascaded_with_resources<R: Read>(
    input: R,
    resources: &RenderResources<'_>,
    parse: impl FnOnce(
        R,
        &ParseOptions<'_>,
        &RenderLimits,
    ) -> Result<crate::UncascadedDocument, raikiri_traits::ParseError>,
) -> Result<HtmlDocument, raikiri_traits::RenderError> {
    let resources = &resources.for_operation();
    let network = resources.network_adapter();
    let network_ref = network
        .as_ref()
        .map(|provider| provider as &dyn NetworkProvider);
    let extra_stylesheets = resources.extra_stylesheets();
    let options = resources.parse_options(&extra_stylesheets, network_ref);
    let limits = resources.parse_limits();
    let mut uncascaded = parse(input, &options, &limits)?;
    if let Some(hook) = resources.element_hook {
        crate::element_hooks::replace_hooked_elements(&mut uncascaded, hook, resources, &limits);
    }
    crate::document_parse::assemble_document(
        uncascaded,
        &options,
        &limits,
        resources.configured_fonts(),
        resources.configured_border_width_device_scale(),
    )
    .map(|mut document| {
        document.response_budget = Arc::clone(&resources.budget);
        document
    })
}

/// Whether the `pseudo` of element `node` generates a box that can paint
/// backgrounds and borders. `::before` and `::after` with `content: none` or
/// `normal` generate none (CSS Pseudo 4 §2.1); `::marker` exists only on a
/// list item whose marker is not suppressed (CSS Lists 3 §3.1);
/// `::backdrop` and `::file-selector-button` are never rendered here.
fn pseudo_generates_box(
    cascade: &raikiri_style::CascadeResult,
    node: u64,
    pseudo: raikiri_style::PseudoElem,
    computed: &raikiri_style::ComputedValues,
) -> bool {
    use raikiri_style::PseudoElem;
    match pseudo {
        PseudoElem::Before | PseudoElem::After => {
            !computed.content.is_empty()
                && !computed
                    .content
                    .iter()
                    .any(|part| matches!(part, raikiri_style::property::ContentComponent::None))
        }
        PseudoElem::Marker => usize::try_from(node).is_ok_and(|element| {
            raikiri_dom::generated_content::marker_is_enabled(cascade, element)
        }),
        PseudoElem::FirstLine | PseudoElem::FirstLetter => true,
        _ => false,
    }
}

/// The URL of a `url()` background layer, also one an `image-set()` chose.
fn background_url(image: &BackgroundImage) -> Option<&str> {
    image.url().map(|url| url.as_str())
}

#[cfg(test)]
mod scene_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod xhtml_tests;
