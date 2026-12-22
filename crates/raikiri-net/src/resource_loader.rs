//! Resource loading primitives used by image consumers.
//!
//! URL-scheme handling and `data:` decoding belong in this resource layer,
//! before bytes reach a format decoder. This keeps `ImageResolver` as a thin
//! replaced-element adapter and leaves the decoder independent of URLs and
//! providers.

use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};

use bytes::Bytes;
use raikiri_svg::{SvgDocument, SvgFontSource, SvgResources, SvgRootStyle, SvgViewport};
use raikiri_traits::vector::VectorImage;
use raikiri_traits::{
    DecodedImage, FetchOutcome, FetchedResource, ImageIntrinsicSize, ImageRasterSize, NetworkError,
    NetworkProvider, PolicyViolation, Request, ResolverError, ResourcePolicy, ViolationType,
    net::{FetchRecord, fetch_recorded},
    policy::ResourceKind,
};
use url::{Position, Url};

use crate::image_decoder::ImageDecoder;

/// Maximum encoded image input and SVG raster output size accepted by this adapter.
pub(crate) const MAX_SVG_BYTES: usize = 32 * 1024 * 1024;
const MAX_CACHE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_CACHE_ENTRIES: usize = 256;
const MAX_CONCURRENT_LOADS: usize = 4;
/// SVG rasters kept per source, one per paint size, so that an image painted
/// at a few sizes in turn is not rasterized again at every switch. SVG scenes
/// are kept the same way.
const MAX_RASTER_SIZES: usize = 4;

struct CacheBudget {
    used: u64,
    limit: u64,
    /// SVG rasters and scenes the cache has let go of, with their bytes. A
    /// caller may still hold one (a paint keeps every image it drew), so each
    /// stays charged until its last holder drops it.
    released: Vec<(Weak<dyn Any + Send + Sync>, u64)>,
}

impl CacheBudget {
    /// The bytes of released items someone still holds, forgetting the rest.
    fn held_bytes(&mut self) -> u64 {
        self.released.retain(|(held, _)| held.strong_count() > 0);
        self.released
            .iter()
            .map(|(_, bytes)| *bytes)
            .fold(0, u64::saturating_add)
    }

    fn remaining(&mut self) -> u64 {
        let held = self.held_bytes();
        self.limit.saturating_sub(self.used).saturating_sub(held)
    }

    /// Takes `bytes` of a cached `item` off the budget, keeping them charged
    /// for as long as anyone else still holds the item.
    fn release<T: Any + Send + Sync>(&mut self, item: &Arc<T>, bytes: u64) {
        self.used = self.used.saturating_sub(bytes);
        if Arc::strong_count(item) > 1 {
            let held: Weak<T> = Arc::downgrade(item);
            self.released
                .push((held as Weak<dyn Any + Send + Sync>, bytes));
        }
    }
}

/// The bytes that evicting every entry of `cached` would free: those of the
/// entries no caller still holds.
fn freeable_bytes<T>(cached: &[(ImageRasterSize, Arc<T>)], bytes: impl Fn(&T) -> u64) -> u64 {
    cached
        .iter()
        .filter(|(_, item)| Arc::strong_count(item) == 1)
        .map(|(_, item)| bytes(item))
        .fold(0, u64::saturating_add)
}

/// Makes room in `cached` for one more entry of `new_bytes`, and says whether
/// it fits. The least recently used entry goes when the size count is full;
/// to free bytes, only entries no caller holds go, oldest first, since
/// evicting a held one frees nothing. Nothing is evicted when the entry could
/// not fit even with every free entry gone.
fn make_room<T: Any + Send + Sync>(
    cached: &mut Vec<(ImageRasterSize, Arc<T>)>,
    budget: &mut CacheBudget,
    new_bytes: u64,
    bytes: impl Fn(&T) -> u64,
) -> bool {
    if new_bytes
        > budget
            .remaining()
            .saturating_add(freeable_bytes(cached, &bytes))
    {
        return false;
    }
    if cached.len() >= MAX_RASTER_SIZES {
        let (_, old) = cached.remove(0);
        budget.release(&old, bytes(&old));
    }
    while new_bytes > budget.remaining()
        && let Some(index) = cached
            .iter()
            .position(|(_, item)| Arc::strong_count(item) == 1)
    {
        let (_, old) = cached.remove(index);
        budget.release(&old, bytes(&old));
    }
    new_bytes <= budget.remaining()
}

