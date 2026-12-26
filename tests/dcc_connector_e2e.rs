use asset_bridge::connectors::{
    clear_dcc_queue, connector_script_for_dcc, detect_dcc_paths, install_connector,
};
use asset_bridge::exporters::{generate_script_with_engine, sanitize_dcc_node_name};
use asset_bridge::{AssetStub, PassConfig};
use std::collections::HashMap;
use std::fs;
use std::sync::Mutex;

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct EnvGuard {
    saved_userprofile: Option<std::ffi::OsString>,
    saved_appdata: Option<std::ffi::OsString>,
    saved_home: Option<std::ffi::OsString>,
}

impl EnvGuard {
    fn set_temp(userprofile: &std::path::Path, appdata: &std::path::Path) -> Self {
        let saved_userprofile = std::env::var_os("USERPROFILE");
        let saved_appdata = std::env::var_os("APPDATA");
        let saved_home = std::env::var_os("HOME");
        // SAFETY: Serialized by `ENV_LOCK` across all tests in this integration test binary.
        unsafe {
            std::env::set_var("USERPROFILE", userprofile);
            std::env::set_var("APPDATA", appdata);
            std::env::set_var("HOME", userprofile);
        }
        Self {
            saved_userprofile,
            saved_appdata,
            saved_home,
        }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        // SAFETY: Serialized by `ENV_LOCK` and restoring original environment values.
        unsafe {
            match &self.saved_userprofile {
                Some(v) => std::env::set_var("USERPROFILE", v),
                None => std::env::remove_var("USERPROFILE"),
            }
            match &self.saved_appdata {
                Some(v) => std::env::set_var("APPDATA", v),
                None => std::env::remove_var("APPDATA"),
            }
            match &self.saved_home {
                Some(v) => std::env::set_var("HOME", v),
                None => std::env::remove_var("HOME"),
            }
        }
    }
}

fn pbr_stub_with_all_maps() -> AssetStub {
    let mut tex = HashMap::new();
    tex.insert("BASE_COLOR".to_string(), "tex/01_albedo.png".to_string());
    tex.insert("ROUGHNESS".to_string(), "tex/01_roughness.png".to_string());
    tex.insert("METALLIC".to_string(), "tex/01_metallic.png".to_string());
    tex.insert("NORMAL".to_string(), "tex/01_normal_dx.png".to_string());
    tex.insert("AMBIENT_OCLUSION".to_string(), "tex/01_ao.png".to_string());
    tex.insert("ALPHA".to_string(), "tex/01_albedo.png".to_string());

    let mut uniform = HashMap::new();
    uniform.insert("METALLIC".to_string(), 0.0);

    AssetStub {
        mesh: "props/01_cyber-crate.v2.fbx".to_string(),
        relative_path: "props/01_cyber-crate.v2.fbx".to_string(),
        material_type: "metal".to_string(),
        texture_overrides: tex,
        pass_config: PassConfig {
            object_id: 7,
            mat_id: 7,
            id_mask_name: "src1_01_cyber_crate_id".to_string(),
            aovs: vec!["BaseColor".to_string()],
        },
        base_color_has_alpha: true,
        uniform_maps: uniform,
        ..Default::default()
    }
}

#[test]
fn test_no_dead_misplaced_dcc_blocks_and_env_root_override() {
    let stub = pbr_stub_with_all_maps();
    let ue = generate_script_with_engine(&stub, "unreal", None, "standard");
    assert!(!ue.contains("import c4d"));
    assert!(ue.contains("os.environ.get(\"ASSET_BRIDGE_ROOT\", \".\")"));

    let bl = generate_script_with_engine(&stub, "blender", None, "standard");
    assert!(!bl.contains("import unreal"));
    assert!(!bl.contains("import c4d"));
    assert!(bl.contains("os.environ.get(\"ASSET_BRIDGE_ROOT\", \".\")"));

    for dcc in ["cinema4d", "maya", "houdini"] {
        let s = generate_script_with_engine(&stub, dcc, None, "standard");
        assert!(s.contains("os.environ.get(\"ASSET_BRIDGE_ROOT\", \".\")"));
    }
}

