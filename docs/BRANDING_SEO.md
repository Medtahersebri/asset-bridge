# Asset Bridge — Branding, Positioning & SEO Guide

## 1. Brand Name Evaluation & Recommendation

**Current name**: **Asset Bridge**

| Candidate | Ownability / Searchability | Clarity for 3D Artists | GitHub & Domain Risk | Verdict |
|---|---|---|---|---|
| **Asset Bridge** | Medium-low (generic; collides with Unity Asset Store / Quixel Bridge / generic enterprise DAM tools) | Very high (immediately explains what it does) | High search collision for `"Asset Bridge"` on Google/GitHub | **Good descriptive subtitle**, weak standalone brand |
| **PolyBridge** | Low (collides with the hit game *Poly Bridge*) | Medium | Severe trademark & SEO collision | **Avoid** |
| **StageBridge** | Medium-high (evokes USD stages + DCC bridging) | Medium (skewed toward USD/VFX) | Low collision, slightly narrow for Archviz/Unity | Viable niche option |
| **Vault3D** | Medium (several generic 3D asset sites use "Vault 3D") | High | Moderate SEO competition | Generic |
| **MeshDock** | High (unique, short, memorable) | High (implies docking meshes/assets into apps) | Very low GitHub/Google collision | Strong contender |
| **Crate3D** | High (distinctive, tactile; resonates with Rust crates + asset crates) | High | Very low collision; easy to spell | **Top Alternative** |

### Recommendation
- **If keeping the current repo/product continuity**: Brand publicly as **Asset Bridge** with a distinctive modifier/tagline—e.g. **"Asset Bridge — Local-First 3D Asset Browser & DCC Bridge"**—and use `asset-bridge-3d` as the GitHub/package slug.
- **If rebranding for maximum long-term ownability**: **Crate3D** (or **MeshDock**) gives clean SEO ownership while keeping `"3D Asset Browser & DCC Bridge"` in the H1/title tag so search intent is never lost.

---

## 2. High-Intent SEO Keywords

### Primary Keywords (Product / Category)
- `local 3d asset browser`
- `offline 3d asset manager`
- `quixel bridge alternative`
- `connecter alternative open source`
- `3d texture library manager`
- `pbr material manager`

### DCC & Format Long-Tail Keywords
- `send textures to blender unreal cinema 4d`
- `unreal engine uasset browser`
- `sbsar sbs previewer without substance`
- `vdb ies hdri asset manager`
- `maya arnold redshift asset bridge`
- `houdini karma materialx asset loader`
- `unity urp hdrp asset importer`

---

## 3. GitHub Repository Topics

Recommended topics for the GitHub repository settings:
```
3d-assets, pbr, asset-manager, dcc-bridge, blender, unreal-engine,
cinema4d, maya, houdini, unity, godot, 3dsmax, substance-designer,
substance-painter, rust, react, webgl2, onnx, local-first
```

---

## 4. README & Landing Page Structure

1. **Hero**: Clear value prop (*"Zero-copy local 3D asset browser & 1-click DCC bridge for Unreal, Blender, Cinema 4D, Maya, Houdini, Unity & Godot"*) + 15-second GIF/video showing Scan -> 3D Preview -> 1-Click Send.
2. **Comparison / Why Local-First**: No cloud lock-in, no file moving/renaming, works offline with external drives.
3. **Interactive Previews**: Highlight WebGL2 PBR sphere, 3D model viewer, 360° HDRI skybox, and `.sbs`/`.sbsar` rendering.
4. **Supported DCCs & Plugin Ecosystem**: Visual matrix + link to [docs/PLUGINS.md](PLUGINS.md).
5. **Quick Install**: Direct Windows Installer download + `cargo` build instructions.

---

## 5. Launch & Social Templates

### Reddit (`r/blender`, `r/unrealengine`, `r/vfx`, `r/3Dmodeling`)
> **Title**: I built an open-source, offline-first 3D asset browser & 1-click DCC bridge in Rust + React (Blender, Unreal, C4D, Maya, Houdini, Unity, Godot)
>
> **Body**:
> Tired of digging through messy `Downloads` and external drives for PBRs, `.uasset` packs, HDRIs, `.vdb` volumes, `.ies` lights, and `.sbsar` files?
> **Asset Bridge** indexes your folders *in place* (zero file copying), uses a local quantized CLIP model to filter UI/screenshot junk, previews PBR materials/models/HDRIs in WebGL2, and sends assets straight into your active DCC with auto-wired shaders (including constant-map scalar optimization and DirectX/OpenGL normal auto-flip).
>
> - Windows Installer & source: `<link>`
> - Extensible plugin system (Unity, Substance Painter, Godot 4, 3ds Max, custom formats): `docs/PLUGINS.md`
>
> Would love feedback on what formats or DCC workflows you want next!

### YouTube / Short-Form Demo Script (60s)
- **0:00–0:10**: Show a messy `D:\Assets` folder -> click **Add Folder** in Asset Bridge.
- **0:10–0:25**: Scrub 3D PBR material sphere, 360° HDRI, and `.vdb` / `.sbsar` preview.
- **0:25–0:45**: Click **Send to Blender / Unreal** -> show live Material Instance / Principled BSDF appear in <1s.
- **0:45–0:60**: Show **Settings > Plugins** (install Unity / Godot / 3ds Max) + GitHub link in description.
