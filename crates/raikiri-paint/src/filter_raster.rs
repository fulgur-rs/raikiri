//! The filters of layers, applied to pixels on raster backends.
//!
//! A layer pushed with a filter paints its content, runs the filter over the
//! result and composites what comes out (Filter Effects 1 §4). The CPU
//! renderer drops such filters when it renders on several threads, and it
//! implements only a few effects otherwise, so a raster scene renders the
//! content of a filtered layer to an image of its own, runs the effects over
//! that image here and draws the image in place of the content.
//!
//! The effects run in sRGB, on premultiplied colors, as browsers run the
//! filter functions of CSS. A filter whose effects this module does not
//! implement, or that takes other inputs than the result of the effect
//! before it, is passed on to the backend unchanged.

use anyrender::filters::{
    EdgeMode, Filter, FilterEffect, FilterInput, FilterInputs,
    component_transfer::{ComponentTransferFilter, TransferFunction},
};
use kurbo::{Affine, Rect, Vec2};

/// One pixel: premultiplied red, green, blue and alpha in `0..=1`.
pub(crate) type Pixel = [f32; 4];

/// An image the filter effects work on, in device pixels.
pub(crate) struct FilterImage {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) pixels: Vec<Pixel>,
}

impl FilterImage {
    /// The image of `rgba`, premultiplied 8-bit colors, row after row.
    pub(crate) fn from_premultiplied(rgba: &[u8], width: usize, height: usize) -> Self {
        let pixels = rgba
            .chunks_exact(4)
            .map(|p| [p[0], p[1], p[2], p[3]].map(|channel| f32::from(channel) / 255.0))
            .collect();
        Self {
            width,
            height,
            pixels,
        }
    }

    /// The image as premultiplied 8-bit colors, row after row.
    pub(crate) fn to_premultiplied(&self) -> Vec<u8> {
        let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        self.pixels
            .iter()
            .flat_map(|&[r, g, b, a]| {
                let a = a.clamp(0.0, 1.0);
                [byte(r.min(a)), byte(g.min(a)), byte(b.min(a)), byte(a)]
            })
            .collect()
    }
}

/// Whether this module runs every effect of `filter`: a chain in which each
/// effect takes the result of the one before it.
pub(crate) fn runs_filter(filter: &Filter) -> bool {
    let nodes = filter.nodes();
    !nodes.is_empty()
        && usize::from(filter.output().0) == nodes.len() - 1
        && nodes.iter().enumerate().all(|(index, node)| {
            let FilterInputs { primary, secondary } = &node.inputs;
            let chained = secondary.is_none()
                && match primary {
                    None => index == 0,
                    Some(input) => {
                        matches!(input, FilterInput::Result(id) if usize::from(id.0) + 1 == index)
                    }
                };
            chained && runs_effect(&node.effect)
        })
}

/// Whether this module runs `effect`.
fn runs_effect(effect: &FilterEffect) -> bool {
    match effect {
        FilterEffect::GaussianBlur(blur) => blur.edge_mode == EdgeMode::None,
        FilterEffect::DropShadow(shadow) => shadow.edge_mode == EdgeMode::None,
        FilterEffect::ColorMatrix(_)
        | FilterEffect::ComponentTransfer(_)
        | FilterEffect::Offset(_)
        | FilterEffect::Flood(_) => true,
        _ => false,
    }
}

