//! Reuse only the shaping of ordinary blocks with one DOM text source.
//! The projection walk resolves the root style and records the source again
//! before it can omit the single text push. Line options, breaks and all
//! position-dependent state belong to the new pass.

use super::{CascadeResult, DisplayValue, Document, ProjectedIfc};
use crate::node::TextContent;
use shodo::{Paragraph, style::ParagraphStyle};
use std::sync::Arc;

pub(super) struct Input {
    root: usize,
    child: usize,
    text: TextContent,
    style: Arc<ParagraphStyle>,
}

#[derive(Default)]
pub(crate) struct ScreenParagraphs(Vec<(Input, Paragraph)>);

pub(crate) struct ScreenPass {
    previous: std::iter::Peekable<std::vec::IntoIter<(Input, Paragraph)>>,
    inputs: Vec<Input>,
    shared: Vec<Option<Paragraph>>,
}

impl ScreenParagraphs {
    pub(super) fn begin(
        &mut self,
        doc: &Document,
        cascade: &CascadeResult,
        has_window: bool,
    ) -> Option<ScreenPass> {
        let rows = std::mem::take(&mut self.0);
        if has_window
            || !cascade.pseudo.is_empty()
            || cascade.has_first_letter_styles()
            || cascade.has_first_line_styles()
            || doc.continuation_break.is_some()
        {
            return None;
        }
        Some(ScreenPass {
            previous: rows.into_iter().peekable(),
            inputs: Vec::new(),
            shared: Vec::new(),
        })
    }
}

impl ScreenPass {
    pub(crate) fn reuse(
        &mut self,
        doc: &Document,
        root: usize,
        child: usize,
        text: &TextContent,
        style: &ParagraphStyle,
    ) -> bool {
        if doc.nodes[root].display() != DisplayValue::Block
            || doc.nodes[root].children.as_slice() != [child]
        {
            return false;
        }
        // Both walks visit elements by increasing node index, even after
        // insertions, moves and removals. Compare raw, uncollapsed text.
        while self.previous.next_if(|(key, _)| key.root < root).is_some() {}
        let hit = if let Some((key, paragraph)) = self.previous.next_if(|(key, _)| key.root == root)
            && key.child == child
            && *key.style == *style
            && key.text.as_str() == text.as_str()
            && !paragraph.font_is_stale()
        {
            if self.shared.is_empty() {
                self.shared.resize(doc.nodes.len(), None);
            }
            self.shared[root] = Some(paragraph);
            true
        } else {
            false
        };
        let style = match self.inputs.last() {
            Some(last) if *last.style == *style => last.style.clone(),
            _ => Arc::new(style.clone()),
        };
        self.inputs.push(Input {
            root,
            child,
            text: text.clone(),
            style,
        });
        hit
    }

    // Drop leftover paragraphs before building any newly projected text.
    pub(super) fn finish_projection(self, shared: &mut Vec<Option<Paragraph>>) -> Vec<Input> {
        *shared = self.shared;
        self.inputs
    }
}

impl ScreenParagraphs {
    // Bind inputs only after every builder succeeded. Text runs and anonymous
    // cells can sit between consecutive ordinary roots in the sorted output.
    pub(super) fn from_pass(inputs: Vec<Input>, built: &[(usize, ProjectedIfc)]) -> Self {
        let mut inputs = inputs.into_iter().peekable();
        let mut rows = Vec::with_capacity(inputs.len());
        for (root, projected) in built {
            if let Some(input) = inputs.next_if(|input| input.root == *root) {
                rows.push((input, projected.paragraph.clone()));
            }
        }
        ScreenParagraphs(rows)
    }
}
