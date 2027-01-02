//! The walk over the laid-out tree that collects the sources of page
//! fragments: each box and text line of the document at its coordinates after
//! pagination, the paragraphs and list markers that own text, and the clips of
//! boxes placed more than once.

use super::column_projection::{ColumnProjection, InlineBounds, TextGroups};
use super::{
    BoxRect, CascadeResult, DisplayValue, Document, IfcTextLines, LayoutError, NodeId, NodeKind,
    OverflowClipSource, PageFragmentInsets, PageFragmentSource, PaintInsets, PaintRect,
    ParagraphCache, ParagraphProjection, PlacementOverflowClipSource, ProjectedTextRoot,
    ProjectionWork, finite_nonnegative,
};
use crate::fragment::LayoutFragment;
use crate::node::Node;
use crate::page_projection::records::TextRootClips;
use raikiri_traits::PaintClip;
use std::collections::{HashMap, HashSet, hash_map::Entry};
use std::sync::Arc;

/// What the walk collected: the sources of the page fragments in the order
/// they were met, the text roots, and the paragraphs it prepared on the way.
pub(super) struct WalkedSources {
    pub(super) nodes: Vec<PageFragmentSource>,
    pub(super) text_roots: Vec<ProjectedTextRoot>,
    pub(super) text_clips: TextRootClips,
    pub(super) placement_overflow_clips: Vec<PlacementOverflowClipSource>,
    pub(super) paragraph_cache: ParagraphCache,
    /// The nodes placed more than once, and everything below them.
    pub(super) repeated_placement_nodes: HashSet<usize>,
}

/// Walk the tree from the root element, in document order, and collect the
/// sources of the page fragments.
pub(super) fn walk_sources(
    document: &Document,
    cascade: &CascadeResult,
    body_id: usize,
    work: &mut ProjectionWork<'_, '_>,
) -> Result<WalkedSources, LayoutError> {
    let root = crate::layout::initial_containing_block::root_element(document).unwrap_or(body_id);
    let mut walk = SourceWalk {
        document,
        cascade,
        fragments: FragmentIndex::new(document),
        stack: vec![ProjectionVisit::root(root)],
        paragraphs: Paragraphs::default(),
        sources: Vec::new(),
        text_roots: Vec::new(),
        text_clips: TextRootClips::default(),
        placement_overflow_clips: Vec::new(),
    };
    while let Some(visit) = walk.stack.pop() {
        walk.visit(visit, work)?;
    }
    // The arena index is the stable NodeId projection used by
    // `raikiri_traits::Dom`; sorting by it reproduces fulgur's deterministic
    // BTreeMap iteration order whatever order the walk met the nodes in.
    walk.sources.sort_by_key(|source| source.node_id);
    Ok(WalkedSources {
        nodes: walk.sources,
        text_roots: walk.text_roots,
        text_clips: walk.text_clips,
        placement_overflow_clips: walk.placement_overflow_clips,
        paragraph_cache: walk.paragraphs.cache,
        repeated_placement_nodes: walk.fragments.repeated,
    })
}

/// A node the walk has yet to visit, and the space it is visited in.
struct ProjectionVisit {
    node: usize,
    /// Origin of the parent's space, which the node's own location is
    /// measured from.
    parent_origin: (f32, f32),
    /// The node is inside a subtree repeated on every page.
    repeat: bool,
    /// The layout fragment the node is visited through.
    fragment: Option<usize>,
    /// Origin of that fragment.
    fragment_origin: (f32, f32),
    /// The visit enters the node through its own fragment record, rather
    /// than reaching it from its parent.
    is_fragment_visit: bool,
    /// Intersection of the explicit clips of the fragments entered so far
    /// that cut what their boxes hold.
    fragment_clip: Option<PaintClip>,
    /// The clip of the node's own box: `fragment_clip`, or, for a visit
    /// through a fragment whose clip cuts only the box's own decorations,
    /// that clip inside the enclosing ones.
    box_clip: Option<PaintClip>,
    /// The nearest enclosing placement overflow clip, as an index into the
    /// clips the walk collects.
    overflow_chain: Option<usize>,
    /// The paragraph root and column that list the node among their children.
    paragraph_column: Option<(usize, usize)>,
    /// How far down the painter moves the node by the relative offsets that
    /// layout leaves to it, on the node's ancestors and, once the visit
    /// reaches the node, on the node itself.
    painted_shift: f32,
}

