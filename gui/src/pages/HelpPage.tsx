import { useNavigate } from "react-router-dom";
import { IconPlayerPlay } from "@tabler/icons-react";

export function HelpPage() {
  const navigate = useNavigate();

  const handleReplayTutorial = () => {
    try {
      localStorage.removeItem("ab_tutorial_dismissed");
    } catch {
      // ignore storage errors
    }
    navigate("/?tutorial=1");
  };

  return (
    <div className="h-full overflow-y-auto bg-[#0a0b0d]">
      <div className="p-6 max-w-2xl space-y-5">
        <div className="flex items-start justify-between gap-4">
          <div>
            <h1 className="text-base font-medium text-zinc-100">How Asset Bridge Works</h1>
            <p className="text-xs text-zinc-500">
              Offline-first library for local 3D models, PBR materials, HDRIs, Substance graphs, and Unreal packs
            </p>
          </div>
          <button
            type="button"
            onClick={handleReplayTutorial}
            className="px-3 py-1.5 rounded-md bg-white/[0.06] hover:bg-white/[0.12] border border-white/[0.1] text-xs font-medium text-zinc-100 flex items-center gap-1.5 shrink-0"
          >
            <IconPlayerPlay size={13} />
            Replay Onboarding Tutorial
          </button>
        </div>

        <div className="space-y-3">
          <div className="p-4 rounded-lg border border-white/[0.06] bg-[#121419] space-y-1.5">
            <h2 className="text-sm font-medium text-zinc-100">1. Add a Folder</h2>
            <p className="text-xs text-zinc-400 leading-relaxed">
              Click <strong>Add Folder</strong> in the Library, choose a local or network folder, name the collection, and optionally add tags. Asset Bridge indexes 3D meshes (<code>.fbx</code>, <code>.obj</code>, <code>.glb</code>, <code>.gltf</code>, <code>.stl</code>, <code>.blend</code>), PBR material sets, HDRIs (<code>.hdr</code>, <code>.exr</code>), gobos, image sequences, Substance materials (<code>.sbs</code>, <code>.sbsar</code>), Unreal Engine packs (<code>.uasset</code>, <code>.umap</code>, <code>.uproject</code>), OpenVDB volumes (<code>.vdb</code>), and IES light profiles (<code>.ies</code>).
            </p>
          </div>

          <div className="p-4 rounded-lg border border-white/[0.06] bg-[#121419] space-y-1.5">
            <h2 className="text-sm font-medium text-zinc-100">2. Inspect, Preview &amp; Organize</h2>
            <p className="text-xs text-zinc-400 leading-relaxed">
              Click any card to inspect interactive WebGL2 3D material spheres, 3D mesh previews (<code>.obj</code>, <code>.glb</code>, <code>.gltf</code>, <code>.stl</code>), and 360° HDRI skyboxes. Re-assign texture passes via drag-and-drop, detect constant/uniform maps, change material categories, or filter by tags and asset kind.
            </p>
          </div>

          <div className="p-4 rounded-lg border border-white/[0.06] bg-[#121419] space-y-1.5">
            <h2 className="text-sm font-medium text-zinc-100">3. Send to Your 3D App</h2>
            <p className="text-xs text-zinc-400 leading-relaxed">
              Select Unreal Engine, Blender, Cinema 4D, Maya, or Houdini (plus Redshift, Arnold, Octane, Karma, or Standard renderers) and click <strong>Send</strong> to queue a live import script with PBR textures, Substance maps, or Unreal packages wired automatically.
            </p>
          </div>
        </div>
      </div>
    </div>
  );
}
