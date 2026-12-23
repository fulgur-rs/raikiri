//! Composite the complete paint of a translucent inline element or
//! typographic pseudo as one opacity group.

use crate::walk::InlineProgression;
use anyrender::{PaintScene, Scene};
use kurbo::{Affine, Rect};
use peniko::Mix;
use raikiri_dom::{BoxRect, Document, InlineBoxPiece, Node, NodeKind};
use raikiri_style::PseudoElem;
use raikiri_style::property::{DisplayValue, PositionValue, ZIndexValue};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[derive(Clone, Copy)]
pub(crate) struct BackgroundSlice {
    pub(crate) outer: raikiri_dom::BoxRect,
    pub(crate) content: raikiri_dom::BoxRect,
}

/// `progression` gives the axis and inline start of an element's fragments.
pub(super) fn background_slices(
    pieces: &[InlineBoxPiece],
    progression: impl Fn(usize) -> InlineProgression,
) -> Vec<Option<BackgroundSlice>> {
    let mut groups = HashMap::<usize, Vec<usize>>::new();
    for (index, piece) in pieces.iter().enumerate() {
        groups.entry(piece.node).or_default().push(index);
    }
    let mut slices = vec![None; pieces.len()];
    for (&node, indices) in groups.iter_mut() {
        if indices.len() < 2 {
            continue;
        }
        // Join the boxes line after line along the inline axis, each line's
        // in visual order, excluding their owners' margins (CSS
        // Fragmentation 3 §5.4 `box-decoration-break: slice`). The first
        // line's fragment sits at the inline start of the joined box, so a
        // box that starts at the high end of the axis joins later lines
        // before it. Keep each fragment's own size across the axis and move
        // the virtual composite origin so its slice aligns with the
        // fragment's physical position.
        let progression = progression(node);
        let span = |index: usize, rect: fn(&InlineBoxPiece) -> BoxRect| {
            progression.span(rect(&pieces[index]))
        };
        indices.sort_by(|&a, &b| {
            let lines = pieces[a].line.cmp(&pieces[b].line);
            if progression.reversed {
                lines.reverse()
            } else {
                lines
            }
            .then(
                span(a, |piece| piece.border_box)
                    .0
                    .total_cmp(&span(b, |piece| piece.border_box).0),
            )
        });
        let first = indices[0];
        let last = *indices.last().expect("nonempty pseudo fragment group");
        let low =
            span(first, |piece| piece.content_box).0 - span(first, |piece| piece.border_box).0;
        let (last_start, last_size) = span(last, |piece| piece.border_box);
        let (last_content_start, last_content_size) = span(last, |piece| piece.content_box);
        let high = last_start + last_size - last_content_start - last_content_size;
        let size = indices
            .iter()
            .map(|&index| span(index, |piece| piece.border_box).1)
            .sum::<f32>();
        let mut offset = 0.0;
        for &index in indices.iter() {
            let piece = &pieces[index];
            let (start, own) = progression.span(piece.border_box);
            let outer = progression.with_span(piece.border_box, (start - offset, size));
            let content =
                progression.with_span(piece.content_box, (start - offset + low, size - low - high));
            slices[index] = Some(BackgroundSlice { outer, content });
            offset += own;
        }
    }
    slices
}

struct Group {
    scene: Scene,
    /// The group's opacity, when it composites in a layer of its own.
    opacity: Option<f32>,
    /// The transform of an atomic `::before` or `::after`, about its box on
    /// its line in page space.
    transform: Option<Affine>,
    level: i32,
    parent: Option<usize>,
    children: Vec<Child>,
    /// The element or typographic box whose paint the group composites.
    owner: usize,
    /// The owner's own boxes on every line, painted below the rest of the
    /// group and the groups with negative stack levels nested in it.
    boxes: Scene,
}

impl Group {
    /// An empty group as `spec` describes it.
    fn of(spec: &GroupSpec) -> Self {
        Self {
            scene: Scene::new(),
            opacity: spec.opacity,
            transform: None,
            level: spec.level,
            parent: spec.parent,
            children: Vec::new(),
            owner: spec.owner,
            boxes: Scene::new(),
        }
    }
}

/// What a paragraph's pieces say about one of its groups, apart from the
/// paint that goes into it.
struct GroupSpec {
    /// The group's opacity, when it composites in a layer of its own.
    opacity: Option<f32>,
    level: i32,
    parent: Option<usize>,
    /// The element or typographic box whose paint the group composites.
    owner: usize,
}

/// A composited group or box placed in its parent's paint: the parent
/// command it precedes, its stack level, its order among the others at the
/// same place and level, and its commands. Group `i` has order `2 * (i + 1)`,
/// so a box can take the odd order between two groups.
type Child = (usize, i32, usize, Scene);

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
struct FragmentKey {
    node: usize,
    owner: Option<usize>,
}

