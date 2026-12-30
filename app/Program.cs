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
            // Native AsymShell.dll passes all selected paths via --list-file in ONE process (zero security warnings, zero race).
            if (args.Length >= 4 && args[0] == "--quick-pack" && args[2] == "--list-file")
            {
                var batch = ReadAndDeleteListFile(args[3]);
                if (batch != null && batch.Count > 0) RunQuickPackStandalone(app, pal, args[1], batch);
                return 0;
            }
            if (args.Length >= 3 && args[0] == "--pack-dialog" && args[1] == "--list-file")
            {
                var batch = ReadAndDeleteListFile(args[2]);
                if (batch != null && batch.Count > 0) RunPackDialogStandalone(app, pal, batch);
                return 0;
            }
            if (args.Length >= 3 && args[0] == "--quick-pack")
            {
                var batch = CollectMultiSelectBatch("qp_" + args[1], args[2]);
                if (batch != null && batch.Count > 0) RunQuickPackStandalone(app, pal, args[1], batch);
                return 0;
            }
            if (args.Length >= 2 && args[0] == "--pack-dialog")
            {
                var batch = CollectMultiSelectBatch("pd", args[1]);
                if (batch != null && batch.Count > 0) RunPackDialogStandalone(app, pal, batch);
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

        private static List<string> ReadAndDeleteListFile(string listPath)
        {
            if (string.IsNullOrEmpty(listPath) || !File.Exists(listPath)) return null;
            try
            {
                var lines = File.ReadAllLines(listPath, System.Text.Encoding.UTF8)
                    .Select(x => x.Trim().TrimEnd('\\', '/'))
                    .Where(x => !string.IsNullOrEmpty(x) && (File.Exists(x) || Directory.Exists(x)))
                    .Distinct(StringComparer.OrdinalIgnoreCase)
                    .ToList();
                return lines;
            }
            catch { return null; }
            finally
            {
                try { File.Delete(listPath); } catch { }
            }
        }

        // Coalesces simultaneous Windows Explorer MultiSelectModel=Player invocations into ONE batch (fallback if AsymShell.dll absent)!
        private static List<string> CollectMultiSelectBatch(string actionKey, string firstPath)
        {
            string clean = (firstPath ?? "").Trim().TrimEnd('\\', '/');
            if (string.IsNullOrEmpty(clean)) return null;
            string dir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Asym");
            Directory.CreateDirectory(dir);
            string batchFile = Path.Combine(dir, "batch_" + actionKey + ".txt");
            string mtxName = @"Local\AsymShellBatch_" + actionKey;
            bool isLeader = false;

            using (var mtx = new Mutex(false, mtxName))
            {
                bool locked = false;
                try
                {
                    locked = mtx.WaitOne(2000);
                    if (!File.Exists(batchFile) || (DateTime.UtcNow - File.GetLastWriteTimeUtc(batchFile)).TotalMilliseconds > 1400)
                    {
                        File.WriteAllText(batchFile, clean + Environment.NewLine, System.Text.Encoding.UTF8);
                        isLeader = true;
                    }
                    else
                    {
                        File.AppendAllText(batchFile, clean + Environment.NewLine, System.Text.Encoding.UTF8);
                        return null; // Follower handed off to leader!
                    }
                }
                catch { return new List<string> { clean }; }
                finally { if (locked) try { mtx.ReleaseMutex(); } catch { } }
            }

            if (!isLeader) return null;

            // Wait briefly for sibling Explorer processes to append their selected paths (240ms quiet window, 900ms cap)
            var sw = Stopwatch.StartNew();
            DateTime lastMod = File.Exists(batchFile) ? File.GetLastWriteTimeUtc(batchFile) : DateTime.UtcNow;
            while (sw.ElapsedMilliseconds < 900)
            {
                Thread.Sleep(45);
                DateTime curMod = File.Exists(batchFile) ? File.GetLastWriteTimeUtc(batchFile) : lastMod;
                if (curMod > lastMod) lastMod = curMod;
                else if ((DateTime.UtcNow - lastMod).TotalMilliseconds >= 240) break;
            }

            using (var mtx = new Mutex(false, mtxName))
            {
                bool locked = false;
                try
                {
                    locked = mtx.WaitOne(2000);
                    var lines = File.Exists(batchFile)
                        ? File.ReadAllLines(batchFile, System.Text.Encoding.UTF8)
                            .Select(x => x.Trim())
                            .Where(x => !string.IsNullOrEmpty(x) && (File.Exists(x) || Directory.Exists(x)))
                            .Distinct(StringComparer.OrdinalIgnoreCase)
                            .ToList()
                        : new List<string> { clean };
                    try { if (File.Exists(batchFile)) File.Delete(batchFile); } catch { }
                    return lines.Count > 0 ? lines : new List<string> { clean };
                }
                catch { return new List<string> { clean }; }
                finally { if (locked) try { mtx.ReleaseMutex(); } catch { } }
            }
        }

        private static void RunQuickPackStandalone(Application app, AppPalette pal, string preset, List<string> sourcePaths)
        {
            string first = sourcePaths[0].TrimEnd('\\', '/');
            string dir = Path.GetDirectoryName(first) ?? Environment.GetFolderPath(Environment.SpecialFolder.Desktop);
            string name = sourcePaths.Count == 1
                ? (Directory.Exists(first) ? Path.GetFileName(first) : Path.GetFileNameWithoutExtension(first))
                : Path.GetFileName(dir.TrimEnd('\\', '/'));
            if (string.IsNullOrEmpty(name)) name = "Archive";
            string outArc = ArchiveBackend.MakeUniquePath(Path.Combine(dir, name + ".ayz"), false);
            string title = AppSettings.Lang == "en" ? ("Compressing (" + preset + ")") : ("Sıkıştırılıyor (" + preset + ")");
            string sub = sourcePaths.Count == 1
                ? (Path.GetFileName(first) + "  →  " + Path.GetFileName(outArc))
                : (string.Format(AppSettings.Lang == "en" ? "{0} items  →  {1}" : "{0} öğe  →  {1}", sourcePaths.Count, Path.GetFileName(outArc)));

            var qw = new QuickOperationWindow(pal, title, sub, async (report, ct) =>
            {
                await ArchiveBackend.PackArchiveAsync(outArc, sourcePaths, "AYZ", preset, "", 0, 0, p => report(Path.GetFileName(outArc), p), ct);
                AppSettings.AddRecent(outArc);
                return null;
            });
            app.Run(qw);
        }

        private static void RunPackDialogStandalone(Application app, AppPalette pal, List<string> sourcePaths)
        {
            string first = sourcePaths[0].TrimEnd('\\', '/');
            string dir = Path.GetDirectoryName(first) ?? Environment.GetFolderPath(Environment.SpecialFolder.Desktop);
            var dlg = new CreateArchiveDialog(pal, sourcePaths, dir);
            dlg.WindowStartupLocation = WindowStartupLocation.CenterScreen;
            if (dlg.ShowDialog() != true || dlg.Result == null) return;
            var req = dlg.Result;
            if (File.Exists(req.OutputPath))
            {
                string targetDir = Path.GetDirectoryName(req.OutputPath) ?? dir;
                string existingName = Path.GetFileName(req.OutputPath);
                string uniqueFull = ArchiveBackend.MakeUniquePath(req.OutputPath, false);
                var cd = new FileConflictDialog(pal, existingName, Path.GetFileName(uniqueFull), false) { WindowStartupLocation = WindowStartupLocation.CenterScreen };
                cd.ShowDialog();
                if (cd.Choice == ConflictAction.Cancel || cd.Choice == ConflictAction.Skip) return;
                if (cd.Choice == ConflictAction.Rename) req.OutputPath = uniqueFull;
            }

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
