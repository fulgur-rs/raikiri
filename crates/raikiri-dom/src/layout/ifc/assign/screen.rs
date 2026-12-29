//! Select plain single-source blocks before allocating a paragraph builder.
//! The pass resolves the root style anew and only the shaped text is shared.

use super::super::projection;
use super::{CascadeResult, DisplayValue, Document, IfcError, ProjectedBuilder, ProjectedIfc};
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
            // The public map can carry first-line opacity even without
            // the contexts built by the cascade. Check it once per pass.
            || cascade.pseudo.keys().any(|&(_, pseudo)| pseudo == super::PseudoElem::FirstLine)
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
    // Only plain blocks with one visible text child can take this path.
    // The pass already excludes first letters, first lines and split text.
    pub(super) fn single_text<'a>(
        doc: &'a Document,
        cascade: &CascadeResult,
        root: usize,
    ) -> Option<(usize, &'a TextContent)> {
        let [child] = *doc.nodes[root].children.as_slice() else {
            return None;
        };
        let node = doc.get_node(child)?;
        let crate::node::NodeData::Text(data) = &node.data else {
            return None;
        };
        if doc.nodes[root].display() != DisplayValue::Block
            || !node.children.is_empty()
            || !node.is_in_document()
            || node.display() == DisplayValue::None
            || doc.is_white_space_beside_table_parts(child)
            || cascade.has_pseudo_style_on(raikiri_style::StyleNodeId::new(root as u64))
            || crate::generated_content::marker_is_enabled(cascade, root)
        {
            return None;
        }
        Some((child, &data.text_content))
    }

    // A hit supplies the whole paragraph, including its source. This
    // pass's line and wrapping metadata still come from the current style.
    pub(super) fn project(
        &mut self,
        doc: &Document,
        cascade: &CascadeResult,
        root: usize,
        (child, text): (usize, &TextContent),
        fonts: &FontCollection,
        limits: &shodo::limits::Limits,
    ) -> Result<Option<ProjectedBuilder>, IfcError> {
        let (style, meta) = projection::text_block(doc, cascade, root, child, fonts)?;
        if let Some(paragraph) = self.reuse(root, child, text, &style) {
            self.inputs.reused.push((
                root,
                ProjectedIfc {
                    paragraph,
                    meta,
                    block_intrinsics: None,
                    floated_letter: None,
                },
            ));
            return Ok(None);
        }
        let mut builder = projection::root_builder(&style, limits);
        builder.push_text(
            shodo::node::TextSource::Dom {
                node: shodo::node::NodeId(child as u64),
                offset: 0,
            },
            text.as_str(),
        );
        if let Some(error) = builder.error() {
            return Err(IfcError::Limit(error));
        }
        Ok(Some(ProjectedBuilder {
            paragraph: builder,
            meta,
            block_intrinsics: None,
            floated_letter: None,
        }))
    }

    fn reuse(
        &mut self,
        root: usize,
        child: usize,
        text: &TextContent,
        style: &ParagraphStyle,
    ) -> Option<Paragraph> {
        if has_negative_zero(&style.root) {
            return None;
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
            self.inputs.keys.push(key);
            return Some(paragraph);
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
