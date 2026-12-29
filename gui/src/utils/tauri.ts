export type DccTarget = "unreal" | "cinema4d" | "blender" | "maya" | "houdini" | (string & {});
export type RenderEngine = "standard" | "redshift" | "arnold" | "octane" | "karma" | (string & {});

export function normalizeEngineForDcc(
  dcc: DccTarget,
  engine?: RenderEngine,
  pluginEngines?: string[],
): RenderEngine {
  if (dcc === "cinema4d") {
    return engine && ["redshift", "arnold", "octane", "standard"].includes(engine) ? engine : "redshift";
  }
  if (dcc === "maya") {
    return engine && ["redshift", "arnold", "standard"].includes(engine) ? engine : "arnold";
  }
  if (dcc === "houdini") {
    return engine && ["karma", "redshift", "arnold", "standard"].includes(engine) ? engine : "karma";
  }
  if (pluginEngines && pluginEngines.length > 0) {
    return engine && pluginEngines.includes(engine) ? engine : pluginEngines[0];
  }
  if (dcc !== "blender" && dcc !== "unreal" && engine) {
    return engine;
  }
  return "standard";
}

export interface SettingsState {
  defaultOutput: string;
  defaultTypeMap: string;
  defaultDCC: DccTarget;
  renderEngine?: RenderEngine;
  autoScan: boolean;
  includeHidden: boolean;
  includeBlend: boolean;
  includeGltf: boolean;
  theme: "light" | "dark" | "system";
  showThumbnails: boolean;
  showMaterialTypes: boolean;
  compactList: boolean;
  cacheThumbnails: boolean;
}

export const DEFAULT_SETTINGS: SettingsState = {
  defaultOutput: "stubs",
  defaultTypeMap: "material-types.yaml",
  defaultDCC: "unreal",
  renderEngine: "redshift",
  autoScan: false,
  includeHidden: false,
  includeBlend: true,
  includeGltf: true,
  theme: "light",
  showThumbnails: true,
  showMaterialTypes: true,
  compactList: false,
  cacheThumbnails: true,
};

const SETTINGS_KEY = "asset_bridge_settings";
const RECENT_SCANS_KEY = "asset_bridge_recent_scans";

export interface ScanResult {
  name: string;
  path: string;
  count: number;
  duration: number;
  status: "success" | "error";
  date?: string;
}

export interface GenerateResult {
  count: number;
  dcc: string;
  path: string;
  files: string[];
}

export interface MaterialTypeDef {
  shader: string;
  inputs: Record<string, string>;
  notes?: string | null;
}

export interface TypeMapConfig {
  defaults: { fallback: string };
  material_types: Record<string, MaterialTypeDef>;
}

export function isTauri(): boolean {
  return false;
}

export function loadSettings(): SettingsState {
  try {
    const raw = localStorage.getItem(SETTINGS_KEY);
    if (raw) return { ...DEFAULT_SETTINGS, ...JSON.parse(raw) };
  } catch {
    // ignore storage errors
  }
  return DEFAULT_SETTINGS;
}

export function saveSettings(settings: SettingsState): void {
  localStorage.setItem(SETTINGS_KEY, JSON.stringify(settings));
}

export function loadRecentScans(): ScanResult[] {
  try {
    const raw = localStorage.getItem(RECENT_SCANS_KEY);
    if (raw) return JSON.parse(raw);
  } catch {
    // ignore
  }
  return [];
}

export function addRecentScan(scan: ScanResult): void {
  const entry = { ...scan, date: new Date().toLocaleString() };
  const updated = [entry, ...loadRecentScans().filter((s) => s.path !== scan.path)].slice(0, 10);
  localStorage.setItem(RECENT_SCANS_KEY, JSON.stringify(updated));
}

export async function pickDirectory(): Promise<string | null> {
  const resp = await fetch("/api/browse-folder", { method: "POST" });
  if (!resp.ok) return null;
  const data = await resp.json();
  return data.path ?? null;
}

