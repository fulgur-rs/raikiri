//! Synthetic documents shaped like real use cases, with real fonts.
//!
//! The other targets lay out Ahem and ASCII so that one formatting context
//! can be measured in isolation. These documents instead mix what real pages
//! mix: a business report with running headers, tables and SVG charts; an
//! invoice whose header row repeats on every page; a Japanese book; a card
//! catalog of grid items with inline-block tags; and a documentation page
//! laid out as one screen-wide page. Shaping, CJK line breaking and font
//! fallback costs only show with real fonts, so the documents use Lato,
//! M+ 1p and Hasubi Mono from the WPT checkout's `fonts/` directory.
//!
//! Every document is a deterministic function of its archetype and size.

// Each bench binary uses a different subset of these shared fixtures.
#![allow(dead_code)]

use std::fmt::Write as _;
use std::path::PathBuf;

use raikiri::{FontCollectionBuilder, RenderResources};

/// The WPT `fonts/` directory, through the `target/wpt` link that
/// `scripts/wpt/fetch.sh` maintains in every worktree.
// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn wpt_fonts_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/wpt/fonts")
}

/// Resources with Lato, M+ 1p and Hasubi Mono as the only fonts, so that
/// results do not depend on the installed fonts.
///
/// Panics with instructions when the WPT checkout is missing: running
/// without the fonts would measure fallback shaping, not these documents.
// cov:ignore: bench-only item; workspace tests do not instrument this target.
pub fn resources() -> RenderResources<'static> {
    let dir = wpt_fonts_dir();
    let read = |name: &str| {
        std::fs::read(dir.join(name)).unwrap_or_else(|error| {
            panic!(
                "{}: {error}; run scripts/wpt/fetch.sh to link the WPT checkout",
                dir.join(name).display()
            )
        })
    };
    let fonts = FontCollectionBuilder::new()
        .font_bytes("Lato", read("Lato-Medium.ttf"))
        .font_bytes("Lato", read("Lato-Bold.ttf"))
        .font_bytes(
            "M+ 1p",
            wuff::decompress_woff1(&read("mplus-1p-regular.woff")).expect("M+ 1p decodes"),
        )
        .font_bytes(
            "Hasubi Mono",
            wuff::decompress_woff2(&read("hasubi-mono/HasubiMono-Regular.woff2"))
                .expect("Hasubi Mono decodes"),
        )
        .build()
        .expect("the corpus fonts build");
    RenderResources::new().fonts(fonts)
}

/// The kinds of document in the corpus.
#[derive(Clone, Copy, Debug)]
// cov:ignore: bench-only item; workspace tests do not instrument this target.
pub enum Archetype {
    /// A business report on A4: running headers from `string-set`, page
    /// counters, mixed Japanese and Latin paragraphs, a 12-row table, an
    /// inline SVG bar chart, a callout and a list per section. Size: sections.
    Report,
    /// An invoice on A4: a flex header and address blocks, and one table
    /// whose header repeats on every page and whose footer holds the totals.
    /// Size: line items.
    Invoice,
    /// A Japanese book on A5-like pages: indented, justified paragraphs with
    /// occasional ruby, and a forced page break per chapter of 20
    /// paragraphs. Size: paragraphs.
    JaBook,
    /// A catalog on A4: a three-column grid of cards with an avatar,
    /// inline-block tags, rounded corners and shadows. Size: cards.
    Cards,
    /// A documentation web page laid out as one 1280px-wide page: a sticky
    /// top bar, a grid with a sidebar, and sections of prose, code blocks,
    /// quotes and callouts. Size: sections.
    Docs,
}

