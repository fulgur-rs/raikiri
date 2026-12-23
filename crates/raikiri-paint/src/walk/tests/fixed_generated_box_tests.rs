use super::*;

/// The RGBA pixels painted on each 100x100 page of `markup`.
fn render_pages(markup: &str) -> Vec<Vec<u8>> {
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
            anyrender::render_to_buffer::<anyrender_vello_cpu::VelloCpuImageRenderer, _>(
                |renderer| renderer.append_scene(scene, Affine::IDENTITY),
                100,
                100,
            )
        })
        .collect()
}

/// The red pixels `(x0, y0, x1, y1)` painted on each 100x100 page of
/// `markup`, if any.
fn red_bounds(markup: &str) -> Vec<Option<(usize, usize, usize, usize)>> {
    render_pages(markup)
        .iter()
        .map(|buffer| {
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

/// The transform of an out-of-flow or floated `::before` moves its box (CSS
/// Transforms 1 §3), and `scale(0)` hides it.
#[test]
fn an_out_of_flow_pseudo_element_box_takes_its_transform() {
    for style in [
        "position:absolute;top:0;left:0",
        "position:fixed;top:0;left:0",
        "float:left",
    ] {
        let markup = |transform: &str| {
            format!(
                "<!DOCTYPE html><style>@page{{margin:0}}body{{margin:0}}\
                 .p::before{{content:'';{style};transform:{transform};\
                 width:30px;height:40px;background:red}}</style>\
                 <body><div class=p style='position:relative'></div></body>"
            )
        };
        assert_eq!(
            red_bounds(&markup("translateX(50px)")),
            [Some((50, 0, 79, 39))],
            "{style}"
        );
        assert_eq!(red_bounds(&markup("scale(0)")), [None], "{style}");
    }
}

/// A positioned `::before` with a negative `z-index` paints below the
/// in-flow blocks of its stacking context (CSS 2.1 Appendix E step 3), as a
/// positioned element does.
#[test]
fn a_negative_level_pseudo_element_box_paints_below_in_flow_blocks() {
    for (style, owner) in [
        (
            ".p::before{content:'';position:absolute;z-index:-1;top:0;left:0;width:50px;height:50px;background:red}",
            "<div class=p><div style='height:50px;background:blue'></div></div>",
        ),
        (
            "",
            "<div><div style='height:50px;background:blue'></div><div style='position:absolute;z-index:-1;top:0;left:0;width:50px;height:50px;background:red'></div></div>",
        ),
    ] {
        let markup = format!(
            "<!DOCTYPE html><style>@page{{margin:0}}body{{margin:0}}{style}</style><body>{owner}</body>"
        );
        assert_eq!(red_bounds(&markup), [None], "{owner}");
    }
}

/// The box of an out-of-flow `::before` of a translucent inline element
/// paints inside that element's opacity (CSS Color 4 §3.3).
#[test]
fn an_out_of_flow_pseudo_element_box_paints_inside_its_inline_element_opacity() {
    for (opacity, painted) in [("0", None), ("1", Some((0, 0, 29, 39)))] {
        let markup = format!(
            "<!DOCTYPE html><style>@page{{margin:0}}body{{margin:0}}\
             .p::before{{content:'';position:absolute;top:0;left:0;\
             width:30px;height:40px;background:red}}</style>\
             <body><div>a <span class=p style='opacity:{opacity}'>b</span></div></body>"
        );
        assert_eq!(red_bounds(&markup), [painted], "opacity {opacity}");
    }
}

/// The box of an out-of-flow `::before` of a translucent inline element
/// composites in one group with the element's own paint, so where the two
/// overlap the element's opacity applies once (CSS Color 4 §3.3).
#[test]
fn an_out_of_flow_pseudo_element_box_composites_with_its_inline_element() {
    let pages = render_pages(
        "<!DOCTYPE html><style>@page{margin:0}body{margin:0}\
         .p::before{content:'';position:absolute;top:0;left:0;\
         width:10px;height:60px;background:red}</style>\
         <body><div><span class=p style='opacity:.5;background:red;color:red'>\
         bbbb</span></div></body>",
    );
    let [page] = &pages[..] else {
        panic!("one page");
    };
    let pixel = |x: usize, y: usize| page[(y * 100 + x) * 4..][..3].to_vec();
    // The element's background alone, both pieces together, and the box
    // alone below the line.
    let (element, both, pseudo) = (pixel(30, 4), pixel(4, 4), pixel(4, 50));
    assert!(element[1] > 100 && element[1] < 160, "{element:?}");
    assert_eq!(both, element);
    assert_eq!(pseudo, element);
}

/// The box of an out-of-flow `::before` with a negative stack level paints
/// below the lines of its paragraph (CSS 2.1 Appendix E steps 3 and 7).
#[test]
fn a_negative_level_pseudo_element_box_paints_below_the_lines() {
    for owner in ["div", "span"] {
        let pages = render_pages(&format!(
            "<!DOCTYPE html><style>@page{{margin:0}}body{{margin:0}}\
             .p{{position:relative;font:40px/1 serif;color:blue}}\
             .p::before{{content:'';position:absolute;top:0;left:0;\
             z-index:-1;width:100px;height:60px;background:red}}</style>\
             <body><div><{owner} class=p>MMM</{owner}></div></body>"
        ));
        let [page] = &pages[..] else {
            panic!("one page");
        };
        let blue = (0..60 * 100)
            .filter(|at| {
                let pixel = &page[at * 4..][..3];
                pixel[2] > 200 && pixel[0] < 50
            })
            .count();
        assert!(blue > 100, "{owner}: {blue} blue pixels");
    }
}

/// The box of an out-of-flow `::before` of a positioned inline element with
/// a stack level paints inside that element's stacking context, at the
/// element's level, whatever its own level (CSS 2.1 Appendix E step 8).
#[test]
fn an_out_of_flow_pseudo_element_box_paints_inside_its_inline_stacking_context() {
    let pages = render_pages(
        "<!DOCTYPE html><style>@page{margin:0}body{margin:0}\
         .p{position:relative;z-index:0}\
         .p::before{content:'';position:absolute;top:0;left:0;\
         z-index:2;width:60px;height:60px;background:red}</style>\
         <body><div><span class=p>M</span></div>\
         <div style='position:absolute;z-index:1;top:0;left:0;\
         width:60px;height:60px;background:blue'></div></body>",
    );
    let [page] = &pages[..] else {
        panic!("one page");
    };
    let pixel = &page[(30 * 100 + 30) * 4..][..3];
    assert!(pixel[2] > 200 && pixel[0] < 50, "{pixel:?}");
}

/// The clip of an element that does not contain its out-of-flow
/// `::before` leaves the pseudo-element's box alone (CSS Overflow 3 §3).
#[test]
fn an_out_of_flow_pseudo_element_box_escapes_its_elements_clip() {
    for (position, content) in [
        ("fixed", "a"),
        ("absolute", "a"),
        ("fixed", "<div>a</div>"),
        ("absolute", "<div>a</div>"),
        ("fixed", "<span style='position:relative'>a</span>"),
        ("absolute", "<div style='position:relative'>a</div>"),
    ] {
        let markup = format!(
            "<!DOCTYPE html><style>@page{{margin:0}}body{{margin:0}}\
             .p::before{{content:'';position:{position};top:50px;left:20px;\
             width:30px;height:20px;background:red}}</style>\
             <body><div class=p style='overflow:hidden;height:10px'>{content}</div></body>"
        );
        assert_eq!(
            red_bounds(&markup),
            [Some((20, 50, 49, 69))],
            "{position} {content}"
        );
    }
}

/// A fixed `::before` at its static position along the block axis is drawn
/// from the page that holds that position on, not on the pages before it
/// (Chromium).
#[test]
fn a_fixed_pseudo_element_box_at_its_static_position_skips_earlier_pages() {
    let bounds = red_bounds(
        "<!DOCTYPE html><style>@page{margin:0}body{margin:0}\
         .p::before{content:'';position:fixed;left:20px;\
         width:30px;height:20px;background:red}</style>\
         <body><div style='height:150px'></div><div class=p>a</div>\
         <div style='height:150px'></div></body>",
    );
    assert_eq!(bounds[0], None, "{bounds:?}");
    assert!(
        bounds[1].is_some() && bounds[1..].iter().all(|page| *page == bounds[1]),
        "{bounds:?}"
    );
}
