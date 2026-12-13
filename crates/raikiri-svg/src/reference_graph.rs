//! Bounds the references between `mask`, `clipPath`, `pattern` and `marker`
//! resources before `usvg` follows them.
//!
//! `usvg` converts a resource by converting the elements inside it, and
//! converts the resource those elements refer to in the same way. A resource
//! is cached only once it has been converted, and nothing in that recursion
//! counts its depth, so a document of a few hundred bytes overflows the stack
//! of the thread that parses it:
//!
//! - a cycle, such as three masks that use one another through their `mask`
//!   property, a mask and a pattern that use each other, or a pattern whose
//!   content inherits a `fill` that refers to the pattern. `usvg` breaks only
//!   the `mask`, `clip-path`, `fill` and `stroke` that a resource or an element
//!   in it sets when it refers to that resource itself, or when two resources
//!   of the same kind use each other through one such property;
//! - a chain of resources that is not a cycle but is long enough to run out of
//!   stack by its length alone.
//!
//! The XML limits do not stop either, because the references are between
//! sibling elements and add no nesting. A graph of the references is built from
//! the attributes, the `style` attributes and the matching style rules, and
//! the document is refused when it holds a cycle `usvg` does not break, or a
//! chain deeper than [`MAX_REFERENCE_LEVELS`].
//!
//! `usvg` does not draw a marker inside itself, so a cycle that goes through a
//! marker ends by itself and only costs the depth of the laps it makes.
//!
//! The graph over-approximates what `usvg` follows: an ancestor's `fill` that a
//! nearer ancestor overrides still counts as inherited, a shape counts as
//! inheriting the paint that it only sets in a style rule, every ancestor's
//! `mask` counts as the one an element takes with `inherit`, resources that
//! share an `id` all count as the one `usvg` picks, and a `use` is always
//! followed. A document refused for that reason refers to a resource
//! from inside itself in a way no browser draws either.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use roxmltree::{Node, NodeId};

use crate::{
    InitialParseSelectorBudget, MAX_INITIAL_PARSE_EXPANDED_NODES, MAX_INITIAL_PARSE_XML_NODES,
    SVG_NAMESPACE, SvgError, XLINK_NAMESPACE, XML_NAMESPACE, budgeted_selector_matches_with_budget,
    initial_parse_selector_limit_error, svg_style_has_css_type,
};

/// What `usvg` spends on following one reference, in levels of element nesting:
/// the frames that convert the resource, on top of those of the elements in it.
const REFERENCE_HOP_LEVELS: usize = 4;

/// Deepest chain of references, in levels of element nesting. A level costs
/// about a kilobyte of stack, so this fits in a thread of the smallest stack
/// with room left for the parser around it.
const MAX_REFERENCE_LEVELS: usize = 512;

/// What keeping one edge of the graph costs, in visits. An edge takes memory
/// that a visit does not, and a reference to an `id` that many resources share
/// makes an edge to each of them, so a few thousand of these would otherwise
/// take hundreds of megabytes.
const EDGE_VISITS: usize = 8;

/// Checks the references between the resources of `xml`.
///
/// `usvg` has not read the document when this is called, and the use
/// expansion of the document has already been bounded.
pub(crate) fn check_resource_references(xml: &roxmltree::Document<'_>) -> Result<(), SvgError> {
    check_with_visit_limit(xml, MAX_INITIAL_PARSE_EXPANDED_NODES)
}

/// Checks the references between the resources of `source`, a document that
/// was prepared from one that has been checked.
///
/// Preparing adds the declarations a host has resolved for the elements, and
/// those may refer to resources the document itself does not.
pub(crate) fn check_source(source: &str) -> Result<(), SvgError> {
    let xml = roxmltree::Document::parse_with_options(
        source,
        roxmltree::ParsingOptions {
            nodes_limit: MAX_INITIAL_PARSE_XML_NODES,
            ..Default::default()
        },
    )
    .map_err(|error| SvgError::InvalidDocument(error.to_string()))?;
    check_resource_references(&xml)
}

fn check_with_visit_limit(
    xml: &roxmltree::Document<'_>,
    visit_limit: usize,
) -> Result<(), SvgError> {
    let Some(mut graph) = GraphBuilder::new(xml, visit_limit) else {
        return Ok(());
    };
    let mut edges = Vec::with_capacity(graph.resources.len());
    let mut sizes = Vec::with_capacity(graph.resources.len());
    for index in 0..graph.resources.len() {
        let (own, size) = graph.edges_from(graph.resources[index].node)?;
        edges.push(own);
        sizes.push(size);
    }
    let (edges, sizes) = graph.with_pattern_content(&edges, &sizes)?;
    let kinds: Vec<Kind> = graph
        .resources
        .iter()
        .map(|resource| resource.kind)
        .collect();
    // The document holds the elements of its use expansion, which have been
    // bounded already, and may refer to resources from each of them: its walk
    // has a budget of its own for that.
    graph.visits_left = visit_limit.saturating_mul(1 + EDGE_VISITS);
    graph.budget = InitialParseSelectorBudget::new();
    let document = graph.edges_from(xml.root_element())?;
    check_graph(&kinds, &edges, &sizes, document)
}

fn circular_error() -> SvgError {
    SvgError::InvalidDocument(
        "mask, clip-path, pattern and marker references form a cycle".to_owned(),
    )
}

fn too_many_copies_error() -> SvgError {
    SvgError::InvalidDocument(
        "mask, clip-path, pattern and marker references make too many copies".to_owned(),
    )
}

fn too_deep_error() -> SvgError {
    SvgError::InvalidDocument(
        "mask, clip-path, pattern and marker references are chained too deeply".to_owned(),
    )
}

/// The elements that hold other elements for `usvg` to draw when something
/// refers to them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Mask,
    ClipPath,
    Pattern,
    Marker,
}

/// The properties through which an element refers to a resource.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Property {
    Mask,
    ClipPath,
    Fill,
    Stroke,
    /// A marker, and the vertices of a shape it is drawn at.
    Marker(MarkerAt),
}

