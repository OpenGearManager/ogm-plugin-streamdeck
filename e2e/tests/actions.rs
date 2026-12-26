// SPDX-License-Identifier: MIT
//! Built-in actions on the keys, dials and strip of a simulated Stream Deck + XL, through the real
//! core and router.

use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ogm_core::{Core, CoreOptions, CoreParts};
use ogm_hid::{HidInfo, HidIo};
use ogm_platform::Paths;
use ogm_plugin_actions::BuiltinActions;
use ogm_plugin_api::{DeviceId, PluginInit, Value, async_trait};
use ogm_plugin_dummy::DummyPlugin;
use ogm_plugin_host::PluginHost;
use ogm_plugin_sdk::screen::image;
use ogm_protocol::actions::ActionsDocument;
use ogm_protocol::api::Api;
use ogm_protocol::desktop::{Desktop, DesktopAction};
use ogm_protocol::extension::ExtensionInit;
use serde_json::json;

/// Nothing here may reach the desktop.
struct NoDesktop;

#[async_trait]
impl Desktop for NoDesktop {
    async fn perform(&self, action: DesktopAction) -> Result<(), String> {
        panic!("{action:?}");
    }
}

#[derive(Default)]
struct Deck {
    writes: Mutex<Vec<Vec<u8>>>,
    input: Mutex<VecDeque<Vec<u8>>>,
}

struct DeckIo(Arc<Deck>);

impl HidIo for DeckIo {
    fn write(&self, report: &[u8]) -> io::Result<()> {
        self.0.writes.lock().unwrap().push(report.to_vec());
        Ok(())
    }

    fn read(&self, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
        if let Some(r) = self.0.input.lock().unwrap().pop_front() {
            buf[..r.len()].copy_from_slice(&r);
            return Ok(r.len());
        }
        std::thread::sleep(timeout.min(Duration::from_millis(5)));
        Ok(0)
    }

    fn send_feature(&self, _: &[u8]) -> io::Result<()> {
        Ok(())
    }

    fn get_feature(&self, buf: &mut [u8]) -> io::Result<usize> {
        let s: &[u8] = match buf[0] {
            0x06 => b"\x06\x0cSIMXL0001",
            0x05 => b"\x05\x0c\x00\x00\x00\x001.00.006",
            _ => return Err(io::Error::other("unknown report")),
        };
        buf[..s.len()].copy_from_slice(s);
        Ok(32)
    }
}

struct DeckBackend(Arc<Deck>);

impl ogm_plugin_streamdeck::Backend for DeckBackend {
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

    fn open(&self, _: &str) -> io::Result<Box<dyn HidIo>> {
        Ok(Box::new(DeckIo(self.0.clone())))
    }
}