export async function pickFolder(initialPath?: string): Promise<string | null> {
  const resp = await fetch("/api/pick-folder", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(initialPath ? { initialPath } : {}),
  });
  if (!resp.ok) return null;
  const data = await resp.json();
  return data.path || null;
}

export async function runScan(params: {
  root: string;
  output: string;
  typeMap: string;
  includeBlend?: boolean;
  includeGltf?: boolean;
  includeHidden?: boolean;
}): Promise<ScanResult> {
  const res = await postJson<ScanResult>("/api/scan", params);
  addRecentScan(res);
  return res;
}

export async function runGenerate(params: {
  stubsDir: string;
  target: string;
  output: string;
  typeMap?: string;
}): Promise<GenerateResult> {
  return postJson<GenerateResult>("/api/generate", params);
}

export async function fetchMaterialTypes(typeMapPath?: string): Promise<TypeMapConfig> {
  const q = typeMapPath ? `?path=${encodeURIComponent(typeMapPath)}` : "";
  const resp = await fetch(`/api/material-types${q}`);
  if (!resp.ok) throw new Error((await resp.json()).error || "Failed to load material types");
  return resp.json();
}

export async function saveMaterialTypes(typeMapPath: string, config: TypeMapConfig): Promise<void> {
  await postJson("/api/material-types", { typeMapPath, config });
}

async function postJson<T>(url: string, payload: unknown): Promise<T> {
  const resp = await fetch(url, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(payload),
  });
  const data = await resp.json();
  if (!resp.ok) throw new Error(data.error || `Request failed (${resp.status})`);
  return data as T;
}

export interface AssetStub {
  mesh: string;
  relative_path: string;
  material_type: string;
  texture_overrides: Record<string, string>;
  pass_config: {
    object_id: number;
    mat_id: number;
    id_mask_name: string;
    aovs: string[];
  };
}

export async function listStubs(stubsDir: string): Promise<AssetStub[]> {
  const resp = await fetch(`/api/stubs?dir=${encodeURIComponent(stubsDir)}`);
  if (!resp.ok) return [];
  return resp.json();
}

export interface DirEntryInfo {
  name: string;
  path: string;
}

export interface ListDirsResponse {
  current: string;
  parent: string | null;
  dirs: DirEntryInfo[];
}

export async function listDirs(path = ""): Promise<ListDirsResponse> {
  const resp = await fetch(`/api/list-dirs?path=${encodeURIComponent(path)}`);
  if (!resp.ok) throw new Error("Failed to list directories");
  return resp.json();
}

export interface LibrarySource {
  id: string;
  name: string;
  path: string;
  tags: string[];
  item_count: number;
  last_scanned: string;
  online?: boolean;
}

export type AssetKind =
  | "model"
  | "material"
  | "hdri"
  | "gobo"
  | "texture"
  | "sequence"
  | "uasset"
  | "volume"
  | "lightprofile"
  | "decal"
  | "sbsar"
  | "audio"
  | "video";

export interface SubstanceMetadata {
  graphs: string[];
  outputs: string[];
  parameters: string[];
  rendered_maps: Record<string, string>;
}

export interface LibraryItem {
  id: string;
  source_id: string;
  name: string;
  kind: AssetKind;
  root_path: string;
  mesh: string;
  relative_path: string;
  material_type: string;
  tags: string[];
  preview_image: string | null;
  texture_overrides: Record<string, string>;
  pass_config: {
    object_id: number;
    mat_id: number;
    id_mask_name: string;
    aovs: string[];
  };
  favorite?: boolean;
  frame_count?: number | null;
  sequence_frames?: string[];
  pack_name?: string | null;
  lod_variants?: string[];
  uproject_path?: string | null;
  uasset_package?: string | null;
  format_ext?: string | null;
  resolution?: string | null;
  width?: number | null;
  height?: number | null;
  classification_confidence?: number | null;
  classification_source?: string | null;
  user_locked?: boolean;
  uniform_maps?: Record<string, number>;
  substance_metadata?: SubstanceMetadata | null;
  engine_version?: string | null;
  variation_group?: string | null;
  variation_count?: number | null;
  variations?: LibraryItem[];
}

