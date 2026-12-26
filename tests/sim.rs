// SPDX-License-Identifier: MIT
//! Stream Deck + XL against a simulated HID device: conformance, controls, images and
//! animations, input events.

use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use ogm_hid::{HidInfo, HidIo};
use ogm_plugin_api::schema::{DeviceClass, PartKind};
use ogm_plugin_api::{Event, Values};
use ogm_plugin_host::{HostedDevice, PluginHost};
use ogm_plugin_sdk::screen::image::codecs::gif::{GifEncoder, Repeat};
use ogm_plugin_sdk::screen::image::{self, Delay, RgbImage, Rgba, RgbaImage};
use ogm_plugin_streamdeck::{Backend, StreamDeckPlugin};
use serde_json::{Value, json};

#[derive(Default)]
struct Sim {
    writes: Mutex<Vec<Vec<u8>>>,
    features: Mutex<Vec<Vec<u8>>>,
    input: Mutex<VecDeque<Vec<u8>>>,
    /// Reply to feature report `0x08` (unit information), if the deck has one.
    unit_info: Mutex<Option<Vec<u8>>>,
}

struct SimIo(Arc<Sim>);

impl HidIo for SimIo {
    fn write(&self, report: &[u8]) -> io::Result<()> {
        self.0.writes.lock().unwrap().push(report.to_vec());
        Ok(())
    }

    fn read(&self, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
        if let Some(r) = self.0.input.lock().unwrap().pop_front() {
            buf[..r.len()].copy_from_slice(&r);
            return Ok(r.len());
        }
        std::thread::sleep(timeout.min(Duration::from_millis(10)));
        Ok(0)
    }

    fn send_feature(&self, report: &[u8]) -> io::Result<()> {
        self.0.features.lock().unwrap().push(report.to_vec());
        Ok(())
    }

    fn get_feature(&self, buf: &mut [u8]) -> io::Result<usize> {
        let unit = self.0.unit_info.lock().unwrap().clone();
        let s: &[u8] = match (buf[0], &unit) {
            (0x08, Some(info)) => info,
            (0x08, None) => return Err(io::Error::other("unknown report")),
            _ => &[],
        };
        if !s.is_empty() {
            buf[..s.len()].copy_from_slice(s);
            return Ok(32);
        }
        let s: &[u8] = match buf[0] {
            0x06 => b"\x06\x0cSIMXL0001",
            0x05 => b"\x05\x0c\x00\x00\x00\x001.00.006",
            _ => return Err(io::Error::other("unknown report")),
        };
        buf[..s.len()].copy_from_slice(s);
        Ok(32)
    }
}

struct SimBackend(Arc<Sim>);

impl Backend for SimBackend {
    fn enumerate(&self) -> io::Result<Vec<HidInfo>> {
        Ok(vec![HidInfo {
            path: "sim/xl".into(),
            vendor_id: 0x0fd9,
            product_id: 0x00c6,
            serial: Some("SIMXL0001".into()),
            product: None,
            usage_page: 0x000c,
            usage: 1,
            interface: 0,
        }])
    }

    fn open(&self, _path: &str) -> io::Result<Box<dyn HidIo>> {
        Ok(Box::new(SimIo(self.0.clone())))
    }
}

const PNG_1X1: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==";

async fn open_xl() -> (PluginHost, Arc<Sim>, Arc<HostedDevice>) {
    let sim = Arc::new(Sim::default());
    let mut host = PluginHost::new();
    host.register(Arc::new(StreamDeckPlugin::with_backend(Arc::new(
        SimBackend(sim.clone()),
    ))))
    .unwrap();
    let devices = host.discover().await;
    assert_eq!(devices[0].id.as_str(), "streamdeck:plus-xl:SIMXL0001");
    // The host checks descriptor and capability conformance on open.
    let dev = host.open(&devices[0].id).await.unwrap();
    (host, sim, dev)
}

