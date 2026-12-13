//! Background image caches, SVG data-picture reservations, and the process
//! decode budget shared by every resource set.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use raikiri_svg::SvgDocument;
use raikiri_traits::vector::VectorImage;
use raikiri_traits::{DecodedImage, ImageRasterSize, RenderWarning};
use url::Url;

use super::DEFAULT_MAX_DECODED_IMAGE_CACHE_BYTES;

mod accounting_work;
mod inline;
mod source_accounting;

use accounting_work::AccountingWork;
pub(super) use inline::InlineImageLease;
use source_accounting::{SourceChange, SourceLedger};

#[cfg(test)]
mod tests;

#[cfg(feature = "cache-accounting-diagnostics")]
pub(super) mod probe;

/// Maximum image decodes that may run at once, process-wide.
///
/// Independent [`RenderResources`](super::RenderResources) instances share this semaphore, so decoder
/// concurrency stays bounded no matter how many resource contexts exist.
/// Unrelated images proceed concurrently up to this bound instead of sharing
/// one exclusive mutex; only work beyond the bound waits.
pub(super) const PROCESS_MAX_CONCURRENT_IMAGE_DECODES: usize = 4;
/// Maximum accounted background and SVG data-image cache bytes, process-wide.
///
/// Each resource set keeps its own 128 MiB cache, but the sum across all live
/// sets is additionally capped here. This bounds cache ownership, not
/// allocations still held by callers after cache eviction or drop. Inserts that would exceed the process cap fail
/// with the same per-image limit warning the per-set cap produces.
pub(super) const PROCESS_MAX_RETAINED_DECODED_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Clone)]
pub(super) enum CachedBackgroundSource {
    Raster(Arc<DecodedImage>),
    Svg(Arc<SvgDocument>),
}

/// Rasters kept per background image, one per paint size, so that an SVG
/// painted at a few sizes in turn is not rasterized again at every switch.
const MAX_RASTER_SIZES: usize = 4;

/// Draws, rasters and scenes together, one SVG background image may start
/// in the life of a resource set.
///
/// The cache keeps the SVG source only, so every draw that misses the cache
/// parses the document again, and a document chooses how many sizes it
/// paints an image at. Past this many draws a raster is served from the kept
/// raster stretched least to the size asked for, and no scene is built; one
/// spare raster is drawn for a size no kept raster can stand in for. Like
/// the set's response byte budget, the draws are not given back: renders
/// that share a set share them.
pub(super) const MAX_SVG_DRAWS_PER_IMAGE: u32 = 1024;

#[derive(Clone)]
pub(super) struct CachedBackgroundImage {
    pub(super) source: CachedBackgroundSource,
    /// Rasters by paint size, oldest first.
    pub(super) rasters: Vec<(ImageRasterSize, Arc<DecodedImage>)>,
    /// SVG draws started for this URL, up to [`MAX_SVG_DRAWS_PER_IMAGE`].
    /// Kept when the source is cached again.
    pub(super) svg_draws: u32,
    /// Whether the one raster allowed past the limit, for a size no kept
    /// raster can stand in for, was started.
    pub(super) spare_raster_drawn: bool,
}

impl CachedBackgroundImage {
    pub(super) fn raster(&self, size: ImageRasterSize) -> Option<Arc<DecodedImage>> {
        self.rasters
            .iter()
            .find(|(cached, _)| *cached == size)
            .map(|(_, image)| image.clone())
    }

    /// The kept raster nearest to `size` in shape and scale whose pixels
    /// fit `limit` bytes.
    pub(super) fn nearest_raster(
        &self,
        size: ImageRasterSize,
        limit: Option<u64>,
    ) -> Option<Arc<DecodedImage>> {
        // How far each side has to be stretched, either way, to fill `size`.
        let distance = |cached: &ImageRasterSize| {
            let stretch = |from: f32, to: f32| {
                (from.max(f32::MIN_POSITIVE) / to.max(f32::MIN_POSITIVE))
                    .ln()
                    .abs()
            };
            stretch(cached.width, size.width) + stretch(cached.height, size.height)
        };
        self.rasters
            .iter()
            .filter(|(_, image)| limit.is_none_or(|limit| image_bytes(image) <= limit))
            .min_by(|(a, _), (b, _)| distance(a).total_cmp(&distance(b)))
            .map(|(_, image)| image.clone())
    }