impl FragmentKey {
    fn parent(self, node: usize) -> Self {
        Self { node, ..self }
    }
}

/// The paragraph whose groups are painted.
#[derive(Clone, Copy)]
pub(crate) struct Paragraph<'a> {
    pub(crate) document: &'a Document,
    pub(crate) cascade: &'a raikiri_style::CascadeResult,
    pub(crate) root_id: usize,
}

/// What the pieces of a paragraph say about the groups their fragments form.
struct PieceFacts {
    /// The typographic box around each fragment, if any.
    parents: HashMap<FragmentKey, Option<FragmentKey>>,
    /// The opacity of the layer each translucent fragment composites in.
    opacities: HashMap<FragmentKey, f32>,
    /// The keys that form a group without an opacity: an atomic
    /// pseudo-element with a transform, or one positioned below the
    /// paragraph's blocks.
    grouped: HashSet<FragmentKey>,
}

impl PieceFacts {
    /// Reads the facts off the `pieces` of the paragraph `paragraph`, whose
    /// lines are in `root`.
    fn of(paragraph: Paragraph<'_>, root: &Node, pieces: &[InlineBoxPiece]) -> Self {
        let cascade = paragraph.cascade;
        let mut facts = Self {
            parents: HashMap::new(),
            opacities: HashMap::new(),
            grouped: HashSet::new(),
        };
        for piece in pieces {
            let key = FragmentKey {
                node: piece.node,
                owner: piece.source_owner,
            };
            facts.parents.entry(key).or_insert_with(|| {
                root.ifc_typographic_parent(piece.node)
                    .map(|id| key.parent(id))
                    // The outermost first letter taken from `::before` or
                    // `::after` text is inside that pseudo-element's box.
                    .or_else(|| {
                        piece
                            .source_owner
                            .filter(|&owner| {
                                owner != piece.node
                                    && raikiri_dom::generated_content::generated_origin(owner)
                                        .is_some()
                            })
                            .map(|owner| key.parent(owner))
                    })
            });
            let retained = root
                .ifc_typographic_fragment(piece.node, piece.source_container, piece.source_owner)
                .map(|(cv, _)| cv);
            if let Some(opacity) =
                raikiri_dom::paint_rules::letter_opacity_layer(cascade, piece.node, retained)
            {
                facts.opacities.insert(key, opacity);
            }
            if raikiri_dom::paint_rules::pseudo_transform(cascade, piece.node).is_some()
                || raikiri_dom::paint_rules::negative_pseudo_group(
                    paragraph.document,
                    cascade,
                    paragraph.root_id,
                    piece.node,
                )
                || raikiri_dom::paint_rules::pseudo_stacking_group(
                    paragraph.document,
                    cascade,
                    paragraph.root_id,
                    piece.node,
                )
                || raikiri_dom::paint_rules::first_line_stacking_group(
                    paragraph.document,
                    cascade,
                    paragraph.root_id,
                    piece.node,
                )
            {
                facts.grouped.insert(key);
            }
        }
        facts
    }
}

/// The groups that the pieces of a paragraph form, and the group around each
/// of its fragments: what the pieces fix whichever of the paragraph's lines
/// are painted, so that every fragmentainer of a paragraph can paint into
/// groups made from one shape.
#[derive(Default)]
pub(super) struct GroupShape {
    groups: Vec<GroupSpec>,
    nearest_groups: HashMap<FragmentKey, Option<usize>>,
    piece_groups: HashMap<FragmentKey, Option<usize>>,
    /// The innermost group of a translucent inline element around each
    /// element of the paragraph, the element included.
    element_groups: HashMap<usize, Option<usize>>,
}

impl GroupShape {
    /// The shape of the groups that the `pieces` of `paragraph`, whose lines
    /// are in `root`, form.
    ///
    /// A non-atomic inline element with an opacity below one composites its
    /// fragments on the paragraph's lines as one group, as does one
    /// positioned below the paragraph's blocks, and so do the
    /// `::before`, `::after` and `::first-letter` boxes (CSS Color 4 §3.3).
    /// An atomic `::before` or `::after` with a transform is a group too,
    /// turned as a whole (CSS Transforms 1 §6), and so is one positioned
    /// below the paragraph's blocks. The groups nest as their boxes do.
    pub(super) fn of(paragraph: Paragraph<'_>, root: &Node, pieces: &[InlineBoxPiece]) -> Rc<Self> {
        let mut shape = Self::default();
        let facts = PieceFacts::of(paragraph, root, pieces);
        shape.allocate_groups(paragraph, pieces, &facts);
        shape.index_piece_groups(pieces);
        Rc::new(shape)
    }

