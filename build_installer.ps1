$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location $root

$stage = Join-Path $root "installer_build"
$outDir = Join-Path $root "dist"
$outExe = Join-Path $outDir "AssetBridge-Setup-1.0.0.exe"
$csc = "C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe"

if (-not (Test-Path $csc)) { throw "csc.exe not found at $csc" }
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Force -Path $stage | Out-Null
New-Item -ItemType Directory -Force -Path $outDir | Out-Null

# Stage embedded payload resources
Copy-Item (Join-Path $root "target\release\asset_bridge.exe") (Join-Path $stage "asset_bridge.exe") -Force
Copy-Item (Join-Path $root "material-types.yaml") (Join-Path $stage "material-types.yaml") -Force
Copy-Item (Join-Path $root "onnxruntime.dll") (Join-Path $stage "onnxruntime.dll") -Force
Copy-Item (Join-Path $root "onnxruntime_providers_shared.dll") (Join-Path $stage "onnxruntime_providers_shared.dll") -Force
Copy-Item (Join-Path $root "models\vision_model_quantized.onnx") (Join-Path $stage "vision_model_quantized.onnx") -Force
$logoIco = Join-Path $root "assets\logo.ico"
if (-not (Test-Path $logoIco)) { throw "logo.ico not found at $logoIco" }
Copy-Item $logoIco (Join-Path $stage "logo.ico") -Force
Compress-Archive -Path (Join-Path $root "gui\dist\*") -DestinationPath (Join-Path $stage "gui_dist.zip") -Force
if (Test-Path (Join-Path $root "plugins")) {
    Compress-Archive -Path (Join-Path $root "plugins\*") -DestinationPath (Join-Path $stage "plugins.zip") -Force
}

$launcherPs1 = @'
$ErrorActionPreference = "SilentlyContinue"
$appDir = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location $appDir
$libDir = Join-Path $env:USERPROFILE ".asset_bridge"
New-Item -ItemType Directory -Force -Path $libDir | Out-Null
$libPath = Join-Path $libDir "asset_bridge_library.json"

