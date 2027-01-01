//! Per-phase measurements on the layout thread.

use std::cell::RefCell;
use std::time::{Duration, Instant};

/// Inclusive work on the driving thread. Recursion increments the call count,
/// but its time and allocations are already included in the outermost call.
#[derive(Debug, Default)]
pub struct Sample {
    /// Entries into this phase.
    pub calls: u64,
    /// Time spent inside the measured intervals.
    pub elapsed: Duration,
    /// Successful allocations and reallocations.
    pub allocations: u64,
    /// Sum of requested sizes, including the full new size of a reallocation.
    pub requested_bytes: u64,
    running: bool,
}

/// A single operation. Different phases can overlap and must not be summed.
#[derive(Debug, Default)]
pub struct Profile {
    /// Entire measured operation.
    pub total: Sample,
    /// Find and project element roots, including explicit table cells.
    /// Anonymous table cells and standalone text items are collected separately.
    pub collect: Sample,
    /// Build new inline layout candidates. One candidate can shape several paragraphs.
    pub shape: Sample,
    /// Store the resulting paragraphs and mark their subtrees.
    pub install: Sample,
    /// Resolve a paragraph's intrinsic widths using the previously measured
    /// sizes of its inline boxes.
    pub intrinsic: Sample,
    /// Lay out a segment of inline content, including retries.
    pub lines: Sample,
    /// Requests for box sizes, including cache hits.
    pub measure_requests: Sample,
    /// Requests for full box placement, including cache hits.
    pub place_requests: Sample,
    /// Size computations that reached dispatch.
    pub measure: Sample,
    /// Full placements that reached dispatch.
    pub place: Sample,
    /// Intrinsic cell width requests, including cached answers.
    pub cell_widths: Sample,
    /// Debug-only remeasurements to check cached cell widths.
    pub cell_width_checks: Sample,
}

struct Session {
    profile: Profile,
    counters: fn() -> (u64, u64),
}

thread_local! {
    static CURRENT: RefCell<Option<Session>> = const { RefCell::new(None) };
}

struct Restore(Option<Session>);

impl Drop for Restore {
    fn drop(&mut self) {
        CURRENT.replace(self.0.take());
    }
}

/// Profile one synchronous operation on this thread. The sampler must return
/// monotonic allocation and requested byte counts without allocating,
/// invoking layout or panicking. It also runs when an interval unwinds.
/// Pass a function returning two zeros for timing only.
/// A nested measurement owns its phase counts. Its overall cost remains
/// inside any surrounding intervals, including when the operation unwinds.
pub fn measure<T>(counters: fn() -> (u64, u64), operation: impl FnOnce() -> T) -> (T, Profile) {
    let _restore = Restore(CURRENT.replace(Some(Session {
        profile: Profile::default(),
        counters,
    })));
    let result = {
        let _total = start(|p| &mut p.total);
        operation()
    };
    (result, CURRENT.take().expect("active measurement").profile)
}

type Field = fn(&mut Profile) -> &mut Sample;

pub(super) fn start_box(
    mode: super::protocol::RunMode,
    measure: Field,
    place: Field,
) -> Option<Interval> {
    use super::protocol::RunMode;
    match mode {
        RunMode::ComputeSize => start(measure),
        RunMode::PerformLayout => start(place),
        RunMode::PerformHiddenLayout => None,
    }
}

pub(super) struct Interval {
    field: Field,
    before: (u64, u64),
    start: Instant,
}

pub(super) fn start(field: Field) -> Option<Interval> {
    CURRENT.with_borrow_mut(|current| {
        let session = current.as_mut()?;
        let sample = field(&mut session.profile);
        sample.calls += 1;
        if sample.running {
            return None;
        }
        sample.running = true;
        Some(Interval {
            field,
            before: (session.counters)(),
            start: Instant::now(),
        })
    })
}

impl Drop for Interval {
    fn drop(&mut self) {
        let elapsed = self.start.elapsed();
        CURRENT.with_borrow_mut(|current| {
            let session = current.as_mut().expect("active measurement");
            let (count, bytes) = (session.counters)();
            let sample = (self.field)(&mut session.profile);
            sample.running = false;
            sample.elapsed += elapsed;
            sample.allocations += count.saturating_sub(self.before.0);
            sample.requested_bytes += bytes.saturating_sub(self.before.1);
        });
    }
}

#[cfg(test)]
mod tests;
