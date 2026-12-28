use asset_bridge::discover_textures;
use asset_bridge::library::{
    add_or_rescan_source, consolidate_collection_with_progress, is_pbr_map_filename, load_library,
    save_library, update_library_item, AssetKind, LibraryItem, LibrarySource, LibraryStore,
    SubstanceMetadata,
};
use asset_bridge::substance::{
    build_cooker_args, cook_and_render_substance_in_dir, find_substance_cli,
    map_rendered_pngs_to_pbr, parse_sbs_metadata, parse_sbs_xml_str, parse_sbsar_binary_fallback,
    parse_sbsar_info_output, parse_sbsar_metadata,
};
use asset_bridge::unreal_pack::{
    extract_uasset_preview_with_cap, parse_uproject_info, summarize_unreal_packs,
    MAX_UASSET_PREVIEW_SCAN_BYTES,
};
use asset_bridge::{default_type_map, normalize_path, PassConfig};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn make_temp_dir(label: &str) -> PathBuf {
    let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "ab_m3_{}_{}_{}",
        label,
        std::process::id(),
        seq
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn minimal_png_bytes(rgba: [u8; 4]) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(4, 4, image::Rgba(rgba))
        .write_to(&mut buf, image::ImageFormat::Png)
        .unwrap();
    buf.into_inner()
}

#[test]
fn test_sbs_xml_and_sbsar_metadata_parsing() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
    <package>
      <content>
        <graph>
          <identifier v="copper_weathered"/>
          <paraminputs>
            <paraminput><identifier v="$outputsize"/></paraminput>
            <paraminput><identifier v="roughness_scale"/></paraminput>
            <paraminput><identifier v="wear_amount"/></paraminput>
          </paraminputs>
          <graphOutputs>
            <graphoutput><identifier v="basecolor"/></graphoutput>
            <graphoutput><identifier v="normal"/></graphoutput>
            <graphoutput><identifier v="roughness"/></graphoutput>
            <graphoutput><identifier v="metallic"/></graphoutput>
            <graphoutput><identifier v="ambient_occlusion"/></graphoutput>
          </graphOutputs>
        </graph>
      </content>
    </package>"#;

    let meta = parse_sbs_xml_str(xml);
    assert_eq!(meta.graphs, vec!["copper_weathered"]);
    assert_eq!(
        meta.outputs,
        vec![
            "basecolor",
            "normal",
            "roughness",
            "metallic",
            "ambient_occlusion"
        ]
    );
    assert_eq!(meta.parameters, vec!["roughness_scale", "wear_amount"]);

    let info_stdout = "\
GRAPH-URL pkg://stone_moss
  INPUT $outputsize INTEGER2
  INPUT moss_amount FLOAT1
  INPUT stone_tint FLOAT3
  OUTPUT basecolor baseColor
  OUTPUT normal normal
  OUTPUT roughness roughness
";
    let sbsar_meta = parse_sbsar_info_output(info_stdout);
    assert_eq!(sbsar_meta.graphs, vec!["stone_moss"]);
    assert_eq!(sbsar_meta.parameters, vec!["moss_amount", "stone_tint"]);
    assert_eq!(sbsar_meta.outputs, vec!["basecolor", "normal", "roughness"]);

    let fake_sbsar = b"SBSAR\x00\x01pkg://desert_sand\x00basecolor\x00normal\x00roughness\x00";
    let fallback_meta = parse_sbsar_binary_fallback(fake_sbsar);
    assert_eq!(fallback_meta.graphs, vec!["desert_sand"]);
    assert!(fallback_meta.outputs.contains(&"basecolor".to_string()));
    assert!(fallback_meta.outputs.contains(&"normal".to_string()));
    assert!(fallback_meta.outputs.contains(&"roughness".to_string()));
}

