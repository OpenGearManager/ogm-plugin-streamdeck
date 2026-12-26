// SPDX-License-Identifier: MIT
//! Elgato Stream Decks: keys with displays and, by model, dials and a touch strip.
//!
//! Every model Elgato documents is in [`models::MODELS`]; a deck that is not is still
//! offered with its keys, from what it reports about itself.
//!
//! The driver only shows images and reports input, as controls (`ogm.controls`): each key
//! is a control `1`.. with `press` + `screen`, each dial a control `dial_1`.. with `turn` +
//! `press` + `touch` + `screen`, where `touch` and `screen` are the dial's segment of the
//! touch strip. Animated images are decoded and played here (SDK `screen`). What a control
//! shows and does is up to the actions router. Protocol notes:
//! `docs/protocols/elgato-streamdeck.md`.

pub mod image;
pub mod models;
pub mod protocol;

use std::collections::BTreeMap;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ogm_capabilities::controls::{ControlEvent, DRAW, DrawArgs, EVENT};
use ogm_capabilities::parts;
use ogm_hid::{HidInfo, HidIo};
use ogm_plugin_api::schema::{
    Action, Control, DeviceClass, Field, Group, Kind, ScreenCaps, Setting, Unit, gestures,
};
use ogm_plugin_api::{
    API_VERSION, ApplyFailure, ApplyReport, Connection, Device, DeviceContext, DeviceDescriptor,
    DeviceId, DeviceInfo, Platform, Plugin, PluginContext, PluginError, PluginManifest, Result,
    UsbId, Value, Values, async_trait,
};
use ogm_plugin_sdk::screen::{self, Animation, DecodeOptions, Player};
use serde_json::json;

use models::{Model, Protocol, Rotation};
use protocol::{ELGATO_VID, Input};

pub const PLUGIN_ID: &str = "streamdeck";

/// Where devices come from; replaced by a simulation in tests.
pub trait Backend: Send + Sync + 'static {
    fn enumerate(&self) -> io::Result<Vec<HidInfo>>;
    fn open(&self, path: &str) -> io::Result<Box<dyn HidIo>>;
}

pub struct HidBackend;

impl Backend for HidBackend {
    fn enumerate(&self) -> io::Result<Vec<HidInfo>> {
        ogm_hid::enumerate(Some(ELGATO_VID))
    }

    fn open(&self, path: &str) -> io::Result<Box<dyn HidIo>> {
        ogm_hid::open(path)
    }
}

/// What we know about an Elgato device we have no model for: `None` = not a deck.
type Unknown = BTreeMap<String, Option<Model>>;

pub struct StreamDeckPlugin {
    /// Unknown products by HID path, asked once.
    unknown: Arc<Mutex<Unknown>>,
    backend: Arc<dyn Backend>,
    found: Mutex<BTreeMap<DeviceId, (String, Model)>>,
}

impl StreamDeckPlugin {
    pub fn new() -> Self {
        Self::with_backend(Arc::new(HidBackend))
    }

    pub fn with_backend(backend: Arc<dyn Backend>) -> Self {
        Self {
            backend,
            unknown: Arc::default(),
            found: Mutex::new(BTreeMap::new()),
        }
    }
}

impl Default for StreamDeckPlugin {
    fn default() -> Self {
        Self::new()
    }
}

// The plugin library's entry point (docs/PLUGINS.md of ogm-sdk).
ogm_plugin_sdk::export_plugin!(StreamDeckPlugin);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What a screen of the deck is: a key (index) or the touch strip segment of a dial.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Screen {
    Key(u8),
    Segment(u8),
}

impl Screen {
    fn of(model: &Model, control: &str) -> Option<Screen> {
        // Exact ids only (`01` is not key `1`).
        if let Some(i) = Model::dial_index(control) {
            return (i < usize::from(model.dials) && Model::dial_id(i) == control)
                .then_some(Screen::Segment(i as u8));
        }
        Model::key_index(control)
            .filter(|i| {
                model.has_screens() && *i < model.key_count() && Model::key_id(*i) == control
            })
            .map(|i| Screen::Key(i as u8))
    }