/// Run the effects of `filter`, whose lengths are in the space that
/// `transform` maps to the device, over `image`.
pub(crate) fn apply_filter(image: &mut FilterImage, filter: &Filter, transform: Affine) {
    let [a, b, c, d, _, _] = transform.as_coeffs();
    // How far one unit of the space reaches along each device axis.
    let scale = (a.hypot(c), b.hypot(d));
    let linear = Affine::new([a, b, c, d, 0.0, 0.0]);
    for node in filter.nodes() {
        match &node.effect {
            FilterEffect::GaussianBlur(blur) => {
                let deviation = (
                    f64::from(blur.std_deviation_x),
                    f64::from(blur.std_deviation_y),
                );
                gaussian_blur(image, (deviation.0 * scale.0, deviation.1 * scale.1));
            }
            FilterEffect::DropShadow(shadow) => {
                let deviation = (
                    f64::from(shadow.std_deviation_x),
                    f64::from(shadow.std_deviation_y),
                );
                let offset = linear * kurbo::Point::new(f64::from(shadow.dx), f64::from(shadow.dy));
                let color = shadow.color.premultiply().components;
                drop_shadow(
                    image,
                    (deviation.0 * scale.0, deviation.1 * scale.1),
                    offset.to_vec2(),
                    color,
                );
            }
            FilterEffect::Offset(offset) => {
                let offset = linear * offset.to_point();
                *image = shifted(image, offset.to_vec2());
            }
            FilterEffect::Flood(color) => {
                let color = color.premultiply().components;
                image.pixels.fill(color);
            }
            FilterEffect::ColorMatrix(matrix) => {
                map_colors(image, |[r, g, b, a]| {
                    let row = |i: usize| {
                        let m = &matrix.0[i * 5..i * 5 + 5];
                        m[0] * r + m[1] * g + m[2] * b + m[3] * a + m[4]
                    };
                    [row(0), row(1), row(2), row(3)]
                });
            }
            // `runs_filter` admits no other effect than a component transfer here.
            other => {
                #[rustfmt::skip]
                let FilterEffect::ComponentTransfer(transfer) = other else { continue };
                let ComponentTransferFilter {
                    red_function,
                    green_function,
                    blue_function,
                    alpha_function,
                } = transfer;
                map_colors(image, |[r, g, b, a]| {
                    [
                        transfer_value(red_function, r),
                        transfer_value(green_function, g),
                        transfer_value(blue_function, b),
                        transfer_value(alpha_function, a),
                    ]
                });
            }
        }
    }
}

/// Map the unpremultiplied colors of `image` through `map`, clamped to
/// `0..=1`.
fn map_colors(image: &mut FilterImage, map: impl Fn([f32; 4]) -> [f32; 4]) {
    for pixel in &mut image.pixels {
        let [r, g, b, a] = *pixel;
        let unpremultiplied = if a > 0.0 {
            [r / a, g / a, b / a, a]
        } else {
            [0.0; 4]
        };
        let [r, g, b, a] = map(unpremultiplied).map(|value| value.clamp(0.0, 1.0));
        *pixel = [r * a, g * a, b * a, a];
    }
}

/// `value` through the transfer function `function` (Filter Effects 1
/// §15.11.2).
fn transfer_value(function: &TransferFunction, value: f32) -> f32 {
    match function {
        TransferFunction::Identity => value,
        TransferFunction::Table(table) => {
            let table: &[f32] = table;
            match table.len() {
                0 => value,
                1 => table[0],
                len => {
                    let n = (len - 1) as f32;
                    let k = ((value * n).floor() as usize).min(len - 2);
                    let (low, high) = (table[k], table[k + 1]);
                    low + (value - k as f32 / n) * n * (high - low)
                }
            }
        }
        TransferFunction::Discrete(table) => match table.len() {
            0 => value,
            len => table[((value * len as f32).floor() as usize).min(len - 1)],
        },
        TransferFunction::Linear(linear) => linear.slope * value + linear.intercept,
        TransferFunction::Gamma(gamma) => {
            gamma.amplitude * value.powf(gamma.exponent) + gamma.offset
        }
    }
}

/// `image` moved by `offset` device pixels, with transparency where nothing
/// moved in. A fraction of a pixel spreads each pixel over the two it falls
/// between, along each axis.
fn shifted(image: &FilterImage, offset: Vec2) -> FilterImage {
    let (width, height) = (image.width, image.height);
    let along =
        |pixels: &[Pixel], length: usize, lines: usize, step: usize, stride: usize, by: f64| {
            let whole = by.floor();
            let (whole, part) = (whole as isize, (by - whole) as f32);
            let mut moved = vec![[0.0f32; 4]; pixels.len()];
            for line in 0..lines {
                for i in 0..length {
                    let pixel = pixels[line * stride + i * step];
                    for (to, weight) in [(whole, 1.0 - part), (whole + 1, part)] {
                        let Some(to) = i.checked_add_signed(to).filter(|&to| to < length) else {
                            continue;
                        };
                        let target = &mut moved[line * stride + to * step];
                        for c in 0..4 {
                            target[c] += pixel[c] * weight;
                        }
                    }
                }
            }
            moved
        };
    let pixels = along(&image.pixels, width, height, 1, width, offset.x);
    let pixels = along(&pixels, height, width, width, 1, offset.y);
    FilterImage {
        width,
        height,
        pixels,
    }
}