#[test]
fn test_substance_sbs_resolution_and_pbr_fallback_all_dccs() {
    let mut tex = HashMap::new();
    tex.insert(
        "BASE_COLOR".to_string(),
        "C:/Users/Test/.asset_bridge/sbs_cache/src_sub1/basecolor.png".to_string(),
    );
    tex.insert(
        "NORMAL".to_string(),
        "C:/Users/Test/.asset_bridge/sbs_cache/src_sub1/normal_dx.png".to_string(),
    );
    tex.insert(
        "ROUGHNESS".to_string(),
        "C:/Users/Test/.asset_bridge/sbs_cache/src_sub1/roughness.png".to_string(),
    );

    let stub = AssetStub {
        mesh: "materials/brick.sbs".to_string(),
        relative_path: "materials/brick.sbs".to_string(),
        material_type: "stone".to_string(),
        kind: Some("sbsar".to_string()),
        texture_overrides: tex,
        pass_config: PassConfig {
            object_id: 1,
            mat_id: 1,
            id_mask_name: "src_sub1_id".to_string(),
            aovs: vec![],
        },
        ..Default::default()
    };

    // Unreal / Blender / C4D: resolve sibling .sbsar + sbs_cache/<item_id>/cooked.sbsar + fallback to PBR graph
    for dcc in ["unreal", "blender", "cinema4d"] {
        let s = generate_script_with_engine(&stub, dcc, None, "standard");
        assert!(s.contains("src_sub1"), "{dcc} missing resolved sbs item_id");
        assert!(s.contains("cooked.sbsar"), "{dcc} missing cooked.sbsar lookup");
        assert!(
            s.contains("basecolor.png"),
            "{dcc} missing PBR texture_overrides fallback"
        );
    }

    // Maya / Houdini: fall back directly to PBR texture_overrides without mesh import
    let maya = generate_script_with_engine(&stub, "maya", None, "arnold");
    assert!(maya.contains("basecolor.png"));
    assert!(maya.contains("aiStandardSurface"));
    assert!(!maya.contains("cmds.file("));

    let hou = generate_script_with_engine(&stub, "houdini", None, "karma");
    assert!(hou.contains("basecolor.png"));
    assert!(hou.contains("mtlxstandard_surface"));
    assert!(!hou.contains("createNode('geo'"));
}

#[test]
fn test_unreal_master_material_orm_normal_intensity_and_uasset_fallback() {
    let mut tex = HashMap::new();
    tex.insert("BASE_COLOR".to_string(), "tex/bc.png".to_string());
    tex.insert("ORM".to_string(), "tex/orm.png".to_string());
    tex.insert("NORMAL".to_string(), "tex/nrm.png".to_string());
    let mut uniform = HashMap::new();
    uniform.insert("ROUGHNESS".to_string(), 0.42);
    uniform.insert("METALLIC".to_string(), 0.0);

    let stub = AssetStub {
        mesh: "01_crate.fbx".to_string(),
        relative_path: "01_crate.fbx".to_string(),
        material_type: "metal".to_string(),
        texture_overrides: tex,
        uniform_maps: uniform,
        ..Default::default()
    };

    let ue = generate_script_with_engine(&stub, "unreal", None, "standard");
    assert!(ue.contains("connect_material_expressions(orm_tex, \"G\", use_orm_r, \"True\")"));
    assert!(ue.contains("connect_material_expressions(orm_tex, \"B\", use_orm_m, \"True\")"));
    assert!(ue.contains("connect_material_expressions(orm_tex, \"R\", use_orm_ao, \"True\")"));
    assert!(ue.contains("Normal_Intensity"));
    assert!(ue.contains("connect_material_property(n_mul, \"\", unreal.MaterialProperty.MP_NORMAL)"));
    assert!(ue.contains("set_editor_property(\"parameter_name\""));
    assert!(ue.contains("set_material_instance_parent(mi, master_mat)"));
    assert!(ue.contains("set_material_instance_static_switch_parameter_value(mi, \"UseRoughnessMap\", False)"));
    assert!(ue.contains("set_material_instance_static_switch_parameter_value(mi, \"UseMetallicMap\", False)"));

    let uasset_stub = AssetStub {
        mesh: "Pack/Content/Props/SM_Barrel.uasset".to_string(),
        relative_path: "Pack/Content/Props/SM_Barrel.uasset".to_string(),
        kind: Some("uasset".to_string()),
        uasset_package: Some("/Game/Props/SM_Barrel".to_string()),
        uproject_path: None,
        ..Default::default()
    };
    let ue_uasset = generate_script_with_engine(&uasset_stub, "unreal", None, "standard");
    assert!(ue_uasset.contains("timeout=300"));
    assert!(ue_uasset.contains("capture_output=True"));
    assert!(ue_uasset.contains("shutil.copy2(src_uasset, dst_file)"));
}

