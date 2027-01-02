use super::box_sparse_table::BoxSparseTable;
use super::cache_context::CacheEpoch;
use crate::node::arena::BoxKey;
use raikiri_layout_style::{AlignedCalc, OwnedPropertyOverride, PreparedData, StyleMetadata};
use raikiri_style::ComputedValues;
use rustc_hash::FxHashMap as HashMap;
use std::sync::Arc;

pub(crate) mod recipes;

#[derive(Clone, Debug)]
pub(crate) enum LayoutBase {
    // The calling source key selects the computed values, even for a shared record.
    Source,
    Synthetic(Arc<ComputedValues>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PreparedStamp {
    pub(crate) source: CacheEpoch,
    pub(crate) recipe: CacheEpoch,
    pub(crate) metadata: CacheEpoch,
    pub(crate) topology: CacheEpoch,
}

#[derive(Clone, Debug)]
pub(crate) struct BoxStyleData {
    pub(crate) base: LayoutBase,
    pub(crate) recipe: Option<recipes::RecipeKind>,
    pub(crate) metadata: StyleMetadata,
    pub(crate) pass: Vec<OwnedPropertyOverride>,
    pub(crate) prepared: Arc<PreparedData>,
    pub(crate) stamp: PreparedStamp,
}

impl BoxStyleData {
    fn from_recipe(recipe: recipes::Recipe, stamp: PreparedStamp) -> Self {
        Self {
            base: LayoutBase::Synthetic(recipe.values),
            recipe: Some(recipe.kind),
            metadata: recipe.metadata,
            pass: Vec::new(),
            prepared: recipes::empty_prepared_data(),
            stamp,
        }
    }
}

// Keep one word per source, including those with no style yet. The high bit
// is free because a non-zero-sized Vec cannot exceed isize::MAX bytes.
#[derive(Clone, Copy, Debug, Default)]
struct SourceSlot(usize);

enum Binding {
    Missing,
    Private(usize),
    Shared(usize),
}

impl SourceSlot {
    const SHARED: usize = 1 << (usize::BITS - 1);

    fn private(index: usize) -> Self {
        Self(index + 1)
    }

    fn shared(index: usize) -> Self {
        Self(Self::SHARED | index)
    }

    fn binding(self) -> Binding {
        match self.0 {
            0 => Binding::Missing,
            n if n >= Self::SHARED => Binding::Shared(n - Self::SHARED),
            n => Binding::Private(n - 1),
        }
    }
}

// A node can acquire a pass override independently of its edge context.
// Each store therefore detaches only the layer that was actually written.
#[derive(Debug)]
pub(super) struct SourceStyles<T, K = StyleMetadata> {
    indices: Vec<SourceSlot>,
    entries: Vec<Option<T>>,
    shared: Vec<(K, T)>,
}

impl<T, K> Default for SourceStyles<T, K> {
    fn default() -> Self {
        Self {
            indices: Vec::new(),
            entries: Vec::new(),
            shared: Vec::new(),
        }
    }
}

impl<T: Clone, K: PartialEq> SourceStyles<T, K> {
    pub(super) fn reserve(&mut self, sources: usize, private: usize) {
        self.indices
            .reserve_exact(sources.saturating_sub(self.indices.len()));
        self.entries
            .reserve_exact(private.saturating_sub(self.entries.len()));
    }

    fn slot(&mut self, index: usize) -> &mut SourceSlot {
        if self.indices.len() <= index {
            self.indices.resize(index + 1, SourceSlot::default());
        }
        &mut self.indices[index]
    }

    pub(super) fn shared_count(&self) -> usize {
        self.shared.len()
    }

    pub(super) fn share(&mut self, index: usize, metadata: K, build: impl FnOnce() -> T) {
        let slot = self
            .shared
            .iter()
            .position(|(m, _)| *m == metadata)
            .unwrap_or_else(|| {
                self.shared.push((metadata, build()));
                self.shared.len() - 1
            });
        *self.slot(index) = SourceSlot::shared(slot);
    }

    pub(super) fn get(&self, index: usize) -> Option<&T> {
        match self.indices.get(index)?.binding() {
            Binding::Missing => None,
            Binding::Private(i) => self.entries[i].as_ref(),
            Binding::Shared(i) => Some(&self.shared[i].1),
        }
    }

    pub(super) fn get_mut(&mut self, index: usize) -> Option<&mut T> {
        let slot = self.indices.get_mut(index)?;
        match slot.binding() {
            Binding::Missing => None,
            Binding::Private(i) => self.entries[i].as_mut(),
            Binding::Shared(i) => {
                Self::reserve_extra(&mut self.entries);
                let next = self.entries.len();
                self.entries.push(Some(self.shared[i].1.clone()));
                *slot = SourceSlot::private(next);
                self.entries.last_mut().unwrap().as_mut()
            }
        }
    }

    // Exceptional bindings and isolated writes can exceed the estimate.
    // Avoid doubling a document-sized allocation on the first such write.
    fn reserve_extra(entries: &mut Vec<Option<T>>) {
        if entries.len() == entries.capacity() {
            entries.reserve_exact((entries.len() / 16).max(4));
        }
    }

    pub(super) fn insert(&mut self, index: usize, value: T) -> Option<T> {
        let next = self.entries.len();
        let slot = self.slot(index);
        if let Binding::Private(i) = slot.binding() {
            return self.entries[i].replace(value);
        }
        *slot = SourceSlot::private(next);
        Self::reserve_extra(&mut self.entries);
        self.entries.push(Some(value));
        None
    }

    fn take(&mut self, index: usize) -> Option<T> {
        let slot = self.indices.get_mut(index)?;
        match slot.binding() {
            Binding::Missing => None,
            Binding::Private(i) => self.entries[i].take(),
            Binding::Shared(i) => {
                *slot = SourceSlot::default();
                Some(self.shared[i].1.clone())
            }
        }
    }

    pub(super) fn drain(&mut self) -> impl Iterator<Item = T> + '_ {
        self.indices.clear();
        self.shared.clear();
        self.entries.drain(..).flatten()
    }
}

/// Document-owned box facts and the backstop for escaped legacy calc handles.
#[derive(Debug, Default)]
pub(crate) struct BoxStyleStore {
    source: SourceStyles<BoxStyleData>,
    generated: HashMap<BoxKey, BoxStyleData>,
    icb: Option<BoxStyleData>,
    retired: Vec<BoxStyleData>,
    pub(crate) calc_values: Vec<Arc<AlignedCalc>>,
    pub(crate) pending: BoxSparseTable<Vec<OwnedPropertyOverride>>,
    stamp: PreparedStamp,
    ready: Option<PreparedStamp>,
    poisoned: bool,
}

impl Clone for BoxStyleStore {
    fn clone(&self) -> Self {
        let mut cloned = Self {
            calc_values: self.calc_values.clone(),
            stamp: self.stamp,
            poisoned: self.poisoned,
            ..Self::default()
        };
        // Keep escaped handles alive, but never certify records for another document.
        cloned.invalidate_source();
        cloned.poisoned |= !cloned.stamp.recipe.advance();
        cloned
    }
}

impl BoxStyleStore {
    pub(crate) fn stamp(&self) -> PreparedStamp {
        self.stamp
    }

