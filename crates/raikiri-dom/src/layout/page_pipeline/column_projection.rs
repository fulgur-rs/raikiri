use super::{
    BoxRect, CascadeResult, Document, HashMap, LayoutError, PageLayoutControl, PositionedLines,
};
use crate::IfcTextLines;
use crate::node::MulticolTextFragment;
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

pub(crate) struct ProjectionWork<'a, 'b> {
    control: &'a PageLayoutControl<'b>,
    remaining: usize,
    limit: usize,
}

impl<'a, 'b> ProjectionWork<'a, 'b> {
    pub(crate) fn new(control: &'a PageLayoutControl<'b>, limit: usize) -> Self {
        Self {
            control,
            remaining: limit,
            limit,
        }
    }
    pub(crate) fn remaining(&self) -> usize {
        self.remaining
    }
    pub(crate) fn with_remaining(
        control: &'a PageLayoutControl<'b>,
        limit: usize,
        remaining: usize,
    ) -> Self {
        Self {
            control,
            limit,
            remaining,
        }
    }
    pub(crate) fn check(&self) -> Result<(), LayoutError> {
        self.control.check_aborted()
    }
    /// The number of pages the control allows, or `None` when it has no limit.
    pub(crate) fn page_limit(&self) -> Option<u32> {
        self.control.max_pages
    }
    pub(crate) fn page_available(&self, page_index: u32) -> Result<bool, LayoutError> {
        self.control.check_discovery_page_index(page_index)?;
        Ok(self
            .control
            .max_pages
            .is_none_or(|limit| page_index < limit))
    }
    pub(crate) fn charge(&mut self, amount: usize) -> Result<(), LayoutError> {
        self.check()?;
        self.remaining = self
            .remaining
            .checked_sub(amount)
            .ok_or(LayoutError::FragmentLimitExceeded { limit: self.limit })?;
        Ok(())
    }
}

pub(crate) type ParagraphCache = rustc_hash::FxHashMap<usize, ParagraphProjection>;
/// A line piece of a generated box, or of an inline element when the kind is
/// `None`, with its owner, line offset, the line's shift along the block axis
/// as a physical vector, and line top and height. A
/// piece of a block-level generated box gives its own top and height
/// instead, and whether it holds the block-start and block-end edges of
/// its box.
pub(crate) type PreparedGeneratedPiece = (
    usize,
    Option<crate::GeneratedKind>,
    crate::layout::InlineBoxPiece,
    (f32, f32),
    (f32, f32),
    f32,
    f32,
    Option<(bool, bool)>,
);

/// The kind of generated box a `::before` or `::after` id names.
fn generated_kind(node: usize) -> Option<(usize, crate::GeneratedKind)> {
    let (owner, pseudo) = crate::generated_content::generated_origin(node)?;
    Some((
        owner,
        match pseudo {
            raikiri_style::PseudoElem::Before => crate::GeneratedKind::Before,
            raikiri_style::PseudoElem::After => crate::GeneratedKind::After,
            raikiri_style::PseudoElem::FirstLetter => crate::GeneratedKind::FirstLetter,
            _ => return None,
        },
    ))
}

/// A content image with the top and height of its line, its line index, and
/// its rectangle from the root's content-box origin.
pub(crate) type PreparedContentImage = (f32, f32, usize, crate::PositionedContentImage);

pub(super) type TextGroup = (f32, usize, u32, IfcTextLines);

pub(super) struct InlineBounds {
    pub(super) rect: BoxRect,
    pub(super) column: u32,
    pub(super) lines_y: Option<(f32, f32)>,
}

#[derive(Default)]
pub(super) struct ColumnProjection {
    // A text owner can exist even if none of its lines were placed.
    // Promotion moves the owner into the map and clears this slot.
    single: Option<(usize, Option<TextGroup>)>,
    full: Option<Box<FullColumnProjection>>,
    pub(super) record_count: usize,
}

#[derive(Default)]
struct FullColumnProjection {
    bounds: HashMap<usize, Vec<InlineBounds>>,
    fragmented: HashSet<usize>,
    owners: HashMap<usize, Groups>,
}

// Most owners have just one group even in a paragraph with many spans.
#[derive(Default)]
enum Groups {
    #[default]
    Empty,
    One(TextGroup),
    Many(Vec<TextGroup>),
}

