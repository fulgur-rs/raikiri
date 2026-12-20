//! Limits on the work of one cascade and the memory of its result, and the
//! counters that enforce them.

use crate::error::{CascadeError, CascadeLimitKind};

/// Limits on the work one cascade does and the memory its result holds.
///
/// Every limit counts something that depends only on the document and its
/// stylesheets, never on the allocator, so an input that passes one fails
/// with [`CascadeError::LimitExceeded`] the same way every time. A memory
/// limit fails before the cascade allocates what it counts, except for the
/// heap one node's values hold, which is counted once the node is resolved;
/// a work limit fails as soon as the work passes it. `None` lifts a limit.
/// The defaults leave ordinary documents far below every limit.
///
/// The limits apply to one cascade run. What they count is listed with each
/// one; the time of one selector test is not bounded.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CascadeLimits {
    /// The most candidate declarations one element may collect, those of its
    /// pseudo-elements included: one for each declaration of every rule that
    /// matches the element or one of its pseudo-elements, of its `style`
    /// attribute and animation, and of its presentational hints. A `style`
    /// attribute stops being parsed as soon as its declarations would pass
    /// it. An `all: initial`, `all: inherit` or `all: unset` counts as one for
    /// each property it resets. This bounds what the cascade holds for the
    /// element it resolves.
    ///
    /// Defaults to `Some(65_536)`; elements of ordinary documents collect a
    /// few hundred at most.
    pub max_candidates_per_element: Option<u32>,
    /// The most candidate declarations the whole cascade may collect, summed
    /// over its elements and counted as each element's collection completes.
    ///
    /// Defaults to `Some(2^28)`.
    pub max_declarations_visited: Option<u64>,
    /// The most selector tests the cascade may make. Every rule the rule
    /// index cannot rule out for an element costs one test per selector of
    /// its list in each pass the list needs: one for the element when some
    /// selector targets it, and one for its pseudo-elements when some
    /// selector targets one. A rule that does not match, or has no
    /// declarations, costs its tests without adding candidates. This counts
    /// tests, not their cost: a `:has()` test searches the element's
    /// subtree or following siblings, and rules the index rules out by
    /// ancestor hashes are not counted. This conservative legacy estimate
    /// still charges the whole candidate rule list when individual selectors
    /// are skipped by the index. Actual matching operations are counted by
    /// [`Self::max_selector_work`].
    ///
    /// Defaults to `Some(2^30)`.
    pub max_selector_tests: Option<u64>,
    /// The most logical selector operations in one cascade: component
    /// evaluations, candidate/ancestor/child visits, cursor/frame steps and
    /// cache selector-list entries, and source bytes admitted to a class-token
    /// index (charged before scanning/allocation). This includes cache construction,
    /// `:has()` searches and filtered nth fallback scans.
    /// An operation is charged before its node is inspected or queued;
    /// exceeding the limit returns a terminal error, never partial styles.
    ///
    /// Byte comparisons of an attribute value by a class or attribute selector
    /// count one unit per 64, so values shorter than that add nothing; they
    /// are charged as each comparison finishes. Building a class token index,
    /// once a compound has scanned a value several times over, reserves one
    /// unit per byte of it. Other string bytes are not counted; neither are
    /// arbitrary DOM trait implementations (a class test on an element that
    /// does not hand out its class value) or total CPU time. Bounded DOM
    /// queries use a separate `SelectorWorkBudget`; compatibility bool
    /// methods are unlimited.
    /// `None` disables this limit. Defaults to `Some(2^26)`.
    pub max_selector_work: Option<u64>,
    /// The most bytes of candidate declarations the result may keep, for the
    /// first-line and first-letter styles recomputed from them later. Counted
    /// by the inline size of each kept record, not the heap its values own.
    /// A document with `::first-line` and `::first-letter` styles keeps the
    /// candidates of every element under an element with a `::first-line`
    /// style.
    ///
    /// Defaults to `Some(256 MiB)`.
    pub max_retained_bytes: Option<u64>,
    /// The most bytes the result may hold: the per-node values (computed
    /// values, page values, authored writing modes and flags) for every node
    /// of the document, the computed values of the pseudo-elements, the SVG
    /// paint properties, the kept candidates, and the heap computed values
    /// hold of their own: the strings and lists a node does not share with
    /// its parent's values, such as the strings `var()` substitution builds
    /// and the lists a node resolves for itself.
    ///
    /// A value a node inherits or otherwise shares with its parent counts
    /// once, on the node that has it first. A list a node takes from a
    /// declaration counts on every node that holds it, although the rule
    /// tree shares it, so the count bounds the result from above. The
    /// per-node part is counted before it is allocated, and the heap of one
    /// node's values once that node is resolved.
    ///
    /// Defaults to `Some(8 GiB)`. Every node costs about the size of one
    /// [`crate::ComputedValues`], a few kilobytes, and every pseudo-element
    /// with a style as much again, so the default admits a million-node
    /// document whose elements all have `::before` and `::after` styles, as
    /// a universal reset gives them.
    pub max_output_bytes: Option<u64>,
}