    fn caps(self, model: &Model) -> ScreenCaps {
        let (w, h) = match self {
            Screen::Key(_) => (model.key_px, model.key_px),
            Screen::Segment(_) => (model.segment_width(), model.strip.1),
        };
        ScreenCaps::new(w, h).animated(model.max_fps)
    }

    /// The output reports that show `jpeg` (encoded at [`Screen::caps`] size) here.
    fn reports(self, model: &Model, jpeg: &[u8]) -> Vec<Vec<u8>> {
        match self {
            Screen::Key(i) if model.protocol == Protocol::Mini => {
                protocol::mini_key_image_reports(i, jpeg)
            }
            Screen::Key(i) => protocol::key_image_reports(i, jpeg),
            Screen::Segment(i) => {
                let w = model.segment_width();
                protocol::region_reports(
                    (u32::from(i) * w) as u16,
                    0,
                    w as u16,
                    model.strip.1 as u16,
                    jpeg,
                )
            }
        }
    }

    fn all(model: &Model) -> impl Iterator<Item = Screen> + '_ {
        let keys = if model.has_screens() {
            model.key_count()
        } else {
            0
        };
        (0..keys as u8)
            .map(Screen::Key)
            .chain((0..model.dials).map(Screen::Segment))
    }
}

/// The controls of one model: keys `1`.. (layout `keys`), then dials `dial_1`.. (also in
/// layout `keys`, under the keys).
pub fn controls(model: &Model) -> Vec<Control> {
    let keys = (0..model.key_count()).map(|i| {
        let id = Model::key_id(i);
        let c = Control::new(id.clone(), format!("Key {}", i + 1))
            .at("keys", id)
            .press();
        if model.has_screens() {
            c.screen(Screen::Key(i as u8).caps(model))
        } else {
            c
        }
    });
    let buttons = (0..usize::from(model.buttons)).map(|i| {
        let id = Model::button_id(i);
        Control::new(id.clone(), format!("Button {}", i + 1))
            .at("keys", id)
            .press()
    });
    let dials = (0..usize::from(model.dials)).map(|i| {
        let id = Model::dial_id(i);
        Control::new(id.clone(), format!("Dial {}", i + 1))
            .at("keys", id)
            .turn()
            .press()
            .touch(model.segment_width(), model.strip.1)
            .screen(Screen::Segment(i as u8).caps(model))
    });
    keys.chain(dials).chain(buttons).collect()
}

/// Descriptor of one model.
pub fn descriptor(model: &Model) -> DeviceDescriptor {
    let controls = controls(model);
    let (capability, events, mut actions) = parts::controls(&controls);
    let mut display = Group::new("display", "Display");
    let mut state = vec![Field::new("serial", "Serial number", Kind::string())];
    if model.has_screens() {
        actions.extend([
            Action::new("clear", "Clear all displays"),
            Action::new("show_logo", "Show the Elgato logo"),
        ]);
        display = display.setting(
            Setting::new(
                "brightness",
                "Brightness",
                Kind::int_with(0, 100, 5, Some(Unit::Percent)),
            )
            .default_value(70),
        );
        state.insert(0, Field::new("firmware", "Firmware", Kind::string()));
    }
    // The Mini family's sleep report is not documented well enough to send.
    if model.has_screens() && model.protocol == Protocol::Main {
        display = display.setting(
            Setting::new(
                "sleep_minutes",
                "Sleep after",
                Kind::int_with(0, 240, 1, Some(Unit::Custom("min".into()))),
            )
            .description("Turn the displays off after this many idle minutes; 0 = never")
            .default_value(0),
        );
    }
    if model.key == UNKNOWN_MODEL && model.has_screens() {
        display = display.setting(
            Setting::new("rotation", "Turn images", Kind::options(Rotation::OPTIONS))
                .description("This model is not known: choose the turn that shows images upright.")
                .default_value("0"),
        );
    }
    DeviceDescriptor {
        controls,
        class: DeviceClass::MacroPad,
        groups: if display.settings.is_empty() {
            vec![]
        } else {
            vec![display]
        },
        actions,
        events,
        state,
        layouts: vec![model.layout()],
        capabilities: vec![capability],
    }
}

