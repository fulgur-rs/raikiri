//! Pure image-byte decoding.

use std::io::Cursor;

use image::metadata::Orientation;
use image::{ColorType, DynamicImage, ImageDecoder as _, ImageReader, Limits};
use raikiri_traits::DecodedImage;
use raikiri_traits::image::{convert_rgba8_to_srgb, png_with_repaired_crcs};

/// Decodes supported raster bytes into the shared straight RGBA8 contract.
///
/// The decoder receives bytes only. URL schemes, MIME headers, fetching, and
/// resource policy are intentionally outside this type.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ImageDecoder;

#[derive(Debug)]
pub(crate) enum DecodeError {
    Output(u64),
    Invalid(String),
}

impl From<String> for DecodeError {
    fn from(reason: String) -> Self {
        Self::Invalid(reason)
    }
}

impl ImageDecoder {
    pub(crate) fn decode(
        &self,
        bytes: &[u8],
        max_output_bytes: u64,
    ) -> Result<DecodedImage, DecodeError> {
        let mut limits = Limits::default();
        limits.max_alloc = Some(
            max_output_bytes
                .saturating_mul(2)
                .saturating_add(16 * 1024 * 1024)
                .min(512 * 1024 * 1024),
        );
        let bytes = png_with_repaired_crcs(bytes);
        let mut reader = ImageReader::new(Cursor::new(&*bytes));
        reader.limits(limits);
        let mut decoder = reader
            .with_guessed_format()
            .map_err(|error| error.to_string())?
            .into_decoder()
            .map_err(|error| error.to_string())?;
        let (width, height) = decoder.dimensions();
        // `image-orientation` is `from-image` unless the author says otherwise
        // (<https://drafts.csswg.org/css-images-3/#propdef-image-orientation>),
        // so a tag in the file's EXIF data turns the image before anything
        // sizes or paints it. A tag the decoder cannot read leaves the image
        // as stored.
        let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
        // A tagged image is in the color space of its embedded profile, which
        // is converted to sRGB once the pixels are decoded.
        let icc_profile = decoder.icc_profile().ok().flatten();
        let output_bytes = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or_else(|| "decoded image dimensions overflow byte count".to_owned())?;
        if width == 0 || height == 0 || output_bytes > max_output_bytes {
            return Err(DecodeError::Output(output_bytes));
        }
        let native_bytes = decoder.total_bytes();
        let working_bytes = decode_working_bytes(
            native_bytes,
            decoder.color_type() == ColorType::Rgba8,
            turns_a_quarter(orientation),
            output_bytes,
        );
        // The result is held to the budget, and the pixel buffers the decode
        // holds at once to twice that: room for an image at the budget and
        // one copy of it, but not for a 16-bit native buffer next to its
        // RGBA8 conversion.
        if working_bytes > max_output_bytes.saturating_mul(2) {
            return Err("decoding the image needs more than twice its byte budget"
                .to_owned()
                .into());
        }
        let mut image = DynamicImage::from_decoder(decoder).map_err(|error| error.to_string())?;
        // Whichever of the native and RGBA8 buffers is smaller is the one
        // turned.
        if native_bytes > output_bytes {
            image = DynamicImage::ImageRgba8(image.into_rgba8());
        }
        image.apply_orientation(orientation);
        // A quarter turn swaps the sides.
        let width = image.width();
        let height = image.height();
        let mut pixels = image.into_rgba8().into_raw();
        if let Some(profile) = icc_profile {
            convert_rgba8_to_srgb(&profile, &mut pixels);
        }
        // Defensive invariant check: `DecodedImage::rgba`'s contract (see
        // raikiri-traits::image) is exactly `width * height * 4` bytes. Catches
        // any future decoder/transformation combination that slips past the
        // normalization step without producing the shape expected by paint.
        let expected_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or_else(|| "decoded image dimensions overflow address space".to_string())?;
        // cov:ignore: image crate guarantees the normalized buffer length
        if pixels.len() != expected_len {
            return Err(format!(
                "decoded image pixel buffer size mismatch: expected {expected_len} bytes, got {}",
                pixels.len()
            )
            .into());
        }
        Ok(DecodedImage::new(width, height, pixels))
    }
}

/// The most pixel bytes a raster decode holds at once, apart from the
/// decoder's own working state: the native buffer of `native_bytes` while it
/// is converted to an RGBA8 buffer of `rgba8_bytes` (reused when it already
/// is RGBA8), and the smaller of the two with its copy while a quarter turn
/// is applied to it. A half turn or a flip happens in place.
fn decode_working_bytes(
    native_bytes: u64,
    native_is_rgba8: bool,
    quarter_turn: bool,
    rgba8_bytes: u64,
) -> u64 {
    let converting = if native_is_rgba8 {
        native_bytes
    } else {
        native_bytes.saturating_add(rgba8_bytes)
    };
    let turned = native_bytes.min(rgba8_bytes);
    let turning = if quarter_turn {
        turned.saturating_mul(2)
    } else {
        turned
    };
    converting.max(turning)
}

/// Whether applying `orientation` swaps the sides, which copies the pixels.
fn turns_a_quarter(orientation: Orientation) -> bool {
    matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    )
}

#[cfg(test)]
mod tests;
