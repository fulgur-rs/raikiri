//! Projection for a block or cell with a single text source.

use super::super::projection;
use super::{CascadeResult, DisplayValue, Document, IfcError, ProjectedBuilder, ProjectedIfc};
use super::{PseudoElem, ScreenPass, StyleNodeId, marker_is_enabled, text_makes_a_line};
use crate::node::{NodeData, TextContent};
use shodo::font::FontCollection;
use shodo::limits::{LimitExceeded, LimitKind, Limits};
use shodo::node::TextSource;
use shodo::{LayoutContext, ParagraphBuilder, PreparedStyle};
use std::sync::Arc;

// Keep the large general builder out of the per-root slot. Plain text
// borrows just its UTF-8 slice until the shaping workers have joined.
pub(super) enum Input<'a> {
    Text {
        style: Arc<PreparedStyle>,
        source: TextSource,
        text: &'a str,
    },
    Builder(Box<ParagraphBuilder>),
}

pub(super) type Pending<'a> = projection::Projected<Input<'a>, ParagraphBuilder>;

impl From<ProjectedBuilder> for Pending<'_> {
    fn from(builder: ProjectedBuilder) -> Self {
        Self {
            paragraph: Input::Builder(Box::new(builder.paragraph)),
            meta: builder.meta,
            block_intrinsics: builder.block_intrinsics,
            floated_letter: builder.floated_letter,
        }
    }
}

impl Pending<'_> {
    pub(super) fn build(
        self,
        cx: &mut LayoutContext,
        fonts: &FontCollection,
    ) -> Result<ProjectedIfc, IfcError> {
        match self.paragraph {
            Input::Text {
                style,
                source,
                text,
            } => {
                let paragraph = style
                    .build(source, text, cx, fonts)
                    .map_err(IfcError::Limit)?;
                Ok(ProjectedIfc {
                    paragraph,
                    meta: self.meta,
                    block_intrinsics: None,
                    floated_letter: None,
                })
            }
            Input::Builder(builder) => ProjectedBuilder {
                paragraph: *builder,
                meta: self.meta,
                block_intrinsics: self.block_intrinsics,
                floated_letter: self.floated_letter,
            }
            .build(cx, fonts),
        }
    }
}

// PreparedStyle checks these limits at build time. Report them during
// collection, as push_text does, before any paragraph can fail to shape.
fn check_text(limits: &Limits, bytes: usize) -> Result<(), IfcError> {
    let capacity = u64::from(u32::MAX);
    let limit = limits.max_text_bytes.unwrap_or(capacity).min(capacity);
    if bytes as u64 > limit {
        return Err(IfcError::Limit(LimitExceeded {
            kind: LimitKind::TextBytes,
            limit,
            actual: bytes as u64,
        }));
    }
    if limits.max_items == Some(0) {
        return Err(IfcError::Limit(LimitExceeded {
            kind: LimitKind::Items,
            limit: 0,
            actual: 1,
        }));
    }
    Ok(())
}

// First lines and first letters can cross block boundaries. The public
// pseudo map can also carry first-line opacity without a cascade context.
pub(super) fn can_project(cascade: &CascadeResult) -> bool {
    !cascade.has_first_letter_styles()
        && !cascade.has_first_line_styles()
        && !cascade
            .pseudo
            .keys()
            .any(|&(_, pseudo)| pseudo == PseudoElem::FirstLine)
}

pub(super) struct SingleText<'a> {
    root: usize,
    child: usize,
    text: &'a TextContent,
}

impl<'a> SingleText<'a> {
    pub(super) fn find(doc: &'a Document, cascade: &CascadeResult, root: usize) -> Option<Self> {
        let [child] = *doc.nodes[root].children.as_slice() else {
            return None;
        };
        let node = doc.get_node(child)?;
        let NodeData::Text(data) = &node.data else {
            return None;
        };
        if !matches!(
            doc.nodes[root].display(),
            DisplayValue::Block | DisplayValue::TableCell
        ) || !node.children.is_empty()
            || !node.is_in_document()
            || node.display() == DisplayValue::None
            || doc.continuation_break.is_some_and(|(id, _)| id == child)
            || doc.is_white_space_beside_table_parts(child)
            || cascade.has_pseudo_style_on(StyleNodeId::new(root as u64))
            || marker_is_enabled(cascade, root)
        {
            return None;
        }
        Some(Self {
            root,
            child,
            text: &data.text_content,
        })
    }

    pub(super) fn project(
        self,
        doc: &Document,
        cascade: &CascadeResult,
        fonts: &FontCollection,
        limits: &Limits,
        styles: &mut projection::TextStyles,
        screen: Option<&mut ScreenPass>,
    ) -> Result<Option<Pending<'a>>, IfcError> {
        let Self { root, child, text } = self;
        // There are no boxes or generated content to make a line.
        if !text_makes_a_line(doc, cascade, child) {
            return Ok(None);
        }
        let (style, meta) = styles.text_block(doc, cascade, root, child, fonts)?;
        if let Some(pass) = screen
            && doc.nodes[root].display() == DisplayValue::Block
            && let Some(paragraph) = pass.reuse(root, child, text, &style.paragraph)
        {
            pass.inputs.reused.push((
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
        #[cfg(test)]
        crate::layout::test_support::IFC_PREPARED_INPUTS.with(|count| count.set(count.get() + 1));
        let style = style.prepare(limits)?;
        check_text(limits, text.len())?;
        Ok(Some(Pending {
            paragraph: Input::Text {
                style,
                source: TextSource::Dom {
                    node: shodo::node::NodeId(child as u64),
                    offset: 0,
                },
                text: text.as_str(),
            },
            meta,
            block_intrinsics: None,
            floated_letter: None,
        }))
    }
}
