// SPDX-License-Identifier: MIT
//! Turning decoded frames (from the SDK's `screen` module) into the images the deck expects.

use std::io::Cursor;

use ogm_plugin_sdk::screen::image::codecs::jpeg::JpegEncoder;
use ogm_plugin_sdk::screen::image::{self, DynamicImage, ImageFormat, RgbImage, RgbaImage};

use crate::models::{Protocol, Rotation};

/// A frame already at the screen's logical size: turn it as the model needs, encode it in
/// the protocol's format (JPEG, or BMP for the Mini family).
pub fn encode_frame(frame: &RgbaImage, rotation: Rotation, protocol: Protocol) -> Vec<u8> {
    let img = DynamicImage::ImageRgba8(frame.clone());
    let img = match rotation {
        Rotation::None => img,
        Rotation::Cw => img.rotate90(),
        Rotation::Half => img.rotate180(),
        Rotation::Ccw => img.rotate270(),
    };
    encode(&img.to_rgb8(), protocol)
}

/// A solid colour image of `w`×`h` (logical size; turned like a frame).
pub fn solid(w: u32, h: u32, rgb: [u8; 3], rotation: Rotation, protocol: Protocol) -> Vec<u8> {
    let (w, h) = if rotation.quarter() { (h, w) } else { (w, h) };
    encode(&RgbImage::from_pixel(w, h, image::Rgb(rgb)), protocol)
}

fn encode(img: &RgbImage, protocol: Protocol) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    // Encoding an in-memory RGB buffer cannot fail.
    let _ = match protocol {
        Protocol::Main => JpegEncoder::new_with_quality(&mut out, 90).encode_image(img),
        Protocol::Mini => img.write_to(&mut out, ImageFormat::Bmp),
    };
    out.into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates() {
        // Left half red.
        let frame = RgbaImage::from_fn(1200, 100, |x, _| {
            image::Rgba([if x < 600 { 255 } else { 0 }, 0, 0, 255])
        });
        let jpeg = encode_frame(&frame, Rotation::Ccw, Protocol::Main);
        let back = image::load_from_memory(&jpeg).unwrap().to_rgb8();
        assert_eq!(back.dimensions(), (100, 1200));
        // 90° CCW: the red left half ends up at the bottom.
        assert!(back.get_pixel(50, 1150)[0] > 200);
        assert!(back.get_pixel(50, 50)[0] < 60);
        let black =
            image::load_from_memory(&solid(200, 100, [0; 3], Rotation::Ccw, Protocol::Main))
                .unwrap();
        assert_eq!((black.width(), black.height()), (100, 200));

        // 180°: left becomes right, size stays. The Mini family gets a BMP, turned clockwise.
        let half = encode_frame(&frame, Rotation::Half, Protocol::Main);
        let back = image::load_from_memory(&half).unwrap().to_rgb8();
        assert_eq!(back.dimensions(), (1200, 100));
        assert!(back.get_pixel(1100, 50)[0] > 200 && back.get_pixel(100, 50)[0] < 60);
        let bmp = encode_frame(&frame, Rotation::Cw, Protocol::Mini);
        assert_eq!(&bmp[..2], b"BM");
        let back = image::load_from_memory(&bmp).unwrap().to_rgb8();
        assert_eq!(back.dimensions(), (100, 1200));
        assert!(back.get_pixel(50, 50)[0] > 200);
    }
}
