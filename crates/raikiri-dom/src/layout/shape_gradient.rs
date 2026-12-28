//! The alpha channel of a gradient image, for the float area of a
//! `shape-outside` gradient (CSS Shapes 1 §4.1, "Shapes from Image").
//!
//! Only the alpha of a gradient decides its shape. Gradients interpolate in
//! premultiplied space (CSS Images 4 §3.5.2), where alpha runs linearly
//! between two stops whatever the color space, so the colors themselves
//! never need to be resolved.

use crate::shape_geometry::ShapeLengths;
use kurbo::{Point, Rect, Vec2};
use raikiri_style::property::{
    AnglePercentage, CssColor, Gradient, GradientStopColor, HorizontalSide, LengthPercentageOrCalc,
    LinearGradient, LinearGradientDirection, RadialExtent, RadialGradient, RadialShape, RadialSize,
    VerticalSide,
};

/// The most pixels along each side of the raster of one gradient shape; a
/// longer content box is sampled more coarsely.
const MAX_SIDE: f64 = 1024.0;

/// How far before a stop a sample still counts as on it, in px or degrees.
const POSITION_EPSILON: f64 = 1e-9;

/// A stop with its position, and the position of the transition hint
/// written before it, along the gradient line, ray or turn, after the color
/// stop fixup (CSS Images 3 §3.4.3).
#[derive(Clone, Copy, Debug)]
struct Stop {
    position: f64,
    hint: Option<f64>,
    alpha: f32,
}

/// The alpha a gradient has along its line: a ramp of stops, repeated when
/// the gradient is a `repeating-*` one.
#[derive(Debug)]
struct Ramp {
    stops: Vec<Stop>,
    repeating: bool,
    /// Whether the gradient has no ending shape to spread its stops over.
    flat: bool,
}

impl Ramp {
    /// The ramp of stops written as `(alpha, position, hint)`, where a
    /// position or hint is measured along a line of `length`.
    fn new(
        stops: Vec<(f32, Option<f64>, Option<f64>)>,
        length: f64,
        repeating: bool,
    ) -> Option<Self> {
        (!stops.is_empty()).then_some(())?;
        // One list in authored order, each hint before its stop. A hint
        // always has a position, so it anchors the stops next to it.
        let mut positions: Vec<Option<f64>> = Vec::with_capacity(stops.len() * 2);
        for &(_, position, hint) in &stops {
            if hint.is_some() {
                positions.push(hint);
            }
            positions.push(position);
        }
        if let Some(first) = positions.first_mut() {
            first.get_or_insert(0.0);
        }
        if let Some(last) = positions.last_mut() {
            last.get_or_insert(length);
        }
        // A position before an earlier one moves up to it.
        let mut largest = f64::NEG_INFINITY;
        for position in positions.iter_mut().flatten() {
            largest = largest.max(*position);
            *position = largest;
        }
        // The positions left out spread evenly between the ones around
        // them; the ends always have one.
        let mut fixed = Vec::with_capacity(positions.len());
        let mut pending: u32 = 0;
        for position in positions {
            match position {
                None => pending += 1,
                Some(after) => {
                    let before = fixed.last().copied().unwrap_or(after);
                    let gap = f64::from(pending + 1);
                    for step in 1..=pending {
                        fixed.push(before + (after - before) * f64::from(step) / gap);
                    }
                    pending = 0;
                    fixed.push(after);
                }
            }
        }
        let mut offsets = fixed.into_iter();
        let stops = stops
            .into_iter()
            .map(|(alpha, _, hint)| Stop {
                hint: hint.and_then(|_| offsets.next()),
                position: offsets.next().unwrap_or_default(),
                alpha,
            })
            .collect();
        Some(Self {
            stops,
            repeating,
            flat: false,
        })
    }

    /// The alpha at `t` along the line.
    fn at(&self, t: f64) -> f32 {
        let (first, last) = (self.stops[0], self.stops[self.stops.len() - 1]);
        let t = if self.repeating {
            first.position + (t - first.position).rem_euclid(last.position - first.position)
        } else {
            t
        };
        // A sample on a stop takes the color after it, also when rounding
        // puts it a hair before the stop.
        let after = self
            .stops
            .partition_point(|stop| stop.position <= t + POSITION_EPSILON);
        if after == 0 {
            return first.alpha;
        }
        if after == self.stops.len() {
            return last.alpha;
        }
        let (before, next) = (self.stops[after - 1], self.stops[after]);
        let span = next.position - before.position;
        let mut mix = ((t - before.position) / span).clamp(0.0, 1.0);
        if let Some(hint) = next.hint {
            // The hint is where the mix reaches one half (CSS Images 4
            // §3.5.3), as a power curve of the way along; a hint on a stop
            // makes a step there.
            let h = (hint - before.position) / span;
            mix = if h <= 0.0 {
                1.0
            } else if h >= 1.0 {
                0.0
            } else {
                mix.powf(0.5f64.ln() / h.ln())
            };
        }
        before.alpha + (next.alpha - before.alpha) * mix as f32
    }