fn cache_limit_error() -> ResolverError {
    ResolverError::Decode("image cache resource limit exceeded".to_owned())
}

/// A conservative source identity for HTTP raster images. Structured and
/// encoded fragments retain their display identity, including media fragments.
fn raster_source_key(url: &Url) -> Option<&str> {
    if !matches!(url.scheme(), "http" | "https")
        || !url
            .fragment()
            .unwrap_or_default()
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'~' | b'-'))
    {
        return None;
    }
    Some(&url[..Position::AfterQuery])
}

#[derive(Clone)]
struct CachedSource {
    source: Arc<ImageSource>,
    record: Arc<FetchRecord>,
}

#[derive(Default)]
struct SourceCache {
    // Separate namespaces prevent a fragmentless SVG from being overwritten
    // when another response at a fragment alias turns out to be a raster.
    exact: HashMap<String, CachedSource>,
    rasters: HashMap<String, CachedSource>,
}

impl SourceCache {
    fn get(&self, url: &Url) -> Option<&CachedSource> {
        self.exact
            .get(url.as_str())
            .or_else(|| self.rasters.get(raster_source_key(url)?))
    }

    fn len(&self) -> usize {
        self.exact.len() + self.rasters.len()
    }

    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn reserve(&mut self, additional: usize) {
        self.exact.reserve(additional);
        self.rasters.reserve(additional);
    }

    fn insert(&mut self, key: String, source: CachedSource, shared: bool) {
        let cache = if shared {
            &mut self.rasters
        } else {
            &mut self.exact
        };
        cache.insert(key, source);
    }
}

#[derive(Default)]
struct LoadState {
    cache: SourceCache,
    loading: HashSet<String>,
}

enum Admission<'a> {
    Cached(CachedSource),
    Pending(PendingSource<'a>),
}

struct PendingSource<'a> {
    state: &'a Mutex<LoadState>,
    budget: &'a Mutex<CacheBudget>,
    changed: &'a Condvar,
    url: &'a str,
    key_bytes: u64,
    active: bool,
}

impl Drop for PendingSource<'_> {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        // Only release this guard's reservation. Poison remains set, so normal
        // admission still fails closed even if an unrelated operation panicked.
        let mut budget = self
            .budget
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if state.loading.remove(self.url) {
            budget.used = budget.used.saturating_sub(self.key_bytes);
        }
        drop(state);
        drop(budget);
        self.changed.notify_all();
    }
}

fn parse_svg_source(bytes: &[u8]) -> Result<SvgDocument, raikiri_svg::SvgError> {
    #[cfg(test)]
    tests::svg_parse_tests::record_parse();
    SvgDocument::parse(bytes)
}

/// Loads and caches decoded image resources.
///
/// `ResourceLoader` owns provider dispatch, `data:` URL decoding, request
/// construction, and the decoded-image cache. [`ImageDecoder`] remains a pure
/// bytes-to-pixels component.
pub(crate) struct ResourceLoader<N> {
    svg_fonts: Option<Arc<dyn SvgFontSource>>,
    network: N,
    decoder: ImageDecoder,
    state: Mutex<LoadState>,
    changed: Condvar,
    budget: Arc<Mutex<CacheBudget>>,
    max_entries: usize,
    max_in_flight: usize,
}

pub(crate) struct ImageSource {
    svg_fonts: Option<Arc<dyn SvgFontSource>>,
    kind: ImageSourceKind,
    pub(crate) intrinsic: ImageIntrinsicSize,
    /// SVG rasters by paint size, least recently used first.
    raster_cache: Mutex<Vec<(ImageRasterSize, Arc<DecodedImage>)>>,
    /// SVG scenes by box size, with retained entries in LRU order and
    /// temporary slots shared by requests whose scene is still being built.
    scene_cache: Mutex<SceneCache>,
    /// Set once the scene builder has sent the document to the raster path,
    /// so no other box asks for a scene again.
    raster_only: AtomicBool,
    // Pixel lookups have no policy argument. Never relax an earlier
    // resolve's ceiling while this SVG remains shared.
    raster_limit: std::sync::atomic::AtomicU64,
    budget: Arc<Mutex<CacheBudget>>,
}