/// The vertices of a shape that a marker property draws its marker at.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum MarkerAt {
    /// The first, by `marker-start`.
    Start,
    /// All but the first and the last, by `marker-mid`.
    Mid,
    /// The last, by `marker-end`.
    End,
    /// All of them, by the `marker` shorthand.
    All,
}

impl MarkerAt {
    /// The longhand that sets this marker property, which `usvg` reads by
    /// this exact name. The shorthand has none.
    fn longhand(self) -> Option<&'static str> {
        match self {
            Self::Start => Some("marker-start"),
            Self::Mid => Some("marker-mid"),
            Self::End => Some("marker-end"),
            Self::All => None,
        }
    }
}

impl Property {
    fn from_name(name: &str) -> Option<Self> {
        [
            ("mask", Self::Mask),
            ("clip-path", Self::ClipPath),
            ("fill", Self::Fill),
            ("stroke", Self::Stroke),
            ("marker", Self::Marker(MarkerAt::All)),
            ("marker-start", Self::Marker(MarkerAt::Start)),
            ("marker-mid", Self::Marker(MarkerAt::Mid)),
            ("marker-end", Self::Marker(MarkerAt::End)),
        ]
        .into_iter()
        .find_map(|(known, property)| name.eq_ignore_ascii_case(known).then_some(property))
    }

    /// The kind of resource `usvg` follows this property to. A reference to
    /// any other element is dropped, and so is no edge here.
    fn resource(self) -> Kind {
        match self {
            Self::Mask => Kind::Mask,
            Self::ClipPath => Kind::ClipPath,
            Self::Fill | Self::Stroke => Kind::Pattern,
            Self::Marker(_) => Kind::Marker,
        }
    }
}

/// The references that an element can take from its ancestors.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Inheritance {
    /// `fill` and `stroke`, which every element inherits.
    Paint,
    /// `mask` and `clip-path`, which an element takes from its parent only when
    /// it sets them to `inherit`.
    Cutout,
    /// The marker properties, which every element inherits.
    Marker,
}

impl Inheritance {
    fn keeps(self, property: Property) -> bool {
        match self {
            Self::Paint => matches!(property, Property::Fill | Property::Stroke),
            Self::Cutout => matches!(property, Property::Mask | Property::ClipPath),
            Self::Marker => matches!(property, Property::Marker(_)),
        }
    }
}

struct Resource<'a, 'input> {
    node: Node<'a, 'input>,
    kind: Kind,
}

/// A reference from one resource to another.
#[derive(Clone, Copy)]
struct Edge {
    to: usize,
    property: Property,
    /// Whether the element that refers is one the resource holds, which is
    /// where `usvg` looks for a reference to break.
    direct: bool,
    /// What following the reference adds to the depth of a chain.
    cost: usize,
    /// How many copies of the resource `usvg` makes for the references this
    /// edge stands for.
    copies: u64,
}

/// An edge by what tells it apart, with its greatest cost and the copies of
/// all its references.
type EdgeSet = HashMap<(usize, Property, bool), (usize, u64)>;

/// A style rule that sets a property to a reference, or a `mask` or a
/// `clip-path` to `inherit`.
struct ReferenceRule<'a> {
    selector: simplecss::Selector<'a>,
    references: Vec<(Property, &'a str)>,
    inherits: Vec<Property>,
}

/// The references of the ancestors of an element that it takes from them.
type Inherited<'a> = Rc<Vec<(Property, &'a str)>>;

/// The paint properties that an element or one of its ancestors in a resource
/// gives a value of its own, so that the elements below do not inherit one.
#[derive(Clone, Copy, Default)]
struct Declared {
    fill: bool,
    stroke: bool,
}

impl Declared {
    fn with(self, node: Node<'_, '_>) -> Self {
        Self {
            fill: self.fill || declares(node, Property::Fill),
            stroke: self.stroke || declares(node, Property::Stroke),
        }
    }

    /// Whether `property`, which is `fill` or `stroke`, has such a value.
    fn has(self, property: Property) -> bool {
        if property == Property::Fill {
            self.fill
        } else {
            self.stroke
        }
    }
}

enum Frame<'a, 'input> {
    Visit {
        node: Node<'a, 'input>,
        levels: usize,
        direct: bool,
        declared: Declared,
        cutouts: Inherited<'a>,
        /// The `fill` and `stroke` references that an element between the
        /// root of the walk and this one sets, which a shape below takes
        /// unless it sets its own.
        paint: Inherited<'a>,
    },
    /// The expansion of a `use` of this element is over.
    Leave(NodeId),
}

struct GraphBuilder<'a, 'input: 'a> {
    resources: Vec<Resource<'a, 'input>>,
    resources_by_id: HashMap<&'a str, Vec<usize>>,
    /// The elements a `use` or an `href` may copy, by their `id`.
    copyable_by_id: HashMap<&'a str, Vec<Node<'a, 'input>>>,
    rules: Vec<ReferenceRule<'a>>,
    /// Whether a style rule sets `fill` or `stroke`, to a value that may be
    /// `inherit`. The rules are not matched against the elements that set a
    /// paint of their own, so no element is then taken to set one.
    rules_set_paint: bool,
    /// Whether a style rule sets a marker property. Such a rule may give an
    /// element `inherit` over a value it sets itself, so no element is then
    /// taken to set a marker of its own.
    rules_set_marker: bool,
    /// The references of an element and of its ancestors that an element takes
    /// from them.
    inherited: HashMap<(NodeId, Inheritance), Inherited<'a>>,
    budget: InitialParseSelectorBudget,
    visits_left: usize,
    /// The marker copies of the shapes in an element, by the element and
    /// the vertices a marker is drawn at.
    vertices: HashMap<(NodeId, MarkerAt), u64>,
}

