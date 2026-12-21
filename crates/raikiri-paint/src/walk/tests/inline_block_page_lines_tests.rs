use super::*;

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

/// The ink runs down the first two 100px pages of `content`.
fn two_pages(content: &str) -> [Vec<(usize, usize)>; 2] {
    let markup = format!(
        "<!DOCTYPE html><style>@page{{margin:0}}\
         body{{margin:0;background:white;font:20px/30px Ahem}}</style>{content}"
    );
    [0, 1].map(|index| ink_runs(&paint_ahem_page(&markup, square_page(100.0), index)))
}

#[test]
fn lines_inside_a_monolithic_box_stay_where_they_cross_a_page_end() {
    // An atomic inline, a size-contained box and an orthogonal flow are
    // monolithic: the fourth line, 90px to 120px down, shows at the end of
    // the first page and the top of the second, and the line after it
    // follows 30px further down.
    let stay = [
        vec![(5, 24), (35, 54), (65, 84), (95, 99)],
        vec![(0, 14), (25, 44)],
    ];
    for display in ["inline-block", "inline-flex", "inline-grid", "inline-table"] {
        let pages = two_pages(&format!(
            "<div style='display:{display};width:20px;vertical-align:top'>\
             <div>a b c X d</div></div>"
        ));
        assert_eq!(pages, stay, "{display}");
    }
    let pages = two_pages("<div style='contain:size;height:150px;width:20px'>a b c X d</div>");
    assert_eq!(pages, stay, "contain: size");
    let pages = two_pages(
        "<div style='writing-mode:vertical-rl;height:20px'>\
         <div style='writing-mode:horizontal-tb;width:20px'>a b c X d</div></div>",
    );
    assert_eq!(pages, stay, "orthogonal flow");
}

#[test]
fn lines_outside_a_monolithic_box_move_to_the_next_page() {
    let moved = [vec![(5, 24), (35, 54), (65, 84)], vec![(5, 24), (35, 54)]];
    // A block's lines move whole to the next page.
    assert_eq!(two_pages("<div style='width:20px'>a b c X d</div>"), moved);
    // So do those of an absolutely positioned box inside an inline-block:
    // its containing block is outside the inline-block.
    let pages = two_pages(
        "<div style='display:inline-block;width:20px;height:10px;vertical-align:top'>\
         <div style='position:absolute;top:0;width:20px'>a b c X d</div></div>",
    );
    assert_eq!(pages, moved, "absolutely positioned");
}
