use crate::{detect_normal_format, AssetStub, MaterialTypeDef};
use std::path::Path;

fn has_embedded_basecolor_alpha(stub: &AssetStub) -> bool {
    stub.base_color_has_alpha
        || matches!(
            (stub.texture_overrides.get("BASE_COLOR"), stub.texture_overrides.get("ALPHA")),
            (Some(bc), Some(al)) if bc == al
        )
}

fn resolve_active_textures<'a>(
    stub: &'a AssetStub,
    mat_def: Option<&MaterialTypeDef>,
) -> Vec<(&'a str, &'a str)> {
    let mut pairs: Vec<(&str, &str)> = stub
        .texture_overrides
        .iter()
        .filter(|(key, _)| match mat_def {
            Some(def) => {
                def.inputs.contains_key(key.as_str())
                    || matches!(
                        key.as_str(),
                        "BASE_COLOR"
                            | "ROUGHNESS"
                            | "NORMAL"
                            | "METALLIC"
                            | "ORM"
                            | "AMBIENT_OCLUSION"
                            | "ALPHA"
                            | "EMISSION"
                            | "DISPLACEMENT"
                            | "HEIGHT"
                            | "SUBSURFACE_COLOR"
                            | "TRANSMISSION_WEIGHT"
                    )
            }
            None => true,
        })
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    pairs.sort_by_key(|(k, _)| match *k {
        "BASE_COLOR" => (0u8, *k),
        "ALPHA" => (1u8, *k),
        _ => (2u8, *k),
    });
    pairs
}

/// Sanitize a string into a valid DCC node identifier matching `[A-Za-z_][A-Za-z0-9_]*`.
pub fn sanitize_dcc_node_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c);
        } else {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_');
    let base = if trimmed.is_empty() { "asset" } else { trimmed };
    if base
        .chars()
        .next()
        .map(|c| c.is_ascii_digit())
        .unwrap_or(false)
    {
        format!("_{base}")
    } else {
        base.to_string()
    }
}

fn substance_item_id(stub: &AssetStub, asset_stem: &str) -> String {
    let raw = stub.pass_config.id_mask_name.trim();
    if let Some(stripped) = raw.strip_suffix("_id")
        && !stripped.is_empty()
    {
        return stripped.to_string();
    }
    if !raw.is_empty() {
        return raw.to_string();
    }
    sanitize_dcc_node_name(asset_stem)
}

pub fn generate_script_with_engine(
    stub: &AssetStub,
    target: &str,
    mat_def: Option<&MaterialTypeDef>,
    render_engine: &str,
) -> String {
    let mesh_rel = stub.mesh.replace('\\', "/");
    let mesh_file = mesh_rel.rsplit('/').next().unwrap_or("unknown");
    let asset_stem = Path::new(mesh_file)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "asset".to_string());
    let textures = resolve_active_textures(stub, mat_def);

    match target {
        "unreal" => emit_unreal_script(stub, &mesh_rel, &asset_stem, &textures),
        "cinema4d" => emit_c4d_script(stub, &mesh_rel, &asset_stem, &textures, render_engine),
        "blender" => emit_blender_script(stub, &mesh_rel, &asset_stem, &textures),
        "maya" => emit_maya_script(stub, &mesh_rel, &asset_stem, &textures, render_engine),
        "houdini" => emit_houdini_script(stub, &mesh_rel, &asset_stem, &textures, render_engine),
        _ => crate::plugins::render_plugin_exporter(target, stub, &textures, render_engine)
            .unwrap_or_else(|| format!("# Unknown target '{}' - no script generated\n", target)),
    }
}

fn py_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn emit_sbsar_resolver_py(sbs_item_id: &str) -> String {
    format!(
        r#"_ab_sbs_src = os.path.join(ASSET_ROOT, MESH_REL)
_ab_sbsar_path = None
if _ab_sbs_src.lower().endswith(".sbsar") and os.path.isfile(_ab_sbs_src):
    _ab_sbsar_path = _ab_sbs_src
elif _ab_sbs_src.lower().endswith(".sbs"):
    _ab_sib = os.path.splitext(_ab_sbs_src)[0] + ".sbsar"
    _ab_cached = os.path.join(os.path.expanduser("~"), ".asset_bridge", "sbs_cache", "{item_id}", "cooked.sbsar")
    if os.path.isfile(_ab_sib):
        _ab_sbsar_path = _ab_sib
    elif os.path.isfile(_ab_cached):
        _ab_sbsar_path = _ab_cached
"#,
        item_id = py_escape(sbs_item_id),
    )
}