// cov:ignore: bench-only item; workspace tests do not instrument this target.
impl Archetype {
    /// Stable benchmark identifier.
    pub fn name(self) -> &'static str {
        match self {
            Self::Report => "report",
            Self::Invoice => "invoice",
            Self::JaBook => "ja_book",
            Self::Cards => "cards",
            Self::Docs => "docs",
        }
    }

    /// Whether the document is meant for paged output. `Docs` is a screen
    /// page: it is laid out as one page and painted, not paginated.
    pub fn paged(self) -> bool {
        !matches!(self, Self::Docs)
    }

    /// The fewest pages a paged document of `size` can take, a floor well
    /// below the measured count that catches a document whose styles or
    /// content were lost.
    pub fn min_pages(self, size: usize) -> usize {
        match self {
            Self::Report => size,
            Self::Invoice => size / 40,
            Self::JaBook => size / 20,
            Self::Cards => size / 15,
            Self::Docs => 1,
        }
        .max(1)
    }
}

/// Sentences drawn from to build Japanese text. Every character is in
/// M+ 1p, so a .notdef glyph in the output means a lost font, not a gap in
/// the font.
// cov:ignore: bench-only item; workspace tests do not instrument this target.
const JA_SENTENCES: [&str; 15] = [
    "当社の売上高は前年同期と比べて大きく増加しました。",
    "新しい製品の開発には多くの時間と費用がかかります。",
    "市場の動向を注意深く見守りながら、次の計画を立てる必要があります。",
    "東京と大阪の二つの拠点で、約三百人の社員が働いています。",
    "この報告書では、第三四半期の結果と今後の見通しを説明します。",
    "顧客からの意見をもとに、サービスの品質を改善してきました。",
    "海外での販売は、為替の影響を受けて予想を少し下回りました。",
    "来年度は、物流の効率化と新しい地域への進出を進める予定です。",
    "主な原因は、原材料の価格が上がったことと人手不足です。",
    "表とグラフに示したとおり、利益率は安定して推移しています。",
    "春の朝、川の向こうに小さな村の屋根が見えた。",
    "彼は古い手紙を読み返し、しばらく黙って窓の外を眺めていた。",
    "道の両側には桜の木が並び、風が吹くたびに花びらが舞った。",
    "母は台所で静かに湯を沸かし、二人分の茶を入れた。",
    "その夜、私たちは遅くまで昔の話をして笑い合った。",
];
// cov:ignore: bench-only item; workspace tests do not instrument this target.
const EN_WORDS: [&str; 24] = [
    "revenue",
    "growth",
    "market",
    "quarter",
    "product",
    "customer",
    "service",
    "quality",
    "region",
    "forecast",
    "margin",
    "inventory",
    "logistics",
    "supplier",
    "contract",
    "renewal",
    "channel",
    "segment",
    "analysis",
    "capacity",
    "demand",
    "pricing",
    "strategy",
    "budget",
];
// cov:ignore: bench-only item; workspace tests do not instrument this target.
const NAMES: [&str; 10] = [
    "佐藤 花子",
    "鈴木 一郎",
    "高橋 美咲",
    "田中 健太",
    "伊藤 結衣",
    "渡辺 翔",
    "山本 さくら",
    "中村 大輔",
    "小林 葵",
    "加藤 拓也",
];
// cov:ignore: bench-only item; workspace tests do not instrument this target.
const REGIONS: [&str; 8] = [
    "東京",
    "大阪",
    "名古屋",
    "福岡",
    "札幌",
    "仙台",
    "広島",
    "京都",
];

// cov:ignore: bench-only item; workspace tests do not instrument this target.
const BASE_CSS: &str = concat!(
    "body { font-family: \"Lato\", \"M+ 1p\"; font-size: 10.5pt; line-height: 1.6; color: #222; margin: 0 }",
    "h1, h2, h3 { font-weight: bold; line-height: 1.3 }",
    "code, pre { font-family: \"Hasubi Mono\"; font-size: 9pt }",
);

/// A small deterministic generator (SplitMix64), so documents do not depend
/// on a random-number crate's output stability.
// cov:ignore: bench-only item; workspace tests do not instrument this target.
struct Rng(u64);

