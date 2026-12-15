//! Collapsed borders are centered on their grid lines on both axes and in
//! every writing mode: each cell's box holds the inner half of each line
//! around it, and the table keeps the outer half of the widest line along
//! each of its edges. Where each box falls is what Chromium 158 lays out for
//! the same documents.
use raikiri_html::{
    FontCollectionBuilder, LayoutOptions, LayoutStatus, RenderResources, layout,
    parse_html_with_resources,
};
use raikiri_traits::{LayoutConfig, PageDefaults};

/// The id and border box of every box with an id in `body`, laid out on one
/// page 800px wide with a 10px Ahem face, as `id:x,y,width,height`.
fn boxes(body: &str) -> String {
    let fonts = FontCollectionBuilder::new()
        .font_bytes(
            "Ahem",
            include_bytes!("../../raikiri-dom/tests/data/text-autospace/Ahem.ttf").to_vec(),
        )
        .build()
        .unwrap();
    let resources = RenderResources::new().fonts(fonts);
    let html = format!(
        "<!DOCTYPE html><style>@page {{ size: 800px 600px; margin: 0 }} \
         body {{ margin: 0; font: 10px/10px Ahem }}</style>{body}"
    );
    let document = parse_html_with_resources(html.as_bytes(), &resources).unwrap();
    let LayoutStatus::Completed(result) = layout(
        &document,
        PageDefaults::default(),
        LayoutConfig::default(),
        LayoutOptions::new().resources(&resources),
    )
    .unwrap() else {
        panic!("layout must complete")
    };
    let page = result.page(0).unwrap();
    let dom = page.dom();
    // Positions are multiples of 1/64px; `+ 0.0` turns a negative zero into
    // a plain one.
    let px = |value: f32| (value * 64.0).round() / 64.0 + 0.0;
    page.fragments()
        .filter_map(|fragment| {
            let id = dom.attr(fragment.node(), "id")?;
            let rect = fragment.rect();
            Some(format!(
                "{id}:{},{},{},{}",
                px(rect.x),
                px(rect.y),
                px(rect.width),
                px(rect.height)
            ))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A description, a document body, and the boxes Chromium 158 lays out for it.
const CASES: &[(&str, &str, &str)] = &[
    (
        "A fixed table narrower than its cells' content: each cell holds half of the 2px edge lines.",
        r#"<style>body{margin:0;font:10px/10px Ahem}</style><div style="width:300px"><div id=t style="display:table; table-layout:fixed; border-spacing:0; border-collapse:collapse; width:100px; border:2px solid #00f"><div style="display:table-row"><div id=d style="display:table-cell"><div style="width:200px;height:10px"></div></div><div id=e style="display:table-cell"><div style="width:200px;height:10px"></div></div></div></div></div>"#,
        "t:0,0,102,14 d:1,1,50,12 e:51,1,50,12",
    ),
    (
        "The same table held to a max-width.",
        r#"<style>body{margin:0;font:10px/10px Ahem}</style><div style="width:300px"><div id=t style="display:table; table-layout:fixed; border-spacing:0; border-collapse:collapse; width:100px; max-width:60px; border:2px solid #00f"><div style="display:table-row"><div id=d style="display:table-cell"><div style="width:200px;height:10px"></div></div><div id=e style="display:table-cell"><div style="width:200px;height:10px"></div></div></div></div></div>"#,
        "t:0,0,62,14 d:1,1,30,12 e:31,1,30,12",
    ),
    (
        "A stated width is the content box; the table adds the outer halves of its edge lines.",
        r#"<style>body{margin:0;font:10px/10px Ahem}</style><div id=t style="display:table;border-collapse:collapse;border:4px solid;width:100px"><div id=r style="display:table-row"><div id=c style="display:table-cell;height:20px"></div></div></div>"#,
        "t:0,0,104,28 r:2,2,100,24 c:2,2,100,24",
    ),
    (
        "A percentage cell inside a shrink-to-fit wrapper.",
        r#"<style>body{margin:8px;font:10px/10px Ahem}</style><div id=w style="display:inline-block"><table id=t style="border-collapse:collapse"><tr><td id=a style="width:50%;border:1px solid">A</td><td id=b style="border:1px solid">BBB</td></tr></table></div>"#,
        "w:8,8,67,14 t:8,8,67,14 a:8.5,8.5,33,13 b:41.5,8.5,33,13",
    ),
    (
        "Right-to-left rows mirror the inline sides.",
        r#"<style>body{margin:8px;font:10px/10px Ahem}</style><style>td{padding:0}</style><table id=t style="border-collapse:collapse;border:3px solid;direction:rtl"><tr id=r1><td id=c1 style="border:1px solid">aa</td><td id=c2 style="border:5px solid">bbb</td></tr><tr id=r2><td id=c3 style="border:2px solid">c</td><td id=c4 style="border:4px solid">dd</td></tr></table>"#,
        "t:8,8,63,34 r1:10.5,10.5,59,15 c1:45.5,10.5,24,15 c2:10.5,10.5,35,15 r2:10.5,25.5,59,14.5 c3:45.5,25.5,24,14.5 c4:10.5,25.5,35,14.5",
    ),
    (
        "A collapsed column still resolves its lines against its neighbours.",
        r#"<style>body{margin:8px;font:10px/10px Ahem}</style><style>td{padding:0}col:nth-child(2){visibility:collapse}</style><table id=t style="border-collapse:collapse;border:3px solid"><tr id=r1><td id=c1 style="border:5px solid">a</td><td id=c2 style="border:1px solid">b</td><td id=c3 style="border:2px solid">c</td></tr></table>"#,
        "t:8,8,45,20 r1:10.5,10.5,41,15 c1:10.5,10.5,15,15 c2:25.5,10.5,13.5,15 c3:39,10.5,12.5,15",
    ),
    (
        "A row-spanning cell meets the lines of two rows.",
        r#"<style>body{margin:8px;font:10px/10px Ahem}td{padding:0}</style><table id=t style="border-collapse:collapse;border:3px solid"><tr><td id=a rowspan=2 style="border:5px solid">a</td><td id=b style="border:1px solid">bb</td></tr><tr><td id=c style="border:2px solid">c</td></tr></table>"#,
        "t:8,8,43,30 a:10.5,10.5,15,25 b:25.5,10.5,24,12.5 c:25.5,23,24,12.5",
    ),
    (
        "A column-spanning cell meets the lines of two columns.",
        r#"<style>body{margin:8px;font:10px/10px Ahem}td{padding:0}</style><table id=t style="border-collapse:collapse;border:2px solid"><tr><td id=a colspan=2 style="border:4px solid">aaaa</td><td id=b style="border:1px solid">b</td></tr><tr><td id=c style="border:3px solid">c</td><td id=d style="border:1px solid">d</td><td id=e style="border:6px solid">e</td></tr></table>"#,
        "t:8,8,65,35 a:10,10,44,14 b:54,10,16,14 c:10,24,20.796875,16 d:30.796875,24,23.203125,16 e:54,24,16,16",
    ),
    (
        "A collapsed column between two cells keeps its wide lines.",
        r#"<style>body{margin:8px;font:10px/10px Ahem}td{padding:0}</style><table id=t style="border-collapse:collapse;border:3px solid"><col><col style="visibility:collapse"><col><tr><td id=a style="border:5px solid">a</td><td id=b style="border:7px solid">b</td><td id=c style="border:2px solid">c</td></tr></table>"#,
        "t:8,8,35,24 a:10.5,11.5,16,17 b:26.5,11.5,0,17 c:26.5,11.5,15,17",
    ),
    (
        "vertical-rl: the cell's 6px lines win the table's 4px edges.",
        r#"<style>body { margin: 8px; font: 10px/10px Ahem }</style><div id=t style="display:table;writing-mode:vertical-rl;border-collapse:collapse;border:4px solid black"><div id=r1 style="display:table-row"><div id=c1  style="display:table-cell;width:60px;height:80px;border:6px solid blue"><div id=p1>x</div></div></div></div>"#,
        "t:8,8,72,92 r1:11,11,66,86 c1:11,11,66,86 p1:64,14,10,80",
    ),
    (
        "vertical-lr: the same table.",
        r#"<style>body { margin: 8px; font: 10px/10px Ahem }</style><div id=t style="display:table;writing-mode:vertical-lr;border-collapse:collapse;border:4px solid black"><div id=r1 style="display:table-row"><div id=c1  style="display:table-cell;width:60px;height:80px;border:6px solid blue"><div id=p1>x</div></div></div></div>"#,
        "t:8,8,72,92 r1:11,11,66,86 c1:11,11,66,86 p1:14,14,10,80",
    ),
    (
        "vertical-rl with odd widths leaves half pixels.",
        r#"<style>body { margin: 8px; font: 10px/10px Ahem }</style><div id=t style="display:table;writing-mode:vertical-rl;border-collapse:collapse;border:5px solid black"><div id=r1 style="display:table-row"><div id=c1  style="display:table-cell;width:60px;height:50px;border:3px solid blue"><div id=p1>x</div></div></div></div>"#,
        "t:8,8,70,60 r1:10.5,10.5,65,55 c1:10.5,10.5,65,55 p1:63,13,10,50",
    ),
    (
        "vertical-rl and right-to-left.",
        r#"<style>body{margin:8px;font:10px/10px Ahem}</style><style>td{padding:0}</style><table id=t style="border-collapse:collapse;border:3px solid;writing-mode:vertical-rl;direction:rtl"><tr id=r1><td id=c1 style="border:1px solid">aa</td><td id=c2 style="border:5px solid">bbb</td></tr><tr id=r2><td id=c3 style="border:2px solid">c</td><td id=c4 style="border:4px solid">dd</td></tr></table>"#,
        "t:8,8,34,63 r1:24.5,10.5,15,59 c1:24.5,45.5,15,24 c2:24.5,10.5,15,35 r2:10,10.5,14.5,59 c3:10,45.5,14.5,24 c4:10,10.5,14.5,35",
    ),
    (
        "vertical-lr rows and columns.",
        r#"<style>body{margin:8px;font:10px/10px Ahem}</style><style>td{padding:0}</style><table id=t style="border-collapse:collapse;border:3px solid;writing-mode:vertical-lr"><tr id=r1><td id=c1 style="border:1px solid">aa</td><td id=c2 style="border:5px solid">bbb</td></tr><tr id=r2><td id=c3 style="border:2px solid">c</td><td id=c4 style="border:4px solid">dd</td></tr></table>"#,
        "t:8,8,34,63 r1:10.5,9.5,15,59 c1:10.5,9.5,15,24 c2:10.5,33.5,15,35 r2:25.5,9.5,14.5,59 c3:25.5,9.5,14.5,24 c4:25.5,33.5,14.5,35",
    ),
    (
        "vertical-lr and right-to-left.",
        r#"<style>body{margin:8px;font:10px/10px Ahem}td{padding:0}</style><table id=t style="border-collapse:collapse;border:3px solid;writing-mode:vertical-lr;direction:rtl"><tr id=r1><td id=c1 style="border:1px solid">aa</td><td id=c2 style="border:5px solid">bbb</td></tr><tr id=r2><td id=c3 style="border:2px solid">c</td><td id=c4 style="border:4px solid">dd</td></tr></table>"#,
        "t:8,8,34,63 r1:10.5,10.5,15,59 c1:10.5,45.5,15,24 c2:10.5,10.5,15,35 r2:25.5,10.5,14.5,59 c3:25.5,45.5,14.5,24 c4:25.5,10.5,14.5,35",
    ),
    (
        "sideways-lr runs its columns bottom to top.",
        r#"<style>body{margin:8px;font:10px/10px Ahem}td{padding:0}</style><table id=t style="border-collapse:collapse;border:3px solid;writing-mode:sideways-lr"><tr id=r1><td id=c1 style="border:1px solid">aa</td><td id=c2 style="border:5px solid">bbb</td></tr><tr id=r2><td id=c3 style="border:2px solid">c</td><td id=c4 style="border:4px solid">dd</td></tr></table>"#,
        "t:8,8,34,63 r1:10.5,10.5,15,59 c1:10.5,45.5,15,24 c2:10.5,10.5,15,35 r2:25.5,10.5,14.5,59 c3:25.5,45.5,14.5,24 c4:25.5,10.5,14.5,35",
    ),
    (
        "sideways-rl.",
        r#"<style>body{margin:8px;font:10px/10px Ahem}td{padding:0}</style><table id=t style="border-collapse:collapse;border:3px solid;writing-mode:sideways-rl"><tr id=r1><td id=c1 style="border:1px solid">aa</td><td id=c2 style="border:5px solid">bbb</td></tr><tr id=r2><td id=c3 style="border:2px solid">c</td><td id=c4 style="border:4px solid">dd</td></tr></table>"#,
        "t:8,8,34,63 r1:24.5,9.5,15,59 c1:24.5,9.5,15,24 c2:24.5,33.5,15,35 r2:10,9.5,14.5,59 c3:10,9.5,14.5,24 c4:10,33.5,14.5,35",
    ),
    (
        "A horizontal table in a vertical-rl parent.",
        r#"<style>body{margin:0;font:10px/10px Ahem}div{box-sizing:border-box}</style><div id=r style="writing-mode:vertical-rl;width:100px;height:200px"><table id=c style="writing-mode:horizontal-tb;border:20px solid;border-collapse:collapse"><tbody><tr><td id=g>aa bb cc dd ee ff gg hh ii jj kk ll</td></tr></tbody></table></div>"#,
        "r:0,0,100,200 c:0,0,100,102 g:10,10,80,82",
    ),
    (
        "A right-to-left horizontal table with uneven edges in a vertical-rl parent.",
        r#"<style>body{margin:0;font:10px/10px Ahem}td{padding:0}</style><div id=r style="writing-mode:vertical-rl;width:100px;height:200px"><table id=c style="writing-mode:horizontal-tb;direction:rtl;border-collapse:collapse;border-left:6px solid;border-right:2px solid;border-top:4px solid;border-bottom:8px solid"><tr><td id=g style="border:1px solid">aa</td><td id=h>b</td></tr></table></div>"#,
        "r:0,0,100,200 c:61,0,39,22 g:77.5,2,21.5,16 h:64,2,13.5,16",
    ),
    (
        "The same table, left to right, in a vertical-lr parent.",
        r#"<style>body{margin:0;font:10px/10px Ahem}td{padding:0}</style><div id=r style="writing-mode:vertical-lr;width:100px;height:200px"><table id=c style="writing-mode:horizontal-tb;border-collapse:collapse;border-left:6px solid;border-right:2px solid;border-top:4px solid;border-bottom:8px solid"><tr><td id=g style="border:1px solid">aa</td><td id=h>b</td></tr></table></div>"#,
        "r:0,0,100,200 c:0,0,39,22 g:3,2,23.5,16 h:26.5,2,11.5,16",
    ),
    (
        "Columns beyond the only cell: the right edge carries half of the table's own line.",
        r#"<table id=t style="border-collapse:collapse;border:4px solid red"><col style="width:20px"><col style="width:20px"><tr><td id=d style="padding:0;height:20px"></td></tr></table>"#,
        "t:0,0,44,28 d:2,2,20,24",
    ),
    (
        "The same with a wider cell line: only the edges the cell lies on take its half.",
        r#"<table id=t style="border-collapse:collapse;border:4px solid red"><col style="width:20px"><col style="width:20px"><tr><td id=d style="padding:0;height:20px;border:10px solid blue"></td></tr></table>"#,
        "t:0,0,47,40 d:5,5,20,30",
    ),
    (
        "An empty last row: the bottom edge carries half of the table's own line.",
        r#"<table id=t style="border-collapse:collapse;border:4px solid red"><tr><td id=d style="padding:0;width:20px;height:20px;border:10px solid blue"></td></tr><tr id=r style="height:10px"></tr></table>"#,
        "t:0,0,40,47 d:5,5,30,30 r:5,35,30,10",
    ),
];

#[test]
fn collapsed_borders_are_centered_on_their_grid_lines() {
    let mismatches: Vec<String> = CASES
        .iter()
        .filter_map(|&(description, body, expected)| {
            let actual = boxes(body);
            (actual != expected)
                .then(|| format!("{description}\n  expected {expected}\n  actual   {actual}"))
        })
        .collect();
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