/// A GIF of solid frames.
fn gif_uri(frames: &[([u8; 3], u32)]) -> String {
    let mut out = Vec::new();
    {
        let mut enc = GifEncoder::new(&mut out);
        enc.set_repeat(Repeat::Infinite).unwrap();
        for (rgb, ms) in frames {
            let buf = RgbaImage::from_pixel(8, 8, Rgba([rgb[0], rgb[1], rgb[2], 255]));
            enc.encode_frame(image::Frame::from_parts(
                buf,
                0,
                0,
                Delay::from_numer_denom_ms(*ms, 1),
            ))
            .unwrap();
        }
    }
    format!(
        "data:image/gif;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(out)
    )
}

/// Key images written for key `index`, each reassembled from its reports.
fn key_images(sim: &Sim, index: u8) -> Vec<RgbImage> {
    let mut images = Vec::new();
    let mut jpeg = Vec::new();
    for r in sim.writes.lock().unwrap().iter() {
        if r[..3] != [0x02, 0x07, index] {
            continue;
        }
        let len = usize::from(u16::from_le_bytes([r[4], r[5]]));
        jpeg.extend_from_slice(&r[8..8 + len]);
        if r[3] == 1 {
            images.push(image::load_from_memory(&jpeg).unwrap().to_rgb8());
            jpeg.clear();
        }
    }
    images
}

/// The colour in the middle, rounded to primaries.
fn color(img: &RgbImage) -> [u8; 3] {
    let p = img.get_pixel(img.width() / 2, img.height() / 2);
    p.0.map(|c| if c > 128 { 255 } else { 0 })
}