impl ProjectionVisit {
    /// The visit that starts the walk, at the origin of the page.
    fn root(node: usize) -> Self {
        Self {
            node,
            parent_origin: (0.0, 0.0),
            repeat: false,
            fragment: None,
            fragment_origin: (0.0, 0.0),
            is_fragment_visit: false,
            fragment_clip: None,
            box_clip: None,
            overflow_chain: None,
            paragraph_column: None,
            painted_shift: 0.0,
        }
    }
}

/// The layout fragments of a document, indexed the ways the walk looks them
/// up.
pub(super) struct FragmentIndex<'a> {
    fragments: &'a [LayoutFragment],
    /// Indices of the records that place a node, by the record they hang
    /// under.
    by_parent_and_node: HashMap<(Option<usize>, usize), Vec<usize>>,
    /// Every node that has a record.
    nodes: HashSet<usize>,
    /// The nodes placed more than once, and everything below them.
    pub(super) repeated: HashSet<usize>,
}

impl<'a> FragmentIndex<'a> {
    pub(super) fn new(document: &'a Document) -> Self {
        let fragments = document.layout_fragments();
        let mut by_parent_and_node = HashMap::<(Option<usize>, usize), Vec<usize>>::new();
        let mut nodes = HashSet::new();
        let mut counts = HashMap::<usize, usize>::new();
        for (index, fragment) in fragments.iter().enumerate() {
            by_parent_and_node
                .entry((fragment.parent, fragment.node_id))
                .or_default()
                .push(index);
            nodes.insert(fragment.node_id);
            *counts.entry(fragment.node_id).or_default() += 1;
        }
        let mut repeated = HashSet::new();
        let mut pending: Vec<usize> = counts
            .into_iter()
            .filter_map(|(node, count)| (count > 1).then_some(node))
            .collect();
        while let Some(node) = pending.pop() {
            if repeated.insert(node) {
                pending.extend(document.nodes[node].children.iter().copied());
            }
        }
        Self {
            fragments,
            by_parent_and_node,
            nodes,
            repeated,
        }
    }

    /// The records that place `node` under the record `parent`.
    pub(super) fn placements(&self, parent: Option<usize>, node: usize) -> &[usize] {
        self.by_parent_and_node
            .get(&(parent, node))
            .map_or(&[], Vec::as_slice)
    }
}

/// The clip of `fragment` once it is placed at `origin`, inside the fragments
/// clipped by `outer`.
pub(super) fn fragment_clip(
    fragment: &LayoutFragment,
    origin: (f32, f32),
    outer: Option<PaintClip>,
) -> Option<PaintClip> {
    fragment
        .fragmentainer_clip
        .map(|mut clip| {
            clip.rect.x += origin.0 - fragment.rect.x;
            clip.rect.y += origin.1 - fragment.rect.y;
            if let Some(parent) = outer {
                let intersect = |start: f32,
                                 size: f32,
                                 closed,
                                 other_start: f32,
                                 other_size: f32,
                                 other_closed| {
                    match (closed, other_closed) {
                        (false, _) => (other_start, other_size),
                        (_, false) => (start, size),
                        (true, true) => {
                            let low = f64::from(start.max(other_start));
                            let high = (f64::from(start) + f64::from(size))
                                .min(f64::from(other_start) + f64::from(other_size));
                            (low as f32, (high - low).max(0.0) as f32)
                        }
                    }
                };
                (clip.rect.x, clip.rect.width) = intersect(
                    clip.rect.x,
                    clip.rect.width,
                    clip.clip_x,
                    parent.rect.x,
                    parent.rect.width,
                    parent.clip_x,
                );
                (clip.rect.y, clip.rect.height) = intersect(
                    clip.rect.y,
                    clip.rect.height,
                    clip.clip_y,
                    parent.rect.y,
                    parent.rect.height,
                    parent.clip_y,
                );
                clip.clip_x |= parent.clip_x;
                clip.clip_y |= parent.clip_y;
            }
            clip
        })
        .or(outer)
}

/// The area `node` gives its page fragment: its table grid box, measured from
/// the origin of `area`, when it has one, else `area` itself.
pub(super) fn fragment_area(node: &Node, area: PaintRect) -> PaintRect {
    PaintRect::new(
        area.x + node.table_grid_box.map_or(0.0, |rect| rect.x),
        area.y + node.table_grid_box.map_or(0.0, |rect| rect.y),
        node.table_grid_box.map_or(area.width, |rect| rect.width),
        node.table_grid_box.map_or(area.height, |rect| rect.height),
    )
}

/// A node being visited, with the area it has where the walk reached it.
#[derive(Clone, Copy)]
struct PlacedBox<'n> {
    id: usize,
    node: &'n Node,
    area: PaintRect,
    is_repeat: bool,
}