// cov:ignore: bench-only item; workspace tests do not instrument this target.
impl Rng {
    fn new(archetype: Archetype, size: usize) -> Self {
        let mut seed = 0xcbf2_9ce4_8422_2325u64;
        for byte in archetype.name().bytes().chain(size.to_le_bytes()) {
            seed = (seed ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
        Self(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number in `low..=high`.
    fn range(&mut self, low: u64, high: u64) -> u64 {
        low + self.next() % (high - low + 1)
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.next() as usize % items.len()]
    }

    /// `true` with probability `percent` / 100.
    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }

    fn ja(&mut self, sentences: u64) -> String {
        (0..sentences).map(|_| self.pick(&JA_SENTENCES)).collect()
    }

    fn en(&mut self, words: u64) -> String {
        let mut text = (0..words)
            .map(|_| self.pick(&EN_WORDS))
            .collect::<Vec<_>>()
            .join(" ");
        text[..1].make_ascii_uppercase();
        text.push('.');
        text
    }

    /// Japanese sentences with an occasional parenthesized Latin phrase.
    fn mixed(&mut self) -> String {
        let count = self.range(2, 4);
        let mut text = self.ja(count);
        if self.chance(50) {
            let words = self.range(4, 9);
            write!(text, "（{}）", self.en(words)).unwrap();
        }
        let count = self.range(1, 3);
        text + &self.ja(count)
    }
}

/// `value` with thousands separators.
// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn money(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn page(css: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html><html lang=\"ja\"><head><meta charset=\"utf-8\">\
         <style>{BASE_CSS}{css}</style></head><body>{body}</body></html>"
    )
}

/// The document of `archetype` at `size`.
// cov:ignore: bench-only item; workspace tests do not instrument this target.
pub fn document(archetype: Archetype, size: usize) -> String {
    let mut rng = Rng::new(archetype, size);
    match archetype {
        Archetype::Report => report(size, &mut rng),
        Archetype::Invoice => invoice(size, &mut rng),
        Archetype::JaBook => ja_book(size, &mut rng),
        Archetype::Cards => cards(size, &mut rng),
        Archetype::Docs => docs(size, &mut rng),
    }
}

// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn bar_chart(rng: &mut Rng) -> String {
    let (bars, width, height) = (12u64, 480u64, 180u64);
    let gap = width as f64 / bars as f64;
    let mut svg = format!(
        "<svg width=\"{width}\" height=\"{}\" viewBox=\"0 0 {width} {}\">\
         <line x1=\"0\" y1=\"{height}\" x2=\"{width}\" y2=\"{height}\" stroke=\"#888\"/>",
        height + 24,
        height + 24
    );
    for bar in 0..bars {
        let value = rng.range(20, height - 10);
        let x = bar as f64 * gap + gap * 0.15;
        write!(
            svg,
            "<rect x=\"{x:.1}\" y=\"{}\" width=\"{:.1}\" height=\"{value}\" fill=\"#4c8bf5\"/>\
             <text x=\"{:.1}\" y=\"{}\" font-size=\"10\" text-anchor=\"middle\">{}月</text>",
            height - value,
            gap * 0.7,
            x + gap * 0.35,
            height + 16,
            bar + 1
        )
        .unwrap();
    }
    svg.push_str("</svg>");
    svg
}

// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn report(sections: usize, rng: &mut Rng) -> String {
    let css = "\
@page { size: A4; margin: 22mm 18mm 20mm;\
  @top-left { content: string(doctitle); font-size: 8pt; color: #666 }\
  @top-right { content: string(section); font-size: 8pt; color: #666 }\
  @bottom-center { content: counter(page) \" / \" counter(pages); font-size: 8pt } }\
h1 { string-set: doctitle content(); font-size: 22pt; border-bottom: 3px solid #4c8bf5; padding-bottom: 4pt }\
h2 { string-set: section content(); font-size: 15pt; margin-top: 18pt; break-after: avoid }\
table { border-collapse: collapse; width: 100%; margin: 8pt 0; font-size: 9pt }\
th { background: #eef3fb; text-align: left; border-bottom: 2px solid #4c8bf5; padding: 3pt 6pt }\
td { border-bottom: 1px solid #ddd; padding: 3pt 6pt }\
td.num { text-align: right; font-variant-numeric: tabular-nums }\
tr:nth-child(even) td { background: #fafafa }\
.note { background: #fff8e1; border-left: 4px solid #f5b400; border-radius: 4px; padding: 6pt 10pt; margin: 8pt 0 }\
figure { margin: 10pt 0; break-inside: avoid } figcaption { font-size: 8.5pt; color: #555 }\
ul { padding-left: 1.4em }";
    let mut body = String::from("<h1>2026年度 第3四半期 事業報告書</h1>");
    for section in 0..sections {
        let topic = rng.pick(&["売上", "費用", "人員", "在庫"]);
        write!(
            body,
            "<h2>{}. {}地域の{topic}について</h2>",
            section + 1,
            rng.pick(&REGIONS)
        )
        .unwrap();
        for _ in 0..3 {
            write!(body, "<p>{}</p>", rng.mixed()).unwrap();
        }
        body.push_str(
            "<table><thead><tr><th>地域</th><th>区分</th><th>前年</th><th>今年</th><th>増減</th></tr></thead><tbody>",
        );
        for _ in 0..12 {
            let change = rng.range(0, 600) as f64 / 10.0 - 20.0;
            write!(
                body,
                "<tr><td>{}</td><td>{}</td><td class=num>{}</td><td class=num>{}</td><td class=num>{change:.1}%</td></tr>",
                rng.pick(&REGIONS),
                rng.pick(&EN_WORDS),
                money(rng.range(1_000, 999_999)),
                money(rng.range(1_000, 999_999)),
            )
            .unwrap();
        }
        body.push_str("</tbody></table>");
        write!(
            body,
            "<figure>{}<figcaption>図{}: 月別の推移</figcaption></figure><div class=\"note\">{}</div><ul>",
            bar_chart(rng),
            section + 1,
            rng.ja(2)
        )
        .unwrap();
        for _ in 0..4 {
            write!(body, "<li>{}</li>", rng.ja(1)).unwrap();
        }
        body.push_str("</ul>");
    }
    page(css, &body)
}

// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn invoice(items: usize, rng: &mut Rng) -> String {
    let css = "\
@page { size: A4; margin: 18mm 16mm; @bottom-right { content: counter(page) \" / \" counter(pages); font-size: 8pt } }\
header { display: flex; justify-content: space-between; align-items: flex-start; margin-bottom: 14pt }\
.logo { width: 120px; height: 40px }\
.addr { display: flex; gap: 24pt; margin-bottom: 12pt }\
.addr > div { flex: 1; border: 1px solid #ccc; border-radius: 6px; padding: 8pt }\
h1 { font-size: 26pt; letter-spacing: 0.2em; margin: 0 }\
table { border-collapse: collapse; width: 100%; font-size: 9pt }\
thead th { background: #333; color: #fff; padding: 4pt 6pt; text-align: left }\
td { border-bottom: 1px solid #e3e3e3; padding: 3pt 6pt }\
td.num, th.num { text-align: right }\
tfoot td { border: none; font-weight: bold }\
tfoot tr:last-child td { font-size: 12pt; border-top: 2px solid #333 }\
.notes { margin-top: 16pt; font-size: 8.5pt; color: #555; border-top: 1px dashed #aaa; padding-top: 6pt }";
    let mut rows = String::new();
    let mut total = 0;
    for item in 0..items {
        let (quantity, unit) = (rng.range(1, 40), rng.range(100, 50_000));
        total += quantity * unit;
        write!(
            rows,
            "<tr><td>{}</td><td>{} {}（{}）</td><td class=num>{quantity}</td><td class=num>{}</td><td class=num>{}</td></tr>",
            item + 1,
            rng.pick(&EN_WORDS),
            rng.pick(&EN_WORDS),
            rng.pick(&REGIONS),
            money(unit),
            money(quantity * unit),
        )
        .unwrap();
    }
    let tax = total / 10;
    let body = format!(
        "<header><svg class=\"logo\" viewBox=\"0 0 120 40\"><rect width=\"40\" height=\"40\" rx=\"8\" fill=\"#4c8bf5\"/>\
         <circle cx=\"20\" cy=\"20\" r=\"10\" fill=\"#fff\"/><text x=\"48\" y=\"27\" font-size=\"18\" font-weight=\"bold\">ACME</text></svg>\
         <div><h1>請求書</h1><div>No. INV-2026-{}</div></div></header>\
         <div class=\"addr\"><div><b>請求先</b><br>株式会社サンプル<br>{}市中央1-2-3<br>{} 様</div>\
         <div><b>発行元</b><br>ACME株式会社<br>{}市北4-5-6<br>担当: {}</div></div>\
         <table><thead><tr><th>#</th><th>品目</th><th class=num>数量</th><th class=num>単価</th><th class=num>金額</th></tr></thead>\
         <tbody>{rows}</tbody><tfoot>\
         <tr><td colspan=4 class=num>小計</td><td class=num>{}</td></tr>\
         <tr><td colspan=4 class=num>消費税 (10%)</td><td class=num>{}</td></tr>\
         <tr><td colspan=4 class=num>合計</td><td class=num>{}</td></tr></tfoot></table>\
         <div class=\"notes\">{}</div>",
        rng.range(1000, 9999),
        rng.pick(&REGIONS),
        rng.pick(&NAMES),
        rng.pick(&REGIONS),
        rng.pick(&NAMES),
        money(total),
        money(tax),
        money(total + tax),
        rng.ja(3),
    );
    page(css, &body)
}

// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn ja_book(paragraphs: usize, rng: &mut Rng) -> String {
    let css = "\
@page { size: 148mm 210mm; margin: 18mm 16mm; @bottom-center { content: counter(page); font-size: 8pt } }\
body { font-family: \"M+ 1p\"; font-size: 10pt; line-height: 1.8 }\
h1 { font-size: 16pt; break-before: page; margin: 0 0 2em }\
p { text-indent: 1em; margin: 0; text-align: justify }\
ruby rt { font-size: 0.5em }";
    let mut body = String::new();
    for paragraph in 0..paragraphs {
        if paragraph % 20 == 0 {
            write!(body, "<h1>第{}章</h1>", paragraph / 20 + 1).unwrap();
        }
        let count = rng.range(3, 7);
        let mut text = rng.ja(count);
        if rng.chance(30) {
            text = text
                .replacen('村', "<ruby>村<rt>むら</rt></ruby>", 1)
                .replacen('桜', "<ruby>桜<rt>さくら</rt></ruby>", 1);
        }
        write!(body, "<p>{text}</p>").unwrap();
    }
    page(css, &body)
}

// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn cards(count: usize, rng: &mut Rng) -> String {
    let css = "\
@page { size: A4; margin: 14mm }\
.grid { display: grid; grid-template-columns: repeat(3, 1fr); gap: 10pt }\
.card { border-radius: 10px; background: #fff; box-shadow: 0 2px 6px rgba(0,0,0,.15); padding: 10pt; break-inside: avoid }\
.head { display: flex; align-items: center; gap: 8pt }\
.av { width: 36px; height: 36px; border-radius: 50%; background: #e8734a; color: #fff; display: inline-flex; align-items: center; justify-content: center; font-weight: bold }\
.name { font-weight: bold } .role { font-size: 8.5pt; color: #666 }\
.tags { margin-top: 6pt }\
.tag { display: inline-block; font-size: 8pt; padding: 1pt 6pt; border-radius: 999px; background: #eef3fb; color: #2a5db0; margin: 0 4pt 4pt 0 }\
.price { margin-top: 6pt; font-size: 13pt; font-weight: bold; color: #b03a2e }";
    let mut body = String::from("<div class=\"grid\">");
    for _ in 0..count {
        let name = rng.pick(&NAMES);
        let initial = name.chars().next().unwrap();
        write!(
            body,
            "<div class=\"card\"><div class=\"head\"><span class=\"av\">{initial}</span>\
             <div><div class=\"name\">{name}</div><div class=\"role\">{} / {}</div></div></div><div class=\"tags\">",
            rng.pick(&REGIONS),
            rng.pick(&EN_WORDS),
        )
        .unwrap();
        for _ in 0..rng.range(2, 5) {
            write!(body, "<span class=\"tag\">{}</span>", rng.pick(&EN_WORDS)).unwrap();
        }
        write!(
            body,
            "</div><div>{}</div><div class=\"price\">¥{}</div></div>",
            rng.ja(1),
            money(rng.range(500, 99_999))
        )
        .unwrap();
    }
    body.push_str("</div>");
    page(css, &body)
}