impl Groups {
    fn as_slice(&self) -> &[TextGroup] {
        match self {
            Self::Empty => &[],
            Self::One(group) => std::slice::from_ref(group),
            Self::Many(groups) => groups,
        }
    }

    fn last_mut(&mut self) -> Option<&mut TextGroup> {
        match self {
            Self::Empty => None,
            Self::One(group) => Some(group),
            Self::Many(groups) => groups.last_mut(),
        }
    }

    fn push(&mut self, group: TextGroup) {
        *self = match std::mem::take(self) {
            Self::Empty => Self::One(group),
            Self::One(first) => Self::Many(vec![first, group]),
            Self::Many(mut groups) => {
                groups.push(group);
                Self::Many(groups)
            }
        };
    }
}

impl ColumnProjection {
    fn full_mut(&mut self) -> &mut FullColumnProjection {
        self.full.get_or_insert_with(|| {
            let mut full = Box::<FullColumnProjection>::default();
            if let Some((owner, group)) = self.single.take() {
                full.owners
                    .insert(owner, group.map_or(Groups::Empty, Groups::One));
            }
            full
        })
    }

    fn register(&mut self, owner: usize) {
        if self.full.is_none() && self.single.get_or_insert((owner, None)).0 == owner {
            return;
        }
        self.full_mut().owners.entry(owner).or_default();
    }

    pub(super) fn owners(&self) -> impl Iterator<Item = usize> + '_ {
        self.single
            .iter()
            .map(|(id, _)| *id)
            .chain(self.full.iter().flat_map(|f| f.owners.keys().copied()))
    }

    pub(super) fn has_one_owner(&self) -> bool {
        self.single.is_some() || self.full.as_ref().is_some_and(|f| f.owners.len() == 1)
    }

    pub(super) fn groups(&self, id: usize) -> Option<&[TextGroup]> {
        if let Some((owner, group)) = &self.single {
            return (*owner == id).then_some(group.as_slice());
        }
        self.full.as_ref()?.owners.get(&id).map(Groups::as_slice)
    }

    pub(super) fn pieces(&self, id: usize) -> &[InlineBounds] {
        self.full
            .as_ref()
            .and_then(|f| f.bounds.get(&id))
            .map_or(&[], Vec::as_slice)
    }

    pub(super) fn fragmented(&self) -> impl Iterator<Item = usize> + '_ {
        self.full.iter().flat_map(|f| f.fragmented.iter().copied())
    }

    #[cfg(test)]
    pub(super) fn add_empty_bounds(&mut self, id: usize) {
        self.full_mut().bounds.insert(id, Vec::new());
    }
}

pub(crate) struct ParagraphProjection {
    pub(super) combined: Arc<ColumnProjection>,
    pub(super) extras: Option<Box<ParagraphExtras>>,
}

// Most paragraphs have neither column placements nor generated content.
pub(super) struct ParagraphExtras {
    pub(super) columns: HashMap<usize, Arc<ColumnProjection>>,
    pub(super) children: Option<HashMap<(usize, usize), Vec<usize>>>,
    pub(super) multicol: bool,
    generated: Vec<PreparedGeneratedPiece>,
    generated_columns: HashMap<usize, Vec<PreparedGeneratedPiece>>,
    markers: Vec<(f32, f32, crate::PositionedMarker)>,
    marker_columns: HashMap<usize, Vec<(f32, f32, crate::PositionedMarker)>>,
    content_images: Vec<PreparedContentImage>,
    content_image_columns: HashMap<usize, Vec<PreparedContentImage>>,
}

struct ParagraphProjectionBuilder {
    pub(super) combined: ColumnProjection,
    pub(super) columns: HashMap<usize, ColumnProjection>,
    pub(super) children: Option<HashMap<(usize, usize), Vec<usize>>>,
    pub(super) multicol: bool,
    generated: Vec<PreparedGeneratedPiece>,
    generated_columns: HashMap<usize, Vec<PreparedGeneratedPiece>>,
    markers: Vec<(f32, f32, crate::PositionedMarker)>,
    marker_columns: HashMap<usize, Vec<(f32, f32, crate::PositionedMarker)>>,
    content_images: Vec<PreparedContentImage>,
    content_image_columns: HashMap<usize, Vec<PreparedContentImage>>,
}