impl<'a, 'input: 'a> GraphBuilder<'a, 'input> {
    /// `None` when the document has no resource.
    fn new(xml: &'a roxmltree::Document<'input>, visit_limit: usize) -> Option<Self> {
        let resources: Vec<_> = xml
            .descendants()
            .filter_map(|node| {
                Some(Resource {
                    node,
                    kind: resource_kind(node)?,
                })
            })
            .collect();
        if resources.is_empty() {
            return None;
        }
        let index: HashMap<NodeId, usize> = resources
            .iter()
            .enumerate()
            .map(|(index, resource)| (resource.node.id(), index))
            .collect();
        let copied: HashSet<&str> = xml
            .descendants()
            .filter(|node| is_svg_element(*node))
            .filter(|node| node.tag_name().name() == "use")
            .filter_map(href_id)
            .collect();
        let mut resources_by_id: HashMap<&str, Vec<usize>> = HashMap::new();
        let mut copyable_by_id: HashMap<&str, Vec<Node<'_, '_>>> = HashMap::new();
        for node in xml.descendants().filter(|node| node.is_element()) {
            for id in ids_of(node) {
                if let Some(&resource) = index.get(&node.id()) {
                    resources_by_id.entry(id).or_default().push(resource);
                }
                if copied.contains(id) {
                    copyable_by_id.entry(id).or_default().push(node);
                }
            }
        }
        let mut rules_set_paint = false;
        let mut rules_set_marker = false;
        let rules = xml
            .descendants()
            .filter(|node| node.has_tag_name("style") && svg_style_has_css_type(*node))
            .filter_map(|node| node.text())
            .flat_map(|text| crate::css::parse(text).rules)
            .filter_map(|rule| {
                rules_set_marker |= rule.declarations.iter().any(|declaration| {
                    matches!(
                        Property::from_name(declaration.name),
                        Some(Property::Marker(_))
                    )
                });
                rules_set_paint |= rule.declarations.iter().any(|declaration| {
                    matches!(
                        Property::from_name(declaration.name),
                        Some(Property::Fill | Property::Stroke)
                    )
                });
                let declarations = || {
                    rule.declarations
                        .iter()
                        .map(|declaration| (declaration.name, declaration.value))
                };
                let references = declaration_references(declarations());
                let inherits = declaration_inherits(declarations());
                (!references.is_empty() || !inherits.is_empty()).then_some(ReferenceRule {
                    selector: rule.selector,
                    references,
                    inherits,
                })
            })
            .collect();
        Some(Self {
            resources,
            resources_by_id,
            copyable_by_id,
            rules,
            rules_set_paint,
            rules_set_marker,
            inherited: HashMap::new(),
            budget: InitialParseSelectorBudget::new(),
            visits_left: visit_limit,
            vertices: HashMap::new(),
        })
    }

    /// The references an element makes through the properties `only` keeps, or
    /// through every property without one.
    fn references_of(
        &mut self,
        node: Node<'a, 'input>,
        only: Option<Inheritance>,
    ) -> Result<Vec<(Property, &'a str)>, SvgError> {
        let keep = |property: Property| only.is_none_or(|kind| kind.keeps(property));
        self.budget.charge_work(1)?;
        let mut references = declaration_references(
            node.attributes()
                .filter(|attribute| is_read_by_usvg(attribute.namespace()))
                .map(|attribute| (attribute.name(), attribute.value())),
        );
        for style in usvg_attributes(node, "style") {
            references.extend(declaration_references(
                simplecss::DeclarationTokenizer::from(style)
                    .map(|declaration| (declaration.name, declaration.value)),
            ));
        }
        for rule in &self.rules {
            if !rule.references.iter().any(|&(property, _)| keep(property)) {
                continue;
            }
            if budgeted_selector_matches_with_budget(
                &rule.selector,
                node,
                &mut self.budget.remaining_work,
                initial_parse_selector_limit_error,
            )? {
                references.extend_from_slice(&rule.references);
            }
        }
        references.retain(|&(property, _)| keep(property));
        Ok(references)
    }

    /// The references of `node` and of its ancestors that `kind` keeps, which
    /// the elements in `node` take from them.
    fn inherited(
        &mut self,
        node: Node<'a, 'input>,
        kind: Inheritance,
    ) -> Result<Inherited<'a>, SvgError> {
        let mut missing = Vec::new();
        let mut inherited = Rc::default();
        let mut current = Some(node);
        while let Some(element) = current {
            if let Some(known) = self.inherited.get(&(element.id(), kind)) {
                inherited = Rc::clone(known);
                break;
            }
            missing.push(element);
            current = element.parent_element();
        }
        for element in missing.into_iter().rev() {
            let own = self.references_of(element, Some(kind))?;
            if !own.is_empty() {
                let mut merged = Vec::clone(&inherited);
                merged.extend(own);
                inherited = Rc::new(merged);
            }
            self.inherited
                .insert((element.id(), kind), Rc::clone(&inherited));
        }
        Ok(inherited)
    }

    /// The `mask` and `clip-path` properties that an element sets to `inherit`
    /// in an attribute, in its `style` attribute or in a style rule.
    fn inherits_of(&mut self, node: Node<'a, 'input>) -> Result<Vec<Property>, SvgError> {
        let mut inherits = declaration_inherits(
            node.attributes()
                .filter(|attribute| is_read_by_usvg(attribute.namespace()))
                .map(|attribute| (attribute.name(), attribute.value())),
        );
        for style in usvg_attributes(node, "style") {
            inherits.extend(declaration_inherits(
                simplecss::DeclarationTokenizer::from(style)
                    .map(|declaration| (declaration.name, declaration.value)),
            ));
        }
        for rule in &self.rules {
            if rule.inherits.is_empty() {
                continue;
            }
            if budgeted_selector_matches_with_budget(
                &rule.selector,
                node,
                &mut self.budget.remaining_work,
                initial_parse_selector_limit_error,
            )? {
                inherits.extend_from_slice(&rule.inherits);
            }
        }
        Ok(inherits)
    }

    /// The references of `root`, a resource or the document, to resources,
    /// made by it, the elements in it and the paint they inherit, and how
    /// many elements `usvg` converts for it apart from the resources.
    fn edges_from(&mut self, root: Node<'a, 'input>) -> Result<(Vec<Edge>, u64), SvgError> {
        let mut edges = EdgeSet::new();
        let mut size = 0u64;
        // The paint above the resource, which a shape or a text in it inherits
        // unless that or an element between sets its own. What the resource
        // itself sets is reached below, where `usvg` removes it when it refers
        // back.
        let parent = root.parent_element();
        let above = parent
            .map(|parent| self.inherited(parent, Inheritance::Paint))
            .transpose()?
            .unwrap_or_default();
        let cutouts = parent
            .map(|parent| self.inherited(parent, Inheritance::Cutout))
            .transpose()?
            .unwrap_or_default();
        // The markers set above the resource, which the shapes in it are drawn
        // with unless the resource or an element between sets its own.
        let markers = parent
            .map(|parent| self.inherited(parent, Inheritance::Marker))
            .transpose()?
            .unwrap_or_default();
        for &(property, id) in markers.iter() {
            if let Property::Marker(at) = property
                && (self.rules_set_marker || !sets_marker(root, at))
            {
                let copies = self.marked(root, at);
                self.add_edges(&mut edges, property, id, false, 0, copies)?;
            }
        }
        let mut active = HashSet::new();
        // `usvg` looks for a reference to break in the resource and in every
        // element below it.
        let mut pending = vec![Frame::Visit {
            node: root,
            levels: 0,
            direct: true,
            declared: Declared::default(),
            cutouts,
            paint: Rc::default(),
        }];
        while let Some(frame) = pending.pop() {
            let (node, levels, direct, declared, cutouts, paint) = match frame {
                Frame::Leave(copied) => {
                    active.remove(&copied);
                    continue;
                }
                Frame::Visit {
                    node,
                    levels,
                    direct,
                    declared,
                    cutouts,
                    paint,
                } => (node, levels, direct, declared, cutouts, paint),
            };
            self.charge_visits(1)?;
            size += 1;
            let references = self.references_of(node, None)?;
            for &(property, id) in &references {
                let copies = self.copies(node, property);
                self.add_edges(&mut edges, property, id, direct, levels, copies)?;
            }
            // An element that sets `mask` or `clip-path` to `inherit` takes the
            // reference of its parent. Every ancestor counts as the parent,
            // for the parent of a copy is the `use` and not where it was found.
            for property in self.inherits_of(node)? {
                for &(from, id) in cutouts.iter().filter(|(from, _)| *from == property) {
                    self.add_edges(&mut edges, from, id, false, levels, 1)?;
                }
            }
            let own_paint: Vec<_> = references
                .iter()
                .filter(|&&(property, _)| Inheritance::Paint.keeps(property))
                .copied()
                .collect();
            let own_cutouts: Vec<_> = references
                .into_iter()
                .filter(|&(property, _)| Inheritance::Cutout.keeps(property))
                .collect();
            let cutouts = if own_cutouts.is_empty() {
                cutouts
            } else {
                let mut all = Vec::clone(&cutouts);
                all.extend(own_cutouts);
                Rc::new(all)
            };
            let declared = if self.rules_set_paint {
                declared
            } else {
                declared.with(node)
            };
            if paints(node) {
                for &(property, id) in above
                    .iter()
                    .filter(|(property, _)| !declared.has(*property))
                {
                    self.add_edges(&mut edges, property, id, false, levels, 1)?;
                }
            }
            // A shape that takes a pattern from an element above it in the
            // walk is one more copy of the pattern: `usvg` converts the paint
            // of every shape. A paint the shape sets itself stops that only
            // when no style rule can turn it into `inherit`, and when no
            // declaration of the shape is `inherit`.
            let ruled = self.rules_set_paint;
            let sets = |property: Property| !ruled && declares(node, property);
            let taken: Vec<_> = paint
                .iter()
                .filter(|&&(property, _)| !sets(property))
                .copied()
                .collect();
            if paints(node) {
                for &(property, id) in &taken {
                    self.add_edges(&mut edges, property, id, direct, levels, 1)?;
                }
            }
            let paint = if taken.len() == paint.len() && own_paint.is_empty() {
                paint
            } else {
                let mut all = taken;
                all.extend(own_paint);
                Rc::new(all)
            };
            if node.tag_name().name() == "use" {
                for target in href_id(node)
                    .and_then(|id| self.copyable_by_id.get(id))
                    .into_iter()
                    .flatten()
                    .copied()
                {
                    if is_drawn(target) && active.insert(target.id()) {
                        pending.push(Frame::Leave(target.id()));
                        pending.push(Frame::Visit {
                            node: target,
                            levels: levels + 1,
                            direct,
                            declared,
                            cutouts: Rc::clone(&cutouts),
                            paint: Rc::clone(&paint),
                        });
                    }
                }
                continue;
            }
            pending.extend(
                node.children()
                    .filter(|child| is_drawn(*child))
                    .map(|child| Frame::Visit {
                        node: child,
                        levels: levels + 1,
                        direct,
                        declared,
                        cutouts: Rc::clone(&cutouts),
                        paint: Rc::clone(&paint),
                    }),
            );
        }
        let edges = edges
            .into_iter()
            .map(|((to, property, direct), (cost, copies))| Edge {
                to,
                property,
                direct,
                cost,
                copies,
            })
            .collect();
        Ok((edges, size))
    }

    /// How many copies of the resource it refers to through `property`
    /// `usvg` makes for `node`. It converts a marker anew at every vertex it
    /// draws it at: one of a shape for `marker-start` and `marker-end`, and
    /// up to all of them otherwise. A group passes its markers on to all the
    /// shapes in it, which are counted by their vertices either way.
    fn copies(&mut self, node: Node<'a, 'input>, property: Property) -> u64 {
        match property {
            Property::Marker(at) => self.marked(node, at),
            _ => 1,
        }
    }

    /// The marker copies `usvg` may draw for a marker property on `node`:
    /// one per vertex of the shape itself and of the shapes below an element
    /// that holds some, which take its markers, or one per such shape with
    /// any vertex for `marker-start` and `marker-end`. An element that sets
    /// the property itself takes none of `node`'s; one that sets it only in
    /// a style sheet rule is still counted.
    fn marked(&mut self, node: Node<'a, 'input>, at: MarkerAt) -> u64 {
        if let Some(&known) = self.vertices.get(&(node.id(), at)) {
            return known;
        }
        let vertices = shape_vertices(node);
        let own = match at {
            MarkerAt::Start | MarkerAt::End => vertices.min(1),
            MarkerAt::Mid | MarkerAt::All => vertices,
        };
        // A `use` that refers back to an element around it counts nothing
        // there: `usvg` does not draw it.
        self.vertices.insert((node.id(), at), 0);
        let copied: Vec<Node<'a, 'input>> = if node.tag_name().name() == "use" {
            href_id(node)
                .and_then(|id| self.copyable_by_id.get(id))
                .into_iter()
                .flatten()
                .copied()
                .collect()
        } else {
            Vec::new()
        };
        let ruled = self.rules_set_marker;
        let below = node
            .children()
            .chain(copied)
            .filter(|child| is_drawn(*child) && (ruled || !sets_marker(*child, at)))
            .fold(0u64, |sum, child| {
                sum.saturating_add(self.marked(child, at))
            });
        let marked = own.saturating_add(below);
        self.vertices.insert((node.id(), at), marked);
        marked
    }

    fn add_edges(
        &mut self,
        edges: &mut EdgeSet,
        property: Property,
        id: &str,
        direct: bool,
        levels: usize,
        copies: u64,
    ) -> Result<(), SvgError> {
        let cost = REFERENCE_HOP_LEVELS + levels;
        let targets: Vec<usize> = self
            .resources_by_id
            .get(id)
            .into_iter()
            .flatten()
            .copied()
            .filter(|&to| self.resources[to].kind == property.resource())
            .collect();
        // Charged before the edges are kept, so resources that share an `id`
        // cannot make more of them than the check may spend.
        self.charge_visits(EDGE_VISITS * targets.len())?;
        for to in targets {
            let known = edges.entry((to, property, direct)).or_default();
            known.0 = known.0.max(cost);
            known.1 = known.1.saturating_add(copies);
        }
        Ok(())
    }

    /// Takes `amount` visits from the work this check may do.
    fn charge_visits(&mut self, amount: usize) -> Result<(), SvgError> {
        self.visits_left = self
            .visits_left
            .checked_sub(amount)
            .ok_or_else(initial_parse_selector_limit_error)?;
        Ok(())
    }

    /// `own` and `sizes` with the references and the elements of the pattern
    /// content that a `pattern` without content takes from the pattern its
    /// `href` names.
    fn with_pattern_content(
        &mut self,
        own: &[Vec<Edge>],
        sizes: &[u64],
    ) -> Result<(Vec<Vec<Edge>>, Vec<u64>), SvgError> {
        let mut all = own.to_vec();
        let mut all_sizes = sizes.to_vec();
        for ((index, edges), size) in all.iter_mut().enumerate().zip(&mut all_sizes) {
            if self.resources[index].kind != Kind::Pattern {
                continue;
            }
            let mut seen = HashSet::from([index]);
            let mut pending = vec![index];
            while let Some(current) = pending.pop() {
                // `usvg` takes the content of the first pattern in the chain
                // that has some, and does not add the content of the rest.
                if self.resources[current].node.children().any(is_drawn) {
                    continue;
                }
                let targets: Vec<usize> = href_id(self.resources[current].node)
                    .and_then(|id| self.resources_by_id.get(id))
                    .into_iter()
                    .flatten()
                    .copied()
                    .filter(|&target| self.resources[target].kind == Kind::Pattern)
                    .collect();
                for target in targets {
                    if seen.insert(target) {
                        // Every edge copied is work, so a chain of patterns
                        // that each hold many references cannot multiply them.
                        self.charge_visits(1 + own[target].len())?;
                        edges.extend(own[target].iter().map(|edge| Edge {
                            direct: false,
                            ..*edge
                        }));
                        *size = size.saturating_add(sizes[target]);
                        pending.push(target);
                    }
                }
            }
        }
        Ok((all, all_sizes))
    }
}