    /// Allocates the groups of the fragments of `pieces`, and finds the
    /// innermost group around each of them.
    fn allocate_groups(
        &mut self,
        paragraph: Paragraph<'_>,
        pieces: &[InlineBoxPiece],
        facts: &PieceFacts,
    ) {
        let cascade = paragraph.cascade;
        let mut by_box = HashMap::new();
        // Resolve parents before children. Equal opacities share a group only
        // when their enclosing fragment groups also agree.
        // Allocate groups in fragment paint order so overlapping owner groups
        // with equal insertion positions do not depend on hash iteration.
        for piece in pieces {
            let key = FragmentKey {
                node: piece.node,
                owner: piece.source_owner,
            };
            let mut path = Vec::new();
            let mut next = key;
            let mut group = loop {
                if let Some(&group) = self.nearest_groups.get(&next) {
                    break group;
                }
                #[cfg(test)]
                PARENT_GROUP_VISITS.with(|visits| visits.set(visits.get() + 1));
                self.nearest_groups.insert(next, None);
                path.push(next);
                match facts.parents.get(&next).copied().flatten() {
                    Some(parent) => next = parent,
                    // The outermost typographic box is inside the inline
                    // elements around it.
                    None => {
                        break enclosing_element(paragraph.document, next)
                            .and_then(|element| element_group_in(self, paragraph, element));
                    }
                }
            };
            for key in path.into_iter().rev() {
                let opacity = facts.opacities.get(&key).copied();
                if opacity.is_some() || facts.grouped.contains(&key) {
                    let index = *by_box
                        .entry((key.node, opacity.map(f32::to_bits), group))
                        .or_insert_with(|| {
                            let index = self.groups.len();
                            self.groups.push(GroupSpec {
                                opacity,
                                level: raikiri_dom::paint_rules::pseudo_stack_level(
                                    cascade, key.node,
                                ),
                                parent: group,
                                owner: key.node,
                            });
                            index
                        });
                    group = Some(index);
                }
                self.nearest_groups.insert(key, group);
            }
        }
    }

    /// Finds the innermost group around each piece of `pieces`, once the
    /// groups of their fragments are allocated: that of its own fragment, or
    /// else that of the nearest piece around it.
    fn index_piece_groups(&mut self, pieces: &[InlineBoxPiece]) {
        let piece_parents: HashMap<_, _> = pieces
            .iter()
            .map(|piece| {
                let key = FragmentKey {
                    node: piece.node,
                    owner: piece.source_owner,
                };
                (key, piece.parent.map(|id| key.parent(id)))
            })
            .collect();
        self.piece_groups.extend(
            self.nearest_groups
                .iter()
                .filter_map(|(&key, &group)| group.map(|group| (key, Some(group)))),
        );
        for &key in piece_parents.keys() {
            cached_group(key, &piece_parents, &mut self.piece_groups);
        }
    }
}

/// Where the groups of the inline elements of a paragraph are recorded: in
/// its shape while that is made, and in the paint that has the shape after.
trait ElementGroups {
    /// The innermost group around the element `id`, once it is known.
    fn known(&self, id: usize) -> Option<Option<usize>>;
    /// Adds a group, and returns its index.
    fn push(&mut self, spec: GroupSpec) -> usize;
    /// Records the innermost group around the element `id`.
    fn record(&mut self, id: usize, group: Option<usize>);
}

impl ElementGroups for GroupShape {
    fn known(&self, id: usize) -> Option<Option<usize>> {
        self.element_groups.get(&id).copied()
    }

    fn push(&mut self, spec: GroupSpec) -> usize {
        self.groups.push(spec);
        self.groups.len() - 1
    }

    fn record(&mut self, id: usize, group: Option<usize>) {
        self.element_groups.insert(id, group);
    }
}

impl ElementGroups for TypographicPaint {
    fn known(&self, id: usize) -> Option<Option<usize>> {
        self.later_element_groups
            .get(&id)
            .or_else(|| self.shape.element_groups.get(&id))
            .copied()
    }

    fn push(&mut self, spec: GroupSpec) -> usize {
        self.groups.push(Group::of(&spec));
        self.groups.len() - 1
    }

    fn record(&mut self, id: usize, group: Option<usize>) {
        self.later_element_groups.insert(id, group);
    }
}

