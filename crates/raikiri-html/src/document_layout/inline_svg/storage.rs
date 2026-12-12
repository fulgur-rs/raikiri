//! Bounded cache-owned XML and metadata, separate from image payload budgets.
//!
//! XML is charged once across root and picture ownership. The charge includes
//! a three-word Arc/header/alignment allowance and actual Vec capacities, not
//! allocator overhead or RSS. Font caches, transient builds and caller-owned
//! images are separate. Only picture admission can evict pictures: the least
//! recently used go first.

use std::mem::size_of;
use std::sync::Arc;

use raikiri_svg::{SvgError, SvgSceneError};

use super::{
    Built, ImageContent, InlineSvgCache, MAX_KEPT_RASTER_BYTES, MAX_KEPT_SCENE_BYTES,
    MAX_KEPT_STORAGE_BYTES, MAX_PICTURES, MAX_PREPARED_ROOTS, PictureKey, PreparedSvg, SvgKey,
};

#[derive(Debug, Clone, Copy)]
pub(super) struct Limits {
    pub(super) roots: usize,
    pub(super) pictures: usize,
    pub(super) storage: usize,
    pub(super) scenes: usize,
    pub(super) rasters: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            roots: MAX_PREPARED_ROOTS,
            pictures: MAX_PICTURES,
            storage: MAX_KEPT_STORAGE_BYTES,
            scenes: MAX_KEPT_SCENE_BYTES,
            rasters: MAX_KEPT_RASTER_BYTES,
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Payload {
    Scene(usize),
    Raster(usize),
}

impl Payload {
    fn of(content: &Built) -> Self {
        match content {
            Ok(ImageContent::Vector(scene)) => Self::Scene(scene.estimated_heap_bytes()),
            Ok(ImageContent::Raster(pixels)) => Self::Raster(pixels.rgba.len()),
            // A build that failed holds no picture, only its error.
            Err(_) => Self::Scene(0),
        }
    }
}

#[derive(Debug)]
struct KeptPicture {
    key: PictureKey,
    content: Built,
    payload: Payload,
}

#[derive(Debug)]
pub(super) struct Storage {
    roots: Vec<(SvgKey, PreparedSvg)>,
    pictures: Vec<KeptPicture>,
    limits: Limits,
    scene_bytes: usize,
    raster_bytes: usize,
}

impl Storage {
    pub(super) fn new(limits: Limits) -> Self {
        assert!(limits.roots <= MAX_PREPARED_ROOTS && limits.pictures <= MAX_PICTURES);
        Self {
            roots: Vec::with_capacity(limits.roots),
            pictures: Vec::with_capacity(limits.pictures),
            limits,
            scene_bytes: 0,
            raster_bytes: 0,
        }
    }

    pub(super) fn get(&self, key: &SvgKey) -> Option<PreparedSvg> {
        self.roots
            .iter()
            .find(|(stored, _)| stored == key)
            .map(|(_, value)| value.clone())
    }

    fn canonical(&self, source: &Arc<str>, hash: u64) -> Arc<str> {
        self.roots
            .iter()
            .map(|(_, value)| (&value.source, value.source_hash))
            .chain(
                self.pictures
                    .iter()
                    .map(|value| (&value.key.source, value.key.source_hash)),
            )
            .find(|(stored, stored_hash)| {
                *stored_hash == hash
                    && (Arc::ptr_eq(stored, source) || stored.as_ref() == source.as_ref())
            })
            .map_or_else(|| Arc::clone(source), |(stored, _)| Arc::clone(stored))
    }