struct SourceWalk<'a> {
    document: &'a Document,
    cascade: &'a CascadeResult,
    fragments: FragmentIndex<'a>,
    stack: Vec<ProjectionVisit>,
    paragraphs: Paragraphs,
    sources: Vec<PageFragmentSource>,
    text_roots: Vec<ProjectedTextRoot>,
    text_clips: TextRootClips,
    placement_overflow_clips: Vec<PlacementOverflowClipSource>,
}

// Most nodes emit at most one source. Try the node count only when it saves
// at least a quarter of the next doubled capacity. Smaller savings can still
// force an extra allocation for repeated boxes or inline pieces. If they
// exceed the estimate, resume growth at the next power of two.
fn push_source(
    sources: &mut Vec<PageFragmentSource>,
    node_count: usize,
    source: PageFragmentSource,
) {
    let len = sources.len();
    if len == sources.capacity() && len != 0 {
        let mut next = (len + 1).next_power_of_two();
        if node_count > len && node_count - len <= len / 2 {
            next = node_count;
        }
        sources.reserve_exact(next - len);
    }
    sources.push(source);
}

impl<'a> SourceWalk<'a> {
    fn visit(
        &mut self,
        mut visit: ProjectionVisit,
        work: &mut ProjectionWork<'_, '_>,
    ) -> Result<(), LayoutError> {
        let (document, cascade, fragments) =
            (self.document, self.cascade, self.fragments.fragments);
        work.check()?;
        let node_id = visit.node;
        if self.fragments.repeated.contains(&node_id) {
            work.charge(1)?;
        }
        let Some(node) = document.get_node(node_id).filter(|node| {
            node.is_in_document() && !node.is_unrendered_html_element() && !node.is_display_none()
        }) else {
            return Ok(());
        };
        let layout = node.layout;
        if !visit.is_fragment_visit
            && let Some(origin) = document.layout_origin_of(node_id)
        {
            let parent_origin = document
                .layout_parent_of(node_id)
                .and_then(|parent| document.layout_origin_of(parent));
            let parent_x = parent_origin.map_or(0.0, |parent| parent.x);
            let parent_y = parent_origin.map_or(0.0, |parent| parent.y);
            visit.parent_origin.0 += origin.x - parent_x - layout.location.x;
            visit.parent_origin.1 += origin.y - parent_y - layout.location.y;
        }
        if self.enter_fragments(&visit, node_id, (layout.location.x, layout.location.y)) {
            return Ok(());
        }
        visit.painted_shift += super::painter_relative_shift_y(document, cascade, node_id);
        let own_fragment = visit
            .fragment
            .filter(|_| visit.is_fragment_visit)
            .map(|index| &fragments[index]);
        // The box where the walk reached the node, before the lines of its
        // paragraph move it.
        let reached = PlacedBox {
            id: node_id,
            node,
            area: PaintRect::new(
                visit.parent_origin.0 + layout.location.x,
                visit.parent_origin.1 + layout.location.y,
                finite_nonnegative(own_fragment.map_or(layout.size.width, |f| f.rect.width)),
                finite_nonnegative(own_fragment.map_or(layout.size.height, |f| f.rect.height)),
            ),
            // A fixed-position subtree is painted in every committed page. The
            // existing layout pass already computes one viewport-relative box;
            // preserve that geometry and mark the records as complete repeats
            // instead of clipping them as in-flow content.
            is_repeat: visit.repeat
                || crate::layout::fixed::is_page_fixed(document, cascade, node_id),
        };
        let own_overflow_source = self.placement_overflow_source(&reached, visit.overflow_chain);
        let content_overflow_chain = own_overflow_source.or(visit.overflow_chain);
        if let Some(marker) = self.list_marker_root(&reached, &visit, own_fragment) {
            self.text_roots.push(marker);
        }
        self.enter_paragraph_roots(&reached, &visit, content_overflow_chain, work)?;
        // An inline element of an inline engine paragraph is where its pieces
        // are on the lines; its recorded location is relative to its nearest
        // inline ancestor and does not follow lines that pagination moved.
        let placed = PlacedBox {
            area: self
                .paragraphs
                .inline_element_area(document, node_id, node)
                .unwrap_or(reached.area),
            ..reached
        };
        self.push_sources(&placed, &visit, own_overflow_source);
        if node.kind() == NodeKind::Element {
            self.push_children(&placed, &visit, content_overflow_chain);
        }
        Ok(())
    }

