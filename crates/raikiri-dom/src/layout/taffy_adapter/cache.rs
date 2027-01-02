use super::convert::{FromTaffy, IntoTaffy};
use crate::layout::protocol::{LayoutInput, LayoutOutput, OverflowOrigin, RunMode};

/// How many intrinsic widths a node keeps besides its measured sizes.
pub(super) const MAX_WIDTHS: usize = 128;

/// The layout results of one node, kept for inputs that come again.
///
/// It holds one entry for the final layout of the node and several for sizes
/// measured under different constraints, and it drops its entries when the
/// sizing mode or the margin collapsing of an input differs from that of the
/// entries it holds. The cache is the library's, wrapped: lookups and stores
/// take the protocol's types and convert them on the way in and out.
///
/// Next to those it holds the widths that a shrink-to-fit box was measured to
/// have under its intrinsic constraints (see [`LayoutCache::width`]).
#[derive(Debug, Clone, Default)]
pub(crate) struct LayoutCache {
    // Many boxes never store a result. Keep the allocation across clears
    // so repeated measurements of a table cell can reuse it.
    cache: Option<Results>,
    // Taffy keeps one full final output; size entries reconstruct zero overflow.
    final_overflow_origin: OverflowOrigin,
    // Taffy's outputs have no flag for a box without a last baseline either.
    final_no_last_baseline: bool,
    widths: Vec<(LayoutInput, f32)>,
    /// Whether the final layout it holds no longer stands for the boxes inside
    /// the box (see [`LayoutCache::forget_final_layout`]).
    final_layout_stale: bool,
}

// Keep the first store until another store needs the full library
// cache. A width probe followed by a clear and a final layout can reuse
// the same small allocation without ever needing multiple entries.
#[derive(Debug, Clone)]
enum Results {
    Single(Box<Option<(LayoutInput, LayoutOutput)>>),
    Full(Box<taffy::Cache>),
}

impl Results {
    fn store(&mut self, input: LayoutInput, output: LayoutOutput) {
        match self {
            Self::Single(slot) if slot.is_none() => **slot = Some((input, output)),
            Self::Single(slot) => {
                let (first, result) = slot.take().unwrap();
                let mut cache = Box::<taffy::Cache>::default();
                cache.store(&first.into_taffy(), result.into_taffy());
                cache.store(&input.into_taffy(), output.into_taffy());
                *self = Self::Full(cache);
            }
            Self::Full(cache) => cache.store(&input.into_taffy(), output.into_taffy()),
        }
    }

    fn get(&mut self, input: LayoutInput) -> Option<taffy::LayoutOutput> {
        match self {
            Self::Single(slot) => {
                let (first, result) = slot.as_ref().as_ref()?;
                // Replay through the library even for one entry. It decides
                // whether the result can be stored and which keys match.
                // A single measure is already marked recently used on store.
                let mut cache = taffy::Cache::new();
                cache.store(&(*first).into_taffy(), result.clone().into_taffy());
                cache.get(&input.into_taffy())
            }
            Self::Full(cache) => cache.get(&input.into_taffy()),
        }
    }

    fn clear(&mut self) {
        match self {
            Self::Single(slot) => **slot = None,
            Self::Full(cache) => {
                cache.clear();
            }
        }
    }
}

impl LayoutCache {
    /// An empty cache.
    #[inline]
    pub(crate) const fn new() -> Self {
        Self {
            cache: None,
            final_overflow_origin: OverflowOrigin::ScrollOrigin,
            final_no_last_baseline: false,
            widths: Vec::new(),
            final_layout_stale: false,
        }
    }

    /// The stored result for `input`, if there is one.
    #[inline]
    pub(crate) fn get(&mut self, input: &LayoutInput) -> Option<LayoutOutput> {
        if self.final_layout_stale && input.run_mode == RunMode::PerformLayout {
            return None;
        }
        self.cache.as_mut()?.get(*input).map(|cached| {
            let mut output = LayoutOutput::from_taffy(cached);
            if input.run_mode == RunMode::PerformLayout {
                output.overflow_origin = self.final_overflow_origin;
                output.baselines.no_last = self.final_no_last_baseline;
            }
            output
        })
    }

    // Table cells usually have just one result between clears. Other
    // boxes often need several measurements on their first layout.
    pub(crate) fn store_cell(&mut self, input: &LayoutInput, output: LayoutOutput) {
        if self.cache.is_none() && input.run_mode != RunMode::PerformHiddenLayout {
            self.cache = Some(Results::Single(Box::default()));
        }
        self.store(input, output);
    }

    /// Store the `output` computed for `input`.
    #[inline]
    pub(crate) fn store(&mut self, input: &LayoutInput, output: LayoutOutput) {
        if input.run_mode == RunMode::PerformHiddenLayout {
            return;
        }
        if input.run_mode == RunMode::PerformLayout {
            self.final_layout_stale = false;
            self.final_overflow_origin = output.overflow_origin;
            self.final_no_last_baseline = output.baselines.no_last;
        }
        self.cache
            .get_or_insert_with(|| Results::Full(Box::default()))
            .store(*input, output);
    }

    /// Stop answering a performed layout from the final layout held.
    ///
    /// A performed layout leaves the lines and the layouts of the boxes inside
    /// the box as it sets them, and the final layout stands for what it left.
    /// A later layout of the same box through another cache replaces them, so
    /// the final layout held here must not answer again until the box is laid
    /// out through this cache once more. The sizes measured are unaffected: a
    /// size depends on the inputs and the style alone.
    pub(crate) fn forget_final_layout(&mut self) {
        self.final_layout_stale = true;
    }

    /// Whether [`LayoutCache::forget_final_layout`] was called since the last
    /// performed layout was stored.
    pub(crate) const fn final_layout_forgotten(&self) -> bool {
        self.final_layout_stale
    }

    /// The width stored for `input` by [`LayoutCache::store_width`].
    ///
    /// A box that shrinks to fit measures its min-content and max-content
    /// widths each time it is laid out at a width it was not laid out at
    /// before, and each measure runs its whole content. The measures do not
    /// depend on that width, so they are kept apart from the sizes above: those
    /// are a handful of slots that every width tried on the box takes turns in.
    /// An entry matches only an input equal to the one it was stored for in
    /// every field, the parent's size and the margin collapsing included.
    pub(crate) fn width(&self, input: &LayoutInput) -> Option<f32> {
        self.widths
            .iter()
            .find_map(|(stored, width)| (stored == input).then_some(*width))
    }

    /// Keep `width` as the width measured for `input`; the oldest width goes
    /// when there are too many.
    pub(crate) fn store_width(&mut self, input: &LayoutInput, width: f32) {
        if let Some((_, stored)) = self.widths.iter_mut().find(|(stored, _)| stored == input) {
            *stored = width;
            return;
        }
        if self.widths.len() == MAX_WIDTHS {
            self.widths.remove(0);
        }
        self.widths.push((*input, width));
    }

    /// Drop all entries.
    #[inline]
    pub(crate) fn clear(&mut self) {
        if let Some(cache) = &mut self.cache {
            cache.clear();
        }
        self.final_overflow_origin = OverflowOrigin::ScrollOrigin;
        self.final_no_last_baseline = false;
        self.widths.clear();
        self.final_layout_stale = false;
    }
}

#[cfg(test)]
mod tests;