    /// Whether one more draw may start: a raster of `raster`'s size within
    /// its byte limit, or a scene when `raster` is `None`.
    fn may_draw(&self, raster: Option<(ImageRasterSize, Option<u64>)>) -> bool {
        self.svg_draws < MAX_SVG_DRAWS_PER_IMAGE
            || raster.is_some_and(|(size, limit)| {
                !self.spare_raster_drawn
                    && self.nearest_raster(size, limit).is_none()
                    && limit.is_none_or(|limit| raster_fits(size, limit))
            })
    }
}

/// Whether a raster of `size`, its sides rounded up to whole pixels, fits
/// `limit` bytes.
fn raster_fits(size: ImageRasterSize, limit: u64) -> bool {
    let side = |length: f32| f64::from(length.ceil().max(1.0));
    side(size.width) * side(size.height) * 4.0 <= limit as f64
}

/// What [`DecodedImageCache::take_svg_draw`] lets a caller do.
pub(super) enum SvgDraw {
    /// Draw the image; the draw is counted.
    Start,
    /// Paint this instead: the raster that stands in for the size asked
    /// for, or nothing.
    StandIn(Option<Arc<DecodedImage>>),
}

impl CachedBackgroundImage {}

/// A scene of an SVG image, built for one box.
struct CachedScene {
    url: Url,
    size: ImageRasterSize,
    scene: Arc<VectorImage>,
    bytes: u64,
}

fn image_bytes(image: &DecodedImage) -> u64 {
    u64::try_from(image.rgba.len()).unwrap_or(u64::MAX)
}

/// Process-wide budget shared by every [`RenderResources`](super::RenderResources)
/// for background images and SVG data-picture memos.
///
/// The per-set 128 MiB cache bounds one security context; this object bounds
/// their sum plus concurrent decoder slots process-wide. Reconfigured
/// [`RenderResources`](super::RenderResources) clones keep sharing the same budget object while their
/// caches, provider budgets, and in-flight maps are replaced, so cache and
/// policy isolation holds while decoder concurrency and cache reservations stay
/// bounded across independent contexts. Caller-held allocations after eviction
/// or cache drop are outside this accounting.
#[derive(Debug)]
pub(crate) struct ProcessImageBudget {
    retained: Mutex<u64>,
    max_retained: u64,
    permits: Mutex<usize>,
    cvar: Condvar,
    max_permits: usize,
}

impl ProcessImageBudget {
    pub(super) fn global() -> Arc<Self> {
        static GLOBAL: OnceLock<Arc<ProcessImageBudget>> = OnceLock::new();
        GLOBAL
            .get_or_init(|| {
                Arc::new(Self {
                    retained: Mutex::new(0),
                    max_retained: PROCESS_MAX_RETAINED_DECODED_BYTES,
                    permits: Mutex::new(PROCESS_MAX_CONCURRENT_IMAGE_DECODES),
                    cvar: Condvar::new(),
                    max_permits: PROCESS_MAX_CONCURRENT_IMAGE_DECODES,
                })
            })
            .clone()
    }

    #[cfg(any(test, feature = "cache-accounting-diagnostics"))]
    pub(crate) fn new(max_retained: u64, max_concurrent: usize) -> Self {
        Self {
            retained: Mutex::new(0),
            max_retained,
            permits: Mutex::new(max_concurrent),
            cvar: Condvar::new(),
            max_permits: max_concurrent.max(1),
        }
    }

    #[cfg(test)]
    pub(crate) fn max_retained(&self) -> u64 {
        self.max_retained
    }

