// SPDX-License-Identifier: MIT
//! Stream Deck + family wire format (HID). Facts from Elgato's HID documentation
//! (<https://docs.elgato.com/streamdeck/hid/>), cross-checked with python-elgato-streamdeck
//! (MIT) and node-elgato-stream-deck (MIT); see `docs/protocols/elgato-streamdeck.md`.

pub const ELGATO_VID: u16 = 0x0fd9;

/// Output reports are always this long (zero padded).
pub const OUTPUT_REPORT_LEN: usize = 1024;
/// Feature reports are at most this long.
pub const FEATURE_REPORT_LEN: usize = 32;
/// Input reports we read (the largest, the + XL key report, needs 4 + 36 bytes).
pub const INPUT_REPORT_LEN: usize = 64;

const KEY_IMAGE_HEADER: usize = 8;
const REGION_HEADER: usize = 16;

/// Split a key image (JPEG) into `0x02 0x07` output reports.
///
/// Header: `02 07 <key> <last> <len u16 LE> <page u16 LE>`, then up to 1016 bytes.
pub fn key_image_reports(key_index: u8, jpeg: &[u8]) -> Vec<Vec<u8>> {
    let chunk = OUTPUT_REPORT_LEN - KEY_IMAGE_HEADER;
    paged(jpeg, chunk, |page, last, len| {
        let mut r = vec![0u8; KEY_IMAGE_HEADER];
        r[0] = 0x02;
        r[1] = 0x07;
        r[2] = key_index;
        r[3] = u8::from(last);
        r[4..6].copy_from_slice(&(len as u16).to_le_bytes());
        r[6..8].copy_from_slice(&(page as u16).to_le_bytes());
        r
    })
}

/// Split a touch strip region image (JPEG) into `0x02 0x0C` output reports.
///
/// Header: `02 0C <x> <y> <w> <h>` (u16 LE, logical coordinates), `<last>`,
/// `<page u16 LE>`, `<len u16 LE>`, `00`, then up to 1008 bytes.
pub fn region_reports(x: u16, y: u16, w: u16, h: u16, jpeg: &[u8]) -> Vec<Vec<u8>> {
    let chunk = OUTPUT_REPORT_LEN - REGION_HEADER;
    paged(jpeg, chunk, |page, last, len| {
        let mut r = vec![0u8; REGION_HEADER];
        r[0] = 0x02;
        r[1] = 0x0c;
        r[2..4].copy_from_slice(&x.to_le_bytes());
        r[4..6].copy_from_slice(&y.to_le_bytes());
        r[6..8].copy_from_slice(&w.to_le_bytes());
        r[8..10].copy_from_slice(&h.to_le_bytes());
        r[10] = u8::from(last);
        r[11..13].copy_from_slice(&(page as u16).to_le_bytes());
        r[13..15].copy_from_slice(&(len as u16).to_le_bytes());
        r
    })
}

/// Mini family: split a key image (BMP) into `0x02 0x01` output reports.
///
/// Header (16 bytes): `02 01 <page> 00 <last> <key + 1>`, then up to 1008 bytes. From
/// python-elgato-streamdeck (MIT, facts); Elgato's Mini page describes the same upload.
pub fn mini_key_image_reports(key_index: u8, bmp: &[u8]) -> Vec<Vec<u8>> {
    paged(bmp, OUTPUT_REPORT_LEN - REGION_HEADER, |page, last, _| {
        let mut r = vec![0u8; REGION_HEADER];
        r[0] = 0x02;
        r[1] = 0x01;
        r[2] = page as u8;
        r[4] = u8::from(last);
        r[5] = key_index + 1;
        r
    })
}

/// Mini family, `05 55 AA D1 01 <percent>`.
pub fn mini_brightness(percent: u8) -> Vec<u8> {
    let mut r = vec![0x05, 0x55, 0xaa, 0xd1, 0x01, percent.min(100)];
    r.resize(17, 0);
    r
}

/// Mini family, `0B 63`: show the logo.
pub fn mini_show_logo() -> Vec<u8> {
    let mut r = vec![0x0b, 0x63];
    r.resize(17, 0);
    r
}

/// Mini family: feature report ids of the serial number and firmware version (strings
/// from byte 5).
pub const MINI_FEATURE_SERIAL: u8 = 0x03;
pub const MINI_FEATURE_FIRMWARE: u8 = 0x04;

/// Mini family key report: `01 <key states>`.
pub fn mini_parse_input(buf: &[u8], keys: usize) -> Option<Input> {
    if buf.first() != Some(&0x01) {
        return None;
    }
    Some(Input::Keys(
        buf.get(1..1 + keys)?.iter().map(|b| *b != 0).collect(),
    ))
}

