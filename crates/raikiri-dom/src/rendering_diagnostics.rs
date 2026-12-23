//! Operation counts collected on the rendering thread.
use std::cell::Cell;

/// Pagination and inline layout operations. Column and float causes can overlap.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct LayoutWork {
    /// Extra probes after the named first page changed.
    pub initial_page_retries: u64,
    /// Source pagination attempts, including the first attempt of each call.
    pub pagination_attempts: u64,
    /// Additional attempts inside the DOM pagination loop.
    pub pagination_retries: u64,
    /// Retries with changed column origins, placement or spanner growth.
    pub column_retries: u64,
    /// Retries with a changed float resumption plan, including line gaps.
    pub float_retries: u64,
    /// Child layout dispatches, including cache hits.
    pub node_visits: u64,
    /// Newly shaped paragraphs in completed batches, excluding shared results.
    pub paragraphs: u64,
    /// Unicode scalar values in those paragraphs after text processing.
    pub shaped_chars: u64,
    /// Serial next-line calls, including speculative layout and table glyph capture.
    pub line_calls: u64,
    /// Parallel next-line jobs, including discarded results.
    pub prebreak_calls: u64,
}

thread_local! {
    static ACTIVE: Cell<Option<LayoutWork>> = const { Cell::new(None) };
}

#[doc(hidden)]
pub fn replace(work: Option<LayoutWork>) -> Option<LayoutWork> {
    ACTIVE.replace(work)
}

pub(crate) fn record(update: impl FnOnce(&mut LayoutWork)) {
    if let Some(mut work) = ACTIVE.get() {
        update(&mut work);
        ACTIVE.set(Some(work));
    }
}