Start-Process -FilePath (Join-Path $appDir "asset_bridge.exe") `
    -ArgumentList "desktop", "--port", "3456", "--dist", "gui/dist", "--library", $libPath `
    -WorkingDirectory $appDir `
    -WindowStyle Hidden
'@
Set-Content -Path (Join-Path $stage "launch.ps1") -Value $launcherPs1 -Encoding UTF8

$setupCs = @'
using System;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.IO;
using System.IO.Compression;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Windows.Forms;
using Microsoft.Win32;

[assembly: AssemblyTitle("Asset Bridge Setup")]
[assembly: AssemblyProduct("Asset Bridge")]
[assembly: AssemblyVersion("1.0.0.0")]

namespace AssetBridgeSetup
{
    static class Program
    {
        [STAThread]
        static void Main(string[] args)
        {
            bool silent = false;
            bool noShortcuts = false;
            bool noRegister = false;
            string customDir = null;
            for (int i = 0; i < args.Length; i++)
            {
                if (string.Equals(args[i], "/silent", StringComparison.OrdinalIgnoreCase) ||
                    string.Equals(args[i], "--silent", StringComparison.OrdinalIgnoreCase))
                    silent = true;
                else if (string.Equals(args[i], "/noshortcuts", StringComparison.OrdinalIgnoreCase) ||
                         string.Equals(args[i], "--noshortcuts", StringComparison.OrdinalIgnoreCase))
                    noShortcuts = true;
                else if (string.Equals(args[i], "/noregister", StringComparison.OrdinalIgnoreCase) ||
                         string.Equals(args[i], "--noregister", StringComparison.OrdinalIgnoreCase))
                    noRegister = true;
                else if (args[i].StartsWith("/dir=", StringComparison.OrdinalIgnoreCase))
                    customDir = args[i].Substring(5).Trim('"');
            }

            string defaultDir = customDir ?? Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                "Asset Bridge"
            );

            if (silent)
            {
                bool skipKill = noShortcuts || noRegister;
                Installer.Run(defaultDir, !noShortcuts, !noShortcuts, false, noRegister, skipKill, null);
                return;
            }

            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            Application.Run(new SetupForm(defaultDir));
        }
    }

    static class Installer
    {
        public static void Run(string appDir, bool desktopShortcut, bool startMenuShortcut, bool launchAfter, bool skipRegister, bool skipKill, Action<int, string> progress)
        {
            if (string.IsNullOrWhiteSpace(appDir))
                throw new ArgumentException("Install folder cannot be empty.");

            if (!skipKill)
            {
                if (progress != null) progress(10, "Stopping running Asset Bridge instances...");
                foreach (var p in Process.GetProcessesByName("asset_bridge"))
                {
                    try { p.Kill(); p.WaitForExit(2000); } catch { }
                }
            }

            string distDir = Path.Combine(appDir, "gui", "dist");
            Directory.CreateDirectory(appDir);
            Directory.CreateDirectory(distDir);

            if (progress != null) progress(35, "Extracting asset_bridge.exe & AI model...");
            ExtractResource("asset_bridge.exe", Path.Combine(appDir, "asset_bridge.exe"));
            ExtractResource("logo.ico", Path.Combine(appDir, "logo.ico"));
            ExtractResource("material-types.yaml", Path.Combine(appDir, "material-types.yaml"));
            ExtractResource("launch.ps1", Path.Combine(appDir, "launch.ps1"));
            ExtractResource("onnxruntime.dll", Path.Combine(appDir, "onnxruntime.dll"));
            ExtractResource("onnxruntime_providers_shared.dll", Path.Combine(appDir, "onnxruntime_providers_shared.dll"));
            string modelsDir = Path.Combine(appDir, "models");
            Directory.CreateDirectory(modelsDir);
            ExtractResource("vision_model_quantized.onnx", Path.Combine(modelsDir, "vision_model_quantized.onnx"));

            if (progress != null) progress(60, "Extracting Asset Bridge UI & plugins...");
            string tmpZip = Path.Combine(Path.GetTempPath(), "ab_gui_" + Guid.NewGuid().ToString("N") + ".zip");
            try
            {
                ExtractResource("gui_dist.zip", tmpZip);
                ExtractZipWithOverwrite(tmpZip, distDir);
            }
            finally
            {
                try { if (File.Exists(tmpZip)) File.Delete(tmpZip); } catch { }
            }

            string pluginsDir = Path.Combine(appDir, "plugins");
            Directory.CreateDirectory(pluginsDir);
            string tmpPluginsZip = Path.Combine(Path.GetTempPath(), "ab_plugins_" + Guid.NewGuid().ToString("N") + ".zip");
            try
            {
                ExtractResource("plugins.zip", tmpPluginsZip);
                ExtractZipWithOverwrite(tmpPluginsZip, pluginsDir);
            }
            catch { }
            finally
            {
                try { if (File.Exists(tmpPluginsZip)) File.Delete(tmpPluginsZip); } catch { }
            }

            if (progress != null) progress(80, "Creating launcher & uninstaller...");
            string vbs = "Set sh = CreateObject(\"WScript.Shell\")\r\n" +
                         "sh.Run \"powershell.exe -NoProfile -WindowStyle Hidden -ExecutionPolicy Bypass -File \"\"\" & " +
                         "CreateObject(\"Scripting.FileSystemObject\").GetParentFolderName(WScript.ScriptFullName) & \"\\launch.ps1\"\"\", 0, False\r\n";
            File.WriteAllText(Path.Combine(appDir, "Asset Bridge.vbs"), vbs, Encoding.ASCII);

            string uninstPs1 =
                "Get-Process -Name \"asset_bridge\" -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue\r\n" +
                "Start-Sleep -Milliseconds 300\r\n" +
                "$desktopLnk = Join-Path ([Environment]::GetFolderPath('DesktopDirectory')) 'Asset Bridge.lnk'\r\n" +
                "$startLnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'Asset Bridge.lnk'\r\n" +
                "Remove-Item $desktopLnk -Force -ErrorAction SilentlyContinue\r\n" +
                "Remove-Item $startLnk -Force -ErrorAction SilentlyContinue\r\n" +
                "Remove-Item \"HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\AssetBridge\" -Force -ErrorAction SilentlyContinue\r\n" +
                "$targetDir = \"" + appDir.Replace("\"", "`\"") + "\"\r\n" +
                "if (-not [string]::IsNullOrWhiteSpace($targetDir) -and (Test-Path $targetDir)) {\r\n" +
                "    Remove-Item $targetDir -Recurse -Force -ErrorAction SilentlyContinue\r\n" +
                "}\r\n";
            File.WriteAllText(Path.Combine(appDir, "uninstall.ps1"), uninstPs1, Encoding.UTF8);
            File.WriteAllText(
                Path.Combine(appDir, "Uninstall.cmd"),
                "@echo off\r\npowershell.exe -NoProfile -ExecutionPolicy Bypass -File \"%~dp0uninstall.ps1\"\r\n",
                Encoding.ASCII
            );

            if (desktopShortcut || startMenuShortcut || !skipRegister)
            {
                if (progress != null) progress(90, "Creating shortcuts & Windows registration...");
            }
            if (desktopShortcut)
            {
                string desktopLnk = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), "Asset Bridge.lnk");
                CreateShortcut(desktopLnk, appDir);
            }
            if (startMenuShortcut)
            {
                string startLnk = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Programs), "Asset Bridge.lnk");
                CreateShortcut(startLnk, appDir);
            }

            if (!skipRegister)
            {
                using (RegistryKey key = Registry.CurrentUser.CreateSubKey(@"Software\Microsoft\Windows\CurrentVersion\Uninstall\AssetBridge"))
                {
                    key.SetValue("DisplayName", "Asset Bridge");
                    key.SetValue("DisplayVersion", "1.0.0");
                    key.SetValue("Publisher", "Asset Bridge");
                    key.SetValue("InstallLocation", appDir);
                    key.SetValue("DisplayIcon", Path.Combine(appDir, "logo.ico"));
                    key.SetValue("UninstallString", "cmd.exe /c \"" + Path.Combine(appDir, "Uninstall.cmd") + "\"");
                    key.SetValue("NoModify", 1, RegistryValueKind.DWord);
                    key.SetValue("NoRepair", 1, RegistryValueKind.DWord);
                }
            }

            if (progress != null) progress(100, "Installed successfully!");
        }

        static void ExtractZipWithOverwrite(string zipPath, string destDir)
        {
            string baseDir = Path.GetFullPath(destDir).TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar) + Path.DirectorySeparatorChar;
            using (ZipArchive archive = ZipFile.OpenRead(zipPath))
            {
                foreach (ZipArchiveEntry entry in archive.Entries)
                {
                    string destFile = Path.GetFullPath(Path.Combine(destDir, entry.FullName));
                    if (!destFile.StartsWith(baseDir, StringComparison.OrdinalIgnoreCase))
                        continue;

                    if (string.IsNullOrEmpty(entry.Name))
                    {
                        Directory.CreateDirectory(destFile);
                    }
                    else
                    {
                        string parent = Path.GetDirectoryName(destFile);
                        if (!string.IsNullOrEmpty(parent))
                            Directory.CreateDirectory(parent);
                        entry.ExtractToFile(destFile, true);
                    }
                }
            }
        }

        static void ExtractResource(string resName, string destPath)
        {
            var asm = Assembly.GetExecutingAssembly();
            using (Stream s = asm.GetManifestResourceStream(resName))
            {
                if (s == null) throw new InvalidOperationException("Missing embedded resource: " + resName);
                using (FileStream fs = File.Create(destPath))
                {
                    s.CopyTo(fs);
                }
            }
        }

        static void CreateShortcut(string lnkPath, string appDir)
        {
            Type shellType = Type.GetTypeFromProgID("WScript.Shell");
            dynamic shell = Activator.CreateInstance(shellType);
            dynamic sc = shell.CreateShortcut(lnkPath);
            sc.TargetPath = "wscript.exe";
            sc.Arguments = "\"" + Path.Combine(appDir, "Asset Bridge.vbs") + "\"";
            sc.WorkingDirectory = appDir;
            sc.Description = "Asset Bridge - 3D Asset Browser";
            sc.IconLocation = Path.Combine(appDir, "logo.ico") + ",0";
            sc.Save();
            Marshal.FinalReleaseComObject(sc);
            Marshal.FinalReleaseComObject(shell);
        }
    }

    class ModernProgressBar : Control
    {
        private int _val = 0;
        public int Value
        {
            get { return _val; }
            set { _val = Math.Max(0, Math.Min(100, value)); Invalidate(); }
        }
        public ModernProgressBar()
        {
            SetStyle(ControlStyles.AllPaintingInWmPaint | ControlStyles.UserPaint | ControlStyles.OptimizedDoubleBuffer, true);
        }
        static GraphicsPath RoundedRect(Rectangle bounds, int radius)
        {
            int d = radius * 2;
            var path = new GraphicsPath();
            path.AddArc(bounds.X, bounds.Y, d, d, 180, 90);
            path.AddArc(bounds.Right - d, bounds.Y, d, d, 270, 90);
            path.AddArc(bounds.Right - d, bounds.Bottom - d, d, d, 0, 90);
            path.AddArc(bounds.X, bounds.Bottom - d, d, d, 90, 90);
            path.CloseFigure();
            return path;
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            e.Graphics.SmoothingMode = SmoothingMode.AntiAlias;
            var r = new Rectangle(0, 0, Width - 1, Height - 1);
            using (var gp = RoundedRect(r, 4))
            using (var bg = new SolidBrush(Color.FromArgb(22, 25, 34)))
            using (var border = new Pen(Color.FromArgb(45, 255, 255, 255), 1f))
            {
                e.Graphics.FillPath(bg, gp);
                e.Graphics.DrawPath(border, gp);
            }
            if (_val > 0)
            {
                int w = Math.Max(8, (int)((Width - 2) * (_val / 100.0)));
                using (var fillGp = RoundedRect(new Rectangle(1, 1, w, Height - 2), 3))
                using (var fill = new LinearGradientBrush(new Rectangle(1, 1, w, Height - 2), Color.FromArgb(244, 244, 245), Color.FromArgb(199, 210, 254), 0f))
                {
                    e.Graphics.FillPath(fill, fillGp);
                }
            }
        }
    }

    class SetupForm : Form
    {
        [DllImport("dwmapi.dll")]
        private static extern int DwmSetWindowAttribute(IntPtr hwnd, int attr, ref int attrValue, int attrSize);
        [DllImport("user32.dll")]
        private static extern bool ReleaseCapture();
        [DllImport("user32.dll")]
        private static extern IntPtr SendMessage(IntPtr hWnd, int msg, IntPtr wParam, IntPtr lParam);

        private readonly TextBox _txtDir;
        private readonly CheckBox _chkDesktop;
        private readonly CheckBox _chkStart;
        private readonly CheckBox _chkLaunch;
        private readonly ModernProgressBar _progress;
        private readonly Label _status;
        private readonly Label _pctLabel;
        private readonly Button _btnInstall;
        private readonly Button _btnCancel;
        private bool _finished = false;

        protected override void OnHandleCreated(EventArgs e)
        {
            base.OnHandleCreated(e);
            try { int v = 2; DwmSetWindowAttribute(Handle, 33, ref v, sizeof(int)); } catch { }
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            base.OnPaint(e);
            e.Graphics.SmoothingMode = SmoothingMode.AntiAlias;
            using (var glowPath = new GraphicsPath())
            {
                glowPath.AddEllipse(-80, -100, 420, 320);
                using (var pgb = new PathGradientBrush(glowPath))
                {
                    pgb.CenterColor = Color.FromArgb(28, 34, 51);
                    pgb.SurroundColors = new[] { Color.FromArgb(10, 11, 13) };
                    e.Graphics.FillEllipse(pgb, -80, -100, 420, 320);
                }
            }
            using (var p = new Pen(Color.FromArgb(45, 255, 255, 255), 1f))
            {
                e.Graphics.DrawRectangle(p, 0, 0, Width - 1, Height - 1);
            }
            // Draw minimalist isometric cube + bridge logo in header
            int lx = 26, ly = 24;
            using (var logoBg = new SolidBrush(Color.FromArgb(205, 18, 21, 28)))
            using (var logoBorder = new Pen(Color.FromArgb(45, 255, 255, 255), 1f))
            {
                e.Graphics.FillRectangle(logoBg, lx, ly, 40, 40);
                e.Graphics.DrawRectangle(logoBorder, lx, ly, 40, 40);
            }
            using (var pLight = new Pen(Color.FromArgb(244, 244, 245), 1.8f))
            using (var pMid = new Pen(Color.FromArgb(161, 161, 170), 1.4f))
            {
                // Isometric cube outline
                var pts = new PointF[] {
                    new PointF(lx + 20, ly + 8),
                    new PointF(lx + 31, ly + 14),
                    new PointF(lx + 31, ly + 26),
                    new PointF(lx + 20, ly + 32),
                    new PointF(lx + 9, ly + 26),
                    new PointF(lx + 9, ly + 14)
                };
                e.Graphics.DrawPolygon(pLight, pts);
                e.Graphics.DrawLine(pMid, lx + 9, ly + 14, lx + 20, ly + 20);
                e.Graphics.DrawLine(pMid, lx + 31, ly + 14, lx + 20, ly + 20);
                e.Graphics.DrawLine(pMid, lx + 20, ly + 20, lx + 20, ly + 32);
            }
        }

        private void DragWindow(object sender, MouseEventArgs e)
        {
            if (e.Button == MouseButtons.Left)
            {
                ReleaseCapture();
                SendMessage(Handle, 0xA1, (IntPtr)0x2, IntPtr.Zero);
            }
        }

        public SetupForm(string defaultDir)
        {
            Text = "Asset Bridge Setup";
            Size = new Size(560, 412);
            StartPosition = FormStartPosition.CenterScreen;
            FormBorderStyle = FormBorderStyle.None;
            DoubleBuffered = true;
            BackColor = Color.FromArgb(10, 11, 13);
            ForeColor = Color.FromArgb(244, 244, 245);
            try
            {
                using (Stream icoStream = Assembly.GetExecutingAssembly().GetManifestResourceStream("logo.ico"))
                {
                    if (icoStream != null) Icon = new Icon(icoStream);
                }
            }
            catch { }
            MouseDown += DragWindow;

            var btnMin = new Button
            {
                Text = "—",
                Location = new Point(492, 12),
                Size = new Size(26, 26),
                FlatStyle = FlatStyle.Flat,
                BackColor = Color.FromArgb(10, 11, 13),
                ForeColor = Color.FromArgb(145, 150, 162),
                Font = new Font("Segoe UI", 9f),
                TabStop = false
            };
            btnMin.FlatAppearance.BorderSize = 0;
            btnMin.FlatAppearance.MouseOverBackColor = Color.FromArgb(26, 29, 38);
            btnMin.Click += delegate { WindowState = FormWindowState.Minimized; };
            Controls.Add(btnMin);

            var btnClose = new Button
            {
                Text = "✕",
                Location = new Point(522, 12),
                Size = new Size(26, 26),
                FlatStyle = FlatStyle.Flat,
                BackColor = Color.FromArgb(10, 11, 13),
                ForeColor = Color.FromArgb(145, 150, 162),
                Font = new Font("Segoe UI", 9f),
                TabStop = false
            };
            btnClose.FlatAppearance.BorderSize = 0;
            btnClose.FlatAppearance.MouseOverBackColor = Color.FromArgb(120, 32, 38);
            btnClose.Click += delegate { Close(); };
            Controls.Add(btnClose);

            var title = new Label
            {
                Text = "Asset Bridge",
                Font = new Font("Segoe UI", 15, FontStyle.Bold),
                BackColor = Color.Transparent,
                Location = new Point(78, 22),
                AutoSize = true
            };
            title.MouseDown += DragWindow;
            Controls.Add(title);

            var verBadge = new Label
            {
                Text = "v1.0.0",
                Font = new Font("Segoe UI", 8f, FontStyle.Bold),
                ForeColor = Color.FromArgb(212, 212, 216),
                BackColor = Color.FromArgb(205, 24, 28, 38),
                Location = new Point(214, 28),
                Padding = new Padding(5, 2, 5, 2),
                AutoSize = true
            };
            Controls.Add(verBadge);

            var sub = new Label
            {
                Text = "Local-first 3D asset browser, WebGL2 previewer & plugin-extensible DCC bridge.",
                ForeColor = Color.FromArgb(161, 168, 182),
                BackColor = Color.Transparent,
                Font = new Font("Segoe UI", 9.5f),
                Location = new Point(78, 50),
                Size = new Size(440, 22)
            };
            sub.MouseDown += DragWindow;
            Controls.Add(sub);

            var pills = new Label
            {
                Text = "Unreal · Blender · Cinema 4D · Maya · Houdini · Unity · Godot · 7 Bundled Plugins",
                ForeColor = Color.FromArgb(128, 134, 148),
                BackColor = Color.Transparent,
                Font = new Font("Segoe UI", 8.5f),
                Location = new Point(26, 86),
                Size = new Size(508, 20)
            };
            Controls.Add(pills);

            var card = new Panel
            {
                Location = new Point(26, 114),
                Size = new Size(508, 172),
                BackColor = Color.FromArgb(205, 18, 21, 28)
            };
            card.Paint += delegate(object s, PaintEventArgs pe)
            {
                using (var p = new Pen(Color.FromArgb(45, 255, 255, 255), 1f))
                {
                    pe.Graphics.DrawRectangle(p, 0, 0, card.Width - 1, card.Height - 1);
                }
            };
            Controls.Add(card);

            card.Controls.Add(new Label
            {
                Text = "INSTALL LOCATION",
                Font = new Font("Segoe UI", 7.5f, FontStyle.Bold),
                ForeColor = Color.FromArgb(130, 135, 148),
                Location = new Point(16, 14),
                AutoSize = true
            });

            _txtDir = new TextBox
            {
                Text = defaultDir,
                Location = new Point(16, 34),
                Size = new Size(384, 26),
                Font = new Font("Consolas", 9.5f),
                BackColor = Color.FromArgb(10, 11, 14),
                ForeColor = Color.FromArgb(244, 244, 245),
                BorderStyle = BorderStyle.FixedSingle
            };
            card.Controls.Add(_txtDir);

            var btnBrowse = new Button
            {
                Text = "Browse",
                Location = new Point(408, 33),
                Size = new Size(82, 26),
                FlatStyle = FlatStyle.Flat,
                BackColor = Color.FromArgb(28, 31, 40),
                ForeColor = Color.FromArgb(228, 228, 231),
                Font = new Font("Segoe UI", 8.5f)
            };
            btnBrowse.FlatAppearance.BorderColor = Color.FromArgb(52, 56, 70);
            btnBrowse.Click += delegate
            {
                using (var dlg = new FolderBrowserDialog { SelectedPath = _txtDir.Text })
                {
                    if (dlg.ShowDialog() == DialogResult.OK) _txtDir.Text = dlg.SelectedPath;
                }
            };
            card.Controls.Add(btnBrowse);

            _chkDesktop = new CheckBox
            {
                Text = "Create Desktop shortcut",
                Checked = true,
                Location = new Point(16, 76),
                ForeColor = Color.FromArgb(212, 212, 216),
                Font = new Font("Segoe UI", 9f),
                AutoSize = true
            };
            _chkStart = new CheckBox
            {
                Text = "Create Start Menu shortcut",
                Checked = true,
                Location = new Point(16, 104),
                ForeColor = Color.FromArgb(212, 212, 216),
                Font = new Font("Segoe UI", 9f),
                AutoSize = true
            };
            _chkLaunch = new CheckBox
            {
                Text = "Launch Asset Bridge after installation",
                Checked = true,
                Location = new Point(16, 132),
                ForeColor = Color.FromArgb(212, 212, 216),
                Font = new Font("Segoe UI", 9f),
                AutoSize = true
            };
            card.Controls.Add(_chkDesktop);
            card.Controls.Add(_chkStart);
            card.Controls.Add(_chkLaunch);

            _progress = new ModernProgressBar { Location = new Point(26, 304), Size = new Size(508, 10) };
            Controls.Add(_progress);

            _status = new Label
            {
                Text = "Ready to install.",
                ForeColor = Color.FromArgb(161, 161, 170),
                Font = new Font("Segoe UI", 9f),
                Location = new Point(26, 322),
                Size = new Size(430, 20)
            };
            Controls.Add(_status);

            _pctLabel = new Label
            {
                Text = "0%",
                ForeColor = Color.FromArgb(161, 161, 170),
                Font = new Font("Consolas", 9f),
                TextAlign = ContentAlignment.MiddleRight,
                Location = new Point(464, 322),
                Size = new Size(70, 20)
            };
            Controls.Add(_pctLabel);

            _btnInstall = new Button
            {
                Text = "Install Asset Bridge",
                Location = new Point(304, 354),
                Size = new Size(142, 34),
                BackColor = Color.FromArgb(244, 244, 245),
                ForeColor = Color.FromArgb(10, 11, 13),
                Font = new Font("Segoe UI", 9.5f, FontStyle.Bold),
                FlatStyle = FlatStyle.Flat
            };
            _btnInstall.FlatAppearance.BorderSize = 0;
            _btnInstall.Click += OnInstallClick;
            Controls.Add(_btnInstall);

            _btnCancel = new Button
            {
                Text = "Cancel",
                Location = new Point(454, 354),
                Size = new Size(80, 34),
                FlatStyle = FlatStyle.Flat,
                BackColor = Color.FromArgb(24, 26, 34),
                ForeColor = Color.FromArgb(212, 212, 216),
                Font = new Font("Segoe UI", 9f)
            };
            _btnCancel.FlatAppearance.BorderColor = Color.FromArgb(46, 50, 62);
            _btnCancel.Click += delegate { Close(); };
            Controls.Add(_btnCancel);
        }

        private void OnInstallClick(object sender, EventArgs e)
        {
            if (_finished)
            {
                if (_chkLaunch.Checked)
                {
                    try
                    {
                        string vbs = Path.Combine(_txtDir.Text.Trim(), "Asset Bridge.vbs");
                        if (File.Exists(vbs))
                            Process.Start("wscript.exe", "\"" + vbs + "\"");
                    }
                    catch { }
                }
                Close();
                return;
            }
            _btnInstall.Enabled = false;
            _btnCancel.Enabled = false;
            _status.ForeColor = Color.FromArgb(212, 212, 216);
            string dir = _txtDir.Text.Trim();
            bool desktop = _chkDesktop.Checked;
            bool start = _chkStart.Checked;
            bool launch = _chkLaunch.Checked;

            var t = new Thread(delegate()
            {
                try
                {
                    Installer.Run(dir, desktop, start, launch, false, false, delegate(int pct, string msg)
                    {
                        BeginInvoke((Action)delegate
                        {
                            _progress.Value = pct;
                            _pctLabel.Text = pct + "%";
                            _status.Text = msg;
                        });
                    });
                    BeginInvoke((Action)delegate
                    {
                        _finished = true;
                        _status.ForeColor = Color.FromArgb(110, 231, 183);
                        _status.Text = "Installed to " + dir;
                        _btnInstall.Text = "Done";
                        _btnInstall.Enabled = true;
                        _btnCancel.Enabled = true;
                        _btnCancel.Text = "Close";
                    });
                }
                catch (Exception ex)
                {
                    BeginInvoke((Action)delegate
                    {
                        _status.ForeColor = Color.FromArgb(248, 113, 113);
                        _status.Text = "Failed: " + ex.Message;
                        _btnInstall.Enabled = true;
                        _btnCancel.Enabled = true;
                    });
                }
            });
            t.IsBackground = true;
            t.Start();
        }
    }
}
'@
$setupCsPath = Join-Path $stage "Setup.cs"
Set-Content -Path $setupCsPath -Value $setupCs -Encoding UTF8