fn emit_unreal_script(
    stub: &AssetStub,
    mesh_rel: &str,
    asset_stem: &str,
    textures: &[(&str, &str)],
) -> String {
    let ue_asset_name = sanitize_dcc_node_name(asset_stem);

    if stub.kind.as_deref() == Some("uasset")
        && let Some(pkg) = &stub.uasset_package
    {
        let uproj = stub.uproject_path.as_deref().unwrap_or("");
        return format!(
                r#"# Auto-generated Unreal Engine 1-Click .uasset Dependency Migration Script
import os
import shutil
import subprocess
import tempfile
import unreal

ASSET_ROOT = os.environ.get("ASSET_BRIDGE_ROOT", ".")
MESH_REL = "{mesh}"
SOURCE_UPROJECT = r"{uproj}"
UASSET_PKG = "{pkg}"
ASSET_NAME = "{asset}"

def _find_uproject():
    if SOURCE_UPROJECT and os.path.isfile(SOURCE_UPROJECT):
        return SOURCE_UPROJECT
    cur = os.path.dirname(os.path.abspath(os.path.join(ASSET_ROOT, MESH_REL)))
    root_abs = os.path.abspath(ASSET_ROOT)
    for _ in range(8):
        if os.path.isdir(cur):
            for entry in sorted(os.listdir(cur)):
                if entry.lower().endswith(".uproject"):
                    cand = os.path.join(cur, entry)
                    if os.path.isfile(cand):
                        return cand
        if os.path.normcase(cur) == os.path.normcase(root_abs):
            break
        parent = os.path.dirname(cur)
        if parent == cur:
            break
        cur = parent
    return ""

resolved_uproj = _find_uproject()
target_proj = unreal.Paths.get_project_file_path()
target_content_dir = unreal.Paths.convert_relative_path_to_full(unreal.Paths.project_content_dir())

if resolved_uproj and target_proj and os.path.normcase(os.path.abspath(target_proj)) == os.path.normcase(os.path.abspath(resolved_uproj)):
    asset = unreal.EditorAssetLibrary.load_asset(UASSET_PKG)
    if asset:
        unreal.EditorAssetLibrary.sync_browser_to_objects([UASSET_PKG])
        print(f"Asset Bridge: focused local asset {{UASSET_PKG}}")
elif resolved_uproj:
    import sys
    engine_dir = unreal.Paths.convert_relative_path_to_full(unreal.Paths.engine_dir())
    if sys.platform == "darwin":
        editor_cmd = os.path.join(engine_dir, "Binaries", "Mac", "UnrealEditor-Cmd")
    elif sys.platform.startswith("linux"):
        editor_cmd = os.path.join(engine_dir, "Binaries", "Linux", "UnrealEditor-Cmd")
    else:
        editor_cmd = os.path.join(engine_dir, "Binaries", "Win64", "UnrealEditor-Cmd.exe")
    safe_target_content_dir = target_content_dir.replace("\\", "/")
    migrate_py = f'''import unreal
opts = unreal.MigrationOptions()
opts.asset_conflict = unreal.AssetMigrationConflict.SKIP
opts.prompt = False
opts.ignore_dependencies = False
unreal.AssetToolsHelpers.get_asset_tools().migrate_packages(["{{UASSET_PKG}}"], "{{safe_target_content_dir}}", opts)
'''
    with tempfile.NamedTemporaryFile("w", suffix="_ab_migrate.py", delete=False, encoding="utf-8") as tf:
        tf.write(migrate_py)
        tmp_script = tf.name
    try:
        res = subprocess.run(
            [editor_cmd, resolved_uproj, "-run=pythonscript", f"-script={{tmp_script}}", "-nop4", "-nosplash", "-unattended", "-NullRHI"],
            check=True,
            capture_output=True,
            text=True,
            timeout=300,
        )
        if res.stdout:
            print(res.stdout[-500:])
    except subprocess.TimeoutExpired as exc:
        raise RuntimeError(f"Unreal migration timed out after 300s for {{UASSET_PKG}}: {{exc}}")
    except subprocess.CalledProcessError as exc:
        err_tail = (exc.stderr or exc.stdout or "")[-800:]
        raise RuntimeError(f"Unreal migration failed (code {{exc.returncode}}) for {{UASSET_PKG}}: {{err_tail}}")
    finally:
        try:
            os.remove(tmp_script)
        except OSError:
            pass
    unreal.AssetRegistryHelpers.get_asset_registry().scan_paths_synchronous(["/Game"], True)
    unreal.EditorAssetLibrary.sync_browser_to_objects([UASSET_PKG])
    print(f"Asset Bridge: migrated {{ASSET_NAME}} and all dependencies to {{target_content_dir}}")
else:
    src_uasset = os.path.join(ASSET_ROOT, MESH_REL)
    if not os.path.isfile(src_uasset):
        raise RuntimeError(f"Standalone .uasset file not found: {{src_uasset}}")
    pkg_rel = UASSET_PKG.lstrip("/")
    if pkg_rel.startswith("Game/"):
        pkg_rel = pkg_rel[5:]
    ext = os.path.splitext(src_uasset)[1] or ".uasset"
    dst_file = os.path.join(target_content_dir, pkg_rel + ext)
    os.makedirs(os.path.dirname(dst_file), exist_ok=True)
    shutil.copy2(src_uasset, dst_file)
    unreal.AssetRegistryHelpers.get_asset_registry().scan_paths_synchronous(["/Game"], True)
    unreal.EditorAssetLibrary.sync_browser_to_objects([UASSET_PKG])
    print(f"Asset Bridge: copied standalone Unreal asset {{src_uasset}} -> {{dst_file}}")
"#,
                mesh = py_escape(mesh_rel),
                uproj = py_escape(uproj),
                pkg = py_escape(pkg),
                asset = py_escape(&ue_asset_name),
            );
    }

    if stub.kind.as_deref() == Some("lightprofile") {
        return format!(
            r#"# Auto-generated Unreal Engine IES Light Profile import script
import os
import unreal

ASSET_ROOT = os.environ.get("ASSET_BRIDGE_ROOT", ".")
IES_FULL = os.path.join(ASSET_ROOT, "{mesh}")
DEST_PATH = "/Game/AssetBridge/IES"
ASSET_NAME = "{asset}"

task = unreal.AssetImportTask()
task.filename = IES_FULL
task.destination_path = DEST_PATH
task.destination_name = ASSET_NAME
task.automated = True
task.replace_existing = True
task.save = True
unreal.AssetToolsHelpers.get_asset_tools().import_asset_tasks([task])
if task.imported_object_paths:
    ies_asset = unreal.load_asset(task.imported_object_paths[0])
    try:
        light = unreal.EditorLevelLibrary.spawn_actor_from_class(unreal.PointLight, unreal.Vector(0, 0, 200))
        if light and ies_asset:
            light.set_actor_label(f"IES_{{ASSET_NAME}}")
            light.light_component.set_ies_texture(ies_asset)
            light.light_component.set_use_ies_brightness(True)
    except Exception as exc:
        print(f"Asset Bridge: imported IES asset {{task.imported_object_paths[0]}} (level spawn note: {{exc}})")
print(f"Asset Bridge: imported IES profile {{ASSET_NAME}}")
"#,
            mesh = py_escape(mesh_rel),
            asset = py_escape(&ue_asset_name),
        );
    }

    if stub.kind.as_deref() == Some("volume") {
        return format!(
            r#"# Auto-generated Unreal Engine OpenVDB Volume import script
import os
import unreal

ASSET_ROOT = os.environ.get("ASSET_BRIDGE_ROOT", ".")
VDB_FULL = os.path.join(ASSET_ROOT, "{mesh}")
DEST_PATH = "/Game/AssetBridge/Volumes"
ASSET_NAME = "{asset}"

if os.path.isfile(VDB_FULL):
    try:
        task = unreal.AssetImportTask()
        task.filename = VDB_FULL
        task.destination_path = DEST_PATH
        task.destination_name = ASSET_NAME
        task.automated = True
        task.replace_existing = True
        task.save = True
        unreal.AssetToolsHelpers.get_asset_tools().import_asset_tasks([task])
        print(f"Asset Bridge: imported VDB volume {{VDB_FULL}} -> {{DEST_PATH}}")
    except Exception as exc:
        print(f"Asset Bridge VDB note: {{exc}}")
"#,
            mesh = py_escape(mesh_rel),
            asset = py_escape(&ue_asset_name),
        );
    }

    if stub.kind.as_deref() == Some("hdri") {
        return format!(
            r#"# Auto-generated Unreal Engine HDRI Environment Texture import script
import os
import unreal

ASSET_ROOT = os.environ.get("ASSET_BRIDGE_ROOT", ".")
HDR_FULL = os.path.join(ASSET_ROOT, "{mesh}")
DEST_PATH = "/Game/AssetBridge/HDRI"
ASSET_NAME = "{asset}"

if os.path.isfile(HDR_FULL):
    task = unreal.AssetImportTask()
    task.filename = HDR_FULL
    task.destination_path = DEST_PATH
    task.destination_name = ASSET_NAME
    task.automated = True
    task.replace_existing = True
    task.save = True
    unreal.AssetToolsHelpers.get_asset_tools().import_asset_tasks([task])
    if task.imported_object_paths:
        tex_obj = unreal.load_asset(task.imported_object_paths[0])
        if tex_obj is not None:
            tex_obj.set_editor_property("srgb", False)
            tex_obj.set_editor_property("compression_settings", unreal.TextureCompressionSettings.TC_HDR)
            tex_obj.modify()
            unreal.EditorAssetLibrary.save_loaded_asset(tex_obj)
    print(f"Asset Bridge: imported HDRI {{HDR_FULL}} -> {{DEST_PATH}}")
"#,
            mesh = py_escape(mesh_rel),
            asset = py_escape(&ue_asset_name),
        );
    }

    let is_sbsar = stub.kind.as_deref() == Some("sbsar");
    let has_pbr_textures = !textures.is_empty();
    let is_glass = stub.material_type == "glass";
    let embedded_alpha = has_embedded_basecolor_alpha(stub);
    let has_alpha = embedded_alpha || stub.texture_overrides.contains_key("ALPHA");
    let master_mode = if is_glass {
        "glass"
    } else if has_alpha {
        "masked"
    } else {
        "opaque"
    };
    let master_name = match master_mode {
        "glass" => "M_AB_Master_Glass",
        "masked" => "M_AB_Master_Masked",
        _ => "M_AB_Master_Opaque",
    };

    let mut s = String::new();
    s.push_str("# Auto-generated Unreal Engine Master Material + Configurable Instance script\n");
    s.push_str("# Creates /Game/AssetBridge/MasterMaterials/* on first import, then creates a MaterialInstanceConstant\n\n");
    s.push_str("import os\nimport unreal\n\n");
    s.push_str("ASSET_ROOT = os.environ.get(\"ASSET_BRIDGE_ROOT\", \".\")\n");
    s.push_str(&format!("MESH_REL = \"{}\"\n", py_escape(mesh_rel)));
    s.push_str(&format!("ASSET_NAME = \"{}\"\n", py_escape(&ue_asset_name)));
    s.push_str(&format!("MAT_TYPE = \"{}\"\n", py_escape(&stub.material_type)));
    s.push_str("DEST_PATH = f\"/Game/AssetBridge/{ASSET_NAME}\"\n");
    s.push_str("MASTER_DIR = \"/Game/AssetBridge/MasterMaterials\"\n");
    s.push_str(&format!("MASTER_NAME = \"{}\"\n", master_name));
    s.push_str("MI_NAME = f\"MI_{ASSET_NAME}\"\n\n");

    s.push_str("asset_tools = unreal.AssetToolsHelpers.get_asset_tools()\n");
    s.push_str("mel = unreal.MaterialEditingLibrary\n\n");

    if is_sbsar {
        let item_id = substance_item_id(stub, asset_stem);
        s.push_str(&emit_sbsar_resolver_py(&item_id));
        s.push_str("_ab_sbs_imported = False\n");
        s.push_str("_ab_has_ue_substance = any(hasattr(unreal, cls) for cls in (\"SubstanceFactory\", \"SubstanceGraphInstance\", \"SubstanceInstanceFactory\"))\n");
        s.push_str("if _ab_sbsar_path and _ab_has_ue_substance:\n");
        s.push_str("    sbs_task = unreal.AssetImportTask()\n");
        s.push_str("    sbs_task.filename = _ab_sbsar_path\n");
        s.push_str("    sbs_task.destination_path = f\"/Game/AssetBridge/Substance/{ASSET_NAME}\"\n");
        s.push_str("    sbs_task.destination_name = ASSET_NAME\n");
        s.push_str("    sbs_task.automated = True\n");
        s.push_str("    sbs_task.replace_existing = True\n");
        s.push_str("    sbs_task.save = True\n");
        s.push_str("    asset_tools.import_asset_tasks([sbs_task])\n");
        s.push_str("    if sbs_task.imported_object_paths:\n");
        s.push_str("        _ab_sbs_imported = True\n");
        s.push_str("        print(f\"Asset Bridge: imported Substance {_ab_sbsar_path} -> {sbs_task.destination_path}\")\n");
        if !has_pbr_textures {
            s.push_str("if not _ab_sbs_imported:\n");
            s.push_str("    print(\"Asset Bridge: .sbsar import requires Substance 3D plugin or pre-rendered PBR maps (texture_overrides).\")\n");
            return s;
        }
        s.push('\n');
    }

    s.push_str("def _build_pbr_asset():\n");
    s.push_str("    def ensure_master_material(master_name, mode=\"opaque\"):\n");
    s.push_str("        master_path = f\"{MASTER_DIR}/{master_name}\"\n");
    s.push_str("        if unreal.EditorAssetLibrary.does_asset_exist(master_path):\n");
    s.push_str("            return unreal.load_asset(master_path)\n");
    s.push_str("        mat = asset_tools.create_asset(master_name, MASTER_DIR, unreal.Material, unreal.MaterialFactoryNew())\n");
    s.push_str("        if mode == \"glass\":\n");
    s.push_str("            mat.set_editor_property(\"blend_mode\", unreal.BlendMode.BLEND_TRANSLUCENT)\n");
    s.push_str("            mat.set_editor_property(\"shading_model\", unreal.MaterialShadingModel.MSM_DEFAULT_LIT)\n");
    s.push_str("        elif mode == \"masked\":\n");
    s.push_str("            mat.set_editor_property(\"blend_mode\", unreal.BlendMode.BLEND_MASKED)\n");
    s.push_str("            mat.set_editor_property(\"opacity_mask_clip_value\", 0.333)\n");
    s.push_str("        # UV Tiling & Offset network\n");
    s.push_str("        uv_coord = mel.create_material_expression(mat, unreal.MaterialExpressionTextureCoordinate, -1200, 0)\n");
    s.push_str("        tile_u = mel.create_material_expression(mat, unreal.MaterialExpressionScalarParameter, -1200, 140)\n");
    s.push_str("        tile_u.set_editor_property(\"parameter_name\", \"UV_Tile_U\")\n");
    s.push_str("        tile_u.set_editor_property(\"default_value\", 1.0)\n");
    s.push_str("        tile_v = mel.create_material_expression(mat, unreal.MaterialExpressionScalarParameter, -1200, 220)\n");
    s.push_str("        tile_v.set_editor_property(\"parameter_name\", \"UV_Tile_V\")\n");
    s.push_str("        tile_v.set_editor_property(\"default_value\", 1.0)\n");
    s.push_str("        tile_vec = mel.create_material_expression(mat, unreal.MaterialExpressionAppendVector, -1000, 160)\n");
    s.push_str("        mel.connect_material_expressions(tile_u, \"\", tile_vec, \"A\")\n");
    s.push_str("        mel.connect_material_expressions(tile_v, \"\", tile_vec, \"B\")\n");
    s.push_str("        uv_mul = mel.create_material_expression(mat, unreal.MaterialExpressionMultiply, -820, 40)\n");
    s.push_str("        mel.connect_material_expressions(uv_coord, \"\", uv_mul, \"A\")\n");
    s.push_str("        mel.connect_material_expressions(tile_vec, \"\", uv_mul, \"B\")\n\n");

    s.push_str("        def add_switched_tex(param_name, switch_name, fallback_expr, y_pos, sampler_type=unreal.MaterialSamplerType.SAMPLERTYPE_COLOR):\n");
    s.push_str("            tex = mel.create_material_expression(mat, unreal.MaterialExpressionTextureSampleParameter2D, -560, y_pos)\n");
    s.push_str("            tex.set_editor_property(\"parameter_name\", param_name)\n");
    s.push_str("            tex.set_editor_property(\"sampler_type\", sampler_type)\n");
    s.push_str("            mel.connect_material_expressions(uv_mul, \"\", tex, \"UVs\")\n");
    s.push_str("            sw = mel.create_material_expression(mat, unreal.MaterialExpressionStaticSwitchParameter, -300, y_pos)\n");
    s.push_str("            sw.set_editor_property(\"parameter_name\", switch_name)\n");
    s.push_str("            sw.set_editor_property(\"default_value\", False)\n");
    s.push_str("            mel.connect_material_expressions(tex, \"RGB\", sw, \"True\")\n");
    s.push_str("            mel.connect_material_expressions(fallback_expr, \"\", sw, \"False\")\n");
    s.push_str("            return sw\n\n");

    s.push_str("        # Base Color + Tint (+ Alpha output for BaseColor-packed opacity)\n");
    s.push_str("        tint = mel.create_material_expression(mat, unreal.MaterialExpressionVectorParameter, -560, -240)\n");
    s.push_str("        tint.set_editor_property(\"parameter_name\", \"BaseColor_Tint\")\n");
    s.push_str("        tint.set_editor_property(\"default_value\", unreal.LinearColor(1.0, 1.0, 1.0, 1.0))\n");
    s.push_str("        bc_tex = mel.create_material_expression(mat, unreal.MaterialExpressionTextureSampleParameter2D, -560, -120)\n");
    s.push_str("        bc_tex.set_editor_property(\"parameter_name\", \"BaseColorMap\")\n");
    s.push_str("        bc_tex.set_editor_property(\"sampler_type\", unreal.MaterialSamplerType.SAMPLERTYPE_COLOR)\n");
    s.push_str("        mel.connect_material_expressions(uv_mul, \"\", bc_tex, \"UVs\")\n");
    s.push_str("        bc_sw = mel.create_material_expression(mat, unreal.MaterialExpressionStaticSwitchParameter, -300, -120)\n");
    s.push_str("        bc_sw.set_editor_property(\"parameter_name\", \"UseBaseColorMap\")\n");
    s.push_str("        bc_sw.set_editor_property(\"default_value\", False)\n");
    s.push_str("        mel.connect_material_expressions(bc_tex, \"RGB\", bc_sw, \"True\")\n");
    s.push_str("        mel.connect_material_expressions(tint, \"\", bc_sw, \"False\")\n");
    s.push_str("        bc_mul = mel.create_material_expression(mat, unreal.MaterialExpressionMultiply, -120, -140)\n");
    s.push_str("        mel.connect_material_expressions(bc_sw, \"\", bc_mul, \"A\")\n");
    s.push_str("        mel.connect_material_expressions(tint, \"\", bc_mul, \"B\")\n");
    s.push_str("        mel.connect_material_property(bc_mul, \"\", unreal.MaterialProperty.MP_BASE_COLOR)\n\n");

    s.push_str("        # Channel-Packed ORM (R=AO, G=Roughness, B=Metallic)\n");
    s.push_str("        orm_tex = mel.create_material_expression(mat, unreal.MaterialExpressionTextureSampleParameter2D, -820, 1280)\n");
    s.push_str("        orm_tex.set_editor_property(\"parameter_name\", \"ORMMap\")\n");
    s.push_str("        orm_tex.set_editor_property(\"sampler_type\", unreal.MaterialSamplerType.SAMPLERTYPE_LINEAR_COLOR)\n");
    s.push_str("        mel.connect_material_expressions(uv_mul, \"\", orm_tex, \"UVs\")\n\n");

    s.push_str("        # Roughness + Min/Max Remap + ORM.G\n");
    s.push_str("        r_def = mel.create_material_expression(mat, unreal.MaterialExpressionScalarParameter, -560, 120)\n");
    s.push_str("        r_def.set_editor_property(\"parameter_name\", \"Roughness_Default\")\n");
    s.push_str("        r_def.set_editor_property(\"default_value\", 0.5)\n");
    s.push_str("        r_sw = add_switched_tex(\"RoughnessMap\", \"UseRoughnessMap\", r_def, 200, unreal.MaterialSamplerType.SAMPLERTYPE_LINEAR_COLOR)\n");
    s.push_str("        use_orm_r = mel.create_material_expression(mat, unreal.MaterialExpressionStaticSwitchParameter, -200, 200)\n");
    s.push_str("        use_orm_r.set_editor_property(\"parameter_name\", \"UseORM\")\n");
    s.push_str("        use_orm_r.set_editor_property(\"default_value\", False)\n");
    s.push_str("        mel.connect_material_expressions(orm_tex, \"G\", use_orm_r, \"True\")\n");
    s.push_str("        mel.connect_material_expressions(r_sw, \"\", use_orm_r, \"False\")\n");
    s.push_str("        r_min = mel.create_material_expression(mat, unreal.MaterialExpressionScalarParameter, -300, 320)\n");
    s.push_str("        r_min.set_editor_property(\"parameter_name\", \"Roughness_Min\")\n");
    s.push_str("        r_min.set_editor_property(\"default_value\", 0.0)\n");
    s.push_str("        r_max = mel.create_material_expression(mat, unreal.MaterialExpressionScalarParameter, -300, 400)\n");
    s.push_str("        r_max.set_editor_property(\"parameter_name\", \"Roughness_Max\")\n");
    s.push_str("        r_max.set_editor_property(\"default_value\", 1.0)\n");
    s.push_str("        r_lerp = mel.create_material_expression(mat, unreal.MaterialExpressionLinearInterpolate, -80, 220)\n");
    s.push_str("        mel.connect_material_expressions(r_min, \"\", r_lerp, \"A\")\n");
    s.push_str("        mel.connect_material_expressions(r_max, \"\", r_lerp, \"B\")\n");
    s.push_str("        mel.connect_material_expressions(use_orm_r, \"\", r_lerp, \"Alpha\")\n");
    s.push_str("        mel.connect_material_property(r_lerp, \"\", unreal.MaterialProperty.MP_ROUGHNESS)\n\n");

    s.push_str("        # Metallic + Multiplier + ORM.B\n");
    s.push_str("        m_def = mel.create_material_expression(mat, unreal.MaterialExpressionScalarParameter, -560, 480)\n");
    s.push_str("        m_def.set_editor_property(\"parameter_name\", \"Metallic_Multiplier\")\n");
    s.push_str("        m_def.set_editor_property(\"default_value\", 0.0)\n");
    s.push_str("        m_sw = add_switched_tex(\"MetallicMap\", \"UseMetallicMap\", m_def, 560, unreal.MaterialSamplerType.SAMPLERTYPE_LINEAR_COLOR)\n");
    s.push_str("        use_orm_m = mel.create_material_expression(mat, unreal.MaterialExpressionStaticSwitchParameter, -200, 560)\n");
    s.push_str("        use_orm_m.set_editor_property(\"parameter_name\", \"UseORM\")\n");
    s.push_str("        use_orm_m.set_editor_property(\"default_value\", False)\n");
    s.push_str("        mel.connect_material_expressions(orm_tex, \"B\", use_orm_m, \"True\")\n");
    s.push_str("        mel.connect_material_expressions(m_sw, \"\", use_orm_m, \"False\")\n");
    s.push_str("        mel.connect_material_property(use_orm_m, \"\", unreal.MaterialProperty.MP_METALLIC)\n\n");

    s.push_str("        # Normal + Normal_Intensity scaling (X, Y scaled; Z kept 1.0)\n");
    s.push_str("        n_flat = mel.create_material_expression(mat, unreal.MaterialExpressionConstant3Vector, -560, 740)\n");
    s.push_str("        n_flat.set_editor_property(\"constant\", unreal.LinearColor(0.0, 0.0, 1.0, 1.0))\n");
    s.push_str("        n_sw = add_switched_tex(\"NormalMap\", \"UseNormalMap\", n_flat, 820, unreal.MaterialSamplerType.SAMPLERTYPE_NORMAL)\n");
    s.push_str("        n_int = mel.create_material_expression(mat, unreal.MaterialExpressionScalarParameter, -420, 940)\n");
    s.push_str("        n_int.set_editor_property(\"parameter_name\", \"Normal_Intensity\")\n");
    s.push_str("        n_int.set_editor_property(\"default_value\", 1.0)\n");
    s.push_str("        n_z = mel.create_material_expression(mat, unreal.MaterialExpressionConstant, -420, 1010)\n");
    s.push_str("        n_z.set_editor_property(\"r\", 1.0)\n");
    s.push_str("        n_xy = mel.create_material_expression(mat, unreal.MaterialExpressionAppendVector, -280, 940)\n");
    s.push_str("        mel.connect_material_expressions(n_int, \"\", n_xy, \"A\")\n");
    s.push_str("        mel.connect_material_expressions(n_int, \"\", n_xy, \"B\")\n");
    s.push_str("        n_xyz = mel.create_material_expression(mat, unreal.MaterialExpressionAppendVector, -180, 960)\n");
    s.push_str("        mel.connect_material_expressions(n_xy, \"\", n_xyz, \"A\")\n");
    s.push_str("        mel.connect_material_expressions(n_z, \"\", n_xyz, \"B\")\n");
    s.push_str("        n_mul = mel.create_material_expression(mat, unreal.MaterialExpressionMultiply, -80, 840)\n");
    s.push_str("        mel.connect_material_expressions(n_sw, \"\", n_mul, \"A\")\n");
    s.push_str("        mel.connect_material_expressions(n_xyz, \"\", n_mul, \"B\")\n");
    s.push_str("        mel.connect_material_property(n_mul, \"\", unreal.MaterialProperty.MP_NORMAL)\n\n");

    s.push_str("        # Ambient Occlusion + ORM.R\n");
    s.push_str("        ao_def = mel.create_material_expression(mat, unreal.MaterialExpressionScalarParameter, -560, 1060)\n");
    s.push_str("        ao_def.set_editor_property(\"parameter_name\", \"AO_Intensity\")\n");
    s.push_str("        ao_def.set_editor_property(\"default_value\", 1.0)\n");
    s.push_str("        ao_sw = add_switched_tex(\"AOMap\", \"UseAOMap\", ao_def, 1140, unreal.MaterialSamplerType.SAMPLERTYPE_LINEAR_COLOR)\n");
    s.push_str("        use_orm_ao = mel.create_material_expression(mat, unreal.MaterialExpressionStaticSwitchParameter, -100, 1140)\n");
    s.push_str("        use_orm_ao.set_editor_property(\"parameter_name\", \"UseORM\")\n");
    s.push_str("        use_orm_ao.set_editor_property(\"default_value\", False)\n");
    s.push_str("        mel.connect_material_expressions(orm_tex, \"R\", use_orm_ao, \"True\")\n");
    s.push_str("        mel.connect_material_expressions(ao_sw, \"\", use_orm_ao, \"False\")\n");
    s.push_str("        mel.connect_material_property(use_orm_ao, \"\", unreal.MaterialProperty.MP_AMBIENT_OCCLUSION)\n\n");

    s.push_str("        if mode == \"glass\":\n");
    s.push_str("            op = mel.create_material_expression(mat, unreal.MaterialExpressionScalarParameter, -560, 1440)\n");
    s.push_str("            op.set_editor_property(\"parameter_name\", \"Opacity_Base\")\n");
    s.push_str("            op.set_editor_property(\"default_value\", 0.25)\n");
    s.push_str("            op_sw = add_switched_tex(\"OpacityMap\", \"UseOpacityMap\", op, 1520, unreal.MaterialSamplerType.SAMPLERTYPE_LINEAR_COLOR)\n");
    s.push_str("            op_alpha_sw = mel.create_material_expression(mat, unreal.MaterialExpressionStaticSwitchParameter, -100, 1500)\n");
    s.push_str("            op_alpha_sw.set_editor_property(\"parameter_name\", \"UseBaseColorAlpha\")\n");
    s.push_str("            op_alpha_sw.set_editor_property(\"default_value\", False)\n");
    s.push_str("            mel.connect_material_expressions(bc_tex, \"A\", op_alpha_sw, \"True\")\n");
    s.push_str("            mel.connect_material_expressions(op_sw, \"\", op_alpha_sw, \"False\")\n");
    s.push_str("            mel.connect_material_property(op_alpha_sw, \"\", unreal.MaterialProperty.MP_OPACITY)\n");
    s.push_str("            ior = mel.create_material_expression(mat, unreal.MaterialExpressionScalarParameter, -300, 1620)\n");
    s.push_str("            ior.set_editor_property(\"parameter_name\", \"Refraction_IOR\")\n");
    s.push_str("            ior.set_editor_property(\"default_value\", 1.52)\n");
    s.push_str("            mel.connect_material_property(ior, \"\", unreal.MaterialProperty.MP_REFRACTION)\n");
    s.push_str("        elif mode == \"masked\":\n");
    s.push_str("            op_one = mel.create_material_expression(mat, unreal.MaterialExpressionConstant, -560, 1440)\n");
    s.push_str("            op_one.set_editor_property(\"r\", 1.0)\n");
    s.push_str("            op_sw = add_switched_tex(\"OpacityMap\", \"UseOpacityMap\", op_one, 1520, unreal.MaterialSamplerType.SAMPLERTYPE_LINEAR_COLOR)\n");
    s.push_str("            op_alpha_sw = mel.create_material_expression(mat, unreal.MaterialExpressionStaticSwitchParameter, -100, 1500)\n");
    s.push_str("            op_alpha_sw.set_editor_property(\"parameter_name\", \"UseBaseColorAlpha\")\n");
    s.push_str("            op_alpha_sw.set_editor_property(\"default_value\", False)\n");
    s.push_str("            mel.connect_material_expressions(bc_tex, \"A\", op_alpha_sw, \"True\")\n");
    s.push_str("            mel.connect_material_expressions(op_sw, \"\", op_alpha_sw, \"False\")\n");
    s.push_str("            mel.connect_material_property(op_alpha_sw, \"\", unreal.MaterialProperty.MP_OPACITY_MASK)\n\n");

    s.push_str("        # Emissive + Intensity\n");
    s.push_str("        em_zero = mel.create_material_expression(mat, unreal.MaterialExpressionConstant, -560, 1740)\n");
    s.push_str("        em_zero.set_editor_property(\"r\", 0.0)\n");
    s.push_str("        em_sw = add_switched_tex(\"EmissiveMap\", \"UseEmissiveMap\", em_zero, 1800, unreal.MaterialSamplerType.SAMPLERTYPE_COLOR)\n");
    s.push_str("        mel.connect_material_property(em_sw, \"\", unreal.MaterialProperty.MP_EMISSIVE_COLOR)\n\n");

    s.push_str("        # Height / Displacement\n");
    s.push_str("        h_zero = mel.create_material_expression(mat, unreal.MaterialExpressionConstant, -560, 1940)\n");
    s.push_str("        h_zero.set_editor_property(\"r\", 0.5)\n");
    s.push_str("        h_sw = add_switched_tex(\"HeightMap\", \"UseHeightMap\", h_zero, 2000, unreal.MaterialSamplerType.SAMPLERTYPE_LINEAR_COLOR)\n");
    s.push_str("        h_scale = mel.create_material_expression(mat, unreal.MaterialExpressionScalarParameter, -420, 2120)\n");
    s.push_str("        h_scale.set_editor_property(\"parameter_name\", \"Height_Scale\")\n");
    s.push_str("        h_scale.set_editor_property(\"default_value\", 5.0)\n");
    s.push_str("        h_half = mel.create_material_expression(mat, unreal.MaterialExpressionConstant, -420, 2190)\n");
    s.push_str("        h_half.set_editor_property(\"r\", 0.5)\n");
    s.push_str("        h_sub = mel.create_material_expression(mat, unreal.MaterialExpressionSubtract, -240, 2020)\n");
    s.push_str("        mel.connect_material_expressions(h_sw, \"\", h_sub, \"A\")\n");
    s.push_str("        mel.connect_material_expressions(h_half, \"\", h_sub, \"B\")\n");
    s.push_str("        h_mul = mel.create_material_expression(mat, unreal.MaterialExpressionMultiply, -120, 2040)\n");
    s.push_str("        mel.connect_material_expressions(h_sub, \"\", h_mul, \"A\")\n");
    s.push_str("        mel.connect_material_expressions(h_scale, \"\", h_mul, \"B\")\n");
    s.push_str("        v_norm = mel.create_material_expression(mat, unreal.MaterialExpressionVertexNormalWS, -240, 2240)\n");
    s.push_str("        h_wpo = mel.create_material_expression(mat, unreal.MaterialExpressionMultiply, -20, 2120)\n");
    s.push_str("        mel.connect_material_expressions(h_mul, \"\", h_wpo, \"A\")\n");
    s.push_str("        mel.connect_material_expressions(v_norm, \"\", h_wpo, \"B\")\n");
    s.push_str("        disp_prop = getattr(unreal.MaterialProperty, \"MP_DISPLACEMENT\", unreal.MaterialProperty.MP_WORLD_POSITION_OFFSET)\n");
    s.push_str("        mel.connect_material_property(h_wpo if disp_prop == unreal.MaterialProperty.MP_WORLD_POSITION_OFFSET else h_mul, \"\", disp_prop)\n\n");

    s.push_str("        mel.recompile_material(mat)\n");
    s.push_str("        unreal.EditorAssetLibrary.save_asset(master_path)\n");
    s.push_str("        return mat\n\n");

    s.push_str(&format!("    master_mat = ensure_master_material(MASTER_NAME, mode=\"{master_mode}\")\n\n"));

    s.push_str("    # 1. Import mesh (if 3D model)\n");
    s.push_str("    mesh_full = os.path.join(ASSET_ROOT, MESH_REL)\n");
    s.push_str("    imported_sm = None\n");
    s.push_str("    if os.path.isfile(mesh_full) and os.path.splitext(mesh_full)[1].lower() in (\".fbx\", \".obj\", \".gltf\", \".glb\", \".usd\", \".usda\", \".usdc\", \".usdz\", \".abc\"):\n");
    s.push_str("        mesh_task = unreal.AssetImportTask()\n");
    s.push_str("        mesh_task.filename = mesh_full\n");
    s.push_str("        mesh_task.destination_path = DEST_PATH\n");
    s.push_str("        mesh_task.destination_name = ASSET_NAME\n");
    s.push_str("        mesh_task.automated = True\n");
    s.push_str("        mesh_task.replace_existing = True\n");
    s.push_str("        mesh_task.save = True\n");
    s.push_str("        asset_tools.import_asset_tasks([mesh_task])\n");
    s.push_str("        if mesh_task.imported_object_paths:\n");
    s.push_str("            imported_sm = unreal.load_asset(mesh_task.imported_object_paths[0])\n\n");

    s.push_str("    # 2. Create Configurable Material Instance\n");
    s.push_str("    mi_path = f\"{DEST_PATH}/{MI_NAME}\"\n");
    s.push_str("    if unreal.EditorAssetLibrary.does_asset_exist(mi_path):\n");
    s.push_str("        mi = unreal.load_asset(mi_path)\n");
    s.push_str("    else:\n");
    s.push_str("        mi_factory = unreal.MaterialInstanceConstantFactoryNew()\n");
    s.push_str("        mi = asset_tools.create_asset(MI_NAME, DEST_PATH, unreal.MaterialInstanceConstant, mi_factory)\n");
    s.push_str("    mel.set_material_instance_parent(mi, master_mat)\n\n");

    s.push_str("    # Set default artist-tweakable parameters & reset static switches for idempotency\n");
    s.push_str("    mel.set_material_instance_scalar_parameter_value(mi, \"UV_Tile_U\", 1.0)\n");
    s.push_str("    mel.set_material_instance_scalar_parameter_value(mi, \"UV_Tile_V\", 1.0)\n");
    s.push_str("    mel.set_material_instance_scalar_parameter_value(mi, \"Roughness_Min\", 0.0)\n");
    s.push_str("    mel.set_material_instance_scalar_parameter_value(mi, \"Roughness_Max\", 1.0)\n");
    s.push_str("    mel.set_material_instance_scalar_parameter_value(mi, \"Normal_Intensity\", 1.0)\n");
    if stub.material_type == "metal" {
        s.push_str("    mel.set_material_instance_scalar_parameter_value(mi, \"Metallic_Multiplier\", 1.0)\n");
    }
    s.push_str("    mel.set_material_instance_vector_parameter_value(mi, \"BaseColor_Tint\", unreal.LinearColor(1.0, 1.0, 1.0, 1.0))\n");
    s.push_str("    mel.set_material_instance_static_switch_parameter_value(mi, \"UseORM\", False)\n");
    s.push_str("    mel.set_material_instance_static_switch_parameter_value(mi, \"UseBaseColorMap\", False)\n");
    s.push_str("    mel.set_material_instance_static_switch_parameter_value(mi, \"UseRoughnessMap\", False)\n");
    s.push_str("    mel.set_material_instance_static_switch_parameter_value(mi, \"UseMetallicMap\", False)\n");
    s.push_str("    mel.set_material_instance_static_switch_parameter_value(mi, \"UseNormalMap\", False)\n");
    s.push_str("    mel.set_material_instance_static_switch_parameter_value(mi, \"UseAOMap\", False)\n");
    s.push_str("    mel.set_material_instance_static_switch_parameter_value(mi, \"UseHeightMap\", False)\n");
    s.push_str("    mel.set_material_instance_static_switch_parameter_value(mi, \"UseEmissiveMap\", False)\n");
    if has_alpha {
        s.push_str("    mel.set_material_instance_static_switch_parameter_value(mi, \"UseOpacityMap\", False)\n");
        s.push_str("    mel.set_material_instance_static_switch_parameter_value(mi, \"UseBaseColorAlpha\", False)\n");
    }
    if let Some(&val) = stub.uniform_maps.get("METALLIC") {
        s.push_str(&format!(
            "    mel.set_material_instance_scalar_parameter_value(mi, \"Metallic_Multiplier\", {:.4})\n",
            val
        ));
    }
    if let Some(&val) = stub.uniform_maps.get("ROUGHNESS") {
        s.push_str(&format!(
            "    mel.set_material_instance_scalar_parameter_value(mi, \"Roughness_Default\", {:.4})\n",
            val
        ));
    }
    if let Some(&val) = stub.uniform_maps.get("AMBIENT_OCLUSION") {
        s.push_str(&format!(
            "    mel.set_material_instance_scalar_parameter_value(mi, \"AO_Intensity\", {:.4})\n",
            val
        ));
    }
    s.push('\n');

    s.push_str("    # 3. Import textures with proper sRGB/Compression & wire Material Instance\n");
    if embedded_alpha {
        s.push_str("    mel.set_material_instance_static_switch_parameter_value(mi, \"UseBaseColorAlpha\", True)\n");
    }
    let has_explicit_disp = textures.iter().any(|(k, _)| *k == "DISPLACEMENT")
        && !stub.uniform_maps.contains_key("DISPLACEMENT");
    for (i, (key, tex_rel)) in textures.iter().enumerate() {
        if *key == "ALPHA" && embedded_alpha {
            continue;
        }
        if *key == "HEIGHT" && has_explicit_disp {
            continue;
        }
        if let Some(&uniform_val) = stub.uniform_maps.get(*key) {
            match *key {
                "METALLIC" => {
                    s.push_str(&format!(
                        "    mel.set_material_instance_scalar_parameter_value(mi, \"Metallic_Multiplier\", {:.4})\n",
                        uniform_val
                    ));
                    s.push_str("    mel.set_material_instance_static_switch_parameter_value(mi, \"UseMetallicMap\", False)\n");
                    continue;
                }
                "ROUGHNESS" => {
                    s.push_str(&format!(
                        "    mel.set_material_instance_scalar_parameter_value(mi, \"Roughness_Default\", {:.4})\n",
                        uniform_val
                    ));
                    s.push_str("    mel.set_material_instance_static_switch_parameter_value(mi, \"UseRoughnessMap\", False)\n");
                    continue;
                }
                "AMBIENT_OCLUSION" => {
                    s.push_str(&format!(
                        "    mel.set_material_instance_scalar_parameter_value(mi, \"AO_Intensity\", {:.4})\n",
                        uniform_val
                    ));
                    s.push_str("    mel.set_material_instance_static_switch_parameter_value(mi, \"UseAOMap\", False)\n");
                    continue;
                }
                "ALPHA" if uniform_val >= 0.99 => {
                    s.push_str("    mel.set_material_instance_static_switch_parameter_value(mi, \"UseOpacityMap\", False)\n");
                    continue;
                }
                "DISPLACEMENT" | "HEIGHT" => {
                    s.push_str("    mel.set_material_instance_static_switch_parameter_value(mi, \"UseHeightMap\", False)\n");
                    continue;
                }
                _ => {}
            }
        }
        let (param_name, switch_name, is_srgb, is_normal) = match *key {
            "BASE_COLOR" => ("BaseColorMap", "UseBaseColorMap", true, false),
            "ROUGHNESS" => ("RoughnessMap", "UseRoughnessMap", false, false),
            "NORMAL" => ("NormalMap", "UseNormalMap", false, true),
            "METALLIC" => ("MetallicMap", "UseMetallicMap", false, false),
            "AMBIENT_OCLUSION" => ("AOMap", "UseAOMap", false, false),
            "ORM" => ("ORMMap", "UseORM", false, false),
            "ALPHA" => ("OpacityMap", "UseOpacityMap", false, false),
            "EMISSION" => ("EmissiveMap", "UseEmissiveMap", true, false),
            "DISPLACEMENT" | "HEIGHT" => ("HeightMap", "UseHeightMap", false, false),
            _ => continue,
        };
        s.push_str(&format!("    tex_task_{i} = unreal.AssetImportTask()\n"));
        s.push_str(&format!(
            "    tex_task_{i}.filename = os.path.join(ASSET_ROOT, \"{}\")\n",
            py_escape(tex_rel)
        ));
        s.push_str("    tex_task_");
        s.push_str(&format!("{i}.destination_path = DEST_PATH\n"));
        s.push_str(&format!("    tex_task_{i}.automated = True\n"));
        s.push_str(&format!("    tex_task_{i}.replace_existing = True\n"));
        s.push_str(&format!("    asset_tools.import_asset_tasks([tex_task_{i}])\n"));
        s.push_str(&format!("    if tex_task_{i}.imported_object_paths:\n"));
        s.push_str(&format!(
            "        tex_obj = unreal.load_asset(tex_task_{i}.imported_object_paths[0])\n"
        ));
        s.push_str("        if tex_obj is not None:\n");
        if !is_srgb {
            s.push_str("            tex_obj.set_editor_property(\"srgb\", False)\n");
        }
        if is_normal {
            s.push_str("            tex_obj.set_editor_property(\"compression_settings\", unreal.TextureCompressionSettings.TC_NORMALMAP)\n");
            if detect_normal_format(tex_rel) == "gl" {
                s.push_str("            tex_obj.set_editor_property(\"flip_green_channel\", True)\n");
            }
        } else if !is_srgb {
            s.push_str("            tex_obj.set_editor_property(\"compression_settings\", unreal.TextureCompressionSettings.TC_MASKS)\n");
        }
        s.push_str("            tex_obj.modify()\n");
        s.push_str("            unreal.EditorAssetLibrary.save_loaded_asset(tex_obj)\n");
        s.push_str(&format!(
            "            mel.set_material_instance_texture_parameter_value(mi, \"{param_name}\", tex_obj)\n"
        ));
        s.push_str(&format!(
            "            mel.set_material_instance_static_switch_parameter_value(mi, \"{switch_name}\", True)\n\n"
        ));
    }

    s.push_str("    mel.update_material_instance(mi)\n");
    s.push_str("    unreal.EditorAssetLibrary.save_asset(mi_path)\n");
    s.push_str("    if isinstance(imported_sm, unreal.StaticMesh):\n");
    s.push_str("        imported_sm.set_material(0, mi)\n");
    s.push_str("        unreal.EditorAssetLibrary.save_asset(imported_sm.get_path_name())\n");
    s.push_str("    print(f'Asset Bridge: imported {ASSET_NAME} -> {MI_NAME} (parent: {MASTER_NAME})')\n\n");

    if is_sbsar {
        s.push_str("if not _ab_sbs_imported:\n");
        s.push_str("    _build_pbr_asset()\n");
    } else {
        s.push_str("_build_pbr_asset()\n");
    }
    s
}