#[tokio::test(flavor = "multi_thread")]
async fn plus_xl() {
    let (host, sim, dev) = open_xl().await;
    let mut events = host.subscribe();
    let d = dev.descriptor().await;
    assert_eq!(d.class, DeviceClass::MacroPad);
    // 36 keys and the 6 dials' strip segments.
    assert_eq!(d.layout("keys").unwrap().keys.len(), 36 + 6);
    assert_eq!(d.controls.len(), 42);
    let key = d.control("36").unwrap();
    assert_eq!(key.key.as_deref(), Some("36"));
    assert!(key.has(PartKind::Press));
    let caps = key.screen_caps().unwrap();
    assert_eq!((caps.width, caps.height, caps.animated), (112, 112, true));
    let dial = d.control("dial_2").unwrap();
    for part in [PartKind::Turn, PartKind::Press, PartKind::Touch] {
        assert!(dial.has(part), "{part}");
    }
    assert_eq!(dial.screen_caps().unwrap().width, 200);
    let caps: Vec<&str> = d.capabilities.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(caps, ["ogm.controls"]);

    dev.invoke("control.draw", json!({"control": "36", "image": PNG_1X1}))
        .await
        .unwrap();
    {
        let w = sim.writes.lock().unwrap();
        assert_eq!(&w[0][..4], &[0x02, 0x07, 35, 1]);
        assert_eq!(w[0].len(), 1024);
    }
    // A dial draws on its segment of the strip.
    dev.invoke(
        "control.draw",
        json!({"control": "dial_2", "image": PNG_1X1}),
    )
    .await
    .unwrap();
    {
        let w = sim.writes.lock().unwrap();
        let r = w.last().unwrap();
        assert_eq!(&r[..10], &[0x02, 0x0c, 200, 0, 0, 0, 200, 0, 100, 0]);
    }
    for control in ["37", "dial_7", "dial_02", "nope"] {
        assert!(
            dev.invoke(
                "control.draw",
                json!({"control": control, "image": PNG_1X1})
            )
            .await
            .is_err(),
            "{control}"
        );
    }
    assert!(
        dev.invoke(
            "control.draw",
            json!({"control": "1", "image": "/etc/passwd"})
        )
        .await
        .is_err()
    );

    let mut v = Values::new();
    v.insert("display.brightness".into(), json!(40));
    assert!(dev.apply(&v).await.unwrap().failed.is_empty());
    assert_eq!(&sim.features.lock().unwrap()[0][..3], &[0x03, 0x08, 40]);

    let state = dev.read_state().await.unwrap();
    assert_eq!(state["serial"], json!("SIMXL0001"));
    assert_eq!(state["firmware"], json!("1.00.006"));

    let mut keys = vec![0x01, 0x00, 36, 0];
    keys.extend([0u8; 36]);
    keys[4 + 2] = 1;
    let mut released = keys.clone();
    released[4 + 2] = 0;
    let dial_press = |on: u8| vec![0x01, 0x03, 0x07, 0x00, 0x00, 0, on, 0, 0, 0, 0];
    let strip = |kind: u8, x: u16, y: u16, x2: u16| {
        let mut r = vec![0x01, 0x02, 0x0e, 0x00, kind, 0x00];
        for v in [x, y, x2, 0] {
            r.extend(v.to_le_bytes());
        }
        r
    };
    sim.input.lock().unwrap().extend([
        // Key 3 down + up.
        keys,
        released,
        // Dial 2 one step counter-clockwise, dial 3 two clockwise.
        vec![0x01, 0x03, 0x07, 0x00, 0x01, 0x00, 0xff, 2, 0, 0, 0],
        // Dial 2 pressed and released.
        dial_press(1),
        dial_press(0),
        // Strip: tap in dial 3's segment, long press at the right end, swipe left that
        // starts in dial 6's segment and ends in dial 5's.
        strip(0x01, 450, 30, 0),
        strip(0x02, 1199, 99, 0),
        strip(0x03, 1150, 50, 900),
    ]);
    let mut seen = Vec::new();
    while seen.len() < 9 {
        match tokio::time::timeout(Duration::from_secs(3), events.recv()).await {
            Ok(Ok(Event::Input { event, payload, .. })) => {
                assert_eq!(event, "control");
                seen.push(payload);
            }
            Ok(Ok(_)) => {}
            other => panic!("no input event: {other:?}"),
        }
    }
    let press = |c: &str, phase: &str| json!({"control": c, "part": "press", "gesture": "press", "phase": phase});
    let touch = |c: &str, g: &str, x: u32, y: u32| json!({"control": c, "part": "touch", "gesture": g, "x": x, "y": y});
    assert_eq!(
        seen,
        [
            press("3", "down"),
            press("3", "up"),
            json!({"control": "dial_2", "part": "turn", "gesture": "dial:left", "count": 1}),
            json!({"control": "dial_3", "part": "turn", "gesture": "dial:right", "count": 2}),
            press("dial_2", "down"),
            press("dial_2", "up"),
            touch("dial_3", "touch:tap", 50, 30),
            touch("dial_6", "touch:hold", 199, 99),
            touch("dial_6", "touch:swipe_left", 150, 50),
        ]
    );
    host.close(&dev.info().id).await.unwrap();
    assert_eq!(
        &sim.features.lock().unwrap().last().unwrap()[..2],
        &[0x03, 0x02]
    );
}

/// The driver plays an animation drawn once, frame by frame, until it is replaced, cleared
/// or the device is closed.
#[tokio::test(start_paused = true)]
async fn animations_play_until_replaced() {
    let (host, sim, dev) = open_xl().await;
    const RED: [u8; 3] = [255, 0, 0];
    const GREEN: [u8; 3] = [0, 255, 0];
    const BLUE: [u8; 3] = [0, 0, 255];
    const BLACK: [u8; 3] = [0, 0, 0];
    let draw = |image: Value| {
        let dev = dev.clone();
        async move {
            dev.invoke("control.draw", json!({"control": "1", "image": image}))
                .await
                .unwrap();
        }
    };
    let colors = || key_images(&sim, 0).iter().map(color).collect::<Vec<_>>();

    // 100, 200 and 300 ms: frames at 0, 100, 300, then the loop again at 600.
    let gif = gif_uri(&[(RED, 100), (GREEN, 200), (BLUE, 300)]);
    draw(json!(gif)).await;
    tokio::time::sleep(Duration::from_millis(650)).await;
    assert_eq!(colors(), [RED, GREEN, BLUE, RED]);

    // A still image replaces it: written once, nothing after.
    draw(json!(PNG_1X1)).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(colors().len(), 5);

    // Cleared with an empty image: black, and the animation stops.
    draw(json!(gif)).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(colors()[5..], [RED, GREEN]);
    draw(json!("")).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(colors()[5..], [RED, GREEN, BLACK]);

    // Faster than the XL's 10 fps: frames are merged to 100 ms.
    let fast = gif_uri(&[(RED, 20), (GREEN, 80), (BLUE, 100)]);
    draw(json!(fast)).await;
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert_eq!(colors()[8..], [RED, BLUE, RED]);

    // Closing the device stops it.
    host.close(&dev.info().id).await.unwrap();
    let n = colors().len();
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(colors().len(), n);
}

