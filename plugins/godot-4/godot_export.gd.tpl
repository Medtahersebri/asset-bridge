@tool
extends RefCounted

const ASSET_ROOT := "{{ASSET_ROOT}}"
const MESH_REL := "{{MESH_REL}}"
const MAT_NAME := "{{MAT_NAME}}"
const ENGINE := "{{ENGINE}}"

const TEX_BASE_COLOR := "{{BASE_COLOR}}"
const TEX_ROUGHNESS := "{{ROUGHNESS}}"
const TEX_NORMAL := "{{NORMAL}}"
const TEX_METALLIC := "{{METALLIC}}"
const TEX_HEIGHT := "{{HEIGHT}}"
const TEX_ALPHA := "{{ALPHA}}"
const TEX_EMISSION := "{{EMISSION}}"


func _copy_to_project(rel_path: String, dest_dir: String) -> String:
	if rel_path.is_empty():
		return ""
	var src := ASSET_ROOT.path_join(rel_path)
	if not FileAccess.file_exists(src):
		return ""
	var dst := dest_dir.path_join(src.get_file())
	DirAccess.copy_absolute(src, ProjectSettings.globalize_path(dst))
	return dst


func run(editor_interface: EditorInterface) -> void:
	var dest_dir := "res://AssetBridge/" + MAT_NAME
	DirAccess.make_dir_recursive_absolute(ProjectSettings.globalize_path(dest_dir))

	var bc_res := _copy_to_project(TEX_BASE_COLOR, dest_dir)
	var rgh_res := _copy_to_project(TEX_ROUGHNESS, dest_dir)
	var nrm_res := _copy_to_project(TEX_NORMAL, dest_dir)
	var met_res := _copy_to_project(TEX_METALLIC, dest_dir)
	var hgt_res := _copy_to_project(TEX_HEIGHT, dest_dir)
	var em_res := _copy_to_project(TEX_EMISSION, dest_dir)
	var mesh_res := _copy_to_project(MESH_REL, dest_dir)

	var fs := editor_interface.get_resource_filesystem()
	fs.scan()

	var mat := StandardMaterial3D.new()
	mat.resource_name = MAT_NAME

	if not bc_res.is_empty() and ResourceLoader.exists(bc_res):
		mat.albedo_texture = ResourceLoader.load(bc_res)
	if not rgh_res.is_empty() and ResourceLoader.exists(rgh_res):
		mat.roughness_texture = ResourceLoader.load(rgh_res)
	if not nrm_res.is_empty() and ResourceLoader.exists(nrm_res):
		mat.normal_enabled = true
		mat.normal_texture = ResourceLoader.load(nrm_res)
	if not met_res.is_empty() and ResourceLoader.exists(met_res):
		mat.metallic = 1.0
		mat.metallic_texture = ResourceLoader.load(met_res)
	if not hgt_res.is_empty() and ResourceLoader.exists(hgt_res):
		mat.heightmap_enabled = true
		mat.heightmap_texture = ResourceLoader.load(hgt_res)
	if not em_res.is_empty() and ResourceLoader.exists(em_res):
		mat.emission_enabled = true
		mat.emission_texture = ResourceLoader.load(em_res)
	if not TEX_ALPHA.is_empty():
		mat.transparency = BaseMaterial3D.TRANSPARENCY_ALPHA_SCISSOR

	var mat_path := dest_dir.path_join(MAT_NAME + ".tres")
	ResourceSaver.save(mat, mat_path)
	print("Asset Bridge: imported Godot 4 material ", mat_path, " (mesh=", mesh_res, ", engine=", ENGINE, ")")