    /// Replace the visit of a node that has layout fragment records with a
    /// visit through each of them, and tell whether the visit ended here.
    ///
    /// A nested column container has a placement record and a retained
    /// container root for the same source node. Enter that root before
    /// visiting the node's DOM children, whose records belong to it. A node
    /// reached from its parent that has records only under other fragments is
    /// not visited here at all.
    fn enter_fragments(
        &mut self,
        visit: &ProjectionVisit,
        node_id: usize,
        location: (f32, f32),
    ) -> bool {
        let indices = self.fragments.placements(visit.fragment, node_id);
        for &index in indices.iter().rev() {
            let fragment = &self.fragments.fragments[index];
            let origin =
                fragment.paint_origin(visit.parent_origin, location, visit.fragment_origin);
            // A clip that cuts only the box's own decorations leaves its
            // lines and the boxes it holds to the clips around it.
            let box_clip = fragment_clip(fragment, origin, visit.fragment_clip);
            let clips_content = fragment
                .fragmentainer_clip
                .is_none_or(|clip| clip.clips_content);
            self.stack.push(ProjectionVisit {
                node: node_id,
                parent_origin: (origin.0 - location.0, origin.1 - location.1),
                repeat: visit.repeat,
                fragment: Some(index),
                fragment_origin: origin,
                is_fragment_visit: true,
                fragment_clip: if clips_content {
                    box_clip
                } else {
                    visit.fragment_clip
                },
                box_clip,
                overflow_chain: visit.overflow_chain,
                paragraph_column: visit.paragraph_column,
                painted_shift: visit.painted_shift,
            });
        }
        !indices.is_empty() || (!visit.is_fragment_visit && self.fragments.nodes.contains(&node_id))
    }

    /// Record the overflow clip of a box that is placed more than once, and
    /// return its index among the clips.
    fn placement_overflow_source(
        &mut self,
        placed: &PlacedBox<'_>,
        parent: Option<usize>,
    ) -> Option<usize> {
        if !self.fragments.repeated.contains(&placed.id) {
            return None;
        }
        let border_box = fragment_area(placed.node, placed.area);
        let layout = placed.node.layout;
        let (border, padding) = (layout.border, layout.padding);
        let geometry = crate::paint_rules::overflow_clip_geometry(
            self.document,
            self.cascade,
            placed.id,
            border_box,
            PaintInsets::new(border.top, border.right, border.bottom, border.left),
            PaintInsets::new(padding.top, padding.right, padding.bottom, padding.left),
        )?;
        let index = self.placement_overflow_clips.len();
        self.placement_overflow_clips
            .push(PlacementOverflowClipSource {
                node: NodeId::new(placed.id as u64),
                parent,
                source: OverflowClipSource {
                    border_box,
                    geometry,
                    is_repeat: placed.is_repeat,
                },
            });
        Some(index)
    }

    /// The text root of the marker of a list item whose marker is not laid
    /// out inside its first paragraph.
    fn list_marker_root(
        &mut self,
        placed: &PlacedBox<'_>,
        visit: &ProjectionVisit,
        own_fragment: Option<&LayoutFragment>,
    ) -> Option<ProjectedTextRoot> {
        (placed.node.display() == DisplayValue::ListItem
            && !(crate::generated_content::inside_marker_in_flow(self.cascade, placed.id)
                && placed.node.is_ifc_root())
            && own_fragment.is_none_or(|fragment| fragment.fragment_index == 0))
        .then(|| ProjectedTextRoot {
            node: crate::generated_content::generated_node_id(
                placed.id,
                raikiri_style::PseudoElem::Marker,
            ),
            x: placed.area.x,
            y: placed.area.y,
            width: 0.0,
            lines_along_x: false,
            is_repeat: placed.is_repeat,
            fragmentainer: None,
            // The marker paints with the box of its item, inside any clip
            // that cuts only that box.
            fragment_clip: self.text_clips.store(visit.box_clip),
            overflow_chain: visit.overflow_chain,
            painted_shift: visit.painted_shift,
        })
    }