#[derive(Default)]
struct SceneCache {
    cached: Vec<(ImageRasterSize, Arc<VectorImage>)>,
    loading: Vec<(ImageRasterSize, Arc<SceneFlight>)>,
}

enum SceneOutcome {
    Pending,
    Complete(Option<Arc<VectorImage>>),
}

struct SceneFlight {
    outcome: Mutex<SceneOutcome>,
    changed: Condvar,
}

impl SceneFlight {
    fn new() -> Self {
        Self {
            outcome: Mutex::new(SceneOutcome::Pending),
            changed: Condvar::new(),
        }
    }

    fn wait(&self) -> Option<Arc<VectorImage>> {
        let mut outcome = self.outcome.lock().ok()?;
        loop {
            match &*outcome {
                SceneOutcome::Complete(scene) => return scene.clone(),
                SceneOutcome::Pending => outcome = self.changed.wait(outcome).ok()?,
            }
        }
    }
}

/// An owner completes its flight even when construction fails or unwinds.
/// Created after releasing the cache lock, so cleanup never locks it twice.
struct PendingScene<'a> {
    cache: &'a Mutex<SceneCache>,
    flight: Arc<SceneFlight>,
    active: bool,
}

impl PendingScene<'_> {
    fn complete(&mut self, scene: Option<Arc<VectorImage>>) {
        // Normal accesses fail closed on poison. Cleanup must still release
        // waiters and remove this flight, without clearing the poison flag.
        let mut cache = self.cache.lock().unwrap_or_else(|error| error.into_inner());
        let mut outcome = self
            .flight
            .outcome
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        *outcome = SceneOutcome::Complete(scene);
        // Size equality cannot identify a flight containing NaN dimensions.
        cache
            .loading
            .retain(|(_, flight)| !Arc::ptr_eq(flight, &self.flight));
        self.active = false;
        drop(outcome);
        drop(cache);
        self.flight.changed.notify_all();
    }
}

impl Drop for PendingScene<'_> {
    fn drop(&mut self) {
        if self.active {
            self.complete(None);
        }
    }
}

enum ImageSourceKind {
    Raster(Arc<DecodedImage>),
    Svg(Arc<SvgDocument>),
}

impl ImageSource {
    fn raster(image: Arc<DecodedImage>, budget: Arc<Mutex<CacheBudget>>) -> Self {
        let width = image.width as f32;
        let height = image.height as f32;
        Self {
            kind: ImageSourceKind::Raster(image),
            intrinsic: ImageIntrinsicSize::new(
                Some(width),
                Some(height),
                (height > 0.0).then_some(width / height),
            ),
            svg_fonts: None,
            raster_cache: Mutex::new(Vec::new()),
            scene_cache: Mutex::new(SceneCache::default()),
            raster_only: AtomicBool::new(false),
            raster_limit: std::sync::atomic::AtomicU64::new(u64::MAX),
            budget,
        }
    }

    fn svg(document: SvgDocument, budget: Arc<Mutex<CacheBudget>>) -> Self {
        let intrinsic = document.intrinsic_size();
        Self {
            // Keep validated source and metadata, never the expanded backend
            // tree. Publication charges this compact allocation to the cache.
            kind: ImageSourceKind::Svg(Arc::new(document).into_source_only()),
            intrinsic: ImageIntrinsicSize::new(
                intrinsic.width,
                intrinsic.height,
                intrinsic.aspect_ratio,
            ),
            svg_fonts: None,
            raster_cache: Mutex::new(Vec::new()),
            scene_cache: Mutex::new(SceneCache::default()),
            raster_only: AtomicBool::new(false),
            raster_limit: std::sync::atomic::AtomicU64::new(u64::MAX),
            budget,
        }
    }

