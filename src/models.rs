// SPDX-License-Identifier: MIT
//! Supported models: what the device cannot tell us (image size, rotation, dials).

use ogm_plugin_api::schema::{DeviceLayout, LayoutKey};

/// Clockwise turn of an image before it is sent, so it shows upright.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Rotation {
    #[default]
    None,
    /// 90° clockwise.
    Cw,
    /// 180°.
    Half,
    /// 90° counter-clockwise.
    Ccw,
}

impl Rotation {
    pub const OPTIONS: [(&'static str, &'static str); 4] = [
        ("0", "None"),
        ("90", "90° clockwise"),
        ("180", "180°"),
        ("270", "90° counter-clockwise"),
    ];

    pub fn parse(s: &str) -> Option<Rotation> {
        Some(match s {
            "0" => Rotation::None,
            "90" => Rotation::Cw,
            "180" => Rotation::Half,
            "270" => Rotation::Ccw,
            _ => return None,
        })
    }

    /// Width and height swap.
    pub fn quarter(self) -> bool {
        matches!(self, Rotation::Cw | Rotation::Ccw)
    }
}

/// The wire format a model speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    /// JPEG images, 1024-byte output reports: everything but the Mini family.
    Main,
    /// The Mini family: BMP images and its own report ids.
    Mini,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Model {
    pub product_id: u16,
    pub key: &'static str,
    pub name: &'static str,
    pub cols: u8,
    pub rows: u8,
    /// Square key image size in px.
    pub key_px: u32,
    /// How images are turned before upload (keys and strip).
    pub rotation: Rotation,
    pub protocol: Protocol,
    /// Buttons without a screen after the keys in the key report (the Neo's two touch
    /// points), ids `button_1`..
    pub buttons: u8,
    pub dials: u8,
    /// Touch strip size in logical px (width, height). Each dial owns an equal segment.
    pub strip: (u32, u32),
    /// Highest frame rate animations play at on one screen. Every frame is a JPEG of
    /// several 1 KiB reports, and all screens share the link.
    pub max_fps: u32,
    /// Tested on real hardware by the project.
    pub verified: bool,
}

impl Model {
    pub fn key_count(&self) -> usize {
        usize::from(self.cols) * usize::from(self.rows)
    }

    /// Key ids are `"1"`.. in row-major order (key index + 1).
    pub fn key_id(index: usize) -> String {
        (index + 1).to_string()
    }

    pub fn key_index(id: &str) -> Option<usize> {
        id.parse::<usize>().ok()?.checked_sub(1)
    }

    /// Ids of the buttons without a screen: `"button_1"`..
    pub fn button_id(index: usize) -> String {
        format!("button_{}", index + 1)
    }

    /// Whether the keys have displays (the Pedal's do not).
    pub fn has_screens(&self) -> bool {
        self.key_px > 0
    }

    /// A keys-only model for a deck we have no entry for, from what it reports about
    /// itself (feature report `0x08`). How it wants images turned is not reported.
    pub fn unknown(product_id: u16, rows: u8, cols: u8, key_px: u32) -> Model {
        Model {
            product_id,
            key: "unknown",
            name: "Stream Deck (unknown model)",
            cols,
            rows,
            key_px,
            rotation: Rotation::None,
            protocol: Protocol::Main,
            buttons: 0,
            dials: 0,
            strip: (0, 0),
            max_fps: 10,
            verified: false,
        }
    }

    /// Dial ids are `"dial_1"`.. from the left.
    pub fn dial_id(index: usize) -> String {
        format!("dial_{}", index + 1)
    }

    pub fn dial_index(id: &str) -> Option<usize> {
        id.strip_prefix("dial_")?
            .parse::<usize>()
            .ok()?
            .checked_sub(1)
    }

    /// Width in px of the touch strip segment above each dial.
    pub fn segment_width(&self) -> u32 {
        self.strip.0 / u32::from(self.dials.max(1))
    }

