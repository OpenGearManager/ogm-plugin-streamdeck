# References

Every external project, spec or document consulted for this plugin is listed here.

Usage column:
- **dep**: used as a library dependency
- **code**: code ported or adapted (license must be compatible with the target crate)
- **facts**: read only for protocol facts / behavior; no code copied
- **idea**: design inspiration only

License status: ✅ verified from the repo's LICENSE file (commit noted) · ⚠ unverified (check before relying on it).

| Project | URL | License | Usage | Notes |
|---|---|---|---|---|
| elgato-streamdeck (Rust) | https://docs.rs/crate/elgato-streamdeck | MPL-2.0 ⚠ | dep candidate | Supports Plus; + XL support unconfirmed |
| @elgato-stream-deck/node | https://www.npmjs.com/package/@elgato-stream-deck/node | MIT ⚠ | facts | Maintained by Julusian, broad model support |
| streamdeck-go | https://pkg.go.dev/github.com/NJannasch/streamdeck-go | ⚠ unknown | facts | Lists Plus XL with PID 0x00c6 |
| Elgato Stream Deck HID docs | https://docs.elgato.com/streamdeck/hid/ | n/a (vendor docs) | facts | Report layouts, + XL key size 112 px and 90° CCW rotation, region writes |
| python-elgato-streamdeck | https://github.com/abcminiuser/python-elgato-streamdeck | MIT ✅ (`d48c65d`) | facts | PIDs, input parsing |
| node-elgato-stream-deck | https://github.com/Julusian/node-elgato-stream-deck | MIT ✅ (`628f9b4`) | facts | Image transforms, region header |
| rust-elgato-streamdeck | https://github.com/OpenActionAPI/rust-elgato-streamdeck | MPL-2.0 ✅ (`6377091`) | facts | Cross-check only |