impl Default for CascadeLimits {
    fn default() -> Self {
        Self {
            max_candidates_per_element: Some(1 << 16),
            max_declarations_visited: Some(1 << 28),
            max_selector_tests: Some(1 << 30),
            max_selector_work: Some(1 << 26),
            max_retained_bytes: Some(256 << 20),
            max_output_bytes: Some(8 << 30),
        }
    }
}

/// How `super::cascade_with_options` runs.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CascadeOptions {
    /// Limits on the cascade's work and on its result's memory.
    pub limits: CascadeLimits,
    /// The viewport as `(width, height)` in CSS px: the basis of the
    /// viewport-percentage lengths (`vw`, `vh`, `vmin`, `vmax`, ...).
    ///
    /// CSS Values 4 §6.1.2 makes them relative to the initial containing
    /// block, which in paged media is the page area of the first page, not
    /// the page box media queries see. `None` uses the media context's
    /// viewport.
    pub viewport: Option<(f32, f32)>,
    /// Measures the used length of `line-height: normal` and may supply the
    /// U+0030 advance for `ch`. For `ch`, a `None` result falls through to the
    /// document's provider before using the `0.5em` fallback. For
    /// `line-height: normal`, this provider replaces the document provider,
    /// preserving the existing options precedence.
    pub normal_line_height: Option<crate::resolve::NormalLineHeightSource>,
    /// Device pixels per CSS pixel for computed border widths and table spacing.
    ///
    /// `None` preserves fractional CSS-pixel lengths for output-neutral and
    /// vector consumers. Raster consumers should pass the scale of the output
    /// they are preparing (for example, `Some(1.0)` for 1x output).
    /// Table spacing may become zero, unlike positive border widths.
    pub border_width_device_scale: Option<f32>,
}

impl CascadeOptions {
    /// Font metrics a cascade of `dom` runs with. The options provider
    /// replaces the document provider for `normal` line-height. `ch` tries
    /// the options provider first, then the document provider.
    pub(crate) fn normal_line_height_for<D: crate::StyleDom>(
        &self,
        dom: &D,
    ) -> Option<crate::resolve::NormalLineHeightSource> {
        let document = dom.normal_line_height();
        match (&self.normal_line_height, document) {
            (Some(options), Some(document)) => {
                Some(crate::resolve::NormalLineHeightSource::new(ChFallback {
                    normal: options.clone(),
                    ch_primary: options.clone(),
                    ch_fallback: document,
                }))
            }
            (Some(options), None) => Some(options.clone()),
            (None, document) => document,
        }
    }
}

struct ChFallback {
    normal: crate::resolve::NormalLineHeightSource,
    ch_primary: crate::resolve::NormalLineHeightSource,
    ch_fallback: crate::resolve::NormalLineHeightSource,
}

