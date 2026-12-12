//! Drawing on the raster path: bounded before resvg starts, and a panic in
//! resvg fails the picture instead of the caller.

use std::time::{Duration, Instant};

use std::sync::Arc;

use crate::{
    SvgDocument, SvgDrawBudget, SvgError, SvgFontRequest, SvgFontSource, SvgRootStyle, SvgViewport,
    SvgWorkBudget,
};
use raikiri_traits::DecodedImage;
use raikiri_traits::vector::FontFace;

const AHEM: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/Ahem.ttf"));

/// Gives every request the Ahem face, in which each letter is a full square.
struct Ahem;

impl SvgFontSource for Ahem {
    fn select(&self, _request: &SvgFontRequest) -> Option<FontFace> {
        let data: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(AHEM);
        Some(FontFace::new(data, 0))
    }

    fn fallback(&self, _request: &SvgFontRequest, _ch: char) -> Option<FontFace> {
        None
    }
}

const SVG_NAMESPACE: &str = "http://www.w3.org/2000/svg";

/// A document of `width` by `height` whose content is `body`.
fn document(width: u32, height: u32, body: &str) -> SvgDocument {
    SvgDocument::parse(
        format!("<svg xmlns='{SVG_NAMESPACE}' width='{width}' height='{height}'>{body}</svg>")
            .as_bytes(),
    )
    .unwrap()
}

fn rasterize(svg: &SvgDocument, width: u32, height: u32) -> Result<DecodedImage, SvgError> {
    svg.rasterize(
        SvgViewport {
            width: width as f32,
            height: height as f32,
        },
        SvgRootStyle::default(),
        None,
    )
}

/// The budget `result` failed over.
fn exceeded(result: Result<DecodedImage, SvgError>) -> SvgDrawBudget {
    match result {
        Err(SvgError::DrawLimitExceeded {
            budget,
            requested,
            limit,
        }) => {
            assert!(requested > limit, "{requested} is within {limit}");
            budget
        }
        Err(other) => panic!("expected a draw limit, got {other:?}"),
        Ok(_) => panic!("expected a draw limit, got a picture"),
    }
}

fn red_pixels(image: &DecodedImage) -> usize {
    image
        .rgba
        .chunks_exact(4)
        .filter(|pixel| pixel[0] == 255 && pixel[3] == 255)
        .count()
}

