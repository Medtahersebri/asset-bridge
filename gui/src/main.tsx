import React from "react";
import { createRoot } from "react-dom/client";
import "./index.css";
import { MantineProvider } from "@mantine/core";
import { BrowserRouter, Routes, Route, Navigate } from "react-router-dom";
import { MenuSidebar } from "@/components/MenuSidebar";
import { TitleBar } from "@/components/TitleBar";
import { LibraryPage } from "@/pages/LibraryPage";
import { MaterialLibraryPage } from "@/pages/MaterialLibraryPage";
import { SettingsPage } from "@/pages/SettingsPage";
import { HelpPage } from "@/pages/HelpPage";

const container = document.getElementById("root");
const root = createRoot(container!);

root.render(
  <React.StrictMode>
    <MantineProvider defaultColorScheme="dark">
      <BrowserRouter>
        <div className="flex flex-col h-screen bg-[#0a0b0d] text-zinc-100 overflow-hidden">
          <TitleBar />
          <div className="flex flex-1 min-h-0 overflow-hidden">
            <MenuSidebar />
            <main className="flex-1 flex flex-col overflow-hidden">
              <Routes>
                <Route path="/" element={<LibraryPage />} />
                <Route path="/presets" element={<MaterialLibraryPage />} />
                <Route path="/settings" element={<SettingsPage />} />
                <Route path="/help" element={<HelpPage />} />
                <Route path="*" element={<Navigate to="/" replace />} />
              </Routes>
            </main>
          </div>
        </div>
      </BrowserRouter>
    </MantineProvider>
  </React.StrictMode>
);