const UNKNOWN_MODEL: &str = "unknown";

impl StreamDeckPlugin {
    /// The model of an Elgato HID device: from the table, or for a product we do not know,
    /// from what it reports (asked once per path). `None`: not a Stream Deck. Blocking.
    fn model_of(backend: &dyn Backend, unknown: &Mutex<Unknown>, info: &HidInfo) -> Option<Model> {
        if let Some(m) = models::model(info.product_id) {
            return Some(*m);
        }
        if let Some(known) = lock(unknown).get(&info.path) {
            return *known;
        }
        let model = backend.open(&info.path).ok().and_then(|io| {
            let mut buf = [0u8; protocol::FEATURE_REPORT_LEN];
            buf[0] = protocol::FEATURE_UNIT_INFO;
            let n = io.get_feature(&mut buf).ok()?;
            let (rows, cols, w, _) = protocol::unit_info(&buf[..n])?;
            Some(Model::unknown(info.product_id, rows, cols, w))
        });
        tracing::info!(product = %format!("{:04x}", info.product_id), ?model, "unknown Elgato device");
        lock(unknown).insert(info.path.clone(), model);
        model
    }
}

#[async_trait]
impl Plugin for StreamDeckPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PLUGIN_ID.into(),
            name: "Elgato Stream Deck".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            license: "MIT".into(),
            description: "Stream Decks (Classic, MK.2, XL, Mini, Neo, +, + XL, Pedal, Modules): \
                          key images, dials, touch strip, brightness"
                .into(),
            platforms: vec![Platform::Linux, Platform::Windows],
            usb_ids: vec![UsbId::vendor(ELGATO_VID)],
            api_version: API_VERSION,
            kinds: vec![ogm_plugin_api::PluginKind::Driver],
        }
    }

    async fn discover(&self, _ctx: &PluginContext) -> Result<Vec<DeviceInfo>> {
        let backend = self.backend.clone();
        let unknown = self.unknown.clone();
        let scan = move || -> io::Result<Vec<(HidInfo, Model)>> {
            // One entry per physical deck (Windows may list several collections).
            let mut seen: BTreeMap<(u16, String), (HidInfo, Model)> = BTreeMap::new();
            for i in backend.enumerate()? {
                if i.vendor_id != ELGATO_VID {
                    continue;
                }
                let key = (
                    i.product_id,
                    i.serial.clone().unwrap_or_else(|| i.path.clone()),
                );
                if seen.contains_key(&key) {
                    continue;
                }
                if let Some(model) = Self::model_of(backend.as_ref(), &unknown, &i) {
                    seen.insert(key, (i, model));
                }
            }
            Ok(seen.into_values().collect())
        };
        let decks = match tokio::task::spawn_blocking(scan).await {
            Ok(Ok(i)) => i,
            Ok(Err(e)) if e.kind() == io::ErrorKind::Unsupported => return Ok(vec![]),
            Ok(Err(e)) => return Err(e.into()),
            Err(e) => return Err(PluginError::Other(e.to_string())),
        };
        let mut found = lock(&self.found);
        found.clear();
        let mut per_model: BTreeMap<u16, usize> = BTreeMap::new();
        let mut out = Vec::new();
        for (i, model) in decks {
            let pid = i.product_id;
            let n = per_model.entry(pid).or_default();
            let instance = i
                .serial
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| n.to_string());
            *n += 1;
            // Unknown models differ by product id.
            let key = if model.key == UNKNOWN_MODEL {
                format!("{UNKNOWN_MODEL}-{pid:04x}")
            } else {
                model.key.to_owned()
            };
            let info = DeviceInfo {
                id: DeviceId::new(PLUGIN_ID, &key, &instance),
                plugin: PLUGIN_ID.into(),
                model: key,
                name: model.name.into(),
                vendor: "Elgato".into(),
                class: DeviceClass::MacroPad,
                serial: i.serial.clone().filter(|s| !s.is_empty()),
                connection: Connection::Usb {
                    vendor_id: ELGATO_VID,
                    product_id: pid,
                    path: Some(i.path.clone()),
                },
            };
            found.insert(info.id.clone(), (i.path.clone(), model));
            out.push(info);
        }
        Ok(out)
    }

    async fn open(&self, info: &DeviceInfo, ctx: DeviceContext) -> Result<Box<dyn Device>> {
        let (path, model) = lock(&self.found)
            .get(&info.id)
            .cloned()
            .ok_or_else(|| PluginError::NotFound(info.id.to_string()))?;
        let backend = self.backend.clone();
        let io: Arc<dyn HidIo> = tokio::task::spawn_blocking(move || backend.open(&path))
            .await
            .map_err(|e| PluginError::Other(e.to_string()))??
            .into();
        let deck = Arc::new(Deck {
            io,
            model,
            rotation: Mutex::new(model.rotation),
            values: Mutex::new(Values::new()),
            stop: AtomicBool::new(false),
            disconnected: AtomicBool::new(false),
        });
        let reader = deck.clone();
        std::thread::Builder::new()
            .name(format!("streamdeck-{}", model.key))
            .spawn(move || reader.read_loop(&ctx))?;
        let writer = deck.clone();
        let player = Player::blocking(move |_: &Screen, reports: &Vec<Vec<u8>>| {
            if let Err(e) = writer.write_all(reports) {
                tracing::debug!("stream deck frame not written: {e}");
            }
        });
        Ok(Box::new(StreamDeck {
            info: info.clone(),
            descriptor: descriptor(&model),
            deck,
            player,
        }))
    }
}

