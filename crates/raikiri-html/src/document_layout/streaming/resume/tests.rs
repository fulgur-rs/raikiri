use std::cell::RefCell;
use std::rc::Rc;

use super::super::*;
use crate::document_layout::Page;
use crate::document_layout::layout_resumed;
use crate::layout;
use crate::render::ResumePoint;

/// What a page shows: its name, every fragment with its geometry and
/// position among the node's fragments, its text runs and its margin
/// boxes, and the paint transforms of the boxes it places. A box that
/// continues on later pages is left open on a delivered page, so only the
/// top of its content box is compared.
fn digest(page: &Page<'_>) -> String {
    let mut out = format!("page {} {:?}\n", page.index(), page.name());
    for fragment in page.fragments() {
        let rect = fragment.rect();
        out.push_str(&format!(
            "{:?} {:?} {} last={:?} lines={:?} [{} {} {} {}] content={:?}\n",
            fragment.node(),
            fragment.kind(),
            fragment.fragment_index(),
            fragment.is_last_fragment(),
            fragment.line_range(),
            rect.x,
            rect.y,
            rect.width,
            rect.height,
            fragment
                .content_rect()
                .map(|content| (content.x, content.y, content.width)),
        ));
    }
    for fragment in page.fragments() {
        if let Some(transform) = page
            .paint_transform(fragment.node())
            .filter(|transform| *transform != raikiri_traits::PaintTransform::IDENTITY)
        {
            out.push_str(&format!("transform {:?} {transform:?}\n", fragment.node()));
        }
    }
    for run in page.text_runs() {
        out.push_str(&format!(
            "run {:?} {:?} ({} {})\n",
            run.source, run.text, run.origin.0, run.origin.1
        ));
    }
    out.push_str(&format!("margins {:?}\n", page.margin_boxes()));
    out
}

/// Pages a sink saw, as digests.
#[derive(Clone, Default)]
struct Digests(Rc<RefCell<Vec<String>>>);

impl PageSink for Digests {
    type Output = StreamSummary;

    fn page(
        &mut self,
        page: StreamPage<'_>,
        _events: Vec<ConsumerPropertyEvent>,
    ) -> std::io::Result<()> {
        self.0.borrow_mut().push(digest(&page.page()));
        Ok(())
    }

    fn finish(self, summary: StreamSummary) -> std::io::Result<StreamSummary> {
        Ok(summary)
    }
}

/// The anchors of paragraphs `p0` to `p59`.
fn paragraph_anchors(anchors: &AnchorIndex) -> Vec<String> {
    (0..60)
        .map(|index| format!("{:?}", anchors.get(&format!("p{index}"))))
        .collect()
}

