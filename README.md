# ogm-plugin-streamdeck

Elgato Stream Decks for [OpenGearManager](https://github.com/OpenGearManager/OpenGearManager) (OGM).

Classic, MK.2, XL, Mini, Neo, +, + XL, Pedal and Modules: keys, dials and touch strip as controls
for actions, with animated pictures; brightness. Not tried on hardware yet. Protocol notes:
[docs/protocols/elgato-streamdeck.md](docs/protocols/elgato-streamdeck.md).

## Install

Install it in OGM: "Get plugins" in the app, or `ogm plugin install streamdeck`. By hand, copy the library of a
[release](https://github.com/OpenGearManager/ogm-plugin-streamdeck/releases) into OGM's plugin folder
(`~/.local/share/ogm/plugins`, on Windows `%APPDATA%\ogm\data\plugins`) and restart the daemon. `ogm plugins` lists
what was loaded.

## Development

This repository follows [ogm-plugin-template](https://github.com/OpenGearManager/ogm-plugin-template),
which explains its files, CI and releases. How plugins work:
[ogm-sdk](https://github.com/OpenGearManager/ogm-sdk), docs/PLUGINS.md.

```sh
cargo test --workspace
cargo build --release
```

`e2e/` is a workspace of its own with the test that needs OGM's daemon and its actions:
`cargo test --manifest-path e2e/Cargo.toml`.

## License

MIT, see [LICENSE](LICENSE).