    /// The scene of an SVG source for a box of `size`, built once per size
    /// and kept under the byte budget of the pixels.
    ///
    /// `None` for a source that is not SVG, for a document the scene builder
    /// leaves to the raster path (remembered, so it is asked once), and for a
    /// document or size it cannot build a scene for. The caller asks for
    /// pixels next. Both paths use the same resolver-scoped fonts.
    pub(crate) fn scene(&self, size: ImageRasterSize) -> Option<Arc<VectorImage>> {
        self.scene_with(size, |document, size| {
            let mut resources = SvgResources::new();
            if let Some(fonts) = self.svg_fonts.as_deref() {
                resources = resources.with_fonts(fonts);
            }
            match document.scene_with_resources(
                SvgViewport {
                    width: size.width,
                    height: size.height,
                },
                SvgRootStyle::default(),
                None,
                resources,
            ) {
                Ok(scene) => Some(scene),
                Err(error) => {
                    if error.falls_back_to_raster() {
                        self.raster_only.store(true, Ordering::Relaxed);
                    }
                    None
                }
            }
        })
    }

    fn scene_with(
        &self,
        size: ImageRasterSize,
        build: impl FnOnce(&SvgDocument, ImageRasterSize) -> Option<VectorImage>,
    ) -> Option<Arc<VectorImage>> {
        let ImageSourceKind::Svg(document) = &self.kind else {
            return None;
        };
        let (flight, owner) = {
            let mut cache = self.scene_cache.lock().ok()?;
            if self.raster_only.load(Ordering::Relaxed) {
                return None;
            }
            if let Some(index) = cache.cached.iter().position(|(cached, _)| *cached == size) {
                let entry = cache.cached.remove(index);
                let scene = entry.1.clone();
                cache.cached.push(entry);
                return Some(scene);
            }
            if let Some((_, flight)) = cache.loading.iter().find(|(pending, _)| *pending == size) {
                (flight.clone(), false)
            } else {
                let flight = Arc::new(SceneFlight::new());
                cache.loading.push((size, flight.clone()));
                (flight, true)
            }
        };
        if !owner {
            return flight.wait();
        }
        let mut pending = PendingScene {
            cache: &self.scene_cache,
            flight,
            active: true,
        };
        // No cache, slot, or budget mutex is held while preparing or building.
        let scene = Arc::new(build(document, size)?);
        self.retain_scene(size, &scene)?;
        pending.complete(Some(scene.clone()));
        Some(scene)
    }

    /// Publishes only the retained scene, keeping budget and LRU accounting
    /// scoped separately from the flight owner's cleanup guard.
    fn retain_scene(&self, size: ImageRasterSize, scene: &Arc<VectorImage>) -> Option<()> {
        let new_bytes = u64::try_from(scene.estimated_heap_bytes()).unwrap_or(u64::MAX);
        let mut cache = self.scene_cache.lock().ok()?;
        let mut budget = self.budget.lock().ok()?;
        // A scene that cannot fit is not handed out either: the caller then
        // takes the raster path, whose output the budget bounds.
        make_room(&mut cache.cached, &mut budget, new_bytes, |scene| {
            u64::try_from(scene.estimated_heap_bytes()).unwrap_or(u64::MAX)
        })
        .then_some(())?;
        budget.used = budget.used.saturating_add(new_bytes);
        cache.cached.push((size, scene.clone()));
        Some(())
    }

    pub(crate) fn rasterize(
        &self,
        size: ImageRasterSize,
        max_output_bytes: Option<u64>,
    ) -> Option<Arc<DecodedImage>> {
        match &self.kind {
            ImageSourceKind::Raster(image) => {
                if max_output_bytes.is_some_and(|limit| image.rgba.len() as u64 > limit) {
                    None
                } else {
                    Some(image.clone())
                }
            }
            ImageSourceKind::Svg(document) => {
                let max_output_bytes = Some(
                    max_output_bytes
                        .unwrap_or(u64::MAX)
                        .min(self.raster_limit.load(Ordering::Relaxed)),
                );
                let mut cached = self.raster_cache.lock().ok()?;
                if let Some(index) = cached.iter().position(|(cached, _)| *cached == size) {
                    let entry = cached.remove(index);
                    let image = entry.1.clone();
                    cached.push(entry);
                    return max_output_bytes
                        .is_none_or(|limit| image.rgba.len() as u64 <= limit)
                        .then_some(image);
                }
                // Serialize allocations across all sources sharing this cache.
                // Keep the previous rasters on failure. The new raster may
                // use the bytes of every cached size no caller holds, which
                // are then evicted, so the extra buffer is bounded by the SVG
                // per-image output limit.
                let mut budget = self.budget.lock().ok()?;
                let available = budget
                    .remaining()
                    .saturating_add(freeable_bytes(&cached, |image| image.rgba.len() as u64));
                let limit = max_output_bytes.map_or(available, |limit| limit.min(available));
                // A render that unwinds gives no raster, rather than
                // poisoning the locks every later image load needs.
                let image = catch_unwind(AssertUnwindSafe(|| {
                    document.rasterize_with_fonts(
                        SvgViewport {
                            width: size.width,
                            height: size.height,
                        },
                        SvgRootStyle::default(),
                        self.svg_fonts.as_deref(),
                        1.0,
                        Some(limit),
                    )
                }))
                .ok()?
                .ok()?;
                let image = Arc::new(image);
                let new_bytes = image.rgba.len() as u64;
                make_room(&mut cached, &mut budget, new_bytes, |image| {
                    image.rgba.len() as u64
                })
                .then_some(())?;
                budget.used = budget.used.saturating_add(new_bytes);
                cached.push((size, image.clone()));
                Some(image)
            }
        }
    }

