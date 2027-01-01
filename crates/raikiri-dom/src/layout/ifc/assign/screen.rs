//! Reuse shaping when the original screen paragraph inputs still match.
//! Line options, breaks and positions stay per pass.

use super::{CascadeResult, DisplayValue, Document, ProjectedIfc};
use crate::node::TextContent;
use shodo::Paragraph;
use shodo::font::FontCollection;
use shodo::style::{InlineStyle, LineHeight, ParagraphStyle, TabSize, VerticalAlign};
use std::sync::Arc;

#[cfg(test)]
mod tests;

struct Text(usize, TextContent);

impl PartialEq for Text {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0 && self.1.as_str() == other.1.as_str()
    }
}

#[derive(PartialEq)]
enum Source {
    Single(Text),
    Inline(Vec<Item>),
}

#[derive(PartialEq)]
enum Item {
    Text(Text),
    Open {
        node: usize,
        children: usize,
        style: Arc<InlineStyle>,
    },
}

struct Input {
    root: usize,
    source: Source,
    style: Arc<ParagraphStyle>,
}

pub(in crate::layout::ifc) struct InlineSources<'a> {
    pass: &'a mut ScreenPass,
    entered: usize,
    keep_styles: usize,
}

impl Drop for InlineSources<'_> {
    fn drop(&mut self) {
        // Skipping even the last node can invalidate the whole paragraph.
        // Return the scratch space and any uncommitted style slots.
        self.pass.scratch.clear();
        self.pass.inline_styles.truncate(self.keep_styles);
    }
}

impl InlineSources<'_> {
    pub(in crate::layout::ifc) fn enter(&mut self) -> bool {
        // Stop collecting at the first skipped node. Bound the extra
        // preorder walk kept for a paragraph even on long inline chains.
        if self.entered != self.pass.scratch.len() || self.entered == 64 {
            return false;
        }
        self.entered += 1;
        true
    }

    pub(in crate::layout::ifc) fn text(&mut self, node: usize, text: &TextContent) {
        self.pass.scratch.push(Item::Text(Text(node, text.clone())));
    }
}

#[derive(Default)]
pub(crate) struct ScreenParagraphs(Vec<(Input, Paragraph)>);

pub(crate) struct ScreenPass {
    last_single: Option<usize>,
    inline_styles: Vec<Arc<InlineStyle>>,
    scratch: Vec<Item>,
    inline_roots: Vec<Arc<ParagraphStyle>>,
    previous: std::iter::Peekable<std::vec::IntoIter<(Input, Paragraph)>>,
    pub(super) inputs: ScreenInputs,
    pub(super) inline_match: Option<Paragraph>,
}

pub(super) struct ScreenInputs {
    generations: (u64, Option<u64>),
    keys: Vec<Input>,
    pub(super) reused: Vec<(usize, ProjectedIfc)>,
}

