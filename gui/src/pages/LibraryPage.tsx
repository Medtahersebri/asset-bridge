import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useSearchParams } from "react-router-dom";
import { cn } from "@/utils/cn";
import {
  IconBox,
  IconCheck,
  IconCopy,
  IconEye,
  IconEyeOff,
  IconFolderOpen,
  IconFolderPlus,
  IconGripVertical,
  IconLoader2,
  IconMovie,
  IconPalette,
  IconPhoto,
  IconPlayerPause,
  IconPlayerPlay,
  IconPlus,
  IconRefresh,
  IconSearch,
  IconSend,
  IconSparkles,
  IconStar,
  IconStarFilled,
  IconSun,
  IconTrash,
  IconVideo,
  IconVolume,
  IconX,
} from "@tabler/icons-react";
import {
  analyzeUniformMaps,
  assetPreviewUrl,
  bulkUpdateLibraryItems,
  consolidateCollection,
  ConnectorInfo,
  DccTarget,
  fetchConnectors,
  fetchLibrary,
  fetchLibraryJob,
  fetchPlugins,
  fetchWatcherStatus,
  JobStatus,
  LibraryItem,
  LibraryStore,
  loadSettings,
  normalizeEngineForDcc,
  openFolder,
  pickFolder,
  pluginFileUrl,
  PluginInfo,
  relinkLibrarySource,
  removeLibrarySource,
  renderAllSbsPreviews,
  renderSbsPreview,
  rescanLibrarySource,
  resolveAssetPath,
  saveCustomPreview,
  saveSettings,
  sendToActiveDcc,
  smartClassifyLibrary,
  toggleWatcher,
  updateLibraryItem,
  WatcherStatus,
} from "@/utils/tauri";
import { AddToLibraryModal } from "@/components/AddToLibraryModal";
import { FolderPickerModal } from "@/components/FolderPickerModal";
import { MaterialPreview3D, renderMaterialThumbnail } from "@/components/MaterialPreview3D";
import { ModelPreview3D } from "@/components/ModelPreview3D";
import { HdriSkybox3D } from "@/components/HdriSkybox3D";

const PBR_PASSES: { key: string; label: string }[] = [
  { key: "BASE_COLOR", label: "Base Color" },
  { key: "ORM", label: "ORM / RMA Packed" },
  { key: "ROUGHNESS", label: "Roughness" },
  { key: "NORMAL", label: "Normal" },
  { key: "METALLIC", label: "Metalness" },
  { key: "AMBIENT_OCLUSION", label: "Ambient Occlusion" },
  { key: "HEIGHT", label: "Height" },
  { key: "DISPLACEMENT", label: "Displacement" },
  { key: "TRANSMISSION_WEIGHT", label: "Transmission" },
  { key: "SUBSURFACE_COLOR", label: "Subsurface" },
  { key: "ALPHA", label: "Opacity" },
  { key: "EMISSION", label: "Emission" },
];

const CATEGORIES = [
  "default",
  "architecture",
  "metal",
  "wood",
  "stone",
  "concrete",
  "glass",
  "cloth",
  "leather",
  "plastic",
  "skin",
  "foliage",
  "furniture",
  "props",
  "weapons",
  "imperfections",
  "decals",
  "masks",
  "patterns",
  "lighting",
  "hdri",
  "gobo",
  "volume",
  "substance",
  "audio",
  "video",
];

const DCC_LABELS: Record<string, string> = {
  blender: "Blender",
  unreal: "Unreal Engine",
  cinema4d: "Cinema 4D",
  maya: "Maya",
  houdini: "Houdini",
};

const FALLBACK_DCCS: { dcc: string; label: string }[] = [
  { dcc: "blender", label: "Blender" },
  { dcc: "unreal", label: "Unreal Engine" },
  { dcc: "cinema4d", label: "Cinema 4D" },
  { dcc: "maya", label: "Maya" },
  { dcc: "houdini", label: "Houdini" },
];

function unrealClassLabel(item: LibraryItem): string {
  if (item.format_ext === "umap") return "Level";
  const up = item.name.toUpperCase();
  if (up.startsWith("SM_")) return "Static Mesh";
  if (up.startsWith("SK_")) return "Skeletal Mesh";
  if (up.startsWith("MI_")) return "Material Instance";
  if (up.startsWith("M_")) return "Material";
  if (up.startsWith("BP_")) return "Blueprint";
  if (up.startsWith("NS_") || up.startsWith("NE_")) return "Niagara FX";
  if (up.startsWith("T_")) return "Texture";
  return "Unreal Asset";
}

function stripResTokens(s: string): string {
  return s
    .toLowerCase()
    .replace(/(?:^|[\s_/-])(16k|8k|4k|2k|1k|4096|2048|1024|512|sm|thumb)(?=$|[\s_/-])/g, " ")
    .replace(/\s+/g, " ")
    .trim();
}

function hasResToken(item: LibraryItem): boolean {
  return /(?:^|[\s_/-])(16k|8k|4k|2k|1k|4096|2048|1024|512|sm|thumb)(?=$|[\s_/-])/i.test(
    `${item.name} ${item.relative_path}`
  );
}

function canonicalGroupKey(item: LibraryItem): string {
  const relParts = item.relative_path.replace(/\\/g, "/").split("/");
  const parentDir = relParts.length > 1 ? stripResTokens(relParts.slice(0, -1).join("/")) : "";
  const base = stripResTokens(item.name);
  // Only group items that share the same folder (modulo resolution folder names) AND have a resolution token
  if (!hasResToken(item)) {
    return `${item.id}`;
  }
  return `${item.source_id}::${item.kind}::${parentDir}::${base || item.name.toLowerCase()}`;
}

const VARIATION_SUFFIX_WORDS = new Set([
  "16k", "8k", "4k", "2k", "1k", "4096", "2048", "1024", "512", "256",
  "sm", "small", "thumb", "thumbnail", "preview",
  "var", "variant", "alt", "tint", "tinted", "copy", "opt",
  "warm", "cool", "light", "dark", "pale", "deep", "bright", "muted", "faded",
  "red", "blue", "green", "yellow", "orange", "purple", "pink", "brown",
  "black", "white", "gray", "grey", "beige", "tan", "cream", "ivory",
  "teal", "cyan", "olive", "ochre", "clean", "dirty", "aged", "worn",
  "weathered", "new", "old",
]);

function isVariationSuffixToken(tok: string): boolean {
  if (VARIATION_SUFFIX_WORDS.has(tok)) return true;
  if (/^[a-z]$/.test(tok)) return true;
  if (/^\d{1,3}$/.test(tok)) return true;
  if (/^(?:v|ver|var|variant|alt|lod|tint|copy|opt)\d+$/.test(tok)) return true;
  if (/^\d+x$/.test(tok)) return true;
  return false;
}

function canonicalVariationKey(name: string): string {
  const cleaned = name
    .trim()
    .toLowerCase()
    .replace(/\.(png|jpe?g|webp|tga|tiff?|exr|hdr|sbsar|fbx|obj|glb|gltf|uasset)$/i, "");
  const tokens = cleaned.split(/[_\-\s.]+/).filter(Boolean);
  while (tokens.length > 1 && isVariationSuffixToken(tokens[tokens.length - 1])) {
    tokens.pop();
  }
  return tokens.join("_");
}

function canonicalVariationGroupKey(item: LibraryItem): string {
  const relParts = item.relative_path.replace(/\\/g, "/").split("/");
  const parentDir = relParts.length > 1 ? stripResTokens(relParts.slice(0, -1).join("/")) : "";
  const varKey = canonicalVariationKey(item.name);
  return `${item.source_id}::${item.kind}::${parentDir}::${varKey || item.name.toLowerCase()}`;
}

function resolutionRank(item: LibraryItem): number {
  const r = (item.resolution || "").toUpperCase();
  if (r === "4K") return 500;
  if (r === "2K") return 400;
  if (r === "8K") return 350;
  if (r === "1K") return 300;
  if (r === "16K") return 250;
  const n = item.name.toLowerCase();
  if (n.includes("4k")) return 500;
  if (n.includes("2k")) return 400;
  if (n.includes("8k")) return 350;
  if (n.includes("1k")) return 300;
  return 100;
}

const KIND_LABELS: Record<LibraryItem["kind"], string> = {
  model: "3D",
  material: "Material",
  hdri: "HDRI",
  gobo: "Gobo",
  texture: "Texture",
  sequence: "Sequence",
  uasset: "Unreal",
  volume: "VDB",
  lightprofile: "IES",
  decal: "Decal",
  sbsar: "Substance",
  audio: "Audio",
  video: "Video",
};