    fn retained_byte_len(&self) -> Option<u64> {
        match &self.kind {
            ImageSourceKind::Raster(image) => u64::try_from(image.rgba.len()).ok(),
            ImageSourceKind::Svg(document) => document.source_only_retained_bytes(),
        }
    }

    pub(crate) fn decoded_byte_len(&self) -> Option<u64> {
        match &self.kind {
            ImageSourceKind::Raster(image) => Some(image.rgba.len() as u64),
            ImageSourceKind::Svg(_) => None,
        }
    }

    #[cfg(test)]
    fn cached_raster(&self) -> Option<Arc<DecodedImage>> {
        match &self.kind {
            ImageSourceKind::Raster(image) => Some(image.clone()),
            ImageSourceKind::Svg(_) => self
                .raster_cache
                .lock()
                .ok()?
                .last()
                .map(|(_, image)| image.clone()),
        }
    }
}

impl<N: NetworkProvider> ResourceLoader<N> {
    pub(crate) fn new(network: N) -> Self {
        Self::with_limits(network, MAX_CACHE_BYTES, MAX_CACHE_ENTRIES)
    }

    pub(crate) fn with_svg_fonts(network: N, fonts: Arc<dyn SvgFontSource>) -> Self {
        Self {
            svg_fonts: Some(fonts),
            ..Self::new(network)
        }
    }

    fn with_limits(network: N, max_bytes: u64, max_entries: usize) -> Self {
        Self::with_limits_and_concurrency(network, max_bytes, max_entries, MAX_CONCURRENT_LOADS)
    }

    fn with_limits_and_concurrency(
        network: N,
        max_bytes: u64,
        max_entries: usize,
        max_in_flight: usize,
    ) -> Self {
        Self {
            svg_fonts: None,
            network,
            decoder: ImageDecoder,
            state: Mutex::new(LoadState::default()),
            changed: Condvar::new(),
            budget: Arc::new(Mutex::new(CacheBudget {
                used: 0,
                limit: max_bytes,
                released: Vec::new(),
            })),
            max_entries,
            max_in_flight: max_in_flight.max(1),
        }
    }

    /// Fetches, decodes/parses, and caches one image resource.
    #[cfg(test)]
    pub(crate) fn load(&self, url: &Url) -> Result<Arc<DecodedImage>, ResolverError> {
        let source = self.load_source(url)?;
        if let Some(image) = source.cached_raster() {
            return Ok(image);
        }
        let size = default_object_size(source.intrinsic);
        source
            .rasterize(size, Some(MAX_SVG_BYTES as u64))
            .ok_or_else(|| ResolverError::Decode("SVG rasterization failed".to_owned()))
    }

    #[cfg(test)]
    pub(crate) fn network(&self) -> &N {
        &self.network
    }

    #[cfg(test)]
    pub(crate) fn cached(&self, url: &Url) -> Option<Arc<DecodedImage>> {
        self.cached_source(url)?.cached_raster()
    }

    pub(crate) fn cached_source(&self, url: &Url) -> Option<Arc<ImageSource>> {
        Some(self.state.lock().ok()?.cache.get(url)?.source.clone())
    }

    fn wait_for_change(&self, state: MutexGuard<'_, LoadState>) -> Result<(), ResolverError> {
        drop(self.changed.wait(state).map_err(|_| cache_limit_error())?);
        Ok(())
    }

