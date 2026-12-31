//! Copies of the document laid out for pages of another width leave out the
//! content wholly before their page start and wholly after the pages they
//! are laid out for, where that is safe. The pages come out as a copy of the
//! whole document gives them.

use super::*;
use crate::render::continuation::{LEAVE_CONTENT_OUT, LEFT_OUT_BEFORE, WINDOWED};

/// Pages 200px by 100px; left pages are 50px narrower.
const ALTERNATING: &str = "<style>\
    @page { size: 200px 100px; margin: 0 }\
    @page :left { margin-right: 50px }\
    body { margin: 0; font: 10px/10px serif }\
    </style>";

/// What each page paints and reports, one entry per page.
///
/// A copy that leaves content out lays out boxes that cross the edges of
/// what it leaves out shorter than a copy of the whole document does: the
/// root and the body, which hold everything, and the boxes crossing a page
/// start, which keep the top the earlier layout gave them. Where such a box
/// begins and ends lies off the pages the copy gives, so the pages paint
/// the same, but the box's whole extent and the count of its fragments
/// differ. Those are left out of the comparison. So are the boxes of the
/// root and the body, which content is left out of only when they paint
/// nothing of their own, and the root's box, which the canvas does not use
/// here.
fn pages(html: &str) -> Vec<String> {
    let layout = laid_out(html);
    let document = &layout.out.document;
    let roots: Vec<NodeId> = [
        document.document_element_index(),
        raikiri_dom::paint_rules::find_paint_root(document),
    ]
    .into_iter()
    .flatten()
    .map(|id| NodeId::new(id as u64))
    .collect();
    (0..layout.page_count())
        .map(|index| {
            let page = layout.page(index).expect("page");
            let top = page.geometry().content_box.y;
            let fragments: Vec<_> = page
                .fragments()
                .filter(|fragment| !roots.contains(&fragment.node()))
                .map(|fragment| {
                    let rect = fragment.rect();
                    // A box that begins on the page shows its whole extent.
                    let begins_here = rect.y > top + 0.01;
                    format!(
                        "{:?} {:?} {:?} {:?} last={:?} {:?} {:?} {:?}",
                        fragment.node(),
                        fragment.kind(),
                        rect,
                        fragment.line_range(),
                        fragment.is_last_fragment(),
                        fragment.repeat(),
                        fragment.overflow_clip(),
                        begins_here
                            .then(|| (fragment.is_first_fragment(), fragment.content_rect())),
                    )
                })
                .collect();
            let paint_order = [
                "fragment_index",
                "fragment_count",
                "box_y",
                "box_height",
                "flow_box_y",
                "content_rect",
            ]
            .iter()
            .fold(
                page.paint_order()
                    .iter()
                    .map(|event| format!("{event:?}"))
                    .filter(|event| {
                        !roots.iter().any(|root| {
                            event.starts_with("Box(")
                                && event.contains(&format!("node_id: {root:?},"))
                        })
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
                |text, key| without_field(&text, key),
            );
            format!(
                "{:?}\n{fragments:#?}\n{paint_order}\n{:?}\n{:?}",
                page.geometry(),
                page.margin_boxes(),
                page.text_runs(),
            )
        })
        .collect()
}

/// `text`, a `Debug` rendering, without the field `key` and its value.
fn without_field(text: &str, key: &str) -> String {
    let pattern = format!("{key}: ");
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(&pattern) {
        out.push_str(&rest[..at]);
        rest = &rest[at + pattern.len()..];
        let mut depth = 0_i32;
        let end = rest
            .char_indices()
            .find(|&(_, c)| {
                match c {
                    '{' | '(' | '[' => depth += 1,
                    '}' | ')' | ']' => depth -= 1,
                    _ => {}
                }
                depth < 0 || (depth == 0 && c == ',')
            })
            .map_or(rest.len(), |(index, _)| index);
        rest = rest[end..].strip_prefix(", ").unwrap_or(&rest[end..]);
    }
    out.push_str(rest);
    out
}

/// How many kept copies left content before their start out, and how many
/// were windowed, when `html` was laid out.
struct LeftOut {
    before: usize,
    windowed: usize,
}

/// Lay `html` out with and without content left out of the copies, check
/// that every page comes out the same, and tell what was left out.
fn same_pages(html: &str) -> LeftOut {
    LEAVE_CONTENT_OUT.with(|leave| leave.set(false));
    let whole = pages(html);
    LEAVE_CONTENT_OUT.with(|leave| leave.set(true));
    LEFT_OUT_BEFORE.with(|count| count.set(0));
    WINDOWED.with(|count| count.set(0));
    let left_out = pages(html);
    assert_eq!(whole.len(), left_out.len(), "page count");
    for (index, (whole, left_out)) in whole.iter().zip(&left_out).enumerate() {
        if whole != left_out {
            let at = whole
                .bytes()
                .zip(left_out.bytes())
                .take_while(|(a, b)| a == b)
                .count();
            let near =
                |text: &str| text[at.saturating_sub(300)..(at + 200).min(text.len())].to_owned();
            let fixture: String = html.chars().skip(ALTERNATING.len()).take(160).collect();
            panic!(
                "page {index} of {fixture} differs:\n whole: ...{}\n left out: ...{}",
                near(whole),
                near(left_out)
            );
        }
    }
    LeftOut {
        before: LEFT_OUT_BEFORE.with(std::cell::Cell::get),
        windowed: WINDOWED.with(std::cell::Cell::get),
    }
}

fn words(count: usize) -> String {
    (0..count)
        .map(|index| format!("w{index}"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn blocks_on_alternating_pages_leave_the_rest_of_the_document_out() {
    let blocks: String = (0..30)
        .map(|index| format!("<div style='height:40px'>d{index}</div>"))
        .collect();
    // A float that is not shown and a box centred by auto margins leave
    // the content before them free to be left out.
    let left_out = same_pages(&format!(
        "{ALTERNATING}<div><div style='display:none'><div style='float:left'>f</div></div>\
         <div style='margin:auto;width:50px'>c</div></div>{blocks}"
    ));
    assert!(left_out.before > 5, "{}", left_out.before);
    assert!(left_out.windowed > 5, "{}", left_out.windowed);
}

#[test]
fn nested_sections_of_text_leave_the_rest_of_the_document_out() {
    let sections: String = (0..12)
        .map(|index| {
            format!(
                "<section style='margin:6px 0;padding:0 4px'><h2 style='margin:4px 0;font-size:12px'>T{index}</h2>\
                 <p style='margin:3px 0'>{}</p><p style='margin:3px 0'>{}</p></section>",
                words(20),
                words(12)
            )
        })
        .collect();
    let left_out = same_pages(&format!("{ALTERNATING}{sections}"));
    assert!(left_out.before > 0);
    assert!(left_out.windowed > 0);
}

#[test]
fn counters_and_named_strings_count_the_content_left_out() {
    let sections: String = (0..12)
        .map(|index| {
            format!(
                "<h2 style='margin:0;font-size:10px'>T{index}</h2><ol>{}</ol>",
                (0..6)
                    .map(|item| format!("<li>i{item}</li>"))
                    .collect::<String>()
            )
        })
        .collect();
    let left_out = same_pages(&format!(
        "{ALTERNATING}<style>@page {{ @top-center {{ content: string(title) counter(page) }} }}\
         @page :left {{ margin-top: 10px }}\
         body {{ counter-reset: section }} h2 {{ string-set: title content(text); counter-increment: section }}\
         h2::before {{ content: counter(section) '. ' }} ol {{ margin: 0 }}</style>{sections}"
    ));
    assert!(left_out.before > 0);
}

#[test]
fn paragraphs_keep_their_orphans_and_widows() {
    let paragraphs: String = (0..10)
        .map(|_| {
            format!(
                "<p style='margin:0 0 6px;orphans:3;widows:3'>{}</p>",
                words(60)
            )
        })
        .collect();
    same_pages(&format!("{ALTERNATING}{paragraphs}"));
}

#[test]
fn forced_breaks_and_named_pages_leave_the_rest_of_the_document_out() {
    let chapters: String = (0..8)
        .map(|index| {
            let page = if index % 3 == 0 { "page:wide;" } else { "" };
            format!(
                "<div style='break-before:page;{page}'><div style='height:150px'>c{index}</div></div>"
            )
        })
        .collect();
    same_pages(&format!(
        "{ALTERNATING}<style>@page wide {{ size: 300px 100px }}</style>{chapters}"
    ));
}

#[test]
fn out_of_flow_boxes_keep_the_content_around_them() {
    let blocks = |range: std::ops::Range<usize>| -> String {
        range
            .map(|index| format!("<div style='height:40px'>d{index}</div>"))
            .collect()
    };
    for out_of_flow in [
        "<div style='float:left;width:40px;height:250px'>f</div>",
        "<div style='position:absolute;top:30px;left:10px;width:20px;height:20px'>a</div>",
        "<div style='position:fixed;top:0;right:0;width:10px;height:10px'>x</div>",
    ] {
        same_pages(&format!(
            "{ALTERNATING}{}{out_of_flow}{}",
            blocks(0..10),
            blocks(10..30)
        ));
    }
}

#[test]
fn boxes_sized_by_all_their_content_are_laid_out_whole() {
    let rows: String = (0..20)
        .map(|index| {
            format!(
                "<tr><td>r{index}</td><td>{}</td></tr>",
                words(index % 5 + 1)
            )
        })
        .collect();
    let items: String = (0..20)
        .map(|index| format!("<div style='height:30px'>{index}</div>"))
        .collect();
    for container in [
        format!("<table>{rows}</table>"),
        format!("<div style='display:flex;flex-direction:column'>{items}</div>"),
        format!("<div style='width:max-content'>{items}</div>"),
        format!(
            "<div style='position:relative'>{items}<div style='position:absolute;bottom:0'>b</div></div>"
        ),
        format!("<div style='break-inside:avoid'>{items}</div>"),
        format!("<div style='transform:rotate(1deg)'>{items}</div>"),
    ] {
        let before: String = (0..6)
            .map(|index| format!("<div style='height:40px'>b{index}</div>"))
            .collect();
        same_pages(&format!("{ALTERNATING}{before}{container}{before}"));
    }
}

#[test]
fn a_root_or_body_that_paints_its_box_keeps_the_content_before_the_start() {
    let blocks: String = (0..20)
        .map(|index| format!("<div style='height:40px'>d{index}</div>"))
        .collect();
    for style in [
        "html { border-top: 4px solid }",
        "body { border: 1px solid }",
        "html { background: white } body { background: yellow }",
        "body { box-shadow: 0 0 2px black }",
        "body { outline: 1px solid }",
    ] {
        let left_out = same_pages(&format!("{ALTERNATING}<style>{style}</style>{blocks}"));
        assert_eq!(left_out.before, 0, "{style}");
    }
    // A body background that paints the canvas has no box of its own.
    let left_out = same_pages(&format!(
        "{ALTERNATING}<style>body {{ background: yellow }}</style>{blocks}"
    ));
    assert!(left_out.before > 0);
}

#[test]
fn widths_that_change_rarely_find_the_next_change_in_growing_windows() {
    let blocks: String = (0..80)
        .map(|index| format!("<div style='height:40px'>d{index}</div>"))
        .collect();
    let left_out = same_pages(&format!(
        "<style>@page {{ size: 200px 100px; margin: 0 }} @page wide {{ size: 300px 100px }}\
         body {{ margin: 0 }} .wide {{ page: wide }}</style>\
         {blocks}<div class=wide>{blocks}</div>{blocks}<div class=wide>{blocks}</div>{blocks}"
    ));
    assert!(left_out.before > 0);
}

#[test]
fn generated_text_of_a_box_crossing_the_start_keeps_the_content_before_it() {
    // The generated text after a named last child starts a page of the box
    // it ends, where the page start names the box after that box.
    let blocks: String = (0..12)
        .map(|index| {
            format!(
                "<div><div class=g style='display:contents'>\
                 <div class=wide>d{index}</div></div></div><div>k{index}</div>"
            )
        })
        .collect();
    same_pages(&format!(
        "<style>@page {{ size: 200px 100px; margin: 0 }} @page wide {{ size: 300px 100px }}\
         body {{ margin: 0 }} .wide {{ page: wide }} .g::after {{ content: 'G' }}</style>\
         {blocks}"
    ));
}

#[test]
fn content_that_paints_away_from_its_place_keeps_the_pages_it_reaches() {
    let blocks = |count: usize| -> String {
        (0..count)
            .map(|index| format!("<div style='height:40px'>d{index}</div>"))
            .collect()
    };
    let before = blocks(30);
    let after = blocks(60);
    for (blocks, moved) in [
        // A box overflowing its parent's fixed height.
        (
            &before,
            "<div style='height:10px'><div style='height:300px;background:red'></div></div>",
        ),
        // Boxes offset down from or up to their place.
        (&before, "<div style='position:relative;top:250px'>A</div>"),
        (&before, "<div style='transform:translateY(250px)'>A</div>"),
        (&after, "<div style='position:relative;top:-1500px'>A</div>"),
        // Negative margins pulling the content after them back.
        (
            &after,
            "<div style='height:10px'><div style='margin-top:-1500px'>A</div></div>",
        ),
        (
            &after,
            "<div style='margin-bottom:calc(1% - 1500px)'>A</div>",
        ),
        // A float generated for an earlier paragraph.
        (
            &before,
            "<p class=f>x</p><style>.f::before { content: ''; float: left; width: 20px;\
             height: 300px; background: red }</style>",
        ),
    ] {
        same_pages(&format!("{ALTERNATING}{blocks}{moved}{blocks}"));
    }
}

#[test]
fn alternating_windows_retain_bounded_source_nodes_and_link_owners() {
    let blocks: String = (0..40)
        .map(|i| {
            format!(
                "<p style='break-before:page;margin:0;line-height:20px'><a href='#target' id='p{i}'>row{i}</a></p>"
            )
        })
        .collect();
    let html = format!("{ALTERNATING}{blocks}<p id='target'>end</p>");
    same_pages(&html);
    let layout = laid_out(&html);
    assert_eq!(layout.page_count(), 40);
    assert_eq!(layout.out.continuations.len(), 39);
    for copy in &layout.out.continuations {
        assert!(copy.document.is_continuation_window());
        assert!(copy.document.node_count() <= 20);
    }
    for i in 0..40 {
        let page = layout.page(i).unwrap();
        let link = page.links().next().unwrap();
        let id = format!("p{i}");
        assert_eq!(page.dom().attr(link.owner, "id"), Some(id.as_str()));
        assert_eq!(layout.anchors().get(&id).unwrap().page_index, i);
        assert!(layout.is_rendered(link.owner));
    }
}

#[test]
fn continuation_root_box_identifies_the_original_document_element() {
    let html = format!(
        "<!doctype html><!--before-html--><html id='source'>{ALTERNATING}\
         <style>p{{margin:0;break-before:page}}</style>{}",
        "<p>text</p>".repeat(8)
    );
    let layout = laid_out(&html);
    assert_eq!(layout.page_count(), 8);
    let dom = layout.page(0).unwrap().dom();
    let root = find(&dom, dom.root(), "html").unwrap();
    let copy = layout.out.continuations.first().unwrap();
    assert!(copy.document.is_continuation_window());
    for page in layout.pages() {
        let node = page.root_box().unwrap().node;
        assert_eq!(node, root, "page {}", page.index());
        assert_eq!(page.dom().attr(node, "id"), Some("source"));
    }
}

#[test]
fn compact_headers_use_the_original_counter_and_heading() {
    let chapters: String = (0..16)
        .map(|i| format!("<h2>T{i}</h2><p>text</p>"))
        .collect();
    let html = format!(
        "{ALTERNATING}<style>@page {{margin-top:10px;@top-center{{content:string(title) counter(page)}}}}body{{counter-reset:ch}}h2{{margin:0;font:10px/10px serif;break-before:page;counter-increment:ch;string-set:title content(text)}} h2::before{{content:counter(ch) '. '}}h2::after{{content:'!'}}p{{margin:0}}</style>{chapters}"
    );
    same_pages(&html);
    let layout = laid_out(&html);
    assert!(
        layout
            .out
            .continuations
            .iter()
            .any(|copy| copy.document.is_continuation_window())
    );
    assert_eq!(layout.page(11).unwrap().margin_boxes()[0].content, "T1112");
}

#[test]
fn compact_running_headers_retain_assignments_outside_the_window() {
    let blocks: String = (0..16)
        .map(|i| format!("<p style='margin:0;height:70px'>line{i}</p>"))
        .collect();
    let html = format!(
        "{ALTERNATING}<style>@page{{margin-top:10px;@top-center{{content:element(header)}}}}</style><div style='position:running(header)'>Book</div>{blocks}"
    );
    same_pages(&html);
    let html = html.replace("height:70px", "height:70px;break-before:page");
    same_pages(&html);
    let layout = laid_out(&html);
    let heading = layout
        .page(0)
        .unwrap()
        .running_element("header", raikiri_style::property::StringFetchMode::First)
        .unwrap();
    let last = layout.page(layout.page_count() - 1).unwrap();
    assert!(last.document.is_continuation_window());
    assert!(std::ptr::eq(
        layout.page(0).unwrap().margin_values,
        last.margin_values
    ));
    assert_eq!(
        last.running_element("header", raikiri_style::property::StringFetchMode::First),
        Some(heading)
    );
}

#[test]
fn independent_float_flex_and_grid_groups_are_extracted_whole() {
    for (container, child) in [
        ("flow-root", "float:left;width:30px;height:20px"),
        ("flex", "width:30px"),
        ("grid", "grid-column:1"),
    ] {
        let blocks: String = (0..24)
            .map(|i| {
                format!(
                    "<section style='display:{container};height:72px;break-before:page'>\
                     <div style='{child}'>part{i}</div><span style='display:none'>omitted</span>\
                     <div>rest</div></section>"
                )
            })
            .collect();
        let html = format!("{ALTERNATING}{blocks}");
        same_pages(&html);
        matches_existing_continuations(&html);
        let layout = laid_out(&html);
        assert!(layout.out.continuations.len() > 8);
        for copy in &layout.out.continuations {
            assert!(copy.document.is_continuation_window(), "{container}");
            assert!(copy.document.node_count() < layout.out.document.node_count() / 2);
        }
    }
}

#[test]
fn uncontained_floats_keep_the_full_document_path() {
    let blocks = "<div style='height:60px'>b</div>".repeat(14);
    let html =
        format!("{ALTERNATING}<div style='float:left;width:20px;height:190px'>float</div>{blocks}");
    same_pages(&html);
    let layout = laid_out(&html);
    assert!(!layout.out.continuations.is_empty());
    assert!(
        layout
            .out
            .continuations
            .iter()
            .all(|copy| !copy.document.is_continuation_window())
    );
}

#[test]
fn compact_clips_and_images_keep_their_original_owners() {
    struct Missing;
    impl raikiri_traits::ImagePixelSource for Missing {
        fn get_decoded(
            &self,
            _: &url::Url,
        ) -> Option<std::sync::Arc<raikiri_traits::DecodedImage>> {
            None
        }
    }
    let blocks: String = (0..12).map(|i| format!(
        "<section id='box{i}' style='overflow:hidden;width:60px;height:20px;break-before:page'><img width='80' height='12' src='https://example.org/{i}.png'></section>\n"
    )).collect();
    let html = format!("{ALTERNATING}{blocks}");
    same_pages(&html);
    let layout = laid_out(&html);
    let page = layout.page(8).unwrap();
    assert!(page.document.is_continuation_window());
    let clip = page.overflow_clips().next().unwrap();
    assert_eq!(page.dom().attr(clip.node, "id"), Some("box8"));
    assert!(page.computed(clip.node).is_some());
    let image = page
        .fragments()
        .find(|f| page.dom().local_name(f.node()) == Some("img"))
        .unwrap();
    assert_eq!(
        page.dom().attr(image.node(), "src"),
        Some("https://example.org/8.png")
    );
    assert!(page.placed_image(&image, &Missing).is_none());
}

// Disabling all omissions also disables the existing relayout after a
// float. Compare against the production path with extraction alone off.
fn matches_existing_continuations(html: &str) {
    use crate::render::continuation::EXTRACT_WINDOWS;
    EXTRACT_WINDOWS.set(false);
    let reference = pages(html);
    EXTRACT_WINDOWS.set(true);
    assert_eq!(pages(html), reference);
}

#[test]
fn compact_keeps_a_last_page_without_a_start_in_the_final_window() {
    let blocks = "<article style='break-before:page'>one</article>".repeat(8);
    for (tail, count) in [
        ("<article style='break-before:page'>", 9),
        (
            "<article style='break-before:page;height:130px;background:gold' id='tail'>Z",
            10,
        ),
    ] {
        let html = format!("{ALTERNATING}{blocks}{tail}");
        matches_existing_continuations(&html);
        let layout = laid_out(&html);
        assert_eq!(layout.page_count(), count);
        assert_eq!(layout.out.continuations.len(), count as usize - 2);
        let last = layout.out.continuations.last().unwrap();
        assert!(last.document.is_continuation_window());
        assert_eq!(last.first_page, count - 2);
        assert!(last.document.page_start(&last.cascade, count - 1).is_none());
        if count == 10 {
            let page = layout.page(9).unwrap();
            assert_eq!(page.geometry().content_box.width, 150.0);
            let tail = page
                .fragments()
                .find(|f| page.dom().attr(f.node(), "id") == Some("tail"))
                .unwrap();
            assert_eq!(tail.rect().height, 30.0);
            assert_eq!(tail.is_last_fragment(), Some(true));
        }
    }
}

#[test]
fn compact_retries_a_missing_start_before_later_pages_or_after_a_split() {
    let block = "<article style='break-before:page'>one</article>";
    let split = format!(
        "<article style='break-before:page'>{}</article>",
        "x<br>".repeat(13)
    );
    for (blocks, tail) in [
        (
            block.repeat(8),
            "<article style='break-before:page;height:130px'>Z</article><article style='break-before:page'>end",
        ),
        (
            format!("<main>{}", block.repeat(8)),
            "<article style='break-before:page'>",
        ),
        (split.repeat(8), "<article style='break-before:page'>"),
    ] {
        let html = format!("{ALTERNATING}{blocks}{tail}");
        matches_existing_continuations(&html);
        let layout = laid_out(&html);
        assert!(!layout.out.continuations.is_empty());
        assert!(
            layout
                .out
                .continuations
                .iter()
                .all(|c| !c.document.is_continuation_window())
        );
    }
}

fn check_missing_start_projection(style: &str) {
    use crate::render::continuation::EXTRACT_WINDOWS;

    let mut html = format!(
        "<!doctype html><style>@media print{{\
         @page{{size:260px 175px;margin:20px 0 15px}}@page:left{{size:181px 172px}}\
         body,h2,p{{font:12px/16px serif;margin:0}}article+article{{break-before:page}}\
         {style}}}</style><body>"
    );
    for i in 0..12 {
        html.push_str("<article>");
        if i % 3 == 0 {
            html.push_str("<h2>Title</h2>");
        }
        html.push_str("<p>Item<br>part</p></article>");
    }
    html.push_str("<article>");

    EXTRACT_WINDOWS.set(false);
    let reference = laid_out(&html);
    EXTRACT_WINDOWS.set(true);
    let actual = laid_out(&html);
    assert_eq!(reference.page_count(), 13);
    assert_eq!(actual.page_count(), reference.page_count());
    // Include the root boxes and fragment counts omitted by the pages helper.
    for (a, b) in actual.pages().zip(reference.pages()) {
        assert_eq!(
            format!("{:?}", a.paint_order()),
            format!("{:?}", b.paint_order()),
            "page {} under {style}",
            a.index()
        );
    }
}

#[test]
fn a_missing_start_keeps_the_full_projection_with_running_elements() {
    check_missing_start_projection(
        "h2{position:running(h)}@page{@top-left{content:element(h,last)}}",
    );
}

#[test]
fn a_missing_start_keeps_the_full_projection_on_vertical_axes() {
    check_missing_start_projection("body{writing-mode:vertical-lr}");
}

#[test]
fn compact_rejects_clipped_roots_anonymous_blocks_and_controls() {
    let blocks = "<p style='break-before:page;margin:0'>paragraph</p>".repeat(10);
    for (prefix, pages) in [
        ("<body style='overflow:hidden'>", 10),
        ("<span>inline</span>", 11),
        ("<div><input></div>", 11),
    ] {
        let html = format!("{ALTERNATING}{prefix}{blocks}");
        matches_existing_continuations(&html);
        let layout = laid_out(&html);
        assert_eq!(layout.page_count(), pages, "{prefix}");
        assert!(!layout.out.continuations.is_empty(), "{prefix}");
        assert!(
            layout
                .out
                .continuations
                .iter()
                .all(|copy| !copy.document.is_continuation_window()),
            "{prefix}"
        );
    }
}

#[test]
fn compact_falls_back_when_a_box_continues_past_its_float() {
    let lines = "line<br>".repeat(15);
    let groups = format!(
        "<section style='display:flow-root;break-before:page'>\
         <div style='float:left;width:40px;height:30px'></div>\
         <div style='overflow:hidden'>{lines}</div></section>"
    )
    .repeat(4);
    let html = format!("{ALTERNATING}{groups}");
    matches_existing_continuations(&html);
    let layout = laid_out(&html);
    assert!(
        layout
            .out
            .continuations
            .iter()
            .any(|copy| copy.beside_floats)
    );
    assert_eq!(layout.page(1).unwrap().text_runs()[0].origin.0, 0.0);
    assert!(
        layout
            .out
            .continuations
            .iter()
            .all(|copy| !copy.document.is_continuation_window())
    );
}

#[test]
fn alternating_avoid_chains_follow_chrome_page_breaks() {
    let fonts = crate::FontCollectionBuilder::new()
        .system_fonts(false)
        .font_bytes(
            "Ahem",
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../raikiri-dom/tests/data/text-autospace/Ahem.ttf"
            ))
            .to_vec(),
        )
        .build()
        .unwrap();
    let resources = crate::RenderResources::new().fonts(fonts);
    // Chrome 151 print output at alternating widths of 200 and 150 CSS px.
    // Each entry gives the number of words on one page in the source stream.
    for (n, avoided, automatic) in [
        (10, &[53, 38, 28, 38, 53][..], &[53, 38, 53, 47, 19][..]),
        (12, &[53, 38, 28, 38, 28, 38, 41], &[53, 38, 53, 47, 59, 14]),
        (
            14,
            &[53, 38, 28, 38, 28, 38, 27, 39, 9],
            &[53, 38, 53, 47, 59, 39, 9],
        ),
        (
            20,
            &[53, 38, 28, 38, 28, 38, 27, 39, 27, 39, 27, 39, 9],
            &[53, 38, 53, 47, 59, 39, 53, 47, 41],
        ),
    ] {
        let paragraphs: Vec<_> = (0..n)
            .map(|i| format!("Item {i} {}", "test words ".repeat(5 + i % 3 * 5)))
            .collect();
        let blocks = paragraphs.join("</p><p>");
        let words: Vec<_> = paragraphs
            .iter()
            .flat_map(|p| p.split_whitespace())
            .collect();
        for (rule, counts) in [
            ("break-after:avoid", avoided),
            ("break-before:avoid", avoided),
            ("break-after:avoid-page", avoided),
            ("break-before:avoid-page", avoided),
            ("break-after:auto", automatic),
        ] {
            let html = format!(
                "{ALTERNATING}<style>p{{margin:0;font:4px/12px Ahem;{rule}}}</style><body><p>{blocks}</p>"
            );
            let parsed = crate::parse_html_with_resources(html.as_bytes(), &resources).unwrap();
            let layout = completed(
                layout(
                    &parsed,
                    PageDefaults::default(),
                    LayoutConfig::default(),
                    LayoutOptions::new().resources(&resources),
                )
                .unwrap(),
            );
            assert_eq!(
                layout.page_count() as usize,
                counts.len(),
                "{rule} with {n} paragraphs"
            );
            let mut start = 0;
            for (page, &count) in layout.pages().zip(counts) {
                let text = page.text_runs().iter().map(|r| r.text).collect::<String>();
                let actual: Vec<_> = text.split_whitespace().collect();
                assert_eq!(
                    actual,
                    &words[start..start + count],
                    "{rule} page {}",
                    page.index()
                );
                start += count;
            }
            assert_eq!(start, words.len());
        }
    }
}

#[test]
fn compact_alt_text_uses_the_source_even_when_an_id_is_reused() {
    let blocks: String = (0..16)
        .map(|i| format!("<p data-label='label{i}'><span>text</span></p>"))
        .collect();
    let layout = laid_out(&format!(
        "{ALTERNATING}<style>p{{margin:0;break-before:page}}p::before{{content:'*' / attr(data-label)}}</style><body>{blocks}"
    ));
    let first = layout.page(0).unwrap();
    let owner = first
        .fragments()
        .find(|f| first.dom().attr(f.node(), "data-label") == Some("label0"))
        .unwrap()
        .node();
    let later = layout.page(10).unwrap();
    assert!(later.document.is_continuation_window());
    assert!(later.document.local_node_index(owner.0 as usize).is_none());
    assert!(later.document.get_node(owner.0 as usize).is_some());
    assert_eq!(
        later
            .generated_alt_text(owner, crate::GeneratedKind::Before)
            .as_deref(),
        Some("label0")
    );
}

#[test]
fn later_descendants_reaching_back_across_the_guard_match_chromium() {
    let blocks = "<section style='break-before:page;height:60px'>normal</section>".repeat(12);
    // One-based PDF page numbers from Chromium 152 with CSS page sizes.
    for (parent, child, expected) in [
        ("padding-top:1px", "margin-top:-900px", 3),
        ("display:flex;align-items:flex-end", "height:900px", 4),
    ] {
        let html = format!(
            "{ALTERNATING}<body>{blocks}<section style='height:50px;{parent}'><div style='{child}'>pulled</div></section>"
        );
        matches_existing_continuations(&html);
        let layout = laid_out(&html);
        let painted: Vec<_> = layout
            .pages()
            .filter(|page| page.text_runs().iter().any(|r| r.text.contains("pulled")))
            .map(|page| page.index() + 1)
            .collect();
        assert_eq!(painted, [expected], "{parent}");
        assert_eq!(layout.page_count(), 13, "{parent}");
        assert!(
            layout
                .out
                .continuations
                .iter()
                .all(|c| !c.document.is_continuation_window())
        );
    }
}

#[test]
fn short_avoid_chains_match_chromium_in_compact_windows() {
    for edge in ["before", "after"] {
        for value in ["avoid", "avoid-page"] {
            let rule = format!("break-{edge}:{value}");
            let blocks: String = (0..40)
                .map(|i| {
                    let keep = (i + if edge == "before" { 4 } else { 0 }) % 5 < 2;
                    let class = if keep { "keep" } else { "" };
                    format!("<p class='{class}'>item{i}</p>")
                })
                .collect();
            let html = format!(
                "{ALTERNATING}<style>p{{height:24px;margin:0}}.keep{{{rule}}}</style><body>{blocks}"
            );
            let layout = laid_out(&html);
            // Chromium 152 prints four, four, then two paragraphs per page.
            assert_eq!(layout.page_count(), 12, "{rule}");
            let mut first = 0;
            for (page, count) in layout.pages().zip([4, 4, 2].into_iter().cycle()) {
                let text: String = page.text_runs().iter().map(|run| run.text).collect();
                let expected: String = (first..first + count).map(|i| format!("item{i}")).collect();
                assert_eq!(text, expected, "{rule} on page {}", page.index());
                first += count;
            }
            same_pages(&html);
            assert!(
                layout
                    .out
                    .continuations
                    .iter()
                    .all(|c| c.document.is_continuation_window()),
                "{rule}"
            );
        }
    }
}

#[test]
fn long_and_propagated_avoid_chains_keep_the_existing_paginator() {
    let blocks = "<section><p>text</p></section>".repeat(24);
    for rule in [
        "section:nth-child(-n+4){break-after:avoid}",
        "p{break-before:avoid-page}",
        "section::after{content:'end';break-after:avoid}",
    ] {
        let html = format!(
            "{ALTERNATING}<style>section{{height:30px}}p{{margin:0}}{rule}</style><body>{blocks}"
        );
        matches_existing_continuations(&html);
        let layout = laid_out(&html);
        assert!(!layout.out.continuations.is_empty());
        assert!(
            layout
                .out
                .continuations
                .iter()
                .all(|c| !c.document.is_continuation_window()),
            "{rule}"
        );
    }
}

#[test]
fn headings_stay_with_wrapping_paragraphs_in_bounded_windows() {
    let blocks: String = (0..20)
        .map(|i| {
            format!(
                "<h2>chapter{i}</h2><p>item{i}{}</p>",
                " test words".repeat(1 + i % 7)
            )
        })
        .collect();
    let html = format!(
        "{ALTERNATING}<style>h2,p{{margin:0;font:10px/12px serif}}h2{{break-after:avoid}}</style><body>{blocks}"
    );
    matches_existing_continuations(&html);
    let layout = laid_out(&html);
    assert!(!layout.out.continuations.is_empty());
    for copy in &layout.out.continuations {
        assert!(copy.document.is_continuation_window());
        assert!(copy.document.node_count() < layout.out.document.node_count());
    }
}

#[test]
fn mixed_avoid_edges_ignore_hidden_siblings_at_the_window_limit() {
    let blocks: String = (0..12)
        .map(|i| {
            format!(
                "<p class='next'>A{i}</p> <div style='display:none'>hidden</div>\
             <p>B{i}</p> <p class='prev next'>C{i}</p><p>D{i}</p>"
            )
        })
        .collect();
    let html = format!(
        "{ALTERNATING}<style>p{{margin:0;height:20px}}.next{{break-after:avoid}}\
         .prev{{break-before:avoid-page}}</style><body>{blocks}"
    );
    matches_existing_continuations(&html);
    let layout = laid_out(&html);
    // Chromium 152 keeps each four-block run together despite room for a fifth block.
    assert_eq!(layout.page_count(), 12);
    assert_eq!(layout.out.continuations.len(), 11);
    for (i, page) in layout.pages().enumerate() {
        let text: String = page.text_runs().iter().map(|run| run.text).collect();
        assert_eq!(text, format!("A{i}B{i}C{i}D{i}"));
        if i > 0 {
            assert!(page.document.is_continuation_window());
        }
    }
}

#[test]
fn block_wrappers_preserve_ancestors_and_body_content() {
    for style in [
        "",
        "margin:0 9px;padding:0 5px",
        "margin:2%;padding:3%",
        "margin-top:7px",
        "padding-top:6px",
        "margin-bottom:7px",
        "padding-bottom:6px",
        "margin:7px 9px; padding:6px 5px",
    ] {
        let blocks: String = (0..24).map(|i| format!("<p>Item {i}</p>")).collect();
        let html = format!(
            "{ALTERNATING}<style>x-wrap{{display:block;{style}}}p{{margin:0;break-before:page}}</style><body><main><x-wrap><article>{blocks}</article></x-wrap></main>"
        );
        let layout = laid_out(&html);
        assert_eq!(layout.page_count(), 24, "{style}");
        assert!(
            layout
                .out
                .continuations
                .iter()
                .all(|c| c.document.is_continuation_window()),
            "{style}"
        );
        matches_existing_continuations(&html);
        same_pages(&html);
    }
}

#[test]
fn block_wrappers_preserve_natural_breaks_and_collapsing_margins() {
    for style in [
        "",
        "margin:0 9px;padding:0 5px",
        "margin:7px 9px;padding:6px 5px",
        "margin:2%;padding:3%",
    ] {
        let blocks: String = (0..45)
            .map(|i| format!("<p>Item {i} {}</p>", "word ".repeat(3 + i % 9)))
            .collect();
        let html = format!(
            "{ALTERNATING}<style>x-wrap{{display:block;{style}}}p{{margin:3px 0;line-height:12px}}</style><body><main><x-wrap><article>{blocks}</article></x-wrap></main>"
        );
        let layout = laid_out(&html);
        assert!(!layout.out.continuations.is_empty());
        assert!(
            layout
                .out
                .continuations
                .iter()
                .all(|c| c.document.is_continuation_window()),
            "{style}"
        );
        matches_existing_continuations(&html);
    }
}

#[test]
fn block_wrappers_preserve_forced_breaks_with_percentage_spacing() {
    // Chromium 152 prints one item per A4 page. A changing percentage
    // basis must not swallow a forced break or repeat the top padding.
    let blocks: String = (0..100).map(|i| format!("<p>Item {i}</p>")).collect();
    let html = format!(
        "<!doctype html><style>@page{{size:A4;margin:2cm}}@page :left{{margin-left:3cm}}@page :right{{margin-left:1cm}}body,p{{margin:0;padding:0}}x-wrap{{display:block}}.outer{{margin:2%;padding:3%}}p{{font:12px/24px sans-serif;break-before:page}}</style><body><main class='outer'><x-wrap><x-wrap>{blocks}"
    );
    let layout = laid_out(&html);
    assert_eq!(layout.page_count(), 100);
    let mut baseline = None;
    for (i, page) in layout.pages().enumerate() {
        let runs = page.text_runs();
        let text: String = runs.iter().map(|r| r.text).collect();
        assert_eq!(text, format!("Item {i}"));
        if i > 0 {
            let y = runs[0].origin.1;
            assert!((y - *baseline.get_or_insert(y)).abs() < 0.001);
            assert!(page.document.is_continuation_window());
            assert!(page.document.node_count() <= 16);
        }
    }
}

#[test]
fn block_wrappers_keep_deep_custom_elements_and_source_ids() {
    let depth = 32;
    let wrappers = " <x-box> ".repeat(depth);
    let blocks: String = (0..12)
        .map(|i| format!("<p id='row{i}'>line{i}</p>"))
        .collect();
    let html = format!(
        "{ALTERNATING}<style>x-box{{display:block}}p{{margin:0;break-before:page}}</style><body><div style='display:none'>skip</div>{wrappers}{blocks}"
    );
    let layout = laid_out(&html);
    matches_existing_continuations(&html);
    assert_eq!(layout.page_count(), 12);
    for i in 1..12 {
        let page = layout.page(i).unwrap();
        assert!(page.document.is_continuation_window());
        assert!(page.document.node_count() <= depth + 11);
        let dom = page.dom();
        let mut id = page
            .fragments()
            .find(|f| dom.local_name(f.node()) == Some("p"))
            .unwrap()
            .node();
        assert_eq!(dom.attr(id, "id").unwrap(), format!("row{i}"));
        for _ in 0..depth {
            id = dom.parent(id).unwrap();
            assert_eq!(dom.local_name(id), Some("x-box"));
        }
    }
}

#[test]
fn block_wrappers_decline_boxes_that_depend_on_their_full_extent() {
    let blocks = "<p>item</p>".repeat(6);
    for style in [
        "background:red",
        "border:1px solid",
        "overflow:hidden",
        "break-inside:avoid",
        "margin-top:-5px",
        "display:flow-root",
        "min-height:120px",
    ] {
        let html = format!(
            "{ALTERNATING}<style>p{{margin:0;break-before:page}}</style><body><main style='{style}'>{blocks}</main>"
        );
        let layout = laid_out(&html);
        assert!(layout.page_count() > 1, "{style}");
        assert!(
            layout
                .out
                .continuations
                .iter()
                .all(|c| !c.document.is_continuation_window()),
            "{style}"
        );
    }
}

#[test]
fn token_windows_keep_branch_ancestors_across_sections() {
    for style in ["", "margin:7px 9px;padding:6px 5px", "margin:2%;padding:3%"] {
        let sections: String = (0..4)
            .map(|s| {
                let rows: String = (0..10).map(|i| format!("<p>Item {s}-{i}</p>")).collect();
                format!("<section><article>{rows}</article></section>")
            })
            .collect();
        let html = format!(
            "{ALTERNATING}<style>main,section{{{style}}}p,footer{{margin:0;break-before:page}}</style><body><header>intro</header><main>{sections}</main><footer>end</footer>"
        );
        let layout = laid_out(&html);
        assert_eq!(layout.page_count(), 42, "{style}");
        for (i, page) in layout.pages().enumerate().skip(1) {
            let text: String = page.text_runs().iter().map(|r| r.text).collect();
            let expected = if i == 41 {
                "end".to_owned()
            } else {
                format!("Item {}-{}", (i - 1) / 10, (i - 1) % 10)
            };
            assert_eq!(text, expected, "{style} {i}");
            if style.contains('%') {
                // Nested percentage offsets can invalidate the resume
                // position at the new width. Check the fallback too.
                assert!(!page.document.is_continuation_window());
                continue;
            }
            assert!(page.document.is_continuation_window());
            // The opening fragment of an offset main or section needs
            // its entire branch to report the original content height.
            let limit = match (style.is_empty(), i) {
                (false, 1) => 94,
                (false, i) if i % 10 == 1 => 32,
                _ => 22,
            };
            assert!(
                page.document.node_count() <= limit,
                "{style} {i} {}",
                page.document.node_count()
            );
        }
        // The intermediate omission path truncates offset content
        // rectangles. Use the whole document as the oracle for those.
        if style.is_empty() {
            matches_existing_continuations(&html);
        }
        same_pages(&html);
    }
}

#[test]
fn token_windows_preserve_natural_breaks_between_sibling_branches() {
    let sections: String = (0..6)
        .map(|s| {
            let rows: String = (0..12)
                .map(|i| format!("<p>Item {s}-{i} {}</p>", "word ".repeat(i % 7)))
                .collect();
            format!("<section><h2>Title {s}</h2><article>{rows}</article></section>")
        })
        .collect();
    let html = format!(
        "{ALTERNATING}<style>p,h2{{margin:3px 0;font:10px/12px serif}}</style><body><header>intro</header><main>{sections}</main><footer>end</footer>"
    );
    let layout = laid_out(&html);
    assert!(layout.page_count() > 8);
    assert!(
        layout
            .pages()
            .skip(1)
            .all(|p| p.document.is_continuation_window() && p.document.node_count() < 100)
    );
    same_pages(&html);
}

#[test]
fn branching_blocks_preserve_generated_headings_and_page_strings() {
    let sections: String = (0..3)
        .map(|s| {
            let headings: String = (0..8).map(|i| format!("<h2>T{}</h2>", s * 8 + i)).collect();
            format!("<section>{headings}</section>")
        })
        .collect();
    let html = format!(
        "{ALTERNATING}<style>@page{{margin-top:10px;@top-center{{content:string(title)}}}}body{{counter-reset:ch}}h2{{margin:0;font:10px/10px serif;break-before:page;counter-increment:ch;string-set:title content(text)}}h2::before{{content:counter(ch) '. '}}h2::after{{content:'!'}}</style><body><header>intro</header><main>{sections}</main><footer>end</footer>"
    );
    same_pages(&html);
    let layout = laid_out(&html);
    let page = layout.page(17).unwrap();
    assert!(page.document.is_continuation_window());
    assert!(page.document.node_count() < 20);
    assert_eq!(page.margin_boxes()[0].content, "T16");
    assert_eq!(
        page.text_runs().iter().map(|r| r.text).collect::<String>(),
        "17. T16!"
    );
}

#[test]
fn generated_wrapper_content_keeps_the_branch_whole() {
    let rows = "<p>text</p>".repeat(10);
    for pseudo in ["before", "after"] {
        let html = format!(
            "{ALTERNATING}<style>main::{pseudo}{{content:'label';display:block}}p{{margin:0;break-before:page}}</style><body><main>{rows}</main>"
        );
        let layout = laid_out(&html);
        assert!(layout.page_count() >= 10);
        assert!(layout.pages().all(|p| !p.document.is_continuation_window()));
        same_pages(&html);
    }
}

#[test]
fn aligned_branches_measure_all_descendant_lines_together() {
    let rows = format!(
        "<p>the longest line in the group</p>{}",
        "<p>short</p>".repeat(12)
    );
    for (selector, align) in [
        ("main", "end"),
        ("main", "center"),
        ("body", "end"),
        ("html", "center"),
    ] {
        let html = format!(
            "{ALTERNATING}<style>{selector}{{text-group-align:{align}}}p{{margin:0;break-before:page}}</style><body><header>intro</header><main>{rows}</main><footer>end</footer>"
        );
        same_pages(&html);
        let layout = laid_out(&html);
        let page = layout.page(9).unwrap();
        if selector == "main" {
            assert!(page.document.is_continuation_window());
            assert_eq!(
                page.fragments()
                    .filter(|f| page.dom().local_name(f.node()) == Some("p"))
                    .count(),
                1
            );
            assert!(page.document.node_count() >= 29);
        } else {
            assert!(!page.document.is_continuation_window());
        }
    }
}

fn compact_schedule_document(css: &str) -> String {
    let rows: String = (0..24).map(|i| format!("<p>Item {i}</p>")).collect();
    format!(
        "{ALTERNATING}<style>p,footer{{margin:0;break-before:page}}{css}</style><body><header>intro</header><main><article>{rows}</article></main><footer>end</footer>"
    )
}

#[test]
fn uniform_paragraphs_need_only_one_page_and_two_more_blocks() {
    use crate::render::continuation::SCHEDULE_PASSES;
    let html = format!(
        "{ALTERNATING}<style>p{{margin:0;line-height:10px}}</style><body><main>{}</main>",
        "<p>Item</p>".repeat(200)
    );
    SCHEDULE_PASSES.set(0);
    let layout = laid_out(&html);
    assert_eq!(layout.page_count(), 20);
    assert_eq!(SCHEDULE_PASSES.get(), 19);
    for copy in &layout.out.continuations {
        assert!(copy.document.is_continuation_window());
        // Ten paragraphs per page, two nodes per paragraph, plus the shell and main.
        assert!(copy.document.node_count() <= 4 + 2 * 12);
        // Only this page's ten paragraphs still need their shaped lines.
        let retained = (0..copy.document.node_count())
            .filter_map(|id| copy.document.get_node(id)?.ifc_lines())
            .count();
        assert_eq!(retained, 10);
    }
    same_pages(&html);
}

#[test]
fn natural_breaks_learn_different_window_sizes_for_wrapping_inline_blocks() {
    let html = format!(
        "{ALTERNATING}<style>p{{margin:0;font:0px/10px serif}}span{{display:inline-block;width:85px;height:10px;vertical-align:top}}</style><body><main>{}</main>",
        "<p><span></span> <span></span></p>".repeat(120)
    );
    let layout = laid_out(&html);
    assert_eq!(layout.page_count(), 16);
    // Each narrow page wraps the pair onto two lines. Once both sides
    // have been seen, only the wide pages need two full sets of ten.
    for copy in layout.out.continuations.iter().skip(2) {
        assert!(copy.document.is_continuation_window());
        let paragraphs = if copy.first_page % 2 == 1 { 11 } else { 21 };
        assert!(copy.document.node_count() <= 4 + 4 * paragraphs);
    }
    same_pages(&html);
}

#[test]
fn compact_schedule_covers_the_next_window_in_one_pass() {
    use crate::render::continuation::{MEASURE_PASSES, SCHEDULE_PASSES};
    let html = compact_schedule_document("");
    SCHEDULE_PASSES.set(0);
    MEASURE_PASSES.set(0);
    let layout = laid_out(&html);
    assert_eq!(layout.page_count(), 26);
    assert!(
        layout
            .pages()
            .skip(1)
            .all(|p| p.document.is_continuation_window())
    );
    // The first resume names main. The rest name first-child text blocks.
    assert_eq!((SCHEDULE_PASSES.get(), MEASURE_PASSES.get()), (25, 1));
    same_pages(&html);
}

#[test]
fn compact_schedule_predicts_alternating_heights_and_preserves_breaks() {
    use crate::render::continuation::SCHEDULE_PASSES;
    let css = "@page :left{margin-bottom:25px}";
    let html = compact_schedule_document(css);
    SCHEDULE_PASSES.set(0);
    let layout = laid_out(&html);
    assert_eq!(layout.page_count(), 26);
    assert!(
        layout
            .pages()
            .skip(1)
            .all(|p| p.document.is_continuation_window())
    );
    assert_eq!(SCHEDULE_PASSES.get(), 25);
    same_pages(&html);

    // Named pages use the fallback path and can interrupt the pattern.
    same_pages(&compact_schedule_document(
        "@page short{margin-bottom:25px} p:nth-child(3n){page:short}",
    ));

    let rows: String = (0..65)
        .map(|i| format!("<p>Item {i} {}</p>", "word ".repeat(i % 9)))
        .collect();
    let natural = format!(
        "{ALTERNATING}<style>{css}p{{margin:0;line-height:12px}}</style><body><main>{rows}</main>"
    );
    let layout = laid_out(&natural);
    assert!(layout.page_count() > 6);
    assert!(
        layout
            .pages()
            .skip(1)
            .all(|p| p.document.is_continuation_window())
    );
    same_pages(&natural);
}

#[test]
fn compact_schedule_does_not_charge_the_lookahead_to_the_page_limit() {
    let html = compact_schedule_document("");
    let doc = dom(&html);
    let limited = |limit| {
        layout(
            &doc,
            PageDefaults::default(),
            LayoutConfig::builder()
                .limits(
                    raikiri_traits::RenderLimits::builder()
                        .max_document_pages(Some(limit))
                        .build(),
                )
                .build(),
            LayoutOptions::new(),
        )
    };
    let result = completed(limited(26).unwrap());
    assert_eq!(result.page_count(), 26);
    assert!(result.page(25).unwrap().document.is_continuation_window());
    assert!(matches!(
        limited(25),
        Err(RenderError::LimitExceeded {
            kind: raikiri_traits::LimitKind::Pages,
            limit: 25,
            actual: 26
        })
    ));
}

#[test]
fn compact_schedule_measures_insets_and_retained_predecessors() {
    use crate::render::continuation::MEASURE_PASSES;
    for css in ["main{padding-top:5px}", "p{padding-top:4px}"] {
        let html = compact_schedule_document(css);
        MEASURE_PASSES.set(0);
        let layout = laid_out(&html);
        assert!(
            layout
                .pages()
                .skip(1)
                .all(|p| p.document.is_continuation_window()),
            "{css}"
        );
        assert!(
            MEASURE_PASSES.get() >= 24,
            "{css}: {}",
            MEASURE_PASSES.get()
        );
        assert_eq!(
            layout.page(2).unwrap().document.ifc_last_build(),
            Some(raikiri_dom::IfcBuildMode::Retained)
        );
        same_pages(&html);
    }
}

#[test]
fn compact_schedule_keeps_the_child_margin_inside_the_branch() {
    let html = compact_schedule_document("p{margin-top:3px}");
    LEAVE_CONTENT_OUT.set(false);
    let full = laid_out(&html);
    LEAVE_CONTENT_OUT.set(true);
    let compact = laid_out(&html);
    assert_eq!(compact.page_count(), full.page_count());
    for (a, b) in compact.pages().zip(full.pages()).skip(1) {
        assert!(a.document.is_continuation_window());
        assert_eq!(a.fragments().count(), b.fragments().count());
        for (f, g) in a.fragments().zip(b.fragments()) {
            assert_eq!(f.node(), g.node());
            // As in pages(), the unpainted layout roots size to the
            // retained content. Check the geometry of every content box.
            if matches!(a.dom().local_name(f.node()), Some("html" | "body")) {
                continue;
            }
            let (r, s) = (f.rect(), g.rect());
            // Translating the retained predecessor changes the rounding
            // of the child edges. The parent must still start at zero.
            assert!(
                (r.y - s.y).abs() < 0.001 && (r.height - s.height).abs() < 0.001,
                "page {} {:?}: {r:?} {s:?}",
                a.index(),
                f.node()
            );
            assert_eq!((r.x, r.width), (s.x, s.width));
        }
        assert_eq!(a.text_runs().len(), b.text_runs().len());
        for (x, y) in a.text_runs().iter().zip(b.text_runs()) {
            assert_eq!(x.text, y.text);
            assert_eq!(x.origin.0, y.origin.0);
            assert!((x.origin.1 - y.origin.1).abs() < 0.001);
        }
    }
}

#[test]
fn repeated_paragraphs_rewrap_in_alternating_windows() {
    let rows: String = (0..60)
        .map(|i| match i % 10 {
            0 => format!("<p>Heading {i}</p>"),
            1 => "<p lang='fr'>One moderately long paragraph</p>".into(),
            2 => "<p style='font-style:italic'>One moderately long paragraph</p>".into(),
            _ => "<p>One moderately long paragraph</p>".into(),
        })
        .collect();
    let html = format!(
        "{ALTERNATING}<style>p{{margin:0;font:12px/20px serif}}</style><main>{rows}</main>"
    );
    same_pages(&html);
    let layout = laid_out(&html);
    assert!(layout.out.continuations.len() > 2);
    assert!(
        layout
            .out
            .continuations
            .iter()
            .all(|copy| copy.document.is_continuation_window())
    );
}

#[test]
fn compact_resume_skips_measurement_for_simple_inline_spans() {
    use crate::render::continuation::MEASURE_PASSES;
    let html =
        compact_schedule_document("span{color:red}").replace("Item ", "Item <span>red</span> ");
    MEASURE_PASSES.set(0);
    let layout = laid_out(&html);
    assert_eq!(layout.page_count(), 26);
    assert_eq!(MEASURE_PASSES.get(), 1);
    for i in 0..24 {
        let page = layout.page(i + 1).unwrap();
        assert!(page.document.is_continuation_window());
        let text: String = page.text_runs().iter().map(|run| run.text).collect();
        assert_eq!(text, format!("Item red {i}"));
        let width = if i % 2 == 0 { 150.0 } else { 200.0 };
        assert_eq!(page.geometry().content_box.width, width);
        assert!(
            page.fragments()
                .any(|f| f.rect().width == width && f.rect().height == 10.0)
        );
    }
    same_pages(&html);
}

#[test]
fn decorated_inline_overhang_stays_on_the_page_of_its_text() {
    let html = compact_schedule_document("span{background:yellow;border:1px solid blue}")
        .replace("Item ", "Item <span>red</span> ");
    let layout = laid_out(&html);
    assert_eq!(layout.page_count(), 26);
    for index in 0..26 {
        let page = layout.page(index).unwrap();
        let mut spans = page
            .fragments()
            .filter(|f| page.dom().local_name(f.node()) == Some("span"));
        if (1..=24).contains(&index) {
            let span = spans.next().expect("the item has a decorated span");
            assert_eq!(span.is_first_fragment(), Some(true));
            assert_eq!(span.is_last_fragment(), Some(true));
        }
        assert!(spans.next().is_none(), "stray decoration on page {index}");
    }
}

#[test]
fn shorter_windows_keep_the_break_before_a_decorated_paragraph() {
    let rows: String = (0..48)
        .map(|i| {
            let text = words([2, 3, 18, 1, 22, 5][i % 6]);
            format!("<p>Item {i} <span>{text}</span></p>")
        })
        .collect();
    let html = format!(
        "{ALTERNATING}<style>p{{margin:0;orphans:2;widows:2}}span{{color:red}}</style><main>{rows}</main>"
    );
    same_pages(&html);
    let layout = laid_out(&html);
    assert!(layout.out.continuations.len() > 2);
    assert!(
        layout
            .out
            .continuations
            .iter()
            .all(|c| c.document.is_continuation_window())
    );
}
