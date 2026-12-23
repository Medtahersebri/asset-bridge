import { useEffect, useState } from "react";
import { IconPlus, IconTrash } from "@tabler/icons-react";
import { fetchMaterialTypes, loadSettings, saveMaterialTypes, TypeMapConfig } from "@/utils/tauri";

const MAP_LABELS: Record<string, string> = {
  BASE_COLOR: "Color",
  ROUGHNESS: "Roughness",
  NORMAL: "Normal",
  METALLIC: "Metalness",
  AMBIENT_OCLUSION: "AO",
  TRANSMISSION_WEIGHT: "Transmission",
};

export function MaterialLibraryPage() {
  const settings = loadSettings();
  const [config, setConfig] = useState<TypeMapConfig | null>(null);
  const [search, setSearch] = useState("");
  const [showAdd, setShowAdd] = useState(false);
  const [newName, setNewName] = useState("");
  const [newNotes, setNewNotes] = useState("");
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    fetchMaterialTypes(settings.defaultTypeMap)
      .then(setConfig)
      .catch((err: unknown) => {
        setError(err instanceof Error ? err.message : "Failed to load material categories");
      });
  }, [settings.defaultTypeMap]);

  const materials = config
    ? Object.entries(config.material_types).map(([id, def]) => ({
        id,
        inputs: Object.keys(def.inputs),
        notes: def.notes ?? "",
      }))
    : [];

  const filtered = materials.filter((m) => m.id.toLowerCase().includes(search.toLowerCase()));

  const persist = async (next: TypeMapConfig) => {
    setError(null);
    setConfig(next);
    try {
      await saveMaterialTypes(settings.defaultTypeMap, next);
    } catch (err: unknown) {
      setError(err instanceof Error ? err.message : "Failed to save material categories");
    }
  };

  const handleAdd = async () => {
    if (!newName.trim() || !config) return;
    const id = newName.trim().toLowerCase().replace(/\s+/g, "_");
    await persist({
      ...config,
      material_types: {
        ...config.material_types,
        [id]: {
          shader: "principled_bsdf",
          inputs: { BASE_COLOR: "$BASE_COLOR", ROUGHNESS: "$ROUGHNESS", NORMAL: "$NORMAL" },
          notes: newNotes.trim() || null,
        },
      },
    });
    setNewName("");
    setNewNotes("");
    setShowAdd(false);
  };

  return (
    <div className="h-full overflow-y-auto bg-[#0a0b0d]">
      <div className="p-6 space-y-5">
        <div className="flex items-center justify-between gap-3">
          <div>
            <h1 className="text-base font-medium text-zinc-100">Material Categories</h1>
            <p className="text-xs text-zinc-500">Presets used to automatically organize scanned folders</p>
          </div>
          <button
            type="button"
            onClick={() => setShowAdd(!showAdd)}
            className="px-3.5 py-1.5 bg-zinc-100 hover:bg-white text-zinc-950 rounded-md text-xs font-medium flex items-center gap-1.5"
          >
            <IconPlus size={14} />
            New Category
          </button>
        </div>

        {error && (
          <div className="p-2.5 rounded-md bg-red-950/60 border border-red-800/60 text-red-300 text-xs">
            {error}
          </div>
        )}

        {showAdd && (
          <div className="p-4 rounded-lg border border-white/[0.08] bg-[#121419] space-y-3 max-w-lg">
            <input
              type="text"
              value={newName}
              onChange={(e) => setNewName(e.target.value)}
              placeholder="Category name (e.g. concrete)"
              className="w-full px-3 py-2 border rounded-md text-sm"
            />
            <input
              type="text"
              value={newNotes}
              onChange={(e) => setNewNotes(e.target.value)}
              placeholder="Short description"
              className="w-full px-3 py-2 border rounded-md text-sm"
            />
            <div className="flex justify-end gap-2">
              <button
                type="button"
                onClick={() => setShowAdd(false)}
                className="px-3 py-1.5 rounded-md text-xs text-zinc-400 hover:text-zinc-200 hover:bg-white/[0.05]"
              >
                Cancel
              </button>
              <button
                type="button"
                onClick={handleAdd}
                className="px-3.5 py-1.5 bg-zinc-100 hover:bg-white text-zinc-950 rounded-md text-xs font-medium"
              >
                Save
              </button>
            </div>
          </div>
        )}

        <input
          type="text"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
          placeholder="Filter categories..."
          className="w-64 px-3 py-1.5 border rounded-md text-xs"
        />

        <div className="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-3.5">
          {filtered.map((mat) => (
            <div key={mat.id} className="p-4 rounded-lg border border-white/[0.06] bg-[#121419] space-y-2.5">
              <div className="flex items-center justify-between">
                <span className="text-sm font-medium text-zinc-100 capitalize">{mat.id}</span>
                {mat.id !== config?.defaults.fallback && (
                  <button
                    type="button"
                    aria-label={`Delete ${mat.id}`}
                    onClick={async () => {
                      if (!config) return;
                      const next = { ...config.material_types };
                      delete next[mat.id];
                      await persist({ ...config, material_types: next });
                    }}
                    className="text-zinc-500 hover:text-red-400 p-1"
                  >
                    <IconTrash size={14} />
                  </button>
                )}
              </div>
              {mat.notes && <p className="text-xs text-zinc-400">{mat.notes}</p>}
              <div className="flex flex-wrap gap-1.5">
                {mat.inputs.map((inp) => (
                  <span
                    key={inp}
                    className="px-2 py-0.5 rounded bg-white/[0.04] border border-white/[0.07] text-[11px] text-zinc-300"
                  >
                    {MAP_LABELS[inp] || inp}
                  </span>
                ))}
              </div>
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}