    fn admit<'a>(&'a self, url: &'a Url) -> Result<Admission<'a>, ResolverError> {
        if let Some(cached) = self
            .state
            .lock()
            .map_err(|_| cache_limit_error())?
            .cache
            .get(url)
            .cloned()
        {
            return Ok(Admission::Cached(cached));
        }
        // The eventual format is unknown: reserve enough for an exact SVG
        // key, even when the pending key is a borrowed fragmentless prefix.
        let pending_key = raster_source_key(url).unwrap_or(url.as_str());
        let key_bytes = url.as_str().len() as u64;
        loop {
            // Budget precedes State everywhere they are held together. Cache
            // hits take State alone; provider calls hold neither mutex.
            let mut budget = self.budget.lock().map_err(|_| cache_limit_error())?;
            let mut state = self.state.lock().map_err(|_| cache_limit_error())?;
            if let Some(cached) = state.cache.get(url) {
                return Ok(Admission::Cached(cached.clone()));
            }
            // A duplicate waits for its owner even when that reservation fills
            // the entry or byte budget. It consumes no additional permit/key.
            if state.loading.contains(pending_key) {
                drop(budget);
                self.wait_for_change(state)?;
                continue;
            }
            if state.cache.len() >= self.max_entries {
                return Err(cache_limit_error());
            }
            if state.loading.len() >= self.max_in_flight
                || state.cache.len() + state.loading.len() >= self.max_entries
            {
                drop(budget);
                self.wait_for_change(state)?;
                continue;
            }
            if key_bytes > budget.remaining() {
                return Err(cache_limit_error());
            }
            // Prepare allocations before charging the key. Reserve room for
            // every pending source's eventual cache insertion, too.
            let key = pending_key.to_owned();
            let pending = state.loading.len();
            state.cache.reserve(pending + 1);
            state.loading.reserve(1);
            budget.used += key_bytes;
            state.loading.insert(key);
            return Ok(Admission::Pending(PendingSource {
                state: &self.state,
                budget: &self.budget,
                changed: &self.changed,
                url: pending_key,
                key_bytes,
                active: true,
            }));
        }
    }

    #[cfg(test)]
    pub(crate) fn load_source(&self, url: &Url) -> Result<Arc<ImageSource>, ResolverError> {
        self.load_source_under(url, None)
    }

    /// Loads `url`, fetching it under `policy` when one is given.
    ///
    /// Cache hits recheck the fetch record outside the loader locks.
    pub(crate) fn load_source_under(
        &self,
        url: &Url,
        policy: Option<&dyn ResourcePolicy>,
    ) -> Result<Arc<ImageSource>, ResolverError> {
        let limit = policy.and_then(|p| p.max_decoded_bytes(ResourceKind::Image));
        self.load_source_with_policy(
            url,
            policy,
            limit,
            |bytes, is_data_url, is_svg, available| {
                self.build_source(
                    bytes,
                    is_data_url,
                    is_svg,
                    available,
                    limit.map(|n| (url, n)),
                )
            },
        )
    }

    #[cfg(test)]
    fn load_source_with(
        &self,
        url: &Url,
        build: impl FnOnce(Vec<u8>, bool, bool, u64) -> Result<Arc<ImageSource>, ResolverError>,
    ) -> Result<Arc<ImageSource>, ResolverError> {
        self.load_source_with_policy(url, None, None, build)
    }

