//! Speculatively break the first line of plain sibling paragraphs.
//! Placement and any retries around floats stay in document order.

use crate::layout::context::LayoutSession;
use crate::layout::protocol::NodeId;
use raikiri_traits::NodeKind;
use rayon::prelude::*;
use shodo::style::LineOptions;
use shodo::{AtomicSizes, LayoutContext, Line, LineConstraint, LineResult};

// Bound the number of unplaced lines even in a very long document.
pub(crate) const BATCH: usize = 256;

#[derive(Debug)]
pub(crate) struct Prepared {
    width: f32,
    options: LineOptions,
    line: Line,
}

pub(crate) fn prepare(tree: &mut LayoutSession<'_>, previous: NodeId, children: &[NodeId]) {
    let threshold = super::root::DEFAULT_PARALLEL_THRESHOLD;
    if children.len() < threshold
        || !tree
            .ifc
            .as_ref()
            .is_some_and(|s| s.parallel_build && children.len() >= s.parallel_threshold)
        || rayon::current_num_threads() == 1
    {
        return;
    }
    // Sample a performed width so fixed-width blocks and horizontal
    // margins do not force an entire batch to be broken twice.
    let Some(width) = tree.nodes[usize::from(previous)]
        .ifc
        .as_ref()
        .and_then(|root| root.lines.as_ref())
        .map(|lines| lines.width)
    else {
        return;
    };
    let jobs: Vec<_> = children
        .iter()
        .take(BATCH)
        .filter_map(|&id| {
            let node = &tree.nodes[usize::from(id)];
            let root = node.ifc.as_ref()?;
            let plain = matches!(
                node.children.as_slice(),
                [text] if tree.nodes[*text].kind() == NodeKind::Text
            );
            if !plain
                || root.lines.is_some()
                || !root.boxes.is_empty()
                || root.line_paragraph.has_percent_edges()
                || root.line_paragraph.text().len() > 4096
            {
                return None;
            }
            let mut options = root.options;
            options.text_indent.length = super::flow::resolve_indent(root.indent, width);
            Some((root.line_paragraph.clone(), options))
        })
        .collect();
    if jobs.len() < threshold {
        return;
    }
    // Nested blocks can replace the batch. A miss only costs a normal line break.
    let min_len = super::min_job_len(jobs.len());
    #[cfg(feature = "rendering-diagnostics")]
    crate::rendering_diagnostics::record(|work| work.prebreak_calls += jobs.len() as u64);
    tree.context.prebroken = jobs
        .into_par_iter()
        .with_min_len(min_len)
        .map_init(LayoutContext::new, |cx, (paragraph, options)| {
            let token = paragraph.start_token();
            let result = paragraph.next_line(
                cx,
                token,
                &options,
                &LineConstraint::new(width),
                &AtomicSizes::EMPTY,
            );
            usable_line(result, cx.take_warnings().is_empty()).map(|line| {
                (
                    token,
                    Prepared {
                        width,
                        options,
                        line,
                    },
                )
            })
        })
        .flatten()
        .collect();
}

// Replay warnings on the serial context by letting it break the line.
fn usable_line(result: LineResult, clean: bool) -> Option<Line> {
    match result {
        LineResult::Line(line) if clean => Some(line),
        _ => None,
    }
}

impl Prepared {
    pub(crate) fn matches(
        &self,
        options: &LineOptions,
        c: &LineConstraint<'_>,
        sizes: &AtomicSizes,
    ) -> bool {
        self.options == *options
            && self.width == c.available_inline_size
            && c.inline_start_offset == 0.0
            && c.block_offset == 0.0
            && c.block_start_leading == 0.0
            && c.floats_placed_through.is_none()
            && c.max_block_size.is_none()
            && c.external_metrics.is_none()
            && c.max_graphemes.is_none()
            && c.break_plan.is_none()
            && *sizes == AtomicSizes::EMPTY
    }
    pub(crate) fn into_result(self) -> LineResult {
        #[cfg(test)]
        HITS.with(|hits| hits.set(hits.get() + 1));
        LineResult::Line(self.line)
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests;
