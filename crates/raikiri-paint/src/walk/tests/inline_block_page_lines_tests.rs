use super::*;

fn page_buffers(markup: &str) -> Vec<Vec<u8>> {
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
                false,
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

fn ink_runs(buffer: &[u8]) -> Vec<(usize, usize)> {
    let dark = |y: usize| (0..100).any(|x| buffer[(y * 100 + x) * 4] < 128);
    let mut runs = Vec::new();
    let mut y = 0;
    while y < 100 {
        if dark(y) {
            let s = y;
            while y < 100 && dark(y) {
                y += 1;
            }
            runs.push((s, y - 1));
        } else {
            y += 1;
        }
    }
    runs
}

#[test]
fn lines_inside_an_inline_block_stay_where_they_cross_a_page_end() {
    let page = |content: &str| {
        page_buffers(&format!(
            "<!DOCTYPE html><style>@page{{margin:0}}\
             body{{margin:0;background:white;font:20px/30px Ahem}}</style>{content}"
        ))
    };
    // An atomic inline is monolithic: its fourth line, 90px to 120px down,
    // shows at the end of the first page and the top of the second, and the
    // line after it follows 30px further down.
    for display in ["inline-block", "inline-flex", "inline-grid", "inline-table"] {
        let pages = page(&format!(
            "<div style='display:{display};width:20px;vertical-align:top'>\
             <div>a b c X d</div></div>"
        ));
        assert_eq!(pages.len(), 2, "{display}");
        assert_eq!(
            ink_runs(&pages[0]),
            [(5, 24), (35, 54), (65, 84), (95, 99)],
            "{display}"
        );
        assert_eq!(ink_runs(&pages[1]), [(0, 14), (25, 44)], "{display}");
    }
    // A block's lines move whole to the next page.
    let pages = page("<div style='width:20px'>a b c X d</div>");
    assert_eq!(ink_runs(&pages[0]), [(5, 24), (35, 54), (65, 84)]);
    assert_eq!(ink_runs(&pages[1]), [(5, 24), (35, 54)]);
}
