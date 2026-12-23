import { useEffect, useState } from "react";
import { IconArrowUp, IconFolder, IconX } from "@tabler/icons-react";
import { listDirs, ListDirsResponse } from "@/utils/tauri";

interface FolderPickerModalProps {
  open: boolean;
  initialPath?: string;
  onClose: () => void;
  onSelect: (path: string) => void;
}

export function FolderPickerModal({ open, initialPath = "", onClose, onSelect }: FolderPickerModalProps) {
  const [data, setData] = useState<ListDirsResponse>({ current: "", parent: null, dirs: [] });
  const [loading, setLoading] = useState(false);

  const load = async (target: string) => {
    setLoading(true);
    try {
      const res = await listDirs(target);
      setData(res);
    } catch (err) {
      console.error(err);
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    if (open) load(initialPath);
  }, [open, initialPath]);

  if (!open) return null;

  return (
    <div className="fixed inset-0 bg-black/75 backdrop-blur-sm flex items-center justify-center z-50" onClick={onClose}>
      <div
        className="bg-[#121419] rounded-lg border border-white/[0.08] shadow-2xl w-full max-w-lg overflow-hidden"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center justify-between px-4 py-3 border-b border-white/[0.06]">
          <h3 className="text-sm font-medium text-zinc-100">Choose Folder</h3>
          <button type="button" onClick={onClose} className="text-zinc-500 hover:text-zinc-200 p-1">
            <IconX size={16} />
          </button>
        </div>

        <div className="px-4 py-2 bg-[#0c0d10] border-b border-white/[0.06] flex items-center gap-2">
          {data.parent !== null && (
            <button
              type="button"
              onClick={() => load(data.parent || "")}
              className="px-2 py-1 rounded-md bg-white/[0.05] border border-white/[0.08] text-xs text-zinc-200 hover:bg-white/[0.09] flex items-center gap-1"
            >
              <IconArrowUp size={13} />
              Up
            </button>
          )}
          <span className="text-xs text-zinc-400 truncate flex-1">{data.current || "Drives"}</span>
        </div>

        <div className="max-h-72 overflow-y-auto divide-y divide-white/[0.05]">
          {loading ? (
            <div className="p-6 text-center text-xs text-zinc-500">Loading folders...</div>
          ) : data.dirs.length === 0 ? (
            <div className="p-6 text-center text-xs text-zinc-500">No subfolders here</div>
          ) : (
            data.dirs.map((dir) => (
              <button
                key={dir.path}
                type="button"
                onClick={() => load(dir.path)}
                className="w-full px-4 py-2.5 text-left flex items-center gap-2.5 hover:bg-white/[0.04] text-sm text-zinc-200"
              >
                <IconFolder size={16} className="text-amber-400 shrink-0" />
                <span className="truncate">{dir.name}</span>
              </button>
            ))
          )}
        </div>

        <div className="px-4 py-3 border-t border-white/[0.06] bg-[#0f1014] flex items-center justify-end gap-2">
          <button
            type="button"
            onClick={onClose}
            className="px-3 py-1.5 rounded-md text-xs text-zinc-400 hover:text-zinc-200 hover:bg-white/[0.05]"
          >
            Cancel
          </button>
          <button
            type="button"
            disabled={!data.current}
            onClick={() => {
              onSelect(data.current);
              onClose();
            }}
            className="px-4 py-1.5 rounded-md text-xs font-medium bg-zinc-100 hover:bg-white disabled:opacity-40 text-zinc-950"
          >
            Select Folder
          </button>
        </div>
      </div>
    </div>
  );
}