    #[cfg(any(test, feature = "cache-accounting-diagnostics"))]
    pub(crate) fn retained(&self) -> u64 {
        *self
            .retained
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(super) fn available_for(&self, prior: u64) -> u64 {
        let retained = *self
            .retained
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.max_retained
            .saturating_sub(retained.saturating_sub(prior))
    }

    fn try_reserve(&self, delta: u64) -> bool {
        let mut retained = self
            .retained
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(next) = retained.checked_add(delta) else {
            return false;
        };
        if next > self.max_retained {
            return false;
        }
        *retained = next;
        true
    }

    fn release(&self, amount: u64) {
        if amount == 0 {
            return;
        }
        let mut retained = self
            .retained
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *retained = retained.saturating_sub(amount);
    }

    pub(super) fn acquire(self: &Arc<Self>) -> ProcessDecodeGuard {
        let mut permits = self
            .permits
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while *permits == 0 {
            permits = self
                .cvar
                .wait(permits)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        *permits -= 1;
        ProcessDecodeGuard {
            budget: Arc::clone(self),
        }
    }

    #[cfg(test)]
    pub(super) fn try_acquire(self: &Arc<Self>) -> Option<ProcessDecodeGuard> {
        let mut permits = self
            .permits
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *permits == 0 {
            return None;
        }
        *permits -= 1;
        Some(ProcessDecodeGuard {
            budget: Arc::clone(self),
        })
    }
}

/// Permit holding one process-wide decoder slot.
///
/// The slot is held for the whole synchronous decode, including the wall-clock
/// window a timed-out or aborted decode still occupies. Releasing happens only
/// when the decoding thread returns, so timed-out or aborted work retains its
/// budget until it stops.
pub(crate) struct ProcessDecodeGuard {
    budget: Arc<ProcessImageBudget>,
}

impl Drop for ProcessDecodeGuard {
    fn drop(&mut self) {
        let mut permits = self
            .budget
            .permits
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *permits = (*permits + 1).min(self.budget.max_permits);
        self.budget.cvar.notify_one();
    }
}

struct InflightState {
    done: bool,
    outcome: InflightOutcome,
}

/// What a finished background fetch tells the renders that waited on it.
#[derive(Clone)]
pub(super) enum InflightOutcome {
    /// The fetch ran; the warning, if any, explains why the image was
    /// skipped, and holds for every render.
    Done(Option<RenderWarning>),
    /// The owner's response byte budget, `budget`, refused the image. A
    /// render with another budget fetches the image itself; one that shares
    /// `budget` reports `warning`.
    OverBudget {
        warning: RenderWarning,
        budget: std::sync::Arc<Mutex<u64>>,
    },
}

pub(super) struct BackgroundInflight {
    state: Mutex<InflightState>,
    cvar: Condvar,
}

impl BackgroundInflight {
    pub(super) fn new() -> Self {
        Self {
            state: Mutex::new(InflightState {
                done: false,
                outcome: InflightOutcome::Done(None),
            }),
            cvar: Condvar::new(),
        }
    }

    pub(super) fn wait_for_done(&self) -> InflightOutcome {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while !state.done {
            state = self
                .cvar
                .wait(state)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        state.outcome.clone()
    }

    pub(super) fn finish(&self, outcome: InflightOutcome) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.outcome = outcome;
        state.done = true;
        self.cvar.notify_all();
    }
}

pub(super) struct DecodedImageCache {
    work: AccountingWork,
    source_ledger: SourceLedger,
    pub(super) entries: HashMap<Url, CachedBackgroundImage>,
    pub(super) decoded_bytes: u64,
    /// Keys, metadata and fresh decoded pixels owned by SVG data-image memos.
    pub(super) inline_bytes: u64,
    /// The scenes of SVG images, oldest first. They share the byte budgets of
    /// the rasters, so an image kept as both pays for both.
    scenes: Vec<CachedScene>,
    scene_bytes: u64,
    /// The SVG images whose scene builder asked for the raster path, which no
    /// box changes: asking again would only repeat the work.
    raster_only: HashSet<Url>,
    pub(super) max_bytes: u64,
    pub(super) process_budget: Arc<ProcessImageBudget>,
}

impl DecodedImageCache {
    pub(super) fn new(process_budget: Arc<ProcessImageBudget>) -> Self {
        Self {
            work: AccountingWork::default(),
            source_ledger: SourceLedger::default(),
            entries: HashMap::new(),
            decoded_bytes: 0,
            inline_bytes: 0,
            scenes: Vec::new(),
            scene_bytes: 0,
            raster_only: HashSet::new(),
            max_bytes: DEFAULT_MAX_DECODED_IMAGE_CACHE_BYTES,
            process_budget,
        }
    }

    pub(super) fn prior_bytes(&self, url: &Url) -> u64 {
        self.entries.get(url).map(Self::raster_bytes).unwrap_or(0)
    }

    /// What keeping a decoded raster under `url` costs besides its pixels:
    /// nothing when `url` already has an entry, else the new entry with its
    /// key and image.
    pub(super) fn new_raster_entry_bytes(&self, url: &Url) -> u64 {
        if self.entries.contains_key(url) {
            return 0;
        }
        source_accounting::entry_metadata(url, true).unwrap_or(u64::MAX)
    }
}

/// What a raster source of `pixels` bytes under `url` is charged: its pixels,
/// the image that holds them, and the entry with its key.
#[cfg(test)]
pub(super) fn raster_entry_bytes(url: &Url, pixels: u64) -> u64 {
    let raster = CachedBackgroundSource::Raster(Arc::new(DecodedImage::new(1, 1, vec![0; 4])));
    pixels + source_accounting::metadata(url, &raster).expect("metadata fits")
}

impl Drop for DecodedImageCache {
    fn drop(&mut self) {
        // Every inline lease owns this cache, so all have already returned
        // their reservations before the cache itself can be dropped.
        debug_assert_eq!(self.inline_bytes, 0);
        self.process_budget
            .release(self.decoded_bytes.saturating_add(self.scene_bytes));
    }
}

impl DecodedImageCache {
    fn raster_bytes(entry: &CachedBackgroundImage) -> u64 {
        if entry.rasters.is_empty() {
            return match &entry.source {
                CachedBackgroundSource::Raster(image) => image_bytes(image),
                CachedBackgroundSource::Svg(_) => 0,
            };
        }
        entry.rasters.iter().fold(0, |sum: u64, (_, image)| {
            sum.saturating_add(image_bytes(image))
        })
    }

    pub(super) fn remaining_for(&self, url: &Url) -> u64 {
        let existing = self.prior_bytes(url);
        self.max_bytes.saturating_sub(
            self.decoded_bytes
                .saturating_sub(existing)
                .saturating_add(self.scene_bytes)
                .saturating_add(self.inline_bytes),
        )
    }

    /// Space for a new inline allocation, without replacement credit for a URL.
    pub(super) fn inline_remaining(&self) -> u64 {
        self.max_bytes.saturating_sub(
            self.decoded_bytes
                .saturating_add(self.scene_bytes)
                .saturating_add(self.inline_bytes),
        )
    }

    /// The scene of the SVG image at `url` that was built for `size`.
    pub(super) fn scene(&self, url: &Url, size: ImageRasterSize) -> Option<Arc<VectorImage>> {
        self.scenes
            .iter()
            .find(|cached| cached.size == size && &cached.url == url)
            .map(|cached| Arc::clone(&cached.scene))
    }

    /// Counts one draw of the image at `url`: a raster of `raster`'s size
    /// within its byte limit, or a scene when `raster` is `None`. With no
    /// draws left (see [`MAX_SVG_DRAWS_PER_IMAGE`]) the kept raster that
    /// stands in for the size is returned instead, if any; one spare raster
    /// may still be drawn for a size none stands in for.
    pub(super) fn take_svg_draw(
        &mut self,
        url: &Url,
        raster: Option<(ImageRasterSize, Option<u64>)>,
    ) -> SvgDraw {
        let Some(entry) = self.entries.get_mut(url) else {
            return SvgDraw::StandIn(None);
        };
        if !entry.may_draw(raster) {
            return SvgDraw::StandIn(
                raster.and_then(|(size, limit)| entry.nearest_raster(size, limit)),
            );
        }
        if entry.svg_draws < MAX_SVG_DRAWS_PER_IMAGE {
            entry.svg_draws += 1;
        } else {
            entry.spare_raster_drawn = true;
        }
        SvgDraw::Start
    }

    /// Whether the scene builder asked for the raster path for `url`.
    pub(super) fn is_raster_only(&self, url: &Url) -> bool {
        self.raster_only.contains(url)
    }

    /// Notes that `url` can only be drawn as pixels.
    pub(super) fn mark_raster_only(&mut self, url: Url) {
        self.raster_only.insert(url);
    }

    /// Keeps `scene` as the scene of `url` for `size`, when its heap bytes fit
    /// the budgets once the oldest scenes make room. A scene that cannot be
    /// kept is still good for the caller that built it; it is built again
    /// when it is asked for again.
    pub(super) fn insert_scene(
        &mut self,
        url: Url,
        size: ImageRasterSize,
        scene: Arc<VectorImage>,
    ) {
        let bytes = Self::scene_bytes(&url, &scene);
        self.remove_scene(&url, size);
        // A scene the rasters leave no room for would only push the others out.
        if self
            .decoded_bytes
            .saturating_add(self.inline_bytes)
            .saturating_add(bytes)
            > self.max_bytes
        {
            return;
        }
        while !self.scene_fits(bytes) && !self.scenes.is_empty() {
            self.release_scene(0);
        }
        if !self.scene_fits(bytes) || !self.process_budget.try_reserve(bytes) {
            return;
        }
        self.scene_bytes = self.scene_bytes.saturating_add(bytes);
        self.scenes.push(CachedScene {
            url,
            size,
            scene,
            bytes,
        });
    }

    pub(super) fn scene_bytes(url: &Url, scene: &VectorImage) -> u64 {
        // Charge metadata even for an empty scene, so entry count stays bounded.
        u64::try_from(scene.estimated_heap_bytes())
            .unwrap_or(u64::MAX)
            .saturating_add(
                (std::mem::size_of::<CachedScene>() + 2 * std::mem::size_of::<usize>()) as u64,
            )
            .saturating_add(url.as_str().len() as u64)
    }

    /// Whether `bytes` more of scene fit this set's byte budget.
    fn scene_fits(&self, bytes: u64) -> bool {
        self.decoded_bytes
            .saturating_add(self.scene_bytes)
            .saturating_add(self.inline_bytes)
            .saturating_add(bytes)
            <= self.max_bytes
    }

    fn remove_scene(&mut self, url: &Url, size: ImageRasterSize) {
        if let Some(at) = self
            .scenes
            .iter()
            .position(|cached| cached.size == size && &cached.url == url)
        {
            self.release_scene(at);
        }
    }

    fn release_scene(&mut self, at: usize) {
        let removed = self.scenes.remove(at);
        self.scene_bytes = self.scene_bytes.saturating_sub(removed.bytes);
        self.process_budget.release(removed.bytes);
    }

    pub(super) fn insert_source(
        &mut self,
        url: Url,
        source: CachedBackgroundSource,
    ) -> Result<(), (u64, u64)> {
        let source = match source {
            CachedBackgroundSource::Svg(document) => {
                CachedBackgroundSource::Svg(document.into_source_only())
            }
            raster => raster,
        };
        self.work.record(1);
        let previous = self.entries.get(&url);
        let change = self
            .source_ledger
            .plan(
                previous.map(|entry| &entry.source),
                &source,
                &url,
                &self.work,
            )
            .ok_or((self.max_bytes, u64::MAX))?;
        let replacement = CachedBackgroundImage {
            source,
            rasters: Vec::new(),
            svg_draws: previous.map_or(0, |entry| entry.svg_draws),
            spare_raster_drawn: previous.is_some_and(|entry| entry.spare_raster_drawn),
        };
        let next = self
            .decoded_bytes
            .checked_sub(previous.map(Self::raster_bytes).unwrap_or(0))
            .and_then(|base| change.apply_to(base))
            .and_then(|base| base.checked_add(Self::raster_bytes(&replacement)))
            .ok_or((self.max_bytes, u64::MAX))?;
        let limit = self
            .max_bytes
            .saturating_sub(self.scene_bytes)
            .saturating_sub(self.inline_bytes);
        if next > limit {
            return Err((limit, next));
        }
        if !self.reserve_decoded(next) {
            return Err((self.process_budget.available_for(self.decoded_bytes), next));
        }
        self.commit_entry(url, replacement, change, next, true);
        Ok(())
    }

    fn reserve_decoded(&self, next: u64) -> bool {
        next <= self.decoded_bytes || self.process_budget.try_reserve(next - self.decoded_bytes)
    }

    fn commit_entry(
        &mut self,
        url: Url,
        replacement: CachedBackgroundImage,
        change: SourceChange,
        next: u64,
        invalidate: bool,
    ) {
        // Remove old identities before replacing the entry drops its Arc.
        self.source_ledger.apply(change, &self.work);
        if next < self.decoded_bytes {
            self.process_budget.release(self.decoded_bytes - next);
        }
        self.decoded_bytes = next;
        if invalidate {
            self.raster_only.remove(&url);
            while let Some(at) = self.scenes.iter().position(|cached| cached.url == url) {
                self.release_scene(at);
            }
        }
        self.work.record(1);
        self.entries.insert(url, replacement);
    }

    /// Cache `image` as the raster of `url` at `size`, next to the rasters
    /// of other sizes. The oldest sizes make room when the size count or a
    /// byte budget would be exceeded; the error reports the budget left for
    /// `image` alone when even that does not fit.
    pub(super) fn insert_raster(
        &mut self,
        url: Url,
        source: CachedBackgroundSource,
        size: ImageRasterSize,
        image: Arc<DecodedImage>,
    ) -> Result<(), (u64, u64)> {
        self.work.record(1);
        let previous = self.entries.get(&url);
        let invalidate = previous.is_none() && matches!(source, CachedBackgroundSource::Svg(_));
        // An SVG entry keeps its document; a decoded raster is replaced whole,
        // so the old image is not held past its pixels' charge.
        let source = match previous {
            Some(entry) if matches!(entry.source, CachedBackgroundSource::Svg(_)) => {
                entry.source.clone()
            }
            _ => match source {
                CachedBackgroundSource::Svg(document) => {
                    CachedBackgroundSource::Svg(document.into_source_only())
                }
                raster => raster,
            },
        };
        let change = self
            .source_ledger
            .plan(
                previous.map(|entry| &entry.source),
                &source,
                &url,
                &self.work,
            )
            .ok_or((self.max_bytes, u64::MAX))?;
        let base = self
            .decoded_bytes
            .checked_sub(previous.map(Self::raster_bytes).unwrap_or(0))
            .and_then(|base| change.apply_to(base))
            .ok_or((self.max_bytes, u64::MAX))?;
        let per_available = self
            .max_bytes
            .saturating_sub(self.scene_bytes)
            .saturating_sub(self.inline_bytes)
            .saturating_sub(base);
        let actual = image_bytes(&image);
        // A decoded raster image has one size; only SVG keeps several.
        let svg_draws = previous.map_or(0, |entry| entry.svg_draws);
        let spare_raster_drawn = previous.is_some_and(|entry| entry.spare_raster_drawn);
        let mut rasters = match previous {
            Some(entry) if matches!(source, CachedBackgroundSource::Svg(_)) => {
                entry.rasters.clone()
            }
            _ => Vec::new(),
        };
        rasters.retain(|(cached, _)| *cached != size);
        rasters.push((size, image));
        let excess = rasters.len().saturating_sub(MAX_RASTER_SIZES);
        rasters.drain(..excess);
        loop {
            let total = rasters
                .iter()
                .try_fold(0_u64, |sum, (_, image)| sum.checked_add(image_bytes(image)));
            let next = total.and_then(|total| base.checked_add(total));
            if let Some(next) = next
                && next
                    <= self
                        .max_bytes
                        .saturating_sub(self.scene_bytes)
                        .saturating_sub(self.inline_bytes)
                && self.reserve_decoded(next)
            {
                self.commit_entry(
                    url,
                    CachedBackgroundImage {
                        source,
                        rasters,
                        svg_draws,
                        spare_raster_drawn,
                    },
                    change,
                    next,
                    invalidate,
                );
                return Ok(());
            }
            if rasters.len() == 1 {
                let limit = self
                    .process_budget
                    .available_for(self.decoded_bytes)
                    .saturating_sub(base)
                    .min(per_available);
                return Err((limit, actual));
            }
            rasters.remove(0);
        }
    }
}
