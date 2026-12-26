// SPDX-License-Identifier: MIT
//! `ogm-plugin.toml`, from which releases are made, says what the plugin says.

use std::path::Path;

use ogm_plugin_release::Project;

#[test]
fn the_release_file_matches_the_plugin() {
    let project = Project::load(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
    let manifest = {
        use ogm_plugin_sdk::Plugin;
        ogm_plugin_streamdeck::StreamDeckPlugin::default().manifest()
    };
    project.check(&manifest).unwrap();
}
