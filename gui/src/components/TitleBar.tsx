import { useEffect, useState } from "react";
import { checkForUpdates, UpdateCheckResult, windowAction } from "@/utils/tauri";

export function TitleBar() {
  const [isAppWindow, setIsAppWindow] = useState(false);
  const [updateInfo, setUpdateInfo] = useState<UpdateCheckResult | null>(null);

  useEffect(() => {
    if (window.location.search.includes("app=1")) {
      sessionStorage.setItem("ab_app_window", "1");
    }
    const active =
      sessionStorage.getItem("ab_app_window") === "1" ||
      window.matchMedia("(display-mode: standalone)").matches;
    setIsAppWindow(active);

    checkForUpdates()
      .then((res) => {
        if (res.update_available && res.release_url) {
          setUpdateInfo(res);
        }
      })
      .catch(() => {});
  }, []);

  if (!isAppWindow) return null;

  return (
    <header className="h-8 bg-[#0a0b0d] border-b border-white/[0.06] flex items-center select-none shrink-0 z-50">
      <div
        className="flex-1 h-full flex items-center gap-2 px-3 cursor-default"
        onMouseDown={(e) => {
          if (e.button === 0 && e.detail === 1) {
            e.preventDefault();
            windowAction("drag").catch(() => {});
          }
        }}
        onDoubleClick={() => windowAction("maximize").catch(() => {})}
      >
        <img src="/logo.svg" alt="Asset Bridge" className="w-4 h-4 pointer-events-none" />
        <span className="text-[11px] font-medium text-zinc-300 tracking-tight">Asset Bridge</span>
        {updateInfo?.update_available && updateInfo.release_url && (
          <a
            href={updateInfo.release_url}
            target="_blank"
            rel="noreferrer"
            onMouseDown={(e) => e.stopPropagation()}
            title={`Update available: ${updateInfo.latest_version ?? "new release"}`}
            className="ml-1 px-2 py-0.5 rounded-full bg-emerald-500/15 hover:bg-emerald-500/25 border border-emerald-500/35 text-[10px] font-medium text-emerald-300 transition-colors"
          >
            Update {updateInfo.latest_version}
          </a>
        )}
      </div>

      <div className="flex items-center h-full">
        <button
          type="button"
          onClick={() => windowAction("minimize").catch(() => {})}
          aria-label="Minimize"
          title="Minimize"
          className="w-10 h-full flex items-center justify-center text-zinc-400 hover:text-zinc-100 hover:bg-white/[0.07] transition-colors text-xs"
        >
          —
        </button>
        <button
          type="button"
          onClick={() => windowAction("maximize").catch(() => {})}
          aria-label="Maximize"
          title="Maximize"
          className="w-10 h-full flex items-center justify-center text-zinc-400 hover:text-zinc-100 hover:bg-white/[0.07] transition-colors text-[11px]"
        >
          □
        </button>
        <button
          type="button"
          onClick={() => windowAction("close").catch(() => {})}
          aria-label="Close"
          title="Close"
          className="w-10 h-full flex items-center justify-center text-zinc-400 hover:text-white hover:bg-red-600/85 transition-colors text-xs"
        >
          ✕
        </button>
      </div>
    </header>
  );
}