    /// The alpha of a gradient that is one color: a repeating one whose
    /// stops share one position, or a radial one with no ending shape.
    /// Chromium draws its last stop over the whole box in both cases.
    fn solid(&self) -> Option<f32> {
        let (first, last) = (self.stops[0], self.stops[self.stops.len() - 1]);
        let one_color = self.flat || (self.repeating && last.position <= first.position);
        one_color.then_some(last.alpha)
    }
}

/// The alpha of a gradient stop's color, with `currentcolor` taking the
/// alpha of `current`.
fn stop_alpha(color: GradientStopColor, current: CssColor) -> f32 {
    match color {
        GradientStopColor::Resolved(color) => f32::from(color.a) / 255.0,
        GradientStopColor::Unbounded(color) => color.alpha,
        _ => f32::from(current.a) / 255.0,
    }
}

/// A gradient drawn over `rect`, the alpha of the point that a sample is
/// taken at.
enum Field {
    /// The distance along the gradient line from its start.
    Linear { start: Point, direction: Vec2 },
    /// The distance from the center along the ray, measured in its
    /// horizontal radius.
    Radial { center: Point, scale_y: f64 },
    /// The angle clockwise from the start angle, in degrees.
    Conic { center: Point, from: f64 },
}

impl Field {
    fn t(&self, point: Point) -> f64 {
        match *self {
            Self::Linear { start, direction } => (point - start).dot(direction),
            Self::Radial { center, scale_y } => {
                let offset = point - center;
                offset.x.hypot(offset.y * scale_y)
            }
            Self::Conic { center, from } => {
                let offset = point - center;
                (offset.x.atan2(-offset.y).to_degrees() - from).rem_euclid(360.0)
            }
        }
    }
}