fn is_svg_element(node: Node<'_, '_>) -> bool {
    node.is_element()
        && node
            .tag_name()
            .namespace()
            .is_none_or(|namespace| namespace == SVG_NAMESPACE)
}

fn resource_kind(node: Node<'_, '_>) -> Option<Kind> {
    if !is_svg_element(node) {
        return None;
    }
    match node.tag_name().name() {
        "mask" => Some(Kind::Mask),
        "clipPath" => Some(Kind::ClipPath),
        "pattern" => Some(Kind::Pattern),
        "marker" => Some(Kind::Marker),
        _ => None,
    }
}

/// Whether `usvg` draws `node` where it is found inside a resource or a
/// group, or when a `use` copies it. Definitions and the other resources are
/// left out, so the references inside them are theirs.
fn is_drawn(node: Node<'_, '_>) -> bool {
    is_svg_element(node)
        && matches!(
            node.tag_name().name(),
            "a" | "circle"
                | "ellipse"
                | "g"
                | "image"
                | "line"
                | "path"
                | "polygon"
                | "polyline"
                | "rect"
                | "svg"
                | "switch"
                | "symbol"
                | "text"
                | "textPath"
                | "tspan"
                | "use"
        )
}

/// Whether `usvg` converts the paint of `node`, which is what follows the
/// `fill` and `stroke` an element inherits to a pattern.
fn paints(node: Node<'_, '_>) -> bool {
    is_svg_element(node)
        && matches!(
            node.tag_name().name(),
            "circle"
                | "ellipse"
                | "line"
                | "path"
                | "polygon"
                | "polyline"
                | "rect"
                | "text"
                | "textPath"
                | "tspan"
        )
}