impl Deck {
    /// Key images written for key `index` (from 0), each reassembled from its reports.
    fn key_images(&self, index: u8) -> Vec<image::RgbImage> {
        let mut images = Vec::new();
        let mut jpeg = Vec::new();
        for r in self.writes.lock().unwrap().iter() {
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

    /// Headers (`x`, `width`, `height`) of the strip images written.
    fn strip_writes(&self) -> Vec<(u16, u16, u16)> {
        let le = |r: &[u8], i: usize| u16::from_le_bytes([r[i], r[i + 1]]);
        self.writes
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r[..2] == [0x02, 0x0c])
            .map(|r| (le(r, 2), le(r, 6), le(r, 8)))
            .collect()
    }
}

const DECK: &str = "streamdeck:plus-xl:SIMXL0001";

fn dev(i: u32) -> DeviceId {
    DeviceId::from_raw(format!("dummy:virtual:DUMMY{i:04}"))
}

fn paths(name: &str) -> Paths {
    let base = std::env::temp_dir().join(format!("ogm-actions-e2e-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let paths = Paths {
        config_dir: base.join("config"),
        data_dir: base.join("data"),
        runtime_dir: base.join("run"),
    };
    std::fs::create_dir_all(&paths.config_dir).unwrap();
    std::fs::write(
        paths.main_config(),
        format!(
            "[devices]\nmanaged = [\"{}\", \"{}\", \"{DECK}\"]\n",
            dev(0),
            dev(1)
        ),
    )
    .unwrap();
    paths
}

struct World {
    core: Arc<Core>,
    deck: Arc<Deck>,
    paths: Paths,
}

impl World {
    async fn start(name: &str) -> World {
        let paths = paths(name);
        let deck = Arc::new(Deck::default());
        let mut host = PluginHost::new();
        host.register(Arc::new(DummyPlugin::new(2))).unwrap();
        host.register(Arc::new(
            ogm_plugin_streamdeck::StreamDeckPlugin::with_backend(Arc::new(DeckBackend(
                deck.clone(),
            ))),
        ))
        .unwrap();
        let desktop: Arc<dyn Desktop> = Arc::new(NoDesktop);
        let provider = BuiltinActions::new(&ExtensionInit {
            init: PluginInit::default(),
            desktop: desktop.clone(),
        });
        let core = Core::with_parts(
            host,
            CoreOptions {
                paths: paths.clone(),
                mode: "test".into(),
            },
            CoreParts {
                providers: vec![Arc::new(provider)],
                desktop: Some(desktop),
                ..CoreParts::default()
            },
        );
        let warnings = core.start().await;
        assert!(warnings.is_empty(), "{warnings:?}");
        World { core, deck, paths }
    }

    async fn set(&self, doc: Value) {
        let doc: ActionsDocument = serde_json::from_value(doc).unwrap();
        self.core.actions_set(&doc).await.unwrap();
    }

    async fn stop(self) {
        let warnings = self.core.shutdown(Duration::from_secs(8)).await;
        assert!(warnings.is_empty(), "{warnings:?}");
        let _ = std::fs::remove_dir_all(self.paths.data_dir.parent().unwrap());
    }
}

async fn eventually<F: Future<Output = bool>>(what: &str, mut ok: impl FnMut() -> F) {
    // Generous: the first label drawn in a process scans the system's fonts (slow on a cold
    // Windows machine).
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    while !ok().await {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// The Stream Deck + XL through the core: a label drawn on a key arrives as the key's HID
/// image at 112×112, a dial turn switches pages, and a dial's screen is its strip segment.
#[tokio::test(flavor = "multi_thread")]
async fn stream_deck_keys_dials_and_strip() {
    let w = World::start("deck").await;
    let deck = DeviceId::from_raw(DECK);
    w.set(json!({
        "instances": [
            {"id": "one", "action": "actions/display", "settings": {"label": "1", "color": "#00ff00"}},
            {"id": "two", "action": "actions/display", "settings": {"label": "2", "color": "#0000ff"}},
            {"id": "pages", "action": "actions/page", "settings": {"label": "Pages"}},
        ],
        "links": [
            {"instance": "one", "port": "screen", "device": DECK, "control": "1", "part": "screen", "page": "A"},
            {"instance": "two", "port": "screen", "device": DECK, "control": "1", "part": "screen", "page": "B"},
            {"instance": "pages", "port": "next", "device": DECK, "control": "dial_2", "part": "turn", "gesture": "dial:right"},
            {"instance": "pages", "port": "previous", "device": DECK, "control": "dial_2", "part": "turn", "gesture": "dial:left"},
            {"instance": "pages", "port": "face", "device": DECK, "control": "dial_2", "part": "screen"},
        ],
        "pages": {DECK: {"pages": ["A", "B"], "current": "A"}},
    }))
    .await;
    let green = |img: &image::RgbImage| {
        let p = img.get_pixel(2, 2);
        p[1] > 200 && p[0] < 60 && p[2] < 60
    };
    eventually("key 1 drawn", || async {
        w.deck.key_images(0).last().is_some_and(green)
    })
    .await;
    for img in w.deck.key_images(0) {
        assert_eq!(img.dimensions(), (112, 112));
    }
    // The page action's face on dial 2's strip segment (x 200, 200 × 100).
    eventually("strip drawn", || async {
        w.deck.strip_writes().contains(&(200, 200, 100))
    })
    .await;

    // Dial 2 one step clockwise (input report: dial 2 turned +1).
    w.deck
        .input
        .lock()
        .unwrap()
        .push_back(vec![0x01, 0x03, 0x07, 0x00, 0x01, 0x00, 0x01, 0, 0, 0, 0]);
    eventually("page B", || async {
        w.core.actions_get().await.unwrap().current_page(&deck) == Some("B")
    })
    .await;
    eventually("key 1 shows page B", || async {
        let imgs = w.deck.key_images(0);
        imgs.last().is_some_and(|i| {
            let p = i.get_pixel(2, 2);
            p[2] > 200 && p[1] < 60
        })
    })
    .await;
    w.stop().await;
}