#[test]
fn test_blender_ao_and_missing_basecolor_alpha_guard() {
    let stub = pbr_stub_with_all_maps();
    let bl = generate_script_with_engine(&stub, "blender", None, "standard");
    assert!(bl.contains("_mix_ao_into_base_color"));
    assert!(bl.contains("ShaderNodeMix"));
    assert!(bl.contains("if tex_BASE_COLOR is not None:"));

    // Alpha embedded flag WITHOUT BASE_COLOR must not emit unguarded tex_BASE_COLOR access
    let mut no_bc = HashMap::new();
    no_bc.insert("ALPHA".to_string(), "tex/mask.png".to_string());
    let stub_no_bc = AssetStub {
        mesh: "plane.fbx".to_string(),
        relative_path: "plane.fbx".to_string(),
        texture_overrides: no_bc,
        base_color_has_alpha: true,
        ..Default::default()
    };
    let bl_no_bc = generate_script_with_engine(&stub_no_bc, "blender", None, "standard");
    assert!(!bl_no_bc.contains("tex_BASE_COLOR.outputs['Alpha']"));
}

#[test]
fn test_c4d_maya_houdini_formats_and_sanitization() {
    let stub = pbr_stub_with_all_maps();

    // Cinema 4D Arnold + Standard + Redshift
    let arn = generate_script_with_engine(&stub, "cinema4d", None, "arnold");
    assert!(arn.contains("c4d.BaseMaterial(c4d.Mmaterial)"));
    assert!(!arn.contains("Mbasemat"));
    assert!(arn.contains("SetDefaultValue(0.0000)"));
    assert!(arn.contains("invert_y"));

    let std_c4d = generate_script_with_engine(&stub, "cinema4d", None, "standard");
    assert!(std_c4d.contains("REFLECTION_LAYER_FRESNEL_VALUE_STRENGTH"));
    assert!(std_c4d.contains("MATERIAL_NORMAL_REVERSEY"));

    // Houdini node sanitization + ORM + DX normal + VDB/IES
    let hou = generate_script_with_engine(&stub, "houdini", None, "karma");
    assert!(hou.contains("SAFE_STEM = \"_01_cyber_crate_v2\""));
    assert!(hou.contains("MAT_NAME = \"M__01_cyber_crate_v2\""));
    assert!(hou.contains("mtlxseparate4c"));
    assert!(hou.contains("mtlxsubtract"));
    assert!(hou.contains("mtlxcombine3"));

    // Maya node sanitization + DX normal + alpha guard
    let maya = generate_script_with_engine(&stub, "maya", None, "arnold");
    assert!(maya.contains("MAT_NAME = \"M__01_cyber_crate_v2\""));
    assert!(maya.contains("invertY"));
    assert!(maya.contains("if tex_BASE_COLOR is not None:"));

    // Volume & IES across DCCs
    let vdb = AssetStub {
        mesh: "fx/01_smoke.vdb".to_string(),
        relative_path: "fx/01_smoke.vdb".to_string(),
        kind: Some("volume".to_string()),
        ..Default::default()
    };
    assert!(generate_script_with_engine(&vdb, "houdini", None, "karma").contains("createNode('file', 'vdb_file')"));
    assert!(generate_script_with_engine(&vdb, "maya", None, "arnold").contains("aiVolume"));
    assert!(generate_script_with_engine(&vdb, "cinema4d", None, "redshift").contains("Orsvolume"));

    let ies = AssetStub {
        mesh: "lights/spot.ies".to_string(),
        relative_path: "lights/spot.ies".to_string(),
        kind: Some("lightprofile".to_string()),
        ..Default::default()
    };
    assert!(generate_script_with_engine(&ies, "houdini", None, "karma").contains("hlight::2.0"));
    assert!(generate_script_with_engine(&ies, "maya", None, "arnold").contains("aiPhotometricLight"));
    assert!(generate_script_with_engine(&ies, "cinema4d", None, "standard").contains("LIGHT_PHOTOMETRIC_FILE"));

    assert_eq!(sanitize_dcc_node_name("99-rock.v1"), "_99_rock_v1");
}