/// Whether `node` gives `property`, `fill` or `stroke`, a value of its own with
/// an attribute or its `style` attribute, so that the elements below it do not
/// inherit one. `inherit` and an empty value are not a value of its own, and
/// one such declaration is enough for the element to count as inheriting,
/// whichever of the declarations `usvg` ends up reading.
///
/// A declaration in a style rule is not looked at, so an element that sets its
/// paint that way still counts as inheriting it.
fn declares(node: Node<'_, '_>, property: Property) -> bool {
    let name = if property == Property::Fill {
        "fill"
    } else {
        "stroke"
    };
    let attributes = node
        .attributes()
        .filter(|attribute| attribute.name() == name && is_read_by_usvg(attribute.namespace()))
        .map(|attribute| attribute.value());
    let styled = usvg_attributes(node, "style")
        .flat_map(simplecss::DeclarationTokenizer::from)
        .filter(|declaration| declaration.name.eq_ignore_ascii_case(name))
        .map(|declaration| declaration.value);
    let mut declared = false;
    for value in attributes.chain(styled) {
        let value = value.trim();
        if value.is_empty() || value.eq_ignore_ascii_case("inherit") {
            return false;
        }
        declared = true;
    }
    declared
}

/// Whether `usvg` reads an attribute in `namespace`.
fn is_read_by_usvg(namespace: Option<&str>) -> bool {
    matches!(
        namespace,
        None | Some(SVG_NAMESPACE) | Some(XLINK_NAMESPACE) | Some(XML_NAMESPACE)
    )
}