#[test]
fn test_substance_cli_cook_and_render_with_includes() {
    let base = make_temp_dir("sbs_live");
    let fake_inc = base.join("packages");
    fs::create_dir_all(&fake_inc).unwrap();

    let args = build_cooker_args(
        &base.join("mat.sbs"),
        &base.join("out"),
        std::slice::from_ref(&fake_inc),
    );
    let args_str: Vec<String> = args
        .iter()
        .map(|a| a.to_string_lossy().to_string())
        .collect();
    assert!(args_str.contains(&"--includes".to_string()));
    assert!(args_str.contains(&fake_inc.to_string_lossy().to_string()));

    // Verify map_rendered_pngs_to_pbr picks BASE_COLOR as preview and maps all PBR passes
    let sample_pngs = vec![
        base.join("mat_normal.png"),
        base.join("mat_roughness.png"),
        base.join("mat_basecolor.png"),
        base.join("mat_metallic.png"),
        base.join("mat_height.png"),
        base.join("mat_ambient_occlusion.png"),
    ];
    let (mapped, prev) = map_rendered_pngs_to_pbr(&sample_pngs);
    assert_eq!(
        mapped.get("BASE_COLOR"),
        Some(&normalize_path(&base.join("mat_basecolor.png")))
    );
    assert!(mapped.contains_key("NORMAL"));
    assert!(mapped.contains_key("ROUGHNESS"));
    assert!(mapped.contains_key("METALLIC"));
    assert!(mapped.contains_key("HEIGHT"));
    assert!(mapped.contains_key("AMBIENT_OCLUSION"));
    assert_eq!(prev, Some(normalize_path(&base.join("mat_basecolor.png"))));

    // Live CLI test when Substance Designer is installed
    let sample_sbs = Path::new(
        r"C:\Program Files\Adobe\Adobe Substance 3D Designer\resources\packages\materials\pbr\bricks_001.sbs",
    );
    if let Some(cli) = find_substance_cli()
        && sample_sbs.is_file()
    {
        let temp_sbs = base.join("bricks_001.sbs");
        fs::copy(sample_sbs, &temp_sbs).unwrap();
        let parsed = parse_sbs_metadata(&temp_sbs).expect("bricks_001.sbs metadata");
        assert!(parsed.graphs.contains(&"bricks_001".to_string()));
        assert!(parsed.outputs.contains(&"basecolor".to_string()));

        let out_dir = base.join("sbs_out");
        let res = cook_and_render_substance_in_dir(&temp_sbs, &out_dir, &cli)
            .expect("live sbscooker + sbsrender failed");
        assert!(Path::new(&res.preview_image).is_file());
        assert!(res.cooked_sbsar.as_deref().map(|p| Path::new(p).is_file()).unwrap_or(false));
        assert!(res.texture_overrides.contains_key("BASE_COLOR"));
        assert!(res.texture_overrides.contains_key("NORMAL"));
        assert!(res.texture_overrides.contains_key("ROUGHNESS"));
        assert!(res.texture_overrides.contains_key("METALLIC"));
        assert!(res.texture_overrides.contains_key("HEIGHT"));
        assert!(res.texture_overrides.contains_key("AMBIENT_OCLUSION"));
        assert_eq!(res.metadata.rendered_maps, res.texture_overrides);

        // Also test live .sbsar metadata & rendering directly on cooked.sbsar
        let cooked_path = PathBuf::from(res.cooked_sbsar.as_ref().unwrap());
        let sbsar_meta = parse_sbsar_metadata(&cooked_path).expect("sbsrender info failed");
        assert!(sbsar_meta.graphs.contains(&"bricks_001".to_string()));
        assert!(sbsar_meta.outputs.contains(&"basecolor".to_string()));

        let out_dir_sbsar = base.join("sbsar_out");
        let sbsar_res = cook_and_render_substance_in_dir(&cooked_path, &out_dir_sbsar, &cli)
            .expect("direct .sbsar sbsrender failed");
        assert!(Path::new(&sbsar_res.preview_image).is_file());
        assert!(sbsar_res.texture_overrides.contains_key("BASE_COLOR"));
    }

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn test_unreal_pack_uproject_standalone_and_bounded_preview_scan() {
    let base = make_temp_dir("ue_pack");
    let assets = base.join("assets");

    // 1. Standard .uproject + Content/ pack with EngineAssociation and pack Preview.png
    let proj_dir = assets.join("MedievalVillage");
    let content_dir = proj_dir.join("Content").join("Meshes");
    fs::create_dir_all(&content_dir).unwrap();
    fs::write(
        proj_dir.join("MedievalVillage.uproject"),
        r#"{"FileVersion": 3, "EngineAssociation": "5.8", "Plugins": [{"Name": "NaniteTools", "Enabled": true}]}"#,
    )
    .unwrap();
    fs::write(proj_dir.join("Preview.png"), minimal_png_bytes([100, 120, 140, 255])).unwrap();
    fs::write(content_dir.join("SM_Well.uasset"), b"uasset-header").unwrap();
    fs::write(content_dir.join("Village_Map.umap"), b"umap-header").unwrap();

    let uproj_info = parse_uproject_info(&proj_dir.join("MedievalVillage.uproject")).unwrap();
    assert_eq!(uproj_info.engine_association.as_deref(), Some("5.8"));
    assert_eq!(uproj_info.plugins, vec!["NaniteTools"]);

    // 2. Standalone .uasset pack OUTSIDE Content/ and without .uproject
    let standalone_dir = assets.join("StandaloneProps").join("Meshes");
    fs::create_dir_all(&standalone_dir).unwrap();
    fs::write(
        assets.join("StandaloneProps").join("Preview.png"),
        minimal_png_bytes([200, 150, 80, 255]),
    )
    .unwrap();
    fs::write(standalone_dir.join("SM_Barrel.uasset"), b"standalone").unwrap();

    let lib_file = base.join("lib.json");
    let store = add_or_rescan_source(
        &lib_file,
        "UnrealCollection".to_string(),
        &assets,
        vec![],
        Path::new("material-types.yaml"),
    )
    .unwrap();

    let uassets: Vec<&LibraryItem> = store
        .items
        .iter()
        .filter(|i| i.kind == AssetKind::Uasset)
        .collect();
    assert_eq!(uassets.len(), 3);

    let well = uassets.iter().find(|i| i.name == "SM_Well").unwrap();
    assert_eq!(well.engine_version.as_deref(), Some("5.8"));
    assert_eq!(well.uasset_package.as_deref(), Some("/Game/Meshes/SM_Well"));
    assert!(well.tags.contains(&"ue-5.8".to_string()));
    assert!(well.tags.contains(&"pack-assets:2".to_string()));
    assert!(well.preview_image.as_deref().unwrap_or("").ends_with("Preview.png"));

    let barrel = uassets.iter().find(|i| i.name == "SM_Barrel").unwrap();
    assert_eq!(barrel.pack_name.as_deref(), Some("StandaloneProps"));
    assert_eq!(
        barrel.uasset_package.as_deref(),
        Some("/Game/Meshes/SM_Barrel")
    );
    assert!(barrel
        .preview_image
        .as_deref()
        .unwrap_or("")
        .ends_with("StandaloneProps/Preview.png"));

    let summaries = summarize_unreal_packs(&store.items);
    assert_eq!(summaries.len(), 2);

    // 3. Bounded preview scan test: >12 MiB sparse file with PNG within cap vs beyond cap
    let png_bytes = minimal_png_bytes([40, 200, 120, 255]);
    let near_uasset = base.join("NearLarge.uasset");
    {
        let mut f = File::create(&near_uasset).unwrap();
        f.write_all(b"UASSET_HDR").unwrap();
        f.write_all(&png_bytes).unwrap();
        f.seek(SeekFrom::Start(12 * 1024 * 1024)).unwrap();
        f.write_all(&[0u8]).unwrap();
    }
    let near_id = format!("test_near_{}", std::process::id());
    let near_prev = extract_uasset_preview_with_cap(
        &near_uasset,
        &base,
        None,
        &near_id,
        MAX_UASSET_PREVIEW_SCAN_BYTES,
    );
    assert!(near_prev.as_deref().map(|p| Path::new(p).is_file()).unwrap_or(false));
    if let Some(p) = near_prev {
        let _ = fs::remove_file(p);
    }

    let far_uasset = base.join("FarLarge.uasset");
    {
        let mut f = File::create(&far_uasset).unwrap();
        f.seek(SeekFrom::Start(MAX_UASSET_PREVIEW_SCAN_BYTES + 1024 * 1024)).unwrap();
        f.write_all(&png_bytes).unwrap();
    }
    let far_id = format!("test_far_{}", std::process::id());
    let far_prev = extract_uasset_preview_with_cap(
        &far_uasset,
        &base,
        None,
        &far_id,
        MAX_UASSET_PREVIEW_SCAN_BYTES,
    );
    assert!(far_prev.is_none());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn test_scanning_token_boundaries_and_alpha_discovery() {
    let cfg = default_type_map();
    let root = Path::new("E:/Assets");

    // False-positive substring regressions in infer_rich_category
    assert_ne!(
        asset_bridge::library::infer_rich_category(
            Path::new("E:/Assets/design/graphic_panel.fbx"),
            root,
            &AssetKind::Model,
            &cfg
        ),
        "decals"
    );
    assert_ne!(
        asset_bridge::library::infer_rich_category(
            Path::new("E:/Assets/surface/smooth_shader.fbx"),
            root,
            &AssetKind::Model,
            &cfg
        ),
        "skin"
    );
    assert_ne!(
        asset_bridge::library::infer_rich_category(
            Path::new("E:/Assets/parchment/scroll.fbx"),
            root,
            &AssetKind::Model,
            &cfg
        ),
        "architecture"
    );
    assert_ne!(
        asset_bridge::library::infer_rich_category(
            Path::new("E:/Assets/ornamental/trim.fbx"),
            root,
            &AssetKind::Model,
            &cfg
        ),
        "metal"
    );

    // True positives still match cleanly
    assert_eq!(
        asset_bridge::library::infer_rich_category(
            Path::new("E:/Assets/decals/street_sign.png"),
            root,
            &AssetKind::Model,
            &cfg
        ),
        "decals"
    );
    assert_eq!(
        asset_bridge::library::infer_rich_category(
            Path::new("E:/Assets/brushed_metal/panel.fbx"),
            root,
            &AssetKind::Model,
            &cfg
        ),
        "metal"
    );

    // False-positive substring regressions in is_pbr_map_filename
    assert!(!is_pbr_map_filename("assets/through_the_lens.png"));
    assert!(!is_pbr_map_filename("assets/display_stand.png"));
    assert!(!is_pbr_map_filename("assets/alphabet_chart.png"));
    assert!(is_pbr_map_filename("assets/wall_rough.png"));
    assert!(is_pbr_map_filename("assets/wall_base_color.png"));
    assert!(is_pbr_map_filename("assets/leaf_alpha.png"));

    // discover_textures single alpha pass detection
    let base = make_temp_dir("alpha_disc");
    let mat_dir = base.join("foliage_leaf");
    fs::create_dir_all(&mat_dir).unwrap();
    let mesh = mat_dir.join("leaf.fbx");
    fs::write(&mesh, b"fbx").unwrap();
    fs::write(
        mat_dir.join("leaf_basecolor.png"),
        minimal_png_bytes([60, 140, 50, 128]),
    )
    .unwrap();
    fs::write(
        mat_dir.join("leaf_roughness.png"),
        minimal_png_bytes([200, 200, 200, 255]),
    )
    .unwrap();
    let overrides = discover_textures(&mesh, &base);
    assert_eq!(
        overrides.get("BASE_COLOR").map(String::as_str),
        Some("foliage_leaf/leaf_basecolor.png")
    );
    assert_eq!(
        overrides.get("ALPHA").map(String::as_str),
        Some("foliage_leaf/leaf_basecolor.png")
    );
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn test_rescan_slash_normalization_user_locked_preservation_and_consolidate() {
    let base = make_temp_dir("rescan_consolidate");
    let assets = base.join("MyCollection");
    let seq_dir = assets.join("anim_smoke");
    fs::create_dir_all(&seq_dir).unwrap();
    for i in 1..=3 {
        fs::write(
            seq_dir.join(format!("smoke_{:04}.png", i)),
            minimal_png_bytes([50 * i as u8, 50, 50, 255]),
        )
        .unwrap();
    }
    let mat_dir = assets.join("stone_wall");
    fs::create_dir_all(&mat_dir).unwrap();
    fs::write(
        mat_dir.join("wall_basecolor.png"),
        minimal_png_bytes([128, 128, 128, 255]),
    )
    .unwrap();
    fs::write(
        mat_dir.join("wall_roughness.png"),
        minimal_png_bytes([120, 120, 120, 255]),
    )
    .unwrap();

    let lib_file = base.join("lib.json");
    let assets_with_slash = PathBuf::from(format!("{}/", assets.to_string_lossy()));
    let store1 = add_or_rescan_source(
        &lib_file,
        "MyCollection".to_string(),
        &assets_with_slash,
        vec![],
        Path::new("material-types.yaml"),
    )
    .unwrap();
    assert_eq!(store1.sources.len(), 1);
    let orig_source_id = store1.sources[0].id.clone();

    // Lock material item with custom preview, texture_overrides, and uniform_maps
    let mat_item = store1
        .items
        .iter()
        .find(|i| i.kind == AssetKind::Material)
        .unwrap()
        .clone();
    let mut custom_overrides = mat_item.texture_overrides.clone();
    custom_overrides.insert("EMISSION".to_string(), "stone_wall/wall_basecolor.png".to_string());
    let _ = update_library_item(
        &lib_file,
        &mat_item.id,
        vec!["locked-tag".to_string()],
        "stone".to_string(),
        Some(custom_overrides.clone()),
        Some(true),
    )
    .unwrap();
    let mut store_mod = load_library(&lib_file).unwrap();
    {
        let it = store_mod
            .items
            .iter_mut()
            .find(|i| i.id == mat_item.id)
            .unwrap();
        it.preview_image = Some("C:/custom_previews/wall.png".to_string());
        it.uniform_maps.insert("METALLIC".to_string(), 0.0);
        it.substance_metadata = Some(SubstanceMetadata {
            graphs: vec!["g".to_string()],
            ..Default::default()
        });
    }
    save_library(&lib_file, &store_mod).unwrap();

    // Rescan WITHOUT trailing slash -> must NOT create a duplicate source, and must preserve locked fields
    let store2 = add_or_rescan_source(
        &lib_file,
        "MyCollection".to_string(),
        &assets,
        vec![],
        Path::new("material-types.yaml"),
    )
    .unwrap();
    assert_eq!(store2.sources.len(), 1);
    assert_eq!(store2.sources[0].id, orig_source_id);

    let rescanned_mat = store2
        .items
        .iter()
        .find(|i| i.id == mat_item.id)
        .unwrap();
    assert!(rescanned_mat.user_locked);
    assert_eq!(
        rescanned_mat.preview_image.as_deref(),
        Some("C:/custom_previews/wall.png")
    );
    assert_eq!(rescanned_mat.texture_overrides, custom_overrides);
    assert_eq!(rescanned_mat.uniform_maps.get("METALLIC"), Some(&0.0));
    assert!(rescanned_mat.substance_metadata.is_some());

    // Consolidate self-nesting guard: dest inside src_path or equal to src_path must fail
    let nested_err = consolidate_collection_with_progress(
        &lib_file,
        &orig_source_id,
        &assets.join("sub"),
        false,
        |_, _, _| {},
    );
    assert!(nested_err.is_err());
    let equal_err = consolidate_collection_with_progress(
        &lib_file,
        &orig_source_id,
        &base,
        false,
        |_, _, _| {},
    );
    assert!(equal_err.is_err());

    // Valid consolidate to external dest_root updates source.id, item.source_id, and sequence_frames
    let dest_root = base.join("Consolidated");
    fs::create_dir_all(&dest_root).unwrap();
    let copied = consolidate_collection_with_progress(
        &lib_file,
        &orig_source_id,
        &dest_root,
        false,
        |_, _, _| {},
    )
    .unwrap();
    assert!(copied >= 5);

    let store3 = load_library(&lib_file).unwrap();
    let new_src = &store3.sources[0];
    let expected_new_root = normalize_path(&dest_root.join("MyCollection"));
    assert_eq!(new_src.path, expected_new_root);
    assert_ne!(new_src.id, orig_source_id);
    assert!(store3.items.iter().all(|i| i.source_id == new_src.id));

    let seq_item = store3
        .items
        .iter()
        .find(|i| i.kind == AssetKind::Sequence)
        .unwrap();
    assert_eq!(seq_item.sequence_frames.len(), 3);
    assert!(seq_item
        .sequence_frames
        .iter()
        .all(|f| f.starts_with(&expected_new_root)));

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn test_concurrent_save_library_atomic_and_clean() {
    let base = make_temp_dir("concurrent_save");
    let lib_file = base.join("concurrent_lib.json");

    let mut handles = Vec::new();
    for t in 0..8usize {
        let p = lib_file.clone();
        handles.push(std::thread::spawn(move || {
            for iter in 0..10usize {
                let store = LibraryStore {
                    sources: vec![LibrarySource {
                        id: format!("src_{t}"),
                        name: format!("Src {t}"),
                        path: format!("D:/Assets/{t}"),
                        tags: vec![],
                        item_count: 1,
                        last_scanned: format!("{iter}"),
                        online: false,
                    }],
                    items: vec![LibraryItem {
                        id: format!("item_{t}_{iter}"),
                        source_id: format!("src_{t}"),
                        name: format!("Item {t}"),
                        kind: AssetKind::Material,
                        root_path: format!("D:/Assets/{t}"),
                        mesh: "mat".to_string(),
                        relative_path: "mat".to_string(),
                        material_type: "stone".to_string(),
                        tags: vec![],
                        preview_image: None,
                        texture_overrides: HashMap::new(),
                        pass_config: PassConfig::default(),
                        favorite: false,
                        frame_count: None,
                        sequence_frames: vec![],
                        pack_name: None,
                        lod_variants: vec![],
                        uproject_path: None,
                        uasset_package: None,
                        format_ext: None,
                        resolution: None,
                        width: None,
                        height: None,
                        classification_confidence: None,
                        classification_source: None,
                        user_locked: false,
                        uniform_maps: HashMap::new(),
                        substance_metadata: None,
                        engine_version: None,
                        variation_group: None,
                        variation_count: None,
                        variations: vec![],
                    }],
                };
                save_library(&p, &store).unwrap();
            }
        }));
    }

    for h in handles {
        h.join().unwrap();
    }

    let loaded = load_library(&lib_file).unwrap();
    assert_eq!(loaded.sources.len(), 1);
    assert_eq!(loaded.items.len(), 1);

    let leftover_tmps: Vec<_> = fs::read_dir(&base)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("tmp"))
        .collect();
    assert!(leftover_tmps.is_empty());

    let _ = fs::remove_dir_all(&base);
}