/// The innermost group of a translucent inline element of `paragraph`
/// around `id`, an element or generated box, `id` included, or of one
/// positioned below the paragraph's blocks (see
/// [`raikiri_dom::paint_rules::negative_inline_group`]), or of one
/// positioned with a stack level of its own (see
/// [`raikiri_dom::paint_rules::inline_stacking_group`]). The walk up
/// stops at the paragraph root and at any box that is not an inline
/// element. Elements with `display: contents` form no group.
fn element_group_in(
    groups: &mut impl ElementGroups,
    paragraph: Paragraph<'_>,
    id: usize,
) -> Option<usize> {
    let start =
        raikiri_dom::generated_content::generated_origin(id).map_or(id, |(element, _)| element);
    let mut path = Vec::new();
    let mut group = None;
    for (id, opacity) in inline_ancestors(paragraph, start) {
        if let Some(cached) = groups.known(id) {
            group = cached;
            break;
        }
        path.push((id, opacity));
    }
    // Allocate the outer groups first, in the order their elements are
    // first painted.
    for (id, opacity) in path.into_iter().rev() {
        if forms_group(paragraph, id, opacity) {
            group = Some(groups.push(GroupSpec {
                opacity,
                level: element_stack_level(paragraph.cascade, id),
                parent: group,
                owner: id,
            }));
        }
        groups.record(id, group);
    }
    group
}

/// Whether inline element `id` of `paragraph`, of group opacity `opacity`,
/// composites its paint as a group of its own.
fn forms_group(paragraph: Paragraph<'_>, id: usize, opacity: Option<f32>) -> bool {
    let (document, cascade, root) = (paragraph.document, paragraph.cascade, paragraph.root_id);
    opacity.is_some()
        || raikiri_dom::paint_rules::negative_inline_group(document, cascade, root, id)
        || raikiri_dom::paint_rules::inline_stacking_group(document, cascade, root, id)
        || raikiri_dom::paint_rules::first_line_stacking_group(document, cascade, root, id)
}

/// Whether `id`, a box laid out beside the lines of `paragraph`, is inside
/// the group of an inline element: a translucent one or one that is a
/// stacking context, inside which it paints.
pub(crate) fn box_in_inline_group(paragraph: Paragraph<'_>, id: usize) -> bool {
    box_parent(paragraph.document, id).is_some_and(|parent| {
        inline_ancestors(paragraph, parent).any(|(id, opacity)| forms_group(paragraph, id, opacity))
    })
}

pub(super) struct TypographicPaint {
    normal: Scene,
    /// Whether this is the paint of a translucent `::first-line`, which
    /// composites the first line as a group.
    first_line_group: bool,
    /// The background of that `::first-line` box: the group's own, below
    /// everything inside it, the groups with negative stack levels included.
    first_line_box: Scene,
    /// Boxes laid out beside the lines outside every group, placed in
    /// `normal` like groups.
    root_children: Vec<Child>,
    /// In-flow blocks inside the paragraph's inline content, in the order
    /// they were placed.
    blocks: Vec<Scene>,
    groups: Vec<Group>,
    shape: Rc<GroupShape>,
    /// The innermost group of a translucent inline element around each
    /// element that the shape does not know, the element included.
    later_element_groups: HashMap<usize, Option<usize>>,
    /// The clip around the line being painted, and the scenes it has been
    /// opened in so far.
    line_clip: Option<(Rect, Vec<Target>)>,
}

/// A scene of [`TypographicPaint`] that a line paints into.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Normal,
    FirstLineBox,
    Group(usize),
    GroupBoxes(usize),
}

impl TypographicPaint {
    /// The paint of the groups of `pieces`, as [`GroupShape::of`] shapes them.
    #[cfg(test)]
    pub(super) fn new(paragraph: Paragraph<'_>, root: &Node, pieces: &[InlineBoxPiece]) -> Self {
        Self::on(&GroupShape::of(paragraph, root, pieces))
    }

    /// An empty paint with the groups of `shape`.
    pub(super) fn on(shape: &Rc<GroupShape>) -> Self {
        Self {
            normal: Scene::new(),
            first_line_group: false,
            first_line_box: Scene::new(),
            root_children: Vec::new(),
            blocks: Vec::new(),
            groups: shape.groups.iter().map(Group::of).collect(),
            shape: Rc::clone(shape),
            later_element_groups: HashMap::new(),
            line_clip: None,
        }
    }

    /// Make this the paint of a translucent `::first-line`'s group.
    pub(super) fn into_first_line_group(mut self) -> Self {
        self.first_line_group = true;
        self
    }

    /// The scene the background of the `::first-line` around the first line
    /// paints into. The box of a translucent one is a stacking context, so its
    /// background paints below what is inside it; any other is inline content
    /// of the paragraph's own paint.
    pub(super) fn first_line_box_target(&mut self) -> &mut Scene {
        if self.first_line_group {
            self.scene(Target::FirstLineBox)
        } else {
            self.scene(Target::Normal)
        }
    }

    /// The innermost group of a translucent inline element of `paragraph`
    /// around `id`; see [`element_group_in`].
    pub(super) fn element_group(&mut self, paragraph: Paragraph<'_>, id: usize) -> Option<usize> {
        element_group_in(self, paragraph, id)
    }