    pub(super) fn insert(&mut self, key: SvgKey, mut value: PreparedSvg) -> PreparedSvg {
        value.source = self.canonical(&value.source, value.source_hash);
        // Invalidate an obsolete replacement slot even if the new source is
        // not admitted. Unrelated pictures are never evicted before a build.
        if let Some(index) = self.roots.iter().position(|(stored, _)| *stored == key) {
            self.roots.remove(index);
        }
        if self.limits.roots == 0
            || !self.source_fits_alone(&value.source)
            || self.storage_with(Some(&value.source), false) > self.limits.storage
        {
            return value;
        }
        while self.roots.len() >= self.limits.roots {
            self.roots.remove(0);
        }
        while self.storage_with(Some(&value.source), true) > self.limits.storage {
            let source = source_id(&self.roots[0].1.source);
            self.roots
                .retain(|(_, value)| source_id(&value.source) != source);
        }
        self.roots.push((key, value.clone()));
        value
    }

    fn picture_index(&self, key: &PictureKey) -> Option<usize> {
        self.pictures
            .iter()
            .position(|value| value.key.fingerprint == key.fingerprint && value.key == *key)
    }

    /// The picture kept for `key`, which becomes the most recently used.
    pub(super) fn picture(&mut self, key: &PictureKey) -> Option<Built> {
        let index = self.picture_index(key)?;
        let kept = self.pictures.remove(index);
        let content = kept.content.clone();
        self.pictures.push(kept);
        Some(content)
    }

    pub(super) fn keep(&mut self, mut key: PictureKey, content: &Built) {
        // Memory that could not be had may be there next time.
        let transient = matches!(content, Err(SvgSceneError::Svg(SvgError::AllocationFailed)));
        if transient || self.picture_index(&key).is_some() || self.limits.pictures == 0 {
            return;
        }
        key.source = self.canonical(&key.source, key.source_hash);
        if content.is_err() {
            self.keep_failure(key, content);
            return;
        }
        let payload = Payload::of(content);
        // A single oversized source or payload is refused without evicting
        // the pictures kept so far.
        if !self.payload_fits_alone(payload) || !self.source_fits_alone(&key.source) {
            return;
        }
        // Pictures used longer ago make room for the new one, so a picture
        // asked for again and again stays kept.
        while !self.payload_fits(payload) {
            let index = self
                .pictures
                .iter()
                .position(|kept| same_kind(kept.payload, payload))
                .expect("a payload that fits alone fits once its kind is evicted");
            let old = self.pictures.remove(index);
            self.uncharge(old.payload);
        }
        while self.pictures.len() >= self.limits.pictures {
            let old = self.pictures.remove(0);
            self.uncharge(old.payload);
        }
        while self.storage_with(Some(&key.source), true) > self.limits.storage {
            let source = self
                .roots
                .first()
                .map(|(_, value)| source_id(&value.source))
                .unwrap_or_else(|| source_id(&self.pictures[0].key.source));
            self.evict_source(source);
        }
        match payload {
            Payload::Scene(bytes) => self.scene_bytes += bytes,
            Payload::Raster(bytes) => self.raster_bytes += bytes,
        }
        self.pictures.push(KeptPicture {
            key,
            content: content.clone(),
            payload,
        });
    }

    /// Keeps a failed build in a free slot, or in the slot of the failure
    /// kept longest, when its source fits beside what is kept. A failure
    /// never makes a picture be drawn again.
    fn keep_failure(&mut self, key: PictureKey, content: &Built) {
        let room = self.pictures.len() < self.limits.pictures || self.evict_failure();
        if !room || self.storage_with(Some(&key.source), true) > self.limits.storage {
            return;
        }
        self.pictures.push(KeptPicture {
            key,
            content: content.clone(),
            payload: Payload::of(content),
        });
    }

    /// Drops the failure kept longest, if there is one.
    fn evict_failure(&mut self) -> bool {
        let failure = self.pictures.iter().position(|kept| kept.content.is_err());
        failure.map(|index| self.pictures.remove(index)).is_some()
    }

    /// Whether `payload` fits its budget with nothing else of its kind kept.
    fn payload_fits_alone(&self, payload: Payload) -> bool {
        match payload {
            Payload::Scene(bytes) => bytes <= self.limits.scenes,
            Payload::Raster(bytes) => bytes <= self.limits.rasters,
        }
    }