/// The ids that `node` is known by to `usvg`, which takes an `id` attribute in
/// any of the namespaces it reads.
fn ids_of<'a>(node: Node<'a, '_>) -> impl Iterator<Item = &'a str> {
    node.attributes()
        .filter(|attribute| attribute.name() == "id" && is_read_by_usvg(attribute.namespace()))
        .map(|attribute| attribute.value())
}

/// Whether `node` sets the marker property `at` again, so that it takes
/// none from its parent: to any value but `inherit`, in its `style`
/// attribute, where `usvg` also reads the `marker` shorthand and the last
/// declaration wins, or else in an attribute. A shape below an element that
/// sets the shorthand is only left out when it sets the shorthand itself.
/// Where an element has more than one attribute of a name that `usvg` may
/// read, every one of them must set the property.
fn sets_marker(node: Node<'_, '_>, at: MarkerAt) -> bool {
    let longhand = at.longhand();
    let in_styles: Vec<&str> = usvg_attributes(node, "style")
        .filter_map(|style| {
            simplecss::DeclarationTokenizer::from(style)
                .filter(|declaration| {
                    declaration.name == "marker" || Some(declaration.name) == longhand
                })
                .last()
                .map(|declaration| declaration.value)
        })
        .collect();
    let values: Vec<&str> = if in_styles.is_empty() {
        longhand
            .into_iter()
            .flat_map(|name| usvg_attributes(node, name))
            .collect()
    } else {
        in_styles
    };
    !values.is_empty()
        && values
            .iter()
            .all(|value| !value.trim().eq_ignore_ascii_case("inherit"))
}

/// The values of the attributes named `name` that `usvg` may read on `node`:
/// those in no namespace and in the namespaces it reads. A document can give
/// an element more than one, so a count takes the largest.
pub(crate) fn usvg_attributes<'a>(
    node: Node<'a, '_>,
    name: &'a str,
) -> impl Iterator<Item = &'a str> {
    node.attributes()
        .filter(move |attribute| attribute.name() == name && is_read_by_usvg(attribute.namespace()))
        .map(|attribute| attribute.value())
}

/// The vertices of the path that `usvg` makes of a shape, at which it draws
/// the shape's markers: one per segment, where an arc is the cubic curves
/// that approximate it. `usvg` also draws markers on a `rect`, a `circle` and
/// an `ellipse`, whose rounded corners and sides it makes of arcs; their
/// radius is taken at its largest, so a relative length counts as the largest
/// radius `usvg` can hold. The count may be more than `usvg` makes, never
/// less.
fn shape_vertices(node: Node<'_, '_>) -> u64 {
    let length = |name: &'static str| {
        usvg_attributes(node, name)
            .map(length_upper_bound)
            .reduce(f64::max)
    };
    let quarters = |radius: f64| 4 * arc_segments(radius, std::f64::consts::FRAC_PI_2);
    let points = || {
        usvg_attributes(node, "points")
            .map(|points| svgtypes::PointsParser::from(points).count() as u64)
            .max()
            .unwrap_or(0)
    };
    match node.tag_name().name() {
        "path" => usvg_attributes(node, "d")
            .map(path_vertices)
            .max()
            .unwrap_or(0),
        "polyline" => points(),
        // The closing segment of a polygon is one more.
        "polygon" => points() + 1,
        "line" => 2,
        // A move, four sides and a close, and four corners when rounded.
        "rect" => {
            let radius = length("rx")
                .into_iter()
                .chain(length("ry"))
                .fold(0.0, f64::max);
            6 + if radius > 0.0 { quarters(radius) } else { 0 }
        }
        // A move, four quarters and a close.
        "circle" | "ellipse" => {
            let radius = length("r")
                .into_iter()
                .chain(length("rx"))
                .chain(length("ry"))
                .fold(0.0, f64::max);
            2 + quarters(radius)
        }
        _ => 0,
    }
}