export interface LibraryStore {
  sources: LibrarySource[];
  items: LibraryItem[];
}

export function resolveAssetPath(rootPath: string, relOrAbs: string): string {
  if (!relOrAbs) return "";
  if (/^(?:[A-Za-z]:[/\\]|\/)/.test(relOrAbs)) {
    return relOrAbs;
  }
  const cleanRoot = rootPath.replace(/[/\\]+$/, "");
  const cleanRel = relOrAbs.replace(/^[/\\]+/, "");
  return cleanRoot ? `${cleanRoot}/${cleanRel}` : cleanRel;
}

export function assetPreviewUrl(absPath: string | null | undefined, thumb = true): string | null {
  if (!absPath) return null;
  return `/api/asset-file?path=${encodeURIComponent(absPath)}${thumb ? "&thumb=1&v=5" : "&v=5"}`;
}

export function assetMeshUrl(absPath: string): string {
  return `/api/asset-mesh?path=${encodeURIComponent(absPath)}`;
}

export async function fetchLibrary(): Promise<LibraryStore> {
  const resp = await fetch("/api/library");
  if (!resp.ok) throw new Error("Failed to load library");
  return resp.json();
}

export interface JobStatus {
  active: boolean;
  source_id: string;
  phase: "scanning" | "thumbnails" | "deleting" | "done" | "error" | string;
  label: string;
  detail: string;
  processed: number;
  total: number;
  status: string;
}

export async function fetchLibraryJob(): Promise<JobStatus> {
  const resp = await fetch("/api/library/job");
  if (!resp.ok) throw new Error("Failed to fetch job status");
  return resp.json();
}

export async function addLibrarySource(params: {
  name: string;
  path: string;
  tags: string[];
  typeMap?: string;
}): Promise<JobStatus> {
  return postJson<JobStatus>("/api/library/add", params);
}

export async function rescanLibrarySource(sourceId: string, typeMap?: string): Promise<JobStatus> {
  return postJson<JobStatus>("/api/library/rescan", { sourceId, typeMap });
}

export async function removeLibrarySource(sourceId: string): Promise<LibraryStore> {
  return postJson<LibraryStore>("/api/library/remove-source", { sourceId });
}

export async function relinkLibrarySource(
  sourceId: string,
  newPath: string
): Promise<LibraryStore> {
  return postJson<LibraryStore>("/api/library/relink-source", { sourceId, newPath });
}

export async function updateLibraryItem(params: {
  id: string;
  tags: string[];
  materialType: string;
  textureOverrides?: Record<string, string>;
  favorite?: boolean;
}): Promise<LibraryItem> {
  return postJson<LibraryItem>("/api/library/update-item", params);
}

export async function bulkUpdateLibraryItems(params: {
  itemIds: string[];
  addTags?: string[];
  removeTags?: string[];
  materialType?: string;
  favorite?: boolean;
}): Promise<LibraryStore> {
  return postJson<LibraryStore>("/api/library/bulk-update", params);
}

export async function openFolder(path: string): Promise<void> {
  await postJson("/api/open-folder", { path });
}

export async function saveCustomPreview(id: string, dataUrl: string): Promise<LibraryItem> {
  return postJson<LibraryItem>("/api/library/save-preview", { id, dataUrl });
}

export async function smartClassifyLibrary(): Promise<JobStatus> {
  return postJson<JobStatus>("/api/library/smart-classify", {});
}

export async function analyzeUniformMaps(id: string): Promise<LibraryItem> {
  return postJson<LibraryItem>("/api/library/analyze-uniform", { id });
}

export async function consolidateCollection(params: {
  sourceId: string;
  destDir: string;
  moveFiles: boolean;
}): Promise<JobStatus> {
  return postJson<JobStatus>("/api/library/consolidate", params);
}