    /// Whether `payload` fits its budget beside what is kept.
    fn payload_fits(&self, payload: Payload) -> bool {
        match payload {
            Payload::Scene(bytes) => self
                .scene_bytes
                .checked_add(bytes)
                .is_some_and(|sum| sum <= self.limits.scenes),
            Payload::Raster(bytes) => self
                .raster_bytes
                .checked_add(bytes)
                .is_some_and(|sum| sum <= self.limits.rasters),
        }
    }

    fn uncharge(&mut self, payload: Payload) {
        match payload {
            Payload::Scene(bytes) => self.scene_bytes -= bytes,
            Payload::Raster(bytes) => self.raster_bytes -= bytes,
        }
    }

    fn evict_source(&mut self, source: usize) {
        self.roots
            .retain(|(_, value)| source_id(&value.source) != source);
        let mut index = 0;
        while index < self.pictures.len() {
            if source_id(&self.pictures[index].key.source) == source {
                let old = self.pictures.remove(index);
                self.uncharge(old.payload);
            } else {
                index += 1;
            }
        }
    }

    fn source_fits_alone(&self, source: &str) -> bool {
        self.metadata_bytes()
            .checked_add(source_charge(source))
            .is_some_and(|bytes| bytes <= self.limits.storage)
    }

    fn storage_with(&self, extra: Option<&Arc<str>>, roots: bool) -> usize {
        self.metadata_bytes()
            .saturating_add(self.source_bytes(extra, roots))
    }

    pub(super) fn metadata_bytes(&self) -> usize {
        size_of::<InlineSvgCache>()
            + self.roots.capacity() * size_of::<(SvgKey, PreparedSvg)>()
            + self.pictures.capacity() * size_of::<KeptPicture>()
    }

    fn source_bytes(&self, extra: Option<&Arc<str>>, roots: bool) -> usize {
        // The bounded scratch array is transient stack storage, not retained
        // cache metadata. Sorting makes union accounting O(K log K).
        let mut sources = [(0usize, 0usize); MAX_PREPARED_ROOTS + MAX_PICTURES + 1];
        let mut used = 0;
        if roots {
            for (_, value) in &self.roots {
                sources[used] = (source_id(&value.source), source_charge(&value.source));
                used += 1;
            }
        }
        for value in &self.pictures {
            sources[used] = (
                source_id(&value.key.source),
                source_charge(&value.key.source),
            );
            used += 1;
        }
        if let Some(source) = extra {
            sources[used] = (source_id(source), source_charge(source));
            used += 1;
        }
        sources[..used].sort_unstable_by_key(|&(pointer, _)| pointer);
        let mut previous = None;
        let mut total = 0usize;
        for &(pointer, bytes) in &sources[..used] {
            if previous != Some(pointer) {
                total = total.saturating_add(bytes);
                previous = Some(pointer);
            }
        }
        total
    }

    #[cfg(test)]
    pub(super) fn roots_len(&self) -> usize {
        self.roots.len()
    }

    #[cfg(test)]
    pub(super) fn pictures_len(&self) -> usize {
        self.pictures.len()
    }

    #[cfg(test)]
    pub(super) fn charges(&self) -> (usize, usize, usize, usize) {
        (
            self.metadata_bytes(),
            self.source_bytes(None, true),
            self.scene_bytes,
            self.raster_bytes,
        )
    }

    #[cfg(test)]
    pub(super) fn limits_mut(&mut self) -> &mut Limits {
        &mut self.limits
    }
}

/// Whether `a` and `b` are charged to the same payload budget.
fn same_kind(a: Payload, b: Payload) -> bool {
    std::mem::discriminant(&a) == std::mem::discriminant(&b)
}

fn source_id(source: &Arc<str>) -> usize {
    Arc::as_ptr(source) as *const () as usize
}

pub(super) fn source_charge(source: &str) -> usize {
    source.len().saturating_add(3 * size_of::<usize>())
}

#[cfg(test)]
mod tests;