    pub(super) fn nearest(&self, id: usize, owner: usize) -> Option<usize> {
        self.shape
            .nearest_groups
            .get(&FragmentKey {
                node: id,
                owner: Some(owner),
            })
            // The text of a `::before` or `::after` box is its own.
            .or_else(|| {
                (id == owner)
                    .then(|| {
                        self.shape.nearest_groups.get(&FragmentKey {
                            node: id,
                            owner: None,
                        })
                    })
                    .flatten()
            })
            .copied()
            .flatten()
    }

    pub(super) fn piece_group(&self, piece: &InlineBoxPiece) -> Option<usize> {
        self.shape
            .piece_groups
            .get(&FragmentKey {
                node: piece.node,
                owner: piece.source_owner,
            })
            .copied()
            .flatten()
    }

    /// The scene the box of `piece` paints into: its own group's boxes when
    /// it is that group's owner, else the rest of `group`.
    pub(super) fn box_target(
        &mut self,
        group: Option<usize>,
        piece: &InlineBoxPiece,
    ) -> &mut Scene {
        match group {
            Some(index) if self.groups[index].owner == piece.node => {
                self.scene(Target::GroupBoxes(index))
            }
            _ => self.target(group),
        }
    }

    /// Turn the group that `piece` owns, if any, by `transform`, in page
    /// space. An atomic box has one piece, so the last one set holds.
    pub(super) fn turn(&mut self, group: Option<usize>, piece: &InlineBoxPiece, transform: Affine) {
        if let Some(index) = group
            && self.groups[index].owner == piece.node
        {
            self.groups[index].transform = Some(transform);
        }
    }

    /// Place the paint of a box laid out beside the lines, such as an atomic
    /// inline, in `group`. A box that is not positioned is part of the
    /// group's inline content: it paints after the paint drawn so far, below
    /// the groups nested in it (CSS 2.1 Appendix E steps 7 and 8). A
    /// positioned box paints at its stack level `level` among those groups,
    /// after the first `groups_before` groups, those that come before it in
    /// tree order.
    pub(super) fn add_box(
        &mut self,
        group: Option<usize>,
        positioned: Option<(i32, usize)>,
        content: Scene,
    ) {
        let Some((level, groups_before)) = positioned else {
            self.target(group).append_scene(content, Affine::IDENTITY);
            return;
        };
        // Like a group, a box with a negative level goes below the rest of
        // its parent's paint, and any other box after all of it, including
        // the boxes that are not positioned placed after this one.
        let insertion = if level < 0 { 0 } else { usize::MAX };
        let child = (insertion, level, 2 * groups_before + 1, content);
        match group {
            Some(index) => self.groups[index].children.push(child),
            None => self.root_children.push(child),
        }
    }

    /// Place the paint of an in-flow block inside the paragraph's inline
    /// content: above the groups and boxes with negative stack levels
    /// outside every group, below the rest of the paragraph's paint (CSS 2.1
    /// Appendix E steps 3, 4 and 7). Blocks keep the order they are placed
    /// in.
    pub(super) fn add_block(&mut self, content: Scene) {
        self.blocks.push(content);
    }

    /// Whether the paragraph composites any group.
    pub(super) fn has_groups(&self) -> bool {
        !self.groups.is_empty()
    }

    /// How many groups have an owner for which `before` holds.
    pub(super) fn groups_before(&self, before: impl Fn(usize) -> bool) -> usize {
        self.groups
            .iter()
            .filter(|group| before(group.owner))
            .count()
    }

    pub(super) fn target(&mut self, group: Option<usize>) -> &mut Scene {
        self.scene(group.map_or(Target::Normal, Target::Group))
    }

    /// Clip what the next line paints to `clip`, until
    /// [`Self::end_line_clip`].
    pub(super) fn begin_line_clip(&mut self, clip: Rect) {
        self.line_clip = Some((clip, Vec::new()));
    }

    /// Close the clip of [`Self::begin_line_clip`] in every scene the line
    /// painted into.
    pub(super) fn end_line_clip(&mut self) {
        if let Some((_, opened)) = self.line_clip.take() {
            for target in opened {
                self.raw_scene(target).pop_layer();
            }
        }
    }

    /// The scene `target`, with the clip of the current line opened in it.
    fn scene(&mut self, target: Target) -> &mut Scene {
        if let Some((clip, opened)) = self.line_clip.as_mut()
            && !opened.contains(&target)
        {
            opened.push(target);
            let clip = *clip;
            // A turned group's scene is composited under its transform and
            // those of the groups around it; undo them so that the clip
            // stays on the paragraph's line.
            let transform = match target {
                // A group turned by a singular transform paints nothing.
                Target::Group(index) | Target::GroupBoxes(index) => {
                    self.group_transform(index).inverse()
                }
                Target::Normal | Target::FirstLineBox => Affine::IDENTITY,
            };
            self.raw_scene(target).push_clip_layer(transform, &clip);
        }
        self.raw_scene(target)
    }