/// `feDropShadow`: the alpha of `image` blurred by `deviation`, moved by
/// `offset` and filled with `color`, under `image`.
fn drop_shadow(image: &mut FilterImage, deviation: (f64, f64), offset: Vec2, color: [f32; 4]) {
    let mut shadow = FilterImage {
        width: image.width,
        height: image.height,
        pixels: image
            .pixels
            .iter()
            .map(|pixel| color.map(|channel| channel * pixel[3]))
            .collect(),
    };
    gaussian_blur(&mut shadow, deviation);
    let shadow = shifted(&shadow, offset);
    for (pixel, below) in image.pixels.iter_mut().zip(shadow.pixels) {
        let rest = 1.0 - pixel[3];
        for (channel, under) in pixel.iter_mut().zip(below) {
            *channel += under * rest;
        }
    }
}

/// Blur `image` with a Gaussian of standard deviation `deviation` along
/// each axis, in device pixels, with transparency past its edges.
///
/// Filter Effects 1 §15.13 allows three successive box blurs in place of
/// the Gaussian from a deviation of 2.0; below that the kernel is sampled.
pub(crate) fn gaussian_blur(image: &mut FilterImage, deviation: (f64, f64)) {
    let (width, height) = (image.width, image.height);
    blur_axis(&mut image.pixels, width, height, 1, width, deviation.0);
    blur_axis(&mut image.pixels, height, width, width, 1, deviation.1);
}

/// Blur `pixels` along one axis: `lines` lines of `length` pixels, which
/// lie `step` apart along the line and `stride` apart across lines.
fn blur_axis(
    pixels: &mut [Pixel],
    length: usize,
    lines: usize,
    step: usize,
    stride: usize,
    deviation: f64,
) {
    if !deviation.is_finite() || deviation <= 0.0 || length == 0 {
        return;
    }
    let mut line = vec![[0.0f32; 4]; length];
    let mut scratch = vec![[0.0f32; 4]; length];
    let boxes = box_sizes(deviation);
    let kernel = match boxes {
        Some(_) => Vec::new(),
        None => gaussian_kernel(deviation),
    };
    for index in 0..lines {
        let start = index * stride;
        for (i, pixel) in line.iter_mut().enumerate() {
            *pixel = pixels[start + i * step];
        }
        match &boxes {
            Some(boxes) => {
                for &(size, shift) in boxes {
                    box_blur(&line, &mut scratch, size, shift);
                    std::mem::swap(&mut line, &mut scratch);
                }
            }
            None => {
                convolve(&line, &mut scratch, &kernel);
                std::mem::swap(&mut line, &mut scratch);
            }
        }
        for (i, pixel) in line.iter().enumerate() {
            pixels[start + i * step] = *pixel;
        }
    }
}

/// The three box blurs of Filter Effects 1 §15.13 for `deviation`, each a
/// size and how far its window sits left of center, or `None` when the
/// Gaussian is better sampled.
fn box_sizes(deviation: f64) -> Option<[(usize, isize); 3]> {
    if deviation < 2.0 {
        return None;
    }
    let d = (deviation * 3.0 * (2.0 * std::f64::consts::PI).sqrt() / 4.0 + 0.5).floor() as usize;
    Some(if d % 2 == 1 {
        [(d, 0); 3]
    } else {
        // An even box has no center: the first two lean to either side and
        // the third, one pixel wider, is centered.
        [(d, 1), (d, 0), (d + 1, 0)]
    })
}