/// Feature report `0x08`, "get unit information": what a deck says about its keys.
pub const FEATURE_UNIT_INFO: u8 = 0x08;

/// `(rows, columns, key width px, key height px)` from a unit information report, `None`
/// when it does not describe a keypad.
pub fn unit_info(buf: &[u8]) -> Option<(u8, u8, u32, u32)> {
    let u16_at = |i: usize| {
        Some(u32::from(u16::from_le_bytes([
            *buf.get(i)?,
            *buf.get(i + 1)?,
        ])))
    };
    let (rows, cols) = (*buf.get(1)?, *buf.get(2)?);
    let (w, h) = (u16_at(3)?, u16_at(5)?);
    let sane = (1..=16).contains(&rows) && (1..=16).contains(&cols) && w <= 512 && h <= 512;
    (buf.first() == Some(&FEATURE_UNIT_INFO) && sane).then_some((rows, cols, w, h))
}

fn paged(
    data: &[u8],
    chunk: usize,
    header: impl Fn(usize, bool, usize) -> Vec<u8>,
) -> Vec<Vec<u8>> {
    let pages = data.len().div_ceil(chunk).max(1);
    (0..pages)
        .map(|page| {
            let part = &data[(page * chunk).min(data.len())..((page + 1) * chunk).min(data.len())];
            let mut r = header(page, page + 1 == pages, part.len());
            r.extend_from_slice(part);
            r.resize(OUTPUT_REPORT_LEN, 0);
            r
        })
        .collect()
}

fn feature(bytes: &[u8]) -> Vec<u8> {
    let mut r = bytes.to_vec();
    r.resize(FEATURE_REPORT_LEN, 0);
    r
}

/// `03 08 <percent>`.
pub fn brightness(percent: u8) -> Vec<u8> {
    feature(&[0x03, 0x08, percent.min(100)])
}

/// `03 02`: show the Elgato logo (used before closing, as Elgato recommends).
pub fn show_logo() -> Vec<u8> {
    feature(&[0x03, 0x02])
}

/// `03 06 <key> <r> <g> <b>`: fill one key with a colour.
pub fn fill_key(key_index: u8, rgb: [u8; 3]) -> Vec<u8> {
    feature(&[0x03, 0x06, key_index, rgb[0], rgb[1], rgb[2]])
}

/// `03 0D <seconds i32 LE>`: idle time before the deck sleeps; 0 = never.
pub fn sleep_after(seconds: u32) -> Vec<u8> {
    let s = (seconds.min(i32::MAX as u32)).to_le_bytes();
    feature(&[0x03, 0x0d, s[0], s[1], s[2], s[3]])
}

/// Feature report id for the serial number (string from byte 2).
pub const FEATURE_SERIAL: u8 = 0x06;
/// Feature report id for the firmware version (string from byte 6).
pub const FEATURE_FIRMWARE: u8 = 0x05;

/// Extract the ASCII string of a serial / firmware feature report.
pub fn feature_string(buf: &[u8], offset: usize) -> String {
    buf.get(offset..)
        .unwrap_or_default()
        .iter()
        .take_while(|b| **b != 0)
        .filter(|b| b.is_ascii_graphic() || **b == b' ')
        .map(|b| char::from(*b))
        .collect::<String>()
        .trim()
        .to_owned()
}

/// A decoded input report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    /// Pressed state of every key, in key-index order.
    Keys(Vec<bool>),
    /// Pressed state of every dial.
    DialPress(Vec<bool>),
    /// Rotation steps per dial (+ = clockwise).
    DialTurn(Vec<i8>),
    Tap {
        x: u16,
        y: u16,
    },
    Press {
        x: u16,
        y: u16,
    },
    Swipe {
        x: u16,
        y: u16,
        x2: u16,
        y2: u16,
    },
}