    pub(crate) fn begin_publication(&mut self) {
        self.ready = None;
    }

    pub(crate) fn finish_publication(&mut self, stamp: PreparedStamp) -> bool {
        if self.poisoned
            || stamp != self.stamp
            || self
                .source
                .entries
                .iter()
                .flatten()
                .chain(self.source.shared.iter().map(|(_, record)| record))
                .chain(self.icb.iter())
                .chain(self.generated.values())
                .any(|record| record.stamp != stamp)
        {
            return false;
        }
        self.retired.clear();
        self.ready = Some(stamp);
        true
    }

    pub(crate) fn is_ready(&self) -> bool {
        !self.poisoned && self.ready == Some(self.stamp)
    }

    pub(crate) fn get(&self, key: BoxKey) -> Option<&BoxStyleData> {
        match key {
            BoxKey::Source(index) => self.source.get(index),
            BoxKey::InitialContainingBlock => self.icb.as_ref(),
            _ => self.generated.get(&key),
        }
    }

    pub(crate) fn get_mut(&mut self, key: BoxKey) -> Option<&mut BoxStyleData> {
        match key {
            BoxKey::Source(index) => self.source.get_mut(index),
            BoxKey::InitialContainingBlock => self.icb.as_mut(),
            _ => self.generated.get_mut(&key),
        }
    }

    pub(crate) fn insert(&mut self, key: BoxKey, data: BoxStyleData) {
        self.begin_publication();
        let old = match key {
            BoxKey::Source(index) => self.source.insert(index, data),
            BoxKey::InitialContainingBlock => self.icb.replace(data),
            _ => self.generated.insert(key, data),
        };
        if let Some(old) = old {
            self.retired.push(old);
        }
    }

    pub(crate) fn take(&mut self, key: BoxKey) -> Option<BoxStyleData> {
        match key {
            BoxKey::Source(index) => self.source.take(index),
            BoxKey::InitialContainingBlock => self.icb.take(),
            _ => self.generated.remove(&key),
        }
    }

