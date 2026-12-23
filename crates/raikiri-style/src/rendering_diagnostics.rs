//! Operation counts collected on the rendering thread.
use std::cell::Cell;

/// Work in completed cascade walks, including snapshots and discarded layouts.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct CascadeWork {
    /// Cascade walks from a root or subtree.
    pub walks: u64,
    /// Entries popped from the traversal stack.
    pub nodes: u64,
    /// Selector tests charged by the cascade collector.
    pub selector_tests: u64,
    /// Fine-grained selector matching units charged against the work limit.
    pub selector_work: u64,
    /// Candidate declarations visited by the collector.
    pub declarations: u64,
}

thread_local! {
    static ACTIVE: Cell<Option<CascadeWork>> = const { Cell::new(None) };
}

#[doc(hidden)]
pub fn replace(work: Option<CascadeWork>) -> Option<CascadeWork> {
    ACTIVE.replace(work)
}

pub(crate) fn record(update: impl FnOnce(&mut CascadeWork)) {
    if let Some(mut work) = ACTIVE.get() {
        update(&mut work);
        ACTIVE.set(Some(work));
    }
}
