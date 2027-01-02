use rustc_hash::FxHashMap as HashMap;
use std::cell::{OnceCell, RefCell};
use std::sync::Arc;

use super::box_style_data::{BoxStyleData, LayoutBase, PreparedStamp, SourceStyles, recipes};
use crate::{
    Document,
    layout::context::LayoutSession,
    node::{FormattingContext, arena::BoxKey},
};
use raikiri_layout_style::values::{Dimension, LengthPercentageAuto, Position};
use raikiri_layout_style::{
    BoxStyle, LayoutStyleView, OwnedPropertyOverride, PercentBasis, PreparedData, PreparedStyle,
    StyleMetadata, ViewContext,
};
use raikiri_style::{CascadeResult, ComputedValues};
use raikiri_traits::NodeKind;

pub(crate) mod finished;
pub(crate) mod frozen;
pub(super) mod metadata;
mod overrides;
pub(crate) use overrides::ScopedOverrides;

#[derive(Clone, Copy, Debug)]
#[repr(usize)]
pub(crate) enum ReadRole {
    FlexContainer,
    FlexItem,
    GridContainer,
    GridItem,
    CoreContainer,
    BlockContainer,
    BlockItem,
    Oof,
    /// The box's own style with no role context: no transposed block view,
    /// no containing-block claims and no block-item percentage basis.
    Physical,
    /// The paginator's reads of a laid-out box.
    Pagination,
}

/// A box's style along the axis pagination breaks the flow on, read one fact
/// at a time. See [`LayoutSession::block_axis`].
pub(crate) struct BlockAxis<'s> {
    session: &'s LayoutSession<'s>,
    idx: usize,
    snapshot: Option<&'s crate::layout::block_axis_style::BlockAxisStyle>,
    /// The view the facts are read from, built by the first one that needs it.
    view: std::cell::OnceCell<LayoutStyleView<'s>>,
}

impl BlockAxis<'_> {
    fn read<T>(
        &self,
        snapshot: impl FnOnce(&crate::layout::block_axis_style::BlockAxisStyle) -> T,
        view: impl FnOnce(&LayoutStyleView<'_>) -> T,
    ) -> T {
        match self.snapshot {
            Some(facts) => snapshot(facts),
            None => view(
                self.view
                    .get_or_init(|| self.session.pagination_style(self.idx)),
            ),
        }
    }

    pub(crate) fn height(&self) -> Dimension {
        self.read(|facts| facts.height, |style| style.height())
    }

    pub(crate) fn min_height(&self) -> LengthPercentageAuto {
        self.read(|facts| facts.min_height, |style| style.min_height())
    }

    pub(crate) fn max_height(&self) -> LengthPercentageAuto {
        self.read(|facts| facts.max_height, |style| style.max_height())
    }

    pub(crate) fn margin_top(&self) -> LengthPercentageAuto {
        self.read(|facts| facts.margin.top, |style| style.margin_top())
    }

    pub(crate) fn margin_bottom(&self) -> LengthPercentageAuto {
        self.read(|facts| facts.margin.bottom, |style| style.margin_bottom())
    }

    pub(crate) fn aspect_ratio(&self) -> Option<f32> {
        self.read(|facts| facts.aspect_ratio, |style| style.aspect_ratio())
    }
}

#[derive(Clone)]
pub(crate) struct PreparedBox<'a> {
    prepared: PreparedStyle<'a>,
    context: ViewContext,
    /// The reduced physical style of the box, filled by the first read that no
    /// override and no percentage basis touches. It dies with the preparation.
    physical: OnceCell<Box<BoxStyle>>,
}

// Every preparation visits all source nodes in arena order. Only generated
// boxes need a lookup by their separate, potentially sparse keys.
#[derive(Default)]
struct PreparedBoxes<'a> {
    source: SourceStyles<PreparedBox<'a>, (StyleMetadata, Option<usize>)>,
    generated: HashMap<BoxKey, PreparedBox<'a>>,
    // Adjacent cells and paragraphs often share their immutable inputs. Keep
    // one unmodified reduction across boxes, even when their borders differ.
    recent: RefCell<Option<(BoxKey, BoxStyle)>>,
}

impl<'a> PreparedBoxes<'a> {
    fn clear(&mut self) {
        drop(self.source.drain());
        self.generated.clear();
        *self.recent.get_mut() = None;
    }

    fn get(&self, key: &BoxKey) -> Option<&PreparedBox<'a>> {
        match key {
            BoxKey::Source(index) => self.source.get(*index),
            _ => self.generated.get(key),
        }
    }

    fn get_mut(&mut self, key: &BoxKey) -> Option<&mut PreparedBox<'a>> {
        match key {
            BoxKey::Source(index) => self.source.get_mut(*index),
            _ => self.generated.get_mut(key),
        }
    }

    #[cfg(test)]
    fn contains_key(&self, key: &BoxKey) -> bool {
        self.get(key).is_some()
    }
}

pub(crate) struct StyleViews<'a> {
    cascade: &'a CascadeResult,
    boxes: PreparedBoxes<'a>,
    // Primitives may retain snapshot handles after their frame has been popped.
    // Keep unique payloads across bridge replacement for the rest of the session.
    snapshot_calcs: HashMap<usize, Arc<raikiri_layout_style::AlignedCalc>>,
    prepared_publication: Option<super::cache_context::CacheEpoch>,
    prepared_stamp: Option<PreparedStamp>,
    preparation_batch: bool,
    deferred_calc_prefix: Option<usize>,
    /// Whether any element of the cascade names a page, found on first use.
    names_pages: OnceCell<bool>,
}