    pub(crate) fn begin_session(&mut self) {
        self.begin_publication();
        self.pending.clear();
        for record in self
            .source
            .entries
            .iter_mut()
            .flatten()
            .chain(self.icb.iter_mut())
            .chain(self.generated.values_mut())
        {
            record.pass.clear();
        }
    }

    pub(super) fn reserve_sources(&mut self, count: usize, private: usize) {
        self.source.reserve(count, private);
    }

    pub(super) fn share_inline(&mut self, index: usize, metadata: StyleMetadata) {
        self.source.share(index, metadata, || BoxStyleData {
            base: LayoutBase::Source,
            recipe: None,
            metadata,
            pass: Vec::new(),
            prepared: recipes::empty_prepared_data(),
            stamp: self.stamp,
        });
    }

    pub(super) fn private_sources(&self) -> usize {
        self.source.entries.len()
    }

    pub(super) fn shared_source(&self, key: BoxKey) -> bool {
        if let BoxKey::Source(index) = key {
            return self
                .source
                .indices
                .get(index)
                .is_some_and(|slot| matches!(slot.binding(), Binding::Shared(_)));
        }
        false
    }

    pub(super) fn stamp_shared(&mut self, stamp: PreparedStamp) {
        for (_, record) in &mut self.source.shared {
            record.stamp = stamp;
        }
    }

    pub(super) fn publish_neutral(&mut self, index: usize, node: &crate::node::Node) {
        let key = BoxKey::Source(index);
        let facts = recipes::BoxFacts {
            direction: raikiri_layout_style::values::Direction::Ltr,
            metadata: super::style_views::metadata::node_metadata(
                node,
                raikiri_layout_style::StyleFlags::EMPTY,
            ),
        };
        if node.kind() != raikiri_traits::NodeKind::Text {
            self.publish_recipe(key, recipes::neutral_source(facts));
            return;
        }
        self.invalidate_recipe();
        self.pending.remove(key);
        self.source.share(index, facts.metadata, || {
            BoxStyleData::from_recipe(recipes::neutral_source(facts), self.stamp)
        });
    }

    pub(crate) fn begin_bridge(&mut self) {
        self.begin_publication();
        self.retired.extend(self.source.drain());
        self.pending.clear();
        for record in self.icb.iter_mut().chain(self.generated.values_mut()) {
            record.pass.clear();
        }
    }

    pub(crate) fn invalidate_metadata(&mut self) {
        self.begin_publication();
        self.poisoned |= !self.stamp.metadata.advance();
    }

    pub(crate) fn publish_recipe(&mut self, key: BoxKey, recipe: recipes::Recipe) {
        self.invalidate_recipe();
        self.pending.remove(key);
        self.insert(key, BoxStyleData::from_recipe(recipe, self.stamp));
    }

    pub(crate) fn invalidate_source(&mut self) {
        self.begin_publication();
        self.poisoned |= !self.stamp.source.advance();
        self.poisoned |= !self.stamp.topology.advance();
        self.poisoned |= !self.stamp.metadata.advance();
    }

    pub(crate) fn refresh_recipe(&mut self, key: BoxKey, recipe: recipes::Recipe) {
        let pass = if self
            .get(key)
            .is_some_and(|record| record.recipe == Some(recipe.kind))
        {
            std::mem::take(&mut self.get_mut(key).unwrap().pass)
        } else {
            Vec::new()
        };
        self.publish_recipe(key, recipe);
        self.get_mut(key).unwrap().pass = pass;
    }

    pub(crate) fn invalidate_key(&mut self, key: BoxKey) {
        self.begin_publication();
        if let Some(old) = self.take(key) {
            self.retired.push(old);
        }
        if matches!(key, BoxKey::Source(_)) {
            self.poisoned |= !self.stamp.source.advance();
        }
        self.invalidate_recipe();
    }

    pub(crate) fn invalidate_anonymous_tables(&mut self) {
        self.pending.clear_tables();
        self.begin_publication();
        self.retired
            .extend(self.generated.drain().map(|(_, record)| record));
        self.invalidate_recipe();
    }

    pub(crate) fn invalidate_anonymous_cells(&mut self) {
        self.pending.clear_cells();
        self.begin_publication();
        self.retired.extend(
            self.generated
                .extract_if(|key, _| matches!(key, BoxKey::AnonymousCell(_)))
                .map(|(_, record)| record),
        );
        self.invalidate_recipe();
    }

    fn invalidate_recipe(&mut self) {
        self.begin_publication();
        self.poisoned |= !self.stamp.recipe.advance();
        self.poisoned |= !self.stamp.metadata.advance();
        self.poisoned |= !self.stamp.topology.advance();
    }
}

#[cfg(test)]
mod tests;
