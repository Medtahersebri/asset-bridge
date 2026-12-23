@tool
extends EditorPlugin

const POLL_INTERVAL := 1.0
var _elapsed := 0.0
var _imported_total := 0


func _get_bridge_home() -> String:
	var home := OS.get_environment("USERPROFILE")
	if home.is_empty():
		home = OS.get_environment("HOME")
	return home.path_join(".asset_bridge")


func _get_inbox_dir() -> String:
	return _get_bridge_home().path_join("inbox").path_join("godot")


func _get_status_file() -> String:
	return _get_bridge_home().path_join("status").path_join("godot.json")


func _enter_tree() -> void:
	print("Asset Bridge: Godot 4 live inbox watcher started.")


func _process(delta: float) -> void:
	_elapsed += delta
	if _elapsed < POLL_INTERVAL:
		return
	_elapsed = 0.0
	sync_now()


func sync_now() -> int:
	var inbox := _get_inbox_dir()
	var dir := DirAccess.open(inbox)
	if dir == null:
		return 0

	var files: PackedStringArray = []
	dir.list_dir_begin()
	var fname := dir.get_next()
	while not fname.is_empty():
		if not dir.current_is_dir() and fname.ends_with("_godot.gd"):
			files.append(fname)
		fname = dir.get_next()
	dir.list_dir_end()
	files.sort()

	if files.is_empty():
		return 0

	var count := 0
	for name in files:
		var full_path := inbox.path_join(name)
		var f := FileAccess.open(full_path, FileAccess.READ)
		if f == null:
			continue
		var code := f.get_as_text()
		f.close()

		var script := GDScript.new()
		script.source_code = code
		var err := script.reload()
		if err == OK:
			var job = script.new()
			if job != null and job.has_method("run"):
				job.run(get_editor_interface())
			DirAccess.remove_absolute(full_path)
			_imported_total += 1
			count += 1
			_write_status(name.replace("_godot.gd", ""), "")
		else:
			var failed_dir := inbox.path_join("_failed")
			DirAccess.make_dir_recursive_absolute(failed_dir)
			DirAccess.rename_absolute(full_path, failed_dir.path_join(name))
			_write_status("", "GDScript compile error (" + str(err) + ") in " + name)
	return count


func _write_status(last_asset: String, last_error: String) -> void:
	var status_path := _get_status_file()
	DirAccess.make_dir_recursive_absolute(status_path.get_base_dir())
	var payload := {
		"last_sync": Time.get_datetime_string_from_system(),
		"last_asset": null if last_asset.is_empty() else last_asset,
		"last_error": null if last_error.is_empty() else last_error,
		"imported_total": _imported_total,
	}
	var wf := FileAccess.open(status_path, FileAccess.WRITE)
	if wf != null:
		wf.store_string(JSON.stringify(payload, "  "))
		wf.close()