    /// The transform that the paint of group `index` is composited under:
    /// its own and those of the groups around it.
    fn group_transform(&self, index: usize) -> Affine {
        let mut transform = Affine::IDENTITY;
        let mut group = Some(index);
        while let Some(index) = group {
            transform = self.groups[index].transform.unwrap_or(Affine::IDENTITY) * transform;
            group = self.groups[index].parent;
        }
        transform
    }

    fn raw_scene(&mut self, target: Target) -> &mut Scene {
        match target {
            Target::Normal => &mut self.normal,
            Target::FirstLineBox => &mut self.first_line_box,
            Target::Group(index) => &mut self.groups[index].scene,
            Target::GroupBoxes(index) => &mut self.groups[index].boxes,
        }
    }

    /// Composite the groups into `scene`. `first_line` is the paint of the
    /// paragraph's first line when a translucent `::first-line` wraps it,
    /// with that opacity: a group composited before the others of the
    /// paragraph, as it comes first in tree order.
    pub(super) fn finish(
        self,
        scene: &mut impl PaintScene,
        clip: Rect,
        paint_transform: Affine,
        first_line: Option<(Self, f32)>,
    ) {
        let (below, blocks, above) = self.finish_around_blocks(clip, paint_transform, first_line);
        scene.append_scene(below, Affine::IDENTITY);
        for block in blocks {
            scene.append_scene(block, Affine::IDENTITY);
        }
        scene.append_scene(above, Affine::IDENTITY);
    }

    /// Composite the groups like [`Self::finish`], apart from the
    /// paragraph's blocks: the paint below them, the blocks, and the paint
    /// above them.
    pub(super) fn finish_around_blocks(
        self,
        clip: Rect,
        paint_transform: Affine,
        first_line: Option<(Self, f32)>,
    ) -> (Scene, Vec<Scene>, Scene) {
        let (below, blocks, above, _) =
            self.finish_leaving(clip, paint_transform, first_line, None);
        (below, blocks, above)
    }

    /// Composite the groups like [`Self::finish_around_blocks`], apart from
    /// the groups outside every other group, with a stack level of zero or
    /// more, whose owner `leaves` holds: those are returned by owner, in
    /// tree order, for the caller to paint among the positioned boxes of
    /// the paragraph's stacking context.
    pub(super) fn finish_leaving(
        mut self,
        clip: Rect,
        paint_transform: Affine,
        first_line: Option<(Self, f32)>,
        leaves: Option<&dyn Fn(usize) -> bool>,
    ) -> (Scene, Vec<Scene>, Scene, Vec<(usize, Scene)>) {
        let mut left = Vec::new();
        let clip_transform = opacity_clip_transform(paint_transform);
        let mut roots = std::mem::take(&mut self.root_children);
        if let Some((first_line, opacity)) = first_line {
            roots.extend(self.first_line_child(
                first_line,
                opacity,
                clip,
                paint_transform,
                clip_transform,
            ));
        }
        let mut remaining = self.child_group_counts();
        let mut order: Vec<_> = remaining
            .iter()
            .enumerate()
            .filter_map(|(index, &children)| (children == 0).then_some(index))
            .collect();
        while let Some(index) = order.pop() {
            let composite = self.composite_group(index, clip, clip_transform);
            let group = &self.groups[index];
            let parent = group.parent;
            let level = group.level;
            let owner = group.owner;
            // A group composites after the rest of its parent's paint, like
            // the other stacking contexts with `z-index: auto` of the
            // paragraph (CSS Color 4 §3.3; CSS 2.1 Appendix E step 8). One
            // with a negative stack level goes below that paint, above only
            // the parent's own boxes (Appendix E step 3).
            let insertion = if level < 0 {
                0
            } else {
                self.target(parent).commands.len()
            };
            // Groups at the same place paint by stack level, then in tree
            // order, after a first line's group.
            let child = (insertion, level, 2 * (index + 1), composite);
            match parent {
                Some(parent) => {
                    self.groups[parent].children.push(child);
                    remaining[parent] -= 1;
                    if remaining[parent] == 0 {
                        order.push(parent);
                    }
                }
                None if leaves.is_some_and(|leaves| leaves(owner)) => {
                    left.push((index, owner, child.3));
                }
                None => roots.push(child),
            }
        }
        left.sort_by_key(|&(index, _, _)| index);
        // Groups and boxes with negative stack levels outside every group
        // paint below the blocks, at the start of the paragraph's paint, above
        // the background of a translucent `::first-line`'s own box.
        let (below, above): (Vec<_>, Vec<_>) =
            roots.into_iter().partition(|&(_, level, _, _)| level < 0);
        let mut below_scene = self.first_line_box;
        below_scene.append_scene(merge_children(Scene::new(), below), Affine::IDENTITY);
        (
            below_scene,
            self.blocks,
            merge_children(self.normal, above),
            left.into_iter()
                .map(|(_, owner, scene)| (owner, scene))
                .collect(),
        )
    }

