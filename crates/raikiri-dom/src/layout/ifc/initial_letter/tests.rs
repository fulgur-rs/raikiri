use super::*;
use raikiri_style::property::CalcLengthPercentage;

const LETTER: InitialLetter = InitialLetter {
    font_size: 80.0,
    line_height: 80.0,
    top: 2.0,
    central_top: -4.0,
    first_baseline: None,
    descent_trim: 6.0,
};

fn applied(cv: ComputedValues) -> ComputedValues {
    let mut cv = cv;
    LETTER.apply(&mut [&mut cv]);
    cv
}

#[test]
fn the_letter_keeps_its_authored_block_start_margin() {
    let mut cv = ComputedValues::initial();
    cv.margin.top = ComputedLengthPercentageOrAuto::Percent(5.0);
    assert_eq!(
        applied(cv.clone()).margin.top,
        ComputedLengthPercentageOrAuto::Calc(CalcLengthPercentage {
            percent: 5.0,
            px: 2.0
        })
    );
    cv.margin.top = ComputedLengthPercentageOrAuto::Calc(CalcLengthPercentage {
        percent: 5.0,
        px: 3.0,
    });
    assert_eq!(
        applied(cv.clone()).margin.top,
        ComputedLengthPercentageOrAuto::Calc(CalcLengthPercentage {
            percent: 5.0,
            px: 5.0
        })
    );
    cv.margin.top = ComputedLengthPercentageOrAuto::Auto;
    assert_eq!(
        applied(cv).margin.top,
        ComputedLengthPercentageOrAuto::Px(2.0)
    );
}

#[test]
fn the_letter_moves_from_the_block_start_side_of_its_writing_mode() {
    let sides = |mode| {
        let mut cv = ComputedValues::initial();
        cv.cssom_writing_mode = mode;
        let cv = applied(cv);
        [
            cv.margin.top,
            cv.margin.right,
            cv.margin.bottom,
            cv.margin.left,
        ]
    };
    let px = ComputedLengthPercentageOrAuto::Px;
    // The start side moves the letter, the end side under its glyph ends
    // its box at its ink.
    assert_eq!(
        sides(WritingMode::HorizontalTb),
        [px(2.0), px(0.0), px(-6.0), px(0.0)]
    );
    assert_eq!(
        sides(WritingMode::VerticalRl),
        [px(0.0), px(-4.0), px(0.0), px(-6.0)]
    );
    assert_eq!(
        sides(WritingMode::VerticalLr),
        [px(0.0), px(0.0), px(0.0), px(-4.0)]
    );
    assert_eq!(
        sides(WritingMode::SidewaysRl),
        [px(0.0), px(2.0), px(0.0), px(-6.0)]
    );
    assert_eq!(
        sides(WritingMode::SidewaysLr),
        [px(0.0), px(-6.0), px(0.0), px(2.0)]
    );
}

#[test]
fn every_box_of_the_letter_takes_its_size() {
    let mut outer = ComputedValues::initial();
    let mut inner = ComputedValues::initial();
    inner.direction = Direction::Rtl;
    LETTER.apply(&mut [&mut outer, &mut inner]);
    assert_eq!(outer.font_size, ComputedLength(80.0));
    assert_eq!(outer.margin.top, ComputedLengthPercentageOrAuto::Px(0.0));
    assert_eq!(
        inner.line_height,
        ComputedLineHeight::Length(ComputedLength(80.0))
    );
    assert_eq!(inner.margin.top, ComputedLengthPercentageOrAuto::Px(2.0));
    LETTER.apply(&mut []);
}

#[test]
fn the_letter_floats_at_the_inline_start_of_its_paragraph() {
    let mut cv = ComputedValues::initial();
    cv.direction = Direction::Rtl;
    float_at_start(&mut cv, Direction::Ltr);
    assert_eq!(cv.float, FloatValue::Left);
    float_at_start(&mut cv, Direction::Rtl);
    assert_eq!(cv.float, FloatValue::Right);
}

#[test]
fn the_letter_margin_takes_back_its_block_start_border_and_padding() {
    use raikiri_style::resolve::{ComputedLengthPercentageOrCalc, ComputedPadding};
    let mut cv = ComputedValues::initial();
    cv.padding.top = ComputedPadding::Linear(ComputedLengthPercentageOrCalc::Px(3.0));
    assert_eq!(
        applied(cv.clone()).margin.top,
        ComputedLengthPercentageOrAuto::Px(-1.0)
    );
    cv.padding.top = ComputedPadding::Linear(ComputedLengthPercentageOrCalc::Percent(4.0));
    assert_eq!(
        applied(cv.clone()).margin.top,
        ComputedLengthPercentageOrAuto::Calc(CalcLengthPercentage {
            percent: -4.0,
            px: 2.0
        })
    );
    // A `calc()` padding that comes out negative is no padding.
    cv.padding.top =
        ComputedPadding::Linear(ComputedLengthPercentageOrCalc::Calc(CalcLengthPercentage {
            percent: -10.0,
            px: 10.0,
        }));
    cv.margin.top = ComputedLengthPercentageOrAuto::Percent(4.0);
    let ComputedLengthPercentageOrAuto::Math(margin) = applied(cv.clone()).margin.top else {
        panic!("a margin that holds the padding as an expression");
    };
    assert_eq!(margin.resolve(50.0), 2.0 + 2.0 - 5.0);
    assert_eq!(margin.resolve(200.0), 8.0 + 2.0);
    // In `vertical-rl` the block-start side is the right.
    cv.cssom_writing_mode = WritingMode::VerticalRl;
    cv.padding.right = ComputedPadding::Linear(ComputedLengthPercentageOrCalc::Px(3.0));
    assert_eq!(
        applied(cv).margin.right,
        ComputedLengthPercentageOrAuto::Px(-7.0)
    );
}