fn emit_c4d_script(
    stub: &AssetStub,
    mesh_rel: &str,
    asset_stem: &str,
    textures: &[(&str, &str)],
    render_engine: &str,
) -> String {
    let safe_stem = sanitize_dcc_node_name(asset_stem);
    let is_sbsar = stub.kind.as_deref() == Some("sbsar");
    let has_pbr_textures = !textures.is_empty();
    let has_base_color = textures.iter().any(|(k, _)| *k == "BASE_COLOR");
    let embedded_alpha = has_embedded_basecolor_alpha(stub) && has_base_color;

    let mut s = String::new();
    s.push_str(&format!("# Auto-generated Cinema 4D ({render_engine}) import & PBR material script\n"));
    s.push_str("import os\nimport c4d\nfrom c4d import documents\n\n");
    s.push_str("ASSET_ROOT = os.environ.get(\"ASSET_BRIDGE_ROOT\", \".\")\n");
    s.push_str(&format!("MESH_REL = \"{}\"\n", py_escape(mesh_rel)));
    s.push_str(&format!(
        "MAT_NAME = \"Mat_{}_{}\"\n",
        py_escape(&safe_stem),
        py_escape(&sanitize_dcc_node_name(&stub.material_type))
    ));
    s.push_str(&format!("ENGINE = \"{}\"\n\n", py_escape(render_engine)));

    if stub.kind.as_deref() == Some("volume") {
        s.push_str("def main():\n");
        s.push_str("    doc = documents.GetActiveDocument()\n");
        s.push_str("    vdb_path = os.path.join(ASSET_ROOT, MESH_REL)\n");
        s.push_str("    if not os.path.isfile(vdb_path):\n");
        s.push_str("        print('Asset Bridge: VDB file not found:', vdb_path)\n");
        s.push_str("        return\n");
        s.push_str("    obj = None\n");
        s.push_str("    if ENGINE == 'arnold':\n");
        s.push_str("        # Arnold volume object (arnold_volume)\n");
        s.push_str("        arn_vol_id = getattr(c4d, 'Oarnold_volume', 1035664)\n");
        s.push_str("        try:\n");
        s.push_str("            obj = c4d.BaseObject(arn_vol_id)\n");
        s.push_str("        except Exception:\n");
        s.push_str("            obj = None\n");
        s.push_str("        if obj is not None:\n");
        s.push_str("            for pid in (getattr(c4d, 'C4DAI_VOLUME_FILENAME', 1000),):\n");
        s.push_str("                try:\n");
        s.push_str("                    obj[pid] = vdb_path\n");
        s.push_str("                except Exception:\n");
        s.push_str("                    pass\n");
        s.push_str("    elif ENGINE == 'octane':\n");
        s.push_str("        # Octane VDB volume object (OctaneVolume)\n");
        s.push_str("        oct_vol_id = getattr(c4d, 'OctaneVolume', getattr(c4d, 'Ooctanevolume', 1035796))\n");
        s.push_str("        try:\n");
        s.push_str("            obj = c4d.BaseObject(oct_vol_id)\n");
        s.push_str("        except Exception:\n");
        s.push_str("            obj = None\n");
        s.push_str("        if obj is not None:\n");
        s.push_str("            for pid in (getattr(c4d, 'OCTANE_VDB_FILE', 1000),):\n");
        s.push_str("                try:\n");
        s.push_str("                    obj[pid] = vdb_path\n");
        s.push_str("                except Exception:\n");
        s.push_str("                    pass\n");
        s.push_str("    elif ENGINE == 'redshift':\n");
        s.push_str("        rs_vol_id = getattr(c4d, 'Orsvolume', 1038655)\n");
        s.push_str("        try:\n");
        s.push_str("            obj = c4d.BaseObject(rs_vol_id)\n");
        s.push_str("        except Exception:\n");
        s.push_str("            obj = None\n");
        s.push_str("        if obj is not None:\n");
        s.push_str("            for pid in (getattr(c4d, 'REDSHIFT_VOLUME_FILE', 1000),):\n");
        s.push_str("                try:\n");
        s.push_str("                    obj[pid] = vdb_path\n");
        s.push_str("                except Exception:\n");
        s.push_str("                    pass\n");
        s.push_str("    if obj is None:\n");
        s.push_str("        obj = c4d.BaseObject(c4d.Onull)\n");
        s.push_str(&format!("    obj.SetName(\"VDB_{}\")\n", py_escape(&safe_stem)));
        s.push_str("    doc.InsertObject(obj)\n");
        s.push_str("    c4d.EventAdd()\n");
        s.push_str("    print('Asset Bridge: imported VDB volume', vdb_path)\n\n");
        s.push_str("if __name__ == '__main__':\n    main()\n");
        return s;
    }

    if stub.kind.as_deref() == Some("lightprofile") {
        s.push_str("def main():\n");
        s.push_str("    doc = documents.GetActiveDocument()\n");
        s.push_str("    ies_path = os.path.join(ASSET_ROOT, MESH_REL)\n");
        s.push_str("    if not os.path.isfile(ies_path):\n");
        s.push_str("        print('Asset Bridge: IES file not found:', ies_path)\n");
        s.push_str("        return\n");
        s.push_str("    lgt = None\n");
        s.push_str("    if ENGINE == 'redshift':\n");
        s.push_str("        try:\n");
        s.push_str("            rs_lgt = c4d.BaseObject(getattr(c4d, 'Orslight', 1036751))\n");
        s.push_str("            if rs_lgt is not None and hasattr(c4d, 'REDSHIFT_LIGHT_IES_PROFILE'):\n");
        s.push_str("                if hasattr(c4d, 'REDSHIFT_LIGHT_TYPE'):\n");
        s.push_str("                    rs_lgt[c4d.REDSHIFT_LIGHT_TYPE] = 4\n");
        s.push_str("                rs_lgt[c4d.REDSHIFT_LIGHT_IES_PROFILE] = ies_path\n");
        s.push_str("                lgt = rs_lgt\n");
        s.push_str("        except Exception:\n");
        s.push_str("            lgt = None\n");
        s.push_str("    if lgt is None:\n");
        s.push_str("        lgt = c4d.BaseObject(c4d.Olight)\n");
        s.push_str("        lgt[c4d.LIGHT_TYPE] = c4d.LIGHT_TYPE_PHOTOMETRIC if hasattr(c4d, 'LIGHT_TYPE_PHOTOMETRIC') else 8\n");
        s.push_str("        if hasattr(c4d, 'LIGHT_PHOTOMETRIC_FILE'):\n");
        s.push_str("            lgt[c4d.LIGHT_PHOTOMETRIC_FILE] = ies_path\n");
        s.push_str(&format!("    lgt.SetName(\"IES_{}\")\n", py_escape(&safe_stem)));
        s.push_str("    doc.InsertObject(lgt)\n");
        s.push_str("    c4d.EventAdd()\n");
        s.push_str("    print('Asset Bridge: imported IES light', ies_path)\n\n");
        s.push_str("if __name__ == '__main__':\n    main()\n");
        return s;
    }

    if stub.kind.as_deref() == Some("hdri") {
        s.push_str("def main():\n");
        s.push_str("    doc = documents.GetActiveDocument()\n");
        s.push_str("    hdr_path = os.path.join(ASSET_ROOT, MESH_REL)\n");
        s.push_str("    if not os.path.isfile(hdr_path):\n");
        s.push_str("        print('Asset Bridge: HDRI file not found:', hdr_path)\n");
        s.push_str("        return\n");
        s.push_str("    mat = c4d.BaseMaterial(c4d.Mmaterial)\n");
        s.push_str("    mat.SetName(MAT_NAME)\n");
        s.push_str("    mat[c4d.MATERIAL_USE_COLOR] = False\n");
        s.push_str("    mat[c4d.MATERIAL_USE_REFLECTION] = False\n");
        s.push_str("    mat[c4d.MATERIAL_USE_LUMINANCE] = True\n");
        s.push_str("    sh = c4d.BaseShader(c4d.Xbitmap)\n");
        s.push_str("    sh[c4d.BITMAPSHADER_FILENAME] = hdr_path\n");
        s.push_str("    mat.InsertShader(sh)\n");
        s.push_str("    mat[c4d.MATERIAL_LUMINANCE_SHADER] = sh\n");
        s.push_str("    doc.InsertMaterial(mat)\n");
        s.push_str("    sky = c4d.BaseObject(c4d.Osky)\n");
        s.push_str(&format!("    sky.SetName(\"HDRI_{}\")\n", py_escape(&safe_stem)));
        s.push_str("    tag = sky.MakeTag(c4d.Ttexture)\n");
        s.push_str("    if tag:\n");
        s.push_str("        tag[c4d.TEXTURETAG_MATERIAL] = mat\n");
        s.push_str("    doc.InsertObject(sky)\n");
        s.push_str("    c4d.EventAdd()\n");
        s.push_str("    print('Asset Bridge: imported HDRI sky', hdr_path)\n\n");
        s.push_str("if __name__ == '__main__':\n    main()\n");
        return s;
    }

    s.push_str("def _assign_mat(doc, new_objs, mat):\n");
    s.push_str("    for obj in new_objs:\n");
    s.push_str("        tag = obj.MakeTag(c4d.Ttexture)\n");
    s.push_str("        if tag:\n");
    s.push_str("            tag[c4d.TEXTURETAG_MATERIAL] = mat\n");
    s.push_str("            tag[c4d.TEXTURETAG_PROJECTION] = c4d.TEXTURETAG_PROJECTION_UVW\n\n");

    s.push_str("def main():\n");
    s.push_str("    doc = documents.GetActiveDocument()\n");

    if is_sbsar {
        let item_id = substance_item_id(stub, asset_stem);
        s.push_str("    _ab_sbsar_path = None\n");
        s.push_str("    _ab_sbs_src = os.path.join(ASSET_ROOT, MESH_REL)\n");
        s.push_str("    if _ab_sbs_src.lower().endswith(\".sbsar\") and os.path.isfile(_ab_sbs_src):\n");
        s.push_str("        _ab_sbsar_path = _ab_sbs_src\n");
        s.push_str("    elif _ab_sbs_src.lower().endswith(\".sbs\"):\n");
        s.push_str("        _ab_sib = os.path.splitext(_ab_sbs_src)[0] + \".sbsar\"\n");
        s.push_str(&format!(
            "        _ab_cached = os.path.join(os.path.expanduser(\"~\"), \".asset_bridge\", \"sbs_cache\", \"{}\", \"cooked.sbsar\")\n",
            py_escape(&item_id)
        ));
        s.push_str("        if os.path.isfile(_ab_sib):\n");
        s.push_str("            _ab_sbsar_path = _ab_sib\n");
        s.push_str("        elif os.path.isfile(_ab_cached):\n");
        s.push_str("            _ab_sbsar_path = _ab_cached\n");
        s.push_str("    if _ab_sbsar_path:\n");
        s.push_str("        try:\n");
        s.push_str("            from c4d.modules import substance\n");
        s.push_str("            sbs_asset = substance.ImportSubstance(doc, _ab_sbsar_path, c4d.SUBSTANCE_IMPORT_COPY_NO, False, False, False)\n");
        s.push_str("            if sbs_asset is not None:\n");
        s.push_str("                sbs_mat = substance.CreateSubstanceShader(sbs_asset) if hasattr(substance, \"CreateSubstanceShader\") else None\n");
        s.push_str("                if sbs_mat is not None:\n");
        s.push_str("                    doc.InsertMaterial(sbs_mat)\n");
        s.push_str("                c4d.EventAdd()\n");
        s.push_str("                print(\"Asset Bridge: imported Substance\", _ab_sbsar_path)\n");
        s.push_str("                return\n");
        s.push_str("        except Exception as exc:\n");
        s.push_str("            print(\"Asset Bridge Substance fallback note:\", exc)\n");
        if !has_pbr_textures {
            s.push_str("    print(\"Asset Bridge: Substance asset has no cooked .sbsar or PBR maps; skipping.\")\n");
            s.push_str("    return\n");
            s.push_str("\nif __name__ == '__main__':\n    main()\n");
            return s;
        }
    }

    s.push_str("    before_objs = set()\n");
    s.push_str("    o = doc.GetFirstObject()\n");
    s.push_str("    while o:\n        before_objs.add(o)\n        o = o.GetNext()\n");
    s.push_str("    mesh_path = os.path.join(ASSET_ROOT, MESH_REL)\n");
    s.push_str("    if os.path.isfile(mesh_path) and os.path.splitext(mesh_path)[1].lower() in (\".fbx\", \".obj\", \".gltf\", \".glb\", \".usd\", \".usda\", \".usdc\", \".usdz\", \".abc\"):\n");
    s.push_str("        documents.MergeDocument(doc, mesh_path, c4d.SCENEFILTER_OBJECTS | c4d.SCENEFILTER_MATERIALS)\n");
    s.push_str("    new_objs = []\n");
    s.push_str("    o = doc.GetFirstObject()\n");
    s.push_str("    while o:\n        if o not in before_objs: new_objs.append(o)\n        o = o.GetNext()\n\n");

    match render_engine {
        "redshift" => {
            s.push_str("    # Redshift Node Material (Maxon Nodes API / Standard Material)\n");
            s.push_str("    import maxon\n");
            s.push_str("    mat = c4d.BaseMaterial(c4d.Mmaterial)\n");
            s.push_str("    mat.SetName(MAT_NAME)\n");
            s.push_str("    doc.InsertMaterial(mat)\n");
            s.push_str("    nm = mat.GetNodeMaterialReference()\n");
            s.push_str("    graph = nm.CreateDefaultGraph(maxon.Id(\"com.redshift3d.redshift4c4d.class.nodespace\"))\n");
            s.push_str("    with graph.BeginTransaction() as tr:\n");
            s.push_str("        std = None\n");
            s.push_str("        root = graph.GetViewRoot() if hasattr(graph, \"GetViewRoot\") else graph.GetRoot()\n");
            s.push_str("        for n in root.GetInnerNodes(maxon.NODE_KIND.NODE, False):\n");
            s.push_str("            if \"standardmaterial\" in str(n.GetId()).lower():\n");
            s.push_str("                std = n\n");
            s.push_str("                break\n");
            s.push_str("        if std is not None:\n");
            s.push_str("            bc_node = None\n");
            for (i, (key, tex_rel)) in textures.iter().enumerate() {
                if *key == "ALPHA" && embedded_alpha {
                    s.push_str("            if bc_node is not None:\n");
                    s.push_str("                split_a = graph.AddChild(maxon.Id(), maxon.Id(\"com.redshift3d.redshift4c4d.nodes.core.rscolorsplitter\"))\n");
                    s.push_str("                bc_node.GetOutputs().FindChild(\"com.redshift3d.redshift4c4d.nodes.core.texturesampler.outcolor\").Connect(split_a.GetInputs().FindChild(\"com.redshift3d.redshift4c4d.nodes.core.rscolorsplitter.input\"))\n");
                    s.push_str("                split_a.GetOutputs().FindChild(\"com.redshift3d.redshift4c4d.nodes.core.rscolorsplitter.outa\").Connect(std.GetInputs().FindChild(\"com.redshift3d.redshift4c4d.nodes.core.standardmaterial.opacity_color\"))\n");
                    continue;
                }
                if *key == "ORM" {
                    s.push_str(&format!("            tex_{i} = graph.AddChild(maxon.Id(), maxon.Id(\"com.redshift3d.redshift4c4d.nodes.core.texturesampler\"))\n"));
                    s.push_str(&format!("            tex_{i}.GetInputs().FindChild(\"com.redshift3d.redshift4c4d.nodes.core.texturesampler.tex0\").FindChild(\"path\").SetDefaultValue(os.path.join(ASSET_ROOT, \"{}\"))\n", py_escape(tex_rel)));
                    s.push_str(&format!("            tex_{i}.GetInputs().FindChild(\"com.redshift3d.redshift4c4d.nodes.core.texturesampler.tex0\").FindChild(\"colorspace\").SetDefaultValue(\"Raw\")\n"));
                    s.push_str(&format!("            orm_{i} = graph.AddChild(maxon.Id(), maxon.Id(\"com.redshift3d.redshift4c4d.nodes.core.rscolorsplitter\"))\n"));
                    s.push_str(&format!("            tex_{i}.GetOutputs().FindChild(\"com.redshift3d.redshift4c4d.nodes.core.texturesampler.outcolor\").Connect(orm_{i}.GetInputs().FindChild(\"com.redshift3d.redshift4c4d.nodes.core.rscolorsplitter.input\"))\n"));
                    s.push_str(&format!("            orm_{i}.GetOutputs().FindChild(\"com.redshift3d.redshift4c4d.nodes.core.rscolorsplitter.outr\").Connect(std.GetInputs().FindChild(\"com.redshift3d.redshift4c4d.nodes.core.standardmaterial.overall_color\"))\n"));
                    s.push_str(&format!("            orm_{i}.GetOutputs().FindChild(\"com.redshift3d.redshift4c4d.nodes.core.rscolorsplitter.outg\").Connect(std.GetInputs().FindChild(\"com.redshift3d.redshift4c4d.nodes.core.standardmaterial.refl_roughness\"))\n"));
                    s.push_str(&format!("            orm_{i}.GetOutputs().FindChild(\"com.redshift3d.redshift4c4d.nodes.core.rscolorsplitter.outb\").Connect(std.GetInputs().FindChild(\"com.redshift3d.redshift4c4d.nodes.core.standardmaterial.metalness\"))\n"));
                    continue;
                }
                let (port_id, is_raw) = match *key {
                    "BASE_COLOR" => ("com.redshift3d.redshift4c4d.nodes.core.standardmaterial.base_color", false),
                    "ROUGHNESS" => ("com.redshift3d.redshift4c4d.nodes.core.standardmaterial.refl_roughness", true),
                    "METALLIC" => ("com.redshift3d.redshift4c4d.nodes.core.standardmaterial.metalness", true),
                    "NORMAL" => ("com.redshift3d.redshift4c4d.nodes.core.standardmaterial.bump_input", true),
                    "AMBIENT_OCLUSION" => ("com.redshift3d.redshift4c4d.nodes.core.standardmaterial.overall_color", true),
                    "ALPHA" => ("com.redshift3d.redshift4c4d.nodes.core.standardmaterial.opacity_color", true),
                    "EMISSION" => ("com.redshift3d.redshift4c4d.nodes.core.standardmaterial.emission_color", false),
                    _ => continue,
                };
                if let Some(&uniform_val) = stub.uniform_maps.get(*key) {
                    match *key {
                        "METALLIC" | "ROUGHNESS" => {
                            s.push_str(&format!(
                                "            std.GetInputs().FindChild(\"{port_id}\").SetDefaultValue({:.4})\n",
                                uniform_val
                            ));
                            continue;
                        }
                        "AMBIENT_OCLUSION" => continue,
                        "ALPHA" if uniform_val >= 0.99 => continue,
                        _ => {}
                    }
                }
                s.push_str(&format!("            tex_{i} = graph.AddChild(maxon.Id(), maxon.Id(\"com.redshift3d.redshift4c4d.nodes.core.texturesampler\"))\n"));
                if *key == "BASE_COLOR" {
                    s.push_str(&format!("            bc_node = tex_{i}\n"));
                }
                s.push_str(&format!(
                    "            tex_{i}.GetInputs().FindChild(\"com.redshift3d.redshift4c4d.nodes.core.texturesampler.tex0\").FindChild(\"path\").SetDefaultValue(os.path.join(ASSET_ROOT, \"{}\"))\n",
                    py_escape(tex_rel)
                ));
                if is_raw {
                    s.push_str(&format!("            tex_{i}.GetInputs().FindChild(\"com.redshift3d.redshift4c4d.nodes.core.texturesampler.tex0\").FindChild(\"colorspace\").SetDefaultValue(\"Raw\")\n"));
                }
                if *key == "NORMAL" {
                    s.push_str(&format!("            bump_{i} = graph.AddChild(maxon.Id(), maxon.Id(\"com.redshift3d.redshift4c4d.nodes.core.bumpmap\"))\n"));
                    s.push_str(&format!("            bump_{i}.GetInputs().FindChild(\"com.redshift3d.redshift4c4d.nodes.core.bumpmap.inputtype\").SetDefaultValue(1)\n"));
                    if detect_normal_format(tex_rel) == "dx" {
                        s.push_str(&format!("            bump_{i}.GetInputs().FindChild(\"com.redshift3d.redshift4c4d.nodes.core.bumpmap.flipy\").SetDefaultValue(True)\n"));
                    }
                    s.push_str(&format!("            tex_{i}.GetOutputs().FindChild(\"com.redshift3d.redshift4c4d.nodes.core.texturesampler.outcolor\").Connect(bump_{i}.GetInputs().FindChild(\"com.redshift3d.redshift4c4d.nodes.core.bumpmap.input\"))\n"));
                    s.push_str(&format!("            bump_{i}.GetOutputs().FindChild(\"com.redshift3d.redshift4c4d.nodes.core.bumpmap.out\").Connect(std.GetInputs().FindChild(\"{port_id}\"))\n"));
                } else {
                    s.push_str(&format!("            tex_{i}.GetOutputs().FindChild(\"com.redshift3d.redshift4c4d.nodes.core.texturesampler.outcolor\").Connect(std.GetInputs().FindChild(\"{port_id}\"))\n"));
                }
            }
            s.push_str("        tr.Commit()\n");
            s.push_str("    _assign_mat(doc, new_objs, mat)\n");
        }
        "arnold" => {
            s.push_str("    # Arnold Standard Surface (Maxon Nodes API + C4DtoA)\n");
            s.push_str("    import maxon\n");
            s.push_str("    mat = c4d.BaseMaterial(c4d.Mmaterial)\n");
            s.push_str("    mat.SetName(MAT_NAME)\n");
            s.push_str("    doc.InsertMaterial(mat)\n");
            s.push_str("    try:\n");
            s.push_str("        nm = mat.GetNodeMaterialReference()\n");
            s.push_str("        arnold_space = maxon.Id(\"com.autodesk.arnold.nodespace\")\n");
            s.push_str("        if not nm.HasSpace(arnold_space):\n");
            s.push_str("            nm.AddGraph(arnold_space)\n");
            s.push_str("        graph = nm.GetGraph(arnold_space)\n");
            s.push_str("        with graph.BeginTransaction() as tr:\n");
            s.push_str("            std = graph.AddChild(\"\", maxon.Id(\"com.autodesk.arnold.shader.standard_surface\"), maxon.DataDictionary())\n");
            s.push_str("            bc_img = None\n");
            for (i, (key, tex_rel)) in textures.iter().enumerate() {
                if *key == "ALPHA" && embedded_alpha {
                    s.push_str("            if bc_img is not None:\n");
                    s.push_str("                graph.AddWire(bc_img.GetOutputs().FindChild(\"out\"), std.GetInputs().FindChild(\"opacity\"))\n");
                    continue;
                }
                if let Some(&uniform_val) = stub.uniform_maps.get(*key) {
                    match *key {
                        "METALLIC" => {
                            s.push_str(&format!(
                                "            std.GetInputs().FindChild(\"metalness\").SetDefaultValue({:.4})\n",
                                uniform_val
                            ));
                            continue;
                        }
                        "ROUGHNESS" => {
                            s.push_str(&format!(
                                "            std.GetInputs().FindChild(\"specular_roughness\").SetDefaultValue({:.4})\n",
                                uniform_val
                            ));
                            continue;
                        }
                        "AMBIENT_OCLUSION" => continue,
                        "ALPHA" if uniform_val >= 0.99 => continue,
                        _ => {}
                    }
                }
                if *key == "ORM" {
                    s.push_str(&format!("            orm_img_{i} = graph.AddChild(\"\", maxon.Id(\"com.autodesk.arnold.shader.image\"), maxon.DataDictionary())\n"));
                    s.push_str(&format!(
                        "            orm_img_{i}.SetDefaultValue(maxon.Id(\"filename\"), maxon.Url(\"file:///\" + os.path.join(ASSET_ROOT, \"{}\").replace(\"\\\\\", \"/\")))\n",
                        py_escape(tex_rel)
                    ));
                    s.push_str(&format!("            orm_g_{i} = graph.AddChild(\"\", maxon.Id(\"com.autodesk.arnold.shader.rgba_to_float\"), maxon.DataDictionary())\n"));
                    s.push_str(&format!("            orm_g_{i}.SetDefaultValue(maxon.Id(\"mode\"), \"g\")\n"));
                    s.push_str(&format!("            graph.AddWire(orm_img_{i}.GetOutputs().FindChild(\"out\"), orm_g_{i}.GetInputs().FindChild(\"input\"))\n"));
                    s.push_str(&format!("            graph.AddWire(orm_g_{i}.GetOutputs().FindChild(\"out\"), std.GetInputs().FindChild(\"specular_roughness\"))\n"));
                    s.push_str(&format!("            orm_b_{i} = graph.AddChild(\"\", maxon.Id(\"com.autodesk.arnold.shader.rgba_to_float\"), maxon.DataDictionary())\n"));
                    s.push_str(&format!("            orm_b_{i}.SetDefaultValue(maxon.Id(\"mode\"), \"b\")\n"));
                    s.push_str(&format!("            graph.AddWire(orm_img_{i}.GetOutputs().FindChild(\"out\"), orm_b_{i}.GetInputs().FindChild(\"input\"))\n"));
                    s.push_str(&format!("            graph.AddWire(orm_b_{i}.GetOutputs().FindChild(\"out\"), std.GetInputs().FindChild(\"metalness\"))\n"));
                    continue;
                }
                let port = match *key {
                    "BASE_COLOR" => "base_color",
                    "ROUGHNESS" => "specular_roughness",
                    "METALLIC" => "metalness",
                    "NORMAL" => "normal_camera",
                    "ALPHA" => "opacity",
                    "EMISSION" => "emission_color",
                    _ => continue,
                };
                s.push_str(&format!("            img_{i} = graph.AddChild(\"\", maxon.Id(\"com.autodesk.arnold.shader.image\"), maxon.DataDictionary())\n"));
                if *key == "BASE_COLOR" {
                    s.push_str(&format!("            bc_img = img_{i}\n"));
                }
                s.push_str(&format!(
                    "            img_{i}.SetDefaultValue(maxon.Id(\"filename\"), maxon.Url(\"file:///\" + os.path.join(ASSET_ROOT, \"{}\").replace(\"\\\\\", \"/\")))\n",
                    py_escape(tex_rel)
                ));
                if *key == "NORMAL" {
                    s.push_str(&format!("            nrm_{i} = graph.AddChild(\"\", maxon.Id(\"com.autodesk.arnold.shader.normal_map\"), maxon.DataDictionary())\n"));
                    if detect_normal_format(tex_rel) == "dx" {
                        s.push_str(&format!("            nrm_{i}.SetDefaultValue(maxon.Id(\"invert_y\"), True)\n"));
                    }
                    s.push_str(&format!("            graph.AddWire(img_{i}.GetOutputs().FindChild(\"out\"), nrm_{i}.GetInputs().FindChild(\"input\"))\n"));
                    s.push_str(&format!("            graph.AddWire(nrm_{i}.GetOutputs().FindChild(\"out\"), std.GetInputs().FindChild(\"normal_camera\"))\n"));
                } else if *key == "ALPHA" {
                    s.push_str(&format!("            rgba_{i} = graph.AddChild(\"\", maxon.Id(\"com.autodesk.arnold.shader.rgba_to_float\"), maxon.DataDictionary())\n"));
                    s.push_str(&format!("            rgba_{i}.SetDefaultValue(maxon.Id(\"channel\"), \"a\")\n"));
                    s.push_str(&format!("            graph.AddWire(img_{i}.GetOutputs().FindChild(\"out\"), rgba_{i}.GetInputs().FindChild(\"input\"))\n"));
                    s.push_str(&format!("            graph.AddWire(rgba_{i}.GetOutputs().FindChild(\"out\"), std.GetInputs().FindChild(\"opacity\"))\n"));
                } else {
                    s.push_str(&format!("            graph.AddWire(img_{i}.GetOutputs().FindChild(\"out\"), std.GetInputs().FindChild(\"{port}\"))\n"));
                }
            }
            s.push_str("            tr.Commit()\n");
            s.push_str("    except Exception as exc:\n");
            s.push_str("        print('Asset Bridge Arnold note:', exc)\n");
            s.push_str("    _assign_mat(doc, new_objs, mat)\n");
        }
        "octane" => {
            s.push_str("    # Octane Universal Material (Octane C4D)\n");
            s.push_str("    OCTANE_UNIVERSAL_MAT = 1029501\n");
            s.push_str("    OCTANE_IMAGE_TEX = 1029508\n");
            s.push_str("    mat = c4d.BaseMaterial(OCTANE_UNIVERSAL_MAT)\n");
            s.push_str("    mat.SetName(MAT_NAME)\n");
            for (key, tex_rel) in textures {
                if let Some(&uniform_val) = stub.uniform_maps.get(*key) {
                    match *key {
                        "METALLIC" => {
                            s.push_str(&format!("    mat[c4d.OCT_MAT_METALLIC_FLOAT] = {:.4}\n", uniform_val));
                            continue;
                        }
                        "ROUGHNESS" => {
                            s.push_str(&format!("    mat[c4d.OCT_MAT_ROUGHNESS_FLOAT] = {:.4}\n", uniform_val));
                            continue;
                        }
                        "AMBIENT_OCLUSION" => continue,
                        "ALPHA" if uniform_val >= 0.99 => continue,
                        _ => {}
                    }
                }
                let slot = match *key {
                    "BASE_COLOR" => "c4d.OCT_MAT_DIFFUSE_LINK",
                    "ROUGHNESS" => "c4d.OCT_MAT_ROUGHNESS_LINK",
                    "METALLIC" => "c4d.OCT_MAT_METALLIC_LINK",
                    "NORMAL" => "c4d.OCT_MAT_NORMAL_LINK",
                    "DISPLACEMENT" => "c4d.OCT_MAT_DISPLACEMENT_LINK",
                    "ALPHA" => "c4d.OCT_MAT_OPACITY_LINK",
                    "EMISSION" => "c4d.OCT_MAT_EMISSION_LINK",
                    _ => continue,
                };
                s.push_str("    tex = c4d.BaseShader(OCTANE_IMAGE_TEX)\n");
                s.push_str(&format!("    tex[c4d.IMAGETEXTURE_FILE] = os.path.join(ASSET_ROOT, \"{}\")\n", py_escape(tex_rel)));
                if *key != "BASE_COLOR" && *key != "EMISSION" {
                    s.push_str("    tex[c4d.IMAGETEXTURE_GAMMA] = 1.0\n");
                }
                if *key == "ALPHA" && embedded_alpha {
                    s.push_str("    tex[c4d.IMAGETEXTURE_MODE] = 1\n");
                }
                s.push_str("    mat.InsertShader(tex)\n");
                s.push_str(&format!("    mat[{slot}] = tex\n"));
            }
            s.push_str("    doc.InsertMaterial(mat)\n");
            s.push_str("    _assign_mat(doc, new_objs, mat)\n");
        }
        _ => {
            s.push_str("    mat = c4d.BaseMaterial(c4d.Mmaterial)\n");
            s.push_str("    mat.SetName(MAT_NAME)\n");
            s.push_str("    _refl_did = None\n");
            s.push_str("    if mat.GetReflectionLayerCount() > 0:\n");
            s.push_str("        _refl_did = mat.GetReflectionLayerIndex(0).GetDataID()\n");
            for (key, tex_rel) in textures {
                if let Some(&uniform_val) = stub.uniform_maps.get(*key) {
                    match *key {
                        "METALLIC" => {
                            s.push_str("    mat[c4d.MATERIAL_USE_REFLECTION] = True\n");
                            s.push_str("    if _refl_did is not None:\n");
                            s.push_str(&format!("        mat[_refl_did + c4d.REFLECTION_LAYER_FRESNEL_VALUE_STRENGTH] = {:.4}\n", uniform_val));
                            if uniform_val >= 0.5 {
                                s.push_str("        if hasattr(c4d, 'REFLECTION_LAYER_FRESNEL_MODE') and hasattr(c4d, 'REFLECTION_FRESNEL_CONDUCTOR'):\n");
                                s.push_str("            mat[_refl_did + c4d.REFLECTION_LAYER_FRESNEL_MODE] = c4d.REFLECTION_FRESNEL_CONDUCTOR\n");
                            }
                            continue;
                        }
                        "ROUGHNESS" => {
                            s.push_str("    mat[c4d.MATERIAL_USE_REFLECTION] = True\n");
                            s.push_str("    if _refl_did is not None:\n");
                            s.push_str(&format!("        mat[_refl_did + c4d.REFLECTION_LAYER_MAIN_VALUE_ROUGHNESS] = {:.4}\n", uniform_val));
                            continue;
                        }
                        "AMBIENT_OCLUSION" => continue,
                        "ALPHA" if uniform_val >= 0.99 => continue,
                        _ => {}
                    }
                }
                if *key == "METALLIC" {
                    s.push_str("    mat[c4d.MATERIAL_USE_REFLECTION] = True\n");
                    s.push_str("    if _refl_did is not None:\n");
                    s.push_str("        sh_met = c4d.BaseShader(c4d.Xbitmap)\n");
                    s.push_str(&format!("        sh_met[c4d.BITMAPSHADER_FILENAME] = os.path.join(ASSET_ROOT, \"{}\")\n", py_escape(tex_rel)));
                    s.push_str("        mat.InsertShader(sh_met)\n");
                    s.push_str("        mat[_refl_did + c4d.REFLECTION_LAYER_MAIN_SHADER_REFLECTION] = sh_met\n");
                    continue;
                }
                if *key == "ORM" {
                    s.push_str("    mat[c4d.MATERIAL_USE_REFLECTION] = True\n");
                    s.push_str("    if _refl_did is not None:\n");
                    s.push_str("        sh_orm = c4d.BaseShader(c4d.Xbitmap)\n");
                    s.push_str(&format!("        sh_orm[c4d.BITMAPSHADER_FILENAME] = os.path.join(ASSET_ROOT, \"{}\")\n", py_escape(tex_rel)));
                    s.push_str("        mat.InsertShader(sh_orm)\n");
                    s.push_str("        mat[_refl_did + c4d.REFLECTION_LAYER_MAIN_SHADER_ROUGHNESS] = sh_orm\n");
                    continue;
                }
                let (enable_flag, shader_slot) = match *key {
                    "BASE_COLOR" => ("c4d.MATERIAL_USE_COLOR", "c4d.MATERIAL_COLOR_SHADER"),
                    "ROUGHNESS" => ("c4d.MATERIAL_USE_REFLECTION", "c4d.MATERIAL_REFLECTION_SHADER"),
                    "NORMAL" => ("c4d.MATERIAL_USE_NORMAL", "c4d.MATERIAL_NORMAL_SHADER"),
                    "AMBIENT_OCLUSION" => ("c4d.MATERIAL_USE_DIFFUSION", "c4d.MATERIAL_DIFFUSION_SHADER"),
                    "DISPLACEMENT" => ("c4d.MATERIAL_USE_DISPLACEMENT", "c4d.MATERIAL_DISPLACEMENT_SHADER"),
                    "ALPHA" => ("c4d.MATERIAL_USE_ALPHA", "c4d.MATERIAL_ALPHA_SHADER"),
                    "EMISSION" => ("c4d.MATERIAL_USE_LUMINANCE", "c4d.MATERIAL_LUMINANCE_SHADER"),
                    _ => continue,
                };
                s.push_str(&format!("    mat[{enable_flag}] = True\n"));
                if *key == "ALPHA" && embedded_alpha {
                    s.push_str("    mat[c4d.MATERIAL_ALPHA_IMAGEALPHA] = True\n");
                }
                if *key == "NORMAL" && detect_normal_format(tex_rel) == "dx" {
                    s.push_str("    mat[c4d.MATERIAL_NORMAL_REVERSEY] = True\n");
                }
                s.push_str("    sh = c4d.BaseShader(c4d.Xbitmap)\n");
                s.push_str(&format!("    sh[c4d.BITMAPSHADER_FILENAME] = os.path.join(ASSET_ROOT, \"{}\")\n", py_escape(tex_rel)));
                s.push_str("    mat.InsertShader(sh)\n");
                if *key == "ROUGHNESS" {
                    s.push_str("    if _refl_did is not None:\n");
                    s.push_str("        mat[_refl_did + c4d.REFLECTION_LAYER_MAIN_SHADER_ROUGHNESS] = sh\n");
                } else {
                    s.push_str(&format!("    mat[{shader_slot}] = sh\n"));
                }
            }
            s.push_str("    doc.InsertMaterial(mat)\n");
            s.push_str("    _assign_mat(doc, new_objs, mat)\n");
        }
    }

    s.push_str("    c4d.EventAdd()\n");
    s.push_str(&format!("    print(f'Asset Bridge ({render_engine}): created material {{MAT_NAME}}')\n\n"));
    s.push_str("if __name__ == '__main__':\n");
    s.push_str("    main()\n");
    s
}