    /// The group a translucent `::first-line` forms around `first_line`, the
    /// paint of the paragraph's first line, as a child of the paragraph's own
    /// paint. It comes before every other group at its place, as the first
    /// line comes first in tree order. A line that paints nothing forms none.
    fn first_line_child(
        &self,
        first_line: Self,
        opacity: f32,
        clip: Rect,
        paint_transform: Affine,
        clip_transform: Affine,
    ) -> Option<Child> {
        let mut content = Scene::new();
        first_line.finish(&mut content, clip, paint_transform, None);
        (!content.commands.is_empty()).then(|| {
            let mut composite = Scene::new();
            composite.push_layer(Mix::Normal, opacity, clip_transform, &clip, None, None);
            composite.append_scene(content, Affine::IDENTITY);
            composite.pop_layer();
            (self.normal.commands.len(), 0, 0, composite)
        })
    }

    /// For each group, how many groups have it as their parent.
    fn child_group_counts(&self) -> Vec<usize> {
        let mut counts = vec![0; self.groups.len()];
        for group in &self.groups {
            if let Some(parent) = group.parent {
                counts[parent] += 1;
            }
        }
        counts
    }

    /// Composite the group `index`, whose nested groups are all composited:
    /// its own boxes, then its paint with those groups merged in, in a layer
    /// of the group's opacity.
    fn composite_group(&mut self, index: usize, clip: Rect, clip_transform: Affine) -> Scene {
        let group = &mut self.groups[index];
        let mut content = std::mem::take(&mut group.boxes);
        content.append_scene(
            merge_children(
                std::mem::take(&mut group.scene),
                std::mem::take(&mut group.children),
            ),
            Affine::IDENTITY,
        );
        // A group whose pieces are on lines painted elsewhere draws
        // nothing here, and neither does one turned by a singular
        // transform (CSS Transforms 1 §5).
        let transform = group.transform.unwrap_or(Affine::IDENTITY);
        let mut composite = Scene::new();
        if !content.commands.is_empty() && crate::transform::is_invertible(transform) {
            if let Some(opacity) = group.opacity {
                composite.push_layer(Mix::Normal, opacity, clip_transform, &clip, None, None);
            }
            composite.append_scene(content, transform);
            if group.opacity.is_some() {
                composite.pop_layer();
            }
        }
        composite
    }
}

/// The transform of the clip of an opacity layer, which is drawn inside a
/// scene replayed under `paint_transform`.
///
/// The enclosing `TransformScene` transforms recorded commands on replay.
/// Counter-transforming only the opacity clip keeps it in page space.
fn opacity_clip_transform(paint_transform: Affine) -> Affine {
    let inverse = paint_transform.inverse();
    if inverse.as_coeffs().iter().all(|value| value.is_finite()) {
        inverse
    } else {
        // A singular ancestor transform has no drawable two-dimensional ink.
        Affine::IDENTITY
    }
}

/// The stack level an inline element's group, or a box laid out beside the
/// lines, composites at among the other groups of its paragraph: the
/// `z-index` of a positioned element, and 0 otherwise (CSS 2.1 §9.9.1).
pub(super) fn element_stack_level(cascade: &raikiri_style::CascadeResult, id: usize) -> i32 {
    raikiri_dom::generated_content::computed_for_id(cascade, id).map_or(0, |cv| {
        match (&cv.position, cv.z_index) {
            (PositionValue::Static, _) => 0,
            (_, ZIndexValue::Integer(level)) => level,
            _ => 0,
        }
    })
}

/// `start` and the inline elements of `paragraph` around it, innermost
/// first, with their group opacities. The walk stops at the paragraph root
/// and at any box that is not an inline element.
fn inline_ancestors(
    paragraph: Paragraph<'_>,
    start: usize,
) -> impl Iterator<Item = (usize, Option<f32>)> + '_ {
    let source_owner = paragraph.document.ifc_source_owner(paragraph.root_id);
    paragraph
        .document
        .inclusive_ancestors(start)
        .take_while(move |&id| id != paragraph.root_id && id != source_owner)
        .map_while(move |id| {
            let node = paragraph.document.get_node(id)?;
            let cv = paragraph.cascade.computed.get(id)?;
            (node.kind() == NodeKind::Element
                && (cv.display.is_inline_flow() || cv.display == DisplayValue::Contents))
                .then(|| (id, raikiri_dom::paint_rules::opacity_layer(cv)))
        })
}