impl<'a> StyleViews<'a> {
    /// The cascade the views read.
    pub(crate) fn cascade(&self) -> &'a CascadeResult {
        self.cascade
    }

    /// Whether any element of `cascade` names a page. The answer for the
    /// cascade the views read is found once; another one, such as the
    /// transposed cascade of pagination along the inline axis, is searched.
    pub(crate) fn names_pages(&self, cascade: &CascadeResult) -> bool {
        if std::ptr::eq(cascade, self.cascade) {
            *self
                .names_pages
                .get_or_init(|| super::page::has_named_pages(self.cascade))
        } else {
            super::page::has_named_pages(cascade)
        }
    }

    pub(crate) fn new(cascade: &'a CascadeResult) -> Self {
        Self {
            cascade,
            boxes: PreparedBoxes::default(),
            snapshot_calcs: HashMap::default(),
            prepared_publication: None,
            prepared_stamp: None,
            preparation_batch: false,
            deferred_calc_prefix: None,
            names_pages: OnceCell::new(),
        }
    }

    // A validation covers exactly one immutable pair of values and bindings.
    // Keep borrowed and recipe-owned values in separate lifetime domains.
    fn same_inputs(
        &self,
        (ak, a): (BoxKey, &BoxStyleData),
        (bk, b): (BoxKey, &BoxStyleData),
    ) -> bool {
        Arc::ptr_eq(&a.prepared, &b.prepared)
            && match (ak, &a.base, bk, &b.base) {
                (BoxKey::Source(x), LayoutBase::Source, BoxKey::Source(y), LayoutBase::Source) => {
                    std::ptr::eq(&self.cascade.computed[x], &self.cascade.computed[y])
                }
                (_, LayoutBase::Synthetic(x), _, LayoutBase::Synthetic(y)) => Arc::ptr_eq(x, y),
                _ => false,
            }
    }

    fn bind(cascade: &'a CascadeResult, idx: usize, record: &BoxStyleData) -> PreparedStyle<'a> {
        match &record.base {
            LayoutBase::Source => PreparedStyle::from_data(
                &cascade.computed[idx],
                record.metadata,
                record.prepared.clone(),
            ),
            LayoutBase::Synthetic(values) => PreparedStyle::from_shared_data(
                values.clone(),
                record.metadata,
                record.prepared.clone(),
            ),
        }
        .expect("foundation data is checked against the current computed values")
    }

    fn prepare(&mut self, doc: &mut Document, scoped: &ScopedOverrides) {
        scoped.assert_inactive();
        doc.layout_cache_context.publish_metadata();
        doc.box_style_data.invalidate_metadata();
        self.prepared_stamp = None;
        let non_text = self.prepare_foundations(doc);
        self.boxes.clear();
        self.boxes
            .source
            .reserve(doc.nodes.len(), doc.box_style_data.private_sources());
        // Text recipes often alternate with elements sharing a computed style.
        let mut reserved_fallback = false;
        let mut last_source = None::<(&BoxStyleData, usize)>;
        let mut last_recipe = None::<(&BoxStyleData, usize)>;
        for idx in doc.nodes.layout_keys() {
            let key = doc.nodes.box_key(idx).expect("prepared layout key exists");
            let record = doc
                .box_style_data
                .get(key)
                .expect("box foundation is prepared");
            if doc.box_style_data.shared_source(key) {
                // The cascade is borrowed for the entire preparation. Its addresses
                // distinguish character styles with identical layout metadata.
                // Bound the linear search for documents with many distinct styles.
                let identity = match record.base {
                    LayoutBase::Synthetic(_) => None,
                    LayoutBase::Source => {
                        Some(std::ptr::from_ref(&self.cascade.computed[idx]).addr())
                    }
                };
                const SHARING_LIMIT: usize = 16;
                if identity.is_none() || self.boxes.source.shared_count() < SHARING_LIMIT {
                    self.boxes
                        .source
                        .share(idx, (record.metadata, identity), || PreparedBox {
                            prepared: Self::bind(self.cascade, idx, record),
                            context: ViewContext::default(),
                            physical: OnceCell::new(),
                        });
                    continue;
                }
                if !reserved_fallback {
                    self.boxes.source.reserve(doc.nodes.len(), non_text);
                    reserved_fallback = true;
                }
            }
            let last = match record.base {
                LayoutBase::Source => &mut last_source,
                LayoutBase::Synthetic(_) => &mut last_recipe,
            };
            let prepared = if let Some((previous, index)) = *last
                && self.same_inputs((BoxKey::Source(index), previous), (key, record))
            {
                let mut prepared = self.boxes.source.get(index).unwrap().prepared.clone();
                prepared.set_metadata(record.metadata);
                prepared
            } else {
                Self::bind(self.cascade, idx, record)
            };
            let entry = PreparedBox {
                prepared,
                context: ViewContext::default(),
                physical: OnceCell::new(),
            };
            if let BoxKey::Source(index) = key {
                *last = Some((record, index));
                self.boxes.source.insert(index, entry);
            } else {
                self.boxes.generated.insert(key, entry);
            }
        }
        let stamp = doc.box_style_data.stamp();
        assert!(
            doc.box_style_data.finish_publication(stamp),
            "box preparation epochs are valid"
        );
        self.prepared_stamp = Some(stamp);
        self.prepared_publication = Some(doc.layout_cache_context.publication_epoch());
    }

    fn prepare_foundations(&mut self, doc: &mut Document) -> usize {
        // Every live box needs a foundation even when Taffy never queries its view.
        // The range iterator owns indices; source values stay externally borrowed.
        let inline_boxes = metadata::inline_boxes(doc, self.cascade);
        let mut non_text = 0;
        let mut private = 0;
        for (node, inline) in doc.nodes.iter().zip(&inline_boxes) {
            if node.kind() != NodeKind::Text {
                non_text += 1;
                private += usize::from(!inline);
            }
        }
        doc.box_style_data.reserve_sources(doc.nodes.len(), private);
        let mut counted_calcs = false;
        let mut last_empty: Option<&ComputedValues> = None;
        let mut last_recipe = None;
        for idx in doc.nodes.layout_keys() {
            let key = doc.nodes.box_key(idx).expect("foundation key is live");
            if doc.box_style_data.get(key).is_none()
                && matches!(key, BoxKey::Source(_))
                && doc.nodes[idx].kind() != NodeKind::Element
            {
                doc.box_style_data.publish_neutral(idx, &doc.nodes[idx]);
            }
            if let Some(record) = doc.box_style_data.get(key)
                && record.recipe.is_some()
                && let Some(recipe) = recipes::refresh(doc, self.cascade, key, idx, record)
            {
                if doc.box_style_data.shared_source(key) {
                    doc.box_style_data.publish_neutral(idx, &doc.nodes[idx]);
                } else {
                    doc.box_style_data.refresh_recipe(key, recipe);
                }
            }
            match doc.box_style_data.get(key) {
                Some(record) => {
                    let is_recipe = record.recipe.is_some();
                    assert_eq!(
                        matches!(record.base, LayoutBase::Synthetic(_)),
                        record.recipe.is_some(),
                        "synthetic bases carry an explicit recipe origin"
                    );
                    if let LayoutBase::Source = &record.base {
                        let source = idx;
                        let metadata = metadata::prepare_metadata(
                            doc,
                            self.cascade,
                            idx,
                            inline_boxes.get(idx).copied().unwrap_or(false),
                        );
                        let valid = PreparedStyle::from_data(
                            &self.cascade.computed[source],
                            metadata,
                            record.prepared.clone(),
                        )
                        .is_ok();
                        if valid
                            && doc.box_style_data.shared_source(key)
                            && metadata
                                .flags
                                .contains(raikiri_layout_style::StyleFlags::INLINE_BOX)
                        {
                            doc.box_style_data.share_inline(idx, metadata);
                        } else if valid {
                            doc.box_style_data.get_mut(key).unwrap().metadata = metadata;
                        } else {
                            let prepared = self.prepare_data(doc, &self.cascade.computed[source]);
                            let pass =
                                std::mem::take(&mut doc.box_style_data.get_mut(key).unwrap().pass);
                            // Replacing through the store retires the previous binding data.
                            doc.box_style_data.insert(
                                key,
                                BoxStyleData {
                                    base: LayoutBase::Source,
                                    recipe: None,
                                    metadata,
                                    pass,
                                    prepared,
                                    stamp: doc.box_style_data.stamp(),
                                },
                            );
                        }
                    } else if let LayoutBase::Synthetic(values) = &record.base
                        && !last_recipe
                            .and_then(|old| doc.box_style_data.get(old).map(|data| (old, data)))
                            .is_some_and(|old| self.same_inputs(old, (key, record)))
                        && PreparedStyle::from_shared_data(
                            values.clone(),
                            record.metadata,
                            record.prepared.clone(),
                        )
                        .is_err()
                    {
                        // A recipe that takes a box's calc sizes, such as the
                        // item of a `::before` or `::after`, binds them here.
                        let values = values.clone();
                        let prepared = self.prepare_data(doc, &values);
                        let record = doc.box_style_data.get_mut(key).unwrap();
                        let (recipe, metadata) = (record.recipe, record.metadata);
                        let pass = std::mem::take(&mut record.pass);
                        // Replacing through the store retires the previous binding data.
                        doc.box_style_data.insert(
                            key,
                            BoxStyleData {
                                base: LayoutBase::Synthetic(values),
                                recipe,
                                metadata,
                                pass,
                                prepared,
                                stamp: doc.box_style_data.stamp(),
                            },
                        );
                    }
                    if is_recipe {
                        last_recipe = Some(key);
                    }
                }
                None => {
                    let BoxKey::Source(source) = key else {
                        panic!(
                            "generated box must publish its explicit recipe before binding: {key:?}"
                        );
                    };
                    assert_ne!(
                        doc.nodes[idx].display(),
                        raikiri_style::property::DisplayValue::Contents,
                        "neutralized source must publish its explicit recipe before binding"
                    );
                    let metadata = metadata::prepare_metadata(
                        doc,
                        self.cascade,
                        idx,
                        inline_boxes.get(idx).copied().unwrap_or(false),
                    );
                    // Only empty bindings can be reused across new boxes.
                    let values = &self.cascade.computed[source];
                    let prepared = if last_empty.is_some_and(|old| std::ptr::eq(old, values)) {
                        recipes::empty_prepared_data()
                    } else {
                        let data = self.prepare_data(doc, values);
                        if data.owners().len() == 0 {
                            last_empty = Some(values);
                        }
                        data
                    };
                    if metadata
                        .flags
                        .contains(raikiri_layout_style::StyleFlags::INLINE_BOX)
                        && prepared.owners().len() == 0
                    {
                        doc.box_style_data.share_inline(idx, metadata);
                    } else {
                        // Count exceptional bindings only if we actually encounter one.
                        if inline_boxes[idx] && !counted_calcs {
                            let empty = recipes::empty_prepared_data();
                            let calcs = inline_boxes
                                .iter()
                                .enumerate()
                                .skip(idx)
                                .filter(|&(i, inline)| {
                                    *inline
                                        && PreparedStyle::from_data(
                                            &self.cascade.computed[i],
                                            StyleMetadata::default(),
                                            empty.clone(),
                                        )
                                        .is_err()
                                })
                                .count();
                            doc.box_style_data
                                .reserve_sources(doc.nodes.len(), private + calcs);
                            counted_calcs = true;
                        }
                        doc.box_style_data.insert(
                            key,
                            BoxStyleData {
                                base: LayoutBase::Source,
                                recipe: None,
                                metadata,
                                pass: Vec::new(),
                                prepared,
                                stamp: doc.box_style_data.stamp(),
                            },
                        );
                    }
                }
            }
            if let Some(pending) = doc.box_style_data.pending.remove(key) {
                doc.box_style_data
                    .get_mut(key)
                    .unwrap()
                    .pass
                    .extend(pending);
            }
        }
        // Recipe creation may advance epochs while filling neutral source holes.
        let stamp = doc.box_style_data.stamp();
        doc.box_style_data.stamp_shared(stamp);
        for idx in doc.nodes.layout_keys() {
            let key = doc.nodes.box_key(idx).unwrap();
            if !doc.box_style_data.shared_source(key) {
                doc.box_style_data.get_mut(key).unwrap().stamp = stamp;
            }
        }
        non_text
    }

    fn prepare_data(&mut self, doc: &mut Document, values: &ComputedValues) -> Arc<PreparedData> {
        // Equal expressions of one box share an owner. They come from CSS, so
        // keep randomized hashing for their exact bit keys.
        let mut owners = std::collections::HashMap::new();
        let mut has_calcs = false;
        let data = PreparedData::prepare_with(values, |_, expression, range| {
            has_calcs = true;
            let key = (expression.clone(), range);
            owners
                .entry(key)
                .or_insert_with(|| {
                    let payload =
                        Arc::new(raikiri_layout_style::AlignedCalc::new(expression, range));
                    // Retain before a view can publish the raw handle.
                    doc.box_style_data.calc_values.push(payload.clone());
                    payload
                })
                .clone()
        })
        .expect("calc owners match source expressions and ranges");
        if has_calcs {
            Arc::new(data)
        } else {
            recipes::empty_prepared_data()
        }
    }
}