struct Deck {
    io: Arc<dyn HidIo>,
    model: Model,
    /// The model's, or for an unknown model what the user chose.
    rotation: Mutex<Rotation>,
    values: Mutex<Values>,
    stop: AtomicBool,
    disconnected: AtomicBool,
}

impl Deck {
    fn read_loop(&self, ctx: &DeviceContext) {
        // Buttons without a screen follow the keys in the key report.
        let key_count = self.model.key_count();
        let mut keys = vec![false; key_count + usize::from(self.model.buttons)];
        let key_id = |i: usize| {
            if i < key_count {
                Model::key_id(i)
            } else {
                Model::button_id(i - key_count)
            }
        };
        let mut dials = vec![false; usize::from(self.model.dials)];
        let mut buf = [0u8; protocol::INPUT_REPORT_LEN];
        let emit = |e: ControlEvent| ctx.emit_input(EVENT, e.to_value());
        while !self.stop.load(Ordering::Relaxed) {
            let n = match self.io.read(&mut buf, Duration::from_millis(100)) {
                Ok(0) => continue,
                Ok(n) => n,
                Err(e) => {
                    tracing::debug!("stream deck read failed: {e}");
                    self.disconnected.store(true, Ordering::Relaxed);
                    return;
                }
            };
            let input = match self.model.protocol {
                Protocol::Main => {
                    protocol::parse_input(&buf[..n], keys.len(), usize::from(self.model.dials))
                }
                Protocol::Mini => protocol::mini_parse_input(&buf[..n], keys.len()),
            };
            let Some(input) = input else {
                continue;
            };
            match input {
                Input::Keys(now) => {
                    for (i, (was, is)) in keys.iter_mut().zip(now).enumerate() {
                        if *was != is {
                            *was = is;
                            emit(ControlEvent::press(&key_id(i), is));
                        }
                    }
                }
                Input::DialPress(now) => {
                    for (i, (was, is)) in dials.iter_mut().zip(now).enumerate() {
                        if *was != is {
                            *was = is;
                            emit(ControlEvent::press(&Model::dial_id(i), is));
                        }
                    }
                }
                Input::DialTurn(steps) => {
                    for (i, d) in steps.into_iter().enumerate() {
                        if let Some(e) = ControlEvent::turn(&Model::dial_id(i), i32::from(d)) {
                            emit(e);
                        }
                    }
                }
                Input::Tap { x, y } => emit(self.touch(gestures::TOUCH_TAP, x, y)),
                Input::Press { x, y } => emit(self.touch(gestures::TOUCH_HOLD, x, y)),
                Input::Swipe { x, y, x2, .. } => {
                    let gesture = if x2 < x {
                        gestures::TOUCH_SWIPE_LEFT
                    } else {
                        gestures::TOUCH_SWIPE_RIGHT
                    };
                    emit(self.touch(gesture, x, y));
                }
            }
        }
    }