/// Several decks of different models at once.
struct ManyBackend(Vec<(u16, Arc<Sim>)>);

impl Backend for ManyBackend {
    fn enumerate(&self) -> io::Result<Vec<HidInfo>> {
        Ok(self
            .0
            .iter()
            .map(|(pid, _)| HidInfo {
                path: format!("sim/{pid:04x}"),
                vendor_id: 0x0fd9,
                product_id: *pid,
                serial: None,
                product: None,
                usage_page: 0x000c,
                usage: 1,
                interface: 0,
            })
            .collect())
    }

    fn open(&self, path: &str) -> io::Result<Box<dyn HidIo>> {
        let sim = self
            .0
            .iter()
            .find(|(pid, _)| format!("sim/{pid:04x}") == path);
        Ok(Box::new(SimIo(sim.expect("listed").1.clone())))
    }
}

/// Models other than the + family: the MK.2 (images turned 180°), the Mini (its own
/// protocol, BMP), the Neo (two buttons without a screen), the Pedal (no screens), a deck
/// nobody listed (from what it reports) and an Elgato device that is no deck.
#[tokio::test(flavor = "multi_thread")]
async fn other_models() {
    let sims: Vec<(u16, Arc<Sim>)> = [0x0080, 0x0063, 0x009a, 0x0086, 0x0fff, 0x0ffe]
        .into_iter()
        .map(|pid| (pid, Arc::new(Sim::default())))
        .collect();
    let sim = |pid: u16| sims.iter().find(|(p, _)| *p == pid).unwrap().1.clone();
    // 2 rows of 3 keys, 64 px.
    *sim(0x0fff).unit_info.lock().unwrap() = Some(vec![0x08, 2, 3, 64, 0, 64, 0]);
    let mut host = PluginHost::new();
    host.register(Arc::new(StreamDeckPlugin::with_backend(Arc::new(
        ManyBackend(sims.clone()),
    ))))
    .unwrap();
    let devices = host.discover().await;
    let mut models: Vec<&str> = devices.iter().map(|d| d.model.as_str()).collect();
    models.sort_unstable();
    assert_eq!(models, ["mini", "mk2", "neo", "pedal", "unknown-0fff"]);
    let open = |model: &'static str| {
        let id = devices
            .iter()
            .find(|d| d.model == model)
            .unwrap()
            .id
            .clone();
        let host = &host;
        async move { host.open(&id).await.unwrap() }
    };
    let red_left = {
        let img = RgbaImage::from_fn(8, 8, |x, _| Rgba([if x < 4 { 255 } else { 0 }, 0, 0, 255]));
        let mut png = Vec::new();
        img.write_to(&mut io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(png)
        )
    };
    let draw = json!({"control": "1", "image": red_left});

    // MK.2: 15 keys of 72 px; the image goes out as a JPEG turned 180°.
    let mk2 = open("mk2").await;
    let d = mk2.descriptor().await;
    assert_eq!(d.controls.len(), 15);
    assert_eq!(d.control("1").unwrap().screen_caps().unwrap().width, 72);
    mk2.invoke("control.draw", draw.clone()).await.unwrap();
    let shown = key_images(&sim(0x0080), 0).pop().unwrap();
    assert_eq!(shown.dimensions(), (72, 72));
    assert!(shown.get_pixel(60, 36)[0] > 200 && shown.get_pixel(10, 36)[0] < 60);

    // Mini: BMP pages with its own header, its own brightness report and key report.
    let mini = open("mini").await;
    let d = mini.descriptor().await;
    assert_eq!(d.controls.len(), 6);
    assert!(d.setting("display.sleep_minutes").is_none());
    mini.invoke("control.draw", draw.clone()).await.unwrap();
    let mut v = Values::new();
    v.insert("display.brightness".into(), json!(40));
    assert!(mini.apply(&v).await.unwrap().failed.is_empty());
    {
        let s = sim(0x0063);
        let writes = s.writes.lock().unwrap();
        let pages: Vec<&Vec<u8>> = writes.iter().filter(|r| r[..2] == [0x02, 0x01]).collect();
        assert!(pages.len() > 1 && pages.iter().all(|r| r[5] == 1 && r.len() == 1024));
        assert_eq!(&pages[0][16..18], b"BM");
        assert_eq!(pages.last().unwrap()[4], 1);
        let bmp: Vec<u8> = pages.iter().flat_map(|r| r[16..].to_vec()).collect();
        let shown = image::load_from_memory(&bmp).unwrap().to_rgb8();
        // 80 px, turned 90° clockwise: the red left half is at the top.
        assert_eq!(shown.dimensions(), (80, 80));
        assert!(shown.get_pixel(40, 10)[0] > 200 && shown.get_pixel(40, 70)[0] < 60);
        let features = s.features.lock().unwrap();
        assert!(
            features
                .iter()
                .any(|f| f[..6] == [0x05, 0x55, 0xaa, 0xd1, 0x01, 40])
        );
    }
    let mut events = host.subscribe();
    sim(0x0063)
        .input
        .lock()
        .unwrap()
        .push_back(vec![0x01, 0, 0, 1, 0, 0, 0]);
    // Neo: its two touch points follow the 8 keys in the key report.
    let neo = open("neo").await;
    let d = neo.descriptor().await;
    assert!(d.control("button_2").unwrap().screen_caps().is_none());
    assert!(d.control("8").unwrap().screen_caps().is_some());
    let mut report = vec![0x01, 0x00, 0x0a, 0x00];
    report.extend([0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
    sim(0x009a).input.lock().unwrap().push_back(report);
    let mut pressed = Vec::new();
    while pressed.len() < 2 {
        match tokio::time::timeout(Duration::from_secs(3), events.recv()).await {
            Ok(Ok(Event::Input {
                device, payload, ..
            })) => {
                let model = device.as_str().split(':').nth(1).unwrap_or_default();
                pressed.push((model.to_owned(), payload["control"].clone()));
            }
            Ok(Ok(_)) => {}
            other => panic!("no key event: {other:?}"),
        }
    }
    pressed.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        pressed,
        [
            ("mini".to_owned(), json!("3")),
            ("neo".to_owned(), json!("button_2"))
        ]
    );

    // Pedal: three keys, nothing to draw on or to set.
    let pedal = open("pedal").await;
    let d = pedal.descriptor().await;
    assert_eq!(d.controls.len(), 3);
    assert!(d.controls.iter().all(|c| c.screen_caps().is_none()));
    assert!(d.groups.is_empty() && d.action("control.draw").is_none());
    assert!(pedal.invoke("control.draw", draw.clone()).await.is_err());

    // Unknown deck: keys as it reports them; the user says how images are turned.
    let unknown = open("unknown-0fff").await;
    let d = unknown.descriptor().await;
    assert_eq!(d.controls.len(), 6);
    assert_eq!(d.control("6").unwrap().screen_caps().unwrap().width, 64);
    let mut v = Values::new();
    v.insert("display.rotation".into(), json!("180"));
    assert!(unknown.apply(&v).await.unwrap().failed.is_empty());
    unknown.invoke("control.draw", draw).await.unwrap();
    let shown = key_images(&sim(0x0fff), 0).pop().unwrap();
    assert!(shown.get_pixel(54, 32)[0] > 200 && shown.get_pixel(8, 32)[0] < 60);
}