/// The alpha of `gradient` drawn over `rect`, one byte to a pixel of an
/// RGBA raster. `None` for a kind of gradient that a later version may add.
pub(crate) fn alpha_raster(
    gradient: &Gradient,
    rect: Rect,
    lengths: &ShapeLengths<'_>,
    current: CssColor,
) -> Option<raikiri_traits::DecodedImage> {
    let (field, ramp) = match gradient {
        Gradient::Linear(linear) => linear_field(linear, rect, lengths, current)?,
        Gradient::Radial(radial) => radial_field(radial, rect, lengths, current)?,
        gradient => conic_field(gradient, rect, lengths, current)?,
    };
    // Each side is capped on its own, so that a long, thin box cannot
    // make the raster large either.
    let side = |extent: f64| extent.ceil().clamp(1.0, MAX_SIDE) as u32;
    let (width, height) = (side(rect.width()), side(rect.height()));
    let (step_x, step_y) = (
        rect.width() / f64::from(width),
        rect.height() / f64::from(height),
    );
    let solid = ramp.solid();
    let mut rgba = vec![0; width as usize * height as usize * 4];
    for (index, pixel) in rgba.chunks_exact_mut(4).enumerate() {
        let (x, y) = (index % width as usize, index / width as usize);
        let point = Point::new(
            rect.x0 + (x as f64 + 0.5) * step_x,
            rect.y0 + (y as f64 + 0.5) * step_y,
        );
        let alpha = solid.unwrap_or_else(|| ramp.at(field.t(point)));
        pixel[3] = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    Some(raikiri_traits::DecodedImage::new(width, height, rgba))
}

/// The degrees of an `<angle-percentage>` stop position: a percentage is
/// one of a full turn.
fn degrees(position: AnglePercentage) -> f64 {
    let angle = match position {
        AnglePercentage::Angle(angle) => angle.0,
        _ => 0.0,
    };
    let percent = match position {
        AnglePercentage::Percent(percent) => percent,
        _ => 0.0,
    };
    f64::from(angle) + f64::from(percent) * 3.6
}

/// The turn of a conic gradient over `rect` (CSS Images 4 §3.3), whose
/// stops are measured in degrees.
fn conic_field(
    gradient: &Gradient,
    rect: Rect,
    lengths: &ShapeLengths<'_>,
    current: CssColor,
) -> Option<(Field, Ramp)> {
    // Kept on one line: its `else` only serves gradients that a later
    // version may add.
    #[rustfmt::skip]
    let Gradient::Conic(conic) = gradient else { return None };
    let stops = conic
        .stops
        .iter()
        .map(|stop| {
            let alpha = stop_alpha(stop.color, current);
            (alpha, stop.position.map(degrees), stop.hint.map(degrees))
        })
        .collect();
    let field = Field::Conic {
        center: lengths.point(Some(conic.position), rect),
        from: f64::from(conic.angle.0),
    };
    Some((field, Ramp::new(stops, 360.0, conic.repeating)?))
}

/// The stops of a linear or radial gradient, as `(alpha, position, hint)`
/// along a line of `length`.
fn length_stops(
    stops: &[raikiri_style::property::GradientColorStop],
    length: f64,
    lengths: &ShapeLengths<'_>,
    current: CssColor,
) -> Vec<(f32, Option<f64>, Option<f64>)> {
    let along = |position: Option<LengthPercentageOrCalc>| {
        position.map(|position| lengths.signed_px(position, length))
    };
    stops
        .iter()
        .map(|stop| {
            let alpha = stop_alpha(stop.color, current);
            (alpha, along(stop.position), along(stop.hint))
        })
        .collect()
}

/// The gradient line of a linear gradient over `rect` (CSS Images 3
/// §3.1.1). An angle counts clockwise from "to top"; a corner points the
/// line so that its middle runs through the two neighboring corners.
fn linear_field(
    linear: &LinearGradient,
    rect: Rect,
    lengths: &ShapeLengths<'_>,
    current: CssColor,
) -> Option<(Field, Ramp)> {
    let (width, height) = (rect.width(), rect.height());
    let degrees = match linear.direction {
        LinearGradientDirection::Angle(angle) => f64::from(angle.0),
        _ => 180.0,
    };
    let radians = degrees.to_radians();
    let mut direction = Vec2::new(radians.sin(), -radians.cos());
    if let LinearGradientDirection::Side(side) = linear.direction {
        let sx = side.horizontal.map_or(0.0, |side| {
            if side == HorizontalSide::Left {
                -1.0
            } else {
                1.0
            }
        });
        let sy = side.vertical.map_or(
            0.0,
            |side| if side == VerticalSide::Top { -1.0 } else { 1.0 },
        );
        let corner = Vec2::new(sx * height, sy * width);
        let toward = if sx != 0.0 && sy != 0.0 {
            corner
        } else {
            Vec2::new(sx, sy)
        };
        direction = toward / toward.hypot().max(f64::MIN_POSITIVE);
    }
    let length = (width * direction.x).abs() + (height * direction.y).abs();
    let start = rect.center() - direction * (length / 2.0);
    let stops = length_stops(&linear.stops, length, lengths, current);
    Some((
        Field::Linear { start, direction },
        Ramp::new(stops, length, linear.repeating)?,
    ))
}

/// The ending shape of a radial gradient over `rect` (CSS Images 3
/// §3.2.1).
fn radial_field(
    radial: &RadialGradient,
    rect: Rect,
    lengths: &ShapeLengths<'_>,
    current: CssColor,
) -> Option<(Field, Ramp)> {
    let center = lengths.point(Some(radial.position), rect);
    let (left, right) = ((center.x - rect.x0).abs(), (rect.x1 - center.x).abs());
    let (top, bottom) = ((center.y - rect.y0).abs(), (rect.y1 - center.y).abs());
    let circle = matches!(radial.shape, RadialShape::Circle);
    let (rx, ry) = match radial.size {
        RadialSize::Circle(radius) => {
            let radius = lengths.signed_px(radius, 0.0).max(0.0);
            (radius, radius)
        }
        RadialSize::Ellipse(rx, ry) => (
            lengths.signed_px(rx, rect.width()).max(0.0),
            lengths.signed_px(ry, rect.height()).max(0.0),
        ),
        size => {
            let closest = matches!(
                size,
                RadialSize::Extent(RadialExtent::ClosestSide | RadialExtent::ClosestCorner)
            );
            let corner = !matches!(
                size,
                RadialSize::Extent(RadialExtent::ClosestSide | RadialExtent::FarthestSide)
            );
            let pick = |a: f64, b: f64| if closest { a.min(b) } else { a.max(b) };
            let (x, y) = (pick(left, right), pick(top, bottom));
            match (circle, corner) {
                (true, true) => (x.hypot(y), x.hypot(y)),
                (true, false) => (pick(x, y), pick(x, y)),
                // An ellipse sized to a corner keeps the ratio of the side
                // extents and passes through that corner.
                (false, true) => (x * std::f64::consts::SQRT_2, y * std::f64::consts::SQRT_2),
                (false, false) => (x, y),
            }
        }
    };
    let stops = length_stops(&radial.stops, rx, lengths, current);
    let mut ramp = Ramp::new(stops, rx, radial.repeating)?;
    ramp.flat = !(rx > 0.0 && ry > 0.0);
    Some((
        Field::Radial {
            center,
            scale_y: rx / ry.max(f64::MIN_POSITIVE),
        },
        ramp,
    ))
}
