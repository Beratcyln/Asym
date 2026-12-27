using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;

namespace AsymApp
{
    public static class Program
    {
        [STAThread]
        public static int Main(string[] args)
        {
            try { string pd = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Asym"); Directory.CreateDirectory(pd); System.Runtime.ProfileOptimization.SetProfileRoot(pd); System.Runtime.ProfileOptimization.StartProfile("asym-jit.prof"); } catch { }
            AppSettings.Load();

            // Silent CLI shell integration switches
            if (args.Contains("--install-shell"))
            {
                IEnumerable<string> chosen = null;
                int exIdx = Array.IndexOf(args, "--exts");
                if (exIdx >= 0 && exIdx + 1 < args.Length)
                    chosen = args[exIdx + 1].Split(new[] { ',', ';', ' ' }, StringSplitOptions.RemoveEmptyEntries);
                ShellIntegration.Install(Assembly.GetExecutingAssembly().Location, chosen);
                return 0;
            }
            if (args.Contains("--uninstall-shell") || args.Contains("--remove-shell"))
            {
                ShellIntegration.Uninstall();
                return 0;
            }

            // Optional theme/language/pane overrides
            for (int i = 0; i < args.Length - 1; i++)
            {
                if (args[i] == "--lang") AppSettings.Lang = args[i + 1] == "en" ? "en" : "tr";
                if (args[i] == "--theme") AppSettings.IsDark = args[i + 1] != "light";
            }
            if (args.Contains("--dual")) AppSettings.DualPane = true;
            if (args.Contains("--single")) AppSettings.DualPane = false;
            if (args.Contains("--clean-recent")) AppSettings.Recent.Clear();
            string initialDir = null;
            int dirIdx = Array.IndexOf(args, "--dir");
            if (dirIdx >= 0 && dirIdx + 1 < args.Length && Directory.Exists(args[dirIdx + 1]))
                initialDir = args[dirIdx + 1];

            var app = new Application();
            var pal = AppSettings.IsDark ? AppPalette.Dark() : AppPalette.Light();

            // ==================== WINRAR-STYLE MINI PROGRESS WINDOWS FOR RIGHT-CLICK ACTIONS ====================
            // Never opens the full main window when user runs quick pack / extract / test from Windows Explorer!
            if (args.Length >= 3 && args[0] == "--quick-pack")
            {
                RunQuickPackStandalone(app, pal, args[1], args[2]);
                return 0;
            }
            if (args.Length >= 2 && args[0] == "--pack-dialog")
            {
                RunPackDialogStandalone(app, pal, args[1]);
                return 0;
            }
            if (args.Length >= 2 && args[0] == "--quick-extract-here")
            {
                RunQuickExtractStandalone(app, pal, args[1], false, false);
                return 0;
            }
            if (args.Length >= 2 && args[0] == "--quick-extract-folder")
            {
                RunQuickExtractStandalone(app, pal, args[1], true, true);
                return 0;
            }
            if (args.Length >= 2 && args[0] == "--extract-dialog")
            {
                RunExtractDialogStandalone(app, pal, args[1]);
                return 0;
            }
            if (args.Length >= 2 && args[0] == "--quick-test")
            {
                RunQuickTestStandalone(app, pal, args[1]);
                return 0;
            }

            // ==================== FULL ARCHIVE MANAGER WINDOW ====================
            string initialArchive = null;
            int openArgIdx = Array.IndexOf(args, "--open");
            if (openArgIdx >= 0 && openArgIdx + 1 < args.Length && File.Exists(args[openArgIdx + 1]))
                initialArchive = args[openArgIdx + 1];
            else if (args.Length >= 1 && !args[0].StartsWith("--") && File.Exists(args[0]) && ArchiveBackend.IsSupportedArchive(args[0]))
                initialArchive = args[0];

            var win = new MainWindow(initialArchive, initialDir);
            win.Loaded += async (s, e) =>
            {
                try
                {
                    int ssIdx = Array.IndexOf(args, "--screenshot");
                    if (ssIdx >= 0 && ssIdx + 1 < args.Length)
                    {
                        string outPng = args[ssIdx + 1];
                        if (!string.IsNullOrEmpty(initialArchive) && !win.InitialArchivePreloaded)
                        {
                            await win.OpenArchiveAsync(initialArchive);
                            await Task.Delay(250);
                        }
                        else await Task.Delay(120);
                        win.CapturePng(outPng);
                        win.Close();
                        return;
                    }
                    if (!string.IsNullOrEmpty(initialArchive) && !win.InitialArchivePreloaded)
                        await win.OpenArchiveAsync(initialArchive);
                }
                catch (Exception ex)
                {
                    MessageBox.Show(win, ex.Message, "Asym Archiver", MessageBoxButton.OK, MessageBoxImage.Error);
                }
            };

            app.Run(win);
            return 0;
        }

        private static void RunQuickPackStandalone(Application app, AppPalette pal, string preset, string sourcePath)
        {
            string clean = sourcePath.TrimEnd('\\', '/');
            string dir = Path.GetDirectoryName(clean) ?? Environment.GetFolderPath(Environment.SpecialFolder.Desktop);
            string name = Directory.Exists(clean) ? Path.GetFileName(clean) : Path.GetFileNameWithoutExtension(clean);
            string outArc = ArchiveBackend.MakeUniquePath(Path.Combine(dir, name + ".ayz"), false);
            string title = AppSettings.Lang == "en" ? ("Compressing (" + preset + ")") : ("Sıkıştırılıyor (" + preset + ")");

            var qw = new QuickOperationWindow(pal, title, Path.GetFileName(clean) + "  →  " + Path.GetFileName(outArc), async (report, ct) =>
            {
                await ArchiveBackend.PackArchiveAsync(outArc, new List<string> { clean }, "AYZ", preset, "", 0, 0, p => report(Path.GetFileName(outArc), p), ct);
                AppSettings.AddRecent(outArc);
                return null; // closes cleanly — archive sits right there in Explorer!
            });
            app.Run(qw);
        }

        private static void RunPackDialogStandalone(Application app, AppPalette pal, string sourcePath)
        {
            string clean = sourcePath.TrimEnd('\\', '/');
            string dir = Path.GetDirectoryName(clean) ?? Environment.GetFolderPath(Environment.SpecialFolder.Desktop);
            var dlg = new CreateArchiveDialog(pal, new List<string> { clean }, dir);
            dlg.WindowStartupLocation = WindowStartupLocation.CenterScreen;
            if (dlg.ShowDialog() != true || dlg.Result == null) return;
            var req = dlg.Result;

            string title = AppSettings.Lang == "en" ? "Creating Archive" : "Arşiv Oluşturuluyor";
            var qw = new QuickOperationWindow(pal, title, Path.GetFileName(req.OutputPath), async (report, ct) =>
            {
                string finalArc = req.OutputPath;
                if (req.CreateSfx && req.Format == "AYZ")
                {
                    string tmpAyz = Path.Combine(Path.GetTempPath(), "asym-sfx-src-" + Guid.NewGuid().ToString("N") + ".ayz");
                    try
                    {
                        await ArchiveBackend.PackArchiveAsync(tmpAyz, req.Sources, "AYZ", req.Preset, req.Password, req.Threads, 0, p => report(Path.GetFileName(req.OutputPath), p), ct, req.RecoveryPct);
                        if (req.VerifyAfter)
                            await ArchiveBackend.TestArchiveAsync(tmpAyz, req.Password, req.Threads, p => report("SHA-256: " + Path.GetFileName(req.OutputPath), p), ct);
                        await Task.Run(() => ArchiveBackend.BuildSfxExecutable(req.OutputPath, tmpAyz, !string.IsNullOrEmpty(req.Password)), ct);
                    }
                    finally { try { if (File.Exists(tmpAyz)) File.Delete(tmpAyz); } catch { } }
                }
                else
                {
                    await ArchiveBackend.PackArchiveAsync(req.OutputPath, req.Sources, req.Format, req.Preset, req.Password, req.Threads, 0, p => report(Path.GetFileName(req.OutputPath), p), ct, req.RecoveryPct);
                    if (req.SplitBytes > 0)
                    {
                        var parts = ArchiveBackend.SplitFileIntoVolumes(req.OutputPath, req.SplitBytes);
                        if (parts.Count > 0) finalArc = parts[0];
                    }
                    if (req.VerifyAfter)
                        await ArchiveBackend.TestArchiveAsync(finalArc, req.Password, req.Threads, p => report("SHA-256: " + Path.GetFileName(finalArc), p), ct);
                }
                if (req.DeleteSourcesAfter)
                    ArchiveBackend.SendToRecycleBin(req.Sources);
                AppSettings.AddRecent(finalArc);
                if (req.ShutdownAfter)
                    Application.Current.Dispatcher.BeginInvoke(new Action(() => ShutdownCountdownDialog.TriggerWithCountdown(pal, null)));
                return null;
            });
            app.Run(qw);
        }

        private static string PromptPasswordIfEncrypted(AppPalette pal, string archivePath)
        {
            string fmt = ArchiveBackend.DetectFormat(archivePath);
            if (fmt == "AYZ" || fmt == "ASYC")
            {
                var fast = ArchiveBackend.TryListAsymFast(archivePath, new FileInfo(archivePath).Length);
                if (fast != null && fast.IsEncrypted)
                {
                    var pd = new PasswordDialog(pal, archivePath, false) { WindowStartupLocation = WindowStartupLocation.CenterScreen };
                    if (pd.ShowDialog() != true) return null;
                    return pd.Password;
                }
            }
            return "";
        }

        private static void RunQuickExtractStandalone(Application app, AppPalette pal, string archivePath, bool intoSubfolder, bool openFolderAfter)
        {
            if (!File.Exists(archivePath)) return;
            string pw = PromptPasswordIfEncrypted(pal, archivePath);
            if (pw == null) return;

            string dir = Path.GetDirectoryName(archivePath) ?? Environment.GetFolderPath(Environment.SpecialFolder.Desktop);
            string stem = Path.GetFileNameWithoutExtension(archivePath);
            if (stem.EndsWith(".ayz", StringComparison.OrdinalIgnoreCase) || stem.EndsWith(".asyc", StringComparison.OrdinalIgnoreCase))
                stem = Path.GetFileNameWithoutExtension(stem);
            string target = intoSubfolder ? ArchiveBackend.MakeUniquePath(Path.Combine(dir, stem), true) : dir;
            string title = AppSettings.Lang == "en" ? "Extracting Archive" : "Arşiv Çıkartılıyor";

            var qw = new QuickOperationWindow(pal, title, Path.GetFileName(archivePath) + "  →  " + target, async (report, ct) =>
            {
                await ArchiveBackend.UnpackArchiveAsync(archivePath, target, pw, 0, p => report(Path.GetFileName(archivePath), p), ct);
                if (openFolderAfter && Directory.Exists(target))
                    try { Process.Start(new ProcessStartInfo("explorer.exe", "\"" + target + "\"") { UseShellExecute = true }); } catch { }
                return null;
            });
            app.Run(qw);
        }

        private static void RunExtractDialogStandalone(Application app, AppPalette pal, string archivePath)
        {
            if (!File.Exists(archivePath)) return;
            string dir = Path.GetDirectoryName(archivePath) ?? Environment.GetFolderPath(Environment.SpecialFolder.Desktop);
            var dlg = new ExtractDialog(pal, archivePath, dir);
            dlg.WindowStartupLocation = WindowStartupLocation.CenterScreen;
            if (dlg.ShowDialog() != true || dlg.Result == null) return;
            var opt = dlg.Result;

            string pw = PromptPasswordIfEncrypted(pal, archivePath);
            if (pw == null) return;

            string stem = Path.GetFileNameWithoutExtension(archivePath);
            if (stem.EndsWith(".ayz", StringComparison.OrdinalIgnoreCase) || stem.EndsWith(".asyc", StringComparison.OrdinalIgnoreCase))
                stem = Path.GetFileNameWithoutExtension(stem);
            string target = opt.IntoSubfolder ? ArchiveBackend.MakeUniquePath(Path.Combine(opt.DestFolder, stem), true) : opt.DestFolder;
            string title = AppSettings.Lang == "en" ? "Extracting Archive" : "Arşiv Çıkartılıyor";

            var qw = new QuickOperationWindow(pal, title, Path.GetFileName(archivePath) + "  →  " + target, async (report, ct) =>
            {
                await ArchiveBackend.UnpackArchiveAsync(archivePath, target, pw, 0, p => report(Path.GetFileName(archivePath), p), ct);
                if (opt.OpenFolderAfter && Directory.Exists(target))
                    try { Process.Start(new ProcessStartInfo("explorer.exe", "\"" + target + "\"") { UseShellExecute = true }); } catch { }
                if (opt.ShutdownAfter)
                    Application.Current.Dispatcher.BeginInvoke(new Action(() => ShutdownCountdownDialog.TriggerWithCountdown(pal, null)));
                return null;
            });
            app.Run(qw);
        }

        private static void RunQuickTestStandalone(Application app, AppPalette pal, string archivePath)
        {
            if (!File.Exists(archivePath)) return;
            string pw = PromptPasswordIfEncrypted(pal, archivePath);
            if (pw == null) return;
            string title = AppSettings.Lang == "en" ? "Testing Integrity (SHA-256)" : "Bütünlük Doğrulanıyor (SHA-256)";

            var qw = new QuickOperationWindow(pal, title, Path.GetFileName(archivePath), async (report, ct) =>
            {
                double sec = await ArchiveBackend.TestArchiveAsync(archivePath, pw, 0, p => report(Path.GetFileName(archivePath), p), ct);
                return string.Format("{0}\n\nArşiv: {1}\nSüre: {2:0.00} sn", L.T("test_ok"), Path.GetFileName(archivePath), sec);
            });
            app.Run(qw);
        }
    }
}