fn emit_blender_script(
    stub: &AssetStub,
    mesh_rel: &str,
    asset_stem: &str,
    textures: &[(&str, &str)],
) -> String {
    let is_sbsar = stub.kind.as_deref() == Some("sbsar");
    let has_pbr_textures = !textures.is_empty();
    let has_base_color = textures.iter().any(|(k, _)| *k == "BASE_COLOR");
    let embedded_alpha = has_embedded_basecolor_alpha(stub) && has_base_color;

    let mut s = String::new();
    s.push_str("# Auto-generated Blender import & material script\n");
    s.push_str("import os\nimport bpy\n\n");
    s.push_str("ASSET_ROOT = os.environ.get(\"ASSET_BRIDGE_ROOT\", \".\")\n");
    s.push_str(&format!("MESH_REL = \"{}\"\n", py_escape(mesh_rel)));
    s.push_str(&format!(
        "MAT_NAME = \"Mat_{}_{}\"\n",
        py_escape(asset_stem),
        py_escape(&stub.material_type)
    ));
    s.push_str(&format!(
        "PASS_ID_NAME = \"{}\"\n",
        py_escape(&stub.pass_config.id_mask_name)
    ));
    s.push_str(&format!("OBJECT_ID = {}\n\n", stub.pass_config.object_id));

    s.push_str("mesh_path = os.path.join(ASSET_ROOT, MESH_REL)\n");
    s.push_str("ext = os.path.splitext(mesh_path)[1].lower()\n");

    if stub.kind.as_deref() == Some("volume") {
        s.push_str("if os.path.isfile(mesh_path) and ext == '.vdb':\n");
        s.push_str("    bpy.ops.object.volume_import(filepath=mesh_path)\n");
        if stub.sequence_frames.len() > 1 {
            s.push_str("    if bpy.context.active_object and bpy.context.active_object.type == 'VOLUME':\n");
            s.push_str("        bpy.context.active_object.data.is_sequence = True\n");
            s.push_str(&format!("        bpy.context.active_object.data.frame_duration = {}\n", stub.sequence_frames.len()));
        }
        s.push_str("print(f'Asset Bridge: imported VDB volume {MAT_NAME}')\n");
        return s;
    }

    if stub.kind.as_deref() == Some("lightprofile") {
        s.push_str("if os.path.isfile(mesh_path) and ext == '.ies':\n");
        s.push_str("    bpy.ops.object.light_add(type='POINT', location=(0, 0, 2.0))\n");
        s.push_str("    lobj = bpy.context.active_object\n");
        s.push_str("    lobj.data.use_nodes = True\n");
        s.push_str("    nt = lobj.data.node_tree\n");
        s.push_str("    ies = nt.nodes.new(type='ShaderNodeTexIES')\n");
        s.push_str("    ies.mode = 'EXTERNAL'\n");
        s.push_str("    ies.filepath = mesh_path\n");
        s.push_str("    em = nt.nodes.get('Emission')\n");
        s.push_str("    if em: nt.links.new(ies.outputs['Fac'], em.inputs['Strength'])\n");
        s.push_str("print(f'Asset Bridge: imported IES light {MAT_NAME}')\n");
        return s;
    }

    if stub.kind.as_deref() == Some("hdri") {
        s.push_str("if os.path.isfile(mesh_path) and ext in ('.hdr', '.exr'):\n");
        s.push_str("    world = bpy.context.scene.world or bpy.data.worlds.new('AssetBridgeWorld')\n");
        s.push_str("    bpy.context.scene.world = world\n");
        s.push_str("    world.use_nodes = True\n");
        s.push_str("    wnodes = world.node_tree.nodes\n");
        s.push_str("    wlinks = world.node_tree.links\n");
        s.push_str("    wnodes.clear()\n");
        s.push_str("    w_out = wnodes.new(type='ShaderNodeOutputWorld')\n");
        s.push_str("    w_bg = wnodes.new(type='ShaderNodeBackground')\n");
        s.push_str("    w_env = wnodes.new(type='ShaderNodeTexEnvironment')\n");
        s.push_str("    w_env.image = bpy.data.images.load(mesh_path)\n");
        s.push_str("    wlinks.new(w_env.outputs['Color'], w_bg.inputs['Color'])\n");
        s.push_str("    wlinks.new(w_bg.outputs['Background'], w_out.inputs['Surface'])\n");
        s.push_str("    print(f'Asset Bridge: loaded HDRI world {MAT_NAME}')\n");
        return s;
    }

    if is_sbsar {
        let item_id = substance_item_id(stub, asset_stem);
        s.push_str(&emit_sbsar_resolver_py(&item_id));
        s.push_str("_ab_sbs_loaded = False\n");
        s.push_str("if _ab_sbsar_path:\n");
        s.push_str("    _sub_mod = getattr(bpy.ops, 'substance', None)\n");
        s.push_str("    if _sub_mod is not None and 'load_sbsar' in dir(_sub_mod):\n");
        s.push_str("        try:\n");
        s.push_str("            _sub_mod.load_sbsar(filepath=_ab_sbsar_path)\n");
        s.push_str("            _ab_sbs_loaded = True\n");
        s.push_str("            print(f'Asset Bridge: imported Substance {MAT_NAME}')\n");
        s.push_str("        except Exception as exc:\n");
        s.push_str("            print(f'Asset Bridge Substance fallback note: {exc}')\n");
        if !has_pbr_textures {
            s.push_str("if not _ab_sbs_loaded:\n");
            s.push_str("    print('Asset Bridge: Substance plugin not active or no cooked .sbsar / PBR maps found.')\n");
            return s;
        }
        s.push('\n');
    }

    s.push_str("def _build_blender_pbr():\n");
    s.push_str("    before_objs = set(bpy.data.objects)\n");
    s.push_str("    if os.path.isfile(mesh_path):\n");
    s.push_str("        if ext == '.fbx':\n");
    s.push_str("            bpy.ops.import_scene.fbx(filepath=mesh_path)\n");
    s.push_str("        elif ext == '.obj':\n");
    s.push_str("            bpy.ops.wm.obj_import(filepath=mesh_path)\n");
    s.push_str("        elif ext in ('.gltf', '.glb'):\n");
    s.push_str("            bpy.ops.import_scene.gltf(filepath=mesh_path)\n");
    s.push_str("        elif ext in ('.usd', '.usda', '.usdc', '.usdz'):\n");
    s.push_str("            bpy.ops.wm.usd_import(filepath=mesh_path)\n");
    s.push_str("        elif ext == '.abc':\n");
    s.push_str("            bpy.ops.wm.alembic_import(filepath=mesh_path)\n");
    if stub.pack_name.is_some() {
        s.push_str("        pack_tex_dir = os.path.join(os.path.dirname(os.path.dirname(mesh_path)), 'Textures')\n");
        s.push_str("        if os.path.isdir(pack_tex_dir):\n");
        s.push_str("            bpy.ops.file.find_missing_files(directory=pack_tex_dir)\n");
    }
    s.push_str("    imported_objs = [o for o in bpy.data.objects if o not in before_objs and o.type == 'MESH']\n\n");

    s.push_str("    mat = bpy.data.materials.new(name=MAT_NAME)\n");
    s.push_str("    mat.use_nodes = True\n");
    s.push_str("    nodes = mat.node_tree.nodes\n");
    s.push_str("    links = mat.node_tree.links\n");
    s.push_str("    nodes.clear()\n\n");
    s.push_str("    principled = nodes.new(type='ShaderNodeBsdfPrincipled')\n");
    s.push_str("    principled.location = (0, 0)\n");
    s.push_str("    output_node = nodes.new(type='ShaderNodeOutputMaterial')\n");
    s.push_str("    output_node.location = (300, 0)\n");
    s.push_str("    links.new(principled.outputs['BSDF'], output_node.inputs['Surface'])\n");
    s.push_str("    tex_BASE_COLOR = None\n");
    s.push_str("    bc_socket = None\n\n");

    s.push_str("    def _mix_ao_into_base_color(ao_sock, y_loc):\n");
    s.push_str("        nonlocal bc_socket\n");
    s.push_str("        if bc_socket is None:\n");
    s.push_str("            return\n");
    s.push_str("        mix_ao = nodes.new(type='ShaderNodeMix')\n");
    s.push_str("        mix_ao.data_type = 'RGBA'\n");
    s.push_str("        mix_ao.blend_type = 'MULTIPLY'\n");
    s.push_str("        mix_ao.location = (-180, y_loc)\n");
    s.push_str("        mix_ao.inputs[0].default_value = 1.0\n");
    s.push_str("        rgba_ins = [sock for sock in mix_ao.inputs if sock.type == 'RGBA']\n");
    s.push_str("        rgba_outs = [sock for sock in mix_ao.outputs if sock.type == 'RGBA']\n");
    s.push_str("        links.new(bc_socket, rgba_ins[0])\n");
    s.push_str("        links.new(ao_sock, rgba_ins[1])\n");
    s.push_str("        links.new(rgba_outs[0], principled.inputs['Base Color'])\n");
    s.push_str("        bc_socket = rgba_outs[0]\n\n");

    let has_explicit_disp = textures.iter().any(|(k, _)| *k == "DISPLACEMENT")
        && !stub.uniform_maps.contains_key("DISPLACEMENT");
    let mut y_pos = 300;
    for (key, tex_rel) in textures {
        if *key == "ALPHA" && embedded_alpha {
            s.push_str("    if tex_BASE_COLOR is not None:\n");
            s.push_str("        links.new(tex_BASE_COLOR.outputs['Alpha'], principled.inputs['Alpha'])\n\n");
            continue;
        }
        if *key == "HEIGHT" && has_explicit_disp {
            continue;
        }
        if *key == "ORM" {
            s.push_str("    tex_ORM = nodes.new(type='ShaderNodeTexImage')\n");
            s.push_str(&format!(
                "    tex_ORM.image = bpy.data.images.load(os.path.join(ASSET_ROOT, \"{}\"))\n",
                py_escape(tex_rel)
            ));
            s.push_str("    tex_ORM.image.colorspace_settings.name = 'Non-Color'\n");
            s.push_str(&format!("    tex_ORM.location = (-680, {y_pos})\n"));
            s.push_str("    sep_ORM = nodes.new(type='ShaderNodeSeparateColor')\n");
            s.push_str(&format!("    sep_ORM.location = (-400, {y_pos})\n"));
            s.push_str("    links.new(tex_ORM.outputs['Color'], sep_ORM.inputs['Color'])\n");
            s.push_str("    links.new(sep_ORM.outputs['Green'], principled.inputs['Roughness'])\n");
            s.push_str("    links.new(sep_ORM.outputs['Blue'], principled.inputs['Metallic'])\n");
            s.push_str(&format!("    _mix_ao_into_base_color(sep_ORM.outputs['Red'], {y_pos})\n\n"));
            y_pos -= 280;
            continue;
        }
        if *key == "AMBIENT_OCLUSION" {
            if let Some(&uniform_val) = stub.uniform_maps.get(*key)
                && uniform_val >= 0.99
            {
                continue;
            }
            s.push_str("    tex_AMBIENT_OCLUSION = nodes.new(type='ShaderNodeTexImage')\n");
            s.push_str(&format!(
                "    tex_AMBIENT_OCLUSION.image = bpy.data.images.load(os.path.join(ASSET_ROOT, \"{}\"))\n",
                py_escape(tex_rel)
            ));
            s.push_str("    tex_AMBIENT_OCLUSION.image.colorspace_settings.name = 'Non-Color'\n");
            s.push_str(&format!("    tex_AMBIENT_OCLUSION.location = (-450, {y_pos})\n"));
            s.push_str(&format!("    _mix_ao_into_base_color(tex_AMBIENT_OCLUSION.outputs['Color'], {y_pos})\n\n"));
            y_pos -= 280;
            continue;
        }
        let (socket, is_non_color) = match *key {
            "BASE_COLOR" => ("Base Color", false),
            "ROUGHNESS" => ("Roughness", true),
            "NORMAL" => ("Normal", true),
            "METALLIC" => ("Metallic", true),
            "SUBSURFACE_COLOR" => ("Subsurface Weight", true),
            "TRANSMISSION_WEIGHT" => ("Transmission Weight", true),
            "ALPHA" => ("Alpha", true),
            "EMISSION" => ("Emission Color", false),
            "DISPLACEMENT" | "HEIGHT" => ("Displacement", true),
            _ => continue,
        };
        if let Some(&uniform_val) = stub.uniform_maps.get(*key) {
            match *key {
                "METALLIC" | "ROUGHNESS" | "ALPHA" => {
                    s.push_str(&format!(
                        "    principled.inputs['{socket}'].default_value = {:.4}\n\n",
                        uniform_val
                    ));
                    continue;
                }
                "DISPLACEMENT" | "HEIGHT" => continue,
                _ => {}
            }
        }
        s.push_str(&format!("    tex_{key} = nodes.new(type='ShaderNodeTexImage')\n"));
        s.push_str(&format!(
            "    tex_{key}.image = bpy.data.images.load(os.path.join(ASSET_ROOT, \"{}\"))\n",
            py_escape(tex_rel)
        ));
        if is_non_color {
            s.push_str(&format!("    tex_{key}.image.colorspace_settings.name = 'Non-Color'\n"));
        }
        s.push_str(&format!("    tex_{key}.location = (-450, {y_pos})\n"));

        if *key == "NORMAL" {
            s.push_str("    normal_map = nodes.new(type='ShaderNodeNormalMap')\n");
            s.push_str(&format!("    normal_map.location = (-200, {y_pos})\n"));
            if detect_normal_format(tex_rel) == "dx" {
                s.push_str("    sep_n = nodes.new(type='ShaderNodeSeparateColor')\n");
                s.push_str("    inv_g = nodes.new(type='ShaderNodeMath')\n");
                s.push_str("    inv_g.operation = 'SUBTRACT'\n");
                s.push_str("    inv_g.inputs[0].default_value = 1.0\n");
                s.push_str("    comb_n = nodes.new(type='ShaderNodeCombineColor')\n");
                s.push_str("    links.new(tex_NORMAL.outputs['Color'], sep_n.inputs['Color'])\n");
                s.push_str("    links.new(sep_n.outputs['Red'], comb_n.inputs['Red'])\n");
                s.push_str("    links.new(sep_n.outputs['Green'], inv_g.inputs[1])\n");
                s.push_str("    links.new(inv_g.outputs['Value'], comb_n.inputs['Green'])\n");
                s.push_str("    links.new(sep_n.outputs['Blue'], comb_n.inputs['Blue'])\n");
                s.push_str("    links.new(comb_n.outputs['Color'], normal_map.inputs['Color'])\n");
            } else {
                s.push_str(&format!("    links.new(tex_{key}.outputs['Color'], normal_map.inputs['Color'])\n"));
            }
            s.push_str("    links.new(normal_map.outputs['Normal'], principled.inputs['Normal'])\n\n");
        } else if *key == "BASE_COLOR" {
            s.push_str("    bc_socket = tex_BASE_COLOR.outputs['Color']\n");
            s.push_str("    links.new(bc_socket, principled.inputs['Base Color'])\n\n");
        } else if *key == "DISPLACEMENT" || *key == "HEIGHT" {
            s.push_str("    disp_node = nodes.new(type='ShaderNodeDisplacement')\n");
            s.push_str(&format!("    disp_node.location = (-180, {y_pos})\n"));
            s.push_str("    disp_node.inputs['Scale'].default_value = 0.05\n");
            s.push_str("    disp_node.inputs['Midlevel'].default_value = 0.5\n");
            s.push_str(&format!("    links.new(tex_{key}.outputs['Color'], disp_node.inputs['Height'])\n"));
            s.push_str("    links.new(disp_node.outputs['Displacement'], output_node.inputs['Displacement'])\n\n");
        } else {
            s.push_str(&format!("    links.new(tex_{key}.outputs['Color'], principled.inputs['{socket}'])\n\n"));
        }
        y_pos -= 280;
    }

    s.push_str("    targets = imported_objs or ([bpy.context.active_object] if bpy.context.active_object and bpy.context.active_object.type == 'MESH' else [])\n");
    s.push_str("    for obj in targets:\n");
    s.push_str("        obj.pass_index = OBJECT_ID\n");
    s.push_str("        if obj.data.materials:\n");
    s.push_str("            obj.data.materials[0] = mat\n");
    s.push_str("        else:\n");
    s.push_str("            obj.data.materials.append(mat)\n");
    s.push_str("    print(f'Asset Bridge: assigned {MAT_NAME} (pass {PASS_ID_NAME})')\n\n");

    if is_sbsar {
        s.push_str("if not _ab_sbs_loaded:\n");
        s.push_str("    _build_blender_pbr()\n");
    } else {
        s.push_str("_build_blender_pbr()\n");
    }
    s
}

