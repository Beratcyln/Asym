using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using Microsoft.Win32;

namespace AsymSetup
{
    public static class Program
    {
        [STAThread]
        public static void Main(string[] args)
        {
            bool uninstall = false;
            bool silent = false;
            string customDir = null;
            for (int i = 0; i < args.Length; i++)
            {
                string a = args[i].ToLowerInvariant();
                if (a == "--uninstall" || a == "/uninstall") uninstall = true;
                else if (a == "--silent" || a == "/s") silent = true;
                else if (a == "--dir" && i + 1 < args.Length) customDir = args[++i];
            }

            if (uninstall)
            {
                RunUninstall(silent);
                return;
            }
            if (silent)
            {
                string dir = string.IsNullOrEmpty(customDir) ? SetupCore.DefaultInstallDir() : customDir;
                SetupCore.InstallPayload(dir, false, false, false, null, false, null);
                return;
            }

            var app = new Application();
            app.Run(new InstallerWindow());
        }

        private static void RunUninstall(bool silent)
        {
            bool isTr = SetupCore.IsTurkish();
            if (!silent)
            {
                string msg = isTr
                    ? "Asym bilgisayarınızdan kaldırılsın mı?\n(Kısayollar, sağ tık menüsü ve uygulama dosyaları temizlenecek.)"
                    : "Uninstall Asym from your computer?\n(Shortcuts, context menu integration, and application files will be removed.)";
                var r = MessageBox.Show(msg, isTr ? "Asym Kaldırma" : "Uninstall Asym", MessageBoxButton.YesNo, MessageBoxImage.Question);
                if (r != MessageBoxResult.Yes) return;
            }

            try
            {
                string installDir = SetupCore.ReadInstallDirFromRegistry() ?? SetupCore.DefaultInstallDir();
                SetupCore.StopRunningAsym();

                string exe = Path.Combine(installDir, "Asym.exe");
                if (File.Exists(exe))
                {
                    try
                    {
                        var p = Process.Start(new ProcessStartInfo(exe, "--uninstall-shell") { UseShellExecute = false, CreateNoWindow = true });
                        if (p != null) p.WaitForExit(5000);
                    }
                    catch { }
                }

                string desktopLnk = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), "Asym.lnk");
                if (File.Exists(desktopLnk)) try { File.Delete(desktopLnk); } catch { }
                string startMenuDir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Programs), "Asym");
                if (Directory.Exists(startMenuDir)) try { Directory.Delete(startMenuDir, true); } catch { }

                try { Registry.CurrentUser.DeleteSubKeyTree(@"Software\Microsoft\Windows\CurrentVersion\Uninstall\Asym", false); } catch { }

                if (Directory.Exists(installDir))
                {
                    Process.Start(new ProcessStartInfo
                    {
                        FileName = "cmd.exe",
                        Arguments = "/c timeout /t 2 /nobreak >nul & rmdir /s /q \"" + installDir + "\"",
                        WindowStyle = ProcessWindowStyle.Hidden,
                        CreateNoWindow = true
                    });
                }

                if (!silent)
                    MessageBox.Show(isTr ? "Asym başarıyla kaldırıldı." : "Asym was uninstalled successfully.", "Asym", MessageBoxButton.OK, MessageBoxImage.Information);
            }
            catch (Exception ex)
            {
                if (!silent) MessageBox.Show((isTr ? "Kaldırma hatası: " : "Uninstall error: ") + ex.Message, "Asym", MessageBoxButton.OK, MessageBoxImage.Error);
            }
        }
    }

    public static class SetupCore
    {
        [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
        private static extern bool MoveFileEx(string lpExistingFileName, string lpNewFileName, int dwFlags);
        private const int MOVEFILE_DELAY_UNTIL_REBOOT = 0x4;

        public static readonly string[] AllExtensions = new[]
        {
            ".ayz", ".zip", ".rar", ".7z", ".tar", ".gz", ".tgz",
            ".xz", ".bz2", ".cab", ".iso", ".jar", ".asyc"
        };

        public static bool IsTurkish()
        {
            try { return string.Equals(CultureInfo.CurrentUICulture.TwoLetterISOLanguageName, "tr", StringComparison.OrdinalIgnoreCase); }
            catch { return false; }
        }

        public static bool IsSystemDark()
        {
            try
            {
                using (var k = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"))
                {
                    if (k != null)
                    {
                        object v = k.GetValue("AppsUseLightTheme");
                        if (v is int) return ((int)v) == 0;
                    }
                }
            }
            catch { }
            return true;
        }

        public static string DefaultInstallDir()
        {
            return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Programs", "Asym");
        }

        public static string ReadInstallDirFromRegistry()
        {
            try
            {
                using (var k = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Uninstall\Asym"))
                {
                    if (k != null) return k.GetValue("InstallLocation") as string;
                }
            }
            catch { }
            return null;
        }

        public static void StopRunningAsym()
        {
            try
            {
                foreach (var p in Process.GetProcessesByName("Asym"))
                {
                    try { p.Kill(); p.WaitForExit(2000); } catch { }
                }
            }
            catch { }
        }

        public static void InstallPayload(
            string installDir, bool desktopShortcut, bool startMenuShortcut,
            bool installShell, List<string> selectedExts, bool registerUninstall, Action<string, double> onProgress)
        {
            bool tr = IsTurkish();
            if (onProgress != null) onProgress(tr ? "Çalışan Asym kapatılıyor..." : "Closing running Asym...", 8);
            StopRunningAsym();

            Directory.CreateDirectory(installDir);
            // Clean up any previously renamed locked DLLs from prior upgrades
            try
            {
                foreach (var oldf in Directory.GetFiles(installDir, "*.old_*"))
                    try { File.Delete(oldf); } catch { }
            }
            catch { }

            if (onProgress != null) onProgress(tr ? "Dosyalar çıkartılıyor..." : "Extracting files...", 25);

            var asm = Assembly.GetExecutingAssembly();
            using (var resStream = asm.GetManifestResourceStream("AsymPayload.zip"))
            {
                if (resStream == null) throw new Exception(tr ? "Gömülü kurulum paketi bulunamadı." : "Embedded payload not found.");
                using (var za = new ZipArchive(resStream, ZipArchiveMode.Read))
                {
                    int total = Math.Max(1, za.Entries.Count);
                    int idx = 0;
                    foreach (var entry in za.Entries)
                    {
                        idx++;
                        string clean = entry.FullName.Replace('/', Path.DirectorySeparatorChar).TrimStart(Path.DirectorySeparatorChar);
                        if (string.IsNullOrEmpty(clean)) continue;
                        string dest = Path.GetFullPath(Path.Combine(installDir, clean));
                        if (entry.FullName.EndsWith("/") || entry.FullName.EndsWith("\\"))
                        {
                            Directory.CreateDirectory(dest);
                        }
                        else
                        {
                            Directory.CreateDirectory(Path.GetDirectoryName(dest));
                            try
                            {
                                entry.ExtractToFile(dest, true);
                            }
                            catch (Exception)
                            {
                                if (!File.Exists(dest)) throw;
                                // Handle DLL loaded in explorer.exe (e.g. AsymShell.dll) cleanly without restarting Explorer
                                string moved = dest + ".old_" + DateTime.UtcNow.Ticks;
                                File.Move(dest, moved);
                                try { MoveFileEx(moved, null, MOVEFILE_DELAY_UNTIL_REBOOT); } catch { }
                                entry.ExtractToFile(dest, true);
                            }
                        }
                        if (onProgress != null)
                            onProgress((tr ? "Kopyalanıyor: " : "Copying: ") + entry.Name, 25.0 + (idx * 50.0 / total));
                    }
                }
            }

            string uninstExe = Path.Combine(installDir, "Asym-Uninstall.exe");
            try
            {
                string selfExe = Assembly.GetExecutingAssembly().Location;
                if (!string.Equals(Path.GetFullPath(selfExe), Path.GetFullPath(uninstExe), StringComparison.OrdinalIgnoreCase))
                    File.Copy(selfExe, uninstExe, true);
            }
            catch { }

            string appExe = Path.Combine(installDir, "Asym.exe");

            if (desktopShortcut && File.Exists(appExe))
            {
                if (onProgress != null) onProgress(tr ? "Masaüstü kısayolu oluşturuluyor..." : "Creating Desktop shortcut...", 80);
                CreateShortcut(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), "Asym.lnk"), appExe, installDir, "Asym Archiver");
            }

            if (startMenuShortcut && File.Exists(appExe))
            {
                if (onProgress != null) onProgress(tr ? "Başlat Menüsü kısayolu oluşturuluyor..." : "Creating Start Menu shortcuts...", 85);
                string smDir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Programs), "Asym");
                Directory.CreateDirectory(smDir);
                CreateShortcut(Path.Combine(smDir, "Asym.lnk"), appExe, installDir, "Asym Archiver");
                if (File.Exists(uninstExe))
                    CreateShortcut(Path.Combine(smDir, tr ? "Asym'i Kaldır.lnk" : "Uninstall Asym.lnk"), uninstExe, installDir, tr ? "Asym'i Kaldır" : "Uninstall Asym", "--uninstall");
            }

            if (installShell && File.Exists(appExe))
            {
                if (onProgress != null) onProgress(tr ? "Seçili arşiv uzantıları ve sağ tık menüsü kuruluyor..." : "Registering selected extensions & context menu...", 92);
                try
                {
                    string extArg = (selectedExts != null && selectedExts.Count > 0)
                        ? (" --exts \"" + string.Join(",", selectedExts) + "\"")
                        : "";
                    var p = Process.Start(new ProcessStartInfo(appExe, "--install-shell" + extArg) { UseShellExecute = false, CreateNoWindow = true });
                    if (p != null) p.WaitForExit(6000);
                }
                catch { }
            }

            if (registerUninstall)
            {
                if (onProgress != null) onProgress(tr ? "Program Ekle/Kaldır kaydı yazılıyor..." : "Registering uninstaller...", 97);
                long totalBytes = 0;
                try
                {
                    foreach (var fp in Directory.GetFiles(installDir, "*", SearchOption.AllDirectories))
                        try { totalBytes += new FileInfo(fp).Length; } catch { }
                }
                catch { }
                int estKb = (int)Math.Max(1L, (totalBytes + 1023L) / 1024L);
                using (var k = Registry.CurrentUser.CreateSubKey(@"Software\Microsoft\Windows\CurrentVersion\Uninstall\Asym"))
                {
                    k.SetValue("DisplayName", "Asym Archiver (v1.0.0)");
                    k.SetValue("DisplayVersion", "1.0.0");
                    k.SetValue("Publisher", "Asym Project");
                    k.SetValue("DisplayIcon", appExe + ",0");
                    k.SetValue("InstallLocation", installDir);
                    k.SetValue("InstallDate", DateTime.Now.ToString("yyyyMMdd"));
                    k.SetValue("EstimatedSize", estKb, RegistryValueKind.DWord);
                    k.SetValue("UninstallString", "\"" + uninstExe + "\" --uninstall");
                    k.SetValue("NoModify", 1, RegistryValueKind.DWord);
                    k.SetValue("NoRepair", 1, RegistryValueKind.DWord);
                }
            }

            if (onProgress != null) onProgress(tr ? "Kurulum tamamlandı!" : "Installation complete!", 100);
        }

        private static void CreateShortcut(string lnkPath, string targetExe, string workDir, string desc, string args = "")
        {
            try
            {
                Type t = Type.GetTypeFromProgID("WScript.Shell");
                object shell = Activator.CreateInstance(t);
                object sc = t.InvokeMember("CreateShortcut", BindingFlags.InvokeMethod, null, shell, new object[] { lnkPath });
                Type st = sc.GetType();
                st.InvokeMember("TargetPath", BindingFlags.SetProperty, null, sc, new object[] { targetExe });
                st.InvokeMember("WorkingDirectory", BindingFlags.SetProperty, null, sc, new object[] { workDir });
                st.InvokeMember("Description", BindingFlags.SetProperty, null, sc, new object[] { desc });
                st.InvokeMember("IconLocation", BindingFlags.SetProperty, null, sc, new object[] { targetExe + ",0" });
                if (!string.IsNullOrEmpty(args))
                    st.InvokeMember("Arguments", BindingFlags.SetProperty, null, sc, new object[] { args });
                st.InvokeMember("Save", BindingFlags.InvokeMethod, null, sc, null);
            }
            catch { }
        }
    }

    public class InstallerWindow : Window
    {
        [DllImport("dwmapi.dll")]
        private static extern int DwmSetWindowAttribute(IntPtr hwnd, int attr, ref int attrValue, int attrSize);

        private readonly bool _dark;
        private readonly bool _tr;
        private TextBox _dirBox;
        private CheckBox _cbDesk;
        private CheckBox _cbStart;
        private CheckBox _cbShell;
        private CheckBox _cbLaunch;
        private readonly Dictionary<string, CheckBox> _extBoxes = new Dictionary<string, CheckBox>();
        private TextBlock _statusTxt;
        private Border _progFill;
        private Button _installBtn;
        private Button _closeBtn;

        private static SolidColorBrush B(string hex)
        {
            var b = (SolidColorBrush)new BrushConverter().ConvertFromString(hex);
            b.Freeze();
            return b;
        }

        private string T(string tr, string en) { return _tr ? tr : en; }

        public InstallerWindow()
        {
            _dark = SetupCore.IsSystemDark();
            _tr = SetupCore.IsTurkish();

            var bg = B(_dark ? "#191919" : "#F3F3F3");
            var cardBg = B(_dark ? "#222222" : "#FFFFFF");
            var bdCol = B(_dark ? "#333333" : "#DCDCDC");
            var fg = B(_dark ? "#EFEFEF" : "#1A1A1A");
            var sub = B(_dark ? "#A6A6A6" : "#555555");
            var inputBg = B(_dark ? "#141414" : "#FFFFFF");
            var accent = B(_dark ? "#4CC2FF" : "#0067C0");

            Title = T("Asym Archiver Kurulum Sihirbazı", "Asym Archiver Setup Wizard");
            Width = 560;
            Height = 595;
            ResizeMode = ResizeMode.NoResize;
            WindowStartupLocation = WindowStartupLocation.CenterScreen;
            Background = bg;
            Foreground = fg;
            FontFamily = new FontFamily("Segoe UI");

            Loaded += (s, e) =>
            {
                try
                {
                    int v = _dark ? 1 : 0;
                    var h = new WindowInteropHelper(this).Handle;
                    DwmSetWindowAttribute(h, 20, ref v, sizeof(int));
                }
                catch { }
            };

            var root = new Grid { Margin = new Thickness(24, 18, 24, 18) };
            root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
            root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });

            // Header
            var hdr = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 0, 0, 14) };
            try
            {
                var asm = Assembly.GetExecutingAssembly();
                using (var ic = asm.GetManifestResourceStream("AsymIcon.png"))
                {
                    if (ic != null)
                    {
                        var bi = new BitmapImage();
                        bi.BeginInit();
                        bi.CacheOption = BitmapCacheOption.OnLoad;
                        bi.StreamSource = ic;
                        bi.EndInit();
                        bi.Freeze();
                        hdr.Children.Add(new Image { Source = bi, Width = 50, Height = 50, Margin = new Thickness(0, 0, 14, 0) });
                    }
                }
            }
            catch { }

            var titleSp = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
            titleSp.Children.Add(new TextBlock { Text = T("Asym Arşivleyici Kurulumu", "Asym Archiver Setup"), FontSize = 19, FontWeight = FontWeights.SemiBold, Foreground = fg });
            titleSp.Children.Add(new TextBlock { Text = T("v1.0.0  ·  Yönetici izni gerektirmez  ·  %100 kayıpsız", "v1.0.0  ·  No admin required  ·  100% lossless"), FontSize = 12, Foreground = sub, Margin = new Thickness(0, 2, 0, 0) });
            hdr.Children.Add(titleSp);
            root.Children.Add(hdr);

            // Body
            var body = new StackPanel();
            body.Children.Add(new TextBlock { Text = T("Kurulum Klasörü", "Install Folder"), FontSize = 12, Foreground = sub, Margin = new Thickness(0, 0, 0, 4) });

            var dirRow = new DockPanel { Margin = new Thickness(0, 0, 0, 12) };
            var browseBtn = MakeBtn(T("Gözat...", "Browse..."), false, 84);
            browseBtn.Margin = new Thickness(8, 0, 0, 0);
            browseBtn.Click += (s, e) =>
            {
                var fbd = new System.Windows.Forms.FolderBrowserDialog { SelectedPath = _dirBox.Text };
                if (fbd.ShowDialog() == System.Windows.Forms.DialogResult.OK) _dirBox.Text = fbd.SelectedPath;
            };
            DockPanel.SetDock(browseBtn, Dock.Right);
            dirRow.Children.Add(browseBtn);

            _dirBox = new TextBox
            {
                Text = SetupCore.DefaultInstallDir(),
                Height = 30,
                Padding = new Thickness(8, 5, 8, 4),
                Background = inputBg,
                Foreground = fg,
                CaretBrush = accent,
                BorderBrush = bdCol,
                BorderThickness = new Thickness(1),
                FontSize = 12
            };
            dirRow.Children.Add(_dirBox);
            body.Children.Add(dirRow);

            // WinRAR-style Archive Extensions Picker (ALL checked by default!)
            var extHdr = new DockPanel { Margin = new Thickness(0, 0, 0, 5) };
            var btnOnlyAyz = MakeSmallLink(T("Yalnız .ayz", "Only .ayz"), accent, () =>
            {
                foreach (var kv in _extBoxes) kv.Value.IsChecked = (kv.Key == ".ayz" || kv.Key == ".asyc");
            });
            var btnAllExt = MakeSmallLink(T("Tümünü Seç", "Select All"), accent, () =>
            {
                foreach (var kv in _extBoxes) kv.Value.IsChecked = true;
            });
            var linkSp = new StackPanel { Orientation = Orientation.Horizontal };
            linkSp.Children.Add(btnAllExt);
            linkSp.Children.Add(new TextBlock { Text = "  ·  ", Foreground = sub, FontSize = 11.5 });
            linkSp.Children.Add(btnOnlyAyz);
            DockPanel.SetDock(linkSp, Dock.Right);
            extHdr.Children.Add(linkSp);
            extHdr.Children.Add(new TextBlock { Text = T("Asym ile İlişkilendirilecek Arşiv Türleri (istemezseniz işaretini kaldırın)", "Associate Asym With Archive Types (uncheck any you don't want)"), FontSize = 12, FontWeight = FontWeights.SemiBold, Foreground = fg });
            body.Children.Add(extHdr);

            var extCard = new Border { Background = cardBg, BorderBrush = bdCol, BorderThickness = new Thickness(1), CornerRadius = new CornerRadius(6), Padding = new Thickness(12, 8, 12, 8), Margin = new Thickness(0, 0, 0, 12) };
            var extGrid = new UniformGrid { Columns = 5 };
            foreach (var ext in SetupCore.AllExtensions)
            {
                var cb = new CheckBox
                {
                    Content = ext.TrimStart('.').ToUpperInvariant(),
                    IsChecked = true, // ALL checked by default like WinRAR!
                    Foreground = fg,
                    FontSize = 12,
                    Margin = new Thickness(2, 4, 6, 4)
                };
                _extBoxes[ext] = cb;
                extGrid.Children.Add(cb);
            }
            extCard.Child = extGrid;
            body.Children.Add(extCard);

            // Integration & Shortcut options
            var card = new Border { Background = cardBg, BorderBrush = bdCol, BorderThickness = new Thickness(1), CornerRadius = new CornerRadius(6), Padding = new Thickness(12, 9, 12, 9) };
            var optSp = new StackPanel();
            _cbShell = MakeCb(T("Windows sağ tık menüsü & seçili uzantı simgelerini kur", "Install Windows right-click menu & selected file icons"), true, fg);
            _cbDesk = MakeCb(T("Masaüstüne Asym kısayolu oluştur", "Create Asym shortcut on Desktop"), true, fg);
            _cbStart = MakeCb(T("Başlat Menüsüne ve Program Ekle/Kaldır'a ekle", "Add to Start Menu and Add/Remove Programs"), true, fg);
            _cbLaunch = MakeCb(T("Kurulum tamamlanınca Asym'i aç", "Launch Asym when installation finishes"), true, fg);
            optSp.Children.Add(_cbShell);
            optSp.Children.Add(_cbDesk);
            optSp.Children.Add(_cbStart);
            optSp.Children.Add(_cbLaunch);
            card.Child = optSp;
            body.Children.Add(card);

            _statusTxt = new TextBlock { Text = T("Kuruluma hazır. (~3.5 MB disk alanı gerekir)", "Ready to install. (~3.5 MB disk space required)"), FontSize = 12, Foreground = sub, Margin = new Thickness(0, 12, 0, 6) };
            body.Children.Add(_statusTxt);

            var track = new Border { Height = 8, CornerRadius = new CornerRadius(4), Background = B(_dark ? "#2D2D2D" : "#DFDFDF") };
            _progFill = new Border { Height = 8, Width = 0, CornerRadius = new CornerRadius(4), Background = accent, HorizontalAlignment = HorizontalAlignment.Left };
            track.Child = _progFill;
            body.Children.Add(track);

            Grid.SetRow(body, 1);
            root.Children.Add(body);

            // Footer buttons
            var foot = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 14, 0, 0) };
            _closeBtn = MakeBtn(T("Vazgeç", "Cancel"), false, 95);
            _closeBtn.Margin = new Thickness(0, 0, 10, 0);
            _closeBtn.Click += (s, e) => Close();

            _installBtn = MakeBtn(T("Kur", "Install"), true, 125);
            _installBtn.Click += async (s, e) => await StartInstallAsync();

            foot.Children.Add(_closeBtn);
            foot.Children.Add(_installBtn);
            Grid.SetRow(foot, 2);
            root.Children.Add(foot);

            Content = root;
        }

        private Button MakeSmallLink(string text, Brush fg, Action onClick)
        {
            var b = new Button
            {
                Content = text,
                Foreground = fg,
                Background = Brushes.Transparent,
                BorderThickness = new Thickness(0),
                FontSize = 11.5,
                Cursor = System.Windows.Input.Cursors.Hand,
                Padding = new Thickness(0)
            };
            b.Click += (s, e) => onClick();
            return b;
        }

        private CheckBox MakeCb(string text, bool isChecked, Brush fg)
        {
            return new CheckBox
            {
                Content = text,
                IsChecked = isChecked,
                Foreground = fg,
                FontSize = 12,
                Margin = new Thickness(0, 3, 0, 3)
            };
        }

        private Button MakeBtn(string text, bool primary, double width)
        {
            var normalBg = primary ? B("#0078D4") : B(_dark ? "#2B2B2B" : "#E8E8E8");
            var hoverBg = primary ? B("#188BE2") : B(_dark ? "#383838" : "#DCDCDC");
            var fg = primary ? B("#FFFFFF") : B(_dark ? "#FFFFFF" : "#1A1A1A");
            var btn = new Button
            {
                Content = text,
                Width = width,
                Height = 31,
                Background = normalBg,
                Foreground = fg,
                BorderBrush = primary ? B("#1A88E0") : B(_dark ? "#404040" : "#CCCCCC"),
                BorderThickness = new Thickness(1),
                FontSize = 12.5,
                FontWeight = primary ? FontWeights.SemiBold : FontWeights.Normal,
                Cursor = System.Windows.Input.Cursors.Hand
            };
            var tpl = new ControlTemplate(typeof(Button));
            var bd = new FrameworkElementFactory(typeof(Border));
            bd.Name = "bd";
            bd.SetValue(Border.CornerRadiusProperty, new CornerRadius(4));
            bd.SetValue(Border.BackgroundProperty, new TemplateBindingExtension(Button.BackgroundProperty));
            bd.SetValue(Border.BorderBrushProperty, new TemplateBindingExtension(Button.BorderBrushProperty));
            bd.SetValue(Border.BorderThicknessProperty, new TemplateBindingExtension(Button.BorderThicknessProperty));
            var cp = new FrameworkElementFactory(typeof(ContentPresenter));
            cp.SetValue(ContentPresenter.HorizontalAlignmentProperty, HorizontalAlignment.Center);
            cp.SetValue(ContentPresenter.VerticalAlignmentProperty, VerticalAlignment.Center);
            bd.AppendChild(cp);
            tpl.VisualTree = bd;
            var hov = new Trigger { Property = UIElement.IsMouseOverProperty, Value = true };
            hov.Setters.Add(new Setter(Border.BackgroundProperty, hoverBg, "bd"));
            tpl.Triggers.Add(hov);
            btn.Template = tpl;
            return btn;
        }

        private async Task StartInstallAsync()
        {
            string dir = _dirBox.Text.Trim();
            if (string.IsNullOrEmpty(dir)) return;
            bool desk = _cbDesk.IsChecked == true;
            bool start = _cbStart.IsChecked == true;
            bool shell = _cbShell.IsChecked == true;
            bool launch = _cbLaunch.IsChecked == true;
            var chosenExts = _extBoxes.Where(kv => kv.Value.IsChecked == true).Select(kv => kv.Key).ToList();

            _installBtn.IsEnabled = false;
            _closeBtn.IsEnabled = false;
            _dirBox.IsEnabled = false;

            try
            {
                await Task.Run(() => SetupCore.InstallPayload(dir, desk, start, shell, chosenExts, start, (msg, pct) =>
                {
                    Dispatcher.Invoke(() =>
                    {
                        _statusTxt.Text = msg;
                        _progFill.Width = Math.Max(4, Math.Min(510, 510.0 * pct / 100.0));
                    });
                }));

                _statusTxt.Foreground = B(_dark ? "#57D163" : "#107C10");
                _statusTxt.Text = T("Asym başarıyla kuruldu! (", "Asym installed successfully! (") + dir + ")";
                _closeBtn.Content = T("Bitir", "Finish");
                _closeBtn.IsEnabled = true;

                if (launch)
                {
                    string exe = Path.Combine(dir, "Asym.exe");
                    if (File.Exists(exe)) Process.Start(new ProcessStartInfo(exe) { UseShellExecute = true });
                    Close();
                }
            }
            catch (Exception ex)
            {
                _statusTxt.Foreground = B("#F16C6C");
                _statusTxt.Text = T("Hata: ", "Error: ") + ex.Message;
                _installBtn.IsEnabled = true;
                _closeBtn.IsEnabled = true;
                _dirBox.IsEnabled = true;
            }
        }
    }
}