impl ScreenParagraphs {
    pub(super) fn begin(&mut self, fonts: &FontCollection, eligible: bool) -> Option<ScreenPass> {
        let rows = std::mem::take(&mut self.0);
        if !eligible {
            return None;
        }
        Some(ScreenPass {
            inline_styles: Vec::new(),
            scratch: Vec::new(),
            inline_roots: Vec::new(),
            inline_match: None,
            last_single: None,
            inputs: ScreenInputs {
                generations: fonts.generations(),
                keys: Vec::with_capacity(rows.len()),
                reused: Vec::new(),
            },
            previous: rows.into_iter().peekable(),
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

fn shared_style<T: PartialEq + Clone>(
    styles: &mut Vec<Arc<T>>,
    value: std::borrow::Cow<'_, T>,
) -> Option<Arc<T>> {
    if let Some(found) = styles.iter().find(|s| s.as_ref() == value.as_ref()) {
        return Some(found.clone());
    }
    if styles.len() == 8 {
        return None;
    }
    let style = Arc::new(value.into_owned());
    styles.push(style.clone());
    Some(style)
}

// Count variable-size inputs projected into each style. A large inherited
// value should not survive just for a possible hit on the next pass.
fn small_style(style: &InlineStyle) -> bool {
    let bytes = size_of_val(style.font_families.as_slice())
        + size_of_val(style.font_variations.as_slice())
        + size_of_val(style.font_features.as_slice())
        + style.lang.as_ref().map_or(0, String::len)
        + style.hyphenate_character.as_ref().map_or(0, String::len);
    bytes <= 4096
        && style
            .font_families
            .iter()
            .map(|family| match family {
                shodo::style::FontFamily::Named(name) => name.len(),
                shodo::style::FontFamily::Generic(_) => 0,
            })
            .sum::<usize>()
            <= 4096 - bytes
}

impl ScreenPass {
    pub(in crate::layout::ifc) fn inline_sources(
        &mut self,
        doc: &Document,
        cascade: &CascadeResult,
        root: usize,
        style: &ParagraphStyle,
    ) -> Option<InlineSources<'_>> {
        let node = &doc.nodes[root];
        if node.display() != DisplayValue::Block
            || matches!(node.children.as_slice(), [only] if matches!(doc.nodes[*only].data, crate::node::NodeData::Text(_)))
            || cascade.has_pseudo_style_on(raikiri_style::StyleNodeId::new(root as u64))
            || crate::generated_content::marker_is_enabled(cascade, root)
            || has_negative_zero(&style.root)
            || style.first_line.is_some()
            || !small_style(&style.root)
        {
            return None;
        }
        Some(InlineSources {
            entered: 0,
            keep_styles: self.inline_styles.len(),
            pass: self,
        })
    }
}

impl InlineSources<'_> {
    pub(in crate::layout::ifc) fn open(
        &mut self,
        node: usize,
        children: usize,
        style: InlineStyle,
        edges: shodo::node::InlineEdges,
        percents: shodo::node::InlineEdgePercents,
    ) {
        let zero = [
            edges.margin,
            edges.padding,
            edges.border,
            percents.margin,
            percents.padding,
        ]
        .into_iter()
        .all(|s| {
            [s.inline_start, s.inline_end, s.block_start, s.block_end]
                .into_iter()
                .all(|v| v.to_bits() == 0)
        });
        if !zero || has_negative_zero(&style) || !small_style(&style) {
            return;
        }
        let Some(style) =
            shared_style(&mut self.pass.inline_styles, std::borrow::Cow::Owned(style))
        else {
            return;
        };
        self.pass.scratch.push(Item::Open {
            node,
            children,
            style,
        });
    }

    // Each accepted entry is either one text push or one inline box.
    // The child counts in preorder also specify every close position.
    // Any other kind of entry leaves an outstanding visit.
    pub(in crate::layout::ifc) fn finish(mut self, root: usize, style: &ParagraphStyle) {
        let pass = &mut *self.pass;
        let len = pass.scratch.len();
        if len == 0 || self.entered != len {
            return;
        }
        let Some(style) = shared_style(&mut pass.inline_roots, std::borrow::Cow::Borrowed(style))
        else {
            return;
        };
        self.keep_styles = pass.inline_styles.len();
        // Even on a hit, keep this pass's shared styles. Reusing the old
        // references could pin a separate set for each earlier edit.
        let mut items = if let Some((key, paragraph)) = pass.take_previous(root)
            && let Source::Inline(mut items) = key.source
            && items.len() == len
        {
            if items == pass.scratch && *key.style == *style && !paragraph.font_is_stale() {
                pass.inline_match = Some(paragraph);
            }
            items.clear();
            items
        } else {
            Vec::with_capacity(len)
        };
        items.append(&mut pass.scratch);
        pass.inputs.keys.push(Input {
            root,
            source: Source::Inline(items),
            style,
        });
    }
}

impl ScreenPass {
    // Both walks visit elements in increasing node order, even after
    // insertions, moves and removals. A root has at most one previous key.
    fn take_previous(&mut self, root: usize) -> Option<(Input, Paragraph)> {
        while self.previous.next_if(|(key, _)| key.root < root).is_some() {}
        self.previous.next_if(|(key, _)| key.root == root)
    }

    pub(super) fn reuse(
        &mut self,
        root: usize,
        child: usize,
        text: &TextContent,
        style: &ParagraphStyle,
    ) -> Option<Paragraph> {
        if has_negative_zero(&style.root) {
            return None;
        }
        // An inline paragraph between two single-text roots must not
        // interrupt sharing of a large inherited style.
        let last = self.last_single.replace(self.inputs.keys.len());
        if let Some((key, paragraph)) = self.take_previous(root)
            && let Source::Single(Text(node, data)) = &key.source
            && *node == child
            && *key.style == *style
            && data.as_str() == text.as_str()
            && !paragraph.font_is_stale()
        {
            self.inputs.keys.push(key);
            return Some(paragraph);
        }
        let style = match last.map(|i| &self.inputs.keys[i]) {
            Some(last) if *last.style == *style => last.style.clone(),
            _ => Arc::new(style.clone()),
        };
        self.inputs.keys.push(Input {
            root,
            source: Source::Single(Text(child, text.clone())),
            style,
        });
        None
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
