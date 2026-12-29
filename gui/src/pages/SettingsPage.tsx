import { useEffect, useState } from "react";
import {
  IconActivity,
  IconAlertTriangle,
  IconCheck,
  IconChevronDown,
  IconChevronRight,
  IconDownload,
  IconFolder,
  IconLock,
  IconPlugConnected,
  IconPlus,
  IconPuzzle,
  IconRefresh,
  IconTrash,
} from "@tabler/icons-react";
import {
  checkForUpdates,
  clearConnectorQueue,
  clearFailedConnectorLogs,
  ConnectorInfo,
  ConnectorTestResult,
  FailedLogEntry,
  fetchConnectors,
  fetchFailedConnectorLogs,
  fetchPluginRegistry,
  fetchPlugins,
  fetchStudioConfig,
  fetchWatcherStatus,
  installConnector,
  uninstallConnector,
  installPlugin,
  loadSettings,
  normalizeEngineForDcc,
  pickFolder,
  PluginInfo,
  RegistryPluginEntry,
  saveSettings,
  saveStudioConfig,
  SettingsState,
  StudioConfig,
  testConnector,
  togglePlugin,
  toggleWatcher,
  uninstallPlugin,
  UpdateCheckResult,
  WatcherStatus,
} from "@/utils/tauri";
import { FolderPickerModal } from "@/components/FolderPickerModal";

const FALLBACK_DCCS: { dcc: string; label: string }[] = [
  { dcc: "blender", label: "Blender" },
  { dcc: "unreal", label: "Unreal Engine" },
  { dcc: "cinema4d", label: "Cinema 4D" },
  { dcc: "maya", label: "Maya" },
  { dcc: "houdini", label: "Houdini" },
];

