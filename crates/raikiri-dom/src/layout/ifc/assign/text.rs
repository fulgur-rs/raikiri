//! Projection for a block or cell with a single text source.

use super::super::projection;
use super::{CascadeResult, DisplayValue, Document, IfcError, ProjectedBuilder, ProjectedIfc};
use super::{PseudoElem, ScreenPass, StyleNodeId, marker_is_enabled, text_makes_a_line};
use crate::node::{NodeData, TextContent};
use shodo::font::FontCollection;
use shodo::limits::Limits;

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
    ) -> Result<Option<ProjectedBuilder>, IfcError> {
        let Self { root, child, text } = self;
        // There are no boxes or generated content to make a line.
        if !text_makes_a_line(doc, cascade, child) {
            return Ok(None);
        }
        let (style, meta) = styles.text_block(doc, cascade, root, child, fonts)?;
        if let Some(pass) = screen
            && doc.nodes[root].display() == DisplayValue::Block
            && let Some(paragraph) = pass.reuse(root, child, text, style)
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
        let mut builder = projection::root_builder(style, limits);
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
}
