use asset_bridge::exporters::generate_script_with_engine;
use asset_bridge::plugins::{
    PluginManifest, RegistryPluginEntry, render_plugin_exporter, validate_plugin_manifest,
};
use asset_bridge::AssetStub;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn sample_stub(kind: &str, ext: &str, name: &str) -> AssetStub {
    let mut texture_overrides = HashMap::new();
    texture_overrides.insert(
        "basecolor".to_string(),
        format!("C:/Assets/{}_basecolor.png", name),
    );
    texture_overrides.insert(
        "roughness".to_string(),
        format!("C:/Assets/{}_roughness.png", name),
    );
    texture_overrides.insert(
        "normal".to_string(),
        format!("C:/Assets/{}_normal.png", name),
    );
    AssetStub {
        mesh: format!("C:/Assets/{}.{}", name, ext),
        relative_path: format!("{}.{}", name, ext),
        material_type: "concrete".to_string(),
        texture_overrides,
        kind: Some(kind.to_string()),
        ..Default::default()
    }
}

#[test]
fn test_all_bundled_plugins_satisfy_v1_contract_and_registry() {
    let plugins_dir = repo_root().join("plugins");
    let registry_raw = fs::read_to_string(plugins_dir.join("registry.json")).unwrap();
    let registry: Vec<RegistryPluginEntry> = serde_json::from_str(&registry_raw).unwrap();

    let expected_bundled = [
        "3dsmax",
        "audio-player",
        "creator-formats-pack",
        "godot-4",
        "octane-standalone",
        "substance-painter",
        "unity-urp-hdrp",
        "video-player",
    ];

    for id in expected_bundled {
        let dir = plugins_dir.join(id);
        let manifest_raw = fs::read_to_string(dir.join("plugin.json"))
            .unwrap_or_else(|e| panic!("missing plugin.json for {}: {}", id, e));
        let manifest: PluginManifest = serde_json::from_str(&manifest_raw)
            .unwrap_or_else(|e| panic!("invalid JSON for {}: {}", id, e));
        assert_eq!(manifest.id, id);
        validate_plugin_manifest(&manifest, Some(&dir))
            .unwrap_or_else(|e| panic!("v1 contract failed for {}: {}", id, e));

        let reg_entry = registry
            .iter()
            .find(|r| r.id == id)
            .unwrap_or_else(|| panic!("missing registry.json entry for {}", id));
        assert!(
            reg_entry.download_url.contains("Medtahersebri/asset-bridge"),
            "registry URL for {} should point to Medtahersebri/asset-bridge",
            id
        );

        if let Some(dcc) = &manifest.dcc {
            let stub = sample_stub("material", "png", "concrete_wall");
            let textures = [
                ("basecolor", "C:/Assets/concrete_wall_basecolor.png"),
                ("roughness", "C:/Assets/concrete_wall_roughness.png"),
                ("normal", "C:/Assets/concrete_wall_normal.png"),
            ];
            let rendered = render_plugin_exporter(&dcc.id, &stub, &textures, "redshift")
                .unwrap_or_else(|| panic!("render_plugin_exporter returned None for {}", id));
            assert!(
                !rendered.trim().is_empty(),
                "rendered exporter for {} should not be empty",
                id
            );
            assert!(
                !rendered.contains("{{ASSET_NAME}}"),
                "unreplaced {{{{ASSET_NAME}}}} placeholder in {}",
                id
            );
        }
    }
}

#[test]
fn test_core_dcc_export_matrix_across_asset_kinds() {
    let dccs = ["unreal", "cinema4d", "blender", "maya", "houdini"];
    let cases = [
        ("brick_pbr", sample_stub("material", "png", "brick_pbr")),
        ("chair_mesh", sample_stub("model", "fbx", "chair_mesh")),
        ("env_prop", sample_stub("model", "usd", "env_prop")),
        ("studio_sky", sample_stub("hdri", "exr", "studio_sky")),
        ("cloud_plume", sample_stub("volume", "vdb", "cloud_plume")),
    ];

    for dcc in dccs {
        for (name, stub) in &cases {
            let script = generate_script_with_engine(stub, dcc, None, "redshift");
            assert!(
                !script.trim().is_empty(),
                "empty script for dcc={} name={}",
                dcc,
                name
            );
            assert!(
                script.contains(name)
                    || script.contains("brickpbr")
                    || script.contains("chairmesh")
                    || script.contains("envprop")
                    || script.contains("studiosk"),
                "script for dcc={} should reference asset {}",
                dcc,
                name
            );
        }
    }
}