/// The segments `svgtypes::SimplifyingPathParser`, which `usvg` reads path
/// data with, makes of `data`, counted without making them: an arc becomes
/// as many cubic curves as `kurbo` approximates it with, and a close may be
/// followed by a move it adds.
fn path_vertices(data: &str) -> u64 {
    use svgtypes::PathSegment;
    let (mut current, mut start) = ((0.0, 0.0), (0.0, 0.0));
    let mut count = 0u64;
    for segment in svgtypes::PathParser::from(data) {
        let Ok(segment) = segment else {
            break;
        };
        let to = |abs: bool, x: f64, y: f64| {
            if abs {
                (x, y)
            } else {
                (current.0 + x, current.1 + y)
            }
        };
        let (next, segments) = match segment {
            PathSegment::MoveTo { abs, x, y } => {
                let next = to(abs, x, y);
                start = next;
                (next, 1)
            }
            PathSegment::LineTo { abs, x, y }
            | PathSegment::CurveTo { abs, x, y, .. }
            | PathSegment::SmoothCurveTo { abs, x, y, .. }
            | PathSegment::Quadratic { abs, x, y, .. }
            | PathSegment::SmoothQuadratic { abs, x, y } => (to(abs, x, y), 1),
            PathSegment::HorizontalLineTo { abs, x } => {
                (to(abs, x, if abs { current.1 } else { 0.0 }), 1)
            }
            PathSegment::VerticalLineTo { abs, y } => {
                (to(abs, if abs { current.0 } else { 0.0 }, y), 1)
            }
            PathSegment::EllipticalArc {
                abs,
                rx,
                ry,
                x_axis_rotation,
                large_arc,
                sweep,
                x,
                y,
            } => {
                let next = to(abs, x, y);
                let arc = kurbo::SvgArc {
                    from: kurbo::Point::new(current.0, current.1),
                    to: kurbo::Point::new(next.0, next.1),
                    radii: kurbo::Vec2::new(rx, ry),
                    x_rotation: x_axis_rotation.to_radians(),
                    large_arc,
                    sweep,
                };
                let segments = kurbo::Arc::from_svg_arc(&arc).map_or(1, |arc| {
                    arc_segments(arc.radii.x.max(arc.radii.y), arc.sweep_angle)
                });
                (next, segments)
            }
            PathSegment::ClosePath { .. } => (start, 2),
        };
        current = next;
        count = count.saturating_add(segments);
    }
    count
}

/// The cubic curves that `kurbo` approximates an arc of `radius` that sweeps
/// `sweep` radians with, at the tolerance that `svgtypes` and `usvg` use.
fn arc_segments(radius: f64, sweep: f64) -> u64 {
    const TOLERANCE: f64 = 0.1;
    let per_turn = (1.1163 * radius.abs() / TOLERANCE)
        .powf(1.0 / 6.0)
        .max(3.999_999);
    let segments = (per_turn * sweep.abs() / std::f64::consts::TAU).ceil();
    // A sweep that is not a number makes one segment, as does no sweep; a
    // count past the largest number is counted as the largest.
    (segments as u64).max(1)
}

/// The largest number of user units the length `value` can be: an absolute
/// length converted to pixels, and the largest radius `usvg` can hold for a
/// length relative to a font or a viewport.
fn length_upper_bound(value: &str) -> f64 {
    use svgtypes::LengthUnit;
    let largest = f64::from(f32::MAX);
    let Ok(length) = value.parse::<svgtypes::Length>() else {
        return 0.0;
    };
    let pixels = match length.unit {
        LengthUnit::None | LengthUnit::Px => 1.0,
        LengthUnit::In => 96.0,
        LengthUnit::Cm => 96.0 / 2.54,
        LengthUnit::Mm => 96.0 / 25.4,
        LengthUnit::Pt => 4.0 / 3.0,
        LengthUnit::Pc => 16.0,
        _ => return largest,
    };
    (length.number.abs() * pixels).min(largest)
}

/// The id a `use` or a pattern refers to in the same document.
fn href_id<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    let value = node
        .attributes()
        .find(|attribute| attribute.name() == "href" && attribute.namespace().is_none())
        .or_else(|| {
            node.attributes().find(|attribute| {
                attribute.name() == "href" && attribute.namespace() == Some(XLINK_NAMESPACE)
            })
        })?
        .value();
    svgtypes::IRI::from_str(value).ok().map(|iri| iri.0)
}

/// The references that the declarations `(name, value)` make.
fn declaration_references<'a>(
    declarations: impl Iterator<Item = (&'a str, &'a str)>,
) -> Vec<(Property, &'a str)> {
    declarations
        .filter_map(|(name, value)| {
            let property = Property::from_name(name)?;
            Some((property, target_id(property, value)?))
        })
        .collect()
}

/// The id that `usvg` follows `value` to as the value of `property`. `usvg`
/// reads a paint and a reference with the parsers that this reads them with, so
/// an id that is quoted, or has a parenthesis in it, is the one it follows.
fn target_id(property: Property, value: &str) -> Option<&str> {
    match property {
        Property::Fill | Property::Stroke => match svgtypes::Paint::from_str(value) {
            Ok(svgtypes::Paint::FuncIRI(id, _)) => Some(id),
            _ => None,
        },
        _ => svgtypes::FuncIRI::from_str(value).ok().map(|iri| iri.0),
    }
}

/// The `mask` and `clip-path` properties that the declarations `(name, value)`
/// set to `inherit`.
fn declaration_inherits<'a>(
    declarations: impl Iterator<Item = (&'a str, &'a str)>,
) -> Vec<Property> {
    declarations
        .filter(|(_, value)| value.trim().eq_ignore_ascii_case("inherit"))
        .filter_map(|(name, _)| Property::from_name(name))
        .filter(|&property| Inheritance::Cutout.keeps(property))
        .collect()
}

