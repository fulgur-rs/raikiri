//! Per-render operation counts. Wrap parsing and layout, or the entire
//! stream including finish, in [`measure`] on the thread driving the render.
//! Parallel paragraph results and prebreak jobs are counted by their caller.

pub use dom::LayoutWork;
use raikiri_dom::rendering_diagnostics as dom;
use raikiri_style::rendering_diagnostics as style;
use std::cell::RefCell;
pub use style::CascadeWork;

/// Work including rejected attempts. A retry counts only when it starts.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RenderingDiagnostics {
    /// Element cascade work across all completed walks.
    pub cascade: CascadeWork,
    /// DOM layout and text operations.
    pub layout: LayoutWork,
    /// Retries above the DOM pagination loop.
    pub retries: Retries,
    /// Every completed schedule comparison, including continuation windows.
    pub schedules: Vec<SchedulePass>,
}

impl RenderingDiagnostics {
    /// Repeat attempts across all measured loops. Overlapping causes within
    /// a single pagination attempt count once.
    pub fn retry_count(&self) -> u64 {
        let r = self.retries;
        self.layout.initial_page_retries
            + self.layout.pagination_retries
            + r.schedule_short
            + r.height_changed
            + r.measure_limit
            + r.geometry_changed
            + r.strict_page_limit
            + r.resume_rejected
            + r.late_boxes
            + r.window_expansion
            + r.compact_fallback
    }

    /// Compare explicit step counts with pages on successful streaming resumes.
    /// Later passes already know the result of an earlier attempt.
    pub fn resume_accuracy(&self) -> PredictionAccuracy {
        let mut result = PredictionAccuracy::default();
        for pass in self.schedules.iter().filter(|p| p.input_bytes.is_some()) {
            result.samples += 1;
            result.exact += u64::from(pass.predicted == pass.actual);
            result.short += u64::from(pass.predicted < pass.actual);
            result.missing_pages += pass.actual.saturating_sub(pass.predicted) as u64;
            result.excess_pages += pass.predicted.saturating_sub(pass.actual) as u64;
        }
        result
    }
}

/// Explicit schedule lengths. A shorter schedule can succeed by repeating its last step.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct PredictionAccuracy {
    /// Number of observations.
    pub samples: u64,
    /// Observations with exactly the required number of steps.
    pub exact: u64,
    /// Observations that used pages beyond the explicit steps.
    pub short: u64,
    /// Total pages beyond the explicit steps.
    pub missing_pages: u64,
    /// Total unused steps in long schedules.
    pub excess_pages: u64,
}

/// Reasons at different levels of pagination. DOM retries are in [`LayoutWork`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Retries {
    /// The implicit tail could not represent all remaining pages.
    pub schedule_short: u64,
    /// At least one supplied block extent differed from the resolved step.
    pub height_changed: u64,
    /// The measuring pages ended before reaching the token.
    pub measure_limit: u64,
    /// Pagination repeated to apply a new page geometry schedule.
    pub geometry_changed: u64,
    /// A strict pass followed truncated discovery.
    pub strict_page_limit: u64,
    /// A rejected stream resume caused a fresh layout.
    pub resume_rejected: u64,
    /// A second layout hid late positioned content.
    pub late_boxes: u64,
    /// A continuation tried a larger window or restored omitted content.
    pub window_expansion: u64,
    /// Full continuation runs after an attempted compact window layout.
    pub compact_fallback: u64,
}

/// Counts exclude the synthetic lead page. Short and mismatched schedules
/// can overlap. A retry with both causes is classified as a height change.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SchedulePass {
    /// Zero-based page where the continuation starts.
    pub first_page: usize,
    /// Zero-based attempt within this schedule.
    pub pass: usize,
    /// Number of steps supplied.
    pub predicted: usize,
    /// Number of steps required by the resulting pages.
    pub actual: usize,
    /// Whether a supplied extent differed from the resolved step.
    pub height_changed: bool,
    /// Input since the previous stream layout, only on initial resume passes.
    pub input_bytes: Option<u64>,
    /// Previous actual pages scaled by input growth, rounded up. Never applied.
    pub shadow: Option<u64>,
}

thread_local! {
    static ACTIVE: RefCell<Option<RenderingDiagnostics>> = const { RefCell::new(None) };
}

pub(crate) fn record(update: impl FnOnce(&mut RenderingDiagnostics)) {
    ACTIVE.with_borrow_mut(|active| {
        if let Some(work) = active.as_mut() {
            update(work);
        }
    });
}

struct Restore {
    html: Option<RenderingDiagnostics>,
    cascade: Option<CascadeWork>,
    layout: Option<LayoutWork>,
}

impl Drop for Restore {
    fn drop(&mut self) {
        ACTIVE.replace(self.html.take());
        style::replace(self.cascade);
        dom::replace(self.layout);
    }
}

/// Measure a synchronous operation. Nested measurements are isolated and
/// the previous scope is restored even when the operation unwinds.
pub fn measure<T>(operation: impl FnOnce() -> T) -> (T, RenderingDiagnostics) {
    let _restore = Restore {
        html: ACTIVE.replace(Some(RenderingDiagnostics::default())),
        cascade: style::replace(Some(CascadeWork::default())),
        layout: dom::replace(Some(LayoutWork::default())),
    };
    let result = operation();
    let mut work = ACTIVE.take().unwrap_or_default();
    work.cascade = style::replace(None).unwrap_or_default();
    work.layout = dom::replace(None).unwrap_or_default();
    (result, work)
}

#[derive(Default)]
pub(crate) struct StreamHistory {
    pub bytes: u64,
    last_bytes: u64,
    previous: Option<(u64, usize)>,
}

impl StreamHistory {
    pub fn observe(&mut self, pass: &mut SchedulePass) {
        let bytes = self.bytes.saturating_sub(self.last_bytes);
        pass.input_bytes = Some(bytes);
        if let Some((last, pages)) = self.previous {
            let scaled = (pages as u128 * u128::from(bytes)).div_ceil(u128::from(last));
            pass.shadow = Some(u64::try_from(scaled).unwrap_or(u64::MAX));
        }
        if bytes > 0 {
            self.previous = Some((bytes, pass.actual));
        }
        self.last_bytes = self.bytes;
    }

    pub fn fresh(&mut self) {
        self.previous = None;
        self.last_bytes = self.bytes;
    }
}

#[cfg(test)]
mod tests;