export function SettingsPage() {
  const [settings, setSettings] = useState<SettingsState>(() => loadSettings());
  const [saved, setSaved] = useState(false);

  const [connectors, setConnectors] = useState<ConnectorInfo[]>([]);
  const [plugins, setPlugins] = useState<PluginInfo[]>([]);
  const [registry, setRegistry] = useState<RegistryPluginEntry[]>([]);
  const [pluginTab, setPluginTab] = useState<"installed" | "registry">("installed");
  const [registrySearch, setRegistrySearch] = useState("");
  const [customPluginUrl, setCustomPluginUrl] = useState("");
  const [customPluginSha256, setCustomPluginSha256] = useState("");
  const [pluginBusyId, setPluginBusyId] = useState<string | null>(null);
  const [pluginStatus, setPluginStatus] = useState<{ ok: boolean; text: string } | null>(null);
  const [togglingPluginId, setTogglingPluginId] = useState<string | null>(null);
  const [paths, setPaths] = useState<Record<string, string>>({});
  const [installMsg, setInstallMsg] = useState<Record<string, { ok: boolean; text: string }>>({});
  const [pickerDcc, setPickerDcc] = useState<string | null>(null);
  const [testingDcc, setTestingDcc] = useState<string | null>(null);
  const [diagResults, setDiagResults] = useState<Record<string, ConnectorTestResult>>({});
  const [failedOpen, setFailedOpen] = useState(false);
  const [failedFilterDcc, setFailedFilterDcc] = useState<string>("");
  const [failedLogs, setFailedLogs] = useState<FailedLogEntry[]>([]);
  const [failedLoading, setFailedLoading] = useState(false);
  const [failedError, setFailedError] = useState<string | null>(null);
  const [updateInfo, setUpdateInfo] = useState<UpdateCheckResult | null>(null);
  const [checkingUpdates, setCheckingUpdates] = useState(false);
  const [updateError, setUpdateError] = useState<string | null>(null);
  const [watcherStatus, setWatcherStatus] = useState<WatcherStatus | null>(null);
  const [togglingWatcher, setTogglingWatcher] = useState(false);
  const [studioConfig, setStudioConfig] = useState<StudioConfig>({
    read_only: false,
    path_mappings: [],
  });
  const [studioSaving, setStudioSaving] = useState(false);
  const [studioStatus, setStudioStatus] = useState<{ ok: boolean; text: string } | null>(null);

  const refreshConnectors = () => {
    fetchConnectors()
      .then((list) => {
        setConnectors(list);
        setPaths((prev) => {
          const next = { ...prev };
          for (const c of list) {
            if (!next[c.dcc]) {
              next[c.dcc] = c.detected_path || "";
            }
          }
          return next;
        });
      })
      .catch(console.error);
  };

  const refreshPluginState = () => {
    refreshConnectors();
    fetchPlugins().then(setPlugins).catch(() => {});
    fetchPluginRegistry().then(setRegistry).catch(() => {});
    setSettings(loadSettings());
  };

  useEffect(() => {
    refreshConnectors();
    fetchPlugins().then(setPlugins).catch(() => {});
    fetchPluginRegistry().then(setRegistry).catch(() => {});
    checkForUpdates()
      .then((res) => setUpdateInfo(res))
      .catch(() => {});
    fetchWatcherStatus()
      .then((st) => setWatcherStatus(st))
      .catch(() => {});
    fetchStudioConfig()
      .then((cfg) => setStudioConfig(cfg))
      .catch(() => {});
  }, []);

  const handleSaveStudioConfig = async () => {
    setStudioSaving(true);
    setStudioStatus(null);
    try {
      const cleaned: StudioConfig = {
        read_only: studioConfig.read_only,
        path_mappings: studioConfig.path_mappings
          .map((m) => ({ from: m.from.trim(), to: m.to.trim() }))
          .filter((m) => m.from.length > 0 && m.to.length > 0),
      };
      const savedCfg = await saveStudioConfig(cleaned);
      setStudioConfig(savedCfg);
      setStudioStatus({ ok: true, text: "Studio configuration saved" });
    } catch (err: any) {
      setStudioStatus({ ok: false, text: err?.message || "Failed to save studio configuration" });
    } finally {
      setStudioSaving(false);
    }
  };

  const handleToggleWatcher = async (nextEnabled: boolean) => {
    setTogglingWatcher(true);
    try {
      const st = await toggleWatcher(nextEnabled);
      setWatcherStatus(st);
      update("autoScan", st.enabled);
    } catch (err) {
      console.error(err);
    } finally {
      setTogglingWatcher(false);
    }
  };

  const handleCheckUpdates = async () => {
    setCheckingUpdates(true);
    setUpdateError(null);
    try {
      const res = await checkForUpdates();
      setUpdateInfo(res);
      if (res.error) {
        setUpdateError(res.error);
      }
    } catch (err: any) {
      setUpdateError(err?.message || "Failed to check for updates");
    } finally {
      setCheckingUpdates(false);
    }
  };

  const update = (key: keyof SettingsState, value: any) => {
    setSettings((prev) => {
      const pluginEngines =
        key === "defaultDCC"
          ? plugins.find((p) => p.enabled && p.dcc?.id === value)?.dcc?.render_engines
          : undefined;
      const next: SettingsState =
        key === "defaultDCC"
          ? {
              ...prev,
              defaultDCC: value,
              renderEngine: normalizeEngineForDcc(value, prev.renderEngine, pluginEngines),
            }
          : { ...prev, [key]: value };
      saveSettings(next);
      return next;
    });
    setSaved(true);
    setTimeout(() => setSaved(false), 1500);
  };

  const handleInstall = async (dcc: string) => {
    const target = paths[dcc];
    if (!target) return;
    try {
      const res = await installConnector(dcc, target);
      setInstallMsg((prev) => ({ ...prev, [dcc]: { ok: true, text: res.message } }));
      if (!res.fallback) {
        const installedFile = res.installedPath || (res as unknown as { installed_path?: string }).installed_path || "";
        const resolvedDir = installedFile
          ? installedFile.replace(/[\\/][^\\/]+$/, "")
          : target;
        setPaths((prev) => ({ ...prev, [dcc]: resolvedDir || target }));
        setConnectors((prev) =>
          prev.map((c) =>
            c.dcc === dcc ? { ...c, installed: true, detected_path: resolvedDir || target } : c
          )
        );
      }
    } catch (err: any) {
      setInstallMsg((prev) => ({
        ...prev,
        [dcc]: { ok: false, text: err?.message || "Install failed" },
      }));
    }
  };

  const handleClearQueue = async (dcc: string) => {
    try {
      await clearConnectorQueue(dcc);
      const list = await fetchConnectors();
      setConnectors(list);
      setInstallMsg((prev) => ({ ...prev, [dcc]: { ok: true, text: "Inbox queue cleared" } }));
    } catch (err: any) {
      setInstallMsg((prev) => ({
        ...prev,
        [dcc]: { ok: false, text: err?.message || "Clear failed" },
      }));
    }
  };

  const handleTestConnector = async (dcc: string) => {
    setTestingDcc(dcc);
    try {
      const res = await testConnector(dcc, paths[dcc]);
      setDiagResults((prev) => ({ ...prev, [dcc]: res }));
      refreshConnectors();
    } catch (err: any) {
      setInstallMsg((prev) => ({
        ...prev,
        [dcc]: { ok: false, text: err?.message || "Connector test failed" },
      }));
    } finally {
      setTestingDcc(null);
    }
  };

  const refreshFailedLogs = async (dccFilter = failedFilterDcc) => {
    setFailedLoading(true);
    setFailedError(null);
    try {
      const entries = await fetchFailedConnectorLogs(dccFilter || undefined, 50);
      setFailedLogs(entries);
    } catch (err: any) {
      setFailedError(err?.message || "Failed to load _failed/ logs");
    } finally {
      setFailedLoading(false);
    }
  };

  const handleClearFailedLogs = async () => {
    setFailedLoading(true);
    setFailedError(null);
    try {
      await clearFailedConnectorLogs(failedFilterDcc || undefined);
      setFailedLogs([]);
      refreshConnectors();
    } catch (err: any) {
      setFailedError(err?.message || "Failed to clear _failed/ logs");
    } finally {
      setFailedLoading(false);
    }
  };

  const handleUninstall = async (dcc: string) => {
    try {
      const res = await uninstallConnector(dcc, paths[dcc]);
      setInstallMsg((prev) => ({ ...prev, [dcc]: { ok: true, text: res.message } }));
      setConnectors((prev) =>
        prev.map((c) => (c.dcc === dcc ? { ...c, installed: false } : c))
      );
      refreshConnectors();
    } catch (err: any) {
      setInstallMsg((prev) => ({
        ...prev,
        [dcc]: { ok: false, text: err?.message || "Uninstall failed" },
      }));
    }
  };

  const handleTogglePlugin = async (plugin: PluginInfo) => {
    setTogglingPluginId(plugin.id);
    setPluginStatus(null);
    try {
      const updated = await togglePlugin(plugin.id, !plugin.enabled);
      setPlugins(updated);
      refreshPluginState();
    } catch (err: any) {
      setPluginStatus({ ok: false, text: err?.message || "Failed to toggle plugin" });
    } finally {
      setTogglingPluginId(null);
    }
  };

  const handleInstallPlugin = async (params: { url: string; id?: string; sha256?: string }, label: string) => {
    const busyKey = params.id || "custom-url";
    setPluginBusyId(busyKey);
    setPluginStatus(null);
    try {
      const res = await installPlugin(params);
      setPlugins(res.plugins);
      refreshPluginState();
      if (!params.id) {
        setCustomPluginUrl("");
        setCustomPluginSha256("");
      }
      setPluginStatus({
        ok: true,
        text: res.verified_sha256
          ? `Installed ${label} (SHA-256 verified)`
          : `Installed ${label}`,
      });
    } catch (err: any) {
      setPluginStatus({ ok: false, text: err?.message || `Failed to install ${label}` });
    } finally {
      setPluginBusyId(null);
    }
  };

  const handleUninstallPlugin = async (id: string, name: string) => {
    setPluginBusyId(id);
    setPluginStatus(null);
    try {
      const updated = await uninstallPlugin(id);
      setPlugins(updated);
      refreshPluginState();
      setPluginStatus({ ok: true, text: `Uninstalled ${name}` });
    } catch (err: any) {
      setPluginStatus({ ok: false, text: err?.message || `Failed to uninstall ${name}` });
    } finally {
      setPluginBusyId(null);
    }
  };

  const filteredRegistry = registry.filter((entry) => {
    const q = registrySearch.trim().toLowerCase();
    if (!q) return true;
    const hay = `${entry.id} ${entry.name} ${entry.author} ${entry.description} ${(entry.tags || []).join(" ")}`.toLowerCase();
    return hay.includes(q);
  });

  const dccOptions =
    connectors.length > 0
      ? connectors.map((c) => ({ dcc: c.dcc, label: c.label }))
      : FALLBACK_DCCS;

  const activePluginDcc = plugins.find(
    (p) => p.enabled && (p.dcc?.id === settings.defaultDCC || p.dcc_id === settings.defaultDCC)
  );
  const pluginEngines = activePluginDcc?.dcc?.render_engines || [];

  const sortedConnectors = [...connectors].sort((a, b) => {
    if (a.dcc === settings.defaultDCC) return -1;
    if (b.dcc === settings.defaultDCC) return 1;
    return 0;
  });

  return (
    <div className="h-full overflow-y-auto bg-[#0a0b0d]">
      <div className="p-6 max-w-7xl mx-auto space-y-6">
        <div className="flex items-center justify-between">
          <div>
            <h1 className="text-base font-medium text-zinc-100">Preferences</h1>
            <p className="text-xs text-zinc-500">Active 3D application, render engine, plugins, and live connectors</p>
          </div>
          {saved && (
            <span className="px-2.5 py-1 rounded-md bg-emerald-950/60 border border-emerald-800/50 text-emerald-300 text-xs flex items-center gap-1.5">
              <IconCheck size={13} />
              Saved
            </span>
          )}
        </div>

      <div className="grid grid-cols-1 lg:grid-cols-12 gap-6 items-start">
        {/* Left Column: General, Library Scan, Paths & Defaults */}
        <div className="lg:col-span-5 space-y-6">
      <div className="p-5 rounded-lg border border-white/[0.06] bg-[#121419] space-y-4">
        <div>
          <label htmlFor="active-dcc-select" className="block text-xs text-zinc-400 mb-1.5">
            Active 3D Application
          </label>
          <select
            id="active-dcc-select"
            value={settings.defaultDCC}
            onChange={(e) => update("defaultDCC", e.target.value)}
            className="w-full px-3 py-2 border rounded-md text-sm"
          >
            {dccOptions.map((opt) => (
              <option key={opt.dcc} value={opt.dcc}>
                {opt.label}
              </option>
            ))}
          </select>
        </div>

        {(settings.defaultDCC === "cinema4d" ||
          settings.defaultDCC === "maya" ||
          settings.defaultDCC === "houdini" ||
          pluginEngines.length > 0) && (
          <div>
            <label htmlFor="c4d-engine-select" className="block text-xs text-zinc-400 mb-1.5">
              {settings.defaultDCC === "maya"
                ? "Maya Render Engine"
                : settings.defaultDCC === "houdini"
                ? "Houdini Render Engine"
                : settings.defaultDCC === "cinema4d"
                ? "Cinema 4D Render Engine"
                : `${dccOptions.find((d) => d.dcc === settings.defaultDCC)?.label || settings.defaultDCC} Render Engine`}
            </label>
            <select
              id="c4d-engine-select"
              value={
                settings.renderEngine ||
                (settings.defaultDCC === "maya"
                  ? "arnold"
                  : settings.defaultDCC === "houdini"
                  ? "karma"
                  : pluginEngines[0] || "redshift")
              }
              onChange={(e) => update("renderEngine", e.target.value)}
              className="w-full px-3 py-2 border rounded-md text-sm"
            >
              {pluginEngines.length > 0 ? (
                pluginEngines.map((eng) => (
                  <option key={eng} value={eng}>
                    {eng.toUpperCase()}
                  </option>
                ))
              ) : (
                <>
                  {settings.defaultDCC === "houdini" && <option value="karma">Karma / MaterialX</option>}
                  <option value="redshift">Redshift</option>
                  <option value="arnold">Arnold</option>
                  {settings.defaultDCC === "cinema4d" && <option value="octane">Octane</option>}
                  <option value="standard">Standard</option>
                </>
              )}
            </select>
          </div>
        )}

        <label className="flex items-center justify-between py-2 border-t border-white/[0.06] cursor-pointer">
          <div>
            <div className="text-sm text-zinc-200">Include Blender (.blend) files</div>
            <div className="text-xs text-zinc-500">Show .blend files when scanning folders</div>
          </div>
          <input
            type="checkbox"
            checked={settings.includeBlend}
            onChange={(e) => update("includeBlend", e.target.checked)}
            className="w-4 h-4 accent-zinc-100"
          />
        </label>

        <label className="flex items-center justify-between py-2 border-t border-white/[0.06] cursor-pointer">
          <div>
            <div className="text-sm text-zinc-200">Include glTF (.gltf / .glb) files</div>
            <div className="text-xs text-zinc-500">Show glTF assets when scanning folders</div>
          </div>
          <input
            type="checkbox"
            checked={settings.includeGltf}
            onChange={(e) => update("includeGltf", e.target.checked)}
            className="w-4 h-4 accent-zinc-100"
          />
        </label>
      </div>

      <div className="p-5 rounded-lg border border-white/[0.06] bg-[#121419] space-y-4">
        <div>
          <h2 className="text-sm font-medium text-zinc-100">Paths &amp; Defaults</h2>
          <p className="text-xs text-zinc-500">Default export output, type-map config, and scan options</p>
        </div>
        <div>
          <label htmlFor="default-output-input" className="block text-xs text-zinc-400 mb-1.5">
            Default Export Output Folder
          </label>
          <input
            id="default-output-input"
            type="text"
            value={settings.defaultOutput}
            onChange={(e) => update("defaultOutput", e.target.value)}
            className="w-full px-3 py-1.5 border rounded-md text-xs font-mono text-zinc-200"
          />
        </div>
        <div>
          <label htmlFor="default-typemap-input" className="block text-xs text-zinc-400 mb-1.5">
            Default Material Type Map
          </label>
          <input
            id="default-typemap-input"
            type="text"
            value={settings.defaultTypeMap}
            onChange={(e) => update("defaultTypeMap", e.target.value)}
            className="w-full px-3 py-1.5 border rounded-md text-xs font-mono text-zinc-200"
          />
        </div>
        <label className="flex items-center justify-between py-2 border-t border-white/[0.06] cursor-pointer">
          <div>
            <div className="text-sm text-zinc-200">Include hidden files</div>
            <div className="text-xs text-zinc-500">Scan dot-prefixed files and folders</div>
          </div>
          <input
            type="checkbox"
            checked={settings.includeHidden}
            onChange={(e) => update("includeHidden", e.target.checked)}
            className="w-4 h-4 accent-zinc-100"
          />
        </label>
        <label className="flex items-center justify-between py-2 border-t border-white/[0.06] cursor-pointer">
          <div>
            <div className="text-sm text-zinc-200">Auto-Watch Library Folders</div>
            <div className="text-xs text-zinc-500">
              {watcherStatus
                ? `Checks ${watcherStatus.watching_sources} online collection(s) every ${watcherStatus.interval_secs}s${
                    watcherStatus.changes_detected_total > 0
                      ? ` · ${watcherStatus.changes_detected_total} sync(s)`
                      : ""
                  }`
                : "Periodically scan online collections for new or modified assets"}
            </div>
          </div>
          <input
            type="checkbox"
            disabled={togglingWatcher}
            checked={watcherStatus ? watcherStatus.enabled : settings.autoScan}
            onChange={(e) => handleToggleWatcher(e.target.checked)}
            className="w-4 h-4 accent-zinc-100"
          />
        </label>
      </div>

      <div className="p-5 rounded-lg border border-white/[0.06] bg-[#121419] space-y-4">
        <div className="flex items-center justify-between gap-2">
          <div>
            <h2 className="text-sm font-medium text-zinc-100 flex items-center gap-1.5">
              <IconLock size={15} className="text-zinc-400" />
              Studio / NAS Mode
            </h2>
            <p className="text-xs text-zinc-500">
              Shared read-only index protection and per-user path remapping
            </p>
          </div>
        </div>

        <label className="flex items-center justify-between py-2 border-t border-white/[0.06] cursor-pointer">
          <div>
            <div className="text-sm text-zinc-200">Read-Only Studio Index</div>
            <div className="text-xs text-zinc-500">
              Block library mutations (add, rescan, relink, consolidate, item edits)
            </div>
          </div>
          <input
            type="checkbox"
            checked={studioConfig.read_only}
            onChange={(e) =>
              setStudioConfig((prev) => ({ ...prev, read_only: e.target.checked }))
            }
            className="w-4 h-4 accent-zinc-100"
          />
        </label>

        <div className="space-y-2 pt-2 border-t border-white/[0.06]">
          <div className="flex items-center justify-between">
            <div>
              <div className="text-xs font-medium text-zinc-300">Path Mappings (From -&gt; To)</div>
              <div className="text-[11px] text-zinc-500">
                Remap shared NAS prefixes (e.g. Z:\Assets -&gt; /Volumes/Assets) locally
              </div>
            </div>
            <button
              type="button"
              onClick={() =>
                setStudioConfig((prev) => ({
                  ...prev,
                  path_mappings: [...prev.path_mappings, { from: "", to: "" }],
                }))
              }
              className="px-2 py-1 bg-white/[0.05] hover:bg-white/[0.09] border border-white/[0.08] rounded text-[11px] text-zinc-200 flex items-center gap-1"
            >
              <IconPlus size={12} />
              Add Mapping
            </button>
          </div>

          {studioConfig.path_mappings.length === 0 ? (
            <div className="text-[11px] text-zinc-500 py-1">
              No path mappings configured.
            </div>
          ) : (
            <div className="space-y-2">
              {studioConfig.path_mappings.map((mapping, idx) => (
                <div key={idx} className="flex items-center gap-2">
                  <input
                    type="text"
                    placeholder="From (e.g. Z:\Assets)"
                    value={mapping.from}
                    onChange={(e) => {
                      const val = e.target.value;
                      setStudioConfig((prev) => ({
                        ...prev,
                        path_mappings: prev.path_mappings.map((m, i) =>
                          i === idx ? { ...m, from: val } : m
                        ),
                      }));
                    }}
                    className="flex-1 min-w-0 px-2.5 py-1.5 border rounded-md text-xs font-mono text-zinc-200"
                  />
                  <span className="text-xs text-zinc-500 shrink-0">-&gt;</span>
                  <input
                    type="text"
                    placeholder="To (e.g. /Volumes/Assets)"
                    value={mapping.to}
                    onChange={(e) => {
                      const val = e.target.value;
                      setStudioConfig((prev) => ({
                        ...prev,
                        path_mappings: prev.path_mappings.map((m, i) =>
                          i === idx ? { ...m, to: val } : m
                        ),
                      }));
                    }}
                    className="flex-1 min-w-0 px-2.5 py-1.5 border rounded-md text-xs font-mono text-zinc-200"
                  />
                  <button
                    type="button"
                    aria-label="Remove mapping"
                    onClick={() =>
                      setStudioConfig((prev) => ({
                        ...prev,
                        path_mappings: prev.path_mappings.filter((_, i) => i !== idx),
                      }))
                    }
                    className="p-1.5 text-zinc-400 hover:text-red-300 bg-white/[0.04] hover:bg-red-950/50 border border-white/[0.08] rounded"
                  >
                    <IconTrash size={13} />
                  </button>
                </div>
              ))}
            </div>
          )}

          <div className="flex items-center justify-between gap-2 pt-2">
            <div className="text-xs">
              {studioStatus && (
                <span className={studioStatus.ok ? "text-emerald-400" : "text-red-400"}>
                  {studioStatus.text}
                </span>
              )}
            </div>
            <button
              type="button"
              disabled={studioSaving}
              onClick={handleSaveStudioConfig}
              className="px-3 py-1.5 bg-white/[0.08] hover:bg-white/[0.14] disabled:opacity-50 border border-white/[0.1] rounded-md text-xs font-medium text-zinc-100"
            >
              {studioSaving ? "Saving..." : "Save"}
            </button>
          </div>
        </div>
      </div>

      <div className="p-5 rounded-lg border border-white/[0.06] bg-[#121419] space-y-3">
        <div className="flex items-center justify-between gap-3">
          <div>
            <h2 className="text-sm font-medium text-zinc-100">Updates</h2>
            <p className="text-xs text-zinc-500">
              Current version:{" "}
              <span className="font-mono text-zinc-300">
                v{updateInfo?.current_version || "1.0.0"}
              </span>
            </p>
          </div>
          <button
            type="button"
            disabled={checkingUpdates}
            onClick={handleCheckUpdates}
            className="px-3 py-1.5 bg-white/[0.06] hover:bg-white/[0.1] disabled:opacity-50 border border-white/[0.08] rounded-md text-xs text-zinc-200 flex items-center gap-1.5"
          >
            <IconRefresh size={13} className={checkingUpdates ? "animate-spin" : ""} />
            {checkingUpdates ? "Checking..." : "Check for Updates"}
          </button>
        </div>

        {updateError ? (
          <div className="text-xs text-amber-400/90">
            Could not check for updates: {updateError}
          </div>
        ) : updateInfo?.error ? (
          <div className="text-xs text-amber-400/90">
            Could not check for updates: {updateInfo.error}
          </div>
        ) : updateInfo?.update_available ? (
          <div className="p-3 rounded-md bg-emerald-950/40 border border-emerald-800/40 flex items-center justify-between gap-3 flex-wrap">
            <div className="space-y-0.5">
              <div className="text-xs font-medium text-emerald-300">
                Update available: {updateInfo.latest_version}
              </div>
              {updateInfo.release_name && (
                <div className="text-[11px] text-zinc-400">{updateInfo.release_name}</div>
              )}
            </div>
            {updateInfo.release_url && (
              <a
                href={updateInfo.release_url}
                target="_blank"
                rel="noreferrer"
                className="px-2.5 py-1.5 bg-emerald-500/20 hover:bg-emerald-500/30 border border-emerald-500/40 rounded-md text-xs font-medium text-emerald-200 flex items-center gap-1.5"
              >
                <IconDownload size={13} />
                Download Update
              </a>
            )}
          </div>
        ) : updateInfo ? (
          <div className="text-xs text-zinc-400">
            You&apos;re up to date
            {updateInfo.latest_version ? ` (latest: ${updateInfo.latest_version})` : ""}.
          </div>
        ) : null}
      </div>

        <div className="flex items-center justify-between gap-3 flex-wrap">
          <div className="flex items-center gap-2">
            <IconPuzzle size={17} className="text-zinc-400" />
            <div>
              <h2 className="text-sm font-medium text-zinc-100">Plugins</h2>
              <p className="text-xs text-zinc-500">
                Extend Asset Bridge with community DCC connectors, file formats, and classification rules
              </p>
            </div>
          </div>

          <div className="flex rounded-md border border-white/[0.08] overflow-hidden text-xs">
            <button
              type="button"
              onClick={() => setPluginTab("installed")}
              className={
                pluginTab === "installed"
                  ? "px-3 py-1 bg-white/[0.1] text-zinc-100 font-medium"
                  : "px-3 py-1 bg-[#0c0d10] text-zinc-400 hover:text-zinc-200"
              }
            >
              Installed ({plugins.length})
            </button>
            <button
              type="button"
              onClick={() => setPluginTab("registry")}
              className={
                pluginTab === "registry"
                  ? "px-3 py-1 bg-white/[0.1] text-zinc-100 font-medium"
                  : "px-3 py-1 bg-[#0c0d10] text-zinc-400 hover:text-zinc-200"
              }
            >
              Browse Registry ({registry.length})
            </button>
          </div>
        </div>

        {pluginStatus && (
          <div
            className={
              pluginStatus.ok
                ? "px-3 py-2 rounded-md bg-emerald-950/50 border border-emerald-800/50 text-emerald-300 text-xs"
                : "px-3 py-2 rounded-md bg-red-950/50 border border-red-800/50 text-red-300 text-xs"
            }
          >
            {pluginStatus.text}
          </div>
        )}

        {pluginTab === "installed" ? (
          plugins.length === 0 ? (
            <div className="text-xs text-zinc-500 py-2">
              No plugins discovered in <span className="font-mono text-zinc-400">plugins/</span> or{" "}
              <span className="font-mono text-zinc-400">~/.asset_bridge/plugins/</span>.
            </div>
          ) : (
            <div className="grid grid-cols-1 gap-2.5">
              {plugins.map((p) => {
                const hasDcc = Boolean(p.dcc || p.dcc_id);
                const formatCount = p.formats?.length ?? p.format_count ?? 0;
                const ruleCount = p.classification_rules?.length ?? p.rule_count ?? 0;
                const isBundled = p.bundled ?? p.source === "bundled";
                return (
                  <div
                    key={p.id}
                    className="p-3.5 rounded-md border border-white/[0.06] bg-[#0c0d10] flex items-start justify-between gap-3"
                  >
                    <div className="min-w-0 space-y-1">
                      <div className="flex items-center gap-2 flex-wrap">
                        <span className="text-sm font-medium text-zinc-200">{p.name}</span>
                        <span className="text-[10px] font-mono text-zinc-500">v{p.version}</span>
                        {p.author && (
                          <span className="text-[11px] text-zinc-500">by {p.author}</span>
                        )}
                        <span
                          className={
                            isBundled
                              ? "text-[10px] px-1.5 py-0.5 rounded bg-sky-950/60 border border-sky-800/50 text-sky-300"
                              : "text-[10px] px-1.5 py-0.5 rounded bg-purple-950/60 border border-purple-800/50 text-purple-300"
                          }
                        >
                          {isBundled ? "Bundled" : "User"}
                        </span>
                      </div>
                      {p.description && (
                        <p className="text-xs text-zinc-400">{p.description}</p>
                      )}
                      <div className="flex items-center gap-1.5 flex-wrap pt-0.5">
                        {hasDcc && (
                          <span className="text-[10px] px-1.5 py-0.5 rounded bg-white/[0.05] border border-white/[0.08] text-zinc-300">
                            DCC: {p.dcc?.label || p.dcc_label || p.dcc_id}
                          </span>
                        )}
                        {formatCount > 0 && (
                          <span className="text-[10px] px-1.5 py-0.5 rounded bg-white/[0.05] border border-white/[0.08] text-zinc-300">
                            {formatCount} Format{formatCount === 1 ? "" : "s"}
                          </span>
                        )}
                        {ruleCount > 0 && (
                          <span className="text-[10px] px-1.5 py-0.5 rounded bg-white/[0.05] border border-white/[0.08] text-zinc-300">
                            {ruleCount} Rule{ruleCount === 1 ? "" : "s"}
                          </span>
                        )}
                      </div>
                    </div>
                    <div className="flex items-center gap-1.5 shrink-0">
                      {!isBundled && (
                        <button
                          type="button"
                          disabled={pluginBusyId === p.id}
                          onClick={() => handleUninstallPlugin(p.id, p.name)}
                          className="px-2 py-1 rounded bg-white/[0.04] hover:bg-red-950/60 border border-white/[0.08] hover:border-red-800/60 text-zinc-400 hover:text-red-300 text-xs disabled:opacity-40"
                        >
                          Uninstall
                        </button>
                      )}
                      <button
                        type="button"
                        disabled={togglingPluginId === p.id}
                        onClick={() => handleTogglePlugin(p)}
                        className={
                          p.enabled
                            ? "px-2.5 py-1 rounded bg-emerald-950/60 hover:bg-emerald-900/70 border border-emerald-800/60 text-emerald-300 text-xs disabled:opacity-40"
                            : "px-2.5 py-1 rounded bg-white/[0.05] hover:bg-white/[0.1] border border-white/[0.08] text-zinc-400 text-xs disabled:opacity-40"
                        }
                      >
                        {p.enabled ? "Enabled" : "Disabled"}
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>
          )
        ) : (
          <div className="space-y-4">
            <div className="p-3 rounded-md border border-white/[0.06] bg-[#0c0d10] space-y-2">
              <label htmlFor="custom-plugin-url" className="block text-xs font-medium text-zinc-300">
                Install from GitHub / ZIP URL
              </label>
              <div className="flex items-center gap-2">
                <input
                  id="custom-plugin-url"
                  type="text"
                  value={customPluginUrl}
                  onChange={(e) => setCustomPluginUrl(e.target.value)}
                  placeholder="https://github.com/user/repo/releases/latest/download/plugin.zip"
                  className="flex-1 px-3 py-1.5 border rounded-md text-xs font-mono text-zinc-200"
                />
                <button
                  type="button"
                  disabled={!customPluginUrl.trim() || pluginBusyId === "custom-url"}
                  onClick={() =>
                    handleInstallPlugin(
                      {
                        url: customPluginUrl.trim(),
                        sha256: customPluginSha256.trim() || undefined,
                      },
                      customPluginUrl.trim()
                    )
                  }
                  className="px-3 py-1.5 bg-zinc-100 hover:bg-white disabled:opacity-40 text-zinc-950 rounded-md text-xs font-medium shrink-0"
                >
                  {pluginBusyId === "custom-url" ? "Installing..." : "Install URL"}
                </button>
              </div>
              <input
                id="custom-plugin-sha256"
                type="text"
                value={customPluginSha256}
                onChange={(e) => setCustomPluginSha256(e.target.value)}
                placeholder="Optional expected SHA-256 checksum (64 hex chars)"
                className="w-full px-3 py-1.5 border rounded-md text-xs font-mono text-zinc-200"
              />
              <p className="text-[11px] text-amber-300/80">
                Only install plugins from authors you trust — plugins execute scripts inside your 3D applications.
              </p>
            </div>

            <input
              type="text"
              value={registrySearch}
              onChange={(e) => setRegistrySearch(e.target.value)}
              placeholder="Search registry plugins by name, tag, or author..."
              className="w-full px-3 py-1.5 border rounded-md text-xs text-zinc-200"
            />

            {filteredRegistry.length === 0 ? (
              <div className="text-xs text-zinc-500 py-2">No registry plugins match your search.</div>
            ) : (
              <div className="grid grid-cols-1 gap-2.5">
                {filteredRegistry.map((entry) => {
                  const isBusy = pluginBusyId === entry.id;
                  const canUninstall =
                    entry.installed &&
                    plugins.some((p) => p.id === entry.id && !(p.bundled ?? p.source === "bundled"));
                  return (
                    <div
                      key={entry.id}
                      className="p-3.5 rounded-md border border-white/[0.06] bg-[#0c0d10] flex items-start justify-between gap-3"
                    >
                      <div className="min-w-0 space-y-1">
                        <div className="flex items-center gap-2 flex-wrap">
                          <span className="text-sm font-medium text-zinc-200">{entry.name}</span>
                          <span className="text-[10px] font-mono text-zinc-500">v{entry.version}</span>
                          <span className="text-[11px] text-zinc-500">by {entry.author}</span>
                          {entry.verified_sha256 || entry.sha256 ? (
                            <span
                              title={`SHA-256: ${entry.verified_sha256 || entry.sha256}`}
                              className="text-[10px] px-1.5 py-0.5 rounded bg-emerald-950/60 border border-emerald-800/50 text-emerald-300"
                            >
                              SHA-256 Verified
                            </span>
                          ) : (
                            <span className="text-[10px] px-1.5 py-0.5 rounded bg-amber-950/50 border border-amber-800/50 text-amber-300">
                              Unverified
                            </span>
                          )}
                          {entry.installed && (
                            <span className="text-[10px] px-1.5 py-0.5 rounded bg-emerald-950/60 border border-emerald-800/50 text-emerald-300">
                              Installed{entry.installed_version ? ` v${entry.installed_version}` : ""}
                            </span>
                          )}
                        </div>
                        <p className="text-xs text-zinc-400">{entry.description}</p>
                        {entry.tags && entry.tags.length > 0 && (
                          <div className="flex items-center gap-1.5 flex-wrap pt-0.5">
                            {entry.tags.map((t) => (
                              <span
                                key={t}
                                className="text-[10px] px-1.5 py-0.5 rounded bg-white/[0.04] border border-white/[0.07] text-zinc-400"
                              >
                                {t}
                              </span>
                            ))}
                          </div>
                        )}
                      </div>
                      <div className="flex items-center gap-1.5 shrink-0">
                        {entry.update_available && entry.download_url ? (
                          <button
                            type="button"
                            disabled={isBusy}
                            onClick={() =>
                              handleInstallPlugin(
                                {
                                  url: entry.download_url,
                                  id: entry.id,
                                  sha256: entry.sha256 || undefined,
                                },
                                entry.name
                              )
                            }
                            className="px-2.5 py-1 rounded bg-sky-500 hover:bg-sky-400 text-zinc-950 text-xs font-medium disabled:opacity-40"
                          >
                            {isBusy ? "Updating..." : "Update"}
                          </button>
                        ) : entry.installed ? (
                          <>
                            {canUninstall && (
                              <button
                                type="button"
                                disabled={isBusy}
                                onClick={() => handleUninstallPlugin(entry.id, entry.name)}
                                className="px-2.5 py-1 rounded bg-white/[0.04] hover:bg-red-950/60 border border-white/[0.08] hover:border-red-800/60 text-zinc-400 hover:text-red-300 text-xs disabled:opacity-40"
                              >
                                {isBusy ? "Removing..." : "Uninstall"}
                              </button>
                            )}
                            <span className="px-2.5 py-1 rounded bg-white/[0.04] border border-white/[0.08] text-zinc-400 text-xs">
                              Installed
                            </span>
                          </>
                        ) : entry.download_url ? (
                          <button
                            type="button"
                            disabled={isBusy}
                            onClick={() =>
                              handleInstallPlugin(
                                {
                                  url: entry.download_url,
                                  id: entry.id,
                                  sha256: entry.sha256 || undefined,
                                },
                                entry.name
                              )
                            }
                            className="px-3 py-1 rounded bg-zinc-100 hover:bg-white text-zinc-950 text-xs font-medium disabled:opacity-40"
                          >
                            {isBusy ? "Installing..." : "Install"}
                          </button>
                        ) : (
                          <span className="px-2.5 py-1 rounded bg-white/[0.03] border border-white/[0.06] text-zinc-500 text-xs">
                            Coming soon
                          </span>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        )}
      </div>

        {/* Right Column: 3D App Connectors */}
        <div className="lg:col-span-7 space-y-6">
      <div className="p-5 rounded-lg border border-white/[0.06] bg-[#121419] space-y-4">
        <div className="flex items-center gap-2">
          <IconPlugConnected size={17} className="text-zinc-400" />
          <div>
            <h2 className="text-sm font-medium text-zinc-100">3D App Connectors</h2>
            <p className="text-xs text-zinc-500">
              Install the connector into your 3D app for 1-click import
            </p>
          </div>
        </div>

        <div className="grid grid-cols-1 xl:grid-cols-2 gap-3">
          {sortedConnectors.map((c) => {
            const isActiveDcc = c.dcc === settings.defaultDCC;
            return (
            <div
              key={c.dcc}
              className={
                isActiveDcc
                  ? "p-4 rounded-md border border-white/[0.14] bg-[#0c0d10] space-y-3"
                  : "p-4 rounded-md border border-white/[0.06] bg-[#0c0d10] space-y-3"
              }
            >
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-2 flex-wrap">
                  <span className="text-sm font-medium text-zinc-200">{c.label}</span>
                  {isActiveDcc && (
                    <span className="text-[10px] px-1.5 py-0.5 rounded bg-white/[0.1] text-zinc-200">
                      Active
                    </span>
                  )}
                  <span className="text-[11px] text-zinc-500">{c.live_mode}</span>
                </div>
                <div className="flex items-center gap-2">
                  {(c.queued_count > 0 || c.failed_count > 0 || c.last_error) && (
                    <button
                      type="button"
                      onClick={() => handleClearQueue(c.dcc)}
                      className="text-[11px] px-2 py-0.5 rounded bg-white/[0.05] hover:bg-white/[0.1] text-zinc-300 border border-white/[0.08]"
                    >
                      Clear Queue ({c.queued_count}
                      {c.failed_count > 0 ? ` / ${c.failed_count} failed` : ""})
                    </button>
                  )}
                  {c.installed ? (
                    <button
                      type="button"
                      onClick={() => handleUninstall(c.dcc)}
                      title="Click to uninstall connector"
                      className="group text-[11px] px-2 py-0.5 rounded bg-emerald-950/60 hover:bg-red-950/70 border border-emerald-800/60 hover:border-red-700/70 text-emerald-300 hover:text-red-300 transition-colors cursor-pointer"
                    >
                      <span className="group-hover:hidden">Installed</span>
                      <span className="hidden group-hover:inline">Uninstall</span>
                    </button>
                  ) : (
                    <span className="text-[11px] px-2 py-0.5 rounded bg-white/[0.04] text-zinc-500">
                      Not installed
                    </span>
                  )}
                </div>
              </div>

              <div className="space-y-2">
                <input
                  type="text"
                  value={paths[c.dcc] || ""}
                  onChange={(e) => setPaths((prev) => ({ ...prev, [c.dcc]: e.target.value }))}
                  placeholder={`Select ${c.label} addons/scripts folder...`}
                  className="w-full px-3 py-1.5 border rounded-md text-xs font-mono text-zinc-200"
                />
                <div className="flex items-center gap-2 flex-wrap">
                  <button
                    type="button"
                    onClick={async () => {
                      try {
                        const chosen = await pickFolder(paths[c.dcc]);
                        if (chosen) {
                          setPaths((prev) => ({ ...prev, [c.dcc]: chosen }));
                          return;
                        }
                      } catch {
                        // fallback to in-app folder picker
                      }
                      setPickerDcc(c.dcc);
                    }}
                    className="px-2.5 py-1.5 bg-white/[0.05] hover:bg-white/[0.09] border border-white/[0.08] rounded-md text-xs text-zinc-200 flex items-center gap-1"
                  >
                    <IconFolder size={13} />
                    Browse
                  </button>
                  <button
                    type="button"
                    disabled={!paths[c.dcc]}
                    onClick={() => handleInstall(c.dcc)}
                    className={
                      isActiveDcc
                        ? "px-3 py-1.5 bg-zinc-100 hover:bg-white disabled:opacity-40 text-zinc-950 rounded-md text-xs font-medium"
                        : "px-3 py-1.5 bg-white/[0.08] hover:bg-white/[0.14] disabled:opacity-40 text-zinc-100 border border-white/[0.12] rounded-md text-xs font-medium"
                    }
                  >
                    {c.installed ? "Reinstall" : "Install"}
                  </button>
                  <button
                    type="button"
                    disabled={testingDcc === c.dcc}
                    onClick={() => handleTestConnector(c.dcc)}
                    className="px-2.5 py-1.5 bg-white/[0.04] hover:bg-white/[0.09] disabled:opacity-40 border border-white/[0.08] rounded-md text-xs text-zinc-200 flex items-center gap-1"
                  >
                    <IconActivity size={13} />
                    {testingDcc === c.dcc ? "Testing..." : "Test"}
                  </button>
                  <a
                    href={`/api/connectors/script?dcc=${c.dcc}`}
                    download={
                      c.dcc === "unity"
                        ? "AssetBridgeUnityConnector.cs"
                        : c.dcc === "godot"
                        ? "asset_bridge_godot.gd"
                        : "asset_bridge_connector.py"
                    }
                    className="px-2.5 py-1.5 bg-white/[0.04] hover:bg-white/[0.08] border border-white/[0.08] rounded-md text-xs text-zinc-300"
                  >
                    Download {c.dcc === "unity" ? ".cs" : c.dcc === "godot" ? ".gd" : ".py"}
                  </a>
                </div>
              </div>

              {c.last_error && (
                <div className="text-[11px] text-red-400">Last error: {c.last_error}</div>
              )}
              {!c.last_error && c.last_asset && (
                <div className="text-[11px] text-zinc-500">
                  Last imported: <span className="text-zinc-300">{c.last_asset}</span>
                  {c.last_sync ? ` (${c.last_sync})` : ""}
                </div>
              )}

              {c.setup_steps?.length > 0 && (
                <ol className="text-xs text-zinc-400 space-y-1 list-decimal list-inside pt-0.5">
                  {c.setup_steps.map((step, i) => (
                    <li key={i}>{step}</li>
                  ))}
                </ol>
              )}

              {diagResults[c.dcc] && (
                <div
                  className={`p-2.5 rounded border text-[11px] space-y-1 ${
                    diagResults[c.dcc].ok
                      ? "bg-emerald-950/30 border-emerald-800/40 text-emerald-200"
                      : "bg-amber-950/30 border-amber-800/40 text-amber-200"
                  }`}
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="font-medium">
                      {diagResults[c.dcc].ok ? "Diagnostics: Healthy" : "Diagnostics: Attention Needed"}
                    </span>
                    <span className="text-[10px] opacity-80">
                      {diagResults[c.dcc].pending_count} pending / {diagResults[c.dcc].failed_count} failed
                    </span>
                  </div>
                  <div className="text-[10px] opacity-90">{diagResults[c.dcc].message}</div>
                  <div className="text-[10px] font-mono opacity-75 break-all">
                    Inbox ({diagResults[c.dcc].inbox_writable ? "writable" : "not writable"}):{" "}
                    {diagResults[c.dcc].inbox_dir}
                  </div>
                  {diagResults[c.dcc].installed_paths.length > 0 && (
                    <div className="text-[10px] font-mono opacity-75 break-all">
                      Installed: {diagResults[c.dcc].installed_paths.join(", ")}
                    </div>
                  )}
                </div>
              )}

              {installMsg[c.dcc] && (
                <div
                  className={`text-[11px] break-all ${
                    installMsg[c.dcc].ok ? "text-emerald-400" : "text-red-400"
                  }`}
                >
                  {installMsg[c.dcc].text}
                </div>
              )}
            </div>
            );
          })}
        </div>
      </div>

      {/* Expandable _failed/ Logs Viewer */}
      <div className="p-5 rounded-lg border border-white/[0.06] bg-[#121419] space-y-3">
        <div className="flex items-center justify-between gap-3 flex-wrap">
          <button
            type="button"
            onClick={() => {
              const next = !failedOpen;
              setFailedOpen(next);
              if (next) {
                refreshFailedLogs(failedFilterDcc);
              }
            }}
            className="flex items-center gap-2 text-left group"
          >
            {failedOpen ? (
              <IconChevronDown size={16} className="text-zinc-400" />
            ) : (
              <IconChevronRight size={16} className="text-zinc-400" />
            )}
            <IconAlertTriangle size={16} className="text-amber-400/80" />
            <div>
              <div className="flex items-center gap-2">
                <h2 className="text-sm font-medium text-zinc-100 group-hover:text-white">
                  <span className="font-mono">_failed/</span> Logs
                </h2>
                {(() => {
                  const totalFailed = connectors.reduce((sum, item) => sum + item.failed_count, 0);
                  return totalFailed > 0 ? (
                    <span className="text-[10px] px-1.5 py-0.5 rounded bg-red-950/60 border border-red-800/50 text-red-300">
                      {totalFailed}
                    </span>
                  ) : null;
                })()}
              </div>
              <p className="text-xs text-zinc-500">
                Inspect failed DCC import payloads without digging in ~/.asset_bridge/inbox
              </p>
            </div>
          </button>

          {failedOpen && (
            <div className="flex items-center gap-2">
              <select
                aria-label="Filter failed logs by DCC"
                value={failedFilterDcc}
                onChange={(e) => {
                  const val = e.target.value;
                  setFailedFilterDcc(val);
                  refreshFailedLogs(val);
                }}
                className="px-2.5 py-1 border rounded-md text-xs text-zinc-200"
              >
                <option value="">All DCCs</option>
                {dccOptions.map((opt) => (
                  <option key={opt.dcc} value={opt.dcc}>
                    {opt.label}
                  </option>
                ))}
              </select>
              <button
                type="button"
                disabled={failedLoading}
                onClick={() => refreshFailedLogs(failedFilterDcc)}
                className="px-2.5 py-1 bg-white/[0.05] hover:bg-white/[0.09] disabled:opacity-40 border border-white/[0.08] rounded-md text-xs text-zinc-200 flex items-center gap-1"
              >
                <IconRefresh size={13} />
                Refresh
              </button>
              <button
                type="button"
                disabled={failedLoading || failedLogs.length === 0}
                onClick={handleClearFailedLogs}
                className="px-2.5 py-1 bg-white/[0.04] hover:bg-red-950/60 disabled:opacity-40 border border-white/[0.08] hover:border-red-800/60 rounded-md text-xs text-zinc-300 hover:text-red-300 flex items-center gap-1"
              >
                <IconTrash size={13} />
                Clear
              </button>
            </div>
          )}
        </div>

        {failedOpen && (
          <div className="space-y-2.5 pt-1">
            {failedError && (
              <div className="px-3 py-2 rounded bg-red-950/50 border border-red-800/50 text-red-300 text-xs">
                {failedError}
              </div>
            )}
            {failedLoading ? (
              <div className="text-xs text-zinc-500 py-2">Loading _failed/ entries...</div>
            ) : failedLogs.length === 0 ? (
              <div className="text-xs text-zinc-500 py-2">
                No failed DCC payloads found in <span className="font-mono">_failed/</span>.
              </div>
            ) : (
              <div className="space-y-2 max-h-80 overflow-y-auto pr-1">
                {failedLogs.map((entry) => (
                  <div
                    key={`${entry.dcc}:${entry.filename}`}
                    className="p-3 rounded-md border border-white/[0.06] bg-[#0c0d10] space-y-1.5"
                  >
                    <div className="flex items-center justify-between gap-2 flex-wrap">
                      <div className="flex items-center gap-2 min-w-0">
                        <span className="text-[10px] px-1.5 py-0.5 rounded bg-white/[0.07] text-zinc-300 uppercase">
                          {entry.dcc}
                        </span>
                        <span className="text-xs font-mono text-zinc-200 truncate">
                          {entry.filename}
                        </span>
                      </div>
                      <div className="text-[10px] text-zinc-500 shrink-0">
                        {entry.modified_ms > 0
                          ? new Date(entry.modified_ms).toLocaleString()
                          : "Unknown time"}{" "}
                        · {entry.size} B
                      </div>
                    </div>
                    {entry.preview && (
                      <pre className="text-[11px] font-mono text-zinc-400 bg-black/30 p-2 rounded border border-white/[0.04] overflow-x-auto whitespace-pre-wrap break-all">
                        {entry.preview}
                      </pre>
                    )}
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </div>
        </div>
      </div>

      <FolderPickerModal
        open={pickerDcc !== null}
        initialPath={pickerDcc ? paths[pickerDcc] || "" : ""}
        onClose={() => setPickerDcc(null)}
        onSelect={(selected) => {
          if (pickerDcc) {
            setPaths((prev) => ({ ...prev, [pickerDcc]: selected }));
          }
        }}
      />
      </div>
    </div>
  );
}
