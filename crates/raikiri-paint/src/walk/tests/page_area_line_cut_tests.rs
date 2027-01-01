use super::*;

/// Lay `markup` out on 100x100 pages with the Ahem font and paint each page
/// into an RGBA buffer.
pub(super) fn page_buffers(markup: &str) -> Vec<Vec<u8>> {
    let mut parsed =
        raikiri_html::parse(markup.as_bytes(), &raikiri_html::ParseOptions::new()).unwrap();
    parsed.dom.set_font_collection(
        raikiri_dom::build_wpt_font_collection(std::path::Path::new(FONT_DIR)).expect("collection"),
    );
    let cascade = raikiri_html::build_cascaded(&parsed).expect("the cascade succeeds");
    let mut page = PageBox::new();
    page.width = 100.0;
    page.height = 100.0;
    let pages = raikiri_dom::layout_pages(&mut parsed.dom, &cascade, page).unwrap();
    let count = u32::try_from(pages.len()).unwrap();
    (0u32..)
        .zip(&pages)
        .map(|(index, slice)| {
            let mut scene = Scene::new();
            crate::paint_single_page_with_origin_and_page(
                &mut scene,
                &parsed.dom,
                &cascade,
                page,
                slice.content_origin_y,
                index,
                count,
                index % 2 == 1,
            )
            .unwrap();
            anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
                |renderer| renderer.append_scene(scene, Affine::IDENTITY),
                100,
                100,
            )
        })
        .collect()
}

/// The first and last rows of `buffer` with a dark pixel in columns
/// `x0..x1`, if any.
fn ink_rows(buffer: &[u8], x0: usize, x1: usize) -> Option<(usize, usize)> {
    let dark = |y: usize| (x0..x1).any(|x| buffer[(y * 100 + x) * 4] < 128);
    let first = (0..100).find(|&y| dark(y))?;
    let last = (0..100).rev().find(|&y| dark(y))?;
    Some((first, last))
}

#[test]
fn a_line_taller_than_the_page_area_is_cut_at_its_edges() {
    let pages = page_buffers(
        "<!DOCTYPE html><style>@page{margin:20px 0}body{margin:0;background:white}</style>\
         <div style='font:80px/80px Ahem'>a</div><div style='font:10px/10px Ahem'>a</div>",
    );
    assert!(pages.len() >= 2);
    // The 80px line fills the page area of the first page down to its end,
    // and goes on in the page area of the next one.
    assert_eq!(ink_rows(&pages[0], 0, 80), Some((20, 79)));
    assert_eq!(ink_rows(&pages[1], 20, 80), Some((20, 39)));
}

#[test]
fn a_line_inside_an_inline_block_is_cut_at_the_page_area() {
    let pages = page_buffers(
        "<!DOCTYPE html><style>@page{margin:20px 0}body{margin:0;background:white}</style>\
         <div style='font:10px/10px Ahem'><div style='display:inline-block;width:10px;\
         vertical-align:top;line-height:25px'>a b X d</div></div>",
    );
    assert!(pages.len() >= 2);
    for (index, page) in pages.iter().enumerate() {
        if let Some((first, last)) = ink_rows(page, 0, 100) {
            assert!(first >= 20 && last < 80, "page {index}: {first}..={last}");
        }
    }
}

#[test]
fn the_text_of_a_translucent_span_on_a_tall_line_is_cut_with_it() {
    // The span's paint goes to a scene of its own, composited later.
    let pages = page_buffers(
        "<!DOCTYPE html><style>@page{margin:20px 0}body{margin:0;background:white}</style>\
         <div style='font:80px/80px Ahem'><span style='opacity:.9'>a</span></div>\
         <div style='font:10px/10px Ahem'>a</div>",
    );
    assert!(pages.len() >= 2);
    assert_eq!(ink_rows(&pages[0], 0, 80), Some((20, 79)));
    // The 10px line below starts at the left.
    assert_eq!(ink_rows(&pages[1], 10, 80), Some((20, 39)));
}

#[test]
fn a_relative_offset_moves_the_line_but_not_the_page_area_that_cuts_it() {
    // The 80px line moves 10px down: the first page's area still ends at
    // 80, and the next page's starts at 20, where the line goes on.
    for position in ["", "float:left;"] {
        let pages = page_buffers(&format!(
            "<!DOCTYPE html><style>@page{{margin:20px 0}}body{{margin:0;background:white}}</style>\
             <div style='{position}position:relative;top:10px;font:80px/80px Ahem'>a</div>\
             <div style='clear:both;font:10px/10px Ahem'>a</div>"
        ));
        assert_eq!(ink_rows(&pages[0], 20, 80), Some((30, 79)), "{position}");
        assert_eq!(ink_rows(&pages[1], 20, 80), Some((20, 49)), "{position}");
    }
}