    /// Enter the paragraphs a node is the root of: the node itself, the
    /// anonymous table cells it owns, the items of its `::before` and
    /// `::after` when it is a flex or grid container, and the floats of the
    /// `::before` and `::after` of the inline elements in those paragraphs.
    fn enter_paragraph_roots(
        &mut self,
        placed: &PlacedBox<'_>,
        visit: &ProjectionVisit,
        overflow_chain: Option<usize>,
        work: &mut ProjectionWork<'_, '_>,
    ) -> Result<(), LayoutError> {
        let document = self.document;
        let first = placed
            .node
            .is_ifc_root()
            .then_some((placed.id, placed.node, (0.0, 0.0)));
        let mut roots = document
            .anonymous_table_cells(placed.id)
            .chain(document.generated_item_nodes(placed.id))
            .map(|(id, node)| (id, node, (0.0, 0.0)))
            .collect::<Vec<_>>();
        // The float of a `::before` or `::after` of an inline element is
        // placed in the paragraph of the element's root, against the root,
        // so it is entered with the root rather than with the element.
        let inline_floats = first
            .iter()
            .chain(&roots)
            .filter(|(_, node, _)| node.is_ifc_root())
            .flat_map(|(_, node, _)| document.generated_inline_float_nodes(node))
            .map(|(id, node)| (id, node, (0.0, 0.0)))
            .collect::<Vec<_>>();
        roots.extend(inline_floats);
        // The atomic box of an `inline-block` `::before` or `::after` sits in
        // the paragraph of its root, where its own paragraph is placed.
        let atomics = first
            .iter()
            .chain(&roots)
            .flat_map(|&(_, root, _)| {
                let offset = if std::ptr::eq(root, placed.node) {
                    (0.0, 0.0)
                } else {
                    (root.layout.location.x, root.layout.location.y)
                };
                document
                    .generated_atomic_nodes(root)
                    .map(move |(id, node)| (id, node, offset))
            })
            .collect::<Vec<_>>();
        for (root_id, root_node, (offset_x, offset_y)) in
            first.into_iter().chain(roots).chain(atomics)
        {
            let column = self.paragraph_column(root_node, visit);
            let root_layout = root_node.layout;
            // The box of a `::before` or `::after` fixed to the viewport is
            // painted in every page, as a fixed element is.
            let is_repeat = placed.is_repeat
                || crate::layout::fixed::is_generated_page_fixed(document, self.cascade, root_id);
            let (root_x, root_y) = if root_id == placed.id {
                (placed.area.x, placed.area.y)
            } else if let Some(offset) = document.out_of_flow_offset(placed.id, root_id) {
                (placed.area.x + offset.x, placed.area.y + offset.y)
            } else {
                (
                    placed.area.x + offset_x + root_layout.location.x,
                    placed.area.y + offset_y + root_layout.location.y,
                )
            };
            let origin = self
                .paragraphs
                .place_root(root_id, root_node, (root_x, root_y));
            if origin.0.is_finite() && origin.1.is_finite() {
                self.text_roots.push(ProjectedTextRoot {
                    node: root_id,
                    x: origin.0,
                    y: origin.1,
                    width: root_layout.content_box_width(),
                    lines_along_x: self.paragraphs.vertical.contains_key(&root_id),
                    is_repeat,
                    fragmentainer: column,
                    fragment_clip: self.text_clips.store(visit.fragment_clip),
                    overflow_chain,
                    painted_shift: visit.painted_shift,
                });
            }
            self.paragraphs.take_column(
                document,
                self.cascade,
                root_id,
                column,
                self.fragments.repeated.contains(&root_id),
                work,
            )?;
        }
        Ok(())
    }

    /// Add the sources of the page fragments a node gives: its box, or the
    /// pieces and lines it has in an inline-engine paragraph.
    fn push_sources(
        &mut self,
        placed: &PlacedBox<'_>,
        visit: &ProjectionVisit,
        own_overflow_source: Option<usize>,
    ) {
        let node = placed.node;
        if !gives_source(node, placed.area) {
            return;
        }
        let ifc_lines = self
            .paragraphs
            .take_text_lines(self.document, placed.id, node);
        let source = self.box_source(placed, visit, own_overflow_source);
        if let Some(groups) = ifc_lines {
            for (offset, start, column, owned) in groups.groups().into_iter().flatten() {
                let line = self.paragraphs.line_source(
                    &source,
                    (
                        *offset,
                        *start,
                        groups.column_override.unwrap_or(*column),
                        owned,
                    ),
                    (placed.area.x, placed.area.y),
                );
                push_source(&mut self.sources, self.document.node_count(), line);
            }
        } else if let Some((origin, pieces, column_override)) =
            self.paragraphs.pieces_of(self.document, placed.id, node)
        {
            for piece in pieces {
                let mut fragment = piece_source(
                    &source,
                    origin,
                    &piece.rect,
                    column_override.unwrap_or(piece.column),
                );
                fragment.inline_lines_y = piece
                    .lines_y
                    .map(|(top, bottom)| (origin.1 + top, origin.1 + bottom));
                push_source(&mut self.sources, self.document.node_count(), fragment);
            }
        } else {
            push_source(&mut self.sources, self.document.node_count(), source);
        }
    }