fn emit_maya_script(
    stub: &AssetStub,
    mesh_rel: &str,
    asset_stem: &str,
    textures: &[(&str, &str)],
    render_engine: &str,
) -> String {
    let engine = match render_engine.to_lowercase().as_str() {
        "redshift" => "redshift",
        "standard" => "standard",
        _ => "arnold",
    };
    let shader_node = match engine {
        "redshift" => "RedshiftMaterial",
        "standard" => "standardSurface",
        _ => "aiStandardSurface",
    };
    let safe_stem = sanitize_dcc_node_name(asset_stem);
    let is_sbsar = stub.kind.as_deref() == Some("sbsar");
    let has_base_color = textures.iter().any(|(k, _)| *k == "BASE_COLOR");
    let embedded_alpha = has_embedded_basecolor_alpha(stub) && has_base_color;

    let mut s = String::new();
    s.push_str("# Asset Bridge -> Maya (Arnold / Redshift / StandardSurface)\n");
    s.push_str("import os\nimport maya.cmds as cmds\n\n");
    s.push_str("ASSET_ROOT = os.environ.get(\"ASSET_BRIDGE_ROOT\", \".\")\n");
    s.push_str(&format!("MESH_REL = \"{}\"\n", py_escape(mesh_rel)));
    s.push_str(&format!("MAT_NAME = \"M_{}\"\n", py_escape(&safe_stem)));
    s.push_str(&format!("ENGINE = \"{}\"\n\n", engine));

    if stub.kind.as_deref() == Some("volume") {
        s.push_str("vdb_full = os.path.join(ASSET_ROOT, MESH_REL)\n");
        s.push_str("if ENGINE == 'arnold':\n");
        s.push_str("    vol = cmds.shadingNode('aiVolume', asShape=True) if hasattr(cmds, 'shadingNode') else cmds.createNode('aiVolume')\n");
        s.push_str("    cmds.setAttr(f'{vol}.filename', vdb_full, type='string')\n");
        s.push_str("elif ENGINE == 'redshift':\n");
        s.push_str("    vol = cmds.createNode('RedshiftVolumeShape')\n");
        s.push_str("    cmds.setAttr(f'{vol}.fileName', vdb_full, type='string')\n");
        s.push_str("else:\n");
        s.push_str("    vol = cmds.createNode('transform', name=f'{MAT_NAME}_VDB')\n");
        s.push_str("print(f'Asset Bridge: imported Maya VDB {vdb_full} ({ENGINE})')\n");
        return s;
    }

    if stub.kind.as_deref() == Some("lightprofile") {
        s.push_str("ies_full = os.path.join(ASSET_ROOT, MESH_REL)\n");
        s.push_str("if ENGINE == 'arnold':\n");
        s.push_str("    lgt = cmds.createNode('aiPhotometricLight', name=f'{MAT_NAME}_IES')\n");
        s.push_str("    cmds.setAttr(f'{lgt}.aiFilename', ies_full, type='string')\n");
        s.push_str("elif ENGINE == 'redshift':\n");
        s.push_str("    lgt = cmds.createNode('RedshiftIESLight', name=f'{MAT_NAME}_IES')\n");
        s.push_str("    cmds.setAttr(f'{lgt}.profile', ies_full, type='string')\n");
        s.push_str("else:\n");
        s.push_str("    lgt = cmds.pointLight(name=f'{MAT_NAME}_IES')\n");
        s.push_str("print(f'Asset Bridge: imported Maya IES {ies_full} ({ENGINE})')\n");
        return s;
    }

    if stub.kind.as_deref() == Some("hdri") {
        s.push_str("hdr_full = os.path.join(ASSET_ROOT, MESH_REL)\n");
        s.push_str("if ENGINE == 'redshift':\n");
        s.push_str("    dome = cmds.createNode('RedshiftDomeLight', name=f'{MAT_NAME}_Dome')\n");
        s.push_str("    cmds.setAttr(f'{dome}.tex0', hdr_full, type='string')\n");
        s.push_str("else:\n");
        s.push_str("    dome = cmds.createNode('aiSkyDomeLight', name=f'{MAT_NAME}_Dome')\n");
        s.push_str("    fn = cmds.shadingNode('file', asTexture=True)\n");
        s.push_str("    cmds.setAttr(f'{fn}.fileTextureName', hdr_full, type='string')\n");
        s.push_str("    cmds.connectAttr(f'{fn}.outColor', f'{dome}.color', f=True)\n");
        s.push_str("print(f'Asset Bridge: imported Maya HDRI {hdr_full} ({ENGINE})')\n");
        return s;
    }

    if is_sbsar && textures.is_empty() {
        s.push_str("print('Asset Bridge: Maya does not natively load .sbs/.sbsar and no PBR texture_overrides were found.')\n");
        return s;
    }

    s.push_str("mesh_full = os.path.join(ASSET_ROOT, MESH_REL)\n");
    s.push_str("imported_meshes = []\n");
    if !is_sbsar {
        s.push_str("_mesh_ext = os.path.splitext(mesh_full)[1].lower()\n");
        s.push_str("if os.path.isfile(mesh_full) and _mesh_ext in (\".fbx\", \".obj\", \".abc\", \".usd\", \".usda\", \".usdc\", \".ma\", \".mb\"):\n");
        s.push_str("    before = set(cmds.ls(transforms=True) or [])\n");
        s.push_str("    if _mesh_ext in (\".usd\", \".usda\", \".usdc\"):\n");
        s.push_str("        try:\n");
        s.push_str("            cmds.loadPlugin(\"mayaUsdPlugin\", quiet=True)\n");
        s.push_str("        except Exception:\n");
        s.push_str("            pass\n");
        s.push_str("        if hasattr(cmds, \"mayaUSDImport\"):\n");
        s.push_str("            cmds.mayaUSDImport(file=mesh_full)\n");
        s.push_str("        else:\n");
        s.push_str("            cmds.file(mesh_full, i=True, ignoreVersion=True, mergeNamespacesOnClash=False, namespace=\":\")\n");
        s.push_str("    else:\n");
        s.push_str("        cmds.file(mesh_full, i=True, ignoreVersion=True, mergeNamespacesOnClash=False, namespace=\":\")\n");
        s.push_str("    after = set(cmds.ls(transforms=True) or [])\n");
        s.push_str("    imported_meshes = [n for n in (after - before) if cmds.listRelatives(n, shapes=True, type='mesh')]\n\n");
    }

    s.push_str(&format!("shader = cmds.shadingNode('{shader_node}', asShader=True, name=MAT_NAME)\n"));
    s.push_str("sg = cmds.sets(renderable=True, noSurfaceShader=True, empty=True, name=f'{MAT_NAME}_SG')\n");
    s.push_str("cmds.connectAttr(f'{shader}.outColor', f'{sg}.surfaceShader', force=True)\n\n");

    s.push_str("def _make_file_tex(tex_path, raw=False):\n");
    s.push_str("    fn = cmds.shadingNode('file', asTexture=True, isColorManaged=True)\n");
    s.push_str("    p2d = cmds.shadingNode('place2dTexture', asUtility=True)\n");
    s.push_str("    for attr in ('coverage','translateFrame','rotateFrame','mirrorU','mirrorV','stagger','wrapU','wrapV','repeatUV','offset','rotateUV','noiseUV','vertexUvOne','vertexUvTwo','vertexUvThree','vertexCameraOne'):\n");
    s.push_str("        cmds.connectAttr(f'{p2d}.{attr}', f'{fn}.{attr}', f=True)\n");
    s.push_str("    cmds.connectAttr(f'{p2d}.outUV', f'{fn}.uvCoord', f=True)\n");
    s.push_str("    cmds.connectAttr(f'{p2d}.outUvFilterSize', f'{fn}.uvFilterSize', f=True)\n");
    s.push_str("    cmds.setAttr(f'{fn}.fileTextureName', tex_path, type='string')\n");
    s.push_str("    if raw:\n");
    s.push_str("        cmds.setAttr(f'{fn}.colorSpace', 'Raw', type='string')\n");
    s.push_str("        cmds.setAttr(f'{fn}.alphaIsLuminance', 1)\n");
    s.push_str("    return fn\n\n");
    s.push_str("tex_BASE_COLOR = None\n\n");

    let base_color_port = if engine == "redshift" {
        "diffuse_color"
    } else {
        "baseColor"
    };

    let has_explicit_disp = textures.iter().any(|(k, _)| *k == "DISPLACEMENT")
        && !stub.uniform_maps.contains_key("DISPLACEMENT");
    for (key, tex_rel) in textures {
        if *key == "ALPHA" && embedded_alpha {
            s.push_str("if tex_BASE_COLOR is not None:\n");
            if engine == "redshift" {
                s.push_str("    for ch in ('R', 'G', 'B'):\n");
                s.push_str("        cmds.connectAttr(f'{tex_BASE_COLOR}.outAlpha', f'{shader}.opacity_color{ch}', f=True)\n");
            } else {
                s.push_str("    for ch in ('R', 'G', 'B'):\n");
                s.push_str("        cmds.connectAttr(f'{tex_BASE_COLOR}.outAlpha', f'{shader}.opacity{ch}', f=True)\n");
            }
            continue;
        }
        if *key == "HEIGHT" && has_explicit_disp {
            continue;
        }
        if *key == "ORM" {
            s.push_str(&format!(
                "tex_ORM = _make_file_tex(os.path.join(ASSET_ROOT, \"{}\"), raw=True)\n",
                py_escape(tex_rel)
            ));
            if engine == "redshift" {
                s.push_str("cmds.connectAttr(f'{tex_ORM}.outColorG', f'{shader}.refl_roughness', f=True)\n");
                s.push_str("cmds.connectAttr(f'{tex_ORM}.outColorB', f'{shader}.refl_metalness', f=True)\n");
            } else {
                s.push_str("cmds.connectAttr(f'{tex_ORM}.outColorG', f'{shader}.specularRoughness', f=True)\n");
                s.push_str("cmds.connectAttr(f'{tex_ORM}.outColorB', f'{shader}.metalness', f=True)\n");
            }
            s.push_str("if tex_BASE_COLOR is not None:\n");
            s.push_str("    ao_mul = cmds.shadingNode('multiplyDivide', asUtility=True)\n");
            s.push_str("    cmds.setAttr(f'{ao_mul}.operation', 1)\n");
            s.push_str("    cmds.connectAttr(f'{tex_BASE_COLOR}.outColor', f'{ao_mul}.input1', f=True)\n");
            s.push_str("    cmds.connectAttr(f'{tex_ORM}.outColorR', f'{ao_mul}.input2X', f=True)\n");
            s.push_str("    cmds.connectAttr(f'{tex_ORM}.outColorR', f'{ao_mul}.input2Y', f=True)\n");
            s.push_str("    cmds.connectAttr(f'{tex_ORM}.outColorR', f'{ao_mul}.input2Z', f=True)\n");
            s.push_str(&format!("    cmds.connectAttr(f'{{ao_mul}}.output', f'{{shader}}.{base_color_port}', f=True)\n"));
            continue;
        }
        if *key == "AMBIENT_OCLUSION" {
            if let Some(&uniform_val) = stub.uniform_maps.get(*key)
                && uniform_val >= 0.99
            {
                continue;
            }
            s.push_str(&format!(
                "tex_AMBIENT_OCLUSION = _make_file_tex(os.path.join(ASSET_ROOT, \"{}\"), raw=True)\n",
                py_escape(tex_rel)
            ));
            s.push_str("if tex_BASE_COLOR is not None:\n");
            s.push_str("    ao_mul = cmds.shadingNode('multiplyDivide', asUtility=True)\n");
            s.push_str("    cmds.setAttr(f'{ao_mul}.operation', 1)\n");
            s.push_str("    cmds.connectAttr(f'{tex_BASE_COLOR}.outColor', f'{ao_mul}.input1', f=True)\n");
            s.push_str("    cmds.connectAttr(f'{tex_AMBIENT_OCLUSION}.outColor', f'{ao_mul}.input2', f=True)\n");
            s.push_str(&format!("    cmds.connectAttr(f'{{ao_mul}}.output', f'{{shader}}.{base_color_port}', f=True)\n"));
            continue;
        }
        if let Some(&uniform_val) = stub.uniform_maps.get(*key) {
            match (*key, engine) {
                ("METALLIC", "redshift") => {
                    s.push_str(&format!("cmds.setAttr(f'{{shader}}.refl_metalness', {:.4})\n", uniform_val));
                    continue;
                }
                ("METALLIC", _) => {
                    s.push_str(&format!("cmds.setAttr(f'{{shader}}.metalness', {:.4})\n", uniform_val));
                    continue;
                }
                ("ROUGHNESS", "redshift") => {
                    s.push_str(&format!("cmds.setAttr(f'{{shader}}.refl_roughness', {:.4})\n", uniform_val));
                    continue;
                }
                ("ROUGHNESS", _) => {
                    s.push_str(&format!("cmds.setAttr(f'{{shader}}.specularRoughness', {:.4})\n", uniform_val));
                    continue;
                }
                ("ALPHA", _) if uniform_val >= 0.99 => continue,
                ("DISPLACEMENT" | "HEIGHT", _) => continue,
                _ => {}
            }
        }
        let is_raw = *key != "BASE_COLOR" && *key != "EMISSION";
        s.push_str(&format!(
            "tex_{key} = _make_file_tex(os.path.join(ASSET_ROOT, \"{}\"), raw={})\n",
            py_escape(tex_rel),
            if is_raw { "True" } else { "False" }
        ));
        match (*key, engine) {
            ("BASE_COLOR", "redshift") => s.push_str("cmds.connectAttr(f'{tex_BASE_COLOR}.outColor', f'{shader}.diffuse_color', f=True)\n"),
            ("BASE_COLOR", _) => s.push_str("cmds.connectAttr(f'{tex_BASE_COLOR}.outColor', f'{shader}.baseColor', f=True)\n"),
            ("ROUGHNESS", "redshift") => s.push_str("cmds.connectAttr(f'{tex_ROUGHNESS}.outAlpha', f'{shader}.refl_roughness', f=True)\n"),
            ("ROUGHNESS", _) => s.push_str("cmds.connectAttr(f'{tex_ROUGHNESS}.outAlpha', f'{shader}.specularRoughness', f=True)\n"),
            ("METALLIC", "redshift") => s.push_str("cmds.connectAttr(f'{tex_METALLIC}.outAlpha', f'{shader}.refl_metalness', f=True)\n"),
            ("METALLIC", _) => s.push_str("cmds.connectAttr(f'{tex_METALLIC}.outAlpha', f'{shader}.metalness', f=True)\n"),
            ("NORMAL", "redshift") => {
                s.push_str("nmap = cmds.shadingNode('RedshiftNormalMap', asUtility=True)\n");
                s.push_str("cmds.setAttr(f'{nmap}.tex0', cmds.getAttr(f'{tex_NORMAL}.fileTextureName'), type='string')\n");
                if detect_normal_format(tex_rel) == "dx" {
                    s.push_str("cmds.setAttr(f'{nmap}.flipY', 1)\n");
                }
                s.push_str("cmds.connectAttr(f'{nmap}.outDisplacementVector', f'{shader}.bump_input', f=True)\n");
            }
            ("NORMAL", "arnold") => {
                s.push_str("nmap = cmds.shadingNode('aiNormalMap', asUtility=True)\n");
                if detect_normal_format(tex_rel) == "dx" {
                    s.push_str("cmds.setAttr(f'{nmap}.invertY', 1)\n");
                }
                s.push_str("cmds.connectAttr(f'{tex_NORMAL}.outColor', f'{nmap}.input', f=True)\n");
                s.push_str("cmds.connectAttr(f'{nmap}.outValue', f'{shader}.normalCamera', f=True)\n");
            }
            ("NORMAL", _) => {
                s.push_str("b2d = cmds.shadingNode('bump2d', asUtility=True)\n");
                s.push_str("cmds.setAttr(f'{b2d}.bumpInterp', 1)\n");
                if detect_normal_format(tex_rel) == "dx" {
                    s.push_str("cmds.setAttr(f'{b2d}.bumpDepth', -1.0)\n");
                }
                s.push_str("cmds.connectAttr(f'{tex_NORMAL}.outAlpha', f'{b2d}.bumpValue', f=True)\n");
                s.push_str("cmds.connectAttr(f'{b2d}.outNormal', f'{shader}.normalCamera', f=True)\n");
            }
            ("ALPHA", "redshift") => s.push_str("cmds.connectAttr(f'{tex_ALPHA}.outColor', f'{shader}.opacity_color', f=True)\n"),
            ("ALPHA", _) => s.push_str("cmds.connectAttr(f'{tex_ALPHA}.outColor', f'{shader}.opacity', f=True)\n"),
            ("EMISSION", "redshift") => s.push_str("cmds.connectAttr(f'{tex_EMISSION}.outColor', f'{shader}.emission_color', f=True)\n"),
            ("EMISSION", _) => s.push_str("cmds.connectAttr(f'{tex_EMISSION}.outColor', f'{shader}.emissionColor', f=True)\n"),
            ("DISPLACEMENT" | "HEIGHT", _) => {
                s.push_str("disp = cmds.shadingNode('displacementShader', asShader=True, name=f'{MAT_NAME}_Disp')\n");
                s.push_str(&format!("cmds.connectAttr(f'{{tex_{key}}}.outAlpha', f'{{disp}}.displacement', f=True)\n"));
                s.push_str("cmds.connectAttr(f'{disp}.displacement', f'{sg}.displacementShader', f=True)\n");
            }
            _ => {}
        }
    }

    s.push_str("\ntargets = imported_meshes or (cmds.ls(selection=True, transforms=True) or [])\n");
    s.push_str("if targets:\n    cmds.sets(targets, edit=True, forceElement=sg)\n");
    s.push_str("print(f'Asset Bridge: assigned {MAT_NAME} ({ENGINE})')\n");
    s
}