/// One box blur of `size` pixels from `from` into `to`. The window of an
/// output pixel starts `size / 2 + shift` pixels before it.
fn box_blur(from: &[Pixel], to: &mut [Pixel], size: usize, shift: isize) {
    let length = from.len() as isize;
    let size = size.max(1) as isize;
    let before = size / 2 + shift - isize::from(size % 2 == 0);
    let mut sum = [0.0f32; 4];
    let at = |i: isize| -> Pixel {
        if (0..length).contains(&i) {
            from[i as usize]
        } else {
            [0.0; 4]
        }
    };
    for i in -before..size - before {
        let p = at(i);
        for c in 0..4 {
            sum[c] += p[c];
        }
    }
    let scale = 1.0 / size as f32;
    for i in 0..length {
        to[i as usize] = sum.map(|channel| channel * scale);
        let (enter, leave) = (at(i + size - before), at(i - before));
        for c in 0..4 {
            sum[c] += enter[c] - leave[c];
        }
    }
}

/// The normalized Gaussian of `deviation`, three deviations to either side.
fn gaussian_kernel(deviation: f64) -> Vec<f32> {
    let radius = (deviation * 3.0).ceil().max(1.0) as isize;
    let weights: Vec<f64> = (-radius..=radius)
        .map(|i| (-(i * i) as f64 / (2.0 * deviation * deviation)).exp())
        .collect();
    let total: f64 = weights.iter().sum();
    weights.iter().map(|w| (w / total) as f32).collect()
}

/// `from` convolved with the centered `kernel` into `to`.
fn convolve(from: &[Pixel], to: &mut [Pixel], kernel: &[f32]) {
    let radius = (kernel.len() / 2) as isize;
    let length = from.len() as isize;
    for i in 0..length {
        let mut sum = [0.0f32; 4];
        for (k, weight) in kernel.iter().enumerate() {
            let j = i + k as isize - radius;
            if (0..length).contains(&j) {
                let p = from[j as usize];
                for c in 0..4 {
                    sum[c] += p[c] * weight;
                }
            }
        }
        to[i as usize] = sum;
    }
}

/// How far, in device pixels, the effects of `filter`, drawn through
/// `transform`, move color: each effect moves what it filters on by its own
/// reach, so the reaches of a chain add up.
pub(crate) fn device_reach(filter: &Filter, transform: Affine) -> f64 {
    let [a, b, c, d, _, _] = transform.as_coeffs();
    let scale = a.hypot(c).max(b.hypot(d));
    let linear = Affine::new([a, b, c, d, 0.0, 0.0]);
    // How far an offset moves color along either device axis.
    let shift = |x: f64, y: f64| {
        let moved = linear * kurbo::Point::new(x, y);
        moved.x.abs().max(moved.y.abs())
    };
    filter
        .nodes()
        .iter()
        .map(|node| match &node.effect {
            FilterEffect::GaussianBlur(blur) => {
                3.0 * f64::from(blur.std_deviation_x.abs().max(blur.std_deviation_y.abs())) * scale
            }
            FilterEffect::DropShadow(shadow) => {
                let deviation = shadow
                    .std_deviation_x
                    .abs()
                    .max(shadow.std_deviation_y.abs());
                3.0 * f64::from(deviation) * scale
                    + shift(f64::from(shadow.dx), f64::from(shadow.dy))
            }
            FilterEffect::Offset(offset) => shift(offset.x, offset.y),
            _ => 0.0,
        })
        .sum()
}

/// The space a layer drawn through `transform` is filtered in: the device
/// space when `transform` keeps the axes, otherwise the space of the layer
/// scaled as `transform` scales each of its axes, so that a blur or an
/// offset keeps its direction in the layer once the image is drawn through
/// the rest of `transform` (Filter Effects 1 §5: the filter applies in the
/// local coordinate system of the element).
pub(crate) fn filter_space(transform: Affine) -> Affine {
    let [a, b, c, d, _, _] = transform.as_coeffs();
    if b == 0.0 && c == 0.0 {
        transform
    } else {
        Affine::scale_non_uniform(a.hypot(b), c.hypot(d))
    }
}

