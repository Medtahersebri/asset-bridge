import { useState } from "react";
import { IconFolder, IconLoader2, IconPlus, IconX } from "@tabler/icons-react";
import { addLibrarySource, JobStatus, loadSettings, pickFolder } from "@/utils/tauri";
import { FolderPickerModal } from "@/components/FolderPickerModal";

interface AddToLibraryModalProps {
  open: boolean;
  onClose: () => void;
  onAdded: (job: JobStatus) => void;
}

export function AddToLibraryModal({ open, onClose, onAdded }: AddToLibraryModalProps) {
  const settings = loadSettings();
  const [path, setPath] = useState("");
  const [name, setName] = useState("");
  const [tagsInput, setTagsInput] = useState("");
  const [scanning, setScanning] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [pickerOpen, setPickerOpen] = useState(false);

  if (!open) return null;

  const handleBrowse = async () => {
    try {
      const selected = await pickFolder(path);
      if (selected) {
        setPath(selected);
        if (!name) {
          setName(selected.split(/[/\\]/).filter(Boolean).pop() || "My Assets");
        }
      }
      return;
    } catch {
      // Fallback to in-app folder picker if native dialog is unavailable
    }
    setPickerOpen(true);
  };

  const handleSubmit = async () => {
    if (!path.trim()) {
      setError("Please choose a folder first.");
      return;
    }
    setScanning(true);
    setError(null);
    try {
      const tags = tagsInput
        .split(",")
        .map((t) => t.trim().toLowerCase())
        .filter(Boolean);
      const job = await addLibrarySource({
        name: name.trim() || path.split(/[/\\]/).filter(Boolean).pop() || "My Assets",
        path: path.trim(),
        tags,
        typeMap: settings.defaultTypeMap,
      });
      onAdded(job);
      setPath("");
      setName("");
      setTagsInput("");
      onClose();
    } catch (err: any) {
      setError(err?.message || "Could not scan this folder.");
    } finally {
      setScanning(false);
    }
  };

  return (
    <>
      <div className="fixed inset-0 bg-black/75 backdrop-blur-sm flex items-center justify-center z-40" onClick={onClose}>
        <div
          className="bg-[#121419] rounded-lg border border-white/[0.08] shadow-2xl w-full max-w-md overflow-hidden"
          onClick={(e) => e.stopPropagation()}
        >
          <div className="flex items-center justify-between px-5 py-3.5 border-b border-white/[0.06]">
            <div>
              <h3 className="text-sm font-medium text-zinc-100">Add Folder to Library</h3>
              <p className="text-xs text-zinc-500">Import your local 3D models, materials, HDRIs & sequences</p>
            </div>
            <button type="button" onClick={onClose} className="text-zinc-500 hover:text-zinc-200 p-1">
              <IconX size={16} />
            </button>
          </div>

          <div className="p-5 space-y-4">
            <div>
              <label className="block text-xs text-zinc-400 mb-1.5">Folder Location</label>
              <div className="flex gap-2">
                <input
                  type="text"
                  value={path}
                  onChange={(e) => setPath(e.target.value)}
                  placeholder="E:/Assets/Greyscalegorilla"
                  className="flex-1 px-3 py-2 border rounded-md text-sm"
                />
                <button
                  type="button"
                  onClick={handleBrowse}
                  className="px-3 py-2 bg-white/[0.05] hover:bg-white/[0.09] border border-white/[0.08] rounded-md text-xs font-medium text-zinc-200 flex items-center gap-1.5"
                >
                  <IconFolder size={15} />
                  Browse
                </button>
              </div>
            </div>

            <div>
              <label className="block text-xs text-zinc-400 mb-1.5">Collection Name</label>
              <input
                type="text"
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder="e.g. Superellipse Metals"
                className="w-full px-3 py-2 border rounded-md text-sm"
              />
            </div>

            <div>
              <label className="block text-xs text-zinc-400 mb-1.5">Tags (optional, comma-separated)</label>
              <input
                type="text"
                value={tagsInput}
                onChange={(e) => setTagsInput(e.target.value)}
                placeholder="e.g. 4k, metal, studio"
                className="w-full px-3 py-2 border rounded-md text-sm"
              />
            </div>

            {error && (
              <div className="p-2.5 rounded bg-red-950/60 border border-red-800/60 text-red-300 text-xs">{error}</div>
            )}
          </div>

          <div className="px-5 py-3 bg-[#0f1014] border-t border-white/[0.06] flex justify-end gap-2">
            <button
              type="button"
              onClick={onClose}
              className="px-3 py-1.5 rounded-md text-xs text-zinc-400 hover:text-zinc-200 hover:bg-white/[0.05]"
            >
              Cancel
            </button>
            <button
              type="button"
              onClick={handleSubmit}
              disabled={scanning || !path.trim()}
              className="px-4 py-1.5 rounded-md text-xs font-medium bg-zinc-100 hover:bg-white disabled:opacity-40 text-zinc-950 flex items-center gap-1.5"
            >
              {scanning ? (
                <>
                  <IconLoader2 size={14} className="animate-spin" />
                  Scanning...
                </>
              ) : (
                <>
                  <IconPlus size={14} />
                  Add to Library
                </>
              )}
            </button>
          </div>
        </div>
      </div>

      <FolderPickerModal
        open={pickerOpen}
        initialPath={path}
        onClose={() => setPickerOpen(false)}
        onSelect={(selected) => {
          setPath(selected);
          if (!name) {
            setName(selected.split(/[/\\]/).filter(Boolean).pop() || "My Assets");
          }
        }}
      />
    </>
  );
}