#[test]
fn test_detect_dcc_paths_filters_blender_non_numeric_and_sorts_c4d_by_year() {
    let _guard = ENV_LOCK.lock().unwrap();
    let base = std::env::temp_dir().join(format!("ab_detect_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);

    let fake_user = base.join("user");
    let fake_appdata = base.join("appdata");
    let blender_root = if cfg!(target_os = "windows") {
        fake_appdata.join("Blender Foundation").join("Blender")
    } else if cfg!(target_os = "macos") {
        fake_user
            .join("Library")
            .join("Application Support")
            .join("Blender")
    } else {
        fake_user.join(".config").join("blender")
    };
    fs::create_dir_all(blender_root.join("4.5")).unwrap();
    fs::create_dir_all(blender_root.join("5.2")).unwrap();
    fs::create_dir_all(blender_root.join("BLENDER_VERSION")).unwrap();

    let maxon_root = fake_appdata.join("Maxon");
    fs::create_dir_all(maxon_root.join("Maxon Cinema 4D 2027_C7F976AA")).unwrap();
    fs::create_dir_all(maxon_root.join("Maxon Cinema 4D 2027_C7F976AA_p")).unwrap();
    // Create 2026 AFTER 2027 so 2026 has a newer mtime!
    std::thread::sleep(std::time::Duration::from_millis(25));
    fs::create_dir_all(maxon_root.join("Maxon Cinema 4D 2026_1ABCDC12")).unwrap();

    fs::create_dir_all(fake_user.join("Documents").join("maya").join("2026")).unwrap();
    fs::create_dir_all(fake_user.join("Documents").join("houdini21.0")).unwrap();

    let _env = EnvGuard::set_temp(&fake_user, &fake_appdata);

    let infos = detect_dcc_paths();
    let bl = infos.iter().find(|i| i.dcc == "blender").unwrap();
    assert!(
        bl.detected_path
            .as_deref()
            .unwrap()
            .to_lowercase()
            .ends_with("blender/5.2/scripts/addons"),
        "expected Blender 5.2, got {:?}",
        bl.detected_path
    );

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        let c4d = infos.iter().find(|i| i.dcc == "cinema4d").unwrap();
        assert!(
            c4d.detected_path
                .as_deref()
                .unwrap()
                .contains("Maxon Cinema 4D 2027_C7F976AA/library/scripts"),
            "expected C4D 2027 GUI dir, got {:?}",
            c4d.detected_path
        );
    }

    // Also test connector script generation, install, and queue clearing in isolated dir
    for dcc in ["blender", "unreal", "cinema4d", "maya", "houdini"] {
        let script = connector_script_for_dcc(dcc).unwrap();
        assert!(!script.is_empty());
    }
    let bl_target = fake_appdata
        .join("Blender Foundation")
        .join("Blender")
        .join("5.2")
        .join("scripts")
        .join("addons");
    let res = install_connector("blender", &bl_target).unwrap();
    assert!(!res.fallback);
    assert!(bl_target.join("asset_bridge_connector.py").is_file());
    clear_dcc_queue("blender").unwrap();

    drop(_env);
    let _ = fs::remove_dir_all(&base);
}