impl crate::resolve::NormalLineHeight for ChFallback {
    fn normal_line_height(&self, font: &crate::ChFontKey) -> Option<crate::ComputedLength> {
        self.normal.0.normal_line_height(font)
    }

    fn ch_advance(&self, font: &crate::ChFontKey) -> Option<crate::ComputedLength> {
        self.ch_primary
            .0
            .ch_advance(font)
            .or_else(|| self.ch_fallback.0.ch_advance(font))
    }
}

/// A count against one of the limits. It keeps what is left before the
/// limit, so that counting on the cascade's hot paths is one comparison and
/// one subtraction.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Counter {
    /// What can still be added: the limit less the count, or, without a
    /// limit, `u64::MAX` less the count.
    left: u64,
    limit: Option<u64>,
    kind: CascadeLimitKind,
}

impl Counter {
    pub(crate) fn new(limit: Option<u64>, kind: CascadeLimitKind) -> Self {
        Self {
            left: limit.unwrap_or(u64::MAX),
            limit,
            kind,
        }
    }

    /// Adds `amount`, failing instead, and adding nothing, when the count
    /// would pass the limit. Without a limit the count saturates.
    #[inline]
    pub(crate) fn add(&mut self, amount: u64) -> Result<(), CascadeError> {
        if amount > self.left {
            return self.overflow(amount);
        }
        self.left -= amount;
        Ok(())
    }

    /// The count so far.
    pub(crate) fn count(&self) -> u64 {
        self.limit.unwrap_or(u64::MAX) - self.left
    }

    /// What can still be added.
    pub(crate) fn left(&self) -> u64 {
        self.left
    }

    /// Whether adding `amount` would succeed: it fits in what is left, or
    /// there is no limit and the count saturates.
    pub(crate) fn fits(&self, amount: u64) -> bool {
        amount <= self.left || self.limit.is_none()
    }

    /// Starts counting again from zero.
    pub(crate) fn reset(&mut self) {
        self.left = self.limit.unwrap_or(u64::MAX);
    }

    /// The kind, the limit and the count reached for adding `amount`, which
    /// passes what is left.
    pub(crate) fn exceeding(&self, amount: u64) -> (CascadeLimitKind, u64, u64) {
        (
            self.kind,
            self.limit.unwrap_or(u64::MAX),
            self.count().saturating_add(amount),
        )
    }

    /// The error for adding `amount`, which passes what is left.
    #[cold]
    pub(crate) fn past(&self, amount: u64) -> CascadeError {
        let (kind, limit, actual) = self.exceeding(amount);
        CascadeError::LimitExceeded {
            kind,
            limit,
            actual,
        }
    }

    #[cold]
    #[inline(never)]
    fn overflow(&mut self, amount: u64) -> Result<(), CascadeError> {
        if self.limit.is_some() {
            return Err(self.past(amount));
        }
        self.left = 0;
        Ok(())
    }
}

/// What one walk counted against its limits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct WalkCounts {
    /// The most candidates one element collected.
    pub(crate) max_element_candidates: u64,
    pub(crate) declarations_visited: u64,
    pub(crate) selector_tests: u64,
    pub(crate) selector_work: u64,
    pub(crate) retained_bytes: u64,
    pub(crate) output_bytes: u64,
}

/// The candidates one cascade has collected, against the candidate limits.
pub(crate) struct CandidateBudget {
    /// Candidates of the element being collected, its pseudo-elements'
    /// included.
    element: Counter,
    /// The most candidates an earlier element collected.
    most: u64,
    /// Candidates of every element collected so far.
    visited: Counter,
}

impl CandidateBudget {
    pub(crate) fn new(limits: &CascadeLimits) -> Self {
        Self::with(
            limits.max_candidates_per_element.map(u64::from),
            limits.max_declarations_visited,
        )
    }