    fn load_source_with_policy(
        &self,
        url: &Url,
        policy: Option<&dyn ResourcePolicy>,
        limit: Option<u64>,
        build: impl FnOnce(Vec<u8>, bool, bool, u64) -> Result<Arc<ImageSource>, ResolverError>,
    ) -> Result<Arc<ImageSource>, ResolverError> {
        let mut admission = match self.admit(url)? {
            Admission::Cached(entry) => {
                if let Some(policy) = policy {
                    entry
                        .record
                        .check(&Request::new(url.clone(), ResourceKind::Image), policy)
                        .map_err(ResolverError::Network)?;
                    if let (Some(actual), Some(limit)) = (entry.source.decoded_byte_len(), limit)
                        && actual > limit
                    {
                        return Err(decoded_limit_error(url, limit, actual));
                    }
                }
                if let Some(limit) = limit {
                    entry
                        .source
                        .raster_limit
                        .fetch_min(limit, Ordering::Relaxed);
                }
                return Ok(entry.source);
            }
            Admission::Pending(admission) => admission,
        };
        // Keep the permit until decode and publication finish, bounding the
        // number of fetched buffers waiting for the serialized decoder.
        let is_data_url = url.scheme() == "data";
        let (fetched, record) = self.fetch_bytes(url, policy)?;
        let is_svg = fetched
            .content_type
            .as_deref()
            .is_some_and(is_svg_media_type)
            || (!is_data_url && url.path().to_ascii_lowercase().ends_with(".svg"));
        let final_url_shareable = !is_data_url && raster_source_key(&fetched.final_url).is_some();
        let bytes: Vec<u8> = fetched.bytes.into();
        let encoded_svg_bytes = if is_svg { bytes.len() as u64 } else { 0 };
        let mut budget = self.budget.lock().map_err(|_| cache_limit_error())?;
        // Preserve early rejection before expensive SVG validation. Publication
        // charges the compact allocation rather than this conservative input.
        let available = budget
            .remaining()
            .checked_sub(record.extra_bytes())
            .and_then(|left| left.checked_sub(encoded_svg_bytes))
            .ok_or_else(cache_limit_error)?;
        // The builder only constructs an uncommitted source. Catch its unwind
        // inside this guard's lifetime so the shared budget is not poisoned.
        let built = catch_unwind(AssertUnwindSafe(|| {
            build(
                bytes,
                is_data_url,
                is_svg,
                available.min(limit.unwrap_or(u64::MAX)),
            )
        }));
        let source = match built {
            Ok(source) => source?,
            Err(panic) => {
                drop(budget);
                resume_unwind(panic);
            }
        };
        if let Some(limit) = limit {
            source.raster_limit.fetch_min(limit, Ordering::Relaxed);
        }
        let charge = source
            .retained_byte_len()
            .and_then(|n| n.checked_add(record.extra_bytes()))
            .ok_or_else(cache_limit_error)?;
        let shared = final_url_shareable
            && raster_source_key(url).is_some()
            && matches!(source.kind, ImageSourceKind::Raster(_));
        let retained_key_bytes = if shared {
            admission.url.len()
        } else {
            url.as_str().len()
        } as u64;
        let refund = admission.key_bytes - retained_key_bytes;
        let room = budget.limit.saturating_sub(budget.held_bytes());
        let used = budget
            .used
            .checked_sub(refund)
            .and_then(|used| used.checked_add(charge))
            .filter(|&used| used <= room)
            .ok_or_else(cache_limit_error)?;
        let mut state = self.state.lock().map_err(|_| cache_limit_error())?;
        // Move the one owned pending key into its final namespace. An exact
        // source needs the original suffix, whose bytes were reserved up front.
        let mut key = state
            .loading
            .take(admission.url)
            .expect("pending source owns its key");
        if !shared {
            key.reserve_exact(url.as_str().len() - key.len());
            key.push_str(&url.as_str()[key.len()..]);
        }
        state.cache.insert(
            key,
            CachedSource {
                source: source.clone(),
                record: Arc::new(record),
            },
            shared,
        );
        budget.used = used;
        admission.active = false;
        drop(state);
        drop(budget);
        self.changed.notify_all();
        Ok(source)
    }

    fn fetch_bytes(
        &self,
        url: &Url,
        policy: Option<&dyn ResourcePolicy>,
    ) -> Result<(FetchedResource, FetchRecord), ResolverError> {
        let request = Request::new(url.clone(), ResourceKind::Image);
        let result = if url.scheme() == "data" {
            let body = DataUrlBody {
                bytes: decode_data_url(url.as_str())?.into(),
                media_type: data_url_media_type(url.as_str()),
            };
            fetch_recorded(&body, request, policy)
        } else {
            fetch_recorded(&self.network, request, policy)
        }
        .map_err(ResolverError::Network)?;
        if result.0.bytes.len() > MAX_SVG_BYTES {
            return Err(ResolverError::Decode(
                "image input exceeds byte limit".to_owned(),
            ));
        }
        Ok(result)
    }