    /// The source of the page fragment of the box of a node.
    fn box_source(
        &self,
        placed: &PlacedBox<'_>,
        visit: &ProjectionVisit,
        own_overflow_source: Option<usize>,
    ) -> PageFragmentSource {
        let node = placed.node;
        let layout = node.layout;
        let area = fragment_area(node, placed.area);
        PageFragmentSource {
            node_id: NodeId::new(placed.id as u64),
            node_kind: node.kind(),
            is_img: node.tag_name() == Some("img"),
            abs_x: area.x,
            abs_y: area.y,
            width: area.width,
            height: area.height,
            content_insets: (node.kind() == NodeKind::Element
                && !self.paragraphs.fragmented_inline_nodes.contains(&placed.id))
            .then(|| {
                PageFragmentInsets::new(
                    layout.border.top + layout.padding.top,
                    layout.border.right + layout.padding.right,
                    layout.border.bottom + layout.padding.bottom,
                    layout.border.left + layout.padding.left,
                )
            }),
            inline_lines_y: None,
            line_metrics: (node.kind() == NodeKind::Text).then(Vec::new),
            lines_along_x: false,
            line_start_offset: 0,
            is_repeat: placed.is_repeat,
            fragmentainer: visit.fragment.map_or(0, |index| {
                self.fragments.fragments[index].fragmentainer as u32
            }),
            fragment_clip: visit.box_clip.map(Box::new),
            overflow_chain: visit.overflow_chain,
            own_overflow_source,
            painted_shift: visit.painted_shift,
        }
    }

    /// The column of the paragraph of `node` that this visit draws, when it
    /// went through a fragment that selects one.
    fn paragraph_column(&self, node: &Node, visit: &ProjectionVisit) -> Option<usize> {
        visit
            .fragment
            .and_then(|index| node.paragraph_column_of_fragment(&self.fragments.fragments[index]))
    }

    /// Queue the children of an element for a visit.
    fn push_children(
        &mut self,
        placed: &PlacedBox<'_>,
        visit: &ProjectionVisit,
        overflow_chain: Option<usize>,
    ) {
        let (node, node_id) = (placed.node, placed.id);
        let paragraph_column = if node.is_ifc_root() {
            self.paragraph_column(node, visit).and_then(|column| {
                self.paragraphs
                    .cache
                    .get(&node_id)
                    .filter(|prepared| {
                        prepared
                            .extras
                            .as_ref()
                            .is_some_and(|e| e.children.is_some())
                    })
                    .map(|_| (node_id, column))
            })
        } else {
            visit.paragraph_column
        };
        let children = paragraph_column.map_or(node.children.as_slice(), |(root, column)| {
            self.paragraphs.cache[&root]
                .extras
                .as_ref()
                .unwrap()
                .children
                .as_ref()
                .unwrap()
                .get(&(node_id, column))
                .map_or(&[], Vec::as_slice)
        });
        // The children of an inline element of an inline engine paragraph
        // are located from the paragraph's root, not from the element.
        let parent_origin = if self.document.contributes_layout_offset(node_id) {
            (placed.area.x, placed.area.y)
        } else {
            visit.parent_origin
        };
        for &child_id in children.iter().rev() {
            self.stack.push(ProjectionVisit {
                node: child_id,
                parent_origin,
                repeat: placed.is_repeat,
                fragment: visit.fragment,
                fragment_origin: visit.fragment_origin,
                is_fragment_visit: false,
                fragment_clip: visit.fragment_clip,
                box_clip: visit.fragment_clip,
                overflow_chain,
                paragraph_column,
                painted_shift: visit.painted_shift,
            });
        }
    }
}

/// Whether a node at `area` gives a page fragment: an element does, and text
/// does unless it is only whitespace, as long as the coordinates are finite.
pub(super) fn gives_source(node: &Node, area: PaintRect) -> bool {
    let renders = match node.kind() {
        NodeKind::Text => node
            .text_content()
            .is_some_and(|text| !text.trim().is_empty()),
        kind => kind == NodeKind::Element,
    };
    renders && area.x.is_finite() && area.y.is_finite()
}

/// The origin of the content box of a paragraph, and the pieces of an inline
/// element measured from it, each with the column it is in.
type InlinePieces<'p> = ((f32, f32), &'p [InlineBounds], Option<u32>);