fn add_bounds(data: &mut ColumnProjection, node: usize, piece: InlineBounds, split: bool) {
    data.record_count += 1;
    let data = data.full_mut();
    let pieces = data.bounds.entry(node).or_default();
    if !pieces.is_empty() {
        data.fragmented.insert(node);
    }
    if split || pieces.is_empty() {
        pieces.push(piece);
    } else {
        let combined = &mut pieces[0];
        combined.lines_y = combined
            .lines_y
            .zip(piece.lines_y)
            .map(|((a, b), (c, d))| (a.min(c), b.max(d)));
        let rect = piece.rect;
        let bounds = &mut combined.rect;
        let x = bounds.x.min(rect.x);
        let y = bounds.y.min(rect.y);
        *bounds = BoxRect {
            x,
            y,
            width: (bounds.x + bounds.width).max(rect.x + rect.width) - x,
            height: (bounds.y + bounds.height).max(rect.y + rect.height) - y,
        };
    }
}

fn add_line(
    data: &mut ColumnProjection,
    owner: usize,
    owned: &IfcTextLines,
    source_index: usize,
    line: crate::IfcTextLine,
    x: f32,
    column: u32,
) {
    data.record_count += 1;
    let make_group = || {
        (
            x,
            source_index,
            column,
            IfcTextLines {
                root: owned.root,
                width: owned.width,
                lines: vec![line],
            },
        )
    };
    let append = |(previous_x, _, previous_column, previous): &mut TextGroup| {
        if *previous_x == x && *previous_column == column {
            previous.lines.push(line);
            true
        } else {
            false
        }
    };
    if data.full.is_none() {
        let (id, group) = data.single.get_or_insert((owner, None));
        if *id == owner {
            if group.is_none() {
                *group = Some(make_group());
                return;
            }
            if group.as_mut().is_some_and(append) {
                return;
            }
        }
    }
    let groups = data.full_mut().owners.entry(owner).or_default();
    if !groups.last_mut().is_some_and(append) {
        groups.push(make_group());
    }
}

impl ParagraphProjection {
    pub(crate) fn generated(&self, column: Option<usize>) -> &[PreparedGeneratedPiece] {
        let Some(extras) = &self.extras else {
            return &[];
        };
        if extras.multicol
            && let Some(column) = column
        {
            extras
                .generated_columns
                .get(&column)
                .map_or(&[], Vec::as_slice)
        } else {
            &extras.generated
        }
    }
    pub(crate) fn markers(&self, column: Option<usize>) -> &[(f32, f32, crate::PositionedMarker)] {
        let Some(extras) = &self.extras else {
            return &[];
        };
        if extras.multicol
            && let Some(column) = column
        {
            extras
                .marker_columns
                .get(&column)
                .map_or(&[], Vec::as_slice)
        } else {
            &extras.markers
        }
    }
    pub(crate) fn content_images(&self, column: Option<usize>) -> &[PreparedContentImage] {
        let Some(extras) = &self.extras else {
            return &[];
        };
        if extras.multicol
            && let Some(column) = column
        {
            extras
                .content_image_columns
                .get(&column)
                .map_or(&[], Vec::as_slice)
        } else {
            &extras.content_images
        }
    }

    pub(crate) fn prepare(
        document: &Document,
        cascade: &CascadeResult,
        root: usize,
        fallback_column: usize,
        work: &mut ProjectionWork<'_, '_>,
    ) -> Result<Self, LayoutError> {
        ParagraphProjectionBuilder::prepare(document, cascade, root, fallback_column, work)
            .map(ParagraphProjectionBuilder::finish)
    }
}

impl ParagraphProjectionBuilder {
    /// Record the lines of text of each owner of a paragraph where the
    /// paragraph places them, combined and, in columns, in each column.
    fn add_text_lines(
        &mut self,
        lines: &ParagraphLines<'_, '_>,
        document: &Document,
        root: usize,
        work: &mut ProjectionWork<'_, '_>,
    ) -> Result<(), LayoutError> {
        for (owner, owned) in document.ifc_text_lines_by_node(root) {
            work.check()?;
            if lines.multicol {
                work.charge(1)?;
            }
            self.combined.record_count += 1;
            self.combined.register(owner);
            for (index, raw) in owned.lines.iter().enumerate() {
                work.check()?;
                if lines.multicol {
                    work.charge(1)?;
                }
                let Some(PlacedLine { offset, shift, .. }) = lines.placement(raw.line) else {
                    continue;
                };
                let column = lines.columns.column(raw.line);
                let origin = lines.columns.origin(raw.line);
                let line = crate::IfcTextLine {
                    top: raw.top + offset.1 - shift,
                    bottom: raw.bottom + offset.1 - shift,
                    ..*raw
                };
                add_line(
                    &mut self.combined,
                    owner,
                    &owned,
                    index,
                    line,
                    offset.0,
                    column as u32,
                );
                if lines.multicol {
                    add_line(
                        self.columns.entry(column).or_default(),
                        owner,
                        &owned,
                        index,
                        crate::IfcTextLine {
                            top: line.top - origin,
                            bottom: line.bottom - origin,
                            ..line
                        },
                        0.0,
                        column as u32,
                    );
                }
            }
        }
        Ok(())
    }