// cov:ignore: bench-only item; workspace tests do not instrument this target.
fn docs(sections: usize, rng: &mut Rng) -> String {
    let css = "\
@page { size: 1280px 40000px; margin: 0 }\
.top { position: sticky; top: 0; display: flex; align-items: center; gap: 16px; height: 56px; padding: 0 24px; background: #1f2937; color: #fff }\
.top a { color: #cbd5e1; text-decoration: none }\
.layout { display: grid; grid-template-columns: 260px minmax(0, 1fr); gap: 32px; max-width: 1200px; margin: 0 auto; padding: 24px }\
nav ul { list-style: none; padding: 0; margin: 0 } nav li { padding: 4px 8px; border-radius: 4px }\
nav li:nth-child(3) { background: #eef3fb }\
article h2 { font-size: 22px; border-bottom: 1px solid #e5e7eb; padding-bottom: 6px; margin-top: 32px }\
pre { background: #0f172a; color: #e2e8f0; padding: 12px 16px; border-radius: 8px; overflow: auto; line-height: 1.5 }\
code { background: #f1f5f9; padding: 1px 4px; border-radius: 4px } pre code { background: none; padding: 0 }\
blockquote { margin: 12px 0; padding: 8px 16px; border-left: 4px solid #94a3b8; background: #f8fafc; color: #475569 }\
.callout { display: flex; gap: 12px; padding: 12px; border: 1px solid #fde68a; background: #fffbeb; border-radius: 8px }";
    let mut body = String::from("<div class=\"top\"><b>raikiri docs</b>");
    for word in &EN_WORDS[..6] {
        write!(body, "<a>{word}</a>").unwrap();
    }
    body.push_str("</div><div class=\"layout\"><nav><ul>");
    for _ in 0..30 {
        write!(
            body,
            "<li>{} {}</li>",
            rng.pick(&EN_WORDS),
            rng.pick(&EN_WORDS)
        )
        .unwrap();
    }
    body.push_str("</ul></nav><article><h1>API リファレンス</h1>");
    for section in 0..sections {
        let function = format!("{}_{}", rng.pick(&EN_WORDS), rng.pick(&EN_WORDS));
        write!(
            body,
            "<h2>{}. <code>{function}()</code></h2><p>{} <code>{function}</code> {}</p><pre><code>",
            section + 1,
            rng.mixed(),
            rng.en(8)
        )
        .unwrap();
        for line in 0..rng.range(4, 10) {
            writeln!(
                body,
                "let {}_{line} = {function}({}, \"{}\");",
                rng.pick(&EN_WORDS),
                rng.range(0, 99),
                rng.pick(&EN_WORDS)
            )
            .unwrap();
        }
        body.push_str("</code></pre>");
        if section % 3 == 0 {
            write!(body, "<blockquote>{}</blockquote>", rng.ja(2)).unwrap();
        }
        if section % 4 == 1 {
            write!(
                body,
                "<div class=\"callout\"><b>注意</b><div>{}</div></div>",
                rng.ja(2)
            )
            .unwrap();
        }
    }
    body.push_str("</article></div>");
    page(css, &body)
}