fn batch_document(html: &str) -> (HtmlDocument, DocumentLayout) {
    let resources = RenderResources::new();
    let document = crate::parse_html_with_resources(html.as_bytes(), &resources).expect("parse");
    let LayoutStatus::Completed(laid_out) = layout(
        &document,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .expect("layout") else {
        panic!("aborted");
    };
    (document, laid_out)
}

/// Page digests and paragraph anchors of a batch layout.
fn batch(html: &str) -> (Vec<String>, Vec<String>) {
    let (_, laid_out) = batch_document(html);
    (
        laid_out.pages().map(|page| digest(&page)).collect(),
        paragraph_anchors(laid_out.anchors()),
    )
}

/// Stream `html` in `chunk`-byte pieces with a checkpoint after each.
/// Returns the page digests, the summary and how many layouts resumed.
fn stream(html: &str, chunk: usize) -> (Vec<String>, StreamSummary, usize) {
    let resources = RenderResources::new();
    let pages = Digests::default();
    let mut stream = StreamingLayout::new(
        &resources,
        PageDefaults::default(),
        LayoutConfig::default(),
        pages.clone(),
    )
    .checkpoint_bytes(chunk);
    for piece in html.as_bytes().chunks(chunk) {
        stream.feed(piece).expect("feed");
    }
    let resumed = stream.settings.resumed.get();
    let StreamStatus::Completed(summary) = stream.finish().expect("finish") else {
        panic!("aborted");
    };
    let pages = pages.0.borrow().clone();
    (pages, summary, resumed)
}

/// Whether `left` and `right` read the same, with their numbers equal up to
/// the noise a relayout from another origin adds to coordinates.
fn same(left: &str, right: &str) -> bool {
    fn parts(text: &str) -> Vec<Result<f32, &str>> {
        let mut parts = Vec::new();
        let mut rest = text;
        while !rest.is_empty() {
            let numeric = |c: char| c.is_ascii_digit() || c == '.';
            // A sign belongs to the number after it: noise around zero can
            // flip it.
            let signed = rest
                .strip_prefix('-')
                .is_some_and(|tail| tail.starts_with(|c: char| c.is_ascii_digit()));
            let end = if signed || rest.starts_with(|c: char| c.is_ascii_digit()) {
                let digits = usize::from(signed);
                rest[digits..]
                    .find(|c: char| !numeric(c))
                    .map_or(rest.len(), |end| end + digits)
            } else {
                rest.char_indices()
                    .find(|&(index, c)| {
                        c.is_ascii_digit()
                            || (c == '-'
                                && rest[index + 1..].starts_with(|c: char| c.is_ascii_digit()))
                    })
                    .map_or(rest.len(), |(index, _)| index)
            };
            let (part, tail) = rest.split_at(end);
            parts.push(part.parse::<f32>().map_err(|_| part));
            rest = tail;
        }
        parts
    }
    let (left, right) = (parts(left), parts(right));
    left.len() == right.len()
        && left.iter().zip(&right).all(|pair| match pair {
            (Ok(left), Ok(right)) => (left - right).abs() <= 0.01,
            (left, right) => left == right,
        })
}

/// Streamed pages and anchors equal the batch layout's, and some layouts
/// resumed.
fn assert_resumes_like_batch(html: &str) {
    let resumed = assert_streams_like_batch(html);
    assert!(resumed > 0, "no layout resumed");
}

/// Streamed pages and anchors equal the batch layout's. Returns how many
/// layouts resumed.
fn assert_streams_like_batch(html: &str) -> usize {
    let (expected, anchors) = batch(html);
    assert!(expected.len() > 4, "the fixture spans several pages");
    let (pages, summary, resumed) = stream(html, 2048);
    assert_eq!(pages.len(), expected.len());
    for (streamed, batch) in pages.iter().zip(&expected) {
        assert!(
            same(streamed, batch),
            "streamed:\n{streamed}\nbatch:\n{batch}"
        );
    }
    let streamed = paragraph_anchors(&summary.anchors);
    assert!(
        streamed
            .iter()
            .zip(&anchors)
            .all(|(left, right)| same(left, right)),
        "streamed {streamed:?}, batch {anchors:?}"
    );
    resumed
}

fn paragraphs(count: usize, words: usize) -> String {
    let mut html = String::new();
    for paragraph in 0..count {
        html.push_str(&format!("<p id=p{paragraph}>Paragraph {paragraph}. "));
        for word in 0..words {
            html.push_str(&format!("w{word} "));
        }
        html.push_str("</p>\n");
    }
    html
}

#[test]
fn plain_paragraphs_resume_like_batch() {
    let html = format!("<!doctype html><body>{}</body>", paragraphs(90, 60));
    assert_resumes_like_batch(&html);
}

#[test]
fn nested_sections_resume_like_batch() {
    let mut html = String::from(
        "<!doctype html><style>section { border: 2px solid; padding: 4px; min-height: 0 } \
         p::before { content: '> ' } \
         h2 { break-after: avoid }</style><body>",
    );
    for section in 0..16 {
        html.push_str(&format!("<section><h2>Section {section}</h2>"));
        html.push_str(&paragraphs(6, 50));
        html.push_str("</section>");
    }
    html.push_str("</body>");
    assert_resumes_like_batch(&html);
}

#[test]
fn list_numbers_and_page_counters_resume_like_batch() {
    let mut html = String::from(
        "<!doctype html><style>@page { @bottom-center { content: counter(page) } } \
         h2 { counter-increment: chapter } h2::before { content: counter(chapter) '. ' }\
         </style><body>",
    );
    for chapter in 0..6 {
        html.push_str(&format!("<h2>Chapter {chapter}</h2><ol>"));
        for item in 0..20 {
            html.push_str(&format!("<li>Item {item} of a list long enough to wrap "));
            html.push_str(&"word ".repeat(20));
            html.push_str("</li>");
        }
        html.push_str("</ol>");
    }
    html.push_str("</body>");
    assert_resumes_like_batch(&html);
}

#[test]
fn named_pages_sides_and_strings_resume_like_batch() {
    let mut html = String::from(
        "<!doctype html><style>@page :left { margin-left: 2cm } \
         @page :right { margin-right: 2cm } @page wide { size: A4 landscape } \
         .wide { page: wide } @page { @top-center { content: string(title) } } \
         h2 { string-set: title content() }</style><body>",
    );
    for chapter in 0..6 {
        let class = if chapter % 3 == 2 { " class=wide" } else { "" };
        html.push_str(&format!("<div{class}><h2>Chapter {chapter}</h2>"));
        html.push_str(&paragraphs(24, 60));
        html.push_str("</div>");
    }
    html.push_str("</body>");
    assert_resumes_like_batch(&html);
}

/// A box turned about its transform origin, by default its center, is not
/// delivered before its whole height is known.
#[test]
fn boxes_turned_about_their_height_stream_like_batch() {
    let html = format!(
        "<!doctype html><body>{}<section style='transform: rotate(1deg)'>{}</section>{}</body>",
        paragraphs(15, 60),
        paragraphs(45, 60),
        paragraphs(30, 60)
    );
    assert_streams_like_batch(&html);
}

#[test]
fn target_counters_lay_out_the_whole_document() {
    // A custom property can supply the function through `var()` too.
    for style in [
        "a::after { content: target-counter('#p50', page) }",
        "a { --to: target-counter('#p50', page) } a::after { content: var(--to) }",
        "a::after { content: var(--to) }",
    ] {
        let html = format!(
            "<!doctype html><style>{style}</style><body>\
             <a href='#p50' style=\"--to: target-counter('#p50', page)\">to</a>{}</body>",
            paragraphs(60, 60)
        );
        let (expected, _) = batch(&html);
        let (pages, _, resumed) = stream(&html, 2048);
        assert_eq!(pages, expected, "{style}");
        assert_eq!(resumed, 0, "{style}");
    }
}

#[test]
fn fixed_height_ancestors_lay_out_the_whole_document() {
    let html = format!(
        "<!doctype html><body><div style='height: 6000px'>{}</div></body>",
        paragraphs(60, 60)
    );
    let (expected, _) = batch(&html);
    let (pages, _, resumed) = stream(&html, 2048);
    assert_eq!(pages, expected);
    assert_eq!(resumed, 0);
}

#[test]
fn layouts_resume_after_a_late_stamp_is_left_out() {
    let head = format!(
        "<!doctype html><body style='position: relative'>{}",
        paragraphs(60, 60)
    );
    let stamp = "<div style='position: absolute; top: 0'>stamp</div>";
    let tail = format!("{}</body>", paragraphs(40, 60));
    let resources = RenderResources::new();
    let pages = Digests::default();
    let mut stream = StreamingLayout::new(
        &resources,
        PageDefaults::default(),
        LayoutConfig::default(),
        pages,
    )
    .checkpoint_bytes(2048);
    for piece in head.as_bytes().chunks(2048) {
        stream.feed(piece).expect("feed");
    }
    stream.feed(stamp.as_bytes()).expect("feed");
    // The stamp lands on the first page, already delivered, and is left out.
    let before = stream.settings.resumed.get();
    for piece in tail.as_bytes().chunks(2048) {
        stream.feed(piece).expect("feed");
    }
    assert!(
        !stream.progress.hidden_late.is_empty(),
        "the stamp is left out"
    );
    assert!(
        stream.settings.resumed.get() > before,
        "layouts after the stamp resume"
    );
}

#[test]
fn one_long_paragraph_lays_out_the_whole_document() {
    // Every page starts inside the one paragraph, so nothing lies wholly
    // before a page start to leave out.
    let mut html = String::from("<!doctype html><body><p>");
    for word in 0..6000 {
        html.push_str(&format!("w{word} "));
    }
    html.push_str("</p></body>");
    let (expected, _) = batch(&html);
    let (pages, _, resumed) = stream(&html, 2048);
    assert_eq!(pages, expected);
    assert_eq!(resumed, 0);
}

/// The root element's border box on every page, in the order the sink saw
/// the pages.
#[derive(Clone, Default)]
struct RootBoxes(Rc<RefCell<Vec<raikiri_traits::PaintRect>>>);

impl PageSink for RootBoxes {
    type Output = StreamSummary;

    fn page(
        &mut self,
        page: StreamPage<'_>,
        _events: Vec<ConsumerPropertyEvent>,
    ) -> std::io::Result<()> {
        let root = page.page().root_box().expect("a root box");
        self.0.borrow_mut().push(root.border_box);
        Ok(())
    }

    fn finish(self, summary: StreamSummary) -> std::io::Result<StreamSummary> {
        Ok(summary)
    }
}

/// What streaming `html` in `chunk`-byte pieces delivered of the root box.
struct StreamedRoots {
    /// The root box on each page.
    boxes: Vec<raikiri_traits::PaintRect>,
    /// How many layouts resumed after delivered pages.
    resumed: usize,
    /// How many pages were delivered before the input ended.
    early: u32,
}

fn stream_root_boxes(html: &str, chunk: usize) -> StreamedRoots {
    let resources = RenderResources::new();
    let roots = RootBoxes::default();
    let mut stream = StreamingLayout::new(
        &resources,
        PageDefaults::default(),
        LayoutConfig::default(),
        roots.clone(),
    )
    .checkpoint_bytes(chunk);
    for piece in html.as_bytes().chunks(chunk) {
        stream.feed(piece).expect("feed");
    }
    let early = stream.progress.delivered;
    let resumed = stream.settings.resumed.get();
    let StreamStatus::Completed(_) = stream.finish().expect("finish") else {
        panic!("aborted");
    };
    let boxes = roots.0.borrow().clone();
    StreamedRoots {
        boxes,
        resumed,
        early,
    }
}

/// The root element's border box on every page of a batch layout.
fn batch_root_boxes(html: &str) -> Vec<raikiri_traits::PaintRect> {
    let resources = RenderResources::new();
    let doc = crate::parse_html_with_resources(html.as_bytes(), &resources).expect("parse");
    let LayoutStatus::Completed(laid_out) = layout(
        &doc,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .expect("layout") else {
        panic!("aborted");
    };
    laid_out
        .pages()
        .map(|page| page.root_box().expect("a root box").border_box)
        .collect()
}

/// Several pages of paragraphs under `canvas` as the style of the document.
fn long_document(canvas: &str) -> String {
    format!(
        "<!doctype html><style>{canvas}</style><body>{}</body>",
        paragraphs(90, 60)
    )
}

/// The streamed root boxes equal the batch layout's: their start and
/// width, and with `whole_height` their height too.
fn assert_root_boxes_like_batch(html: &str, whole_height: bool) -> StreamedRoots {
    let expected = batch_root_boxes(html);
    assert!(expected.len() > 4, "the fixture spans several pages");
    let streamed = stream_root_boxes(html, 2048);
    assert_eq!(streamed.boxes.len(), expected.len());
    for (index, (streamed, batch)) in streamed.boxes.iter().zip(&expected).enumerate() {
        let shown = |rect: &raikiri_traits::PaintRect| {
            let height = if whole_height { rect.height } else { 0.0 };
            (rect.x, rect.y, rect.width, height)
        };
        assert_eq!(shown(streamed), shown(batch), "root box on page {index}");
    }
    streamed
}

/// A canvas image the size of the root's box is not delivered before the
/// whole height of the root is known.
#[test]
fn a_canvas_gradient_over_the_root_streams_like_batch() {
    let html = long_document("html { background: linear-gradient(red, blue) }");
    let streamed = assert_root_boxes_like_batch(&html, true);
    assert_eq!(streamed.early, 0);
}

/// The body's background reaches the canvas when the root has none.
#[test]
fn a_canvas_gradient_from_the_body_streams_like_batch() {
    let html = long_document("body { background: linear-gradient(red, blue) }");
    let streamed = assert_root_boxes_like_batch(&html, true);
    assert_eq!(streamed.early, 0);
}

/// Tiles start from the top of the root's box, which a layout resumed after
/// the delivered pages would place at its own start.
#[test]
fn a_tiled_canvas_image_streams_like_batch_without_resuming() {
    let html = long_document(
        "html { background: linear-gradient(red 50%, blue 50%); background-size: 100px 30px }",
    );
    // The tiles do not take the root's height, which the early pages only
    // know in part.
    let streamed = assert_root_boxes_like_batch(&html, false);
    assert_eq!(streamed.resumed, 0);
    assert!(streamed.early > 0, "the pages are delivered as they end");
}

/// A canvas image fixed to the page area, and a canvas that shows only a
/// color, do not use the root's box.
#[test]
fn a_canvas_that_ignores_the_root_box_still_resumes() {
    for canvas in [
        "html { background: linear-gradient(red, blue) fixed }",
        "html { background: #def }",
    ] {
        let streamed = stream_root_boxes(&long_document(canvas), 2048);
        assert!(streamed.resumed > 0, "{canvas}");
        assert!(streamed.early > 0, "{canvas}");
    }
}

/// The parsed `html`, and the first page start at or after page `page`
/// that its batch layout could resume at.
fn resume_point_of(html: &str, page: u32) -> (HtmlDocument, ResumePoint) {
    let (document, laid_out) = batch_document(html);
    let point = (1..laid_out.page_count())
        .filter(|&index| index >= page)
        .find_map(|index| {
            let names: Vec<_> = laid_out
                .pages()
                .take(index as usize)
                .map(|page| page.name().map(str::to_owned))
                .collect();
            resume_point(&document, &laid_out, index, &names)
        })
        .expect("a page start to resume at");
    (document, point)
}

fn resumed_layout(
    document: &HtmlDocument,
    point: &ResumePoint,
    config: LayoutConfig,
) -> Result<Option<LayoutStatus>, RenderError> {
    let resources = RenderResources::new();
    layout_resumed(
        document,
        PageDefaults::default(),
        config,
        LayoutOptions::new().resources(&resources),
        Some(point),
    )
}

#[test]
fn a_uniform_resume_reuses_measured_paragraphs_in_one_scheduled_pass() {
    // Body padding keeps the measuring pass necessary.
    let html = format!(
        "<!doctype html><body style='padding-top:4px'>{}</body>",
        paragraphs(40, 60)
    );
    let (document, point) = resume_point_of(&html, 1);
    let passes = &crate::render::continuation::SCHEDULE_PASSES;
    passes.set(0);
    let Some(LayoutStatus::Completed(layout)) =
        resumed_layout(&document, &point, LayoutConfig::default()).expect("layout")
    else {
        panic!("expected a resumed layout");
    };
    assert!(layout.page_count() > point.first_page + 1);
    let (copy, _) = layout.out.layout_for_page(point.first_page);
    assert_eq!(
        copy.ifc_last_build(),
        Some(raikiri_dom::IfcBuildMode::Retained)
    );
    assert_eq!(passes.get(), 1);
}

#[test]
fn resumed_pages_follow_the_actual_heights_and_length_of_the_document() {
    for css in [
        "@page :left { margin-bottom: 5cm }",
        "p { margin: 0; break-before: page }",
        "p { page: report }",
    ] {
        let html = format!(
            "<!doctype html><style>{css}</style><body>{}</body>",
            paragraphs(40, 60)
        );
        let (expected, _) = batch(&html);
        let (document, point) = resume_point_of(&html, 1);
        let Some(LayoutStatus::Completed(layout)) =
            resumed_layout(&document, &point, LayoutConfig::default()).expect("layout")
        else {
            panic!("expected a resumed layout for {css}");
        };
        assert_eq!(layout.page_count() as usize, expected.len());
        let (copy, cascade) = layout.out.layout_for_page(point.first_page);
        if cascade
            .page_values
            .iter()
            .any(|value| matches!(value, raikiri_style::property::PageValue::Named(_)))
        {
            assert_ne!(
                copy.ifc_last_build(),
                Some(raikiri_dom::IfcBuildMode::Retained)
            );
        }
        for page in layout.pages().skip(point.first_page as usize) {
            assert!(
                same(&digest(&page), &expected[page.index() as usize]),
                "{css}, page {}",
                page.index()
            );
        }
    }
}

#[test]
fn a_page_start_the_relayout_misses_is_not_resumed() {
    let html = format!("<!doctype html><body>{}</body>", paragraphs(40, 60));
    let (document, mut point) = resume_point_of(&html, 1);
    point.start.offset += 37.0;
    let status = resumed_layout(&document, &point, LayoutConfig::default()).expect("layout");
    assert!(status.is_none());
}

#[test]
fn a_resumed_layout_reports_the_page_limit() {
    let html = format!("<!doctype html><body>{}</body>", paragraphs(40, 60));
    let (document, point) = resume_point_of(&html, 1);
    let config = LayoutConfig::builder()
        .limits(
            raikiri_traits::RenderLimits::builder()
                .max_document_pages(Some(point.first_page + 1))
                .build(),
        )
        .build();
    let result = resumed_layout(&document, &point, config);
    assert!(
        matches!(
            result,
            Err(RenderError::LimitExceeded {
                kind: raikiri_traits::LimitKind::Pages,
                ..
            })
        ),
        "{:?}",
        result.err()
    );
}

/// The elements a layout of `html` can leave out before the element with
/// id `target`.
fn skipped_before_target(html: &str) -> Option<Vec<usize>> {
    let resources = RenderResources::new();
    let document = crate::parse_html_with_resources(html.as_bytes(), &resources).expect("parse");
    let LayoutStatus::Completed(laid_out) = layout(
        &document,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .expect("layout") else {
        panic!("aborted");
    };
    let dom = &document.uncascaded.dom;
    let target = (0..dom.node_count())
        .find(|&id| {
            dom.get_node(id)
                .and_then(|node| node.attribute("id"))
                .is_some_and(|id| id == "target")
        })
        .expect("target");
    let (layout_document, _) = laid_out.out.layout_for_page(0);
    super::skipped_before(dom, layout_document, &document.cascade, target)
}

#[test]
fn only_ancestors_sized_by_their_content_let_content_be_left_out() {
    let wrapped = |style: &str| {
        format!(
            "<!doctype html><body><p>before</p><div style='{style}'><p>a</p><p id=target>b</p></div></body>"
        )
    };
    let skipped = skipped_before_target(&wrapped("")).expect("left out");
    assert!(skipped.len() >= 2, "{skipped:?}");
    assert!(skipped_before_target(&wrapped("min-height: 0")).is_some());
    assert!(skipped_before_target(&wrapped("height: 300px")).is_none());
    assert!(skipped_before_target(&wrapped("min-height: 300px")).is_none());
    assert!(skipped_before_target(&wrapped("display: flex")).is_none());
}

/// The elements whose consumer property events a sink saw, in order.
#[derive(Clone, Default)]
struct Events(Rc<RefCell<Vec<NodeId>>>);

impl PageSink for Events {
    type Output = StreamSummary;

    fn page(
        &mut self,
        _page: StreamPage<'_>,
        events: Vec<ConsumerPropertyEvent>,
    ) -> std::io::Result<()> {
        self.0
            .borrow_mut()
            .extend(events.into_iter().map(|event| event.node_id));
        Ok(())
    }

    fn finish(self, summary: StreamSummary) -> std::io::Result<StreamSummary> {
        Ok(summary)
    }
}

#[test]
fn events_of_elements_spanning_delivered_pages_arrive_once() {
    for prefix in ["", "<header style='position:running(book)'>A</header>"] {
        check_spanning_events(prefix);
    }
}

fn check_spanning_events(prefix: &str) {
    let mut html = format!("<!doctype html><body>{prefix}");
    for _ in 0..3 {
        html.push_str("<section style='bookmark-level: 1'>");
        html.push_str(&paragraphs(40, 50));
        html.push_str("</section>");
    }
    html.push_str("</body>");
    let resources = RenderResources::new();
    let registrations = [ConsumerPropertyRegistration::integer("bookmark-level")];
    let events = Events::default();
    let mut stream = StreamingLayout::new(
        &resources,
        PageDefaults::default(),
        LayoutConfig::default(),
        events.clone(),
    )
    .consumer_properties(&registrations)
    .checkpoint_bytes(2048);
    for piece in html.as_bytes().chunks(2048) {
        stream.feed(piece).expect("feed");
    }
    assert!(stream.settings.resumed.get() > 0, "no layout resumed");
    let StreamStatus::Completed(summary) = stream.finish().expect("finish") else {
        panic!("aborted");
    };
    assert!(summary.page_count > 6, "sections span several pages");
    let seen = events.0.borrow();
    let mut distinct = seen.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(seen.len(), 3, "{seen:?}");
    assert_eq!(distinct.len(), 3, "{seen:?}");
    assert_eq!(*seen, distinct);
    assert!(summary.unplaced_events.is_empty());
}

#[test]
fn a_box_that_begins_in_columns_on_a_page_does_not_cross_it() {
    let mut words = String::new();
    for word in 0..400 {
        words.push_str(&format!("w{word} "));
    }
    let html = format!(
        "<!doctype html><body><p>before</p>\
         <div style='columns: 2; break-before: page'><p id=target>{words}</p></div></body>"
    );
    let resources = RenderResources::new();
    let document = crate::parse_html_with_resources(html.as_bytes(), &resources).expect("parse");
    let LayoutStatus::Completed(laid_out) = layout(
        &document,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .expect("layout") else {
        panic!("aborted");
    };
    let dom = &document.uncascaded.dom;
    let target = (0..dom.node_count())
        .find(|&id| {
            dom.get_node(id)
                .and_then(|node| node.attribute("id"))
                .is_some_and(|id| id == "target")
        })
        .expect("target");
    let page = laid_out.page_at(1);
    let pieces: Vec<u32> = page
        .fragments()
        .filter(|fragment| fragment.node().0 as usize == target)
        .map(|fragment| fragment.fragment_index())
        .collect();
    assert!(
        pieces.len() > 1,
        "the paragraph fills both columns: {pieces:?}"
    );
    let (layout_document, _) = laid_out.out.layout_for_page(1);
    assert!(
        layout_document
            .crossing_boxes(1)
            .iter()
            .all(|crossing| crossing.node.0 as usize != target)
    );
}

/// Loads every image but `broken.png`, and `flaky.png` only once `flaky`
/// is cleared.
struct FlakyResolver {
    flaky: std::sync::atomic::AtomicBool,
}

impl raikiri_traits::ReplacedResolver for FlakyResolver {
    fn resolve(
        &self,
        request: raikiri_traits::ResolverRequest<'_>,
    ) -> Result<raikiri_traits::ResolvedIntrinsic, raikiri_traits::ResolverError> {
        let path = request.url().path();
        let fails = path.ends_with("broken.png")
            || (path.ends_with("flaky.png")
                && self.flaky.load(std::sync::atomic::Ordering::SeqCst));
        let disposition = if fails {
            raikiri_traits::ResolveDisposition::Fallback {
                reason: "unavailable".to_owned(),
            }
        } else {
            raikiri_traits::ResolveDisposition::Ok
        };
        Ok(raikiri_traits::ResolvedIntrinsic::new(
            raikiri_traits::IntrinsicBox::new(20.0, 20.0),
            disposition,
        ))
    }
}

/// The image URLs whose fallback a summary reports.
fn image_fallbacks(summary: &StreamSummary) -> Vec<String> {
    summary
        .warnings
        .iter()
        .filter_map(|warning| match &warning.kind {
            raikiri_traits::WarningKind::ResourceFallback {
                kind: raikiri_traits::ResourceKind::Image,
                url: Some(url),
            } => Some(url.path().to_owned()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_resumed_layout_reports_the_resources_of_delivered_pages_as_last_loaded() {
    let image = |name: &str| {
        format!("<img style='width: 20px; height: 20px' src='https://example.invalid/{name}'>")
    };
    let mut html = String::from("<!doctype html><body>");
    html.push_str(&format!("<p>{}</p>", image("broken.png")));
    html.push_str(&format!("<p>{}</p>", image("flaky.png")));
    // Guarantee multiple pages even when fallback fonts fit each paragraph on one line.
    html.push_str(&paragraphs(120, 60).replace("<p ", "<p style='line-height:24px' "));
    html.push_str("</body>");
    let resolver = FlakyResolver {
        flaky: std::sync::atomic::AtomicBool::new(true),
    };
    let resources = RenderResources::new().replaced_resolver(&resolver);
    let mut stream = StreamingLayout::new(
        &resources,
        PageDefaults::default(),
        LayoutConfig::default(),
        Digests::default(),
    )
    .checkpoint_bytes(2048);
    let mut pieces = html.as_bytes().chunks(2048);
    // The first layout fails to load the flaky image before its page is
    // final; every later one loads it.
    stream.feed(pieces.next().expect("input")).expect("feed");
    assert_eq!(
        stream.progress.delivered, 0,
        "the images' page is not delivered yet"
    );
    resolver
        .flaky
        .store(false, std::sync::atomic::Ordering::SeqCst);
    for piece in pieces {
        stream.feed(piece).expect("feed");
    }
    assert!(stream.settings.resumed.get() > 0, "no layout resumed");
    let StreamStatus::Completed(summary) = stream.finish().expect("finish") else {
        panic!("aborted");
    };
    assert_eq!(image_fallbacks(&summary), ["/broken.png"]);
}

/// `count` boxes `height` tall, each ended by a page break, in a document
/// whose pages are 100px tall, under the rules `style`, and with enough
/// comments between them for the document to arrive in several chunks.
fn boxes_ending_pages(style: &str, height: u32, count: usize) -> String {
    let mut boxes = String::new();
    for index in 0..count {
        boxes.push_str(&format!(
            "<div id=p{index}></div><!-- {} -->\n",
            "x".repeat(900)
        ));
    }
    format!(
        "<!doctype html><style>@page {{ size: 100px 100px; margin: 0 }} body {{ margin: 0 }} \
         div {{ height: {height}px; break-after: page }} {style}</style><body>{boxes}</body>"
    )
}

#[test]
fn space_above_the_first_box_costs_no_streamed_pages() {
    // A relayout after delivered pages begins with a short page that stands
    // in for the space above the first box. The break after that box has to
    // open the page after the one it is on, or each relayout loses a page.
    for style in [
        "html { margin-top: 5px }",
        "html { border-top: 5px solid }",
        "body { padding-top: 5px }",
    ] {
        for height in [90, 95, 100] {
            let html = boxes_ending_pages(style, height, 40);
            let resumed = assert_streams_like_batch(&html);
            assert!(resumed > 0, "no layout resumed: {style} {height}");
        }
    }
}

#[test]
fn a_box_sized_by_its_content_streams_like_batch() {
    // The 500px box gives the wrapper its width. A layout that left it out
    // would lay the paragraphs after it out in a narrower wrapper.
    let wrong: Vec<String> = [
        "width: fit-content",
        "width: max-content",
        "width: min-content",
        "width: fit-content(600px)",
        "min-width: max-content; width: 100px",
        "max-width: min-content",
    ]
    .into_iter()
    .filter_map(|style| {
        let html = format!(
            "<div style='{style}'><div style='width:500px;height:20px'>wide</div>{}</div>{}",
            paragraphs(300, 3),
            paragraphs(40, 3)
        );
        let (expected, _) = batch(&html);
        let (pages, _, _) = stream(&html, 2048);
        if pages.len() != expected.len() {
            return Some(format!(
                "{style}: {} pages for {}",
                pages.len(),
                expected.len()
            ));
        }
        pages
            .iter()
            .zip(&expected)
            .position(|(streamed, batch)| !same(streamed, batch))
            .map(|page| format!("{style}: page {page} differs"))
    })
    .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Boxes beside floats that end before the boxes' later pages are laid out
/// again, as many times in a streamed layout as in a batch one, so the
/// streamed layouts stop resuming once one of them was laid out again.
#[test]
fn boxes_beside_ended_floats_stream_like_batch() {
    let mut html = String::from("<!doctype html><body>");
    for section in 0..12 {
        html.push_str(&format!(
            "<section style='break-before: page'>\
             <div style='float: left; width: 200px; height: 100px'></div>\
             <div style='overflow: hidden'>{}</div></section>",
            paragraphs(1, 900).replace("<p id=p0>", &format!("<p id=p{section}>"))
        ));
    }
    html.push_str("</body>");
    let (expected, _) = batch(&html);
    let (pages, summary, resumed) = stream(&html, 2048);
    assert!(expected.len() > 12, "every box goes on to another page");
    assert_eq!(pages.len(), expected.len());
    for (streamed, batch) in pages.iter().zip(&expected) {
        assert!(
            same(streamed, batch),
            "streamed:\n{streamed}\nbatch:\n{batch}"
        );
    }
    assert_eq!(resumed, 0);
    let limits = summary
        .warnings
        .iter()
        .filter(|warning| {
            matches!(
                warning.kind,
                raikiri_traits::WarningKind::FloatRelayoutLimitReached
            )
        })
        .count();
    assert_eq!(limits, 1);
}

#[test]
fn plain_block_resume_avoids_measuring_the_remaining_paragraphs() {
    let passes = &crate::render::continuation::MEASURE_PASSES;
    for (css, paragraph, measured) in [
        ("", "<p>Hello</p>", false),
        (
            "p:first-child::after { content: '!' }",
            "<p>Hello</p>",
            false,
        ),
        (
            "p:last-child::before { content: '!' }",
            "<p>Hello</p>",
            false,
        ),
        ("p::after { content: '!' }", "<p>Hello</p>", true),
        ("body::before { content: '!' }", "<p>Hello</p>", true),
        ("", "<p>Hello</p>\n", false),
        ("body { padding-top: 4px }", "<p>Hello</p>", true),
        ("p { margin-top: 5% }", "<p>Hello</p>", true),
        (
            "span { color:red; letter-spacing:1px }",
            "<p>Hello <span>one</span> and <span>two</span>.</p>",
            false,
        ),
        (
            "span::after { content:'!' }",
            "<p>Hello <span>world</span></p>",
            true,
        ),
        (
            "span { display:inline-block }",
            "<p>Hello <span>world</span></p>",
            true,
        ),
        (
            "span { position:relative }",
            "<p>Hello <span>world</span></p>",
            true,
        ),
        ("", "<p><span>Hello</span> world</p>", true),
        ("", "<p>Hello <span><span>world</span></span></p>", true),
        ("", "<p>Hello <em>world</em></p>", false),
        (
            "em { color:red; letter-spacing:1px }",
            "<p>Hello <span>one</span> and <em>two</em>.</p>",
            false,
        ),
        (
            "em::after { content:'!' }",
            "<p>Hello <em>world</em></p>",
            true,
        ),
        (
            "em { position:relative }",
            "<p>Hello <em>world</em></p>",
            true,
        ),
        (
            "em { display:inline-block }",
            "<p>Hello <em>world</em></p>",
            true,
        ),
        ("", "<p>Hello <em><span>world</span></em></p>", true),
        ("", "<p>Hello <strong>world</strong></p>", true),
        ("", "<section><p>Hello</p></section>", true),
    ] {
        let html = format!(
            "<!doctype html><style>@page{{size:300px 250px;margin:20px}}body{{font-size:12px}}p{{line-height:18px}}{css}</style><body>{}</body>",
            paragraph.repeat(60)
        );
        let (expected, _) = batch(&html);
        let (document, point) = resume_point_of(&html, 1);
        passes.set(0);
        let Some(LayoutStatus::Completed(layout)) =
            resumed_layout(&document, &point, LayoutConfig::default()).expect("layout")
        else {
            panic!("expected a resumed layout for {css}");
        };
        assert_eq!(passes.get(), usize::from(measured), "{css} {paragraph}");
        assert_eq!(layout.page_count() as usize, expected.len());
        for page in layout.pages().skip(point.first_page as usize) {
            assert!(
                same(&digest(&page), &expected[page.index() as usize]),
                "{css}, page {}",
                page.index()
            );
        }
    }
}

#[test]
fn long_uniform_resume_uses_one_pass_and_keeps_the_actual_page_count() {
    // Use integral page steps to isolate scheduling from rounding at large origins.
    let html = format!(
        "<!doctype html><style>@page{{size:600px 800px;margin:40px}}\
         p{{margin:0;break-before:page}}</style><body>{}</body>",
        paragraphs(530, 1)
    );
    let (expected, _) = batch(&html);
    let (document, point) = resume_point_of(&html, 260);
    let passes = &crate::render::continuation::SCHEDULE_PASSES;
    passes.set(0);
    let Some(LayoutStatus::Completed(layout)) =
        resumed_layout(&document, &point, LayoutConfig::default()).expect("layout")
    else {
        panic!("expected a resumed layout");
    };
    assert!(point.first_page >= 256);
    assert!(layout.page_count() - point.first_page > point.first_page);
    assert_eq!(layout.page_count() as usize, expected.len());
    for page in layout.pages().skip(point.first_page as usize) {
        assert!(
            same(&digest(&page), &expected[page.index() as usize]),
            "page {} actual {} expected {}",
            page.index(),
            digest(&page),
            expected[page.index() as usize]
        );
    }
    assert_eq!(passes.get(), 1);
}

#[test]
fn alternating_page_heights_can_extend_a_five_article_checkpoint() {
    let first = "<!doctype html><style>@page { size:240px 160px; margin:0 }\
        @page :left { size:180px 140px } body { margin:0; font:12px/18px serif }\
        article { height:150px; overflow:clip } article + article { break-before:page }\
        </style><body><article>A</article><article>B</article><article>C</article>\
        <article>D</article><article>E</article>";
    let rest = "<article>F</article><article>G</article>";
    let resources = RenderResources::new();
    let pages = Digests::default();
    let mut stream = StreamingLayout::new(
        &resources,
        PageDefaults::default(),
        LayoutConfig::default(),
        pages.clone(),
    );
    stream.feed(first.as_bytes()).expect("first five articles");
    stream.flush_pages().expect("five-article checkpoint");
    let delivered = pages.0.borrow().clone();
    assert!(!delivered.is_empty());
    stream.feed(rest.as_bytes()).expect("last two articles");
    let StreamStatus::Completed(summary) = stream.finish().expect("finish") else {
        panic!("aborted");
    };
    let (expected, _) = batch(&format!("{first}{rest}"));
    assert_eq!(summary.page_count, 13);
    assert_eq!(expected.len(), 13);
    assert!(expected.starts_with(&delivered));
    assert_eq!(*pages.0.borrow(), expected);
}

/// A page's width, height and text runs.
type SizedPage = (f32, f32, Vec<String>);

/// Each page's size and text.
#[derive(Clone, Default)]
struct PageSizes(Rc<RefCell<Vec<SizedPage>>>);

fn sized(page: &Page<'_>) -> SizedPage {
    let page_box = page.geometry().page_box;
    let texts = page
        .text_runs()
        .iter()
        .map(|run| run.text.to_string())
        .collect();
    (page_box.width, page_box.height, texts)
}

impl PageSink for PageSizes {
    type Output = StreamSummary;

    fn page(&mut self, page: StreamPage<'_>, _: Vec<ConsumerPropertyEvent>) -> std::io::Result<()> {
        self.0.borrow_mut().push(sized(&page.page()));
        Ok(())
    }

    fn finish(self, summary: StreamSummary) -> std::io::Result<StreamSummary> {
        Ok(summary)
    }
}

#[test]
fn alternating_page_sizes_settle_at_a_checkpoint_with_an_image() {
    // The first checkpoint ends inside the long comment, after five
    // cards. Each card but the first is cut at the foot of a short left
    // page, so every pass at a too short schedule found one more page.
    let resolver = FlakyResolver {
        flaky: std::sync::atomic::AtomicBool::new(false),
    };
    let resources = RenderResources::new().replaced_resolver(&resolver);
    for image in [
        "<img style='display:none'>",
        "<img width=8 height=8 src='https://example.invalid/a.png'>",
    ] {
        let mut cards: Vec<String> = (0..6)
            .map(|n| format!("<section>Card{n}</section>"))
            .collect();
        cards[0] = format!("<section>Card0{image}</section>");
        cards.insert(5, format!("<!--{}-->", "x".repeat(70 * 1024)));
        let html = format!(
            "<!doctype html><style>@page {{ size:400px 240px; margin:0 }}\
             @page :left {{ size:320px 200px }} body {{ margin:0 }}\
             section {{ height:220px; overflow:clip }}\
             section + section {{ break-before:page }}</style><body>{}",
            cards.concat()
        );
        let document =
            crate::parse_html_with_resources(html.as_bytes(), &resources).expect("parse");
        let LayoutStatus::Completed(laid_out) = layout(
            &document,
            PageDefaults::default(),
            LayoutConfig::default(),
            LayoutOptions::new().resources(&resources),
        )
        .expect("layout") else {
            panic!("aborted");
        };
        let expected: Vec<_> = laid_out.pages().map(|page| sized(&page)).collect();
        let pages = PageSizes::default();
        let mut stream = StreamingLayout::new(
            &resources,
            PageDefaults::default(),
            LayoutConfig::default(),
            pages.clone(),
        );
        for piece in html.as_bytes().chunks(1024) {
            stream.feed(piece).expect("feed");
        }
        let StreamStatus::Completed(summary) = stream.finish().expect("finish") else {
            panic!("aborted");
        };
        assert_eq!(summary.page_count, 11, "{image}");
        assert_eq!(*pages.0.borrow(), expected, "{image}");
        for (index, (width, height, texts)) in expected.iter().enumerate() {
            let size = if index % 2 == 0 {
                (400.0, 240.0)
            } else {
                (320.0, 200.0)
            };
            assert_eq!((*width, *height), size, "{image} page {index}");
            let card = [0, 1, 3, 5, 7, 9]
                .iter()
                .position(|&page| page == index)
                .map(|n| format!("Card{n}"));
            assert_eq!(texts.clone(), Vec::from_iter(card), "{image} page {index}");
        }
    }
}

#[test]
fn two_first_pass_pages_still_alternate_their_later_sides() {
    // The first pass at the first page's size finds two pages, a schedule
    // too short to repeat its left and right sizes on its own.
    let html = "<!doctype html><style>@page { size:400px 240px; margin:0 }\
        @page :left { size:320px 200px } body { margin:0 }\
        section { height:460px; overflow:clip }\
        </style><body><section>Card0<img style='display:none'></section>";
    let (_, laid_out) = batch_document(html);
    let pages: Vec<_> = laid_out.pages().map(|page| sized(&page)).collect();
    let sizes: Vec<_> = pages.iter().map(|(w, h, _)| (*w, *h)).collect();
    assert_eq!(sizes, [(400.0, 240.0), (320.0, 200.0), (400.0, 240.0)]);
    assert_eq!(pages[0].2, ["Card0"]);
}

#[test]
fn alternating_heights_keep_the_open_box_extent_at_each_checkpoint() {
    #[derive(Default)]
    struct Extents(Vec<f32>);
    impl PageSink for Extents {
        type Output = Vec<f32>;

        fn page(
            &mut self,
            page: StreamPage<'_>,
            _events: Vec<ConsumerPropertyEvent>,
        ) -> std::io::Result<()> {
            let page = page.page();
            assert_eq!(page.index() as usize, self.0.len());
            let height = page
                .fragments()
                .filter_map(|fragment| fragment.content_rect())
                .map(|rect| rect.height)
                .fold(0.0, f32::max);
            self.0.push(height);
            Ok(())
        }

        fn finish(self, summary: StreamSummary) -> std::io::Result<Self::Output> {
            assert_eq!(summary.page_count as usize, self.0.len());
            Ok(self.0)
        }
    }

    let resources = RenderResources::new();
    let mut stream = StreamingLayout::new(
        &resources,
        PageDefaults::default(),
        LayoutConfig::default(),
        Extents::default(),
    );
    let style = "<!doctype html><style>@page{size:420px 60px;margin:0}\
        @page:left{size:420px 40px}body,p{margin:0;font:12px/20px serif}\
        p{height:20px}</style><body><main>";
    // Supply exactly 27 rows per checkpoint-sized input chunk. A pair
    // of pages holds five rows. After six chunks, 64 pages are full.
    // The seventh completes another 11 before the open main grows again.
    for i in 0..8 {
        let mut piece = if i == 0 {
            style.to_owned()
        } else {
            String::new()
        };
        piece.push_str(&"<p></p> ".repeat(27));
        piece.push_str("<!--");
        piece.push_str(&" ".repeat(CHECKPOINT_BYTES - piece.len() - 3));
        piece.push_str("-->");
        stream.feed(piece.as_bytes()).unwrap();
        if i == 6 {
            assert_eq!(stream.progress.delivered, 75);
        }
    }
    let StreamStatus::Completed(heights) = stream.finish().unwrap() else {
        panic!("aborted");
    };
    assert_eq!(heights.len(), 87);
    assert_eq!(heights[64..75], [7.0 * 27.0 * 20.0; 11]);
    assert_eq!(heights[75..], [8.0 * 27.0 * 20.0; 12]);
}

#[test]
fn resuming_at_a_short_page_confirms_the_limit_with_both_page_heights() {
    let first = "<!doctype html><style>@page { size:240px 160px; margin:0 }\
        @page :left { size:240px 140px } body { margin:0; font:12px/18px serif }\
        article { height:90px; overflow:clip } article + article { break-before:page }\
        </style><body><article>A</article><article>B</article><article>C</article>\
        <article>D</article><article>E</article>";
    let rest = "<article style='height:430px'>F</article>";
    let (expected, _) = batch(&format!("{first}{rest}"));
    assert_eq!(expected.len(), 8);
    let resources = RenderResources::new();
    for limit in [8, 7] {
        let config = LayoutConfig::builder()
            .limits(
                raikiri_traits::RenderLimits::builder()
                    .max_document_pages(Some(limit))
                    .build(),
            )
            .build();
        let pages = Digests::default();
        let mut stream =
            StreamingLayout::new(&resources, PageDefaults::default(), config, pages.clone());
        stream.feed(first.as_bytes()).unwrap();
        stream.flush_pages().unwrap();
        let delivered = pages.0.borrow().clone();
        assert!(!delivered.is_empty());
        stream.feed(rest.as_bytes()).unwrap();
        if limit == 7 {
            assert!(matches!(
                stream.flush_pages(),
                Err(RenderError::LimitExceeded {
                    kind: raikiri_traits::LimitKind::Pages,
                    limit: 7,
                    actual: 8,
                })
            ));
            assert_eq!(*pages.0.borrow(), delivered);
            continue;
        }
        stream.flush_pages().expect("eight pages fit");
        assert!(stream.settings.resumed.get() > 0);
        let StreamStatus::Completed(summary) = stream.finish().unwrap() else {
            panic!("aborted");
        };
        assert_eq!(summary.page_count, 8);
        assert!(expected.starts_with(&delivered));
        assert_eq!(*pages.0.borrow(), expected);
    }
}

#[test]
fn alternating_widths_keep_streamed_groups_and_anchors_in_source_order() {
    let blocks: String = (0..40)
        .map(|id| {
            format!(
                "<section><p id=p{id}>Group {id}</p>\
                 <div>More text for the second cell.</div></section>"
            )
        })
        .collect();
    let html = format!(
        "<!doctype html><style>@page {{size:320px 240px;margin:10px}} @page :left{{margin-right:40px}} section{{display:grid;grid-template-columns:1fr 1fr;break-before:page}} p{{margin:0}}</style><body>{blocks}</body>"
    );
    assert_streams_like_batch(&html);
}

#[test]
fn alternating_paragraph_windows_resume_in_source_coordinates() {
    let rows: String = (0..300)
        .map(|i| format!("<p id=p{i}>Paragraph {i:08}</p>"))
        .collect();
    let html = format!(
        "<!doctype html><style>@page{{size:200px 200px;margin:0}} @page :left{{margin-right:50px}}body,p{{margin:0;font:12px/20px serif}}</style><body><main>{rows}</main>"
    );
    assert_resumes_like_batch(&html);
}

#[test]
fn nested_streamed_paragraphs_skip_measurement_and_repeated_scheduling() {
    for side in ["", "@page :left{margin-right:50px}"] {
        let html = format!(
            "<!doctype html><style>@page{{size:200px 100px;margin:0}}{side}body,p{{margin:0;font:12px/20px serif}}</style><body><main>{}</main>",
            "<p>Short</p>".repeat(450)
        );
        let (expected, _) = batch(&html);
        let (document, point) = resume_point_of(&html, 46);
        let measures = &crate::render::continuation::MEASURE_PASSES;
        let passes = &crate::render::continuation::SCHEDULE_PASSES;
        measures.set(0);
        passes.set(0);
        let Some(LayoutStatus::Completed(layout)) =
            resumed_layout(&document, &point, LayoutConfig::default()).unwrap()
        else {
            panic!("expected resume")
        };
        assert_eq!(measures.get(), 0);
        if side.is_empty() {
            assert_eq!(passes.get(), 1);
        }
        assert_eq!(layout.page_count() as usize, expected.len());
        for page in layout.pages().skip(point.first_page as usize) {
            assert!(
                same(&digest(&page), &expected[page.index() as usize]),
                "page {}",
                page.index()
            );
        }
    }
}

#[test]
fn alternating_windows_keep_wrapping_and_partial_paragraphs() {
    for css in ["", "p::before{content:'prefix '}", "main{padding-top:5px}"] {
        let html = format!(
            "<!doctype html><style>@page{{size:200px 100px;margin:0}} @page :left{{margin-right:50px;margin-bottom:10px}}body,p{{margin:0;font:12px/20px serif}}{css}</style><body><main>{}</main>",
            paragraphs(100, 10)
        );
        assert_streams_like_batch(&html);
    }
}

#[test]
fn window_resume_rejects_a_crossing_sibling_after_remapping() {
    let mut source = raikiri_dom::Document::new();
    let root = source.root_index();
    source.append_element(Some(root), "header", None::<&str>);
    let parent = source.append_element(Some(root), "main", None::<&str>);
    let sibling = source.append_element(Some(parent), "div", None::<&str>);
    let target = source.append_element(Some(parent), "p", None::<&str>);
    let window = source
        .extract_continuation(vec![root, parent, sibling, target])
        .unwrap();
    let owner = |node| {
        super::crossing_owner(
            &source,
            &window,
            target,
            raikiri_traits::NodeId(window.local_node_index(node).unwrap() as u64),
        )
    };
    assert_eq!(owner(parent), Some(raikiri_traits::NodeId(parent as u64)));
    assert_eq!(owner(sibling), None);
}

#[test]
fn a_vertical_body_cannot_restart_at_a_stream_checkpoint() {
    let prefix = format!(
        "<!doctype html><style>@page{{size:240px 150px;margin:0}}\
         @page:left{{size:190px 171px}}body,h2,p{{margin:0;font:12px/16px serif}}\
         body{{writing-mode:vertical-rl}}div{{display:flow-root}}\
         article+article{{break-before:page}}</style><div>{}",
        (0..7)
            .map(|i| format!("<article><h2>A{i}</h2><p>B{i}</p></article>"))
            .collect::<String>()
    );
    let resources = RenderResources::new();
    let pages = Digests::default();
    let mut config = LayoutConfig::default();
    config.limits.max_document_pages = Some(9);
    let mut stream =
        StreamingLayout::new(&resources, PageDefaults::default(), config, pages.clone())
            .checkpoint_bytes(prefix.len());
    stream.feed(prefix.as_bytes()).expect("checkpoint");
    stream.flush_pages().expect("flush");
    let delivered = pages.0.borrow().len();
    assert!(delivered > 0 && delivered < 7);
    stream.feed(b"<article>end</article></div>").expect("tail");
    let StreamStatus::Completed(summary) = stream.finish().expect("finish") else {
        panic!("aborted");
    };
    assert_eq!(summary.page_count, 8);
    let pages = pages.0.borrow();
    assert_eq!(pages.len(), 8);
    for (index, page) in pages.iter().enumerate() {
        assert!(page.starts_with(&format!("page {index} ")));
        let runs: Vec<_> = page
            .lines()
            .filter(|line| line.starts_with("run "))
            .collect();
        if index == 7 {
            assert_eq!(runs.len(), 1);
            assert!(runs[0].contains("\"end\""));
        } else {
            assert_eq!(runs.len(), 2);
            assert!(runs[0].contains(&format!("\"A{index}\"")));
            assert!(runs[1].contains(&format!("\"B{index}\"")));
        }
    }
}

#[test]
fn vertical_streams_keep_the_full_projection_of_crossing_boxes() {
    let html = format!(
        "<!doctype html><style>@page{{size:200px 400px;margin:20px}} :root{{writing-mode:vertical-rl}} body,p{{margin:0}} p{{break-before:page}}</style><body>{}</body>",
        paragraphs(120, 2)
    );
    let (expected, _) = batch(&html);
    let resources = RenderResources::new();
    let pages = Digests::default();
    let mut stream = StreamingLayout::new(
        &resources,
        PageDefaults::default(),
        LayoutConfig::default(),
        pages.clone(),
    )
    .checkpoint_bytes(2048);
    stream.feed(&html.as_bytes()[..2048]).unwrap();
    let first = pages.0.borrow().len();
    assert!(first > 0 && first < expected.len());
    assert!(stream.progress.resume.is_none());
    // The width of a vertical root grows while the parser is still feeding
    // it. Compare the complete boxes on pages emitted after the last feed.
    stream.feed(&html.as_bytes()[2048..]).unwrap();
    let delivered = pages.0.borrow().len();
    assert!(delivered < expected.len());
    assert!(matches!(
        stream.finish().unwrap(),
        StreamStatus::Completed(_)
    ));
    let actual = pages.0.borrow();
    assert_eq!(actual.len(), expected.len());
    for index in delivered..expected.len() {
        assert!(same(&actual[index], &expected[index]), "page {index}");
    }
}

#[test]
fn forced_breaks_and_floats_on_named_pages_resume_like_batch() {
    let mut html = String::from(
        "<!doctype html><style>@page { size: 320px 240px; margin: 10px } \
         @page chapter { margin-top: 20px } section { page: chapter; break-before: page } \
         aside { float: left; width: 50px; height: 30px } p { break-after: page } \
         </style><body>",
    );
    for i in 0..40 {
        html.push_str(&format!(
            "<section><aside>Note</aside><p id=p{i}>Chapter {i} starts beside a float.</p>\
             <div>Next page of chapter {i}.</div></section>"
        ));
    }
    html.push_str("</body>");
    assert_resumes_like_batch(&html);
}

#[test]
fn viewport_lengths_in_later_content_use_the_page_area_on_resume() {
    let html = format!(
        "<!doctype html><style>@page {{ size: 300px 400px; margin: 20px }} \
         body {{ --measure: 50vw }}</style><body>{}\
         <p style='width:var(--measure)'>A paragraph with a viewport-dependent width.</p>{}</body>",
        paragraphs(40, 20),
        paragraphs(40, 20)
    );
    assert_resumes_like_batch(&html);
}

#[cfg(feature = "rendering-diagnostics")]
#[test]
fn rendering_diagnostics_accepts_repeated_steps_without_retry() {
    let html = format!(
        "<style>@page {{ size: 600px 605.31px; margin:0 }} p {{ margin:0;break-before:page }}</style><body>{}",
        paragraphs(40, 2)
    );
    let (document, point) = resume_point_of(&html, 1);
    let (status, work) = crate::rendering_diagnostics::measure(|| {
        resumed_layout(&document, &point, LayoutConfig::default()).unwrap()
    });
    let Some(LayoutStatus::Completed(layout)) = status else {
        panic!("resume failed")
    };
    let initial = &work.schedules[0];
    assert_eq!(initial.predicted, 1);
    assert_eq!(
        initial.actual,
        (layout.page_count() - point.first_page) as usize
    );
    assert!(initial.actual > initial.predicted);
    assert_eq!(work.retries.schedule_short, 0);
    assert_eq!(work.retries.height_changed, 0);
    assert_eq!(work.schedules.len(), 1);
}

#[cfg(feature = "rendering-diagnostics")]
#[test]
fn rendering_diagnostics_matches_stream_summary_and_leaves_pages_unchanged() {
    let html = format!("<!doctype html><body>{}</body>", paragraphs(90, 60));
    let (plain, _, _) = stream(&html, 2048);
    let ((pages, summary, _), work) = crate::rendering_diagnostics::measure(|| stream(&html, 2048));
    assert_eq!(plain, pages);
    assert!(summary.diagnostics.resumed_layouts > 1);
    let accuracy = work.resume_accuracy();
    assert_eq!(accuracy.samples, summary.diagnostics.resumed_layouts);
    assert!(work.schedules.iter().any(|pass| pass.shadow.is_some()));
    assert_eq!(
        work.retries.resume_rejected,
        summary.diagnostics.resume_attempts - summary.diagnostics.resumed_layouts
    );
    assert!(work.layout.node_visits > 0);
    assert!(work.cascade.walks > 2);
}

#[cfg(feature = "rendering-diagnostics")]
#[test]
fn rendering_diagnostics_counts_fresh_layout_after_a_missed_resume() {
    let html = format!("<!doctype html><body>{}</body>", paragraphs(40, 60));
    let (document, mut point) = resume_point_of(&html, 1);
    point.start.offset += 37.0;
    let resources = RenderResources::new();
    let stream = StreamingLayout::new(
        &resources,
        PageDefaults::default(),
        LayoutConfig::default(),
        Digests::default(),
    );
    let (result, work) = crate::rendering_diagnostics::measure(|| {
        stream.settings.run_layout(&document, Some(&point)).unwrap()
    });
    assert!(result.is_some());
    assert_eq!(work.retries.resume_rejected, 1);
}

#[test]
fn resume_inside_a_paragraph_uses_the_unshifted_line_top() {
    use crate::render::continuation::MEASURE_PASSES;
    let html = "<!doctype html><style>@page{size:200px 85px;margin:0}body,p{margin:0;font:12px/20px serif;word-spacing:210px}</style><body><main><p>one two</p><p>three four five six seven</p><p>eight</p></main>";
    let (expected, _) = batch(html);
    let (document, point) = resume_point_of(html, 1);
    assert_eq!(point.first_page, 1);
    assert!(matches!(
        point.start.token,
        raikiri_dom::PageStartToken::Line { .. }
    ));
    let line = point.line.expect("line in a source paragraph");
    // The two lines before the break occupy 40px. The spare 5px at the
    // bottom of the page must not contribute to the paragraph offset.
    assert_eq!(line.top, 40.0);
    for (top, width, measurements) in [
        (line.top, line.page_width, 0),
        (line.top, line.page_width - 1.0, 1),
        (f32::NAN, line.page_width, 1),
        (0.0, line.page_width, 1),
        (5.0, line.page_width, 1),
    ] {
        let mut point = point.clone();
        point.line = Some(crate::render::ResumeLine {
            top,
            page_width: width,
            ..line
        });
        MEASURE_PASSES.set(0);
        let Some(LayoutStatus::Completed(layout)) =
            resumed_layout(&document, &point, LayoutConfig::default()).unwrap()
        else {
            panic!("expected a resumed layout");
        };
        assert_eq!(
            MEASURE_PASSES.get(),
            measurements,
            "top {top}, width {width}"
        );
        assert_eq!(layout.page_count() as usize, expected.len());
        for page in layout.pages().skip(1) {
            assert!(same(&digest(&page), &expected[page.index() as usize]));
        }
    }
}

#[test]
fn resume_after_a_preserved_newline_measures_the_forced_break() {
    use crate::render::continuation::{MEASURE_PASSES, SCHEDULE_PASSES};
    let html = "<!doctype html><style>@page{size:200px 85px;margin:0}body,p{margin:0;font:12px/20px serif;white-space:pre}</style><body><main><p>one\ntwo</p><p>three\nfour\nfive\nsix\nseven</p><p>eight</p></main>";
    let (expected, _) = batch(html);
    let (document, point) = resume_point_of(html, 1);
    assert_eq!(point.line.unwrap().top, 40.0);
    MEASURE_PASSES.set(0);
    SCHEDULE_PASSES.set(0);
    let Some(LayoutStatus::Completed(layout)) =
        resumed_layout(&document, &point, LayoutConfig::default()).unwrap()
    else {
        panic!("expected a resumed layout");
    };
    assert_eq!(MEASURE_PASSES.get(), 1);
    assert_eq!(SCHEDULE_PASSES.get(), 1);
    assert_eq!(layout.page_count() as usize, expected.len());
    // The forced break changes the paragraph's internal line numbering.
    // Compare the text, source ranges and on-page coordinates of every run.
    let runs = |page: &str| {
        page.lines()
            .filter(|line| line.starts_with("run "))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    for page in layout.pages().skip(1) {
        assert_eq!(runs(&digest(&page)), runs(&expected[page.index() as usize]));
    }
}

#[test]
fn speculative_page_limit_retries_with_the_measured_line() {
    use crate::render::continuation::MEASURE_PASSES;
    let limited = || {
        LayoutConfig::builder()
            .limits(
                raikiri_traits::RenderLimits::builder()
                    .max_document_pages(Some(2))
                    .build(),
            )
            .build()
    };
    let html = "<!doctype html><style>@page{size:200px 85px;margin:0}body,p{margin:0;font:12px/20px serif;word-spacing:210px}</style><body><main><p>one two</p><p>three four five six seven</p><p>eight</p></main>";
    let (document, mut point) = resume_point_of(html, 1);
    assert_eq!(point.line.unwrap().top, 40.0);
    for top in [5.0, 20.0] {
        point.line.as_mut().unwrap().top = top;
        MEASURE_PASSES.set(0);
        let Some(LayoutStatus::Completed(layout)) =
            resumed_layout(&document, &point, limited()).unwrap()
        else {
            panic!("expected a resumed layout")
        };
        assert_eq!(layout.page_count(), 2);
        assert_eq!(MEASURE_PASSES.get(), 1);
    }
}

#[test]
fn preserved_inline_newline_can_fill_the_last_allowed_page() {
    use crate::render::continuation::MEASURE_PASSES;
    let html = "<!doctype html><style>@page{size:200px 85px;margin:0}body,p{margin:0;font:12px/20px serif}span{white-space:pre}</style><body><main><p>one</p><p>two</p><p>three<span>\nfour\nfive\nsix\nseven</span></p><p>eight</p></main>";
    let (document, point) = resume_point_of(html, 1);
    assert_eq!(point.line.unwrap().top, 40.0);
    let config = LayoutConfig::builder()
        .limits(
            raikiri_traits::RenderLimits::builder()
                .max_document_pages(Some(2))
                .build(),
        )
        .build();
    MEASURE_PASSES.set(0);
    let Some(LayoutStatus::Completed(layout)) = resumed_layout(&document, &point, config).unwrap()
    else {
        panic!("expected a resumed layout")
    };
    assert_eq!(layout.page_count(), 2);
    assert_eq!(MEASURE_PASSES.get(), 1);
    let page = layout.page(1).unwrap();
    let text: String = page.text_runs().iter().map(|run| run.text).collect();
    assert_eq!(text, "fivesixseveneight");
}

#[test]
fn alternating_windows_resume_at_blocks_with_inline_spans() {
    let rows: String = (0..130)
        .map(|i| format!("<p id=p{i}>Item {i} <span style='color:red'>red</span> tail</p>"))
        .collect();
    let html = format!(
        "<!doctype html><style>@page{{size:200px 100px;margin:0}} @page :left{{margin-right:50px}}body,p{{margin:0;font:12px/20px serif}}</style><body><main>{rows}</main>"
    );
    assert_resumes_like_batch(&html);
}

#[test]
fn alternating_windows_resume_with_emphasis_and_wrapping() {
    let rows: String = (0..130)
        .map(|i| format!("<p id=p{i}>Item {i} <span>alpha </span><em>beta gamma</em> tail</p>"))
        .collect();
    let html = format!(
        "<!doctype html><style>@page{{size:200px 100px;margin:0}} @page :left{{margin-right:50px}}body,p{{margin:0;font:12px/20px serif}}em{{letter-spacing:1px}}</style><body><main>{rows}</main>"
    );
    assert_resumes_like_batch(&html);
}

#[test]
fn a_final_page_without_a_start_cannot_reuse_the_start_of_its_window() {
    let blocks = "<article>line</article>".repeat(8);
    let html = format!(
        "<!doctype html><style>@page{{size:200px 100px;margin:0}}@page:left{{margin-right:50px}}\
         body{{margin:0;font:12px/20px serif}}article+article{{break-before:page}}</style>\
         <body>{blocks}<article>"
    );
    let (document, laid_out) = batch_document(&html);
    assert_eq!(laid_out.page_count(), 9);
    let last = laid_out.out.continuations.last().unwrap();
    assert_eq!(last.first_page, 7);
    assert!(last.document.window_block_start().is_some());
    // Both pages share a layout. The saved start belongs to page index 7.
    let names = [const { None }; 8];
    assert!(resume_point(&document, &laid_out, 7, &names[..7]).is_some());
    assert!(resume_point(&document, &laid_out, 8, &names).is_none());
}

#[test]
fn completing_an_empty_block_after_a_width_change_keeps_every_page() {
    let blocks: String = (0..16)
        .map(|i| format!("<article id=p{i}>A{i}<br>B{i}</article>"))
        .collect();
    let prefix = format!(
        "<!doctype html><style>@page{{size:200px 100px;margin:0}}@page:left{{margin-right:50px}}\
         body{{margin:0;font:12px/20px serif}}article+article{{break-before:page}}</style>\
         <body>{blocks}<article id=p16>"
    );
    let html = format!("{prefix}last</article><article id=p17>end</article>");
    let (expected, anchors) = batch(&html);
    assert_eq!(expected.len(), 18);
    let (actual, summary, _) = stream(&html, prefix.len());
    assert_eq!(actual, expected);
    assert_eq!(paragraph_anchors(&summary.anchors), anchors);
}

#[test]
fn alternating_windows_can_replay_one_page_without_redelivering_it() {
    let rows: String = (0..80)
        .map(|i| format!("<p id=p{i}>Item {i} <span style='color:red'>red</span>\ntail</p>"))
        .collect();
    let html = format!(
        "<!doctype html><style>@page{{size:200px 100px;margin:0}} @page :left{{margin-right:50px}}body,p{{margin:0;font:12px/20px serif;white-space:pre-line;orphans:1;widows:1}}</style><body><main>{rows}</main>"
    );
    let (_, point) = resume_point_of(&html, 3);
    assert_eq!(point.first_page, 2);
    assert_resumes_like_batch(&html);
}

#[test]
fn alternating_windows_skip_resume_when_both_pages_start_mid_paragraph() {
    let lines = (0..15)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let rows: String = (0..24)
        .map(|i| format!("<p id=p{i}>Item {i} {lines}</p>"))
        .collect();
    let html = format!(
        "<!doctype html><style>@page{{size:200px 100px;margin:0}} @page :left{{margin-right:50px}}body,p{{margin:0;font:12px/20px serif;white-space:pre-line;orphans:1;widows:1}}</style><body><main>{rows}</main>"
    );
    // Each paragraph fills three pages. The third page cannot replay from
    // the second, so the next usable start is the following paragraph.
    let (_, point) = resume_point_of(&html, 2);
    assert_eq!(point.first_page, 3);
    assert_streams_like_batch(&html);
}

#[test]
fn running_assignments_resume_in_document_order_for_every_fetch_mode() {
    let html = format!(
        "<style>@page{{size:360px 240px;margin:30px;
        @top-left{{content:element(book,first)}} @top-center{{content:element(book,start)}}
        @top-right{{content:element(book,last)}} @bottom-left{{content:element(book,first-except)}}
        @bottom-right{{content:element(late)}}}}
        header{{position:running(book)}} aside{{position:running(late)}}
        body,p{{margin:0;font:12px/20px serif}}</style>
        <header>A</header>{}<header>B</header><header>C</header><aside>D</aside>{}",
        paragraphs(30, 24),
        paragraphs(30, 24)
    );
    assert_resumes_like_batch(&html);
}

#[test]
fn unmatched_running_history_declines_the_projection() {
    let html = format!(
        "<!doctype html><body><header style='position:running(book)'>A</header>{}",
        paragraphs(40, 60)
    );
    let (_, point) = resume_point_of(&html, 1);
    let resources = RenderResources::new();
    let changed = html.replace("running(book)", "running(other)");
    let document = crate::parse_html_with_resources(changed.as_bytes(), &resources).unwrap();
    assert!(
        resumed_layout(&document, &point, LayoutConfig::default())
            .unwrap()
            .is_none()
    );
}