    /// Record the images of the list markers of a paragraph, with the top and
    /// height of their line: from the content box of the paragraph, and from
    /// the start of their column.
    fn add_marker_images(
        &mut self,
        positioned: &PositionedLines<'_>,
        columns: &LineColumns,
        fit_leading: &impl Fn(usize) -> f32,
        work: &mut ProjectionWork<'_, '_>,
    ) -> Result<(), LayoutError> {
        for line in positioned.lines() {
            work.charge(
                line.runs
                    .len()
                    .saturating_add(line.markers.len())
                    .saturating_add(1),
            )?;
            let top = line.offset.1 + line.line.block_offset() - fit_leading(line.index);
            let height = crate::layout::ifc::outside_marker::fit_height(line.line);
            for marker in line.markers {
                let global = crate::PositionedMarker {
                    owner: marker.owner,
                    rect: raikiri_traits::PaintRect::new(
                        line.offset.0 + marker.rect.x,
                        line.offset.1 + marker.rect.y,
                        marker.rect.width,
                        marker.rect.height,
                    ),
                };
                let local = crate::PositionedMarker {
                    rect: raikiri_traits::PaintRect::new(
                        marker.rect.x,
                        global.rect.y - columns.origin(line.index),
                        global.rect.width,
                        global.rect.height,
                    ),
                    ..global
                };
                self.markers.push((top, height, global));
                self.marker_columns
                    .entry(columns.column(line.index))
                    .or_default()
                    .push((top - columns.origin(line.index), height, local));
            }
        }
        Ok(())
    }

    /// Record the content images of a paragraph, with the top and height of
    /// their line and the index of the line: from the content box of the
    /// paragraph, and from the start of their column.
    fn add_content_images(
        &mut self,
        positioned: &PositionedLines<'_>,
        columns: &LineColumns,
        fit_leading: &impl Fn(usize) -> f32,
        work: &mut ProjectionWork<'_, '_>,
    ) -> Result<(), LayoutError> {
        for line in positioned.lines() {
            work.charge(
                line.runs
                    .len()
                    .saturating_add(line.content_images.len())
                    .saturating_add(1),
            )?;
            let top = line.offset.1 + line.line.block_offset() - fit_leading(line.index);
            let height = crate::layout::ifc::outside_marker::fit_height(line.line);
            for image in line.content_images {
                let global = crate::PositionedContentImage {
                    rect: raikiri_traits::PaintRect::new(
                        line.offset.0 + image.rect.x,
                        line.offset.1 + image.rect.y,
                        image.rect.width,
                        image.rect.height,
                    ),
                    ..image
                };
                let local = crate::PositionedContentImage {
                    rect: raikiri_traits::PaintRect::new(
                        image.rect.x,
                        global.rect.y - columns.origin(line.index),
                        global.rect.width,
                        global.rect.height,
                    ),
                    ..global
                };
                self.content_images.push((top, height, line.index, global));
                self.content_image_columns
                    .entry(columns.column(line.index))
                    .or_default()
                    .push((top - columns.origin(line.index), height, line.index, local));
            }
        }
        Ok(())
    }
}