    /// A strip gesture at `x`, `y` (strip px) as a touch of the dial whose segment holds
    /// `x`, at `x`, `y` within that segment.
    fn touch(&self, gesture: &str, x: u16, y: u16) -> ControlEvent {
        let w = self.model.segment_width();
        let last = u32::from(self.model.dials.max(1)) - 1;
        let i = (u32::from(x) / w).min(last);
        let x = (u32::from(x) - i * w).min(w - 1);
        let y = u32::from(y).min(self.model.strip.1 - 1);
        ControlEvent::touch(&Model::dial_id(i as usize), gesture, x, y)
    }

    fn check(&self) -> Result<()> {
        if self.disconnected.load(Ordering::Relaxed) {
            Err(PluginError::Disconnected)
        } else {
            Ok(())
        }
    }

    fn write_all(&self, reports: &[Vec<u8>]) -> Result<()> {
        self.check()?;
        for r in reports {
            self.io.write(r)?;
        }
        Ok(())
    }

    /// `image` (a `data:` URI; `None`: black) as frames of reports for `screen`. CPU work.
    fn frames(&self, screen: Screen, image: Option<&str>) -> Result<Animation<Vec<Vec<u8>>>> {
        let model = &self.model;
        let caps = screen.caps(model);
        let (rotate, protocol) = (*lock(&self.rotation), model.protocol);
        Ok(match image {
            Some(uri) => screen::decode_data_uri(uri, &DecodeOptions::for_screen(&caps))?
                .map(|img| screen.reports(model, &image::encode_frame(img, rotate, protocol))),
            None => {
                let black = image::solid(caps.width, caps.height, [0, 0, 0], rotate, protocol);
                Animation::still(screen.reports(model, &black))
            }
        })
    }

    fn apply(&self, changes: &Values) -> ApplyReport {
        let mut report = ApplyReport::default();
        for (path, v) in changes {
            let mini = self.model.protocol == Protocol::Mini;
            let rotation = v.as_str().and_then(Rotation::parse);
            let res = match (path.as_str(), v.as_u64()) {
                ("display.brightness", Some(p)) if mini => self
                    .io
                    .send_feature(&protocol::mini_brightness(p.min(100) as u8)),
                ("display.brightness", Some(p)) => self
                    .io
                    .send_feature(&protocol::brightness(p.min(100) as u8)),
                // Used by what is drawn next.
                ("display.rotation", _) if rotation.is_some() => {
                    *lock(&self.rotation) = rotation.unwrap_or_default();
                    Ok(())
                }
                ("display.sleep_minutes", Some(m)) => self
                    .io
                    .send_feature(&protocol::sleep_after((m.min(240) * 60) as u32)),
                _ => Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "unknown setting",
                )),
            };
            match res {
                Ok(()) => {
                    lock(&self.values).insert(path.clone(), v.clone());
                    report.applied.push(path.clone());
                }
                Err(e) => report.failed.push(ApplyFailure {
                    path: path.clone(),
                    reason: e.to_string(),
                }),
            }
        }
        report
    }

    fn show_logo(&self) -> io::Result<()> {
        self.io.send_feature(&match self.model.protocol {
            Protocol::Main => protocol::show_logo(),
            Protocol::Mini => protocol::mini_show_logo(),
        })
    }

    fn feature_string(&self, id: u8, offset: usize) -> Option<String> {
        let mut buf = [0u8; protocol::FEATURE_REPORT_LEN];
        buf[0] = id;
        let n = self.io.get_feature(&mut buf).ok()?;
        Some(protocol::feature_string(&buf[..n], offset)).filter(|s| !s.is_empty())
    }
}