    /// No limits, for copies of candidates that were counted when they were
    /// collected.
    pub(crate) fn unlimited() -> Self {
        Self::with(None, None)
    }

    fn with(per_element: Option<u64>, visited: Option<u64>) -> Self {
        Self {
            element: Counter::new(per_element, CascadeLimitKind::CandidatesPerElement),
            most: 0,
            visited: Counter::new(visited, CascadeLimitKind::DeclarationsVisited),
        }
    }

    /// Starts counting the candidates of another element.
    pub(crate) fn start_element(&mut self) {
        self.most = self.most.max(self.element.count());
        self.element.reset();
    }

    /// The most candidates one element has collected.
    pub(crate) fn max_element(&self) -> u64 {
        self.most.max(self.element.count())
    }

    /// The candidates every element has collected.
    pub(crate) fn visited(&self) -> u64 {
        self.visited.count()
    }

    /// Accounts for `count` more candidates of the current element, failing
    /// before they are added when they would pass the per-element limit.
    #[inline]
    pub(crate) fn charge(&mut self, count: usize) -> Result<(), CascadeError> {
        self.element.add(count as u64)
    }

    /// How many more candidates the current element may collect.
    pub(crate) fn room(&self) -> usize {
        usize::try_from(self.element.left()).unwrap_or(usize::MAX)
    }

    /// The error for `count` more candidates of the current element, more
    /// than [`Self::room`].
    pub(crate) fn past_room(&self, count: usize) -> CascadeError {
        self.element.past(count as u64)
    }

    /// Adds the current element's candidates to those of every element,
    /// failing when they pass the total limit. Counting the total once per
    /// element keeps a single comparison on each push; the element's own
    /// limit bounds what it holds meanwhile.
    pub(crate) fn finish_element(&mut self) -> Result<(), CascadeError> {
        self.visited.add(self.element.count())
    }
}

/// The bytes one cascade's result holds so far, against the result limits.
pub(crate) struct ResultBudget {
    retained: Counter,
    output: Counter,
}

impl ResultBudget {
    pub(crate) fn new(limits: &CascadeLimits) -> Self {
        Self {
            retained: Counter::new(limits.max_retained_bytes, CascadeLimitKind::RetainedBytes),
            output: Counter::new(limits.max_output_bytes, CascadeLimitKind::OutputBytes),
        }
    }

    /// Accounts for `bytes` more of the result, failing before they are
    /// allocated when they would pass the output limit.
    pub(crate) fn output(&mut self, bytes: u64) -> Result<(), CascadeError> {
        self.output.add(bytes)
    }

    /// Accounts for `bytes` more of kept candidates, which are part of the
    /// result too.
    pub(crate) fn retained(&mut self, bytes: u64) -> Result<(), CascadeError> {
        self.retained.add(bytes)?;
        self.output.add(bytes)
    }

    /// Writes the bytes counted so far into `counts`.
    pub(crate) fn count_into(&self, counts: &mut WalkCounts) {
        counts.retained_bytes = self.retained.count();
        counts.output_bytes = self.output.count();
    }
}

/// The inline bytes of `count` values of `T`.
pub(crate) fn bytes_of<T>(count: usize) -> u64 {
    (count as u64).saturating_mul(std::mem::size_of::<T>() as u64)
}

// cov:ignore: allocator failure is nondeterministic; this path fails closed
/// The error for an allocation of `count` values of `T` the allocator refused.
pub(crate) fn exhausted<T>(count: usize) -> CascadeError {
    CascadeError::ResourceExhausted {
        bytes: bytes_of::<T>(count),
    }
}

/// A vector of `len` clones of `value`, or an error when the allocator
/// refuses its buffer.
pub(crate) fn try_filled<T: Clone>(len: usize, value: T) -> Result<Vec<T>, CascadeError> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(len)
        .map_err(|_| exhausted::<T>(len))?;
    values.resize(len, value);
    Ok(values)
}

#[cfg(test)]
mod tests;
