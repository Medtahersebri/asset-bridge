import { cn } from "@/utils/cn";
import { Link, useLocation } from "react-router-dom";
import { IconFolder, IconHelp, IconPalette, IconSettings } from "@tabler/icons-react";

const navItems = [
  { path: "/", label: "Library", icon: IconFolder },
  { path: "/presets", label: "Categories", icon: IconPalette },
  { path: "/settings", label: "Settings", icon: IconSettings },
  { path: "/help", label: "Help", icon: IconHelp },
];

export function MenuSidebar() {
  const location = useLocation();

  return (
    <aside className="w-12 shrink-0 border-r border-white/[0.06] bg-[#0f1014] flex flex-col items-center py-3 justify-between">
      <div className="flex flex-col items-center gap-4 w-full">
        <Link
          to="/"
          title="Asset Bridge"
          className="w-7 h-7 rounded-md flex items-center justify-center overflow-hidden"
        >
          <img src="/logo.svg" alt="Asset Bridge" className="w-7 h-7" />
        </Link>

        <nav className="flex flex-col items-center gap-1 w-full px-1.5">
          {navItems.map((item) => {
            const Icon = item.icon;
            const active = location.pathname === item.path;
            return (
              <Link
                key={item.path}
                to={item.path}
                title={item.label}
                className={cn(
                  "w-9 h-9 rounded-md flex items-center justify-center transition-colors",
                  active
                    ? "bg-white/[0.09] text-zinc-50"
                    : "text-zinc-500 hover:text-zinc-200 hover:bg-white/[0.04]"
                )}
              >
                <Icon size={18} stroke={1.6} />
              </Link>
            );
          })}
        </nav>
      </div>

      <div className="text-[9px] text-zinc-600 font-mono">1.0</div>
    </aside>
  );
}