impl LayoutSession<'_> {
    #[inline]
    pub(crate) fn assert_style_queries_allowed(&self) {
        self.assert_native_style_access_allowed();
        self.assert_outside_preparation_batch();
    }

    #[inline]
    fn assert_outside_preparation_batch(&self) {
        assert!(
            !self.style_views.preparation_batch,
            "style queries run after the preparation batch"
        );
    }

    pub(crate) fn assert_native_style_access_allowed(&self) {
        assert!(
            !self.context.pagination_on_transposed_axes,
            "native style queries and updates are forbidden during transposed pagination"
        );
    }

    pub(crate) fn with_style_preparation_batch<R, E>(
        &mut self,
        run: impl FnOnce(&mut Self) -> Result<R, E>,
    ) -> Result<R, E> {
        self.assert_style_queries_allowed();
        self.assert_preparation_outside_legacy_scopes();
        self.style_views.preparation_batch = true;
        self.style_views.prepared_stamp = None;
        self.document.box_style_data.begin_publication();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(self)));
        self.style_views.preparation_batch = false;
        let old_prefix = self.style_views.deferred_calc_prefix.take();
        match result {
            Ok(Ok(value)) => {
                self.publish_layout_cache_mutations();
                self.prepare_style_views();
                if let Some(length) = old_prefix {
                    self.retire_calc_prefix(length);
                }
                Ok(value)
            }
            Ok(Err(error)) => Err(error),
            Err(payload) => std::panic::resume_unwind(payload),
        }
    }

    pub(crate) fn finish_style_bridge(&mut self, old_calc_len: usize) {
        if self.style_views.preparation_batch {
            self.style_views.deferred_calc_prefix = Some(old_calc_len);
            return;
        }
        self.prepare_style_views();
        self.retire_calc_prefix(old_calc_len);
    }

    fn retire_calc_prefix(&mut self, length: usize) {
        // Append after the retiring prefix to preserve escaped snapshot handles.
        self.document
            .box_style_data
            .calc_values
            .extend(self.style_views.snapshot_calcs.values().cloned());
        self.document.box_style_data.calc_values.drain(..length);
    }

    pub(crate) fn retain_snapshot_calcs(
        &mut self,
        owners: impl IntoIterator<Item = Arc<raikiri_layout_style::AlignedCalc>>,
    ) {
        let views = &mut self.style_views;
        for owner in owners {
            let identity = Arc::as_ptr(&owner) as usize;
            if let std::collections::hash_map::Entry::Vacant(slot) =
                views.snapshot_calcs.entry(identity)
            {
                slot.insert(owner.clone());
                self.document.box_style_data.calc_values.push(owner);
            }
        }
    }

    /// The box's own style with no role context.
    #[inline]
    pub(crate) fn physical_style(&self, idx: usize) -> LayoutStyleView<'_> {
        self.query_style(idx, ReadRole::Physical)
    }

    /// The inline size of a vertical paragraph, including a physical height
    /// keyword retained separately from the horizontal layout fallback.
    pub(crate) fn vertical_ifc_height(&self, idx: usize) -> Dimension {
        let height = self.physical_style(idx).size().height;
        if !height.is_auto()
            || !self.nodes[idx]
                .ifc
                .as_ref()
                .is_some_and(|root| root.writing_mode != shodo::geometry::WritingMode::HorizontalTb)
        {
            return height;
        }
        self.vertical_box_height(idx)
    }

    /// The inline size of a box in a vertical writing mode: its physical
    /// height, with a height keyword retained separately from the horizontal
    /// layout fallback restored. A keyword is retained only for a height the
    /// bridge hands Taffy as `auto`.
    pub(crate) fn vertical_box_height(&self, idx: usize) -> Dimension {
        let height = self.physical_style(idx).size().height;
        match self.retained_height_keyword(idx) {
            Some(raikiri_style::ContentSizeKeyword::MinContent) => Dimension::min_content(),
            Some(raikiri_style::ContentSizeKeyword::MaxContent) => Dimension::max_content(),
            Some(raikiri_style::ContentSizeKeyword::FitContent) => Dimension::fit_content(),
            _ => height,
        }
    }

    /// The computed values of the source element a box is generated by, if
    /// it is generated by one.
    pub(crate) fn source_computed(&self, idx: usize) -> Option<&raikiri_style::ComputedValues> {
        let key = self.nodes.box_key(idx)?;
        let LayoutBase::Source = self.box_style_data.get(key)?.base else {
            return None;
        };
        self.style_views.cascade().computed.get(idx)
    }

    /// The authored height keyword retained by a source box, unless a pass
    /// or scoped override intentionally replaces its height. This reads
    /// metadata only; it does not resolve a preferred height.
    pub(crate) fn retained_height_keyword(
        &self,
        idx: usize,
    ) -> Option<raikiri_style::ContentSizeKeyword> {
        let key = self.nodes.box_key(idx).expect("live box has a key");
        let record = self.box_style_data.get(key).expect("box style");
        // An auto override also intentionally disables keyword restoration.
        if record
            .pass
            .iter()
            .chain(self.scoped_overrides.entries(key))
            .any(|entry| entry.overrides_length(raikiri_layout_style::LengthProperty::Height))
        {
            return None;
        }
        let LayoutBase::Source = record.base else {
            return None;
        };
        self.style_views.cascade().computed[idx].height_keyword
    }

    /// Reduce a physical view, retaining the result for later sizing passes.
    pub(crate) fn reduced_physical_style(
        &self,
        idx: usize,
        reduce: impl FnOnce(LayoutStyleView<'_>) -> BoxStyle,
    ) -> BoxStyle {
        self.reduce_box(idx, None, reduce)
    }

    /// A block role can change the axes, the minimum width from a ratio, or
    /// the percentage basis for the top and bottom padding and border.
    pub(crate) fn reduced_block_style(
        &self,
        idx: usize,
        view: LayoutStyleView<'_>,
        reduce: impl FnOnce(LayoutStyleView<'_>) -> BoxStyle,
    ) -> BoxStyle {
        if !self.context.transposed_blocks.is_empty()
            || view.context().ratio_edge_min_width.is_some()
        {
            return reduce(view);
        }
        self.reduce_box(idx, Some(view), reduce)
    }

    fn reduce_box(
        &self,
        idx: usize,
        block: Option<LayoutStyleView<'_>>,
        reduce: impl FnOnce(LayoutStyleView<'_>) -> BoxStyle,
    ) -> BoxStyle {
        self.assert_style_queries_allowed();
        let (key, prepared, record) = self.prepared_box(idx);
        let scoped = self.scoped_overrides.entries(key);
        if prepared.context.percent_basis != PercentBasis::Taffy
            || !record.pass.is_empty()
            || !scoped.iter().all(OwnedPropertyOverride::is_physical_border)
        {
            return reduce(block.unwrap_or_else(|| self.physical_style(idx)));
        }

        let recent = &self.style_views.boxes.recent;
        let mut style = if let Some(own) = prepared.physical.get() {
            (**own).clone()
        } else if let Some((previous_key, style)) = &*recent.borrow()
            && let Some(previous) = self.document.box_style_data.get(*previous_key)
            && previous.metadata == record.metadata
            && self
                .style_views
                .same_inputs((*previous_key, previous), (key, record))
        {
            style.clone()
        } else {
            // Only the prepared values and their calc owners may survive a
            // scope. A block read or a border scope needs no per-box allocation.
            let mut context = prepared.context;
            context.claims_policy = raikiri_layout_style::ClaimsPolicy::Positioning;
            let view = LayoutStyleView::with_owned_overrides(&prepared.prepared, context, &[], &[]);
            let style = reduce(view);
            if block.is_none() && scoped.is_empty() {
                prepared.physical.get_or_init(|| Box::new(style.clone()));
            }
            *recent.borrow_mut() = Some((key, style.clone()));
            style
        };
        // Apply temporary values only to the caller's copy. The view handles
        // projection, nested overrides and the lifetime of scoped calc values.
        if let Some(view) = block
            && view.context().block_item_basis.is_some()
        {
            style.padding = view.padding();
            style.border = view.border();
        } else if !scoped.is_empty() {
            style.border = block.unwrap_or_else(|| self.physical_style(idx)).border();
        }
        style
    }

    /// The paginator's view of the laid-out box `idx`.
    #[inline]
    pub(crate) fn pagination_style(&self, idx: usize) -> LayoutStyleView<'_> {
        self.query_style(idx, ReadRole::Pagination)
    }

    pub(crate) fn query_style(&self, idx: usize, role: ReadRole) -> LayoutStyleView<'_> {
        use raikiri_layout_style::ClaimsPolicy;
        if matches!(role, ReadRole::Pagination) {
            return self.pagination_view(idx);
        }
        self.assert_style_queries_allowed();
        let transposed = match role {
            ReadRole::BlockContainer | ReadRole::FlexContainer | ReadRole::GridContainer => {
                self.transposed_container_view(idx)
            }
            ReadRole::BlockItem | ReadRole::FlexItem | ReadRole::GridItem | ReadRole::Oof => {
                self.transposed_child_view(idx)
            }
            _ => None,
        };
        if let Some(view) = transposed {
            return view;
        }
        let view = self.prepared_style_view(idx);
        let mut context = view.context();
        context.claims_policy = if matches!(role, ReadRole::CoreContainer) {
            ClaimsPolicy::Prepared
        } else {
            ClaimsPolicy::Positioning
        };
        if matches!(role, ReadRole::FlexItem) {
            // An item of a container on vertical axes is read on those axes
            // through the frame of its container (see `transposed_child_view`).
            if !self.container_is_vertical(idx) {
                context.flex_item_ratio = self.flex_item_ratio(idx);
                context.held_cross_size = self.held_cross_size(idx, view.with_context(context));
            }
            context.unbounded_max = self.flex_item_unbounded_max(idx, view.with_context(context));
            context.zero_min_main_axis = self
                .zero_min_main_axis(idx)
                .filter(|_| !self.container_is_vertical(idx));
        }
        // A size-contained out-of-flow box takes one of its sizes from the
        // other through its ratio itself.
        if matches!(role, ReadRole::Oof) {
            match crate::layout::dispatch::contained_oof(self, idx) {
                Some(crate::layout::dispatch::ContainedOof::HeightFromWidth) => {
                    context.flex_item_ratio = raikiri_layout_style::FlexItemRatio::CrossFollowsMain;
                }
                Some(crate::layout::dispatch::ContainedOof::WidthFromInsets) => {
                    context.oof_height_follows_width = true;
                }
                None => {}
            }
        }
        if matches!(role, ReadRole::GridItem) {
            context.grid_item_ratio = self.grid_item_ratio(idx);
            context.carried_min_width = self.grid_item_carried_min_width(idx);
        }
        if matches!(role, ReadRole::Oof) {
            let carried = oof_capped_carried_minimum(view.with_context(context));
            context.carried_min_width = carried.width;
            context.carried_min_height = carried.height;
        }
        // Cheapest test first: this runs for every style query, and
        // `aspect_ratio` resolves the stated sizes, while a box that states
        // no ratio, which most boxes are, has none to give.
        if matches!(
            role,
            ReadRole::FlexContainer | ReadRole::GridContainer | ReadRole::BlockItem | ReadRole::Oof
        ) && view.stated_aspect_ratio().is_some()
            && view.aspect_ratio().is_some()
        {
            context.ratio_edge_min_width = self.ratio_edge_width(idx);
        }
        if matches!(role, ReadRole::BlockItem) {
            context.block_item_basis = self
                .context
                .block_item_percent_bases
                .last()
                .filter(|&&(container, _)| {
                    self.nodes[idx].layout_position() != Position::Absolute
                        && self.taffy_parent_of(idx) == Some(container)
                })
                .and_then(|&(_, basis)| basis);
        }
        view.with_context(context)
    }

    /// The minimum width reported for the box `idx` whose preferred aspect
    /// ratio relates its border boxes and whose sizes are `auto`: the width
    /// its ratio gives the height of its padding and border, capped by a
    /// `max-width` it states.
    ///
    /// A box is no shorter than its padding and border, so Chromium gives
    /// such a box at least the width of that height through its ratio, past
    /// a smaller `min-width` and narrower room: an empty `display:
    /// inline-flex; aspect-ratio: 2 / 1` box with 2px of border is 8px wide,
    /// not 4px, and so is a `display: flow-root` one in a 5px-wide block. The
    /// flex and grid algorithms size a container by its content, and block
    /// and out-of-flow layout stretch a box to its room, without that floor;
    /// they read it as the minimum width. A flex or grid item is sized by its
    /// container's algorithm, which Chromium lets shrink it below the floor.
    /// Padding and border that only a percentage gives leave the box as it is.
    fn ratio_edge_width(&self, idx: usize) -> Option<f32> {
        use raikiri_layout_style::values::{
            BoxSizing, ExpandedLengthPercentage, ExpandedLengthPercentageAuto,
        };
        let style = self.physical_style(idx);
        let ratio = style.stated_aspect_ratio()?;
        if self.nodes[idx].used_writing_mode.is_vertical()
            || self.nodes[idx].ratio_in_content_box
            || style.box_sizing() == BoxSizing::ContentBox
            || crate::paint_rules::is_replaced_element(self.document, idx)
            || !style.size().width.is_auto()
            || !style.size().height.is_auto()
        {
            return None;
        }
        let length = |edge: raikiri_layout_style::values::LengthPercentage| match edge.expand() {
            ExpandedLengthPercentage::Length(length) => Some(length),
            _ => None,
        };
        let (padding, border) = (style.padding(), style.border());
        let edges_y = length(padding.top)?
            + length(padding.bottom)?
            + length(border.top)?
            + length(border.bottom)?;
        // A `min-height` holds the box taller still, and the width follows
        // that height through the ratio past a smaller `min-width` too. A
        // percentage, which the view cannot resolve, is left to the library,
        // which carries it over into an `auto` minimum width; past a stated
        // `min-width` only the padding and border hold.
        let height = match style.min_size().height.expand() {
            ExpandedLengthPercentageAuto::Auto => edges_y,
            ExpandedLengthPercentageAuto::Length(min) => edges_y.max(min),
            _ if style.min_size().width.is_auto() => return None,
            _ => edges_y,
        };
        let width = height * ratio;
        let width = match style.max_size().width.expand() {
            ExpandedLengthPercentageAuto::Length(max) => width.min(max),
            ExpandedLengthPercentageAuto::Auto => width,
            _ => return None,
        };
        (width > 0.0).then_some(width)
    }

    /// Whether the minimum height that the aspect ratio of the grid item
    /// `idx` carries over to its width needs the grid area to resolve: the
    /// item states no size and no `min-width`, a `min-height`, and a
    /// percentage in that `min-height`, in its padding or in its
    /// `max-width`, and its inline alignment is not `stretch`. A column whose
    /// minimum is `min-content` or `max-content` takes the content
    /// contribution of the item instead, so a grid with such a column leaves
    /// the item to the library.
    fn grid_item_percent_carry(&self, idx: usize, item: &LayoutStyleView<'_>) -> bool {
        use raikiri_layout_style::values::{
            AlignItemsKeyword, ExpandedLengthPercentage, ExpandedLengthPercentageAuto,
        };
        if !item.size().width.is_auto()
            || !item.size().height.is_auto()
            || !item.min_size().width.is_auto()
            || item.min_size().height.is_auto()
        {
            return false;
        }
        let auto_percent = |value: raikiri_layout_style::values::LengthPercentageAuto| match value
            .expand()
        {
            ExpandedLengthPercentageAuto::Auto | ExpandedLengthPercentageAuto::Length(_) => false,
            ExpandedLengthPercentageAuto::Calc(value) => value.has_percentage(),
            _ => true,
        };
        let percent = |edge: raikiri_layout_style::values::LengthPercentage| match edge.expand() {
            ExpandedLengthPercentage::Length(_) => false,
            ExpandedLengthPercentage::Calc(value) => value.has_percentage(),
            _ => true,
        };
        let padding = item.padding();
        let needs_area = auto_percent(item.min_size().height)
            || auto_percent(item.max_size().width)
            || [padding.left, padding.right, padding.top, padding.bottom]
                .into_iter()
                .any(percent);
        needs_area
            && self.grid_item_justify_self(idx).keyword != AlignItemsKeyword::Stretch
            && self.taffy_parent_of(idx).is_some_and(|container| {
                crate::layout::taffy_adapter::columns_have_no_content_minimum(
                    &self.physical_style(container),
                )
            })
    }

    /// Whether the grid item `idx`, a block, flex or grid container with
    /// in-flow content, no size containment and an aspect ratio, that is no
    /// scroll container and states no size and no `min-width`, measures itself
    /// because the library would let a minimum or maximum its ratio carries
    /// over undercut its content (CSS Grid 1 §6.6):
    ///
    /// - With a length `min-height`, its minimum width is the larger of the
    ///   min-content width of its content and the width the ratio carries
    ///   over. The library takes the carried width as the minimum
    ///   contribution and never asks for the content: Chromium sizes
    ///   `aspect-ratio: 1; min-height: 100px` around a 150px wide child at
    ///   150px by 150px in an `auto` column of a 50px grid.
    /// - With an `auto` `min-height` and a `max-width`, its height is at
    ///   least that of its content. The library holds it to the maximum
    ///   height the ratio carries over from the `max-width`: Chromium sizes
    ///   `aspect-ratio: 1; max-width: 50px` around a 200px high child at
    ///   50px by 200px.
    ///
    /// For a `min-height`, a grid whose columns have a `min-content` or
    /// `max-content` minimum takes the contribution of the item instead, so
    /// it leaves the item to the library. Such a column still sizes the item
    /// under a `max-width` at its content height: `aspect-ratio: 1;
    /// max-width: 50px` around a 200px high child in a `max-content` column
    /// is 50px by 200px too.
    fn grid_item_content_outweighs_carried_minimum(
        &self,
        idx: usize,
        item: &LayoutStyleView<'_>,
    ) -> bool {
        use raikiri_layout_style::values::ExpandedLengthPercentageAuto;
        let node = &self.nodes[idx];
        let overflow = item.overflow();
        matches!(
            node.formatting_context,
            FormattingContext::Block
                | FormattingContext::Inline
                | FormattingContext::Flex
                | FormattingContext::Grid
        ) && !node.size_containment.width
            && !node.size_containment.height
            && node
                .children
                .iter()
                .any(|&child| self.nodes[child].layout_position() != Position::Absolute)
            && !overflow.x.is_scroll_container()
            && !overflow.y.is_scroll_container()
            && item.stated_aspect_ratio().is_some()
            && item.size().width.is_auto()
            && item.size().height.is_auto()
            && item.min_size().width.is_auto()
            && self.taffy_parent_of(idx).is_some_and(|container| {
                match item.min_size().height.expand() {
                    ExpandedLengthPercentageAuto::Length(_) => {
                        crate::layout::taffy_adapter::columns_have_no_content_minimum(
                            &self.physical_style(container),
                        )
                    }
                    ExpandedLengthPercentageAuto::Auto => !item.max_size().width.is_auto(),
                    _ => false,
                }
            })
    }

    /// The block alignment of the grid item `idx`: its own `align-self`, or
    /// the `align-items` of its container for `auto`.
    pub(crate) fn grid_item_align_self(
        &self,
        idx: usize,
    ) -> raikiri_layout_style::values::AlignSelf {
        use raikiri_layout_style::values::AlignSelf;
        self.physical_style(idx)
            .bridge_align_self()
            .unwrap_or_else(|| {
                self.taffy_parent_of(idx)
                    .map_or(AlignSelf::NORMAL, |parent| {
                        self.physical_style(parent).align_items()
                    })
            })
    }

    /// Whether the grid item `idx`, with a preferred aspect ratio and an
    /// `auto` height, is kept from stretching to the height of its area, so
    /// that its content may raise the height its ratio gives.
    ///
    /// The library fixes the height of such an item from its width through
    /// the ratio. Its height is an automatic one, whose minimum is the height
    /// of its content (CSS Sizing 4 §5.1.1), so the item measures itself:
    /// Chromium lays `aspect-ratio: 1; align-self: start` around a 200px tall
    /// child out 100x200 in a 100px column, not 100x100.
    fn grid_item_content_raises_unstretched_height(
        &self,
        idx: usize,
        item: &LayoutStyleView<'_>,
    ) -> bool {
        use raikiri_layout_style::values::AlignItemsKeyword;
        let node = &self.nodes[idx];
        let overflow = item.overflow();
        let margin = item.margin();
        let alignment = self.grid_item_align_self(idx);
        // `normal` behaves as `start` for a box with a preferred aspect
        // ratio (CSS Box Alignment 3 §6.1); only `stretch` fills the area.
        let stretched = alignment.keyword == AlignItemsKeyword::Stretch
            && !margin.top.is_auto()
            && !margin.bottom.is_auto();
        !stretched
            && matches!(
                node.formatting_context,
                FormattingContext::Block
                    | FormattingContext::Inline
                    | FormattingContext::Flex
                    | FormattingContext::Grid
            )
            && !node.size_containment.width
            && !node.size_containment.height
            && !overflow.x.is_scroll_container()
            && !overflow.y.is_scroll_container()
            && item.size().height.is_auto()
    }

    /// Whether the grid item `idx`, a block, paragraph, flex or grid
    /// container with an `auto` height, relates its aspect ratio to its
    /// content box and has padding or a border, so that it measures itself
    /// whatever its alignment, its width and its size containment. A stated
    /// height gives the width through the ratio as the library applies it.
    ///
    /// The ratio of a box with `box-sizing: content-box`, or of `auto &&
    /// <ratio>`, relates the sizes of its content box (CSS Sizing 4 §5.1).
    /// The library applies a ratio to the size it stretches the item to
    /// before it takes the padding and border off, so the ratio would relate
    /// the border box of an item whose alignment stretches it, or that
    /// scrolls: Chromium lays an `aspect-ratio: 2/1` item with a 25px border
    /// out 100x75 in a 100px column, not 100x50. Most items that are not
    /// stretched measure themselves already, for the height of their content.
    fn grid_item_ratio_excludes_edges(&self, idx: usize, item: &LayoutStyleView<'_>) -> bool {
        use raikiri_layout_style::values::{BoxSizing, ExpandedLengthPercentage};
        let node = &self.nodes[idx];
        let (padding, border) = (item.padding(), item.border());
        let is_zero = |edge: raikiri_layout_style::values::LengthPercentage| {
            matches!(
                edge.expand(),
                ExpandedLengthPercentage::Length(length) | ExpandedLengthPercentage::Percent(length)
                    if length == 0.0
            )
        };
        matches!(
            node.formatting_context,
            FormattingContext::Block
                | FormattingContext::Inline
                | FormattingContext::Flex
                | FormattingContext::Grid
        ) && item.size().height.is_auto()
            && (node.ratio_in_content_box || item.box_sizing() == BoxSizing::ContentBox)
            && ![
                padding.left,
                padding.right,
                padding.top,
                padding.bottom,
                border.left,
                border.right,
                border.top,
                border.bottom,
            ]
            .into_iter()
            .all(is_zero)
    }

    /// Whether the grid item `idx` is sized along both axes without its
    /// aspect ratio once its area is known: each axis states a size or is
    /// stretched by an explicit `stretch` alignment without an `auto`
    /// margin, and at least one is stretched (CSS Grid 1 §6.2,
    /// csswg-drafts#5713). The ratio still gives the height the item
    /// contributes to an intrinsic row, so the item measures itself: the
    /// library would apply the ratio in the area as well. Chromium lays
    /// `aspect-ratio: 2/1; align-self: stretch; justify-self: stretch` out
    /// 100x120 in a 100px column whose `auto` row a 120px sibling sizes, and
    /// 100x50 when the item is alone in the row. A percentage width, which
    /// can be cyclic while an intrinsic column is sized, is left to the
    /// caller.
    fn grid_item_stretches_on_both_axes(&self, idx: usize, item: &LayoutStyleView<'_>) -> bool {
        use raikiri_layout_style::values::AlignItemsKeyword;
        let (size, margin) = (item.size(), item.margin());
        let justify = self.grid_item_justify_self(idx).keyword == AlignItemsKeyword::Stretch
            && !margin.left.is_auto()
            && !margin.right.is_auto()
            && size.width.is_auto();
        let align = self.grid_item_align_self(idx).keyword == AlignItemsKeyword::Stretch
            && !margin.top.is_auto()
            && !margin.bottom.is_auto()
            && size.height.is_auto()
            && self.retained_height_keyword(idx).is_none();
        // Each axis is stretched or sized, and one of them is stretched.
        let horizontal = justify || !size.width.is_auto();
        let vertical = align || !size.height.is_auto();
        (justify || align) && horizontal && vertical
    }

    /// The inline alignment of the grid item `idx`: its own `justify-self`,
    /// or the `justify-items` of its container for `auto`.
    fn grid_item_justify_self(&self, idx: usize) -> raikiri_layout_style::values::AlignSelf {
        use raikiri_layout_style::values::AlignSelf;
        self.physical_style(idx)
            .bridge_justify_self()
            .unwrap_or_else(|| {
                self.taffy_parent_of(idx)
                    .map_or(AlignSelf::NORMAL, |parent| {
                        self.physical_style(parent).justify_items()
                    })
            })
    }

    /// Preserve replaced sizes and defer content-based automatic ratio sizes
    /// to the item. The parent otherwise transfers bounds into stated replaced
    /// sizes or treats a non-replaced ratio height as final without its content floor.
    /// A percentage-sized item also resolves its ratio and bounds while its
    /// grid-area basis is known, rather than before the tracks are sized.
    fn grid_item_ratio(&self, idx: usize) -> raikiri_layout_style::GridItemRatio {
        use raikiri_layout_style::GridItemRatio;
        use raikiri_layout_style::values::{
            AlignItemsKeyword, AlignSelf, ExpandedDimension, ExpandedLengthPercentageAuto,
        };
        let item = self.physical_style(idx);
        let vertical_container = matches!(
            self.nodes[idx].formatting_context,
            FormattingContext::Flex | FormattingContext::Grid
        ) && crate::layout::dispatch::block_right_to_left(self, idx)
            .is_some()
            && states_a_size(item.size().width)
            && item.size().height.is_auto();
        if self.container_is_vertical(idx)
            || (self.nodes[idx].used_writing_mode.is_vertical() && !vertical_container)
            || self.nodes[idx].layout_position() == raikiri_layout_style::values::Position::Absolute
            || item.stated_aspect_ratio().is_none()
        {
            return GridItemRatio::Declared;
        }
        if crate::paint_rules::is_replaced_element(self.document, idx) {
            return if item.is_replaced()
                && (!item.size().width.is_auto()
                    || !item.size().height.is_auto()
                    || matches!(
                        item.min_size().width.expand(),
                        ExpandedLengthPercentageAuto::Length(_)
                            | ExpandedLengthPercentageAuto::Percent(_)
                            | ExpandedLengthPercentageAuto::Calc(_)
                    ))
            {
                GridItemRatio::Replaced
            } else {
                GridItemRatio::Declared
            };
        }
        let size = item.size();
        let percentage = |size: Dimension| match size.expand() {
            ExpandedDimension::Percent(_) => true,
            ExpandedDimension::Calc(value) => value.has_percentage(),
            _ => false,
        };
        let percentage_sized = percentage(size.width) || percentage(size.height);
        let auto_with_minimum = size.width.is_auto()
            && size.height.is_auto()
            && matches!(
                item.min_size().width.expand(),
                ExpandedLengthPercentageAuto::Length(_)
                    | ExpandedLengthPercentageAuto::Percent(_)
                    | ExpandedLengthPercentageAuto::Calc(_)
            );
        let measured = matches!(
            self.nodes[idx].formatting_context,
            FormattingContext::Block | FormattingContext::Inline | FormattingContext::Grid
        ) && (percentage_sized || auto_with_minimum);
        // A size-contained box measures itself for the height that
        // `contain-intrinsic-size` holds it to past a carried maximum.
        let measured = measured
            || crate::layout::dispatch::contained_ratio_item(self, idx)
            || self.grid_item_content_outweighs_carried_minimum(idx, &item)
            || self.grid_item_content_raises_unstretched_height(idx, &item)
            || self.grid_item_ratio_excludes_edges(idx, &item)
            || (matches!(
                self.nodes[idx].formatting_context,
                FormattingContext::Block
                    | FormattingContext::Inline
                    | FormattingContext::Flex
                    | FormattingContext::Grid
            ) && (self.nodes[idx].ratio_width_follows_stretched_height
                || (!percentage(size.width) && self.grid_item_stretches_on_both_axes(idx, &item))));
        // Any box measures itself for a minimum that the area resolves.
        if !vertical_container && !measured && !self.grid_item_percent_carry(idx, &item) {
            return GridItemRatio::Declared;
        }
        let alignment = self.grid_item_align_self(idx);
        let alignment = if alignment.keyword == AlignItemsKeyword::Normal {
            AlignSelf::START
        } else {
            alignment
        };
        let justify = self.grid_item_justify_self(idx);
        let justify = if justify.keyword == AlignItemsKeyword::Normal {
            AlignSelf::START
        } else {
            justify
        };
        GridItemRatio::MeasuredByItem {
            align_self: alignment,
            justify_self: justify,
        }
    }

    /// The minimum width, in the box `box-sizing` names, that the aspect ratio
    /// of the grid item `idx` carries over from the length its `min-height`
    /// states, when the item states no size and no `min-width` and its inline
    /// alignment is not `stretch`.
    ///
    /// The library fills an `auto` minimum with the padding and border before
    /// it carries minimums across the ratio, so a `min-height` never becomes a
    /// minimum width, and it stretches a `normal` item to the width of its
    /// area, from which the ratio then gives the height. Chromium takes the
    /// width the ratio relates to the `min-height` past a narrower area:
    /// `aspect-ratio: 1; min-height: 100px` in a 50px column is 100px wide,
    /// and in a 200px column 200px by 200px. An item aligned to the start, center or end
    /// takes its width from the ratio too, and from a height that `min-height`
    /// holds above a shorter row it stretches to: `align-self: stretch` in a
    /// 60px row is 100px by 100px. An item that asks for `stretch` inline
    /// keeps the width of its area, and a `max-width` the item states caps the
    /// carried width.
    /// Percentages that only the grid area resolves are left to the item,
    /// which measures itself once the area is known (`grid_item_percent_carry`).
    fn grid_item_carried_min_width(&self, idx: usize) -> Option<f32> {
        use raikiri_layout_style::values::{
            AlignItemsKeyword, BoxSizing, ExpandedLengthPercentage, ExpandedLengthPercentageAuto,
        };
        let item = self.physical_style(idx);
        let ratio = item.stated_aspect_ratio()?;
        if self.container_is_vertical(idx)
            || self.nodes[idx].used_writing_mode.is_vertical()
            || self.nodes[idx].layout_position() == raikiri_layout_style::values::Position::Absolute
            || crate::paint_rules::is_replaced_element(self.document, idx)
            || !item.size().width.is_auto()
            || !item.size().height.is_auto()
            || !item.min_size().width.is_auto()
        {
            return None;
        }
        let ExpandedLengthPercentageAuto::Length(min_height) = item.min_size().height.expand()
        else {
            return None;
        };
        if self.grid_item_content_outweighs_carried_minimum(idx, &item) {
            return None;
        }
        let justify = self.grid_item_justify_self(idx);
        if justify.keyword == AlignItemsKeyword::Stretch {
            return None;
        }
        // The padding and border, which only lengths give before the width of
        // the grid area is known: percentages leave the item to the library.
        let length = |edge: raikiri_layout_style::values::LengthPercentage| match edge.expand() {
            ExpandedLengthPercentage::Length(length) => Some(length),
            _ => None,
        };
        let (padding, border) = (item.padding(), item.border());
        let edges = |a, b, c, d| Some(length(a)? + length(b)? + length(c)? + length(d)?);
        let edges_x = edges(padding.left, padding.right, border.left, border.right)?;
        let edges_y = edges(padding.top, padding.bottom, border.top, border.bottom)?;
        let content_box = item.box_sizing() == BoxSizing::ContentBox;
        // The ratio relates the content box of a box sized by its content box
        // and of an `auto <ratio>`, else the border box.
        let width = if content_box || self.nodes[idx].ratio_in_content_box {
            let content_height = if content_box {
                min_height
            } else {
                (min_height - edges_y).max(0.0)
            };
            let content_width = content_height * ratio;
            if content_box {
                content_width
            } else {
                content_width + edges_x
            }
        } else {
            min_height.max(edges_y) * ratio
        };
        // A `max-width` caps the carried width, and one that only the width
        // of the grid area resolves leaves the item to the library.
        let width = match item.max_size().width.expand() {
            ExpandedLengthPercentageAuto::Length(max) => width.min(max),
            ExpandedLengthPercentageAuto::Auto => width,
            _ => return None,
        };
        Some(width.max(0.0))
    }

    /// The main axis of the flex item `idx` when its automatic minimum size
    /// is zero along it and the view reports an `auto` minimum there as zero,
    /// in the axes of the container: the width for a row, the height for a
    /// column, whichever physical axis the container's writing mode turns them
    /// into.
    ///
    /// The content size suggestion of an item with size containment along the
    /// main axis is not its contained size: Chromium shrinks it below
    /// `contain-intrinsic-size` like an item without content, down to its
    /// padding and border.
    ///
    /// A scroll container with an aspect ratio has no automatic minimum
    /// either. The library would carry the minimum of the
    /// other axis across the ratio onto its `auto` one and keep the item from
    /// shrinking below that, which Chromium does not.
    pub(crate) fn zero_min_main_axis(&self, idx: usize) -> Option<raikiri_layout_style::Axis> {
        use raikiri_layout_style::Axis;
        let contained = self.nodes[idx].size_containment;
        let item = self.physical_style(idx);
        let overflow = item.overflow();
        let scrolling_ratio = item.stated_aspect_ratio().is_some()
            && (overflow.x.is_scroll_container() || overflow.y.is_scroll_container());
        if (!contained.width && !contained.height && !scrolling_ratio)
            || self.nodes[idx].layout_position() == Position::Absolute
        {
            return None;
        }
        let container = self.taffy_parent_of(idx)?;
        if self.nodes[container].formatting_context != FormattingContext::Flex {
            return None;
        }
        let row = self.physical_style(container).flex_direction_is_row();
        let main_is_width = row != self.container_is_vertical(idx);
        let (contained, scrolls) = if main_is_width {
            (contained.width, overflow.x.is_scroll_container())
        } else {
            (contained.height, overflow.y.is_scroll_container())
        };
        let zero = contained || (scrolling_ratio && scrolls);
        zero.then_some(if row { Axis::X } else { Axis::Y })
    }

    /// The limits on the cross size of the flex item `idx` that its stated cross
    /// size holds, where `item` is the view of the item the flex algorithm reads.
    ///
    /// The flex algorithm carries a `min-*` or `max-*` size of the main axis
    /// across the aspect ratio into a limit on the cross size of an item that has
    /// none of its own, and clamps the cross size the item states with it. A
    /// cross size the item states is the one it has whatever the limits of the
    /// main axis are: a `max-width` of 30px on a box that states its height of
    /// 50px and has a ratio of 1 leaves the box 50px high. Only a cross size that
    /// is `auto` follows the ratio.
    ///
    /// A limit the item has on the cross axis itself is left as it is, so that it
    /// clamps the cross size it states. A minimum is held in place only when the
    /// item has no maximum on that axis, as a held minimum would win over it.
    ///
    /// The axes are those of `item`: an item of a container on vertical axes
    /// is read on the axes of that container, where a row runs along the width.
    fn held_cross_size(
        &self,
        idx: usize,
        item: raikiri_layout_style::LayoutStyleView<'_>,
    ) -> Option<raikiri_layout_style::HeldCrossSize> {
        use raikiri_layout_style::values::ExpandedLengthPercentageAuto;
        use raikiri_layout_style::{Axis, HeldCrossSize};
        let ratio = item.aspect_ratio()?;
        let is_row = self
            .taffy_parent_of(idx)
            .is_none_or(|container| self.physical_style(container).flex_direction_is_row());
        let (size, min, max) = (item.size(), item.min_size(), item.max_size());
        let (cross, main_min, main_max, cross_min, cross_max, axis) = if is_row {
            (
                size.height,
                min.width,
                max.width,
                min.height,
                max.height,
                Axis::Y,
            )
        } else {
            (
                size.width,
                min.height,
                max.height,
                min.width,
                max.width,
                Axis::X,
            )
        };
        if !states_a_size(cross) {
            return None;
        }
        // Limits of its own on the cross axis clamp the cross size the item
        // states before the ratio gives it a main size, which is why the main
        // size and the width of a container that wraps the item follow the
        // clamped cross size.
        let size = stated_cross_within_limits(cross, cross_min, cross_max);
        // A held minimum would win over a maximum the item states on the cross
        // axis, unless it is the clamped cross size.
        let held_min = !main_min.is_auto()
            && is_no_limit(cross_min)
            && (size.is_some() || cross_max.is_auto());
        let held_max = !main_max.is_auto() && cross_max.is_auto();
        // The minimum of the main axis that the flex algorithm carries across
        // the ratio from the cross minimum would win over a maximum the item
        // states on the main axis, when it is larger: the maximum is the
        // minimum then. A smaller one is left alone, as it is not the minimum
        // that the item shrinks to.
        let carried_cross_min = if held_min {
            size
        } else {
            match cross_min.expand() {
                ExpandedLengthPercentageAuto::Length(min) if min > 0.0 => Some(min),
                _ => None,
            }
        };
        // The automatic minimum of a scroll container is zero, and the item
        // shrinks to it whatever the cross minimum is.
        let overflow = item.overflow();
        let scrolls_on_main = if is_row { overflow.x } else { overflow.y }.is_scroll_container();
        let main_floor = carried_cross_min
            .filter(|_| !scrolls_on_main)
            .and_then(|cross| {
                let carried = if is_row { cross * ratio } else { cross / ratio };
                match (main_min.is_auto(), main_max.expand()) {
                    (true, ExpandedLengthPercentageAuto::Length(max)) if carried > max => Some(max),
                    _ => None,
                }
            });
        let held = HeldCrossSize {
            axis,
            min: held_min,
            max: held_max,
            size,
            main_min: main_floor,
        };
        (held.min || held.max || held.size.is_some()).then_some(held)
    }

    /// Whether the view reports the `max-width` and the `max-height` of the
    /// flex item `idx` that are `none` as unbounded, `[width, height]`, where
    /// `item` is the view of the item the flex algorithm reads.
    ///
    /// The flex algorithm carries a maximum of one axis of an item with a
    /// preferred aspect ratio across the ratio into the other one, which does
    /// not hold for a horizontal item of a row with `auto` sizes:
    ///
    /// - Its `auto` height is at least the content-based minimum, which the
    ///   `max-width` carried across the ratio does not clamp (CSS Sizing 4
    ///   §5.1): a box of ratio 2/1 with a `max-width` of 10px and a line of
    ///   text 10px high is 10px high. A scroll container has no such minimum,
    ///   and nor does a box that states its `min-height`.
    /// - The flex algorithm applies the ratio to the border box, so it carries
    ///   a `max-height` across with the padding and border of the height where
    ///   the ratio relates the content boxes, and it carries one smaller than
    ///   the padding and border, which the box is not, where the ratio relates
    ///   the border boxes. The item caps its width with the `max-height` it
    ///   carries across itself when it measures its content.
    fn flex_item_unbounded_max(
        &self,
        idx: usize,
        item: raikiri_layout_style::LayoutStyleView<'_>,
    ) -> [bool; 2] {
        // Every flex item query runs this, and most items state no ratio:
        // rule them out before resolving any size or looking up the container.
        if item.stated_aspect_ratio().is_none()
            || self.nodes[idx].used_writing_mode.is_vertical()
            || self.nodes[idx].size_containment.width
            || self.nodes[idx].size_containment.height
        {
            return [false; 2];
        }
        let row = self
            .taffy_parent_of(idx)
            .is_some_and(|container| self.physical_style(container).flex_direction_is_row());
        if !row
            || self.container_is_vertical(idx)
            || crate::paint_rules::is_replaced_element(self.document, idx)
            || item.aspect_ratio().is_none()
        {
            return [false; 2];
        }
        let size = item.size();
        if !size.width.is_auto() || !size.height.is_auto() {
            return [false; 2];
        }
        let (min, max) = (item.min_size(), item.max_size());
        let height = !max.width.is_auto()
            && max.height.is_auto()
            && min.height.is_auto()
            && !item.overflow().y.is_scroll_container();
        let width = max.width.is_auto() && !max.height.is_auto();
        [width, height]
    }

    /// The aspect ratio the flex algorithm is told about the flex item `idx`.
    ///
    /// An item that states its main size and leaves its cross size `auto` takes
    /// the cross size from the main size it ends up with after flexing. The
    /// library derives it from the main size the item states, which the item
    /// does not keep when it grows or shrinks, or when its flex basis is not
    /// `auto`, so the library is told no ratio and the item derives the cross
    /// size itself when it is laid out at the flexed main size. A paragraph item
    /// of a column that states no height, and no `max-height` to cap it, takes
    /// its main size from its lines and its ratio until the flex algorithm
    /// settles another one, and its width follows that one in the same way.
    ///
    /// An item with a flex basis of `content` that states its cross size gets
    /// its flex base size from that size through the ratio, even when it states
    /// its main size too and the ratio has nothing left to do for its own size.
    pub(crate) fn flex_item_ratio(&self, idx: usize) -> raikiri_layout_style::FlexItemRatio {
        use raikiri_layout_style::FlexItemRatio;
        use raikiri_layout_style::values::ExpandedDimension;
        let item = self.physical_style(idx);
        if item.stated_aspect_ratio().is_none() {
            return FlexItemRatio::Declared;
        }
        let size = item.size();
        let is_row = self
            .taffy_parent_of(idx)
            .is_none_or(|container| self.physical_style(container).flex_direction_is_row());
        // On the vertical axes of a container, the main axis of a row is the
        // physical height. An item that states that height and leaves its
        // width `auto` takes the width from the height it flexes to, as an
        // item of a horizontal row takes its height from its flexed width.
        if self.container_is_vertical(idx) {
            let derives_cross = matches!(
                self.nodes[idx].formatting_context,
                FormattingContext::Block
                    | FormattingContext::Inline
                    | FormattingContext::Flex
                    | FormattingContext::Grid
            );
            return if is_row
                && derives_cross
                && item.aspect_ratio().is_some()
                && size.width.is_auto()
                && states_a_size(size.height)
            {
                FlexItemRatio::CrossFollowsMain
            } else {
                FlexItemRatio::Declared
            };
        }
        let (main, cross) = if is_row {
            (size.width, size.height)
        } else {
            (size.height, size.width)
        };
        // The `100%` width of an `<svg>` that fills the room its parent offers
        // stands in for an `auto` one, so the svg states no width of its own.
        let width_stands_in = self.nodes[idx].svg_width_follows_available;
        // The main size of a paragraph item of a column is what its lines and
        // its ratio give, until the flex algorithm settles another one: it
        // flexes, or a `max-height` caps it. The cross size follows the main
        // size it settled for, except when the cap is what settled it: there
        // the library derives the cross size through the ratio, the same cap
        // carried over to the width included.
        let paragraph_main_flexes = self.flex_main_axis_is_width(idx) == Some(false)
            && self.nodes[idx].formatting_context == FormattingContext::Inline
            && crate::layout::dispatch::block_right_to_left(self, idx).is_none()
            && item.max_size().height.is_auto();
        let main_is_stated =
            (states_a_size(main) && (!is_row || !width_stands_in)) || paragraph_main_flexes;
        // Hiding the ratio leaves the cross size to the box itself, which
        // only blocks, flex and grid containers, paragraphs and replaced boxes
        // derive from the main size they are measured at. A flex container on
        // vertical writing axes derives its height from its width, so it does
        // that for the cross size of an item of a row only; as an item of a
        // column it keeps the ratio, which gives the width from the height.
        let derives_cross_from_ratio = match self.nodes[idx].formatting_context {
            FormattingContext::Block | FormattingContext::Grid | FormattingContext::Inline => true,
            FormattingContext::Flex => {
                is_row || crate::layout::dispatch::block_right_to_left(self, idx).is_none()
            }
            _ => false,
        };
        // A size-contained item of a row derives its height from the width
        // it flexes to as well, held to the height `contain-intrinsic-size`
        // names, which a maximum the library carries across the ratio from
        // the width would undercut. An item the container stretches to a
        // definite height takes that height instead, and its width from it.
        if item.aspect_ratio().is_some()
            && cross.is_auto()
            && (main_is_stated
                || (is_row && crate::layout::dispatch::contained_row_item_follows_width(self, idx)))
            && derives_cross_from_ratio
        {
            FlexItemRatio::CrossFollowsMain
        } else if matches!(item.flex_basis().expand(), ExpandedDimension::Content)
            && states_a_fixed_size(cross)
        {
            FlexItemRatio::BasisFromCross
        } else {
            FlexItemRatio::Declared
        }
    }

    /// The physical view of a laid-out box as the paginator reads it.
    ///
    /// Pagination of a vertical root runs on transposed axes, but boxes keep
    /// their styles on physical axes there. The facts that depend on the axis
    /// are read through [`Self::block_axis`]; the others (float, clear,
    /// box sizing, grid tracks, alignment) are the same on both. Only reads
    /// are allowed: updating styles or preparing boxes stays forbidden
    /// meanwhile.
    fn pagination_view(&self, idx: usize) -> LayoutStyleView<'_> {
        self.assert_outside_preparation_batch();
        let view = self.prepared_style_view(idx);
        let mut context = view.context();
        context.claims_policy = raikiri_layout_style::ClaimsPolicy::Positioning;
        view.with_context(context)
    }

    /// The style of box `idx` along the axis pagination breaks the flow on.
    ///
    /// While the document is paginated on transposed axes these are the
    /// facts of the snapshot taken when it was transposed; otherwise they are
    /// the physical ones of the pagination view. Each fact is read when it is
    /// asked for, because most callers need one or two of them.
    pub(crate) fn block_axis(&self, idx: usize) -> BlockAxis<'_> {
        BlockAxis {
            session: self,
            idx,
            snapshot: self.document.pagination_block_styles.get(idx),
            view: std::cell::OnceCell::new(),
        }
    }

    pub(crate) fn propagate_viewport_overflow(&mut self, cascade: &CascadeResult, body: usize) {
        use raikiri_layout_style::Axis;
        use raikiri_style::property::OverflowValue;
        if super::body_overflow::body_overflow_propagates_to_viewport(self.document, cascade, body)
        {
            for (axis, original) in [
                (Axis::X, cascade.computed[body].overflow.x),
                (Axis::Y, cascade.computed[body].overflow.y),
            ] {
                if original != OverflowValue::Visible {
                    self.record_pass_override(
                        body,
                        OwnedPropertyOverride::overflow(axis, OverflowValue::Visible),
                    );
                }
            }
        }
    }

    pub(crate) fn begin_style_bridge(&mut self) {
        self.assert_native_style_access_allowed();
        self.assert_preparation_outside_legacy_scopes();
        let views = &mut self.style_views;
        views.boxes.clear();
        self.document.box_style_data.begin_bridge();
        self.document
            .box_style_data
            .reserve_sources(self.document.nodes.len(), 0);
        views.prepared_publication = None;
        views.prepared_stamp = None;
    }
    fn assert_preparation_outside_legacy_scopes(&self) {
        self.scoped_overrides.assert_inactive();
        assert!(
            self.context.resolved_edge_bases.is_empty(),
            "preparation runs outside legacy style scopes"
        );
    }

    pub(crate) fn prepare_style_views(&mut self) {
        self.assert_style_queries_allowed();
        self.assert_preparation_outside_legacy_scopes();
        self.scoped_overrides.clear_history();
        self.style_views
            .prepare(self.document, &self.scoped_overrides);
    }

    pub(crate) fn refresh_style_views(&mut self) {
        self.assert_style_queries_allowed();
        let publication = self.document.layout_cache_context.publication_epoch();
        let views = &mut self.style_views;
        if views.prepared_publication != Some(publication)
            || !self.document.box_style_data.is_ready()
        {
            self.scoped_overrides.assert_inactive();
            assert!(
                self.context.resolved_edge_bases.is_empty(),
                "preparation runs outside legacy style scopes"
            );
            assert!(
                views.prepared_publication.is_some(),
                "new session requires explicit style binding before cache queries"
            );
            if views.prepared_publication == Some(publication) {
                // Box identity can invalidate its foundation without a source bridge.
                // Publish before the parent's cache lookup can hide that change.
                self.document.layout_cache_context.publish_metadata();
            }
            self.scoped_overrides.clear_history();
            views.prepare(self.document, &self.scoped_overrides);
        }
    }

    #[cfg(test)]
    pub(crate) fn has_style_view(&self, idx: usize) -> bool {
        self.nodes
            .box_key(idx)
            .is_some_and(|key| self.style_views.boxes.contains_key(&key))
    }

    #[inline]
    pub(crate) fn style_view(&self, idx: usize) -> LayoutStyleView<'_> {
        self.assert_style_queries_allowed();
        self.prepared_style_view(idx)
    }

    #[inline]
    fn prepared_box(&self, idx: usize) -> (BoxKey, &PreparedBox<'_>, &BoxStyleData) {
        let key = self.nodes.box_key(idx).expect("style query has a box key");
        let views = &self.style_views;
        assert!(
            views.prepared_stamp.is_some() && self.document.box_style_data.is_ready(),
            "style queries require completed document and session preparation"
        );
        let prepared = views
            .boxes
            .get(&key)
            .unwrap_or_else(|| panic!("missing prepared style for {key:?}"));
        let record = self
            .document
            .box_style_data
            .get(key)
            .expect("prepared foundation exists");
        (key, prepared, record)
    }

    fn prepared_style_view(&self, idx: usize) -> LayoutStyleView<'_> {
        let (key, prepared, record) = self.prepared_box(idx);
        LayoutStyleView::with_owned_overrides(
            &prepared.prepared,
            prepared.context,
            &record.pass,
            self.scoped_overrides.entries(key),
        )
    }

    pub(crate) fn record_pass_override(&mut self, idx: usize, value: OwnedPropertyOverride) {
        // Publish before a parent cache lookup can hide the child's new input.
        self.cache_override_changed(idx);
        let key = self.nodes.box_key(idx).expect("override has a box key");
        if let Some(payload) = value.calc_owner() {
            self.document
                .box_style_data
                .calc_values
                .push(payload.clone());
        }
        if let Some(record) = self.document.box_style_data.get_mut(key) {
            value.install(&mut record.pass);
        } else {
            value.install(
                self.document
                    .box_style_data
                    .pending
                    .get_or_insert_with(key, Vec::new),
            );
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;

/// Whether `size` is a length, a percentage or a `calc()`: not `auto` and no
/// sizing keyword.
fn states_a_size(size: raikiri_layout_style::values::Dimension) -> bool {
    use raikiri_layout_style::values::ExpandedDimension;
    matches!(
        size.expand(),
        ExpandedDimension::Length(_) | ExpandedDimension::Percent(_) | ExpandedDimension::Calc(_)
    )
}

/// Whether `limit` is `auto` or zero: a minimum or maximum that clamps nothing.
fn is_no_limit(limit: raikiri_layout_style::values::LengthPercentageAuto) -> bool {
    use raikiri_layout_style::values::ExpandedLengthPercentageAuto;
    match limit.expand() {
        ExpandedLengthPercentageAuto::Auto => true,
        ExpandedLengthPercentageAuto::Length(length) => length <= 0.0,
        _ => false,
    }
}

/// The cross size a flex item states, within the limits it states on the same
/// axis, when it states some and every one of them is a length: the cross size
/// the item has before its ratio gives it a main size. `None` where it states
/// no limit (the stated size is then the size it has) or a limit that waits
/// for a container to resolve.
fn stated_cross_within_limits(
    cross: raikiri_layout_style::values::Dimension,
    min: raikiri_layout_style::values::LengthPercentageAuto,
    max: raikiri_layout_style::values::LengthPercentageAuto,
) -> Option<f32> {
    use raikiri_layout_style::values::{ExpandedDimension, ExpandedLengthPercentageAuto};
    let ExpandedDimension::Length(size) = cross.expand() else {
        return None;
    };
    let min = match min.expand() {
        ExpandedLengthPercentageAuto::Auto => None,
        ExpandedLengthPercentageAuto::Length(min) => Some(min),
        _ => return None,
    };
    let max = match max.expand() {
        ExpandedLengthPercentageAuto::Auto => None,
        ExpandedLengthPercentageAuto::Length(max) => Some(max),
        _ => return None,
    };
    // A minimum of zero limits nothing: the bridge reports one for a flex item
    // whose automatic minimum is not content based.
    if max.is_none() && min.is_none_or(|min| min <= 0.0) {
        return None;
    }
    Some(
        size.min(max.unwrap_or(f32::INFINITY))
            .max(min.unwrap_or(0.0)),
    )
}

/// Whether `size` is a length or a `calc()` of lengths only: a size that
/// does not wait for the size of a container to resolve.
fn states_a_fixed_size(size: raikiri_layout_style::values::Dimension) -> bool {
    use raikiri_layout_style::values::ExpandedDimension;
    match size.expand() {
        ExpandedDimension::Length(_) => true,
        ExpandedDimension::Calc(calc) => !calc.has_percentage(),
        _ => false,
    }
}

/// The minimum of each axis of an out-of-flow box that its ratio carries over
/// from the minimum of the other axis, where the maximum the box states in
/// that axis caps it, as `view`, the box's out-of-flow view, reads them.
/// Taffy's out-of-flow algorithm lets a carried minimum win over that maximum;
/// Chromium caps it there (CSS Sizing 4 §5.2: the transferred minimum is
/// limited by the maximum), and sizes `aspect-ratio: 1; max-width: 50px;
/// min-height: 100px` at 50px by 100px. The cap is reported as the minimum, in
/// the box `box-sizing` names, in which Taffy carries the bound too. Only
/// lengths are compared here: where a bound is a percentage or `calc()` of the
/// containing block, the out-of-flow layout states the capped minimum itself
/// once it knows that block (`ratio_carried_minimum_caps` in the content
/// limits).
fn oof_capped_carried_minimum(
    view: raikiri_layout_style::LayoutStyleView<'_>,
) -> raikiri_layout_geometry::Size<Option<f32>> {
    use raikiri_layout_style::values::{ExpandedLengthPercentageAuto, LengthPercentageAuto};
    let (min, max) = (view.min_size(), view.max_size());
    // The minimum `own_min` stands for, carried from `other_min`, when it is
    // `auto` and both `other_min` and the cap `own_max` are lengths.
    let bounds = |own_min: LengthPercentageAuto,
                  other_min: LengthPercentageAuto,
                  own_max: LengthPercentageAuto| {
        match (own_min.is_auto(), other_min.expand(), own_max.expand()) {
            (
                true,
                ExpandedLengthPercentageAuto::Length(other),
                ExpandedLengthPercentageAuto::Length(cap),
            ) => Some((other, cap)),
            _ => None,
        }
    };
    let width = bounds(min.width, min.height, max.width);
    let height = bounds(min.height, min.width, max.height);
    if width.is_none() && height.is_none() {
        return raikiri_layout_geometry::Size {
            width: None,
            height: None,
        };
    }
    // The ratio Taffy carries the bounds across, if the view reports one.
    let ratio = view.aspect_ratio();
    let capped = |bounds: Option<(f32, f32)>, carry: &dyn Fn(f32, f32) -> f32| {
        let ((other, cap), ratio) = (bounds?, ratio?);
        (carry(other, ratio) > cap).then_some(cap)
    };
    raikiri_layout_geometry::Size {
        width: capped(width, &|height, ratio| height * ratio),
        height: capped(height, &|width, ratio| width / ratio),
    }
}