/// Whether `filter` paints where its input is transparent: a flood, or a
/// transfer of alpha that lifts zero. Such a filter covers the whole of its
/// layer, whatever was drawn in it.
pub(crate) fn paints_from_nothing(filter: &Filter) -> bool {
    filter.nodes().iter().any(|node| match &node.effect {
        FilterEffect::Flood(_) => true,
        FilterEffect::ComponentTransfer(transfer) => {
            transfer_value(&transfer.alpha_function, 0.0) > 0.0
        }
        FilterEffect::ColorMatrix(matrix) => matrix.0[19] > 0.0,
        _ => false,
    })
}

/// The device pixels the image of a filtered layer covers: as far past what
/// was drawn in it, `drawn`, as its effects move color, within its clip
/// drawn through `transform` and as far past it again, since what is
/// painted there still shows inside the clip once it is blurred or moved;
/// rounded out to whole pixels.
pub(crate) fn device_area(clip: Rect, transform: Affine, filter: &Filter, drawn: Rect) -> Rect {
    let reach = device_reach(filter, transform);
    let clip = transform.transform_rect_bbox(clip).inflate(reach, reach);
    let area = if paints_from_nothing(filter) {
        clip
    } else {
        drawn.inflate(reach, reach).intersect(clip)
    };
    area.expand()
}

/// An upper bound of the device pixels the commands of `scene` paint, which
/// may hold layers with filters of their own.
pub(crate) fn drawn_bounds(scene: &anyrender::Scene) -> Rect {
    use anyrender::recording::RenderCommand;
    use kurbo::Shape;
    let mut bounds: Option<Rect> = None;
    // The reach of each open layer, which moves what is drawn in it.
    let mut reaches: Vec<f64> = Vec::new();
    let mut add = |rect: Rect, reaches: &[f64]| {
        let reach: f64 = reaches.iter().sum();
        let rect = rect.inflate(reach, reach);
        if rect.is_finite() {
            bounds = Some(bounds.map_or(rect, |bounds| bounds.union(rect)));
        }
    };
    for command in &scene.commands {
        match command {
            RenderCommand::PushLayer(layer) => {
                let filter = layer.filter.as_deref();
                // A layer whose filter paints from nothing covers its clip
                // without any drawing inside it.
                if filter.is_some_and(paints_from_nothing) {
                    let clip = layer.clip.bounding_box();
                    add(layer.transform.transform_rect_bbox(clip), &reaches);
                }
                let reach = filter.map_or(0.0, |filter| device_reach(filter, layer.transform));
                reaches.push(reach);
            }
            RenderCommand::PushClipLayer(_) | RenderCommand::PushMaskLayer(_) => reaches.push(0.0),
            RenderCommand::PopLayer => {
                reaches.pop();
            }
            RenderCommand::Fill(fill) => {
                add(
                    fill.transform
                        .transform_rect_bbox(fill.shape.bounding_box()),
                    &reaches,
                );
            }
            RenderCommand::Stroke(stroke) => {
                let half = stroke.style.width / 2.0 * stroke.style.miter_limit.max(1.0);
                let shape = stroke.shape.bounding_box().inflate(half, half);
                add(stroke.transform.transform_rect_bbox(shape), &reaches);
            }
            RenderCommand::GlyphRun(run) => {
                // A glyph's ink stays within a few ems of its origin.
                let em = f64::from(run.font_size);
                let ink = Rect::new(-2.0 * em, -2.0 * em, 3.0 * em, 2.0 * em);
                let glyph_transform = run.glyph_transform.unwrap_or_default();
                for glyph in &run.glyphs {
                    let origin = Affine::translate((f64::from(glyph.x), f64::from(glyph.y)));
                    let ink = (run.transform * origin * glyph_transform).transform_rect_bbox(ink);
                    add(ink, &reaches);
                }
            }
            RenderCommand::BoxShadow(shadow) => {
                let rect = anyrender::BoxShadowGeometry::new(
                    &shadow.box_shape,
                    shadow.offset,
                    shadow.spread,
                    shadow.std_dev,
                    shadow.kind,
                )
                .area
                .bounding_box();
                add(shadow.transform.transform_rect_bbox(rect), &reaches);
            }
        }
    }
    bounds.unwrap_or(Rect::ZERO)
}

#[cfg(test)]
mod tests;