& $csc /nologo /target:winexe /optimize+ `
    "/win32icon:$(Join-Path $stage 'logo.ico')" `
    "/out:$outExe" `
    "/reference:System.Windows.Forms.dll" `
    "/reference:System.Drawing.dll" `
    "/reference:System.IO.Compression.dll" `
    "/reference:System.IO.Compression.FileSystem.dll" `
    "/reference:Microsoft.CSharp.dll" `
    "/resource:$(Join-Path $stage 'logo.ico'),logo.ico" `
    "/resource:$(Join-Path $stage 'asset_bridge.exe'),asset_bridge.exe" `
    "/resource:$(Join-Path $stage 'material-types.yaml'),material-types.yaml" `
    "/resource:$(Join-Path $stage 'launch.ps1'),launch.ps1" `
    "/resource:$(Join-Path $stage 'onnxruntime.dll'),onnxruntime.dll" `
    "/resource:$(Join-Path $stage 'onnxruntime_providers_shared.dll'),onnxruntime_providers_shared.dll" `
    "/resource:$(Join-Path $stage 'vision_model_quantized.onnx'),vision_model_quantized.onnx" `
    "/resource:$(Join-Path $stage 'gui_dist.zip'),gui_dist.zip" `
    "/resource:$(Join-Path $stage 'plugins.zip'),plugins.zip" `
    $setupCsPath

if ($LASTEXITCODE -ne 0 -or -not (Test-Path $outExe)) {
    throw "csc.exe failed to build $outExe"
}

$info = Get-Item $outExe
@{
    installerPath = $info.FullName
    sizeMB = [math]::Round($info.Length / 1MB, 2)
} | ConvertTo-Json