/// The paragraphs of the inline engine the walk has entered: where each one
/// sits, and the pieces and lines it gives to the boxes and text below it.
#[derive(Default)]
pub(super) struct Paragraphs {
    /// The content-box origin of each root. Its text nodes have no layout of
    /// their own, and their lines are measured from here. A root is visited
    /// before its text.
    pub(super) origin: rustc_hash::FxHashMap<usize, (f32, f32)>,
    /// The content width of each root whose lines stack along x, and whether
    /// they stack from right to left.
    pub(super) vertical: HashMap<usize, (f32, bool)>,
    /// Each inline element's rectangle is the union of its pieces after
    /// pagination moves their lines.
    selected: rustc_hash::FxHashMap<usize, ActiveColumn>,
    fragmented_inline_nodes: HashSet<usize>,
    cache: ParagraphCache,
    owner_roots: rustc_hash::FxHashMap<usize, usize>,
}

impl Paragraphs {
    /// Record where the paragraph of `root_id` starts, given the origin of
    /// its border box, and which way its lines stack. Returns the origin of
    /// its content box.
    fn place_root(&mut self, root_id: usize, root: &Node, border_origin: (f32, f32)) -> (f32, f32) {
        let layout = root.layout;
        let origin = (
            border_origin.0 + layout.border.left + layout.padding.left,
            border_origin.1 + layout.border.top + layout.padding.top,
        );
        self.origin.insert(root_id, origin);
        if let Some(mode) = root.ifc_writing_mode()
            && mode.is_vertical()
        {
            self.vertical.insert(
                root_id,
                (
                    layout.content_box_width(),
                    matches!(
                        mode,
                        shodo::geometry::WritingMode::VerticalRl
                            | shodo::geometry::WritingMode::SidewaysRl
                    ),
                ),
            );
        }
        origin
    }

    /// Take the pieces and lines of the paragraph of `root_id` that `column`
    /// shows, preparing the paragraph the first time it is entered.
    fn take_column(
        &mut self,
        document: &Document,
        cascade: &CascadeResult,
        root_id: usize,
        column: Option<usize>,
        repeated: bool,
        work: &mut ProjectionWork<'_, '_>,
    ) -> Result<(), LayoutError> {
        if let Entry::Vacant(entry) = self.cache.entry(root_id) {
            let prepared = ParagraphProjection::prepare(
                document,
                cascade,
                root_id,
                column.unwrap_or(0),
                work,
            )?;
            self.owner_roots.extend(
                prepared
                    .combined
                    .owners
                    .keys()
                    .map(|&owner| (owner, root_id)),
            );
            entry.insert(prepared);
        }
        let selected = column_data(&self.cache[&root_id], column, repeated, work)?;
        self.fragmented_inline_nodes
            .extend(selected.data.fragmented.iter().copied());
        self.selected.insert(
            root_id,
            ActiveColumn {
                view: selected,
                single_consumed: false,
                consumed: HashSet::new(),
            },
        );
        Ok(())
    }