export async function renderSbsPreview(id: string): Promise<LibraryItem> {
  return postJson<LibraryItem>("/api/library/render-sbs", { id });
}

export async function renderAllSbsPreviews(): Promise<JobStatus> {
  return postJson<JobStatus>("/api/library/render-sbs-batch", {});
}

export async function exportLibraryItems(params: {
  itemIds: string[];
  target: string;
  output: string;
  typeMap?: string;
  renderEngine?: string;
}): Promise<GenerateResult> {
  return postJson<GenerateResult>("/api/library/export", params);
}

export async function sendToActiveDcc(params: {
  itemIds: string[];
  target: string;
  typeMap?: string;
  renderEngine?: string;
  variantPath?: string;
}): Promise<GenerateResult> {
  return postJson<GenerateResult>("/api/library/send", params);
}

export interface ConnectorInfo {
  dcc: DccTarget;
  label: string;
  detected_path: string | null;
  installed: boolean;
  inbox_path: string;
  queued_count: number;
  failed_count: number;
  last_sync: string | null;
  last_asset: string | null;
  last_error: string | null;
  live_mode: string;
  setup_steps: string[];
}

export async function fetchConnectors(): Promise<ConnectorInfo[]> {
  const resp = await fetch("/api/connectors");
  if (!resp.ok) throw new Error("Failed to detect DCC connectors");
  return resp.json();
}

export interface InstallConnectorResult {
  installedPath: string;
  fallback: boolean;
  message: string;
}

export interface UninstallConnectorResult {
  removedPaths: string[];
  message: string;
}

export async function installConnector(dcc: string, path: string): Promise<InstallConnectorResult> {
  return postJson<InstallConnectorResult>("/api/connectors/install", { dcc, path });
}

export async function uninstallConnector(dcc: string, path?: string): Promise<UninstallConnectorResult> {
  return postJson<UninstallConnectorResult>("/api/connectors/uninstall", { dcc, path: path || "" });
}

export async function clearConnectorQueue(dcc: string): Promise<{ ok: boolean }> {
  return postJson<{ ok: boolean }>("/api/connectors/clear-queue", { dcc });
}

export interface ConnectorTestResult {
  ok: boolean;
  dcc: string;
  installed: boolean;
  installed_paths: string[];
  inbox_dir: string;
  inbox_writable: boolean;
  pending_count: number;
  failed_count: number;
  message: string;
}

export interface FailedLogEntry {
  dcc: string;
  filename: string;
  modified_ms: number;
  size: number;
  preview: string;
}

export async function testConnector(dcc: string, targetPath?: string): Promise<ConnectorTestResult> {
  return postJson<ConnectorTestResult>("/api/connectors/test", {
    dcc,
    target_path: targetPath || undefined,
  });
}

export async function fetchFailedConnectorLogs(dcc?: string, limit = 50): Promise<FailedLogEntry[]> {
  const params = new URLSearchParams();
  if (dcc) params.set("dcc", dcc);
  if (limit) params.set("limit", String(limit));
  const qs = params.toString();
  const resp = await fetch(`/api/connectors/failed${qs ? `?${qs}` : ""}`);
  if (!resp.ok) throw new Error("Failed to load _failed/ logs");
  return resp.json();
}

export async function clearFailedConnectorLogs(dcc?: string): Promise<{ ok: boolean; cleared: number }> {
  return postJson<{ ok: boolean; cleared: number }>("/api/connectors/failed/clear", {
    dcc: dcc || undefined,
  });
}

export interface PluginVisualizerDef {
  file: string;
  title: string;
  extensions: string[];
}

export interface PluginInfo {
  id: string;
  name: string;
  version: string;
  author?: string;
  description?: string;
  enabled: boolean;
  bundled?: boolean;
  source?: "bundled" | "user" | string;
  dcc?: {
    id: string;
    label: string;
    render_engines?: string[];
  } | null;
  formats?: Array<{
    extensions: string[];
    kind: string;
    category: string;
  }>;
  classification_rules?: Array<{
    tokens: string[];
    category: string;
  }>;
  visualizer?: PluginVisualizerDef | null;
  dcc_id?: string | null;
  dcc_label?: string | null;
  format_count?: number;
  rule_count?: number;
}