    fn build_source(
        &self,
        bytes: Vec<u8>,
        is_data_url: bool,
        is_svg: bool,
        available: u64,
        policy_limit: Option<(&Url, u64)>,
    ) -> Result<Arc<ImageSource>, ResolverError> {
        let source = if is_svg {
            let document = parse_svg_source(&bytes)
                .map_err(|error| ResolverError::Decode(format!("SVG parse failed: {error}")))?;
            ImageSource {
                svg_fonts: self.svg_fonts.clone(),
                ..ImageSource::svg(document, self.budget.clone())
            }
        } else {
            let decoded = self.decoder.decode(&bytes, available).map_err(|error| {
                use crate::image_decoder::DecodeError;
                match error {
                    DecodeError::Output(actual) => {
                        if let Some((url, limit)) = policy_limit
                            && actual > limit
                        {
                            return decoded_limit_error(url, limit, actual);
                        }
                        cache_limit_error()
                    }
                    DecodeError::Invalid(reason) if is_data_url => {
                        ResolverError::Decode(format!("data URL image decode failed: {reason}"))
                    }
                    DecodeError::Invalid(reason) => ResolverError::Decode(reason),
                }
            })?;
            ImageSource::raster(Arc::new(decoded), self.budget.clone())
        };
        Ok(Arc::new(source))
    }
}

fn decoded_limit_error(url: &Url, limit: u64, actual: u64) -> ResolverError {
    ResolverError::Network(NetworkError::PolicyViolation(Box::new(
        PolicyViolation::new(
            ResourceKind::Image,
            url.clone(),
            ViolationType::DecodedTooLarge { limit, actual },
            "decoded image exceeded its configured byte limit".to_owned(),
        ),
    )))
}

/// Serves the decoded body of a data URL as the response to it.
struct DataUrlBody<'a> {
    bytes: Bytes,
    media_type: Option<&'a str>,
}

impl NetworkProvider for DataUrlBody<'_> {
    fn fetch_one_hop(&self, request: Request) -> Result<FetchOutcome, NetworkError> {
        Ok(FetchOutcome::Body(
            FetchedResource::new(self.bytes.clone(), request.url)
                .content_type(self.media_type.map(str::to_owned)),
        ))
    }
}

pub(crate) fn default_object_size(natural: ImageIntrinsicSize) -> ImageRasterSize {
    const DEFAULT_WIDTH: f32 = 300.0;
    const DEFAULT_HEIGHT: f32 = 150.0;

    match (natural.width, natural.height, natural.aspect_ratio) {
        (Some(width), Some(height), _) => ImageRasterSize { width, height },
        (Some(width), None, Some(ratio)) if ratio > 0.0 => ImageRasterSize {
            width,
            height: width / ratio,
        },
        (None, Some(height), Some(ratio)) if ratio > 0.0 => ImageRasterSize {
            width: height * ratio,
            height,
        },
        (None, None, Some(ratio)) if ratio > 0.0 => {
            let width = DEFAULT_WIDTH.min(DEFAULT_HEIGHT * ratio);
            ImageRasterSize {
                width,
                height: width / ratio,
            }
        }
        (Some(width), None, _) => ImageRasterSize {
            width,
            height: DEFAULT_HEIGHT,
        },
        (None, Some(height), _) => ImageRasterSize {
            width: DEFAULT_WIDTH,
            height,
        },
        _ => ImageRasterSize {
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
        },
    }
}

pub(crate) fn is_svg_media_type(value: &str) -> bool {
    value
        .split(';')
        .next()
        .is_some_and(|media_type| media_type.trim().eq_ignore_ascii_case("image/svg+xml"))
}

fn data_url_media_type(value: &str) -> Option<&str> {
    let header = value.strip_prefix("data:")?.split_once(',')?.0;
    Some(header.split(';').next().unwrap_or(header))
}

/// Decodes the body of a `data:` URL in the resource layer.
fn decode_data_url(url: &str) -> Result<Vec<u8>, ResolverError> {
    let data_url = data_url::DataUrl::process(url)
        .map_err(|error| ResolverError::Decode(format!("invalid data URL: {error}")))?;
    let (bytes, _fragment) = data_url
        .decode_to_vec()
        .map_err(|error| ResolverError::Decode(format!("invalid data URL payload: {error}")))?;
    Ok(bytes)
}

#[cfg(test)]
mod tests;