fn emit_houdini_script(
    stub: &AssetStub,
    mesh_rel: &str,
    asset_stem: &str,
    textures: &[(&str, &str)],
    render_engine: &str,
) -> String {
    let engine = match render_engine.to_lowercase().as_str() {
        "redshift" => "redshift",
        "arnold" => "arnold",
        _ => "karma",
    };
    let safe_stem = sanitize_dcc_node_name(asset_stem);
    let is_sbsar = stub.kind.as_deref() == Some("sbsar");
    let has_base_color = textures.iter().any(|(k, _)| *k == "BASE_COLOR");
    let embedded_alpha = has_embedded_basecolor_alpha(stub) && has_base_color;

    let mut s = String::new();
    s.push_str("# Asset Bridge -> Houdini (MaterialX / Karma / Redshift / Arnold)\n");
    s.push_str("import os\nimport hou\n\n");
    s.push_str("ASSET_ROOT = os.environ.get(\"ASSET_BRIDGE_ROOT\", \".\")\n");
    s.push_str(&format!("MESH_REL = \"{}\"\n", py_escape(mesh_rel)));
    s.push_str(&format!("SAFE_STEM = \"{}\"\n", py_escape(&safe_stem)));
    s.push_str(&format!("MAT_NAME = \"M_{}\"\n", py_escape(&safe_stem)));
    s.push_str(&format!("ENGINE = \"{}\"\n\n", engine));

    if stub.kind.as_deref() == Some("volume") {
        s.push_str("vdb_full = os.path.join(ASSET_ROOT, MESH_REL)\n");
        s.push_str("obj_ctx = hou.node('/obj')\n");
        s.push_str("geo = obj_ctx.createNode('geo', f'vdb_{SAFE_STEM}')\n");
        s.push_str("f = geo.createNode('file', 'vdb_file')\n");
        s.push_str("f.parm('file').set(vdb_full)\n");
        s.push_str("geo.layoutChildren()\n");
        s.push_str("print(f'Asset Bridge: imported Houdini VDB {geo.path()} -> {vdb_full}')\n");
        return s;
    }

    if stub.kind.as_deref() == Some("lightprofile") {
        s.push_str("ies_full = os.path.join(ASSET_ROOT, MESH_REL)\n");
        s.push_str("obj_ctx = hou.node('/obj')\n");
        s.push_str("if ENGINE == 'redshift':\n");
        s.push_str("    lgt = obj_ctx.createNode('rslight', f'ies_{SAFE_STEM}')\n");
        s.push_str("    if lgt.parm('ies_profile'): lgt.parm('ies_profile').set(ies_full)\n");
        s.push_str("elif ENGINE == 'arnold':\n");
        s.push_str("    lgt = obj_ctx.createNode('arnold_light', f'ies_{SAFE_STEM}')\n");
        s.push_str("    if lgt.parm('ar_light_type'): lgt.parm('ar_light_type').set(7)\n");
        s.push_str("    if lgt.parm('ar_ies_filename'): lgt.parm('ar_ies_filename').set(ies_full)\n");
        s.push_str("else:\n");
        s.push_str("    lgt = obj_ctx.createNode('hlight::2.0', f'ies_{SAFE_STEM}')\n");
        s.push_str("    if lgt.parm('light_texture'): lgt.parm('light_texture').set(ies_full)\n");
        s.push_str("print(f'Asset Bridge: imported Houdini IES {lgt.path()} -> {ies_full}')\n");
        return s;
    }

    if stub.kind.as_deref() == Some("hdri") {
        s.push_str("hdr_full = os.path.join(ASSET_ROOT, MESH_REL)\n");
        s.push_str("obj_ctx = hou.node('/obj')\n");
        s.push_str("if ENGINE == 'redshift':\n");
        s.push_str("    dome = obj_ctx.createNode('rslightdome::2.0', f'hdri_{SAFE_STEM}')\n");
        s.push_str("    if dome.parm('env_map'): dome.parm('env_map').set(hdr_full)\n");
        s.push_str("else:\n");
        s.push_str("    dome = obj_ctx.createNode('envlight', f'hdri_{SAFE_STEM}')\n");
        s.push_str("    if dome.parm('env_map'): dome.parm('env_map').set(hdr_full)\n");
        s.push_str("print(f'Asset Bridge: imported Houdini HDRI {dome.path()} -> {hdr_full}')\n");
        return s;
    }

    if is_sbsar && textures.is_empty() {
        s.push_str("print('Asset Bridge: Houdini does not natively load .sbs/.sbsar and no PBR texture_overrides were found.')\n");
        return s;
    }

    s.push_str("mat_ctx = hou.node('/mat') or hou.node('/obj').createNode('matnet', 'mat')\n");
    s.push_str("sub = mat_ctx.createNode('subnet', MAT_NAME)\n");
    s.push_str("if ENGINE == 'redshift':\n");
    s.push_str("    surf = sub.createNode('redshift::StandardMaterial', 'rs_standard')\n");
    s.push_str("    out = sub.createNode('redshift_material', 'rs_out')\n");
    s.push_str("    out.setInput(0, surf, 0)\n");
    s.push_str("elif ENGINE == 'arnold':\n");
    s.push_str("    surf = sub.createNode('arnold::standard_surface', 'arnold_surface')\n");
    s.push_str("    out = sub.createNode('arnold_material', 'arnold_out')\n");
    s.push_str("    out.setInput(0, surf, 0)\n");
    s.push_str("else:\n");
    s.push_str("    surf = sub.createNode('mtlxstandard_surface', 'mtlx_surface')\n");
    s.push_str("    out = sub.createNode('subnetconnector', 'surface_out')\n");
    s.push_str("    out.parm('connectorkind').set('output')\n");
    s.push_str("    out.parm('parmname').set('surface')\n");
    s.push_str("    out.parm('parmtype').set('surface')\n");
    s.push_str("    out.setInput(0, surf, 0)\n");
    s.push_str("tex_BASE_COLOR = None\n");
    s.push_str("bc_rgb_node = None\n\n");

    let has_explicit_disp = textures.iter().any(|(k, _)| *k == "DISPLACEMENT")
        && !stub.uniform_maps.contains_key("DISPLACEMENT");
    for (key, tex_rel) in textures {
        if *key == "ALPHA" && embedded_alpha {
            s.push_str("if tex_BASE_COLOR is not None:\n");
            s.push_str("    if ENGINE == 'redshift':\n");
            s.push_str("        sp_a = sub.createNode('redshift::ColorSplitter', 'rs_alpha_split')\n");
            s.push_str("        sp_a.setNamedInput('input', tex_BASE_COLOR, 0)\n");
            s.push_str("        surf.setNamedInput('opacity_color', sp_a, 'outa')\n");
            s.push_str("    elif ENGINE == 'arnold':\n");
            s.push_str("        sp_a = sub.createNode('arnold::rgba_to_float', 'arnold_alpha_split')\n");
            s.push_str("        sp_a.parm('mode').set('a')\n");
            s.push_str("        sp_a.setNamedInput('input', tex_BASE_COLOR, 0)\n");
            s.push_str("        surf.setNamedInput('opacity', sp_a, 0)\n");
            s.push_str("    else:\n");
            s.push_str("        tex_BASE_COLOR.parm('signature').set('color4')\n");
            s.push_str("        sp_a = sub.createNode('mtlxseparate4c', 'mtlx_alpha_split')\n");
            s.push_str("        sp_a.setNamedInput('in', tex_BASE_COLOR, 0)\n");
            s.push_str("        comb_bc = sub.createNode('mtlxcombine3', 'mtlx_bc_rgb')\n");
            s.push_str("        comb_bc.setNamedInput('in1', sp_a, 'outr')\n");
            s.push_str("        comb_bc.setNamedInput('in2', sp_a, 'outg')\n");
            s.push_str("        comb_bc.setNamedInput('in3', sp_a, 'outb')\n");
            s.push_str("        bc_rgb_node = comb_bc\n");
            s.push_str("        surf.setNamedInput('base_color', bc_rgb_node, 0)\n");
            s.push_str("        surf.setNamedInput('opacity', sp_a, 'outa')\n\n");
            continue;
        }
        if *key == "HEIGHT" && has_explicit_disp {
            continue;
        }
        if *key == "ORM" {
            s.push_str("tex_ORM = sub.createNode('redshift::TextureSampler' if ENGINE == 'redshift' else ('arnold::image' if ENGINE == 'arnold' else 'mtlximage'), 'tex_ORM')\n");
            s.push_str(&format!(
                "tex_ORM.parm('tex0' if ENGINE == 'redshift' else ('filename' if ENGINE == 'arnold' else 'file')).set(os.path.join(ASSET_ROOT, \"{}\"))\n",
                py_escape(tex_rel)
            ));
            s.push_str("if ENGINE == 'redshift':\n");
            s.push_str("    sp_orm = sub.createNode('redshift::ColorSplitter', 'rs_orm_split')\n");
            s.push_str("    sp_orm.setNamedInput('input', tex_ORM, 0)\n");
            s.push_str("    surf.setNamedInput('refl_roughness', sp_orm, 'outg')\n");
            s.push_str("    surf.setNamedInput('metalness', sp_orm, 'outb')\n");
            s.push_str("elif ENGINE == 'arnold':\n");
            s.push_str("    sp_r = sub.createNode('arnold::rgba_to_float', 'arnold_orm_g')\n");
            s.push_str("    sp_r.parm('mode').set('g')\n");
            s.push_str("    sp_r.setNamedInput('input', tex_ORM, 0)\n");
            s.push_str("    surf.setNamedInput('specular_roughness', sp_r, 0)\n");
            s.push_str("    sp_m = sub.createNode('arnold::rgba_to_float', 'arnold_orm_b')\n");
            s.push_str("    sp_m.parm('mode').set('b')\n");
            s.push_str("    sp_m.setNamedInput('input', tex_ORM, 0)\n");
            s.push_str("    surf.setNamedInput('metalness', sp_m, 0)\n");
            s.push_str("else:\n");
            s.push_str("    tex_ORM.parm('signature').set('color3')\n");
            s.push_str("    sp_orm = sub.createNode('mtlxseparate3c', 'mtlx_orm_split')\n");
            s.push_str("    sp_orm.setNamedInput('in', tex_ORM, 0)\n");
            s.push_str("    surf.setNamedInput('specular_roughness', sp_orm, 'outg')\n");
            s.push_str("    surf.setNamedInput('metalness', sp_orm, 'outb')\n");
            s.push_str("    if bc_rgb_node is not None:\n");
            s.push_str("        ao_mul = sub.createNode('mtlxmultiply', 'mtlx_orm_ao_mul')\n");
            s.push_str("        ao_mul.setNamedInput('in1', bc_rgb_node, 0)\n");
            s.push_str("        ao_mul.setNamedInput('in2', sp_orm, 'outr')\n");
            s.push_str("        bc_rgb_node = ao_mul\n");
            s.push_str("        surf.setNamedInput('base_color', bc_rgb_node, 0)\n\n");
            continue;
        }
        if *key == "AMBIENT_OCLUSION" {
            if let Some(&uniform_val) = stub.uniform_maps.get(*key)
                && uniform_val >= 0.99
            {
                continue;
            }
            s.push_str("tex_AMBIENT_OCLUSION = sub.createNode('redshift::TextureSampler' if ENGINE == 'redshift' else ('arnold::image' if ENGINE == 'arnold' else 'mtlximage'), 'tex_AMBIENT_OCLUSION')\n");
            s.push_str(&format!(
                "tex_AMBIENT_OCLUSION.parm('tex0' if ENGINE == 'redshift' else ('filename' if ENGINE == 'arnold' else 'file')).set(os.path.join(ASSET_ROOT, \"{}\"))\n",
                py_escape(tex_rel)
            ));
            s.push_str("if ENGINE == 'karma':\n");
            s.push_str("    tex_AMBIENT_OCLUSION.parm('signature').set('float')\n");
            s.push_str("    if bc_rgb_node is not None:\n");
            s.push_str("        ao_mul = sub.createNode('mtlxmultiply', 'mtlx_ao_mul')\n");
            s.push_str("        ao_mul.setNamedInput('in1', bc_rgb_node, 0)\n");
            s.push_str("        ao_mul.setNamedInput('in2', tex_AMBIENT_OCLUSION, 0)\n");
            s.push_str("        bc_rgb_node = ao_mul\n");
            s.push_str("        surf.setNamedInput('base_color', bc_rgb_node, 0)\n\n");
            continue;
        }
        if let Some(&uniform_val) = stub.uniform_maps.get(*key) {
            match (*key, engine) {
                ("METALLIC", _) => {
                    s.push_str(&format!("surf.parm('metalness').set({:.4})\n", uniform_val));
                    continue;
                }
                ("ROUGHNESS", "redshift") => {
                    s.push_str(&format!("surf.parm('refl_roughness').set({:.4})\n", uniform_val));
                    continue;
                }
                ("ROUGHNESS", _) => {
                    s.push_str(&format!("surf.parm('specular_roughness').set({:.4})\n", uniform_val));
                    continue;
                }
                ("ALPHA", _) if uniform_val >= 0.99 => continue,
                ("DISPLACEMENT" | "HEIGHT", _) => continue,
                _ => {}
            }
        }
        if *key == "NORMAL" && engine == "redshift" {
            s.push_str(&format!(
                "nmap_rs = sub.createNode('redshift::NormalMap', 'rs_normal')\nnmap_rs.parm('tex0').set(os.path.join(ASSET_ROOT, \"{}\"))\n",
                py_escape(tex_rel)
            ));
            if detect_normal_format(tex_rel) == "dx" {
                s.push_str("if nmap_rs.parm('flip_y'): nmap_rs.parm('flip_y').set(1)\n");
            }
            s.push_str("surf.setNamedInput('bump_input', nmap_rs, 0)\n");
            continue;
        }
        let is_color = *key == "BASE_COLOR" || *key == "EMISSION";
        let sig = if is_color { "color3" } else { "float" };
        s.push_str(&format!(
            "tex_{key} = sub.createNode('redshift::TextureSampler' if ENGINE == 'redshift' else ('arnold::image' if ENGINE == 'arnold' else 'mtlximage'), 'tex_{key}')\n"
        ));
        s.push_str(&format!(
            "tex_{key}.parm('tex0' if ENGINE == 'redshift' else ('filename' if ENGINE == 'arnold' else 'file')).set(os.path.join(ASSET_ROOT, \"{}\"))\n",
            py_escape(tex_rel)
        ));
        s.push_str(&format!("if ENGINE == 'karma':\n    tex_{key}.parm('signature').set('{sig}')\n"));
        match *key {
            "BASE_COLOR" => {
                s.push_str("bc_rgb_node = tex_BASE_COLOR\n");
                s.push_str("surf.setNamedInput('base_color', tex_BASE_COLOR, 0)\n");
            }
            "ROUGHNESS" => s.push_str("surf.setNamedInput('refl_roughness' if ENGINE == 'redshift' else 'specular_roughness', tex_ROUGHNESS, 0)\n"),
            "METALLIC" => s.push_str("surf.setNamedInput('metalness', tex_METALLIC, 0)\n"),
            "NORMAL" => {
                let is_dx = detect_normal_format(tex_rel) == "dx";
                s.push_str("if ENGINE == 'arnold':\n");
                s.push_str("    nmap = sub.createNode('arnold::normal_map', 'arnold_normal')\n");
                if is_dx {
                    s.push_str("    nmap.parm('invert_y').set(1)\n");
                }
                s.push_str("    nmap.setNamedInput('input', tex_NORMAL, 0)\n");
                s.push_str("    surf.setNamedInput('normal', nmap, 0)\n");
                s.push_str("else:\n");
                s.push_str("    nmap = sub.createNode('mtlxnormalmap', 'mtlx_normal')\n");
                s.push_str("    tex_NORMAL.parm('signature').set('vector3')\n");
                if is_dx {
                    s.push_str("    sp_n = sub.createNode('mtlxseparate3c', 'mtlx_n_sep')\n");
                    s.push_str("    sp_n.setNamedInput('in', tex_NORMAL, 0)\n");
                    s.push_str("    inv_g = sub.createNode('mtlxsubtract', 'mtlx_n_inv_g')\n");
                    s.push_str("    inv_g.parm('in1').set(1.0)\n");
                    s.push_str("    inv_g.setNamedInput('in2', sp_n, 'outg')\n");
                    s.push_str("    comb_n = sub.createNode('mtlxcombine3', 'mtlx_n_comb')\n");
                    s.push_str("    comb_n.setNamedInput('in1', sp_n, 'outr')\n");
                    s.push_str("    comb_n.setNamedInput('in2', inv_g, 0)\n");
                    s.push_str("    comb_n.setNamedInput('in3', sp_n, 'outb')\n");
                    s.push_str("    nmap.setNamedInput('in', comb_n, 0)\n");
                } else {
                    s.push_str("    nmap.setNamedInput('in', tex_NORMAL, 0)\n");
                }
                s.push_str("    surf.setNamedInput('normal', nmap, 0)\n");
            }
            "ALPHA" => s.push_str("surf.setNamedInput('opacity_color' if ENGINE == 'redshift' else 'opacity', tex_ALPHA, 0)\n"),
            "EMISSION" => s.push_str("surf.setNamedInput('emission_color', tex_EMISSION, 0)\n"),
            "DISPLACEMENT" | "HEIGHT" => {
                s.push_str("if ENGINE == 'redshift':\n");
                s.push_str("    disp = sub.createNode('redshift::Displacement', 'rs_disp')\n");
                s.push_str(&format!("    disp.setNamedInput('texMap', tex_{key}, 0)\n"));
                s.push_str("    out.setInput(1, disp, 0)\n");
                s.push_str("elif ENGINE == 'arnold':\n");
                s.push_str(&format!("    out.setInput(1, tex_{key}, 0)\n"));
                s.push_str("else:\n");
                s.push_str("    disp = sub.createNode('mtlxdisplacement', 'mtlx_disp')\n");
                s.push_str(&format!("    disp.setNamedInput('displacement', tex_{key}, 0)\n"));
                s.push_str("    disp_out = sub.createNode('subnetconnector', 'disp_out')\n");
                s.push_str("    disp_out.parm('connectorkind').set('output')\n");
                s.push_str("    disp_out.parm('parmname').set('displacement')\n");
                s.push_str("    disp_out.parm('parmtype').set('displacement')\n");
                s.push_str("    disp_out.setInput(0, disp, 0)\n");
            }
            _ => {}
        }
    }

    s.push_str("\nsub.layoutChildren()\n");
    if !is_sbsar {
        s.push_str("mesh_full = os.path.join(ASSET_ROOT, MESH_REL)\n");
        s.push_str("if os.path.isfile(mesh_full) and mesh_full.lower().endswith((\".fbx\", \".obj\", \".bgeo\", \".bgeo.sc\", \".abc\", \".usd\", \".usda\", \".usdc\", \".usdz\")):\n");
        s.push_str("    geo = hou.node('/obj').createNode('geo', SAFE_STEM)\n");
        s.push_str("    if mesh_full.lower().endswith((\".usd\", \".usda\", \".usdc\", \".usdz\")):\n");
        s.push_str("        u = geo.createNode('usdimport', 'usd_import')\n");
        s.push_str("        u.parm('filepath1').set(mesh_full)\n");
        s.push_str("    else:\n");
        s.push_str("        f = geo.createNode('file', 'asset_file')\n");
        s.push_str("        f.parm('file').set(mesh_full)\n");
        s.push_str("    geo.parm('shop_materialpath').set(sub.path())\n");
    }
    s.push_str("print(f'Asset Bridge: created Houdini material {sub.path()} ({ENGINE})')\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_dcc_node_name() {
        assert_eq!(sanitize_dcc_node_name("01_rock-wall.4k"), "_01_rock_wall_4k");
        assert_eq!(sanitize_dcc_node_name("  oak table "), "oak_table");
        assert_eq!(sanitize_dcc_node_name("---"), "asset");
    }

    #[test]
    fn test_embedded_basecolor_alpha_wiring_across_dccs() {
        let base = std::env::temp_dir().join(format!("ab_alpha_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let bc_path = base.join("leaf_basecolor.png");
        let img = image::RgbaImage::from_fn(8, 8, |x, _| {
            if x < 4 {
                image::Rgba([40, 160, 40, 255])
            } else {
                image::Rgba([40, 160, 40, 0])
            }
        });
        img.save(&bc_path).unwrap();

        let overrides = crate::discover_textures(&base.join("leaf.fbx"), &base);
        assert_eq!(overrides.get("BASE_COLOR").map(String::as_str), Some("leaf_basecolor.png"));
        assert_eq!(overrides.get("ALPHA").map(String::as_str), Some("leaf_basecolor.png"));

        let stub = AssetStub {
            mesh: "leaf.fbx".to_string(),
            relative_path: "leaf.fbx".to_string(),
            material_type: "foliage".to_string(),
            texture_overrides: overrides,
            base_color_has_alpha: true,
            ..Default::default()
        };

        let bl = generate_script_with_engine(&stub, "blender", None, "standard");
        assert!(bl.contains("tex_BASE_COLOR.outputs['Alpha'], principled.inputs['Alpha']"));

        let maya = generate_script_with_engine(&stub, "maya", None, "arnold");
        assert!(maya.contains("aiStandardSurface"));
        assert!(maya.contains("baseColor"));

        let hou = generate_script_with_engine(&stub, "houdini", None, "karma");
        assert!(hou.contains("mtlxstandard_surface"));
        assert!(hou.contains("mtlximage"));

        let ue = generate_script_with_engine(&stub, "unreal", None, "standard");
        assert!(ue.contains("M_AB_Master_Masked"));
        assert!(ue.contains("UseBaseColorAlpha"));

        let rs = generate_script_with_engine(&stub, "cinema4d", None, "redshift");
        assert!(rs.contains("colorsplitter.outa"));
        assert!(rs.contains("opacity_color"));

        let arn = generate_script_with_engine(&stub, "cinema4d", None, "arnold");
        assert!(arn.contains("com.autodesk.arnold.nodespace"));
        assert!(arn.contains("\"opacity\""));

        let oct = generate_script_with_engine(&stub, "cinema4d", None, "octane");
        assert!(oct.contains("OCT_MAT_OPACITY_LINK"));
        assert!(oct.contains("IMAGETEXTURE_MODE"));

        let std_c4d = generate_script_with_engine(&stub, "cinema4d", None, "standard");
        assert!(std_c4d.contains("MATERIAL_ALPHA_IMAGEALPHA"));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_c4d_vdb_and_displacement_wiring() {
        let vdb_stub = AssetStub {
            kind: Some("volume".to_string()),
            mesh: "smoke.vdb".to_string(),
            relative_path: "smoke.vdb".to_string(),
            ..Default::default()
        };
        let c4d_arn = generate_script_with_engine(&vdb_stub, "cinema4d", None, "arnold");
        assert!(c4d_arn.contains("arnold_volume"));
        assert!(c4d_arn.contains("Oarnold_volume"));

        let c4d_oct = generate_script_with_engine(&vdb_stub, "cinema4d", None, "octane");
        assert!(c4d_oct.contains("OctaneVolume"));

        let c4d_rs = generate_script_with_engine(&vdb_stub, "cinema4d", None, "redshift");
        assert!(c4d_rs.contains("Orsvolume"));

        let mut tex_overrides = std::collections::HashMap::new();
        tex_overrides.insert("BASE_COLOR".to_string(), "brick_albedo.png".to_string());
        tex_overrides.insert("DISPLACEMENT".to_string(), "brick_disp.exr".to_string());
        let disp_stub = AssetStub {
            mesh: "brick.fbx".to_string(),
            relative_path: "brick.fbx".to_string(),
            material_type: "brick".to_string(),
            texture_overrides: tex_overrides,
            ..Default::default()
        };

        let bl = generate_script_with_engine(&disp_stub, "blender", None, "standard");
        assert!(bl.contains("ShaderNodeDisplacement"));
        assert!(bl.contains("output_node.inputs['Displacement']"));

        let ue = generate_script_with_engine(&disp_stub, "unreal", None, "standard");
        assert!(ue.contains("HeightMap"));
        assert!(ue.contains("UseHeightMap"));

        let maya = generate_script_with_engine(&disp_stub, "maya", None, "arnold");
        assert!(maya.contains("displacementShader"));

        let hou_karma = generate_script_with_engine(&disp_stub, "houdini", None, "karma");
        assert!(hou_karma.contains("mtlxdisplacement"));

        let hou_rs = generate_script_with_engine(&disp_stub, "houdini", None, "redshift");
        assert!(hou_rs.contains("redshift::Displacement"));

        // Constant displacement map in uniform_maps should be skipped.
        let mut uniform_maps = std::collections::HashMap::new();
        uniform_maps.insert("DISPLACEMENT".to_string(), 0.5_f32);
        let const_disp_stub = AssetStub {
            uniform_maps,
            ..disp_stub
        };
        let bl_const = generate_script_with_engine(&const_disp_stub, "blender", None, "standard");
        assert!(!bl_const.contains("ShaderNodeDisplacement"));
        let maya_const = generate_script_with_engine(&const_disp_stub, "maya", None, "arnold");
        assert!(!maya_const.contains("displacementShader"));
        let hou_const = generate_script_with_engine(&const_disp_stub, "houdini", None, "karma");
        assert!(!hou_const.contains("mtlxdisplacement"));
    }

    #[test]
    fn test_usd_dcc_import_scripts() {
        for ext in ["usd", "usda", "usdc"] {
            let stub = AssetStub {
                kind: Some("model".to_string()),
                mesh: format!("Props/hero_rock.{ext}"),
                relative_path: format!("Props/hero_rock.{ext}"),
                material_type: "stone".to_string(),
                ..Default::default()
            };

            let bl = generate_script_with_engine(&stub, "blender", None, "standard");
            assert!(bl.contains("bpy.ops.wm.usd_import(filepath=mesh_path)"), "Blender missing USD import for .{ext}");

            let c4d = generate_script_with_engine(&stub, "cinema4d", None, "redshift");
            assert!(c4d.contains("documents.MergeDocument(doc, mesh_path"), "C4D missing MergeDocument for .{ext}");
            assert!(c4d.contains(&format!("\".{ext}\"")), "C4D missing .{ext} extension check");

            let maya = generate_script_with_engine(&stub, "maya", None, "arnold");
            assert!(maya.contains("mayaUSDImport"), "Maya missing mayaUSDImport for .{ext}");
            assert!(maya.contains("cmds.file(mesh_full, i=True"), "Maya missing cmds.file fallback for .{ext}");

            let hou = generate_script_with_engine(&stub, "houdini", None, "karma");
            assert!(hou.contains("createNode('usdimport', 'usd_import')"), "Houdini missing usdimport SOP for .{ext}");
            assert!(hou.contains("u.parm('filepath1').set(mesh_full)"), "Houdini missing filepath1 for .{ext}");

            let ue = generate_script_with_engine(&stub, "unreal", None, "standard");
            assert!(ue.contains("unreal.AssetImportTask()"), "Unreal missing AssetImportTask for .{ext}");
            assert!(ue.contains(&format!("\".{ext}\"")), "Unreal missing .{ext} extension check");
        }
    }
}