/// Refuses a cycle that `usvg` does not break, a chain that is too deep, and
/// references that make `usvg` convert more elements than the use expansion
/// of a document may have. `sizes` counts the elements of each resource, and
/// `document` holds the references and the elements of the document itself.
fn check_graph(
    kinds: &[Kind],
    edges: &[Vec<Edge>],
    sizes: &[u64],
    document: (Vec<Edge>, u64),
) -> Result<(), SvgError> {
    // A cycle through a marker ends by itself, so only the cycles among the
    // other resources can recurse without end.
    let unguarded: Vec<Vec<Edge>> = edges
        .iter()
        .enumerate()
        .map(|(from, out)| match kinds[from] {
            Kind::Marker => Vec::new(),
            _ => out
                .iter()
                .filter(|edge| kinds[edge.to] != Kind::Marker)
                .copied()
                .collect(),
        })
        .collect();
    for members in strongly_connected_components(&unguarded) {
        if members.len() > 1
            || unguarded[members[0]]
                .iter()
                .any(|edge| edge.to == members[0])
        {
            check_cycle(&members, &unguarded)?;
        }
    }

    let components = strongly_connected_components(edges);
    let mut component_of = vec![0; kinds.len()];
    for (component, members) in components.iter().enumerate() {
        for &member in members {
            component_of[member] = component;
        }
    }
    // The components come last-reached first, so the depth of every component
    // a reference leads to is known by the time it is needed.
    let mut depth = vec![0; components.len()];
    // The elements `usvg` converts for a resource, with the copies of the
    // resources it refers to. A reference within a cycle is left out: `usvg`
    // removes it, and the depth check bounds the laps it makes before.
    let mut converted = vec![0u64; kinds.len()];
    for (component, members) in components.iter().enumerate() {
        for &member in members {
            converted[member] = edges[member]
                .iter()
                .filter(|edge| component_of[edge.to] != component)
                .fold(sizes[member], |sum, edge| {
                    sum.saturating_add(edge.copies.saturating_mul(converted[edge.to]))
                });
        }
        if members.len() > 1 && members.iter().any(|&member| kinds[member] == Kind::Marker) {
            let lapped = marker_cycle_copies(members, edges, &component_of, &converted);
            for &member in members {
                converted[member] = lapped;
            }
        }
        let mut leaving = 0;
        let mut one_lap = 0;
        for &member in members {
            let mut inside = 0;
            for edge in &edges[member] {
                if component_of[edge.to] == component {
                    inside = inside.max(edge.cost);
                } else {
                    leaving = leaving.max(edge.cost + depth[component_of[edge.to]]);
                }
            }
            one_lap += inside;
        }
        // The cycles that are left are gone round twice at most: `usvg` removes
        // the reference of a cycle it breaks, and stops at a marker it is in.
        depth[component] = leaving + 2 * one_lap;
        if depth[component] > MAX_REFERENCE_LEVELS {
            return Err(too_deep_error());
        }
    }
    let (document_edges, document_size) = document;
    let total = document_edges.iter().fold(document_size, |sum, edge| {
        sum.saturating_add(edge.copies.saturating_mul(converted[edge.to]))
    });
    if total > MAX_INITIAL_PARSE_EXPANDED_NODES as u64 {
        return Err(too_many_copies_error());
    }
    Ok(())
}

/// The most elements `usvg` converts for a resource of `members`, a cycle
/// that goes through a marker, from the elements `converted` that each member
/// holds and reaches outside it. `usvg` only skips a marker it is already
/// drawing, so it follows a path through the cycle that meets each member at
/// most once, and every step makes as many copies as a member refers to the
/// others.
fn marker_cycle_copies(
    members: &[usize],
    edges: &[Vec<Edge>],
    component_of: &[usize],
    converted: &[u64],
) -> u64 {
    let component = component_of[members[0]];
    let base = members
        .iter()
        .fold(0u64, |sum, &member| sum.saturating_add(converted[member]));
    let step = members
        .iter()
        .map(|&member| {
            edges[member]
                .iter()
                .filter(|edge| component_of[edge.to] == component)
                .fold(0u64, |sum, edge| sum.saturating_add(edge.copies))
        })
        .max()
        .unwrap_or(0);
    let mut copies = 1u64;
    let mut total = 0u64;
    for _ in 0..members.len() {
        total = total.saturating_add(copies);
        copies = copies.saturating_mul(step);
    }
    base.saturating_mul(total)
}

/// Accepts a resource that refers to itself, and two resources that refer to
/// each other, through elements they hold and through one property, which is
/// the one `usvg` looks at. A reference is only an edge to a resource of the
/// kind its property leads to, so the resources of such a cycle are of one kind.
/// `usvg` removes the reference.
fn check_cycle(members: &[usize], edges: &[Vec<Edge>]) -> Result<(), SvgError> {
    if members.len() > 2 {
        return Err(circular_error());
    }
    let mut through = None;
    for &member in members {
        for edge in edges[member]
            .iter()
            .filter(|edge| members.contains(&edge.to))
        {
            if !edge.direct || through.is_some_and(|property| property != edge.property) {
                return Err(circular_error());
            }
            through = Some(edge.property);
        }
    }
    Ok(())
}

/// The strongly connected components of the graph, each after every component
/// it has a reference into.
fn strongly_connected_components(edges: &[Vec<Edge>]) -> Vec<Vec<usize>> {
    const UNVISITED: usize = usize::MAX;
    let count = edges.len();
    let mut order = vec![UNVISITED; count];
    let mut lowest = vec![0; count];
    let mut on_stack = vec![false; count];
    let mut stack = Vec::new();
    let mut components = Vec::new();
    let mut next_order = 0;
    for start in 0..count {
        if order[start] != UNVISITED {
            continue;
        }
        let mut calls = vec![(start, 0)];
        order[start] = next_order;
        lowest[start] = next_order;
        next_order += 1;
        stack.push(start);
        on_stack[start] = true;
        while let Some(&(node, position)) = calls.last() {
            if let Some(edge) = edges[node].get(position) {
                calls.last_mut().expect("a call is pending").1 += 1;
                let to = edge.to;
                if order[to] == UNVISITED {
                    order[to] = next_order;
                    lowest[to] = next_order;
                    next_order += 1;
                    stack.push(to);
                    on_stack[to] = true;
                    calls.push((to, 0));
                } else if on_stack[to] {
                    lowest[node] = lowest[node].min(order[to]);
                }
                continue;
            }
            calls.pop();
            if let Some(&(parent, _)) = calls.last() {
                lowest[parent] = lowest[parent].min(lowest[node]);
            }
            if lowest[node] == order[node] {
                let mut members = Vec::new();
                while let Some(member) = stack.pop() {
                    on_stack[member] = false;
                    members.push(member);
                    if member == node {
                        break;
                    }
                }
                components.push(members);
            }
        }
    }
    components
}

#[cfg(test)]
mod tests;
