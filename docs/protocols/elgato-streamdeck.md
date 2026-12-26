# Elgato Stream Deck (HID)

Implemented in this repository. **Not yet tested on hardware.**

Sources (facts only):
- Elgato HID documentation: <https://docs.elgato.com/streamdeck/hid/> (pages `general`,
  `stream-deck-plus`, `stream-deck-plus-xl`), read 2026-12-12. Settles the points where the
  libraries below disagree (XL key size and rotation).
- python-elgato-streamdeck (MIT), `d48c65d`.
- node-elgato-stream-deck (MIT), `628f9b4`.
- rust-elgato-streamdeck (MPL-2.0), `6377091`: cross-check only, not used as a dependency.

## Models

| | Stream Deck + | Stream Deck + XL |
|---|---|---|
| USB | `0fd9:0084` | `0fd9:00c6` |
| Keys | 8 (4 × 2), 120 × 120 JPEG | 36 (9 × 4), 112 × 112 JPEG |
| Image rotation | none | 90° counter-clockwise (keys and strip) |
| Dials | 4 | 6 |
| Touch strip | 800 × 100 | 1200 × 100 (JPEG is 100 × 1200 after rotation) |

All models (`src/models.rs`), from Elgato's device pages (read
2026-12-15); none tested on hardware:

| Family | USB product ids | Keys | Image | Extras |
|---|---|---|---|---|
| Classic (2019, MK.2, MK.2 scissor, Module 15) | `006d` `0080` `00a5` `00b9` | 5 × 3 | 72 px JPEG, 180° | |
| XL (XL, XL 2022, Module 32) | `006c` `008f` `00ba` | 8 × 4 | 96 px JPEG, 180° | |
| Neo | `009a` | 4 × 2 | 96 px JPEG, 180° | 2 touch points = `button_1`, `button_2` (after the keys in the key report); info window not used |
| Mini (Mini, Mini 2022, Mini Discord, Module 6) | `0063` `0090` `00b3` `00b8` | 3 × 2 | 80 px **BMP**, 90° clockwise | own protocol, below |
| Pedal | `0086` | 3 × 1 | none | from python-elgato-streamdeck |
| + / + XL | `0084` / `00c6` | above | | |

The original 2015 Stream Deck (`0060`) has its own protocol that Elgato has not documented:
not supported.

An Elgato device with another product id is asked for feature report `0x08` (unit
information: rows `+1`, columns `+2`, key width `+3` u16 LE, key height `+5`). With a sane
answer it becomes a keys-only deck `unknown-<pid>`; how it wants images turned is not
reported, so the user chooses (`display.rotation`).

### Mini family protocol

Facts from python-elgato-streamdeck (MIT) and Elgato's `mini` page:
- Key image: output reports of 1024 bytes, header `02 01 <page> 00 <last> <key + 1>`
  padded to 16 bytes, then BMP data.
- Brightness: feature `05 55 AA D1 01 <percent>`; logo: feature `0B 63`.
- Key report: `01 <state per key>`.
- Serial: feature `03`, firmware: feature `04` (strings from byte 5).
- Sleep timer: not implemented (report layout not confirmed).

Key index = row-major position (0-based). OGM key ids are index + 1.

## How OGM exposes it (`ogm.controls`)

| Control | Id | Parts | Layout `keys` |
|---|---|---|---|
| Key | `1`.. (index + 1) | `press`, `screen` key size (120 / 112 px) | the key |
| Dial | `dial_1`.. from the left | `turn`, `press`, `touch` + `screen` = its strip segment (strip width / dials × strip height: 200 × 100 on both) | under the keys, shaped like its segment |

- Screens are animated (GIF, APNG, WebP) at up to 15 fps (+) / 10 fps (+ XL, 36 keys share
  the link): the driver decodes the image of `control.draw` once (`ogm-plugin-sdk`, feature `screen`), encodes
  every frame as the JPEG the model wants (rotated on the XL) and plays it on its own timer
  until the next draw on that control. An empty image draws black. `clear` blacks out every
  screen, `show_logo` and closing stop all animations first.
- A dial's screen is the region `x = index × 200, w = 200` of the strip (`02 0C`).
- Strip gestures go to the dial whose segment holds the start x, with x relative to the
  segment: tap = `touch:tap`, long press = `touch:hold`, swipe = `touch:swipe_left` /
  `touch:swipe_right` by the direction of the end x.
- Key and dial presses report `press` down / up; a dial turn of n steps one `turn` event
  (`dial:right` for clockwise) with `count` n.

## Output reports (id 0x02, always padded to 1024 bytes)

- Key image `02 07 <key> <last> <len u16 LE> <page u16 LE>` + up to 1016 bytes of JPEG.
- Strip region `02 0C <x> <y> <w> <h> (u16 LE, logical, not rotated) <last>
  <page u16 LE> <len u16 LE> 00` + up to 1008 bytes. Only the JPEG pixels are rotated.
- Pages count from 0; the last page has `last = 1`.

## Feature reports (32 bytes)

- `03 08 <percent>` brightness, `03 02` show logo (send before closing),
  `03 06 <key> <r> <g> <b>` fill key, `03 0D <seconds i32 LE>` sleep timeout (0 = never).
- Get `0x06` serial (string from byte 2), `0x05` firmware (string from byte 6).

## Input reports (id 0x01: `01 <cmd> <len u16 LE> <payload>`)

- `cmd 00` keys: one byte per key from offset 4 (non-zero = pressed).
- `cmd 03` dials: offset 4 = `00` press (one byte per dial from 5) or `01` turn
  (signed byte per dial from 5, + = clockwise).
- `cmd 02` strip: offset 4 = `01` tap, `02` long press (x, y u16 LE at 6, 8),
  `03` swipe (start x, y at 6, 8; end x, y at 10, 12).
- Elgato recommends polling reads about every 50 ms; there is no keep-alive.