export function LibraryPage() {
  const [settings, setSettings] = useState(() => loadSettings());
  const [connectors, setConnectors] = useState<ConnectorInfo[]>([]);
  const [plugins, setPlugins] = useState<PluginInfo[]>([]);
  const [store, setStore] = useState<LibraryStore>({ sources: [], items: [] });
  const [loading, setLoading] = useState(true);
  const [addOpen, setAddOpen] = useState(false);

  const [search, setSearch] = useState("");
  const [selectedSource, setSelectedSource] = useState<string>("all");
  const [favoritesOnly, setFavoritesOnly] = useState(false);
  const [needsReviewOnly, setNeedsReviewOnly] = useState(false);
  const [kindFilter, setKindFilter] = useState<"all" | LibraryItem["kind"]>("all");
  const [catFilter, setCatFilter] = useState<string>("all");
  const [tagFilter, setTagFilter] = useState<string | null>(null);
  const [sortBy, setSortBy] = useState<"name" | "favorites" | "maps" | "category">("name");
  const [cardSize, setCardSize] = useState<"s" | "m" | "l">("m");
  const [visibleCount, setVisibleCount] = useState(60);

  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [activeItem, setActiveItem] = useState<LibraryItem | null>(null);
  const [newTag, setNewTag] = useState("");
  const [exportStatus, setExportStatus] = useState<string | null>(null);
  const [dragPass, setDragPass] = useState<string | null>(null);
  const [dragOverPass, setDragOverPass] = useState<string | null>(null);
  const [copiedPass, setCopiedPass] = useState<string | null>(null);
  const [lightbox, setLightbox] = useState<{ label: string; url: string; file: string; isIframe?: boolean } | null>(null);
  const [seqFrame, setSeqFrame] = useState(0);
  const [seqPlaying, setSeqPlaying] = useState(false);
  const [previewMode, setPreviewMode] = useState<"3d" | "2d">("2d");
  const capture3DRef = useRef<(() => string | null) | null>(null);
  const [savingThumb, setSavingThumb] = useState(false);
  const [batchRender, setBatchRender] = useState<{ done: number; total: number } | null>(null);
  const cancelBatchRef = useRef(false);
  const [toastJob, setToastJob] = useState<JobStatus | null>(null);
  const [rescanningSourceId, setRescanningSourceId] = useState<string | null>(null);
  const [smartClassifying, setSmartClassifying] = useState(false);
  const [showAllCategories, setShowAllCategories] = useState(false);
  const [brokenPreviewIds, setBrokenPreviewIds] = useState<Record<string, boolean>>({});
  const [selectedVariant, setSelectedVariant] = useState<string>("");
  const [analyzingUniform, setAnalyzingUniform] = useState(false);
  const [renderingSbs, setRenderingSbs] = useState(false);
  const [sbsError, setSbsError] = useState<string | null>(null);
  const [consolidateSource, setConsolidateSource] = useState<{ id: string; name: string } | null>(null);
  const [relinkSource, setRelinkSource] = useState<{ id: string; name: string } | null>(null);
  const [bulkTag, setBulkTag] = useState("");
  const [bulkBusy, setBulkBusy] = useState(false);
  const [groupVariants, setGroupVariants] = useState(true);
  const [groupVariations, setGroupVariations] = useState(false);
  const [watcherStatus, setWatcherStatus] = useState<WatcherStatus | null>(null);

  const [searchParams, setSearchParams] = useSearchParams();
  const [tutorialDismissed, setTutorialDismissed] = useState<boolean>(() => {
    try {
      return localStorage.getItem("ab_tutorial_dismissed") === "1";
    } catch {
      return false;
    }
  });
  const [forceTutorial, setForceTutorial] = useState<boolean>(
    () => searchParams.get("tutorial") === "1"
  );
  const [tutorialStep, setTutorialStep] = useState(0);

  useEffect(() => {
    if (searchParams.get("tutorial") === "1") {
      setForceTutorial(true);
      setTutorialStep(0);
    }
  }, [searchParams]);

  const dismissTutorial = () => {
    try {
      localStorage.setItem("ab_tutorial_dismissed", "1");
    } catch {
      // ignore storage errors
    }
    setTutorialDismissed(true);
    setForceTutorial(false);
    if (searchParams.has("tutorial")) {
      const next = new URLSearchParams(searchParams);
      next.delete("tutorial");
      setSearchParams(next, { replace: true });
    }
  };

  const showTutorial = (!loading && store.items.length === 0 && !tutorialDismissed) || forceTutorial;

  const pollRef = useRef<number | null>(null);
  const sentinelRef = useRef<HTMLDivElement | null>(null);
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const lastClickedIdRef = useRef<string | null>(null);
  const handleCanvasReady = useCallback((fn: (() => string | null) | null) => {
    capture3DRef.current = fn;
  }, []);

  const offlineSources = useMemo(
    () => store.sources.filter((s) => s.online === false),
    [store.sources]
  );
  const offlineSourceIds = useMemo(
    () => new Set(offlineSources.map((s) => s.id)),
    [offlineSources]
  );

  useEffect(() => {
    setSelectedVariant(activeItem?.lod_variants?.[0] || "");
    setSbsError(null);
    const isSubstance =
      activeItem?.kind === "sbsar" &&
      (activeItem.format_ext === "sbs" || activeItem.format_ext === "sbsar");
    if (
      activeItem &&
      isSubstance &&
      !activeItem.preview_image &&
      !offlineSourceIds.has(activeItem.source_id)
    ) {
      let cancelled = false;
      setRenderingSbs(true);
      renderSbsPreview(activeItem.id)
        .then((updated) => {
          if (cancelled) return;
          setActiveItem((prev) => (prev?.id === updated.id ? updated : prev));
          setStore((prev) => ({
            ...prev,
            items: prev.items.map((it) => (it.id === updated.id ? updated : it)),
          }));
        })
        .catch((err: any) => {
          if (!cancelled) setSbsError(err?.message || "Could not render Substance preview");
        })
        .finally(() => {
          if (!cancelled) setRenderingSbs(false);
        });
      return () => {
        cancelled = true;
      };
    }
  }, [
    activeItem?.id,
    activeItem?.kind,
    activeItem?.format_ext,
    activeItem?.preview_image,
    activeItem?.source_id,
    offlineSourceIds,
  ]);


  useEffect(() => {
    fetchConnectors().then(setConnectors).catch(() => {});
    fetchPlugins().then(setPlugins).catch(() => {});
    fetchWatcherStatus().then(setWatcherStatus).catch(() => {});
    fetchLibrary()
      .then(setStore)
      .catch(console.error)
      .finally(() => setLoading(false));

    fetchLibraryJob()
      .then((job) => {
        if (job.active) {
          setToastJob(job);
          setRescanningSourceId(job.source_id);
          pollJobUntilDone(job.source_id);
        }
      })
      .catch(() => {});

    return () => {
      cancelBatchRef.current = true;
      if (pollRef.current) {
        window.clearInterval(pollRef.current);
        pollRef.current = null;
      }
    };
  }, []);

  useEffect(() => {
    setVisibleCount(60);
  }, [search, selectedSource, favoritesOnly, needsReviewOnly, kindFilter, catFilter, tagFilter, sortBy, groupVariants, groupVariations]);

  useEffect(() => {
    const el = sentinelRef.current;
    if (!el) return;
    const obs = new IntersectionObserver(
      (entries) => {
        if (entries[0]?.isIntersecting) {
          setVisibleCount((c) => c + 60);
        }
      },
      { rootMargin: "400px" }
    );
    obs.observe(el);
    return () => obs.disconnect();
  }, [store.items.length, selectedSource, groupVariants, groupVariations, loading, kindFilter, catFilter, tagFilter, search, favoritesOnly, needsReviewOnly]);

  useEffect(() => {
    setSeqFrame(0);
    setSeqPlaying(false);
  }, [activeItem?.id]);

  useEffect(() => {
    if (!seqPlaying || !activeItem?.sequence_frames?.length) return;
    const total = activeItem.sequence_frames.length;
    const timer = setInterval(() => {
      setSeqFrame((f) => (f + 1) % total);
    }, 100);
    return () => clearInterval(timer);
  }, [seqPlaying, activeItem?.id, activeItem?.sequence_frames?.length]);

  const unrenderedMaterialCount = useMemo(
    () =>
      store.items.filter(
        (i) =>
          i.kind === "material" &&
          Object.keys(i.texture_overrides).length > 0 &&
          !(i.preview_image || "").includes("custom_previews")
      ).length,
    [store.items]
  );

  const favCount = useMemo(() => store.items.filter((i) => i.favorite).length, [store.items]);

  const needsReviewCount = useMemo(
    () =>
      store.items.filter(
        (i) =>
          i.classification_source === "unsure" ||
          i.classification_source === "fallback" ||
          i.classification_source === "ai-non-asset"
      ).length,
    [store.items]
  );

  const kindCounts = useMemo(() => {
    const counts: Record<string, number> = { all: store.items.length };
    for (const item of store.items) {
      counts[item.kind] = (counts[item.kind] || 0) + 1;
    }
    return counts;
  }, [store.items]);

  const categories = useMemo(() => {
    const counts: Record<string, number> = {};
    for (const item of store.items) {
      counts[item.material_type] = (counts[item.material_type] || 0) + 1;
    }
    return Object.entries(counts).sort((a, b) => b[1] - a[1]);
  }, [store.items]);

  const tags = useMemo(() => {
    const counts: Record<string, number> = {};
    for (const item of store.items) {
      for (const t of item.tags) {
        counts[t] = (counts[t] || 0) + 1;
      }
    }
    return Object.entries(counts)
      .sort((a, b) => b[1] - a[1])
      .slice(0, 20);
  }, [store.items]);

  const filteredItems = useMemo(() => {
    const q = search.trim().toLowerCase();
    const list = store.items.filter((item) => {
      if (favoritesOnly && !item.favorite) return false;
      if (
        needsReviewOnly &&
        item.classification_source !== "unsure" &&
        item.classification_source !== "fallback" &&
        item.classification_source !== "ai-non-asset"
      ) {
        return false;
      }
      if (selectedSource !== "all" && item.source_id !== selectedSource) return false;
      if (kindFilter !== "all" && item.kind !== kindFilter) return false;
      if (catFilter !== "all" && item.material_type !== catFilter) return false;
      if (tagFilter && !item.tags.includes(tagFilter)) return false;
      if (q) {
        const hay = `${item.name} ${item.relative_path} ${item.material_type} ${item.kind} ${item.tags.join(" ")}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });

    list.sort((a, b) => {
      if (sortBy === "favorites") return Number(Boolean(b.favorite)) - Number(Boolean(a.favorite)) || a.name.localeCompare(b.name);
      if (sortBy === "maps") return Object.keys(b.texture_overrides).length - Object.keys(a.texture_overrides).length;
      if (sortBy === "category") return a.material_type.localeCompare(b.material_type) || a.name.localeCompare(b.name);
      return a.name.localeCompare(b.name);
    });
    return list;
  }, [store.items, favoritesOnly, needsReviewOnly, selectedSource, kindFilter, catFilter, tagFilter, search, sortBy]);

  const { displayedItems, variantGroupsMap, variationGroupsMap } = useMemo(() => {
    const resMap = new Map<string, LibraryItem[]>();
    let resPrimaries: LibraryItem[];

    if (!groupVariants) {
      resPrimaries = filteredItems;
    } else {
      const buckets = new Map<string, LibraryItem[]>();
      for (const item of filteredItems) {
        const k = canonicalGroupKey(item);
        const arr = buckets.get(k);
        if (arr) arr.push(item);
        else buckets.set(k, [item]);
      }
      resPrimaries = [];
      for (const group of buckets.values()) {
        if (group.length === 1) {
          resPrimaries.push(group[0]);
        } else {
          const sorted = [...group].sort((a, b) => resolutionRank(b) - resolutionRank(a) || a.name.localeCompare(b.name));
          resPrimaries.push(sorted[0]);
          for (const member of sorted) {
            resMap.set(member.id, sorted);
          }
        }
      }
    }

    const varMap = new Map<string, LibraryItem[]>();
    if (!groupVariations) {
      return { displayedItems: resPrimaries, variantGroupsMap: resMap, variationGroupsMap: varMap };
    }

    const varBuckets = new Map<string, LibraryItem[]>();
    for (const item of resPrimaries) {
      const k = canonicalVariationGroupKey(item);
      const arr = varBuckets.get(k);
      if (arr) arr.push(item);
      else varBuckets.set(k, [item]);
    }
    const finalPrimaries: LibraryItem[] = [];
    for (const group of varBuckets.values()) {
      if (group.length === 1) {
        finalPrimaries.push(group[0]);
      } else {
        const sorted = [...group].sort((a, b) => resolutionRank(b) - resolutionRank(a) || a.name.localeCompare(b.name));
        finalPrimaries.push(sorted[0]);
        for (const member of sorted) {
          varMap.set(member.id, sorted);
        }
      }
    }

    return { displayedItems: finalPrimaries, variantGroupsMap: resMap, variationGroupsMap: varMap };
  }, [filteredItems, groupVariants, groupVariations]);

  const hasActiveFilters =
    favoritesOnly ||
    needsReviewOnly ||
    selectedSource !== "all" ||
    kindFilter !== "all" ||
    catFilter !== "all" ||
    tagFilter !== null ||
    search.trim() !== "";

  const clearFilters = () => {
    setFavoritesOnly(false);
    setNeedsReviewOnly(false);
    setSelectedSource("all");
    setKindFilter("all");
    setCatFilter("all");
    setTagFilter(null);
    setSearch("");
  };

  const handleSaveItem = async (
    item: LibraryItem,
    nextTags: string[],
    nextCategory: string,
    nextOverrides?: Record<string, string>,
    nextFavorite?: boolean
  ) => {
    try {
      const updated = await updateLibraryItem({
        id: item.id,
        tags: nextTags,
        materialType: nextCategory,
        textureOverrides: nextOverrides,
        favorite: nextFavorite,
      });
      setStore((prev) => ({
        ...prev,
        items: prev.items.map((i) => (i.id === updated.id ? updated : i)),
      }));
      if (activeItem?.id === updated.id) setActiveItem(updated);
    } catch (err: any) {
      setExportStatus(`Update failed: ${err?.message || "Could not save item"}`);
    }
  };

  const handleToggleFavorite = async (item: LibraryItem) => {
    await handleSaveItem(item, item.tags, item.material_type, undefined, !item.favorite);
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const isTyping =
        target instanceof HTMLInputElement ||
        target instanceof HTMLTextAreaElement ||
        target instanceof HTMLSelectElement ||
        Boolean(target?.isContentEditable);

      if (e.key === "Escape") {
        if (lightbox) {
          setLightbox(null);
        } else if (activeItem) {
          setActiveItem(null);
        }
        return;
      }

      if (isTyping) return;

      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "a") {
        e.preventDefault();
        setSelectedIds(displayedItems.map((i) => i.id));
        return;
      }

      if (e.key === "/") {
        e.preventDefault();
        searchInputRef.current?.focus();
        searchInputRef.current?.select();
        return;
      }

      if (e.key.toLowerCase() === "f" && activeItem) {
        e.preventDefault();
        handleToggleFavorite(activeItem);
        return;
      }

      if (e.key === " " && activeItem) {
        e.preventDefault();
        if (lightbox) {
          setLightbox(null);
          return;
        }
        const supports3D =
          ((activeItem.kind === "material" || activeItem.kind === "sbsar") &&
            Object.keys(activeItem.texture_overrides).length > 0) ||
          (activeItem.kind === "model" &&
            /\.(obj|glb|gltf|stl)$/i.test(activeItem.relative_path)) ||
          activeItem.kind === "hdri";
        if (supports3D) {
          setPreviewMode((m) => (m === "3d" ? "2d" : "3d"));
          return;
        }
        const activeVis = (() => {
          const ext = (
            activeItem.format_ext ||
            activeItem.relative_path.split(".").pop() ||
            ""
          ).toLowerCase();
          if (!ext) return null;
          for (const p of plugins) {
            if (!p.enabled || !p.visualizer) continue;
            if (p.visualizer.extensions.some((x) => x.toLowerCase().replace(/^\./, "") === ext)) {
              const abs = resolveAssetPath(activeItem.root_path, activeItem.relative_path);
              const mediaUrl = assetPreviewUrl(abs, false) || "";
              return {
                title: p.visualizer.title,
                src: pluginFileUrl(p.id, p.visualizer.file, { media: mediaUrl, name: activeItem.name }),
              };
            }
          }
          return null;
        })();
        if (activeVis) {
          setLightbox({
            label: `${activeItem.name} · ${activeVis.title}`,
            url: activeVis.src,
            file: activeItem.relative_path,
            isIframe: true,
          });
          return;
        }
        const fallbackPath = activeItem.preview_image || activeItem.texture_overrides?.BASE_COLOR;
        const url = fallbackPath
          ? assetPreviewUrl(resolveAssetPath(activeItem.root_path, fallbackPath), false)
          : null;
        if (url) {
          setLightbox({
            label: activeItem.name,
            url,
            file: activeItem.relative_path,
          });
        }
        return;
      }

      if ((e.key === "ArrowLeft" || e.key === "ArrowRight") && displayedItems.length > 0) {
        e.preventDefault();
        const curIdx = activeItem ? displayedItems.findIndex((i) => i.id === activeItem.id) : -1;
        const nextIdx =
          e.key === "ArrowRight"
            ? curIdx < 0
              ? 0
              : Math.min(displayedItems.length - 1, curIdx + 1)
            : curIdx <= 0
            ? 0
            : curIdx - 1;
        const nextItem = displayedItems[nextIdx];
        if (nextItem) {
          setActiveItem(nextItem);
          lastClickedIdRef.current = nextItem.id;
          setExportStatus(null);
        }
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [lightbox, activeItem, displayedItems]);

  const handleAddTag = async () => {
    if (!activeItem || !newTag.trim()) return;
    const tag = newTag.trim().toLowerCase();
    if (!activeItem.tags.includes(tag)) {
      await handleSaveItem(activeItem, [...activeItem.tags, tag], activeItem.material_type);
    }
    setNewTag("");
  };

  const handleRemoveTag = async (tag: string) => {
    if (!activeItem) return;
    await handleSaveItem(
      activeItem,
      activeItem.tags.filter((t) => t !== tag),
      activeItem.material_type
    );
  };

  const handleDropPass = async (targetPassKey: string) => {
    if (!activeItem || !dragPass || dragPass === targetPassKey) {
      setDragPass(null);
      setDragOverPass(null);
      return;
    }
    const next = { ...activeItem.texture_overrides };
    const sourceVal = next[dragPass];
    const targetVal = next[targetPassKey];
    if (!sourceVal) return;

    if (targetVal) {
      next[dragPass] = targetVal;
    } else {
      delete next[dragPass];
    }
    next[targetPassKey] = sourceVal;

    setDragPass(null);
    setDragOverPass(null);
    await handleSaveItem(activeItem, activeItem.tags, activeItem.material_type, next);
  };

  const handleClearPass = async (passKey: string) => {
    if (!activeItem) return;
    const next = { ...activeItem.texture_overrides };
    delete next[passKey];
    await handleSaveItem(activeItem, activeItem.tags, activeItem.material_type, next);
  };

  const dccOptions = useMemo(
    () =>
      connectors.length > 0
        ? connectors.map((c) => ({ dcc: c.dcc, label: c.label }))
        : FALLBACK_DCCS,
    [connectors]
  );

  const dccLabel = useCallback(
    (dcc: string) =>
      connectors.find((c) => c.dcc === dcc)?.label || DCC_LABELS[dcc] || dcc,
    [connectors]
  );

  const handleSendIds = async (ids: string[]) => {
    setExportStatus(null);
    const itemsToSend = store.items.filter((i) => ids.includes(i.id));
    const allUasset = itemsToSend.length > 0 && itemsToSend.every((i) => i.kind === "uasset");
    const effectiveTarget: DccTarget = allUasset ? "unreal" : settings.defaultDCC;
    try {
      const res = await sendToActiveDcc({
        itemIds: ids,
        target: effectiveTarget,
        typeMap: settings.defaultTypeMap,
        renderEngine: settings.renderEngine,
        variantPath:
          ids.length === 1 && ids[0] === activeItem?.id && selectedVariant
            ? selectedVariant
            : undefined,
      });
      setExportStatus(`Sent ${res.count} to ${dccLabel(effectiveTarget)}`);
    } catch (err: any) {
      setExportStatus(err?.message || "Send failed");
    }
  };

  const activePluginEngines = useMemo(() => {
    const p = plugins.find((pl) => pl.enabled && pl.dcc?.id === settings.defaultDCC);
    return p?.dcc?.render_engines ?? [];
  }, [plugins, settings.defaultDCC]);

  const handleChangeActiveDcc = (dcc: DccTarget) => {
    const p = plugins.find((pl) => pl.enabled && pl.dcc?.id === dcc);
    const next = {
      ...settings,
      defaultDCC: dcc,
      renderEngine: normalizeEngineForDcc(dcc, settings.renderEngine, p?.dcc?.render_engines),
    };
    setSettings(next);
    saveSettings(next);
  };

  const pollJobUntilDone = (sourceFilterId?: string) => {
    if (pollRef.current) window.clearInterval(pollRef.current);
    pollRef.current = window.setInterval(async () => {
      try {
        const job = await fetchLibraryJob();
        setToastJob(job);
        if (!job.active) {
          if (pollRef.current) {
            window.clearInterval(pollRef.current);
            pollRef.current = null;
          }
          setRescanningSourceId(null);
          const refreshed = await fetchLibrary();
          setStore(refreshed);
          setBrokenPreviewIds({});
          setActiveItem((curr) =>
            curr ? refreshed.items.find((it) => it.id === curr.id) ?? null : null
          );
          if (job.phase === "done") {
            const targetItems = sourceFilterId
              ? refreshed.items.filter((i) => i.source_id === sourceFilterId)
              : refreshed.items;
            startAutoRenderMaterials(targetItems);
            window.setTimeout(() => {
              setToastJob((curr) => (curr && !curr.active ? null : curr));
            }, 3500);
          }
        }
      } catch {
        // ignore transient poll error
      }
    }, 300);
  };

  const toggleSelect = (id: string) => {
    setSelectedIds((prev) => (prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id]));
  };

  const startAutoRenderMaterials = async (items: LibraryItem[]) => {
    const queue = items.filter(
      (i) =>
        i.kind === "material" &&
        Object.keys(i.texture_overrides).length > 0 &&
        !(i.preview_image || "").includes("custom_previews")
    );
    if (queue.length === 0) return;

    cancelBatchRef.current = false;
    setBatchRender({ done: 0, total: queue.length });

    for (let idx = 0; idx < queue.length; idx++) {
      if (cancelBatchRef.current) break;
      const item = queue[idx];
      try {
        const dataUrl = await renderMaterialThumbnail(item);
        if (dataUrl && !cancelBatchRef.current) {
          const updated = await saveCustomPreview(item.id, dataUrl);
          setStore((prev) => ({
            ...prev,
            items: prev.items.map((x) => (x.id === updated.id ? updated : x)),
          }));
        }
      } catch {
        // skip item if WebGL/texture fails
      }
      setBatchRender({ done: idx + 1, total: queue.length });
      // Yield to UI thread every item so scrolling stays 60fps
      await new Promise((r) => setTimeout(r, 0));
    }
    setBatchRender(null);
  };

  const kindIcon = (kind: LibraryItem["kind"]) => {
    switch (kind) {
      case "model":
      case "uasset":
      case "volume":
        return <IconBox size={26} stroke={1.4} className="text-zinc-700" />;
      case "hdri":
      case "gobo":
      case "lightprofile":
        return <IconSun size={26} stroke={1.4} className="text-zinc-700" />;
      case "texture":
      case "decal":
        return <IconPhoto size={26} stroke={1.4} className="text-zinc-700" />;
      case "sequence":
        return <IconMovie size={26} stroke={1.4} className="text-zinc-700" />;
      case "audio":
        return <IconVolume size={26} stroke={1.4} className="text-zinc-700" />;
      case "video":
        return <IconVideo size={26} stroke={1.4} className="text-zinc-700" />;
      default:
        return <IconPalette size={26} stroke={1.4} className="text-zinc-700" />;
    }
  };

  const gridColsClass =
    cardSize === "s"
      ? "grid-cols-[repeat(auto-fill,minmax(135px,1fr))]"
      : cardSize === "l"
      ? "grid-cols-[repeat(auto-fill,minmax(220px,1fr))]"
      : "grid-cols-[repeat(auto-fill,minmax(170px,1fr))]";

  const activeSequenceFrameUrl =
    activeItem?.kind === "sequence" && activeItem.sequence_frames?.length
      ? assetPreviewUrl(
          resolveAssetPath(
            activeItem.root_path,
            activeItem.sequence_frames[seqFrame] || activeItem.sequence_frames[0]
          ),
          true
        )
      : assetPreviewUrl(
          activeItem?.preview_image
            ? resolveAssetPath(activeItem.root_path, activeItem.preview_image)
            : activeItem?.texture_overrides?.BASE_COLOR
            ? resolveAssetPath(activeItem.root_path, activeItem.texture_overrides.BASE_COLOR)
            : null,
          true
        );

  return (
    <div className="flex h-full overflow-hidden">
      {/* Minimalist Filter Sidebar */}
      <aside className="w-52 shrink-0 border-r border-white/[0.06] bg-[#0f1014] overflow-y-auto p-3 space-y-6">
        <div className="space-y-0.5">
          <button
            type="button"
            onClick={() => {
              setFavoritesOnly(false);
              setNeedsReviewOnly(false);
              setSelectedSource("all");
            }}
            className={cn(
              "w-full flex items-center justify-between px-2.5 py-1.5 rounded-md text-xs transition-colors",
              !favoritesOnly && !needsReviewOnly && selectedSource === "all"
                ? "bg-white/[0.08] text-zinc-50 font-medium"
                : "text-zinc-400 hover:text-zinc-200 hover:bg-white/[0.04]"
            )}
          >
            <span>All Assets</span>
            <span className="text-[11px] text-zinc-500 tabular-nums">{store.items.length}</span>
          </button>
          <button
            type="button"
            onClick={() => setFavoritesOnly(!favoritesOnly)}
            className={cn(
              "w-full flex items-center justify-between px-2.5 py-1.5 rounded-md text-xs transition-colors",
              favoritesOnly
                ? "bg-white/[0.08] text-amber-300 font-medium"
                : "text-zinc-400 hover:text-zinc-200 hover:bg-white/[0.04]"
            )}
          >
            <span className="flex items-center gap-1.5">
              <IconStarFilled size={11} className="text-amber-400" />
              Favorites
            </span>
            <span className="text-[11px] text-zinc-500 tabular-nums">{favCount}</span>
          </button>
          <button
            type="button"
            onClick={() => setNeedsReviewOnly((v) => !v)}
            className={cn(
              "w-full flex items-center justify-between px-2.5 py-1.5 rounded-md text-xs transition-colors",
              needsReviewOnly
                ? "bg-white/[0.08] text-amber-300 font-medium"
                : "text-zinc-400 hover:text-zinc-200 hover:bg-white/[0.04]"
            )}
            title="Show assets marked as Not Sure, Fallback, or Non-Asset by AI classifier"
          >
            <span className="flex items-center gap-1.5">
              <IconSparkles size={11} className="text-amber-400" />
              Needs Review
            </span>
            <span className="text-[11px] text-zinc-500 tabular-nums">{needsReviewCount}</span>
          </button>
        </div>

        <div>
          <div className="flex items-center justify-between mb-1.5 px-2.5">
            <span className="text-[10px] font-medium text-zinc-500 uppercase tracking-widest">Collections</span>
            <div className="flex items-center gap-1">
              <button
                type="button"
                disabled={smartClassifying}
                onClick={async () => {
                  setSmartClassifying(true);
                  try {
                    const job = await smartClassifyLibrary();
                    setToastJob(job);
                    pollJobUntilDone();
                  } catch (err: any) {
                    setToastJob({
                      active: false,
                      source_id: "smart_classify",
                      phase: "error",
                      label: "AI Classify failed",
                      detail: err?.message || "Could not start AI Classify",
                      processed: 0,
                      total: 0,
                      status: "error",
                    });
                  } finally {
                    setSmartClassifying(false);
                  }
                }}
                className="text-zinc-500 hover:text-zinc-100 disabled:opacity-40 p-0.5"
                title={smartClassifying ? "Classifying..." : "AI Classify uncategorized assets"}
                aria-label="AI Classify uncategorized assets"
              >
                <IconSparkles size={13} className={smartClassifying ? "animate-pulse" : ""} />
              </button>
              {store.items.some(
                (i) =>
                  i.kind === "sbsar" &&
                  (i.format_ext === "sbs" || i.format_ext === "sbsar") &&
                  (!i.preview_image || Object.keys(i.texture_overrides).length === 0)
              ) && (
                <button
                  type="button"
                  onClick={async () => {
                    try {
                      const job = await renderAllSbsPreviews();
                      setToastJob(job);
                      pollJobUntilDone();
                    } catch (err: any) {
                      setExportStatus(err?.message || "SBS batch render failed");
                    }
                  }}
                  className="text-amber-400 hover:text-amber-200 p-0.5"
                  title="Cook & render previews for .sbs files (uses Substance Designer CLI)"
                  aria-label="Render .sbs previews"
                >
                  <IconPhoto size={13} />
                </button>
              )}
              {unrenderedMaterialCount > 0 && !batchRender && (
                <button
                  type="button"
                  onClick={() => startAutoRenderMaterials(store.items)}
                  className="text-zinc-500 hover:text-zinc-100 p-0.5"
                  title={`Render 3D thumbnails (${unrenderedMaterialCount} remaining)`}
                  aria-label="Render 3D thumbnails"
                >
                  <IconPalette size={13} />
                </button>
              )}
              <button
                type="button"
                onClick={async () => {
                  try {
                    const next = await toggleWatcher();
                    setWatcherStatus(next);
                  } catch (err) {
                    console.error(err);
                  }
                }}
                className={cn(
                  "p-0.5 transition-colors",
                  watcherStatus?.enabled
                    ? "text-emerald-400 hover:text-emerald-300"
                    : "text-zinc-500 hover:text-zinc-200"
                )}
                title={
                  watcherStatus?.enabled
                    ? `Auto-Watch ON (${watcherStatus.interval_secs}s)`
                    : "Auto-Watch OFF (click to enable)"
                }
                aria-label="Toggle Auto-Watch"
              >
                {watcherStatus?.enabled ? <IconEye size={13} /> : <IconEyeOff size={13} />}
              </button>
              <button
                type="button"
                onClick={() => setAddOpen(true)}
                className="text-zinc-500 hover:text-zinc-100 p-0.5"
                title="Add Folder"
                aria-label="Add Folder"
              >
                <IconPlus size={13} />
              </button>
            </div>
          </div>
          <div className="space-y-0.5">
            {store.sources.map((src) => (
              <div
                key={src.id}
                onClick={() => {
                  setSelectedSource(src.id);
                  setFavoritesOnly(false);
                }}
                className={cn(
                  "group flex items-center justify-between px-2.5 py-1.5 rounded-md text-xs cursor-pointer transition-colors",
                  selectedSource === src.id
                    ? "bg-white/[0.08] text-zinc-50 font-medium"
                    : "text-zinc-400 hover:text-zinc-200 hover:bg-white/[0.04]"
                )}
              >
                <span className="truncate flex-1" title={src.path}>{src.name}</span>
                {src.online === false && (
                  <>
                    <span
                      className="mr-1 px-1.5 py-0.5 rounded bg-amber-950/70 border border-amber-800/50 text-amber-300 text-[9px] uppercase tracking-wider shrink-0"
                      title={`Drive or folder disconnected: ${src.path}`}
                    >
                      Offline
                    </span>
                    <button
                      type="button"
                      onClick={async (e) => {
                        e.stopPropagation();
                        try {
                          const newPath = await pickFolder(src.path);
                          if (newPath) {
                            const updated = await relinkLibrarySource(src.id, newPath);
                            setStore(updated);
                            setBrokenPreviewIds({});
                            setExportStatus(`Relinked ${src.name} to ${newPath}`);
                          }
                          return;
                        } catch (err: any) {
                          if (err?.message && !String(err.message).includes("pick-folder")) {
                            setExportStatus(`Relink failed: ${err.message}`);
                            return;
                          }
                        }
                        setRelinkSource({ id: src.id, name: src.name });
                      }}
                      title="Relink disconnected drive or moved folder"
                      className="mr-1 px-1.5 py-0.5 rounded bg-amber-900/50 hover:bg-amber-800/70 border border-amber-700/50 text-amber-200 text-[9px] uppercase tracking-wider shrink-0"
                    >
                      Relink
                    </button>
                  </>
                )}
                <div className="flex items-center gap-1">
                  <span className={cn("text-[11px] text-zinc-500 tabular-nums", rescanningSourceId === src.id ? "hidden" : "group-hover:hidden")}>
                    {src.item_count}
                  </span>
                  <button
                    type="button"
                    disabled={src.online === false}
                    title={src.online === false ? "Drive/folder is offline" : "Consolidate / copy collection to unified folder"}
                    onClick={async (e) => {
                      e.stopPropagation();
                      try {
                        const destDir = await pickFolder();
                        if (destDir) {
                          const job = await consolidateCollection({
                            sourceId: src.id,
                            destDir,
                            moveFiles: false,
                          });
                          setToastJob(job);
                          pollJobUntilDone();
                        }
                        return;
                      } catch (err: any) {
                        if (err?.message && !String(err.message).includes("pick-folder")) {
                          setExportStatus(err.message);
                          return;
                        }
                      }
                      setConsolidateSource({ id: src.id, name: src.name });
                    }}
                    className="hidden group-hover:block text-zinc-400 hover:text-zinc-100 p-0.5 disabled:opacity-40"
                  >
                    <IconFolderPlus size={12} />
                  </button>
                  <button
                    type="button"
                    disabled={src.online === false}
                    title={src.online === false ? "Drive/folder is offline" : "Rescan"}
                    onClick={async (e) => {
                      e.stopPropagation();
                      setRescanningSourceId(src.id);
                      setBrokenPreviewIds({});
                      try {
                        const job = await rescanLibrarySource(src.id, settings.defaultTypeMap);
                        setToastJob(job);
                        pollJobUntilDone(src.id);
                      } catch (err: any) {
                        setRescanningSourceId(null);
                        setToastJob({
                          active: false,
                          source_id: src.id,
                          phase: "error",
                          label: `Rescan failed: ${src.name}`,
                          detail: err?.message || "Could not start rescan",
                          processed: 0,
                          total: 0,
                          status: "error",
                        });
                      }
                    }}
                    className={cn(
                      "text-zinc-400 hover:text-zinc-100 p-0.5",
                      rescanningSourceId === src.id ? "block text-zinc-100" : "hidden group-hover:block"
                    )}
                  >
                    <IconRefresh size={12} className={rescanningSourceId === src.id ? "animate-spin" : ""} />
                  </button>
                  <button
                    type="button"
                    title="Remove collection"
                    onClick={async (e) => {
                      e.stopPropagation();
                      if (!window.confirm(`Remove "${src.name}" from library? (Files on disk will not be deleted.)`)) {
                        return;
                      }
                      setToastJob({
                        active: true,
                        source_id: src.id,
                        phase: "deleting",
                        label: `Removing ${src.name}...`,
                        detail: "Cleaning up library index",
                        processed: 0,
                        total: 0,
                        status: "running",
                      });
                      try {
                        const updated = await removeLibrarySource(src.id);
                        setStore(updated);
                        if (selectedSource === src.id) setSelectedSource("all");
                        setActiveItem((curr) => (curr && curr.source_id === src.id ? null : curr));
                        setSelectedIds((prev) => {
                          const remaining = new Set(updated.items.map((it) => it.id));
                          return prev.filter((id) => remaining.has(id));
                        });
                        setToastJob({
                          active: false,
                          source_id: src.id,
                          phase: "done",
                          label: `Removed ${src.name}`,
                          detail: `${updated.items.length} items remaining`,
                          processed: 1,
                          total: 1,
                          status: "done",
                        });
                        window.setTimeout(() => {
                          setToastJob((curr) => (curr && !curr.active ? null : curr));
                        }, 3000);
                      } catch (err: any) {
                        setToastJob({
                          active: false,
                          source_id: src.id,
                          phase: "error",
                          label: `Failed to remove ${src.name}`,
                          detail: err?.message || "Could not remove collection",
                          processed: 0,
                          total: 0,
                          status: "error",
                        });
                      }
                    }}
                    className="hidden group-hover:block text-zinc-400 hover:text-red-400 p-0.5"
                  >
                    <IconTrash size={12} />
                  </button>
                </div>
              </div>
            ))}
          </div>
        </div>

        <div>
          <span className="block text-[10px] font-medium text-zinc-500 uppercase tracking-widest mb-1.5 px-2.5">
            Type
          </span>
          <div className="space-y-0.5">
            {(
              [
                ["all", "All"],
                ["model", "3D Models"],
                ["material", "Materials"],
                ["hdri", "HDRIs"],
                ["gobo", "Gobos"],
                ["sequence", "Image Sequences"],
                ["texture", "Textures"],
                ["decal", "Decals & Alphas"],
                ["uasset", "Unreal Packs"],
                ["volume", "Volumes (.vdb)"],
                ["lightprofile", "IES Profiles"],
                ["sbsar", "Substance (.sbsar / .sbs)"],
                ["audio", "Audio"],
                ["video", "Video"],
              ] as const
            )
              .filter(([val]) => val === "all" || (kindCounts[val] || 0) > 0 || kindFilter === val)
              .map(([val, label]) => (
              <button
                key={val}
                type="button"
                onClick={() => setKindFilter(val)}
                className={cn(
                  "w-full text-left px-2.5 py-1.5 rounded-md text-xs transition-colors flex items-center justify-between",
                  kindFilter === val
                    ? "bg-white/[0.08] text-zinc-50 font-medium"
                    : "text-zinc-400 hover:text-zinc-200 hover:bg-white/[0.04]"
                )}
              >
                <span className="truncate">{label}</span>
                <span className="text-[11px] text-zinc-500 tabular-nums">{kindCounts[val] || 0}</span>
              </button>
            ))}
          </div>
        </div>

        {categories.length > 0 && (
          <div>
            <span className="block text-[10px] font-medium text-zinc-500 uppercase tracking-widest mb-1.5 px-2.5">
              Category
            </span>
            <div className="space-y-0.5">
              <button
                type="button"
                onClick={() => setCatFilter("all")}
                className={cn(
                  "w-full text-left px-2.5 py-1.5 rounded-md text-xs transition-colors",
                  catFilter === "all"
                    ? "bg-white/[0.08] text-zinc-50 font-medium"
                    : "text-zinc-400 hover:text-zinc-200 hover:bg-white/[0.04]"
                )}
              >
                All Categories
              </button>
              {(showAllCategories ? categories : categories.slice(0, 8)).map(([cat, count]) => (
                <button
                  key={cat}
                  type="button"
                  onClick={() => setCatFilter(cat)}
                  className={cn(
                    "w-full flex items-center justify-between px-2.5 py-1.5 rounded-md text-xs capitalize transition-colors",
                    catFilter === cat
                      ? "bg-white/[0.08] text-zinc-50 font-medium"
                      : "text-zinc-400 hover:text-zinc-200 hover:bg-white/[0.04]"
                  )}
                >
                  <span>{cat}</span>
                  <span className="text-[11px] text-zinc-500 tabular-nums">{count}</span>
                </button>
              ))}
              {categories.length > 8 && (
                <button
                  type="button"
                  onClick={() => setShowAllCategories((v) => !v)}
                  className="w-full text-left px-2.5 py-1 text-[11px] text-zinc-500 hover:text-zinc-300"
                >
                  {showAllCategories ? "Show less" : `Show all (${categories.length})`}
                </button>
              )}
            </div>
          </div>
        )}

        {tags.length > 0 && (
          <div>
            <span className="block text-[10px] font-medium text-zinc-500 uppercase tracking-widest mb-1.5 px-2.5">
              Tags
            </span>
            <div className="flex flex-wrap gap-1 px-2">
              {tags.map(([tag]) => (
                <button
                  key={tag}
                  type="button"
                  onClick={() => setTagFilter(tagFilter === tag ? null : tag)}
                  className={cn(
                    "px-2 py-0.5 rounded text-[11px] border transition-colors",
                    tagFilter === tag
                      ? "bg-zinc-100 text-zinc-950 border-zinc-100 font-medium"
                      : "bg-white/[0.03] text-zinc-400 border-white/[0.06] hover:text-zinc-200"
                  )}
                >
                  {tag}
                </button>
              ))}
            </div>
          </div>
        )}
      </aside>

      {/* Main Content */}
      <div className="flex-1 flex flex-col overflow-hidden bg-[#0a0b0d]">
        <header className="px-4 py-2.5 bg-[#0f1014] border-b border-white/[0.06] flex items-center justify-between gap-2">
          <div className="relative flex-1 min-w-[120px] max-w-md flex items-center gap-1.5">
            <div className="relative flex-1">
              <IconSearch size={14} className="absolute left-3 top-2.5 text-zinc-500" />
              <input
                ref={searchInputRef}
                type="text"
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                placeholder="Search assets, tags, categories... (/)"
                className="w-full pl-8 pr-3 py-1.5 border rounded-md text-xs"
              />
            </div>
            {hasActiveFilters && (
              <button
                type="button"
                onClick={clearFilters}
                className="px-2.5 py-1.5 rounded-md bg-white/[0.05] hover:bg-white/[0.09] text-[11px] text-zinc-300 shrink-0"
              >
                Clear
              </button>
            )}
          </div>

          <div className="flex items-center gap-1.5 shrink-0">
            {selectedIds.length > 0 && (
              <div className="flex items-center gap-1.5 px-2 py-1 rounded-md bg-white/[0.04] border border-white/[0.08]">
                <button
                  type="button"
                  onClick={() => handleSendIds(selectedIds)}
                  className="px-2 py-1 bg-zinc-100 hover:bg-white text-zinc-950 rounded text-xs font-medium flex items-center gap-1"
                >
                  <IconSend size={12} />
                  Send {selectedIds.length}
                </button>
                <select
                  aria-label="Bulk category"
                  title="Assign category to selected"
                  disabled={bulkBusy}
                  value=""
                  onChange={async (e) => {
                    const cat = e.target.value;
                    if (!cat) return;
                    setBulkBusy(true);
                    try {
                      const updated = await bulkUpdateLibraryItems({
                        itemIds: selectedIds,
                        materialType: cat,
                      });
                      setStore(updated);
                      if (activeItem && selectedIds.includes(activeItem.id)) {
                        const nextActive = updated.items.find((i) => i.id === activeItem.id);
                        if (nextActive) setActiveItem(nextActive);
                      }
                    } catch (err: any) {
                      setExportStatus(`Bulk update failed: ${err?.message || "Error"}`);
                    } finally {
                      setBulkBusy(false);
                    }
                  }}
                  className="px-1.5 py-1 border rounded text-[11px] text-zinc-200 capitalize"
                >
                  <option value="">Category...</option>
                  {CATEGORIES.map((c) => (
                    <option key={c} value={c}>
                      {c}
                    </option>
                  ))}
                </select>
                <div className="flex items-center gap-1">
                  <input
                    type="text"
                    value={bulkTag}
                    onChange={(e) => setBulkTag(e.target.value)}
                    onKeyDown={async (e) => {
                      if (e.key !== "Enter" || !bulkTag.trim() || bulkBusy) return;
                      const tag = bulkTag.trim().toLowerCase();
                      setBulkBusy(true);
                      try {
                        const updated = await bulkUpdateLibraryItems({
                          itemIds: selectedIds,
                          addTags: [tag],
                        });
                        setStore(updated);
                        if (activeItem && selectedIds.includes(activeItem.id)) {
                          const nextActive = updated.items.find((i) => i.id === activeItem.id);
                          if (nextActive) setActiveItem(nextActive);
                        }
                        setBulkTag("");
                      } catch (err: any) {
                        setExportStatus(`Bulk tag failed: ${err?.message || "Error"}`);
                      } finally {
                        setBulkBusy(false);
                      }
                    }}
                    placeholder="+ Tag"
                    className="w-20 px-1.5 py-1 border rounded text-[11px]"
                  />
                </div>
                <button
                  type="button"
                  disabled={bulkBusy}
                  onClick={async () => {
                    setBulkBusy(true);
                    try {
                      const updated = await bulkUpdateLibraryItems({
                        itemIds: selectedIds,
                        favorite: true,
                      });
                      setStore(updated);
                      if (activeItem && selectedIds.includes(activeItem.id)) {
                        const nextActive = updated.items.find((i) => i.id === activeItem.id);
                        if (nextActive) setActiveItem(nextActive);
                      }
                    } catch (err: any) {
                      setExportStatus(`Bulk favorite failed: ${err?.message || "Error"}`);
                    } finally {
                      setBulkBusy(false);
                    }
                  }}
                  title="Mark selected as favorite"
                  className="p-1 bg-white/[0.05] hover:bg-white/[0.1] text-amber-400 rounded"
                >
                  <IconStarFilled size={13} />
                </button>
                <button
                  type="button"
                  onClick={() => setSelectedIds([])}
                  className="px-2 py-1 bg-white/[0.05] hover:bg-white/[0.09] text-zinc-300 rounded text-[11px]"
                  title="Clear selection"
                >
                  Clear
                </button>
              </div>
            )}

            <span className="text-[11px] text-zinc-500 tabular-nums mr-0.5 whitespace-nowrap">
              {displayedItems.length.toLocaleString()} {(groupVariants || groupVariations) && displayedItems.length < filteredItems.length ? `(${filteredItems.length.toLocaleString()}) ` : ""}assets
            </span>

            <button
              type="button"
              onClick={() => setGroupVariants((v) => !v)}
              title="Group 4K/8K resolution variants into a single card"
              className={cn(
                "px-2 py-1 rounded border text-[10px] transition-colors shrink-0",
                groupVariants
                  ? "bg-white/[0.08] border-white/[0.16] text-zinc-100"
                  : "bg-[#121419] border-white/[0.06] text-zinc-500 hover:text-zinc-300"
              )}
            >
              Group 4K/8K
            </button>

            <button
              type="button"
              onClick={() => setGroupVariations((v) => !v)}
              title="Group duplicate and near-duplicate material variations (_v1/_v2, _tint, _alt, _lod, etc.)"
              className={cn(
                "px-2 py-1 rounded border text-[10px] transition-colors shrink-0",
                groupVariations
                  ? "bg-white/[0.08] border-white/[0.16] text-zinc-100"
                  : "bg-[#121419] border-white/[0.06] text-zinc-500 hover:text-zinc-300"
              )}
            >
              Group Variations
            </button>

            <select
              value={sortBy}
              onChange={(e) => setSortBy(e.target.value as any)}
              className="px-2 py-1.5 border rounded-md text-xs text-zinc-300"
              title="Sort by"
              aria-label="Sort by"
            >
              <option value="name">Name</option>
              <option value="favorites">Favorites</option>
              <option value="maps">Most Maps</option>
              <option value="category">Category</option>
            </select>

            <div className="flex border border-white/[0.08] rounded-md overflow-hidden">
              {(["s", "m", "l"] as const).map((sz) => (
                <button
                  key={sz}
                  type="button"
                  onClick={() => setCardSize(sz)}
                  title={sz === "s" ? "Small cards" : sz === "m" ? "Medium cards" : "Large cards"}
                  aria-label={sz === "s" ? "Small cards" : sz === "m" ? "Medium cards" : "Large cards"}
                  className={cn(
                    "px-2 py-1 text-[10px] uppercase transition-colors",
                    cardSize === sz ? "bg-white/[0.1] text-zinc-100" : "bg-[#121419] text-zinc-500 hover:text-zinc-300"
                  )}
                >
                  {sz.toUpperCase()}
                </button>
              ))}
            </div>

            <select
              value={settings.defaultDCC}
              onChange={(e) => handleChangeActiveDcc(e.target.value as any)}
              className="px-2.5 py-1.5 border rounded-md text-xs text-zinc-200"
              title="Active 3D App"
              aria-label="Active 3D App"
            >
              {dccOptions.map((opt) => (
                <option key={opt.dcc} value={opt.dcc}>
                  {opt.label}
                </option>
              ))}
            </select>

            {(settings.defaultDCC === "cinema4d" ||
              settings.defaultDCC === "maya" ||
              settings.defaultDCC === "houdini" ||
              activePluginEngines.length > 0) && (
              <select
                value={
                  settings.renderEngine ||
                  (activePluginEngines.length > 0
                    ? activePluginEngines[0]
                    : settings.defaultDCC === "maya"
                    ? "arnold"
                    : settings.defaultDCC === "houdini"
                    ? "karma"
                    : "redshift")
                }
                onChange={(e) => {
                  const next = { ...settings, renderEngine: e.target.value as any };
                  setSettings(next);
                  saveSettings(next);
                }}
                className="px-2.5 py-1.5 border rounded-md text-xs text-zinc-200"
                title="Render Engine"
                aria-label="Render Engine"
              >
                {activePluginEngines.length > 0 ? (
                  activePluginEngines.map((eng) => (
                    <option key={eng} value={eng}>
                      {eng.toUpperCase()}
                    </option>
                  ))
                ) : (
                  <>
                    {settings.defaultDCC === "houdini" && <option value="karma">Karma</option>}
                    <option value="redshift">Redshift</option>
                    <option value="arnold">Arnold</option>
                    {settings.defaultDCC === "cinema4d" && <option value="octane">Octane</option>}
                  </>
                )}
                <option value="standard">Standard</option>
              </select>
            )}
          </div>
        </header>

        <div className="flex-1 overflow-y-auto p-5">
          {offlineSources.length > 0 &&
            (selectedSource === "all" || offlineSourceIds.has(selectedSource)) && (
              <div className="mb-4 px-3.5 py-2 rounded-md bg-amber-950/40 border border-amber-800/40 text-amber-200 text-xs flex items-center justify-between gap-3">
                <span className="truncate">
                  Drive offline:{" "}
                  <strong className="font-medium">
                    {offlineSources.map((s) => s.name).join(", ")}
                  </strong>{" "}
                  — cached previews are available; reconnect drive to send or rescan.
                </span>
                <button
                  type="button"
                  onClick={async () => {
                    try {
                      const lib = await fetchLibrary();
                      setStore(lib);
                      setBrokenPreviewIds({});
                    } catch (err: any) {
                      setExportStatus(err?.message || "Failed to refresh library");
                    }
                  }}
                  className="px-2.5 py-1 rounded bg-amber-900/50 hover:bg-amber-900/80 border border-amber-700/50 text-[11px] text-amber-100 shrink-0"
                >
                  Check Drive
                </button>
              </div>
            )}
          {loading ? (
            <div className="text-center py-24 text-xs text-zinc-500">Loading library...</div>
          ) : store.items.length === 0 ? (
            <div className="max-w-sm mx-auto text-center py-28 space-y-3">
              <div className="w-11 h-11 mx-auto rounded-lg bg-white/[0.04] border border-white/[0.08] text-zinc-400 flex items-center justify-center">
                <IconFolderPlus size={20} stroke={1.5} />
              </div>
              <h3 className="text-sm font-medium text-zinc-100">No assets yet</h3>
              <p className="text-xs text-zinc-500 leading-relaxed">
                Add a local folder containing 3D models, materials, HDRIs, gobos, or image sequences.
              </p>
              <button
                type="button"
                onClick={async () => {
                  try {
                    const next = await toggleWatcher();
                    setWatcherStatus(next);
                  } catch (err) {
                    console.error(err);
                  }
                }}
                className={cn(
                  "p-0.5 transition-colors",
                  watcherStatus?.enabled
                    ? "text-emerald-400 hover:text-emerald-300"
                    : "text-zinc-500 hover:text-zinc-200"
                )}
                title={
                  watcherStatus?.enabled
                    ? `Auto-Watch ON (${watcherStatus.interval_secs}s)`
                    : "Auto-Watch OFF (click to enable)"
                }
                aria-label="Toggle Auto-Watch"
              >
                {watcherStatus?.enabled ? <IconEye size={13} /> : <IconEyeOff size={13} />}
              </button>
              <button
                type="button"
                onClick={() => setAddOpen(true)}
                className="px-4 py-2 bg-zinc-100 hover:bg-white text-zinc-950 rounded-md text-xs font-medium inline-flex items-center gap-1.5"
              >
                <IconPlus size={14} />
                Add Folder
              </button>
            </div>
          ) : displayedItems.length === 0 ? (
            <div className="text-center py-24 text-xs text-zinc-500">No assets match these filters.</div>
          ) : (
            <>
              <div className={cn("grid gap-3", gridColsClass)}>
                {displayedItems.slice(0, visibleCount).map((item) => {
                  const preview = assetPreviewUrl(
                    item.preview_image ? resolveAssetPath(item.root_path, item.preview_image) : null,
                    true
                  );
                  const isSelected = activeItem?.id === item.id;
                  const isChecked = selectedIds.includes(item.id);
                  return (
                    <div
                      key={item.id}
                      onClick={(e) => {
                        if (e.shiftKey && lastClickedIdRef.current) {
                          const startIdx = displayedItems.findIndex((x) => x.id === lastClickedIdRef.current);
                          const endIdx = displayedItems.findIndex((x) => x.id === item.id);
                          if (startIdx >= 0 && endIdx >= 0) {
                            const [lo, hi] = startIdx <= endIdx ? [startIdx, endIdx] : [endIdx, startIdx];
                            const rangeIds = displayedItems.slice(lo, hi + 1).map((x) => x.id);
                            setSelectedIds((prev) => Array.from(new Set([...prev, ...rangeIds])));
                            lastClickedIdRef.current = item.id;
                            return;
                          }
                        }
                        lastClickedIdRef.current = item.id;
                        if (e.ctrlKey || e.metaKey) {
                          toggleSelect(item.id);
                          return;
                        }
                        setActiveItem(item);
                        setExportStatus(null);
                      }}
                      className={cn(
                        "group rounded-md border bg-[#121419] overflow-hidden cursor-pointer transition-all",
                        isSelected || isChecked
                          ? "border-zinc-200 ring-1 ring-zinc-200"
                          : "border-white/[0.06] hover:border-white/[0.16]"
                      )}
                    >
                      <div className="aspect-square bg-[#0c0d10] relative overflow-hidden flex items-center justify-center">
                        {preview && !brokenPreviewIds[item.id] ? (
                          <img
                            src={preview}
                            alt={item.name}
                            loading="lazy"
                            decoding="async"
                            onError={() => {
                              setBrokenPreviewIds((prev) =>
                                prev[item.id] ? prev : { ...prev, [item.id]: true }
                              );
                            }}
                            className="w-full h-full object-cover"
                          />
                        ) : item.kind === "sbsar" && item.format_ext === "sbs" ? (
                          <div className="w-full h-full bg-gradient-to-br from-[#1f1610] via-[#121318] to-[#0a0b0d] flex flex-col items-center justify-center p-3 text-center gap-1.5">
                            <span className="px-2 py-0.5 rounded bg-amber-950/80 border border-amber-700/50 text-amber-300 text-[10px] font-semibold tracking-wider">
                              SBS · Source Graph
                            </span>
                            <span className="text-[10px] text-zinc-400 truncate max-w-full">
                              {item.material_type}
                            </span>
                          </div>
                        ) : item.kind === "uasset" ? (
                          <div className="w-full h-full bg-gradient-to-br from-[#0e1524] via-[#10131a] to-[#0a0b0d] flex flex-col items-center justify-center p-3 text-center gap-1.5">
                            <span className="px-2 py-0.5 rounded bg-sky-950/80 border border-sky-700/50 text-sky-300 text-[10px] font-semibold tracking-wider">
                              UE · {unrealClassLabel(item)}
                            </span>
                            <span className="text-[10px] text-zinc-400 font-mono truncate max-w-full">
                              {item.uasset_package || item.relative_path}
                            </span>
                          </div>
                        ) : (
                          <div className="flex flex-col items-center gap-1.5">
                            {kindIcon(item.kind)}
                            {brokenPreviewIds[item.id] && (
                              <span className="px-1.5 py-0.5 rounded bg-amber-950/70 border border-amber-800/50 text-amber-300 text-[10px]">
                                Offline
                              </span>
                            )}
                          </div>
                        )}

                        {(item.kind === "sequence" && item.frame_count) || offlineSourceIds.has(item.source_id) ? (
                          <span
                            className={cn(
                              "absolute top-2 left-2 px-1.5 py-0.5 rounded text-[10px] font-mono",
                              offlineSourceIds.has(item.source_id)
                                ? "bg-amber-950/85 border border-amber-800/50 text-amber-300"
                                : "bg-black/75 text-zinc-200"
                            )}
                          >
                            {offlineSourceIds.has(item.source_id)
                              ? item.kind === "sequence" && item.frame_count
                                ? `Offline · ${item.frame_count}f`
                                : "Offline"
                              : `${item.frame_count}f`}
                          </span>
                        ) : null}

                        <button
                          type="button"
                          title={item.favorite ? "Remove from Favorites" : "Add to Favorites"}
                          onClick={(e) => {
                            e.stopPropagation();
                            handleToggleFavorite(item);
                          }}
                          className={cn(
                            "absolute top-1.5 right-1.5 p-1 rounded bg-black/60 transition-opacity",
                            item.favorite ? "opacity-100 text-amber-400" : "opacity-0 group-hover:opacity-100 text-zinc-300 hover:text-amber-300"
                          )}
                        >
                          {item.favorite ? <IconStarFilled size={13} /> : <IconStar size={13} />}
                        </button>

                        {((variantGroupsMap.get(item.id) && variantGroupsMap.get(item.id)!.length > 1) ||
                          (variationGroupsMap.get(item.id) && variationGroupsMap.get(item.id)!.length > 1)) && (
                          <div className="absolute bottom-1.5 right-1.5 flex items-center gap-1">
                            {variationGroupsMap.get(item.id) && variationGroupsMap.get(item.id)!.length > 1 && (
                              <span className="px-1.5 py-0.5 rounded bg-black/75 border border-white/[0.12] text-[9px] text-zinc-200 font-mono">
                                {variationGroupsMap.get(item.id)!.length} vars
                              </span>
                            )}
                            {variantGroupsMap.get(item.id) && variantGroupsMap.get(item.id)!.length > 1 && (
                              <span className="px-1.5 py-0.5 rounded bg-black/75 border border-white/[0.12] text-[9px] text-zinc-200 font-mono">
                                {variantGroupsMap.get(item.id)!.length}×
                              </span>
                            )}
                          </div>
                        )}

                        <input
                          type="checkbox"
                          checked={isChecked}
                          onChange={() => toggleSelect(item.id)}
                          onClick={(e) => e.stopPropagation()}
                          className={cn(
                            "absolute bottom-2 left-2 w-3.5 h-3.5 accent-zinc-100 transition-opacity",
                            isChecked ? "opacity-100" : "opacity-0 group-hover:opacity-100"
                          )}
                        />

                        <button
                          type="button"
                          title={`Send to ${dccLabel(settings.defaultDCC)}`}
                          onClick={(e) => {
                            e.stopPropagation();
                            setActiveItem(item);
                            handleSendIds([item.id]);
                          }}
                          className="opacity-0 group-hover:opacity-100 absolute bottom-2 right-2 px-2 py-1 rounded bg-zinc-100 hover:bg-white text-zinc-950 text-[10px] font-medium shadow transition-opacity flex items-center gap-1"
                        >
                          <IconSend size={11} />
                          Send
                        </button>
                      </div>
                      <div className="px-2.5 py-2">
                        <div className="text-xs font-medium text-zinc-200 truncate" title={item.name}>
                          {item.name}
                        </div>
                        <div className="text-[11px] text-zinc-500 capitalize mt-0.5">
                          {item.material_type} · {KIND_LABELS[item.kind]}
                        </div>
                      </div>
                    </div>
                  );
                })}
              </div>
              {visibleCount < displayedItems.length && (
                <div ref={sentinelRef} className="py-6 text-center text-[11px] text-zinc-600">
                  Loading more...
                </div>
              )}
            </>
          )}
        </div>
      </div>

      {/* Right Inspector */}
      {activeItem && (
        <aside className="w-80 shrink-0 border-l border-white/[0.06] bg-[#0f1014] overflow-y-auto p-4 space-y-5">
          <div className="flex items-start justify-between gap-2">
            <div className="min-w-0">
              <h3 className="text-sm font-medium text-zinc-100 truncate">{activeItem.name}</h3>
              <p className="text-[11px] text-zinc-500">
                {KIND_LABELS[activeItem.kind]}
                {activeItem.kind === "sequence" && activeItem.frame_count
                  ? ` · ${activeItem.frame_count} frames`
                  : ""}
              </p>
            </div>
            <div className="flex items-center gap-0.5">
              <button
                type="button"
                title="Favorite"
                onClick={() => handleToggleFavorite(activeItem)}
                className="p-1 text-zinc-500 hover:text-amber-400"
              >
                {activeItem.favorite ? <IconStarFilled size={15} className="text-amber-400" /> : <IconStar size={15} />}
              </button>
              <button
                type="button"
                title="Open Folder"
                onClick={() => {
                  const dir = resolveAssetPath(activeItem.root_path, activeItem.relative_path).replace(/\/[^/]+$/, "");
                  openFolder(dir).catch(() => {});
                }}
                className="p-1 text-zinc-500 hover:text-zinc-200"
              >
                <IconFolderOpen size={15} />
              </button>
              <button
                type="button"
                title="Close"
                aria-label="Close inspector"
                onClick={() => setActiveItem(null)}
                className="text-zinc-500 hover:text-zinc-200 p-1"
              >
                <IconX size={15} />
              </button>
            </div>
          </div>

          <div className="aspect-square rounded-md bg-[#0a0b0d] overflow-hidden flex items-center justify-center border border-white/[0.06] relative">
            {(() => {
              const ext = (
                activeItem.format_ext ||
                activeItem.relative_path.split(".").pop() ||
                ""
              ).toLowerCase();
              const matchedPlugin = ext
                ? plugins.find(
                    (p) =>
                      p.enabled &&
                      p.visualizer &&
                      p.visualizer.extensions.some(
                        (x) => x.toLowerCase().replace(/^\./, "") === ext
                      )
                  )
                : undefined;
              if (matchedPlugin?.visualizer && !offlineSourceIds.has(activeItem.source_id)) {
                const abs = resolveAssetPath(activeItem.root_path, activeItem.relative_path);
                const mediaUrl = assetPreviewUrl(abs, false) || "";
                const visSrc = pluginFileUrl(matchedPlugin.id, matchedPlugin.visualizer.file, {
                  media: mediaUrl,
                  name: activeItem.name,
                });
                return (
                  <>
                    <iframe
                      sandbox="allow-scripts"
                      title={matchedPlugin.visualizer.title}
                      src={visSrc}
                      className="w-full h-full border-0 bg-[#0a0b0d]"
                    />
                    <button
                      type="button"
                      onClick={() =>
                        setLightbox({
                          label: `${activeItem.name} · ${matchedPlugin.visualizer!.title}`,
                          url: visSrc,
                          file: activeItem.relative_path,
                          isIframe: true,
                        })
                      }
                      title="Expand visualizer (Space)"
                      className="absolute top-2 right-2 px-2 py-0.5 rounded bg-black/75 border border-white/[0.1] text-[10px] text-zinc-200 hover:bg-black"
                    >
                      Expand
                    </button>
                  </>
                );
              }
              return null;
            })() || ((activeItem.kind === "material" || activeItem.kind === "sbsar") &&
            previewMode === "3d" &&
            Object.keys(activeItem.texture_overrides).length > 0 ? (
              <MaterialPreview3D
                item={activeItem}
                onCanvasReady={handleCanvasReady}
              />
            ) : activeItem.kind === "model" &&
              previewMode === "3d" &&
              /\.(obj|glb|gltf|stl)$/i.test(activeItem.relative_path) ? (
              <ModelPreview3D
                item={activeItem}
                onCanvasReady={handleCanvasReady}
              />
            ) : activeItem.kind === "hdri" && previewMode === "3d" ? (
              <HdriSkybox3D item={activeItem} />
            ) : activeSequenceFrameUrl ? (
              <img
                src={activeSequenceFrameUrl}
                alt={activeItem.name}
                onError={(e) => {
                  e.currentTarget.style.display = "none";
                }}
                className="w-full h-full object-cover"
              />
            ) : activeItem.kind === "sbsar" &&
              (activeItem.format_ext === "sbs" || activeItem.format_ext === "sbsar") ? (
              <div className="w-full h-full bg-gradient-to-br from-[#1f1610] via-[#121318] to-[#0a0b0d] flex flex-col items-center justify-center p-4 text-center gap-2">
                <span className="px-2.5 py-1 rounded bg-amber-950/80 border border-amber-700/50 text-amber-300 text-xs font-semibold tracking-wider">
                  {renderingSbs
                    ? `Rendering .${activeItem.format_ext} Preview...`
                    : activeItem.format_ext === "sbs"
                    ? "Substance Designer Source (.sbs)"
                    : "Substance Archive (.sbsar)"}
                </span>
                <span className="text-[11px] text-zinc-400">
                  {renderingSbs
                    ? "Running sbscooker + sbsrender (512×512)..."
                    : sbsError ||
                      (activeItem.format_ext === "sbs"
                        ? "Procedural XML node graph"
                        : "Procedural Substance material")}
                </span>
              </div>
            ) : activeItem.kind === "uasset" ? (
              <div className="w-full h-full bg-gradient-to-br from-[#0e1524] via-[#10131a] to-[#0a0b0d] flex flex-col items-center justify-center p-4 text-center gap-2">
                <span className="px-2.5 py-1 rounded bg-sky-950/80 border border-sky-700/50 text-sky-300 text-xs font-semibold tracking-wider">
                  Unreal Engine Only · {unrealClassLabel(activeItem)}
                </span>
                <span className="text-[11px] text-zinc-400 font-mono break-all">
                  {activeItem.uasset_package || activeItem.relative_path}
                </span>
              </div>
            ) : (
              kindIcon(activeItem.kind)
            ))}

            {(((activeItem.kind === "material" || activeItem.kind === "sbsar") &&
              Object.keys(activeItem.texture_overrides).length > 0) ||
              (activeItem.kind === "model" && /\.(obj|glb|gltf|stl)$/i.test(activeItem.relative_path)) ||
              activeItem.kind === "hdri") && (
              <div className="absolute top-2 right-2 flex rounded overflow-hidden border border-white/[0.1] bg-black/70">
                <button
                  type="button"
                  onClick={() => setPreviewMode("2d")}
                  className={cn(
                    "px-2 py-0.5 text-[10px]",
                    previewMode === "2d" ? "bg-zinc-100 text-zinc-950 font-medium" : "text-zinc-400"
                  )}
                >
                  2D
                </button>
                <button
                  type="button"
                  onClick={() => setPreviewMode("3d")}
                  className={cn(
                    "px-2 py-0.5 text-[10px]",
                    previewMode === "3d" ? "bg-zinc-100 text-zinc-950 font-medium" : "text-zinc-400"
                  )}
                >
                  {activeItem.kind === "hdri" ? "360°" : "3D"}
                </button>
              </div>
            )}
          </div>

          {activeItem.kind === "sequence" && activeItem.sequence_frames && activeItem.sequence_frames.length > 1 && (
            <div className="p-2.5 rounded-md bg-[#15171c] border border-white/[0.06] space-y-2">
              <div className="flex items-center justify-between">
                <button
                  type="button"
                  onClick={() => setSeqPlaying(!seqPlaying)}
                  className="px-2.5 py-1 rounded bg-zinc-100 hover:bg-white text-zinc-950 text-[11px] font-medium flex items-center gap-1"
                >
                  {seqPlaying ? <IconPlayerPause size={12} /> : <IconPlayerPlay size={12} />}
                  {seqPlaying ? "Pause" : "Play"}
                </button>
                <span className="text-[11px] text-zinc-400 font-mono tabular-nums">
                  {seqFrame + 1} / {activeItem.sequence_frames.length}
                </span>
              </div>
              <input
                type="range"
                min={0}
                max={activeItem.sequence_frames.length - 1}
                value={seqFrame}
                onChange={(e) => {
                  setSeqPlaying(false);
                  setSeqFrame(Number(e.target.value));
                }}
                className="w-full accent-zinc-200"
              />
            </div>
          )}

          <div className="space-y-2">
            {(brokenPreviewIds[activeItem.id] || offlineSourceIds.has(activeItem.source_id)) && (
              <div className="p-2 rounded-md bg-amber-950/50 border border-amber-800/50 text-amber-300 text-[11px]">
                {offlineSourceIds.has(activeItem.source_id)
                  ? `Drive offline (${activeItem.root_path}) — reconnect drive to send or inspect full files.`
                  : "Source files not found on disk — check external drive or rescan."}
              </div>
            )}
            <button
              type="button"
              disabled={offlineSourceIds.has(activeItem.source_id)}
              title={offlineSourceIds.has(activeItem.source_id) ? "Reconnect source drive to send" : undefined}
              onClick={() => handleSendIds([activeItem.id])}
              className="w-full py-2 bg-zinc-100 hover:bg-white disabled:opacity-40 disabled:cursor-not-allowed text-zinc-950 rounded-md text-xs font-medium flex items-center justify-center gap-1.5"
            >
              <IconSend size={14} />
              Send to {activeItem.kind === "uasset" ? "Unreal Engine" : dccLabel(settings.defaultDCC)}
            </button>
            {activeItem.kind === "uasset" && (
              <div className="text-[10px] text-sky-300/90 text-center">
                Unreal Engine Only (.uasset / .umap)
              </div>
            )}
            {previewMode === "3d" &&
              (((activeItem.kind === "material" || activeItem.kind === "sbsar") &&
                Object.keys(activeItem.texture_overrides).length > 0) ||
                (activeItem.kind === "model" && /\.(obj|glb|gltf|stl)$/i.test(activeItem.relative_path))) && (
              <button
                type="button"
                disabled={savingThumb}
                onClick={async () => {
                  const dataUrl = capture3DRef.current?.();
                  if (!dataUrl) return;
                  setSavingThumb(true);
                  try {
                    const updated = await saveCustomPreview(activeItem.id, dataUrl);
                    setStore((prev) => ({
                      ...prev,
                      items: prev.items.map((i) => (i.id === updated.id ? updated : i)),
                    }));
                    setActiveItem(updated);
                  } catch (err: any) {
                    setExportStatus(`Save preview failed: ${err?.message || "Could not save thumbnail"}`);
                  } finally {
                    setSavingThumb(false);
                  }
                }}
                className="w-full py-1.5 bg-white/[0.05] hover:bg-white/[0.09] border border-white/[0.08] text-zinc-300 rounded-md text-[11px] font-medium"
              >
                {savingThumb ? "Saving Thumbnail..." : "Use 3D Render as Card Thumbnail"}
              </button>
            )}
            {exportStatus && (
              <div
                className={cn(
                  "p-2 rounded-md border text-xs flex items-center gap-1.5",
                  /failed|error/i.test(exportStatus)
                    ? "bg-red-950/90 border-red-700/70 text-red-200"
                    : "bg-emerald-950/50 border-emerald-800/50 text-emerald-300"
                )}
              >
                {/failed|error/i.test(exportStatus) ? (
                  <IconX size={14} className="shrink-0" />
                ) : (
                  <IconCheck size={14} className="shrink-0" />
                )}
                <span>{exportStatus}</span>
              </div>
            )}
          </div>

          {(activeItem.pack_name ||
            activeItem.uasset_package ||
            activeItem.engine_version ||
            activeItem.substance_metadata ||
            activeItem.resolution ||
            activeItem.classification_source ||
            (variantGroupsMap.get(activeItem.id)?.length ?? 0) > 1 ||
            (variationGroupsMap.get(activeItem.id)?.length ?? 0) > 1 ||
            (activeItem.lod_variants && activeItem.lod_variants.length > 1)) && (
            <div className="p-2.5 rounded-md bg-white/[0.02] border border-white/[0.06] space-y-1.5 text-[11px]">
              {variationGroupsMap.get(activeItem.id) && variationGroupsMap.get(activeItem.id)!.length > 1 && (
                <div className="flex items-center justify-between gap-2">
                  <label htmlFor="inspector-variation-select" className="text-zinc-500 shrink-0">
                    Variation
                  </label>
                  <select
                    id="inspector-variation-select"
                    value={activeItem.id}
                    onChange={(e) => {
                      const next = variationGroupsMap.get(activeItem.id)?.find((v) => v.id === e.target.value);
                      if (next) setActiveItem(next);
                    }}
                    className="max-w-[155px] bg-[#14161b] border border-white/[0.1] rounded px-1.5 py-0.5 text-[10px] text-zinc-200 focus:outline-none focus:border-zinc-400"
                  >
                    {variationGroupsMap.get(activeItem.id)!.map((v) => (
                      <option key={v.id} value={v.id}>
                        {v.name}{v.resolution ? ` (${v.resolution})` : ""}
                      </option>
                    ))}
                  </select>
                </div>
              )}
              {variantGroupsMap.get(activeItem.id) && variantGroupsMap.get(activeItem.id)!.length > 1 && (
                <div className="flex items-center justify-between gap-2">
                  <label htmlFor="inspector-res-variant-select" className="text-zinc-500 shrink-0">
                    Variant
                  </label>
                  <select
                    id="inspector-res-variant-select"
                    value={activeItem.id}
                    onChange={(e) => {
                      const next = variantGroupsMap.get(activeItem.id)?.find((v) => v.id === e.target.value);
                      if (next) setActiveItem(next);
                    }}
                    className="max-w-[155px] bg-[#14161b] border border-white/[0.1] rounded px-1.5 py-0.5 text-[10px] text-zinc-200 focus:outline-none focus:border-zinc-400"
                  >
                    {variantGroupsMap.get(activeItem.id)!.map((v) => (
                      <option key={v.id} value={v.id}>
                        {(v.resolution || "Std")} · {v.name}
                      </option>
                    ))}
                  </select>
                </div>
              )}
              {activeItem.resolution && (
                <div className="flex items-center justify-between gap-2">
                  <span className="text-zinc-500">Resolution</span>
                  <span className="text-zinc-200 font-mono text-[10px]">
                    {activeItem.resolution}
                    {activeItem.width && activeItem.height
                      ? ` (${activeItem.width}×${activeItem.height})`
                      : ""}
                  </span>
                </div>
              )}
              {activeItem.classification_source && (
                <div className="flex items-center justify-between gap-2">
                  <span className="text-zinc-500">Classifier</span>
                  <span className="text-zinc-300 capitalize">
                    {activeItem.user_locked
                      ? "User Locked"
                      : activeItem.classification_source === "unsure" || activeItem.classification_source === "fallback"
                      ? "Not Sure"
                      : activeItem.classification_source}
                    {typeof activeItem.classification_confidence === "number"
                      ? ` (${Math.round(activeItem.classification_confidence * 100)}%)`
                      : ""}
                  </span>
                </div>
              )}
              {activeItem.pack_name && (
                <div className="flex items-center justify-between gap-2">
                  <span className="text-zinc-500">Kit / Pack</span>
                  <span className="text-zinc-200 font-medium truncate">{activeItem.pack_name}</span>
                </div>
              )}
              {activeItem.lod_variants && activeItem.lod_variants.length > 1 && (
                <div className="flex items-center justify-between gap-2">
                  <label htmlFor="inspector-lod-select" className="text-zinc-500 shrink-0">
                    LOD Level
                  </label>
                  <select
                    id="inspector-lod-select"
                    value={selectedVariant || activeItem.lod_variants[0]}
                    onChange={(e) => setSelectedVariant(e.target.value)}
                    className="max-w-[155px] bg-[#14161b] border border-white/[0.1] rounded px-1.5 py-0.5 text-[10px] text-zinc-200 focus:outline-none focus:border-zinc-400"
                  >
                    {activeItem.lod_variants.map((v, idx) => {
                      const fileName = v.split("/").pop() || v;
                      const lodMatch = fileName.match(/lod[_-]?(\d+)/i);
                      const label = lodMatch ? `LOD${lodMatch[1]} · ${fileName}` : `Variant ${idx + 1} · ${fileName}`;
                      return (
                        <option key={v} value={v}>
                          {label}
                        </option>
                      );
                    })}
                  </select>
                </div>
              )}
              {activeItem.uasset_package && (
                <div className="space-y-0.5">
                  <div className="text-zinc-500">Unreal Package (1-Click Dependencies)</div>
                  <div className="text-zinc-300 font-mono text-[10px] truncate" title={activeItem.uasset_package}>
                    {activeItem.uasset_package}
                  </div>
                </div>
              )}
              {activeItem.engine_version && (
                <div className="flex items-center justify-between gap-2">
                  <span className="text-zinc-500">Unreal Version</span>
                  <span className="text-zinc-200 font-mono text-[10px]">UE {activeItem.engine_version}</span>
                </div>
              )}
              {activeItem.substance_metadata && (
                <div className="space-y-1 pt-0.5">
                  {activeItem.substance_metadata.graphs.length > 0 && (
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-zinc-500">Substance Graphs</span>
                      <span className="text-zinc-200 font-mono text-[10px] truncate">
                        {activeItem.substance_metadata.graphs.join(", ")}
                      </span>
                    </div>
                  )}
                  {activeItem.substance_metadata.outputs.length > 0 && (
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-zinc-500">Outputs</span>
                      <span className="text-zinc-300 font-mono text-[10px] truncate">
                        {activeItem.substance_metadata.outputs.join(", ")}
                      </span>
                    </div>
                  )}
                </div>
              )}
            </div>
          )}

          <div>
            <label htmlFor="inspector-category" className="block text-[10px] uppercase tracking-widest text-zinc-500 mb-1.5">
              Category
            </label>
            <select
              id="inspector-category"
              value={activeItem.material_type}
              onChange={(e) => handleSaveItem(activeItem, activeItem.tags, e.target.value)}
              className="w-full px-2.5 py-1.5 border rounded-md text-xs capitalize"
            >
              {CATEGORIES.map((c) => (
                <option key={c} value={c}>
                  {c}
                </option>
              ))}
            </select>
          </div>

          <div>
            <label className="block text-[10px] uppercase tracking-widest text-zinc-500 mb-1.5">Tags</label>
            <div className="flex flex-wrap gap-1 mb-2">
              {activeItem.tags.map((tag) => (
                <span
                  key={tag}
                  className="inline-flex items-center gap-1 px-2 py-0.5 rounded bg-white/[0.04] border border-white/[0.07] text-zinc-300 text-[11px]"
                >
                  {tag}
                  <button
                    type="button"
                    aria-label={`Remove tag ${tag}`}
                    onClick={() => handleRemoveTag(tag)}
                    className="text-zinc-500 hover:text-red-400"
                  >
                    <IconX size={10} />
                  </button>
                </span>
              ))}
            </div>
            <div className="flex gap-1.5">
              <input
                type="text"
                value={newTag}
                onChange={(e) => setNewTag(e.target.value)}
                onKeyDown={(e) => e.key === "Enter" && handleAddTag()}
                placeholder="Add tag..."
                className="flex-1 px-2.5 py-1.5 border rounded-md text-xs"
              />
              <button
                type="button"
                onClick={handleAddTag}
                className="px-2.5 py-1.5 bg-white/[0.05] hover:bg-white/[0.09] border border-white/[0.08] rounded-md text-xs text-zinc-200"
              >
                Add
              </button>
            </div>
          </div>

          <div className="pt-3 border-t border-white/[0.06] space-y-2">
            <div className="flex items-center justify-between gap-2">
              <span className="text-[10px] uppercase tracking-widest text-zinc-500">
                {activeItem.kind === "material" || activeItem.kind === "model" ? "Texture Passes" : "Source File"}
              </span>
              <div className="flex items-center gap-2">
                {(activeItem.kind === "material" || activeItem.kind === "model") && (
                  <button
                    type="button"
                    disabled={analyzingUniform || offlineSourceIds.has(activeItem.source_id)}
                    onClick={async () => {
                      setAnalyzingUniform(true);
                      try {
                        const updated = await analyzeUniformMaps(activeItem.id);
                        setActiveItem(updated);
                        setStore((prev) => ({
                          ...prev,
                          items: prev.items.map((it) => (it.id === updated.id ? updated : it)),
                        }));
                      } catch (err: any) {
                        setExportStatus(`Uniform check failed: ${err?.message || "Could not analyze maps"}`);
                      } finally {
                        setAnalyzingUniform(false);
                      }
                    }}
                    title="Detect constant/uniform maps (e.g. solid-black metalness) to replace with scalar values in DCCs"
                    className="text-[10px] text-zinc-400 hover:text-zinc-100 disabled:opacity-40"
                  >
                    {analyzingUniform ? "Checking..." : "Check Constant"}
                  </button>
                )}
                <span className="text-[10px] text-zinc-600">Click · Drag</span>
              </div>
            </div>
            <div className="space-y-1.5">
              {PBR_PASSES.filter(({ key }) =>
                activeItem.kind === "material" ||
                activeItem.kind === "model" ||
                (activeItem.kind === "sbsar" && Object.keys(activeItem.texture_overrides).length > 0)
                  ? true
                  : Boolean(activeItem.texture_overrides[key])
              ).map(({ key, label }) => {
                const rel = activeItem.texture_overrides[key];
                const isOver = dragOverPass === key;
                const abs = rel ? resolveAssetPath(activeItem.root_path, rel) : null;
                const thumbUrl = abs ? assetPreviewUrl(abs, true) : null;
                const fullUrl = abs ? assetPreviewUrl(abs, false) : null;
                return (
                  <div
                    key={key}
                    draggable={Boolean(rel)}
                    onDragStart={() => rel && setDragPass(key)}
                    onDragEnd={() => {
                      setDragPass(null);
                      setDragOverPass(null);
                    }}
                    onDragOver={(e) => {
                      e.preventDefault();
                      setDragOverPass(key);
                    }}
                    onDragLeave={() => setDragOverPass(null)}
                    onDrop={(e) => {
                      e.preventDefault();
                      handleDropPass(key);
                    }}
                    onClick={() => {
                      if (rel && fullUrl) {
                        setLightbox({ label, url: fullUrl, file: rel });
                      }
                    }}
                    className={cn(
                      "rounded-md p-1.5 border transition-colors flex items-center gap-2",
                      rel
                        ? "bg-[#15171c] border-white/[0.07] cursor-pointer hover:border-white/[0.18]"
                        : "bg-[#0c0d10] border-dashed border-white/[0.05]",
                      isOver && "border-zinc-300 bg-white/[0.06]"
                    )}
                  >
                    {rel && thumbUrl ? (
                      <>
                        <IconGripVertical size={13} className="text-zinc-600 shrink-0 cursor-grab" />
                        <img
                          src={thumbUrl}
                          alt={label}
                          decoding="async"
                          onError={(e) => {
                            e.currentTarget.style.display = "none";
                          }}
                          className="w-8 h-8 rounded object-cover bg-[#0a0b0d] border border-white/[0.06] shrink-0"
                        />
                        <div className="min-w-0 flex-1">
                          <div className="flex items-center gap-1.5">
                            <span className="text-[11px] font-medium text-zinc-200">{label}</span>
                            {typeof activeItem.uniform_maps?.[key] === "number" && (
                              <span
                                className="px-1.5 py-0.2 rounded bg-emerald-950/70 border border-emerald-700/40 text-emerald-300 text-[9px] font-mono"
                                title="Uniform constant map detected — wired as scalar value in DCCs to save VRAM"
                              >
                                Constant {activeItem.uniform_maps[key].toFixed(2)}
                              </span>
                            )}
                          </div>
                          <div className="text-[10px] text-zinc-500 truncate" title={rel}>
                            {rel.split("/").pop()}
                          </div>
                        </div>
                        <button
                          type="button"
                          title={abs ? `Copy path: ${abs}` : "Copy path"}
                          onClick={(e) => {
                            e.stopPropagation();
                            if (!abs) return;
                            navigator.clipboard?.writeText(abs).catch(() => {});
                            setCopiedPass(key);
                            window.setTimeout(() => {
                              setCopiedPass((prev) => (prev === key ? null : prev));
                            }, 1500);
                          }}
                          className="text-zinc-500 hover:text-zinc-200 p-1"
                        >
                          {copiedPass === key ? (
                            <IconCheck size={12} className="text-emerald-400" />
                          ) : (
                            <IconCopy size={12} />
                          )}
                        </button>
                        <button
                          type="button"
                          title="Clear pass"
                          onClick={(e) => {
                            e.stopPropagation();
                            handleClearPass(key);
                          }}
                          className="text-zinc-500 hover:text-red-400 p-1"
                        >
                          <IconX size={12} />
                        </button>
                      </>
                    ) : (
                      <div className="flex items-center justify-between w-full px-1 py-1">
                        <span className="text-[11px] text-zinc-500">{label}</span>
                        <span className="text-[10px] text-zinc-700">Empty</span>
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          </div>
        </aside>
      )}

      {/* Texture Pass Lightbox Popup */}
      {lightbox && (
        <div
          className="fixed inset-0 bg-black/85 backdrop-blur-sm flex items-center justify-center z-50 p-6"
          onClick={() => setLightbox(null)}
        >
          <div
            className="bg-[#121419] border border-white/[0.08] rounded-lg max-w-2xl w-full overflow-hidden shadow-2xl"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="flex items-center justify-between px-4 py-3 border-b border-white/[0.06]">
              <div className="min-w-0">
                <div className="text-sm font-medium text-zinc-100">{lightbox.label}</div>
                <div className="text-xs text-zinc-500 truncate">{lightbox.file}</div>
              </div>
              <button
                type="button"
                onClick={() => setLightbox(null)}
                className="text-zinc-400 hover:text-white p-1"
              >
                <IconX size={18} />
              </button>
            </div>
            <div className="bg-[#0a0b0d] p-4 flex items-center justify-center max-h-[75vh]">
              {lightbox.isIframe ? (
                <iframe
                  sandbox="allow-scripts allow-same-origin"
                  title={lightbox.label}
                  src={lightbox.url}
                  className="w-full h-[65vh] border-0 rounded bg-[#0a0b0d]"
                />
              ) : (
                <img
                  src={lightbox.url}
                  alt={lightbox.label}
                  className="max-h-[68vh] max-w-full object-contain rounded"
                />
              )}
            </div>
          </div>
        </div>
      )}

      <AddToLibraryModal
        open={addOpen}
        onClose={() => setAddOpen(false)}
        onAdded={(job) => {
          setToastJob(job);
          setRescanningSourceId(job.source_id);
          pollJobUntilDone(job.source_id);
        }}
      />

      <FolderPickerModal
        open={Boolean(relinkSource)}
        onClose={() => setRelinkSource(null)}
        onSelect={async (newPath) => {
          if (!relinkSource) return;
          const target = relinkSource;
          setRelinkSource(null);
          try {
            const updated = await relinkLibrarySource(target.id, newPath);
            setStore(updated);
            setBrokenPreviewIds({});
            setExportStatus(`Relinked ${target.name} to ${newPath}`);
          } catch (err: any) {
            setExportStatus(`Relink failed: ${err?.message || "Could not relink source"}`);
          }
        }}
      />

      <FolderPickerModal
        open={Boolean(consolidateSource)}
        onClose={() => setConsolidateSource(null)}
        onSelect={async (destDir) => {
          if (!consolidateSource) return;
          const target = consolidateSource;
          setConsolidateSource(null);
          try {
            const job = await consolidateCollection({
              sourceId: target.id,
              destDir,
              moveFiles: false,
            });
            setToastJob(job);
            pollJobUntilDone();
          } catch (err: any) {
            setExportStatus(err?.message || "Consolidate failed");
          }
        }}
      />

      {/* Export Status Toast when Inspector is closed (e.g. batch Send N) */}
      {exportStatus && !activeItem && (
        <div
          data-testid="export-status-banner"
          className={cn(
            "fixed bottom-4 right-4 z-50 max-w-sm rounded-lg border backdrop-blur-md shadow-2xl px-3.5 py-2.5 text-xs flex items-center gap-2",
            /failed|error/i.test(exportStatus)
              ? "border-red-700/70 bg-red-950/90 text-red-200"
              : "border-emerald-800/60 bg-[#121419]/95 text-emerald-300"
          )}
        >
          {/failed|error/i.test(exportStatus) ? (
            <IconX size={14} className="shrink-0" />
          ) : (
            <IconCheck size={14} className="shrink-0" />
          )}
          <span className="truncate">{exportStatus}</span>
          <button
            type="button"
            aria-label="Dismiss export status"
            onClick={() => setExportStatus(null)}
            className="text-zinc-400 hover:text-zinc-100 p-0.5 ml-1"
          >
            <IconX size={13} />
          </button>
        </div>
      )}

      {/* Glassmorphism Onboarding Tutorial Overlay */}
      {showTutorial && (
        <div className="fixed inset-0 z-50 bg-black/70 backdrop-blur-md flex items-center justify-center p-4">
          <div className="max-w-lg w-full rounded-2xl backdrop-blur-xl bg-[#0e1015]/80 border border-white/[0.14] shadow-2xl p-6 space-y-5">
            <div className="flex items-center justify-between gap-3">
              <div className="flex items-center gap-3">
                <img src="/logo.svg" alt="Asset Bridge" className="w-9 h-9 rounded-lg" />
                <div>
                  <h2 className="text-sm font-semibold text-zinc-100">
                    {
                      [
                        "Welcome to Asset Bridge",
                        "Add a Local Folder",
                        "Connect Your 3D App",
                        "Preview & 1-Click Send",
                      ][tutorialStep]
                    }
                  </h2>
                  <p className="text-[11px] text-zinc-400">
                    Step {tutorialStep + 1} of 4
                  </p>
                </div>
              </div>
              <button
                type="button"
                onClick={dismissTutorial}
                className="text-xs text-zinc-400 hover:text-zinc-100 px-2 py-1 rounded-md hover:bg-white/[0.06]"
              >
                Skip Tutorial
              </button>
            </div>

            <div className="p-4 rounded-xl bg-white/[0.03] border border-white/[0.08] text-xs text-zinc-300 leading-relaxed min-h-[88px] flex items-center">
              {tutorialStep === 0 && (
                <p>
                  Asset Bridge is a zero-copy, offline-first 3D asset browser and DCC bridge. Index PBR materials, 3D models, HDRIs, Substance graphs, Unreal packs, audio, and video in place—without duplicating files.
                </p>
              )}
              {tutorialStep === 1 && (
                <p>
                  Click <strong>Add Folder</strong> in the left sidebar to scan any local or external drive. Asset Bridge automatically filters out UI screenshots and groups 4K/8K resolution variants into clean cards.
                </p>
              )}
              {tutorialStep === 2 && (
                <p>
                  Open <strong>Settings</strong> to install 1-click live connectors for Blender, Unreal Engine, Cinema 4D, Maya, Houdini, Unity, Godot, 3ds Max, or Substance Painter, and manage community plugins.
                </p>
              )}
              {tutorialStep === 3 && (
                <p>
                  Click any card to inspect interactive WebGL2 3D material spheres, 3D meshes, 360° HDRI skyboxes, and audio/video players—then press <strong>Send</strong> to import directly into your active 3D app.
                </p>
              )}
            </div>

            <div className="flex items-center justify-between pt-1">
              <div className="flex items-center gap-1.5">
                {[0, 1, 2, 3].map((idx) => (
                  <button
                    key={idx}
                    type="button"
                    aria-label={`Go to step ${idx + 1}`}
                    onClick={() => setTutorialStep(idx)}
                    className={cn(
                      "h-1.5 rounded-full transition-all",
                      tutorialStep === idx ? "w-5 bg-zinc-100" : "w-1.5 bg-zinc-600 hover:bg-zinc-400"
                    )}
                  />
                ))}
              </div>

              <div className="flex items-center gap-2">
                {tutorialStep > 0 && (
                  <button
                    type="button"
                    onClick={() => setTutorialStep((s) => Math.max(0, s - 1))}
                    className="px-3 py-1.5 rounded-md bg-white/[0.06] hover:bg-white/[0.1] border border-white/[0.08] text-xs text-zinc-200"
                  >
                    Back
                  </button>
                )}
                {tutorialStep < 3 ? (
                  <button
                    type="button"
                    onClick={() => setTutorialStep((s) => Math.min(3, s + 1))}
                    className="px-3.5 py-1.5 rounded-md bg-zinc-100 hover:bg-white text-zinc-950 text-xs font-medium"
                  >
                    Next
                  </button>
                ) : (
                  <button
                    type="button"
                    onClick={dismissTutorial}
                    className="px-3.5 py-1.5 rounded-md bg-zinc-100 hover:bg-white text-zinc-950 text-xs font-medium"
                  >
                    Get Started
                  </button>
                )}
              </div>
            </div>
          </div>
        </div>
      )}

      {/* Bottom-Left Progress Notification */}
      {(toastJob || batchRender) && (
        <div className="fixed bottom-4 left-14 z-50 w-80 rounded-lg border border-white/[0.1] bg-[#121419]/95 backdrop-blur-md shadow-2xl p-3.5 space-y-2">
          <div className="flex items-start justify-between gap-2">
            <div className="flex items-center gap-2 min-w-0">
              {toastJob?.active || batchRender ? (
                <IconLoader2 size={15} className="animate-spin text-zinc-200 shrink-0" />
              ) : toastJob?.phase === "error" ? (
                <IconX size={15} className="text-red-400 shrink-0" />
              ) : (
                <IconCheck size={15} className="text-emerald-400 shrink-0" />
              )}
              <div className="min-w-0">
                <div className="text-xs font-medium text-zinc-100 truncate">
                  {batchRender && (!toastJob || !toastJob.active)
                    ? "Rendering 3D Material Previews"
                    : toastJob?.label}
                </div>
                <div className="text-[11px] text-zinc-400 truncate">
                  {batchRender && (!toastJob || !toastJob.active)
                    ? `${batchRender.done} / ${batchRender.total} materials`
                    : toastJob?.detail}
                </div>
              </div>
            </div>
            <button
              type="button"
              onClick={() => {
                if (batchRender) {
                  cancelBatchRef.current = true;
                  setBatchRender(null);
                }
                setToastJob(null);
              }}
              className="text-zinc-500 hover:text-zinc-200 p-0.5"
            >
              <IconX size={13} />
            </button>
          </div>

          <div className="h-1 w-full rounded-full bg-white/[0.08] overflow-hidden">
            {batchRender && (!toastJob || !toastJob.active) ? (
              <div
                className="h-full bg-zinc-100 transition-all duration-150"
                style={{ width: `${Math.round((batchRender.done / Math.max(1, batchRender.total)) * 100)}%` }}
              />
            ) : toastJob?.active && toastJob.total > 0 ? (
              <div
                className="h-full bg-zinc-100 transition-all duration-150"
                style={{ width: `${Math.round((toastJob.processed / toastJob.total) * 100)}%` }}
              />
            ) : toastJob?.active ? (
              <div className="h-full w-1/3 bg-zinc-100 animate-pulse rounded-full" />
            ) : (
              <div
                className={cn(
                  "h-full w-full",
                  toastJob?.phase === "error" ? "bg-red-500" : "bg-emerald-400"
                )}
              />
            )}
          </div>
        </div>
      )}
    </div>
  );
}