/// Parse one input report (`01 <cmd> <len u16> <payload>`).
pub fn parse_input(buf: &[u8], keys: usize, dials: usize) -> Option<Input> {
    let u16_at =
        |i: usize| -> Option<u16> { Some(u16::from_le_bytes([*buf.get(i)?, *buf.get(i + 1)?])) };
    if buf.first() != Some(&0x01) {
        return None;
    }
    match *buf.get(1)? {
        0x00 => Some(Input::Keys(
            buf.get(4..4 + keys)?.iter().map(|b| *b != 0).collect(),
        )),
        0x03 => {
            let values = buf.get(5..5 + dials)?;
            match *buf.get(4)? {
                0x00 => Some(Input::DialPress(values.iter().map(|b| *b != 0).collect())),
                0x01 => Some(Input::DialTurn(values.iter().map(|b| *b as i8).collect())),
                _ => None,
            }
        }
        0x02 => {
            let (x, y) = (u16_at(6)?, u16_at(8)?);
            match *buf.get(4)? {
                0x01 => Some(Input::Tap { x, y }),
                0x02 => Some(Input::Press { x, y }),
                0x03 => Some(Input::Swipe {
                    x,
                    y,
                    x2: u16_at(10)?,
                    y2: u16_at(12)?,
                }),
                _ => None,
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_image_pages() {
        let data: Vec<u8> = (0..2000u32).map(|i| i as u8).collect();
        let r = key_image_reports(5, &data);
        assert_eq!(r.len(), 2);
        assert!(r.iter().all(|p| p.len() == 1024));
        assert_eq!(&r[0][..8], &[0x02, 0x07, 5, 0, 0xf8, 0x03, 0, 0]); // 1016 bytes, page 0
        assert_eq!(&r[1][..8], &[0x02, 0x07, 5, 1, 0xd8, 0x03, 1, 0]); // 984 bytes, last
        assert_eq!(r[1][8], data[1016]);
    }

    #[test]
    fn mini_reports() {
        let data = vec![7u8; 1500];
        let r = mini_key_image_reports(2, &data);
        assert_eq!(r.len(), 2);
        assert!(r.iter().all(|p| p.len() == 1024));
        assert_eq!(&r[0][..6], &[0x02, 0x01, 0, 0, 0, 3]);
        assert_eq!(&r[1][..6], &[0x02, 0x01, 1, 0, 1, 3]);
        assert_eq!(r[0][16], 7);
        assert_eq!(
            &mini_brightness(40)[..6],
            &[0x05, 0x55, 0xaa, 0xd1, 0x01, 40]
        );
        assert_eq!(
            mini_parse_input(&[0x01, 0, 1, 0, 0, 0, 0], 6),
            Some(Input::Keys(vec![false, true, false, false, false, false]))
        );
    }

    #[test]
    fn unit_information() {
        // 3 rows, 5 columns, 72 × 72 px keys.
        let report = [0x08, 3, 5, 72, 0, 72, 0, 0, 0, 0, 0];
        assert_eq!(unit_info(&report), Some((3, 5, 72, 72)));
        assert_eq!(unit_info(&[0x08, 0, 0, 0, 0, 0, 0]), None);
        assert_eq!(unit_info(&[0x06, 3, 5, 72, 0, 72, 0]), None);
    }

    #[test]
    fn region_header() {
        let r = region_reports(200, 0, 200, 100, &[0xff; 10]);
        assert_eq!(r.len(), 1);
        assert_eq!(
            &r[0][..17],
            &[
                0x02, 0x0c, 200, 0, 0, 0, 200, 0, 100, 0, 1, 0, 0, 10, 0, 0, 0xff
            ]
        );
    }

    #[test]
    fn feature_reports() {
        assert_eq!(&brightness(150)[..3], &[0x03, 0x08, 100]);
        assert_eq!(brightness(10).len(), 32);
        assert_eq!(&sleep_after(300)[..6], &[0x03, 0x0d, 0x2c, 0x01, 0, 0]);
        assert_eq!(feature_string(b"\x06\x0cAB12CD\0\0", 2), "AB12CD");
    }

    #[test]
    fn inputs() {
        let mut keys = vec![0x01, 0x00, 0x24, 0x00];
        keys.extend([0u8; 36]);
        keys[4 + 2] = 1;
        let Some(Input::Keys(k)) = parse_input(&keys, 36, 6) else {
            panic!()
        };
        assert_eq!(k.iter().position(|p| *p), Some(2));

        let turn = [0x01, 0x03, 0x05, 0x00, 0x01, 0x01, 0xff, 0, 0, 0, 0];
        assert_eq!(
            parse_input(&turn, 36, 6),
            Some(Input::DialTurn(vec![1, -1, 0, 0, 0, 0]))
        );
        let swipe = [
            0x01, 0x02, 0x0e, 0x00, 0x03, 0x00, 10, 0, 20, 0, 0x2c, 0x01, 30, 0,
        ];
        assert_eq!(
            parse_input(&swipe, 36, 6),
            Some(Input::Swipe {
                x: 10,
                y: 20,
                x2: 300,
                y2: 30
            })
        );
        assert_eq!(parse_input(&[0x02, 0x00], 36, 6), None);
    }
}