/// The children of each element of the paragraph `root` that has lines in
/// `columns`, by the element and the column: `(parent, column)` lists the
/// children of `parent` that have source edges in `column`. A child with
/// none of its own, such as an empty element, is kept in `first_column`.
pub(super) fn index_children(
    document: &Document,
    root: usize,
    columns: &HashMap<usize, ColumnProjection>,
    first_column: usize,
    work: &mut ProjectionWork<'_, '_>,
) -> Result<HashMap<(usize, usize), Vec<usize>>, LayoutError> {
    let mut membership = HashMap::<usize, BTreeSet<usize>>::new();
    for (&column, data) in columns {
        for source in data
            .owners()
            .chain(data.full.iter().flat_map(|f| f.bounds.keys().copied()))
        {
            for current in document
                .inclusive_ancestors(source)
                .take_while(|&current| current != root)
            {
                work.charge(1)?;
                if !membership.entry(current).or_default().insert(column) {
                    break;
                }
            }
        }
    }
    let mut children = HashMap::<(usize, usize), Vec<usize>>::new();
    let mut pending = vec![root];
    while let Some(parent) = pending.pop() {
        for &child in &document.nodes[parent].children {
            work.charge(1)?;
            let member_columns = membership
                .get(&child)
                .cloned()
                .unwrap_or_else(|| BTreeSet::from([first_column]));
            for column in member_columns {
                work.charge(1)?;
                children.entry((parent, column)).or_default().push(child);
            }
            pending.push(child);
        }
    }
    Ok(children)
}

/// Charge `work` for preparing the lines of `count` over the `ranges` of a
/// paragraph in columns, before anything is allocated for them. Ranges that
/// overlap are charged for each line again, so malformed ranges cannot amplify
/// the work.
pub(super) fn charge_column_ranges(
    ranges: Option<&[MulticolTextFragment]>,
    count: usize,
    work: &mut ProjectionWork<'_, '_>,
) -> Result<(), LayoutError> {
    if let Some(ranges) = ranges {
        let cost = ranges.iter().fold(count, |cost, range| {
            cost.saturating_add(
                range
                    .line_end
                    .min(count)
                    .saturating_sub(range.line_start.min(count)),
            )
        });
        work.charge(cost)?;
    }
    Ok(())
}

/// The column each line of a paragraph is in, and where that column starts.
pub(super) struct LineColumns {
    // No per-line storage is needed outside multicolumn layout.
    fallback: usize,
    /// The column (fragmentainer) of each line.
    column: Vec<usize>,
    /// The offset along the block axis at which the column of each line
    /// starts. Zero unless the column layout recorded where its fragments
    /// start.
    origin: Vec<f32>,
}

impl LineColumns {
    pub(super) fn column(&self, i: usize) -> usize {
        self.column.get(i).copied().unwrap_or(self.fallback)
    }
    pub(super) fn origin(&self, i: usize) -> f32 {
        self.origin.get(i).copied().unwrap_or(0.0)
    }

    /// The columns of `count` lines in the `ranges` a paragraph in columns is
    /// split into. A line that several ranges hold belongs to the first of
    /// them; a line that none holds, and every line of a paragraph that is
    /// not in columns, belongs to `fallback_column`.
    pub(super) fn new(
        ranges: Option<&[MulticolTextFragment]>,
        count: usize,
        fallback_column: usize,
        origins_recorded: bool,
    ) -> Self {
        let Some(ranges) = ranges else {
            return Self {
                fallback: fallback_column,
                column: Vec::new(),
                origin: Vec::new(),
            };
        };
        let mut line_columns = vec![fallback_column; count];
        let mut column_origins = vec![0.0; count];
        {
            let mut assigned = vec![false; count];
            for range in ranges {
                for index in range.line_start.min(count)..range.line_end.min(count) {
                    if !assigned[index] {
                        line_columns[index] = range.fragmentainer;
                        if origins_recorded {
                            column_origins[index] = range.y;
                        }
                        assigned[index] = true;
                    }
                }
            }
        }
        Self {
            fallback: fallback_column,
            column: line_columns,
            origin: column_origins,
        }
    }
}

/// The inline elements of the paragraph `root` that are listed by their line
/// pieces, and not as a whole.
pub(super) fn split_inline_elements(
    document: &Document,
    cascade: &CascadeResult,
    root: usize,
    node: &crate::Node,
    pieces: &[crate::layout::InlineBoxPiece],
) -> HashSet<usize> {
    // A translucent `::first-line` composites the first line apart from
    // the others, so the paint order lists the line pieces of the inline
    // elements on the first line and on later ones. An element on the
    // first line that the `::first-line` gives other values is listed by
    // its pieces too, so that the piece on the first line carries them.
    let mut split: HashSet<usize> =
        if crate::paint_rules::first_line_opacity_layer(document, root).is_some() {
            let first: HashSet<usize> = pieces
                .iter()
                .filter(|piece| piece.line == 0)
                .map(|piece| piece.node)
                .collect();
            pieces
                .iter()
                .filter(|piece| piece.line != 0 && first.contains(&piece.node))
                .map(|piece| piece.node)
                .collect()
        } else {
            HashSet::new()
        };
    split.extend(
        pieces
            .iter()
            .filter(|piece| {
                piece.line == 0
                    && crate::generated_content::generated_origin(piece.node).is_none()
                    && first_line_restyles(node, cascade, piece.node)
            })
            .map(|piece| piece.node),
    );
    split
}

