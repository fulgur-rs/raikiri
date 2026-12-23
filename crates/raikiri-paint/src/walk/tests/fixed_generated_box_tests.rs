use super::*;

/// The red pixels `(x0, y0, x1, y1)` painted on each 100x100 page of
/// `markup`, if any.
fn red_bounds(markup: &str) -> Vec<Option<(usize, usize, usize, usize)>> {
    let mut parsed =
        raikiri_html::parse(markup.as_bytes(), &raikiri_html::ParseOptions::new()).unwrap();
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
            let buffer =
                anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
                    |renderer| renderer.append_scene(scene, Affine::IDENTITY),
                    100,
                    100,
                );
            let red = |x: usize, y: usize| {
                let pixel = &buffer[(y * 100 + x) * 4..][..3];
                pixel[0] > 200 && pixel[1] < 50 && pixel[2] < 50
            };
            let points: Vec<_> = (0..100)
                .flat_map(|y| (0..100).map(move |x| (x, y)))
                .filter(|&(x, y)| red(x, y))
                .collect();
            let xs = points.iter().map(|point| point.0);
            let ys = points.iter().map(|point| point.1);
            Some((xs.clone().min()?, ys.clone().min()?, xs.max()?, ys.max()?))
        })
        .collect()
}

/// A fixed `::before` whose containing block is the viewport repeats on
/// every page at the same place (CSS 2.1 §9.6.1); inside a transformed
/// element, which contains it, it stays with the element (CSS Transforms 1
/// §3).
#[test]
fn a_viewport_fixed_pseudo_element_box_repeats_on_every_page() {
    let markup = |spacer: &str, owner: &str| {
        format!(
            "<!DOCTYPE html><style>@page{{margin:0}}body{{margin:0}}\
             .p::before{{content:'';position:fixed;top:10px;left:20px;\
             width:30px;height:40px;background:red}}</style>\
             <body>{spacer}<div class=p style='height:250px;{owner}'></div></body>"
        )
    };
    let box_at = Some((20, 10, 49, 49));
    assert_eq!(red_bounds(&markup("", "")), [box_at; 3]);
    assert_eq!(
        red_bounds(&markup("<div style='height:150px'></div>", "")),
        [box_at; 4]
    );
    assert_eq!(
        red_bounds(&markup("", "transform:translateX(0)")),
        [box_at, None, None]
    );
}