/// Whether the box of `piece` is inside the containing block of
/// fixed-position descendants made by an inline element of `paragraph`, or by
/// the box itself, as `transform`, `filter` and layout containment make it. A
/// `fixed` background layer inside one is positioned like a `scroll` layer.
///
/// A generated box is inside the element it is generated for, and has a style
/// of its own.
pub(super) fn in_fixed_containing_block(paragraph: Paragraph<'_>, piece: &InlineBoxPiece) -> bool {
    let key = FragmentKey {
        node: piece.node,
        owner: piece.source_owner,
    };
    raikiri_dom::paint_rules::pseudo_establishes_fixed_containing_block(paragraph.cascade, key.node)
        || enclosing_element(paragraph.document, key).is_some_and(|element| {
            inline_ancestors(paragraph, element).any(|(ancestor, _)| {
                paragraph.cascade.computed.get(ancestor).is_some_and(|cv| {
                    raikiri_dom::establishes_fixed_containing_block(
                        paragraph.document,
                        ancestor,
                        cv,
                    )
                })
            })
        })
}

/// The opacities of the translucent inline elements of `paragraph` around
/// `id`, a box laid out beside its lines, outermost first.
pub(crate) fn enclosing_inline_opacities(paragraph: Paragraph<'_>, id: usize) -> Vec<(usize, f32)> {
    let mut opacities: Vec<_> = box_parent(paragraph.document, id)
        .into_iter()
        .flat_map(|parent| inline_ancestors(paragraph, parent))
        .filter_map(|(id, opacity)| opacity.map(|opacity| (id, opacity)))
        .collect();
    opacities.reverse();
    opacities
}

/// The element whose inline groups enclose `id`, a box laid out beside the
/// lines of a paragraph: its parent, or the originating element of the
/// `::before` or `::after` whose box laid out apart from the lines it is.
pub(crate) fn box_parent(document: &Document, id: usize) -> Option<usize> {
    match document.generated_box_origin(id) {
        Some((owner, _)) if document.generated_atomic_id(id).is_none() => Some(owner),
        _ => document.parent_of(id),
    }
}

/// The element whose inline groups enclose the outermost typographic box
/// `key`: the element itself, the originating element of a `::before` or
/// `::after`, or the element whose text a `::first-letter` wraps.
fn enclosing_element(document: &Document, key: FragmentKey) -> Option<usize> {
    let Some((element, pseudo)) = raikiri_dom::generated_content::generated_origin(key.node) else {
        return Some(key.node);
    };
    // Letters taken from generated text are inside their pseudo-element's
    // box, which `key` then has as its parent.
    if pseudo == PseudoElem::FirstLetter
        && let Some(owner) = key.owner
        && document
            .get_node(owner)
            .is_some_and(|node| node.kind() == NodeKind::Text)
    {
        return document.parent_of(owner);
    }
    Some(element)
}

fn cached_group(
    mut id: FragmentKey,
    parents: &HashMap<FragmentKey, Option<FragmentKey>>,
    cache: &mut HashMap<FragmentKey, Option<usize>>,
) -> Option<usize> {
    let mut path = Vec::new();
    let group = loop {
        if let Some(&group) = cache.get(&id) {
            break group;
        }
        #[cfg(test)]
        PARENT_GROUP_VISITS.with(|visits| visits.set(visits.get() + 1));
        // Nested marker fragments can share an id and form an alias cycle.
        // Mark the path before following parents, then replace it with any
        // active group reached below; all active groups were seeded earlier.
        cache.insert(id, None);
        path.push(id);
        match parents.get(&id).copied().flatten() {
            Some(parent) => id = parent,
            None => break None,
        }
    };
    for id in path {
        cache.insert(id, group);
    }
    group
}

fn merge_children(scene: Scene, mut children: Vec<Child>) -> Scene {
    if children.is_empty() {
        return scene;
    }
    // A child placed past the end follows the whole scene.
    let end = scene.commands.len();
    for child in &mut children {
        child.0 = child.0.min(end);
    }
    children.sort_by_key(|(position, level, order, _)| (*position, *level, *order));
    let mut children = children.into_iter().peekable();
    let mut result = Scene::new();
    for (index, command) in scene.commands.into_iter().enumerate() {
        while children
            .peek()
            .is_some_and(|(position, _, _, _)| *position == index)
        {
            if let Some((_, _, _, child)) = children.next() {
                result.commands.extend(child.commands);
            }
        }
        result.commands.push(command);
    }
    for (_, _, _, child) in children {
        result.commands.extend(child.commands);
    }
    result
}

#[cfg(test)]
thread_local! {
    static PARENT_GROUP_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests;