/// What the passes of `prepare` read to place the lines of a paragraph.
struct ParagraphLines<'p, 'a> {
    node: &'p crate::Node,
    cascade: &'p CascadeResult,
    positioned: Option<&'p PositionedLines<'a>>,
    columns: &'p LineColumns,
    multicol: bool,
}

/// Where line `line` of a paragraph sits.
struct PlacedLine<'a> {
    /// The offset of the line from the content box of the paragraph.
    offset: (f32, f32),
    /// How far pagination moved the line down.
    shift: f32,
    line: &'a shodo::Line,
}

impl<'a> ParagraphLines<'_, 'a> {
    /// The place of line `index`, or `None` when the paragraph has no
    /// positioned line there.
    fn placement(&self, index: usize) -> Option<PlacedLine<'a>> {
        let positioned = self.positioned?;
        let line = positioned.all_lines().get(index)?;
        let offset = positioned.line_offset(index)?;
        let shift = positioned.shifts.get(index).copied().unwrap_or(0.0);
        Some(PlacedLine {
            offset,
            shift,
            line,
        })
    }
}

/// The visible block-level `::before` and `::after` boxes of the paragraph
/// `node`, as pieces to paint, and the ids of all its block-level generated
/// boxes. A block-level generated box paints its own box; its pieces on the
/// lines only hold its text.
fn generated_blocks(
    node: &crate::Node,
    cascade: &CascadeResult,
    work: &mut ProjectionWork<'_, '_>,
) -> Result<(Vec<PreparedGeneratedPiece>, HashSet<usize>), LayoutError> {
    let blocks = node.ifc_generated_block_pieces();
    let block_nodes: HashSet<usize> = blocks.iter().map(|block| block.node).collect();
    // Only `::before` and `::after` are laid out as blocks.
    let kinds = blocks
        .into_iter()
        .filter_map(|block| generated_kind(block.node).map(|kind| (block, kind)));
    let mut generated = Vec::new();
    for (block, (owner, kind)) in kinds {
        work.check()?;
        let visible = block.border_box.width > 0.0
            && block.border_box.height > 0.0
            && crate::generated_content::computed_for_id(cascade, block.node).is_some_and(
                |style| style.visibility == raikiri_style::property::Visibility::Visible,
            );
        if !visible {
            continue;
        }
        generated.push((
            owner,
            Some(kind),
            crate::layout::InlineBoxPiece {
                node: block.node,
                line: block.line,
                border_box: block.border_box,
                content_box: block.content_box,
                has_start_edge: true,
                has_end_edge: true,
                parent: None,
                source_container: None,
                source_owner: None,
            },
            (0.0, block.shift),
            (0.0, block.shift),
            block.border_box.y - block.shift,
            block.border_box.height,
            Some((block.has_block_start_edge, block.has_block_end_edge)),
        ));
    }
    Ok((generated, block_nodes))
}

/// The owner and kind of generated box that `piece` is painted as, when it is
/// painted apart from the text of its line: a visible piece of a `::before`,
/// `::after` or `::first-letter` box that is not block-level, or of an
/// element of `split`. The kind is `None` for an element.
fn painted_apart(
    lines: &ParagraphLines<'_, '_>,
    piece: &crate::layout::InlineBoxPiece,
    split: &HashSet<usize>,
    block_nodes: &HashSet<usize>,
) -> Option<(usize, Option<crate::GeneratedKind>)> {
    let (owner, kind) = generated_kind(piece.node)
        .map(|(owner, kind)| (owner, Some(kind)))
        .or_else(|| {
            (crate::generated_content::generated_origin(piece.node).is_none()
                && split.contains(&piece.node))
            .then_some((piece.node, None))
        })?;
    (!block_nodes.contains(&piece.node)
        && piece.border_box.width > 0.0
        && piece.border_box.height > 0.0
        && generated_piece_style(
            lines.node,
            lines.cascade,
            piece.node,
            piece.source_container,
            piece.source_owner,
            piece.line,
        )
        .is_some_and(|style| style.visibility == raikiri_style::property::Visibility::Visible))
    .then_some((owner, kind))
}