export function pluginFileUrl(
  pluginId: string,
  file: string,
  params?: Record<string, string>
): string {
  const qs = new URLSearchParams({ id: pluginId, file });
  if (params) {
    for (const [k, v] of Object.entries(params)) {
      if (v) qs.set(k, v);
    }
  }
  return `/api/plugins/file?${qs.toString()}`;
}

export async function fetchPlugins(): Promise<PluginInfo[]> {
  const resp = await fetch("/api/plugins");
  if (!resp.ok) throw new Error("Failed to load plugins");
  return resp.json();
}

export async function togglePlugin(id: string, enabled: boolean): Promise<PluginInfo[]> {
  return postJson<PluginInfo[]>("/api/plugins/toggle", { id, enabled });
}

export interface RegistryPluginEntry {
  id: string;
  name: string;
  version: string;
  author: string;
  description: string;
  download_url: string;
  sha256?: string | null;
  verified_sha256?: string | null;
  min_app_version?: string | null;
  tags?: string[];
  installed?: boolean;
  installed_version?: string | null;
  update_available?: boolean;
}

export interface InstallPluginResponse {
  plugins: PluginInfo[];
  verified_sha256?: string | null;
}

export async function fetchPluginRegistry(): Promise<RegistryPluginEntry[]> {
  const resp = await fetch("/api/plugins/registry");
  if (!resp.ok) throw new Error("Failed to load plugin registry");
  return resp.json();
}

export async function installPlugin(params: {
  url: string;
  id?: string;
  sha256?: string;
}): Promise<InstallPluginResponse> {
  return postJson<InstallPluginResponse>("/api/plugins/install-url", params);
}

export async function uninstallPlugin(id: string): Promise<PluginInfo[]> {
  return postJson<PluginInfo[]>("/api/plugins/uninstall", { id });
}

export async function windowAction(action: "minimize" | "maximize" | "close" | "drag"): Promise<void> {
  const ipc = (window as unknown as { ipc?: { postMessage?: (msg: string) => void } }).ipc;
  if (ipc?.postMessage) {
    ipc.postMessage(action);
    return;
  }
  await postJson("/api/window/action", { action });
}

export interface UpdateCheckResult {
  current_version: string;
  latest_version: string | null;
  update_available: boolean;
  release_url: string | null;
  release_name: string | null;
  published_at: string | null;
  notes: string | null;
  error: string | null;
}

export async function checkForUpdates(): Promise<UpdateCheckResult> {
  const resp = await fetch("/api/update-check");
  if (!resp.ok) throw new Error("Failed to check for updates");
  return resp.json();
}

export interface WatcherStatus {
  enabled: boolean;
  running: boolean;
  interval_secs: number;
  last_check: string | null;
  last_change_detected: string | null;
  changes_detected_total: number;
  watching_sources: number;
  last_synced_source: string | null;
}

export async function fetchWatcherStatus(): Promise<WatcherStatus> {
  const resp = await fetch("/api/watcher/status");
  if (!resp.ok) throw new Error("Failed to fetch watcher status");
  return resp.json();
}

export async function toggleWatcher(enabled?: boolean): Promise<WatcherStatus> {
  return postJson<WatcherStatus>("/api/watcher/toggle", enabled === undefined ? {} : { enabled });
}

export interface PathMapping {
  from: string;
  to: string;
}

export interface StudioConfig {
  read_only: boolean;
  path_mappings: PathMapping[];
}

export async function fetchStudioConfig(): Promise<StudioConfig> {
  const resp = await fetch("/api/studio/config");
  if (!resp.ok) throw new Error("Failed to fetch studio config");
  return resp.json();
}

export async function saveStudioConfig(config: StudioConfig): Promise<StudioConfig> {
  return postJson<StudioConfig>("/api/studio/config", config);
}
