//! Reuse the shaping of ordinary blocks with one DOM text source. Projection
//! resolves the root style and records the source again before it can omit
//! the single text push. Line options, breaks and positions stay per pass.

use super::{CascadeResult, DisplayValue, Document, ProjectedIfc};
use crate::node::TextContent;
use shodo::Paragraph;
use shodo::font::FontCollection;
use shodo::style::{InlineStyle, LineHeight, ParagraphStyle, TabSize, VerticalAlign};
use std::sync::Arc;

struct Input {
    root: usize,
    child: usize,
    text: TextContent,
    style: Arc<ParagraphStyle>,
}

#[derive(Default)]
pub(crate) struct ScreenParagraphs(Vec<(Input, Paragraph)>);

pub(crate) struct ScreenPass {
    previous: std::iter::Peekable<std::vec::IntoIter<(Input, Paragraph)>>,
    pub(super) inputs: ScreenInputs,
    pub(super) matched: Option<Paragraph>,
}

pub(super) struct ScreenInputs {
    generations: (u64, Option<u64>),
    keys: Vec<Input>,
    pub(super) reused: Vec<(usize, ProjectedIfc)>,
}

impl ScreenParagraphs {
    pub(super) fn begin(
        &mut self,
        doc: &Document,
        cascade: &CascadeResult,
        fonts: &FontCollection,
        has_window: bool,
    ) -> Option<ScreenPass> {
        let rows = std::mem::take(&mut self.0);
        if has_window
            || cascade.has_first_letter_styles()
            || cascade.has_first_line_styles()
            || doc.continuation_break.is_some()
        {
            return None;
        }
        Some(ScreenPass {
            inputs: ScreenInputs {
                generations: fonts.generations(),
                keys: Vec::with_capacity(rows.len()),
                reused: Vec::new(),
            },
            previous: rows.into_iter().peekable(),
            matched: None,
        })
    }
}

// Public style equality merges signed zeros. Source values, including
// variation coordinates exposed on glyph runs, must keep their original bits.
// Keep negative zero out of both the reuse and adjacent-style comparisons.
fn has_negative_zero(style: &InlineStyle) -> bool {
    let negative_zero = |value: f32| value.to_bits() == (-0.0_f32).to_bits();
    let (TabSize::Spaces(tab) | TabSize::Px(tab)) = style.tab_size;
    negative_zero(style.font_size)
        || negative_zero(style.font_weight)
        || negative_zero(style.letter_spacing)
        || negative_zero(style.word_spacing)
        || negative_zero(tab)
        || matches!(style.line_height, LineHeight::Px(v) | LineHeight::Number(v) if negative_zero(v))
        || matches!(style.vertical_align, VerticalAlign::Length(v) if negative_zero(v))
        || style
            .font_variations
            .iter()
            .any(|axis| negative_zero(axis.value))
}

impl ScreenPass {
    pub(crate) fn reuse(
        &mut self,
        doc: &Document,
        cascade: &CascadeResult,
        root: usize,
        child: usize,
        text: &TextContent,
        style: &ParagraphStyle,
    ) -> bool {
        // The only child is plain text. A pseudo-element on another
        // block cannot enter this paragraph. A marker can be implicit.
        if doc.nodes[root].display() != DisplayValue::Block
            || doc.nodes[root].children.as_slice() != [child]
            || cascade.has_pseudo_style_on(raikiri_style::StyleNodeId::new(root as u64))
            || crate::generated_content::marker_is_enabled(cascade, root)
            || has_negative_zero(&style.root)
        {
            return false;
        }
        // Both walks visit elements by increasing node index, even after
        // insertions, moves and removals. Compare raw, uncollapsed text.
        while self.previous.next_if(|(key, _)| key.root < root).is_some() {}
        if let Some((key, paragraph)) = self.previous.next_if(|(key, _)| key.root == root)
            && key.child == child
            && *key.style == *style
            && key.text.as_str() == text.as_str()
            && !paragraph.font_is_stale()
        {
            self.matched = Some(paragraph);
        }
        let style = match self.inputs.keys.last() {
            Some(last) if *last.style == *style => last.style.clone(),
            _ => Arc::new(style.clone()),
        };
        self.inputs.keys.push(Input {
            root,
            child,
            text: text.clone(),
            style,
        });
        self.matched.is_some()
    }
}

impl ScreenInputs {
    pub(super) fn finish(
        mut self,
        built: &mut Vec<(usize, ProjectedIfc)>,
        fonts: &FontCollection,
    ) -> ScreenParagraphs {
        // Keep hits out of the large builder queue. Only misses go through
        // the shaper and can fail, in their original order.
        if !self.reused.is_empty() {
            if self.reused.len() > built.len() {
                std::mem::swap(built, &mut self.reused);
            }
            if !self.reused.is_empty() {
                built.append(&mut self.reused);
                built.sort_unstable_by_key(|(idx, _)| *idx);
            }
        }
        // A face may have changed after selection but before the paragraph
        // recorded its generations. Such a pass cannot seed the next one.
        if self.generations != fonts.generations() {
            return ScreenParagraphs::default();
        }
        // Text runs and anonymous cells can sit between consecutive ordinary
        // roots in the sorted output.
        let mut keys = self.keys.into_iter().peekable();
        let mut rows = Vec::with_capacity(keys.len());
        for (root, projected) in built {
            if let Some(input) = keys.next_if(|input| input.root == *root) {
                rows.push((input, projected.paragraph.clone()));
            }
        }
        ScreenParagraphs(rows)
    }
}