impl ParagraphProjectionBuilder {
    /// Record the line pieces of the inline elements of a paragraph: the
    /// bounds of each element, combined and in each column, and the pieces
    /// painted apart from their text.
    fn add_inline_pieces(
        &mut self,
        lines: &ParagraphLines<'_, '_>,
        pieces: Vec<crate::layout::InlineBoxPiece>,
        split: &HashSet<usize>,
        block_nodes: &HashSet<usize>,
        fit_leading: &impl Fn(usize) -> f32,
        work: &mut ProjectionWork<'_, '_>,
    ) -> Result<(), LayoutError> {
        for piece in pieces {
            work.check()?;
            if lines.multicol {
                work.charge(1)?;
            }
            let Some(PlacedLine {
                offset,
                shift,
                line,
            }) = lines.placement(piece.line)
            else {
                continue;
            };
            let column = lines.columns.column(piece.line);
            let origin = lines.columns.origin(piece.line);
            // The piece and the line offset both carry the line's shift along
            // the block axis, which runs across the page in a vertical
            // paragraph.
            let (shift_x, shift_y) = lines.positioned.map_or((0.0, shift), |positioned| {
                crate::layout::ifc::positioned_runs::block_shift(positioned.writing_mode, shift)
            });
            if let Some((owner, kind)) = painted_apart(lines, &piece, split, block_nodes) {
                let data = (
                    owner,
                    kind,
                    piece,
                    offset,
                    (shift_x, shift_y),
                    line.block_offset() - fit_leading(piece.line),
                    crate::layout::ifc::outside_marker::fit_height(line),
                    None,
                );
                self.generated.push(data);
                self.generated_columns.entry(column).or_default().push((
                    owner,
                    data.1,
                    piece,
                    (0.0, offset.1 - origin),
                    data.4,
                    data.5,
                    data.6,
                    data.7,
                ));
            }
            let rect = BoxRect {
                x: piece.border_box.x + offset.0 - shift_x,
                y: piece.border_box.y + offset.1 - shift_y,
                ..piece.border_box
            };
            // A font box can extend beyond the lines that own it.
            let lines_y = lines.positioned.and_then(|positioned| {
                let top = offset.1 + line.block_offset() - fit_leading(piece.line);
                let height = crate::layout::ifc::outside_marker::fit_height(line);
                (positioned.writing_mode == shodo::geometry::WritingMode::HorizontalTb
                    && height > 0.0)
                    .then_some((top, top + height))
            });
            add_bounds(
                &mut self.combined,
                piece.node,
                InlineBounds {
                    rect,
                    column: column as u32,
                    lines_y,
                },
                lines.multicol,
            );
            if lines.multicol {
                let rect = BoxRect {
                    x: piece.border_box.x,
                    y: rect.y - origin,
                    ..rect
                };
                add_bounds(
                    self.columns.entry(column).or_default(),
                    piece.node,
                    InlineBounds {
                        rect,
                        column: column as u32,
                        lines_y: lines_y.map(|(top, bottom)| (top - origin, bottom - origin)),
                    },
                    true,
                );
            }
        }
        Ok(())
    }
}

/// Whether the `::first-line` around the inline element `element` of the
/// paragraph `root` gives it a color or font size other than its own, which
/// are the inherited values that change how its box paints (`currentColor`
/// and lengths in `em`), so that its box on the first line is painted with
/// other values than its box on later lines.
pub(crate) fn first_line_restyles(
    root: &crate::Node,
    cascade: &CascadeResult,
    element: usize,
) -> bool {
    root.ifc_first_line_element_style(element)
        .is_some_and(|style| {
            crate::generated_content::computed_for_id(cascade, element)
                .is_some_and(|own| style.color != own.color || style.font_size != own.font_size)
        })
}