    /// Where the pieces of `node`, an inline element of an inline-engine
    /// paragraph, lie: the origin of the content box of the paragraph, and
    /// the pieces measured from it. `None` for any other node, and for an
    /// element of a paragraph the walk has not entered.
    fn pieces_of(
        &self,
        document: &Document,
        node_id: usize,
        node: &Node,
    ) -> Option<InlinePieces<'_>> {
        let root = (node.kind() == NodeKind::Element && node.in_ifc_subtree())
            .then(|| document.ifc_root_of(node_id))
            .flatten()?;
        let origin = *self.origin.get(&root)?;
        let selected = &self.selected.get(&root)?.view;
        let pieces = selected.data.bounds.get(&node_id);
        Some((
            origin,
            pieces.map_or(&[], Vec::as_slice),
            selected.column_override,
        ))
    }

    /// The area of an inline element of an inline-engine paragraph, from the
    /// first of its pieces.
    fn inline_element_area(
        &self,
        document: &Document,
        node_id: usize,
        node: &Node,
    ) -> Option<PaintRect> {
        let ((root_x, root_y), pieces, _) = self.pieces_of(document, node_id, node)?;
        let rect = &pieces.first()?.rect;
        Some(PaintRect::new(
            root_x + rect.x,
            root_y + rect.y,
            finite_nonnegative(rect.width),
            finite_nonnegative(rect.height),
        ))
    }

    /// Take the lines of a text node of an inline-engine paragraph. A text
    /// node of a paragraph that has no line of it gets none, and `None` is
    /// for text outside the inline engine.
    fn take_text_lines(
        &mut self,
        _document: &Document,
        node_id: usize,
        node: &Node,
    ) -> Option<TextGroupsView> {
        if node.kind() != NodeKind::Text {
            return None;
        }
        let root = *self.owner_roots.get(&node_id)?;
        if let Some(active) = self.selected.get_mut(&root)
            && active.view.data.owners.contains_key(&node_id)
        {
            let visible = if active.view.data.owners.len() == 1 {
                !std::mem::replace(&mut active.single_consumed, true)
            } else {
                active.consumed.insert(node_id)
            };
            return Some(TextGroupsView {
                data: Arc::clone(&active.view.data),
                owner: node_id,
                column_override: active.view.column_override,
                visible,
            });
        }
        let prepared = self.cache.get(&root)?;
        prepared
            .combined
            .owners
            .contains_key(&node_id)
            .then(|| TextGroupsView {
                data: Arc::clone(&prepared.combined),
                owner: node_id,
                column_override: None,
                visible: false,
            })
    }

    /// The source of the page fragment of a group of lines of a text node,
    /// from the source of the node's box. `fallback_origin` stands for the
    /// origin of the paragraph if the walk has not met it.
    pub(super) fn line_source(
        &self,
        source: &PageFragmentSource,
        (offset_x, start, column, owned): (f32, usize, u32, &IfcTextLines),
        fallback_origin: (f32, f32),
    ) -> PageFragmentSource {
        let (root_x, root_y) = self
            .origin
            .get(&owned.root)
            .copied()
            .unwrap_or(fallback_origin);
        let first_top = owned.lines.first().map_or(0.0, |line| line.top);
        let last_bottom = owned.lines.last().map_or(0.0, |line| line.bottom);
        let block_extent = finite_nonnegative(last_bottom - first_top);
        let inline_extent = finite_nonnegative(owned.width);
        // Lines are measured along the paragraph's block axis, from its
        // block-start content edge.
        let (abs_x, abs_y, width, height) = match self.vertical.get(&owned.root) {
            Some(&(content_width, true)) => (
                root_x + content_width - last_bottom,
                root_y + offset_x,
                block_extent,
                inline_extent,
            ),
            Some(_) => (
                root_x + first_top,
                root_y + offset_x,
                block_extent,
                inline_extent,
            ),
            None => (
                root_x + offset_x,
                root_y + first_top,
                inline_extent,
                block_extent,
            ),
        };
        PageFragmentSource {
            abs_x,
            abs_y,
            width,
            height,
            lines_along_x: self.vertical.contains_key(&owned.root),
            line_metrics: Some(
                owned
                    .lines
                    .iter()
                    .map(|line| (line.top - first_top, line.bottom - first_top))
                    .collect(),
            ),
            line_start_offset: start as u32,
            fragmentainer: column,
            ..source.clone()
        }
    }
}

/// The source of the page fragment of one piece of an inline element, from
/// the source of the element's box and the origin of its paragraph.
pub(super) fn piece_source(
    source: &PageFragmentSource,
    (root_x, root_y): (f32, f32),
    rect: &BoxRect,
    column: u32,
) -> PageFragmentSource {
    PageFragmentSource {
        abs_x: root_x + rect.x,
        abs_y: root_y + rect.y,
        width: finite_nonnegative(rect.width),
        height: finite_nonnegative(rect.height),
        fragmentainer: column,
        ..source.clone()
    }
}

/// The pieces and lines of a prepared paragraph that `column` shows. A
/// paragraph in columns shows those of its column; any other shows all of
/// them, numbered after the column it is in. Charges `work` for the records
/// it hands out again when `repeated`.
struct ColumnView {
    data: Arc<ColumnProjection>,
    column_override: Option<u32>,
}

struct ActiveColumn {
    view: ColumnView,
    single_consumed: bool,
    consumed: HashSet<usize>,
}

struct TextGroupsView {
    data: Arc<ColumnProjection>,
    owner: usize,
    column_override: Option<u32>,
    visible: bool,
}

impl TextGroupsView {
    fn groups(&self) -> Option<&TextGroups> {
        self.visible
            .then(|| self.data.owners.get(&self.owner))
            .flatten()
    }
}

fn column_data(
    prepared: &ParagraphProjection,
    column: Option<usize>,
    repeated: bool,
    work: &mut ProjectionWork<'_, '_>,
) -> Result<ColumnView, LayoutError> {
    let multi = prepared.extras.as_ref().filter(|e| e.multicol);
    if let Some(extra) = multi
        && let Some(column) = column
    {
        let data = extra.columns.get(&column).cloned().unwrap_or_default();
        work.charge(data.record_count)?;
        return Ok(ColumnView {
            data,
            column_override: None,
        });
    }
    if repeated {
        work.charge(prepared.combined.record_count)?;
    }
    Ok(ColumnView {
        data: Arc::clone(&prepared.combined),
        column_override: multi.is_none().then_some(column.unwrap_or(0) as u32),
    })
}

#[cfg(test)]
mod tests;