    /// The layout `keys`: the keys (ids `1`..), and below them one key per dial (ids
    /// `dial_1`..) shaped like the dial's touch strip segment, since that is what it shows.
    pub fn layout(&self) -> DeviceLayout {
        let pitch = 1.2;
        let width = f32::from(self.cols) * pitch - 0.2;
        let mut keys: Vec<LayoutKey> = (0..self.key_count())
            .map(|i| {
                let (r, c) = (i / usize::from(self.cols), i % usize::from(self.cols));
                LayoutKey::new(
                    Self::key_id(i),
                    c as f32 * pitch,
                    r as f32 * pitch,
                    1.0,
                    1.0,
                )
                .label(Self::key_id(i))
            })
            .collect();
        let top = f32::from(self.rows) * pitch;
        let slot = (width + 0.2) / f32::from(self.dials.max(1));
        let (seg_w, seg_h) = (
            slot - 0.2,
            (slot - 0.2) * self.strip.1 as f32 / self.segment_width() as f32,
        );
        for i in 0..usize::from(self.dials) {
            keys.push(
                LayoutKey::new(Self::dial_id(i), i as f32 * slot, top, seg_w, seg_h)
                    .label(format!("Dial {}", i + 1)),
            );
        }
        // Buttons without a screen: a row of half-height keys under the keys.
        for i in 0..usize::from(self.buttons) {
            keys.push(
                LayoutKey::new(Self::button_id(i), i as f32 * pitch, top, 1.0, 0.5)
                    .label(format!("Button {}", i + 1)),
            );
        }
        DeviceLayout {
            id: "keys".into(),
            width,
            height: if self.dials > 0 {
                top + seg_h
            } else if self.buttons > 0 {
                top + 0.5
            } else {
                top - 0.2
            },
            keys,
        }
    }
}