/// The style of a generated inline box piece on paragraph line `line`: the
/// retained style of a typographic pseudo-element such as `::first-letter`,
/// which depends on the text it wraps; on the first line, the values the
/// `::first-line` around the box gives it; or else the pseudo-element's
/// computed style.
pub(crate) fn generated_piece_style<'a>(
    root: &'a crate::Node,
    cascade: &'a CascadeResult,
    node: usize,
    source_container: Option<usize>,
    source_owner: Option<usize>,
    line: usize,
) -> Option<&'a raikiri_style::ComputedValues> {
    root.ifc_typographic_fragment(node, source_container, source_owner)
        .map(|(style, _)| style)
        .or_else(|| {
            root.ifc_first_line_element_style(node)
                .filter(|_| line == 0)
        })
        .or_else(|| crate::generated_content::computed_for_id(cascade, node))
}

impl ParagraphProjectionBuilder {
    pub(crate) fn prepare(
        document: &Document,
        cascade: &CascadeResult,
        root: usize,
        fallback_column: usize,
        work: &mut ProjectionWork<'_, '_>,
    ) -> Result<Self, LayoutError> {
        let node = document
            .ifc_layout_node(root)
            .expect("projected roots retain their paragraph");
        let ranges = node.ifc_multicol_fragments();
        let multicol = ranges.is_some();
        let count = node.ifc_lines().map_or(0, |lines| lines.len());
        charge_column_ranges(ranges, count, work)?;
        work.check()?;
        let positioned = PositionedLines::new(document, cascade, root, None);
        let origins_recorded = node
            .ifc
            .as_ref()
            .is_some_and(|root| root.multicol_fragment_origins_recorded);
        let columns = LineColumns::new(ranges, count, fallback_column, origins_recorded);
        let mut result = Self {
            combined: ColumnProjection::default(),
            columns: HashMap::new(),
            children: None,
            multicol,
            generated: Vec::new(),
            generated_columns: HashMap::new(),
            markers: Vec::new(),
            marker_columns: HashMap::new(),
            content_images: Vec::new(),
            content_image_columns: HashMap::new(),
        };
        let pieces = node.ifc_inline_boxes().unwrap_or_default();
        let split = split_inline_elements(document, cascade, root, node, &pieces);
        let (generated, block_nodes) = generated_blocks(node, cascade, work)?;
        result.generated = generated;
        let lines = ParagraphLines {
            node,
            cascade,
            positioned: positioned.as_ref(),
            columns: &columns,
            multicol,
        };
        let fit_leading =
            |index| crate::layout::ifc::outside_marker::fit_leading(document, root, index);
        result.add_inline_pieces(&lines, pieces, &split, &block_nodes, &fit_leading, work)?;
        result.add_text_lines(&lines, document, root, work)?;
        if crate::generated_content::inside_marker_in_flow(cascade, root)
            && document.list_marker_image(root).is_some()
            && let Some(positioned) = &positioned
        {
            result.add_marker_images(positioned, &columns, &fit_leading, work)?;
        }
        if node
            .ifc
            .as_ref()
            .is_some_and(|ifc| !ifc.generated_atomics.is_empty())
            && let Some(positioned) = &positioned
        {
            result.add_content_images(positioned, &columns, &fit_leading, work)?;
        }
        // Pure inline paragraphs have no independent block/atomic subtrees.
        // Index their source edges by actual column ownership once, retaining
        // unowned empty elements in the first placement only. Atomic subtrees
        // keep the existing traversal and remain bounded by the work cap.
        if multicol && node.ifc_boxes().is_empty() {
            let first_column = ranges
                .and_then(|ranges| ranges.first())
                .map_or(fallback_column, |range| range.fragmentainer);
            result.children = Some(index_children(
                document,
                root,
                &result.columns,
                first_column,
                work,
            )?);
        }
        Ok(result)
    }
    fn finish(self) -> ParagraphProjection {
        let extras = (self.multicol
            || !self.generated.is_empty()
            || !self.markers.is_empty()
            || !self.content_images.is_empty())
        .then(|| {
            Box::new(ParagraphExtras {
                columns: self
                    .columns
                    .into_iter()
                    .map(|(column, data)| (column, Arc::new(data)))
                    .collect(),
                children: self.children,
                multicol: self.multicol,
                generated: self.generated,
                generated_columns: self.generated_columns,
                markers: self.markers,
                marker_columns: self.marker_columns,
                content_images: self.content_images,
                content_image_columns: self.content_image_columns,
            })
        });
        ParagraphProjection {
            combined: Arc::new(self.combined),
            extras,
        }
    }
}

#[cfg(test)]
mod tests;