#[test]
fn many_fills_over_the_whole_canvas_exceed_the_work_budget() {
    // 1,100 fills of four million pixels ask for more than 2^32 pixel
    // operations; resvg would take minutes over them.
    let body = "<rect width='100%' height='100%' fill='red' fill-opacity='.5'/>".repeat(1100);
    let svg = document(2000, 2000, &body);
    let started = Instant::now();
    assert_eq!(exceeded(rasterize(&svg, 2000, 2000)), SvgDrawBudget::Work);
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn the_same_fills_on_a_small_canvas_are_drawn() {
    let body = "<rect width='100%' height='100%' fill='red'/>".repeat(1100);
    let svg = document(20, 20, &body);
    let image = rasterize(&svg, 20, 20).unwrap();
    assert_eq!(red_pixels(&image), 400);
}

#[test]
fn a_shape_is_charged_only_for_the_pixels_on_the_canvas() {
    // Each rectangle reaches far beyond the canvas, which resvg does not fill.
    let body = "<rect x='-1e6' y='-1e6' width='2e6' height='2e6' fill='red'/>".repeat(200);
    let svg = document(100, 100, &body);
    let image = rasterize(&svg, 100, 100).unwrap();
    assert_eq!(red_pixels(&image), 100 * 100);
}

#[test]
fn many_strokes_over_the_whole_canvas_exceed_the_work_budget() {
    let body =
        "<path d='M0 0L2000 2000' stroke='red' stroke-width='4000' fill='none'/>".repeat(1100);
    let svg = document(2000, 2000, &body);
    assert_eq!(exceeded(rasterize(&svg, 2000, 2000)), SvgDrawBudget::Work);
}

/// `levels` groups with `attributes`, each nested in the one before and
/// each first painting a shape far larger than the canvas.
fn nested_groups(levels: usize, attributes: &str) -> String {
    let mut body = String::new();
    for _ in 0..levels {
        body.push_str(&format!(
            "<g {attributes}><rect x='-1e5' y='-1e5' width='2e5' height='2e5' fill='red'/>"
        ));
    }
    body.push_str(&"</g>".repeat(levels));
    body
}

#[test]
fn nested_opacity_groups_exceed_the_held_bytes_budget() {
    // Each layer is clamped to five canvases a side, 25 canvases of 1,000 by
    // 1,000 pixels, and all of them along the nesting are alive at once.
    let svg = document(1000, 1000, &nested_groups(12, "opacity='.99'"));
    assert_eq!(
        exceeded(rasterize(&svg, 1000, 1000)),
        SvgDrawBudget::HeldBytes
    );
}

#[test]
fn nested_opacity_groups_within_the_canvas_are_drawn() {
    let mut body = String::new();
    for _ in 0..20 {
        body.push_str("<g opacity='1' style='isolation:isolate'>");
    }
    body.push_str("<rect width='50' height='50' fill='red'/>");
    body.push_str("<rect width='50' height='50' fill='blue' visibility='hidden'/>");
    // A layer this far from the canvas is one resvg cannot place.
    body.push_str("<g opacity='.5'><rect x='1e7' width='10' height='10'/></g>");
    body.push_str(&"</g>".repeat(20));
    let svg = document(50, 50, &body);
    let image = rasterize(&svg, 50, 50).unwrap();
    assert_eq!(red_pixels(&image), 50 * 50);
}

#[test]
fn a_chain_of_clip_paths_exceeds_the_held_bytes_budget() {
    // resvg keeps a buffer of the layer's size for each link of the chain
    // while it applies the next one.
    let mut body = String::from("<defs>");
    for index in 0..80 {
        let next = if index + 1 < 80 {
            format!(" clip-path='url(#c{})'", index + 1)
        } else {
            String::new()
        };
        body.push_str(&format!(
            "<clipPath id='c{index}'{next}><rect width='100%' height='100%'/></clipPath>"
        ));
    }
    body.push_str("</defs><rect width='100%' height='100%' fill='red' clip-path='url(#c0)'/>");
    let svg = document(2000, 2000, &body);
    assert_eq!(
        exceeded(rasterize(&svg, 2000, 2000)),
        SvgDrawBudget::HeldBytes
    );
}

#[test]
fn a_chain_of_masks_exceeds_the_held_bytes_budget() {
    let mut body = String::from("<defs>");
    for index in 0..80 {
        let next = if index + 1 < 80 {
            format!(" mask='url(#m{})'", index + 1)
        } else {
            String::new()
        };
        body.push_str(&format!(
            "<mask id='m{index}'{next}><rect width='100%' height='100%' fill='white'/></mask>"
        ));
    }
    body.push_str("</defs><rect width='100%' height='100%' fill='red' mask='url(#m0)'/>");
    let svg = document(2000, 2000, &body);
    assert_eq!(
        exceeded(rasterize(&svg, 2000, 2000)),
        SvgDrawBudget::HeldBytes
    );
}

#[test]
fn clip_paths_and_masks_within_their_budgets_are_drawn() {
    // A clip path that is clipped itself, and holds a clipped group, text and
    // a hidden shape.
    let clipped = document(
        40,
        40,
        "<defs>\
           <clipPath id='inner'><rect width='30' height='40'/></clipPath>\
           <clipPath id='c' clip-path='url(#inner)'>\
             <g clip-path='url(#inner)'><rect width='40' height='20'/></g>\
             <text x='0' y='40' font-size='10'>a</text>\
             <g transform='translate(0 30)'><rect width='40' height='5'/></g>\
             <rect width='40' height='20' visibility='hidden'/>\
           </clipPath>\
         </defs>\
         <rect width='40' height='40' fill='red' clip-path='url(#c)'/>",
    );
    let viewport = SvgViewport {
        width: 40.0,
        height: 40.0,
    };
    assert!(
        clipped
            .rasterize_with_fonts(viewport, SvgRootStyle::default(), Some(&Ahem), 1.0, None)
            .is_ok()
    );

    let masked = document(
        40,
        40,
        "<defs>\
           <mask id='empty'/>\
           <mask id='m2'><rect width='40' height='40' fill='white'/></mask>\
           <mask id='m' mask='url(#m2)'><rect width='40' height='40' fill='white'/></mask>\
         </defs>\
         <rect width='40' height='40' fill='red' mask='url(#m)'/>\
         <rect width='40' height='40' fill='blue' mask='url(#empty)'/>",
    );
    let image = rasterize(&masked, 40, 40).unwrap();
    assert_eq!(red_pixels(&image), 40 * 40);
}

#[test]
fn a_pattern_drawn_for_many_shapes_exceeds_the_work_budget() {
    // resvg draws the 1,000 by 1,000 tile again for each of the 5,000 shapes.
    let shapes = "<rect width='1' height='1' fill='url(#p)'/>".repeat(5000);
    let svg = document(
        10,
        10,
        &format!(
            "<defs><pattern id='p' width='10' height='10' patternUnits='userSpaceOnUse' \
             patternTransform='scale(100)'><rect width='10' height='10' fill='red'/></pattern>\
             </defs>{shapes}"
        ),
    );
    let started = Instant::now();
    assert_eq!(exceeded(rasterize(&svg, 10, 10)), SvgDrawBudget::Work);
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn a_huge_pattern_tile_exceeds_the_held_bytes_budget() {
    // resvg would allocate a tile of 20,000 by 20,000 pixels, 1.6 GB.
    let svg = document(
        100,
        100,
        "<defs><pattern id='p' width='10' height='10' patternUnits='userSpaceOnUse' \
         patternTransform='scale(2000)'><rect width='10' height='10' fill='red'/></pattern></defs>\
         <rect width='100' height='100' fill='url(#p)'/>",
    );
    assert_eq!(
        exceeded(rasterize(&svg, 100, 100)),
        SvgDrawBudget::HeldBytes
    );
}

#[test]
fn a_line_fills_nothing_and_makes_no_pattern_tile() {
    // resvg skips the fill of a path with no height, so the huge tile of the
    // test above is never made; the stroke is still drawn.
    let svg = document(
        10,
        10,
        "<defs><pattern id='p' width='10' height='10' patternUnits='userSpaceOnUse' \
         patternTransform='scale(2000)'><rect width='10' height='10' fill='red'/></pattern></defs>\
         <path d='M0 5H10' fill='url(#p)' stroke='red' stroke-width='2'/>",
    );
    let image = rasterize(&svg, 10, 10).unwrap();
    assert!(red_pixels(&image) >= 10);
}

#[test]
fn patterns_within_their_budgets_are_drawn() {
    let svg = document(
        20,
        20,
        "<defs><pattern id='p' width='2' height='2' patternUnits='userSpaceOnUse'>\
         <rect width='2' height='2' fill='red'/></pattern>\
         <pattern id='tiny' width='0.1' height='0.1' patternUnits='userSpaceOnUse'>\
         <rect width='1' height='1' fill='blue'/></pattern></defs>\
         <rect width='20' height='10' fill='url(#p)' stroke='url(#tiny)'/>",
    );
    let image = rasterize(&svg, 20, 20).unwrap();
    assert!(red_pixels(&image) >= 20 * 9);
}

#[test]
fn a_draw_limit_says_what_drawing_asked_for() {
    let error = SvgError::DrawLimitExceeded {
        budget: SvgDrawBudget::HeldBytes,
        requested: 10,
        limit: 5,
    };
    assert_eq!(
        error.to_string(),
        "drawing the SVG asks for 10 bytes held at once, exceeding the limit of 5"
    );
    let error = SvgError::DrawLimitExceeded {
        budget: SvgDrawBudget::Work,
        requested: 10,
        limit: 5,
    };
    assert_eq!(
        error.to_string(),
        "drawing the SVG asks for 10 pixel operations, exceeding the limit of 5"
    );
}

#[test]
fn a_panic_in_resvg_fails_the_picture() {
    // The layer of the group starts 250 pixels from the canvas, and the
    // subregion of the flood lies near 2^33: rounded on the canvas it is
    // empty, which the filter check passes, but rounded on the layer it is
    // not, and resvg's rectangle of 32-bit integers for it overflows.
    let svg = document(
        100,
        100,
        "<g transform='translate(300 0)' filter='url(#f)'><rect width='100' height='100'/></g>\
         <filter id='f' filterUnits='userSpaceOnUse' x='-250' y='0' width='100' height='100'>\
         <feFlood x='8589934080' y='0' width='512' height='100'/></filter>",
    );
    match rasterize(&svg, 100, 100) {
        Err(SvgError::InvalidDocument(message)) => {
            assert!(message.starts_with(crate::RENDERER_PANIC), "{message}");
        }
        Err(other) => panic!("expected the panic as an error, got {other:?}"),
        Ok(_) => panic!("expected the panic as an error, got a picture"),
    }
}

/// Rasterizes `svg` at `size` pixels a side, taking its work from `work`.
fn rasterize_sharing(
    svg: &SvgDocument,
    size: u32,
    root_style: SvgRootStyle,
    work: &SvgWorkBudget,
) -> Result<DecodedImage, SvgError> {
    let viewport = SvgViewport {
        width: size as f32,
        height: size as f32,
    };
    svg.rasterize_sharing_work(viewport, root_style, Some(&Ahem), 1.0, None, work)
}

#[test]
fn pictures_that_share_a_budget_are_refused_once_it_is_spent() {
    let svg = document(64, 64, "<rect width='100%' height='100%' fill='red'/>");
    let probe = SvgWorkBudget::new(u64::MAX);
    rasterize_sharing(&svg, 64, SvgRootStyle::default(), &probe).unwrap();
    let cost = u64::MAX - probe.left();
    // A fill of every pixel and the visit of the root and the shape.
    assert!(cost >= 64 * 64, "{cost}");
    let work = SvgWorkBudget::new(2 * cost);
    for _ in 0..2 {
        let image = rasterize_sharing(&svg, 64, SvgRootStyle::default(), &work).unwrap();
        assert_eq!(red_pixels(&image), 64 * 64);
    }
    assert_eq!(work.left(), 0);
    assert_eq!(
        exceeded(rasterize_sharing(&svg, 64, SvgRootStyle::default(), &work)),
        SvgDrawBudget::SharedWork
    );
    // A picture that draws nothing asks for no work.
    let transparent = SvgRootStyle {
        opacity: 0.0,
        ..SvgRootStyle::default()
    };
    assert!(rasterize_sharing(&svg, 64, transparent, &work).is_ok());
}

#[test]
fn a_picture_over_what_is_left_spends_the_rest() {
    let svg = document(64, 64, "<rect width='100%' height='100%' fill='red'/>");
    let work = SvgWorkBudget::new(100);
    assert_eq!(
        exceeded(rasterize_sharing(&svg, 64, SvgRootStyle::default(), &work)),
        SvgDrawBudget::SharedWork
    );
    assert_eq!(work.left(), 0);
    // A small picture after it is refused before it is drawn.
    let small = document(1, 1, "");
    let refused = rasterize_sharing(&small, 1, SvgRootStyle::default(), &work);
    assert!(matches!(
        refused,
        Err(SvgError::DrawLimitExceeded {
            budget: SvgDrawBudget::SharedWork,
            requested: 1,
            limit: 0,
        })
    ));
    assert_eq!(
        refused.unwrap_err().to_string(),
        "drawing the SVG asks for 1 pixel operations of the shared budget, exceeding the limit of 0"
    );
}

#[test]
fn the_work_of_filters_is_taken_from_the_shared_budget() {
    let plain = document(64, 64, "<rect width='100%' height='100%' fill='red'/>");
    let filtered = document(
        64,
        64,
        "<filter id='f'><feMorphology radius='8'/></filter>\
         <rect width='100%' height='100%' fill='red' filter='url(#f)'/>",
    );
    let cost = |svg: &SvgDocument| {
        let work = SvgWorkBudget::new(u64::MAX);
        rasterize_sharing(svg, 64, SvgRootStyle::default(), &work).unwrap();
        u64::MAX - work.left()
    };
    // The morphology compares every pixel of its layer with 16 by 16 others.
    assert!(cost(&filtered) > cost(&plain) + 64 * 64 * 256);
}

#[test]
fn a_hidden_root_does_not_hide_a_spent_budget() {
    let svg = document(
        64,
        64,
        "<rect width='100%' height='100%' fill='red' visibility='visible'/>",
    );
    let hidden = SvgRootStyle {
        visible: false,
        ..SvgRootStyle::default()
    };
    let work = SvgWorkBudget::new(100);
    assert_eq!(
        exceeded(rasterize_sharing(&svg, 64, hidden, &work)),
        SvgDrawBudget::SharedWork
    );
    // A hidden root over a budget of its own keeps its blank raster.
    let many =
        "<rect width='100%' height='100%' fill='red' fill-opacity='.5' visibility='visible'/>"
            .repeat(1100);
    let heavy = document(2048, 2048, &many);
    let image = rasterize_sharing(&heavy, 2048, hidden, &SvgWorkBudget::new(u64::MAX)).unwrap();
    assert_eq!(red_pixels(&image), 0);
}