struct StreamDeck {
    info: DeviceInfo,
    descriptor: DeviceDescriptor,
    deck: Arc<Deck>,
    /// Plays what is drawn on every screen; all writes of images go through it.
    player: Player<Screen, Vec<Vec<u8>>>,
}

impl StreamDeck {
    /// Show `image` on `screen` (`None`: black), replacing what plays there.
    async fn draw(&self, screen: Screen, image: Option<String>) -> Result<()> {
        self.deck.check()?;
        let frames = blocking(&self.deck, move |d| d.frames(screen, image.as_deref())).await?;
        self.player.play(screen, frames).await;
        self.deck.check()
    }
}

async fn blocking<T: Send + 'static>(
    deck: &Arc<Deck>,
    f: impl FnOnce(&Deck) -> Result<T> + Send + 'static,
) -> Result<T> {
    let d = deck.clone();
    tokio::task::spawn_blocking(move || f(&d))
        .await
        .map_err(|e| PluginError::Other(e.to_string()))?
}

#[async_trait]
impl Device for StreamDeck {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn descriptor(&self) -> DeviceDescriptor {
        self.descriptor.clone()
    }

    async fn get(&self, paths: &[String]) -> Result<Values> {
        self.deck.check()?;
        let v = lock(&self.deck.values);
        Ok(if paths.is_empty() {
            v.clone()
        } else {
            paths
                .iter()
                .filter_map(|p| v.get(p).map(|x| (p.clone(), x.clone())))
                .collect()
        })
    }

    async fn apply(&self, changes: &Values) -> Result<ApplyReport> {
        let changes = changes.clone();
        blocking(&self.deck, move |d| {
            d.check()?;
            Ok(d.apply(&changes))
        })
        .await
    }

    async fn invoke(&self, action: &str, args: Value) -> Result<Value> {
        match action {
            DRAW => {
                let args: DrawArgs = serde_json::from_value(args)
                    .map_err(|e| PluginError::Other(format!("bad arguments: {e}")))?;
                let screen = Screen::of(&self.deck.model, &args.control).ok_or_else(|| {
                    PluginError::Other(format!("no screen on control `{}`", args.control))
                })?;
                let image = args.image().map(str::to_owned);
                self.draw(screen, image).await?;
            }
            "clear" => {
                let model = self.deck.model;
                for screen in Screen::all(&model) {
                    self.draw(screen, None).await?;
                }
            }
            "show_logo" => {
                // The logo covers every screen: nothing may keep playing over it.
                self.player.stop_all();
                blocking(&self.deck, |d| Ok(d.show_logo()?)).await?;
            }
            other => return Err(PluginError::UnknownAction(other.into())),
        }
        Ok(Value::Null)
    }

    async fn read_state(&self) -> Result<Values> {
        blocking(&self.deck, |d| {
            d.check()?;
            let mut s = Values::new();
            let (firmware, serial) = match d.model.protocol {
                Protocol::Main => (
                    (protocol::FEATURE_FIRMWARE, 6),
                    (protocol::FEATURE_SERIAL, 2),
                ),
                Protocol::Mini => (
                    (protocol::MINI_FEATURE_FIRMWARE, 5),
                    (protocol::MINI_FEATURE_SERIAL, 5),
                ),
            };
            if d.model.has_screens()
                && let Some(fw) = d.feature_string(firmware.0, firmware.1)
            {
                s.insert("firmware".into(), json!(fw));
            }
            if let Some(sn) = d.feature_string(serial.0, serial.1) {
                s.insert("serial".into(), json!(sn));
            }
            Ok(s)
        })
        .await
    }

    async fn close(&self) -> Result<()> {
        self.deck.stop.store(true, Ordering::Relaxed);
        self.player.stop_all();
        // Elgato recommends restoring the logo before letting go of the device.
        if self.deck.model.has_screens() {
            let _ = blocking(&self.deck, |d| Ok(d.show_logo()?)).await;
        }
        Ok(())
    }
}