/// Every model Elgato documents (<https://docs.elgato.com/streamdeck/hid/>), and the Pedal
/// (python-elgato-streamdeck). The original 2015 Stream Deck (`0060`) has its own
/// undocumented protocol and is not supported.
pub const MODELS: &[Model] = &[
    Model {
        product_id: 0x006d,
        key: "classic-v2",
        name: "Stream Deck (2019)",
        cols: 5,
        rows: 3,
        key_px: 72,
        rotation: Rotation::Half,
        protocol: Protocol::Main,
        buttons: 0,
        dials: 0,
        strip: (0, 0),
        max_fps: 15,
        verified: false,
    },
    Model {
        product_id: 0x0080,
        key: "mk2",
        name: "Stream Deck MK.2",
        cols: 5,
        rows: 3,
        key_px: 72,
        rotation: Rotation::Half,
        protocol: Protocol::Main,
        buttons: 0,
        dials: 0,
        strip: (0, 0),
        max_fps: 15,
        verified: false,
    },
    Model {
        product_id: 0x00a5,
        key: "mk2-scissor",
        name: "Stream Deck MK.2 (scissor keys)",
        cols: 5,
        rows: 3,
        key_px: 72,
        rotation: Rotation::Half,
        protocol: Protocol::Main,
        buttons: 0,
        dials: 0,
        strip: (0, 0),
        max_fps: 15,
        verified: false,
    },
    Model {
        product_id: 0x00b9,
        key: "module-15",
        name: "Stream Deck Module 15",
        cols: 5,
        rows: 3,
        key_px: 72,
        rotation: Rotation::Half,
        protocol: Protocol::Main,
        buttons: 0,
        dials: 0,
        strip: (0, 0),
        max_fps: 15,
        verified: false,
    },
    Model {
        product_id: 0x006c,
        key: "xl",
        name: "Stream Deck XL",
        cols: 8,
        rows: 4,
        key_px: 96,
        rotation: Rotation::Half,
        protocol: Protocol::Main,
        buttons: 0,
        dials: 0,
        strip: (0, 0),
        max_fps: 10,
        verified: false,
    },
    Model {
        product_id: 0x008f,
        key: "xl-v2",
        name: "Stream Deck XL (2022)",
        cols: 8,
        rows: 4,
        key_px: 96,
        rotation: Rotation::Half,
        protocol: Protocol::Main,
        buttons: 0,
        dials: 0,
        strip: (0, 0),
        max_fps: 10,
        verified: false,
    },
    Model {
        product_id: 0x00ba,
        key: "module-32",
        name: "Stream Deck Module 32",
        cols: 8,
        rows: 4,
        key_px: 96,
        rotation: Rotation::Half,
        protocol: Protocol::Main,
        buttons: 0,
        dials: 0,
        strip: (0, 0),
        max_fps: 10,
        verified: false,
    },
    Model {
        product_id: 0x009a,
        key: "neo",
        name: "Stream Deck Neo",
        cols: 4,
        rows: 2,
        key_px: 96,
        rotation: Rotation::Half,
        protocol: Protocol::Main,
        buttons: 2,
        dials: 0,
        strip: (0, 0),
        max_fps: 15,
        verified: false,
    },
    Model {
        product_id: 0x0063,
        key: "mini",
        name: "Stream Deck Mini",
        cols: 3,
        rows: 2,
        key_px: 80,
        rotation: Rotation::Cw,
        protocol: Protocol::Mini,
        buttons: 0,
        dials: 0,
        strip: (0, 0),
        max_fps: 15,
        verified: false,
    },
    Model {
        product_id: 0x0090,
        key: "mini-v2",
        name: "Stream Deck Mini (2022)",
        cols: 3,
        rows: 2,
        key_px: 80,
        rotation: Rotation::Cw,
        protocol: Protocol::Mini,
        buttons: 0,
        dials: 0,
        strip: (0, 0),
        max_fps: 15,
        verified: false,
    },
    Model {
        product_id: 0x00b3,
        key: "mini-discord",
        name: "Stream Deck Mini (Discord)",
        cols: 3,
        rows: 2,
        key_px: 80,
        rotation: Rotation::Cw,
        protocol: Protocol::Mini,
        buttons: 0,
        dials: 0,
        strip: (0, 0),
        max_fps: 15,
        verified: false,
    },
    Model {
        product_id: 0x00b8,
        key: "module-6",
        name: "Stream Deck Module 6",
        cols: 3,
        rows: 2,
        key_px: 80,
        rotation: Rotation::Cw,
        protocol: Protocol::Mini,
        buttons: 0,
        dials: 0,
        strip: (0, 0),
        max_fps: 15,
        verified: false,
    },
    Model {
        product_id: 0x0086,
        key: "pedal",
        name: "Stream Deck Pedal",
        cols: 3,
        rows: 1,
        key_px: 0,
        rotation: Rotation::None,
        protocol: Protocol::Main,
        buttons: 0,
        dials: 0,
        strip: (0, 0),
        max_fps: 15,
        verified: false,
    },
    Model {
        product_id: 0x0084,
        key: "plus",
        name: "Stream Deck +",
        cols: 4,
        rows: 2,
        key_px: 120,
        rotation: Rotation::None,
        protocol: Protocol::Main,
        buttons: 0,
        dials: 4,
        strip: (800, 100),
        max_fps: 15,
        verified: false,
    },
    Model {
        product_id: 0x00c6,
        key: "plus-xl",
        name: "Stream Deck + XL",
        cols: 9,
        rows: 4,
        key_px: 112,
        rotation: Rotation::Ccw,
        protocol: Protocol::Main,
        buttons: 0,
        dials: 6,
        strip: (1200, 100),
        max_fps: 10,
        verified: false,
    },
];

pub fn model(product_id: u16) -> Option<&'static Model> {
    MODELS.iter().find(|m| m.product_id == product_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_has_keys_then_dials() {
        let plus = model(0x0084).unwrap();
        let l = plus.layout();
        assert_eq!(l.keys.len(), 8 + 4);
        assert_eq!(l.keys[8].id, "dial_1");
        // 200 × 100 px segments: twice as wide as high, under the keys.
        let d = &l.keys[8];
        assert!((d.w - 2.0 * d.h).abs() < 1e-4, "{d:?}");
        assert!(d.y >= 2.0 * 1.2 - 0.2 && (d.y + d.h - l.height).abs() < 1e-4);
        assert_eq!(Model::dial_index("dial_4"), Some(3));
        assert_eq!(Model::dial_index("dial_0"), None);
        assert_eq!(model(0x00c6).unwrap().segment_width(), 200);
        // Every model has its own key and product id.
        for (i, a) in MODELS.iter().enumerate() {
            for b in &MODELS[i + 1..] {
                assert!(
                    a.key != b.key && a.product_id != b.product_id,
                    "{a:?} {b:?}"
                );
            }
        }
        let neo = model(0x009a).unwrap().layout();
        assert_eq!(neo.keys.len(), 8 + 2);
        assert_eq!(neo.keys[9].id, "button_2");
    }
}
