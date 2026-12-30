using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using Microsoft.Win32;

namespace AsymApp
{
    public static class ShellIntegration
    {
        [DllImport("shell32.dll")]
        private static extern void SHChangeNotify(uint wEventId, uint uFlags, IntPtr dwItem1, IntPtr dwItem2);

        private const string ProgId = "Asym.Archive";
        private const string ShellExtClsid = "{7A59E101-A57A-4C9B-9E21-4153594D5348}";

        public static readonly string[] AllArchiveExts = new[]
        {
            ".ayz", ".asyc", ".zip", ".rar", ".7z", ".tar", ".gz", ".tgz", ".jar", ".xz", ".bz2", ".cab", ".iso"
        };

        public static readonly string[] DefaultExts = new[]
        {
            ".ayz", ".asyc", ".zip", ".rar", ".7z", ".tar", ".gz", ".tgz", ".jar", ".xz", ".bz2", ".cab", ".iso"
        };

        public static bool IsInstalled()
        {
            try
            {
                using (var k = Registry.CurrentUser.OpenSubKey(@"Software\Classes\.ayz"))
                {
                    if (k == null) return false;
                    return string.Equals(k.GetValue("") as string, ProgId, StringComparison.OrdinalIgnoreCase);
                }
            }
            catch { return false; }
        }

        public static HashSet<string> GetAssociatedExts()
        {
            var set = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (var ext in AllArchiveExts)
            {
                try
                {
                    using (var k = Registry.CurrentUser.OpenSubKey(@"Software\Classes\" + ext))
                    {
                        if (k != null && string.Equals(k.GetValue("") as string, ProgId, StringComparison.OrdinalIgnoreCase))
                            set.Add(ext);
                    }
                }
                catch { }
            }
            return set;
        }

        public static void Install(string exePath, IEnumerable<string> extensions = null)
        {
            // Clean any legacy flat entries first so ZERO duplicate items ever appear!
            CleanupLegacyFlatKeys();

            var exts = (extensions != null ? extensions.ToList() : DefaultExts.ToList());
            if (!exts.Any(e => string.Equals(e, ".ayz", StringComparison.OrdinalIgnoreCase))) exts.Insert(0, ".ayz");

            string q = "\"" + exePath + "\"";
            string icon = exePath + ",0";

            // 1. Central Asym.Archive ProgId (icon + double-click open ONLY — cascading menu lives cleanly under SystemFileAssociations!)
            using (var pid = Registry.CurrentUser.CreateSubKey(@"Software\Classes\" + ProgId))
            {
                pid.SetValue("", "Asym Archive");
                using (var di = pid.CreateSubKey("DefaultIcon")) di.SetValue("", icon);
                using (var cmd = pid.CreateSubKey(@"shell\open\command")) cmd.SetValue("", q + " \"%1\"");
            }

            // 2. Register Applications\Asym.exe + Windows Default Apps Capabilities
            using (var app = Registry.CurrentUser.CreateSubKey(@"Software\Classes\Applications\Asym.exe"))
            {
                app.SetValue("FriendlyAppName", "Asym Archiver");
                using (var di = app.CreateSubKey("DefaultIcon")) di.SetValue("", icon);
                using (var cmd = app.CreateSubKey(@"shell\open\command")) cmd.SetValue("", q + " \"%1\"");
                using (var st = app.CreateSubKey("SupportedTypes"))
                {
                    foreach (var ext in AllArchiveExts) st.SetValue(ext, "");
                }
            }

            using (var cap = Registry.CurrentUser.CreateSubKey(@"Software\Asym\Capabilities"))
            {
                cap.SetValue("ApplicationName", "Asym Archiver");
                cap.SetValue("ApplicationDescription", "Asym — Hızlı, kayıpsız ve çok formatlı dosya arşiv yöneticisi (.ayz, .zip, .rar, .7z, .tar.gz)");
                using (var fa = cap.CreateSubKey("FileAssociations"))
                {
                    foreach (var ext in AllArchiveExts) fa.SetValue(ext, ProgId);
                }
            }
            using (var ra = Registry.CurrentUser.CreateSubKey(@"Software\RegisteredApplications"))
                ra.SetValue("Asym", @"Software\Asym\Capabilities");

            string shellDll = Path.Combine(Path.GetDirectoryName(exePath) ?? "", "AsymShell.dll");
            bool useNativeShellExt = File.Exists(shellDll);

            // 3. Associate selected extensions (icon + double-click open)
            var selectedSet = new HashSet<string>(exts, StringComparer.OrdinalIgnoreCase);
            foreach (var ext in AllArchiveExts)
            {
                if (selectedSet.Contains(ext))
                {
                    using (var ek = Registry.CurrentUser.CreateSubKey(@"Software\Classes\" + ext))
                    {
                        ek.SetValue("", ProgId);
                        using (var ow = ek.CreateSubKey("OpenWithProgids")) ow.SetValue(ProgId, "");
                    }
                    if (!useNativeShellExt)
                        InstallArchiveSubmenu(@"Software\Classes\SystemFileAssociations\" + ext + @"\shell\AsymArchiveMenu", q, icon);
                }
                else
                {
                    try
                    {
                        using (var ek = Registry.CurrentUser.OpenSubKey(@"Software\Classes\" + ext, true))
                        {
                            if (ek != null && string.Equals(ek.GetValue("") as string, ProgId, StringComparison.OrdinalIgnoreCase))
                                ek.DeleteValue("", false);
                        }
                    }
                    catch { }
                    TryDeleteTree(@"Software\Classes\SystemFileAssociations\" + ext + @"\shell\AsymArchiveMenu");
                }
            }

            // 4. Context Menu Integration:
            //    Prefer native AsymShell.dll (IContextMenu + IShellExtInit) under HKCU (zero UAC):
            //    - Compresses 1 to 10,000+ selected items in ONE single Asym.exe process via --list-file
            //    - Never triggers Windows "Open File - Security Warning" prompts on downloaded .exe/.msi files
            //    - Unified cascading "Asym Archiver ▸" menu for both files/folders and archives (zero duplicates!)
            if (useNativeShellExt)
            {
                using (var clsid = Registry.CurrentUser.CreateSubKey(@"Software\Classes\CLSID\" + ShellExtClsid))
                {
                    clsid.SetValue("", "Asym Archiver Shell Extension");
                    using (var inproc = clsid.CreateSubKey("InprocServer32"))
                    {
                        inproc.SetValue("", shellDll);
                        inproc.SetValue("ThreadingModel", "Apartment");
                    }
                }
                using (var h = Registry.CurrentUser.CreateSubKey(@"Software\Classes\AllFilesystemObjects\shellex\ContextMenuHandlers\AsymArchiver"))
                    h.SetValue("", ShellExtClsid);
            }
            else
            {
                InstallPackMenu(@"Software\Classes\AllFilesystemObjects\shell\AsymPackMenu", q, icon);
            }

            SHChangeNotify(0x08000000, 0x3000, IntPtr.Zero, IntPtr.Zero);
        }

        private static void CleanupLegacyFlatKeys()
        {
            TryDeleteTree(@"Software\Classes\" + ProgId + @"\shell\AsymExtractHere");
            TryDeleteTree(@"Software\Classes\" + ProgId + @"\shell\AsymExtractFolder");
            TryDeleteTree(@"Software\Classes\AsymArchive");
            TryDeleteTree(@"Software\Classes\*\shell\AsymPackMenu");
            TryDeleteTree(@"Software\Classes\Directory\shell\AsymPackMenu");
            TryDeleteTree(@"Software\Classes\AllFilesystemObjects\shell\AsymPackMenu");
            TryDeleteTree(@"Software\Classes\AllFilesystemObjects\shellex\ContextMenuHandlers\AsymArchiver");
            TryDeleteTree(@"Software\Classes\CLSID\" + ShellExtClsid);
            foreach (var ext in AllArchiveExts)
            {
                TryDeleteTree(@"Software\Classes\SystemFileAssociations\" + ext + @"\shell\AsymOpen");
                TryDeleteTree(@"Software\Classes\SystemFileAssociations\" + ext + @"\shell\AsymExtract");
                TryDeleteTree(@"Software\Classes\SystemFileAssociations\" + ext + @"\shell\AsymArchiveMenu");
            }
        }

        private static void InstallArchiveSubmenu(string rootKey, string quotedExe, string icon)
        {
            using (var menu = Registry.CurrentUser.CreateSubKey(rootKey))
            {
                menu.SetValue("MUIVerb", "Asym Archiver");
                menu.SetValue("Icon", icon);
                menu.SetValue("SubCommands", "");
                menu.SetValue("MultiSelectModel", "Player");

                using (var sh = menu.CreateSubKey("shell"))
                {
                    AddSubCmd(sh, "01_Open", "Asym Archiver ile Aç", icon, quotedExe + " \"%1\"", "Single");
                    AddSubCmd(sh, "02_ExtHere", "Buraya Çıkart", icon, quotedExe + " --quick-extract-here \"%1\"", "Player");
                    AddSubCmd(sh, "03_ExtFolder", "Klasöre Çıkart", icon, quotedExe + " --quick-extract-folder \"%1\"", "Player");
                    AddSubCmd(sh, "04_ExtDialog", "Belirtilen Klasöre Çıkart...", icon, quotedExe + " --extract-dialog \"%1\"", "Single");
                    AddSubCmd(sh, "05_Test", "Arşivi Doğrula (SHA-256)", icon, quotedExe + " --quick-test \"%1\"", "Player");
                }
            }
        }

        private static void InstallPackMenu(string rootKey, string quotedExe, string icon)
        {
            using (var menu = Registry.CurrentUser.CreateSubKey(rootKey))
            {
                menu.SetValue("MUIVerb", "Asym Archiver ile Sıkıştır");
                menu.SetValue("Icon", icon);
                menu.SetValue("SubCommands", "");
                menu.SetValue("MultiSelectModel", "Player");

                using (var sh = menu.CreateSubKey("shell"))
                {
                    AddSubCmd(sh, "01_Dialog", "Arşive Ekle (Ayarlar & Şifre)...", icon, quotedExe + " --pack-dialog \"%1\"", "Player");
                    AddSubCmd(sh, "02_Balanced", "Dengeli Sıkıştır (.ayz — Önerilen)", icon, quotedExe + " --quick-pack balanced \"%1\"", "Player");
                    AddSubCmd(sh, "03_Fast", "Hızlı Sıkıştır (.ayz)", icon, quotedExe + " --quick-pack fast \"%1\"", "Player");
                    AddSubCmd(sh, "04_Max", "Maksimum Sıkıştır (.ayz)", icon, quotedExe + " --quick-pack max \"%1\"", "Player");
                }
            }
        }

        private static void AddSubCmd(RegistryKey shellKey, string subName, string label, string icon, string command, string multiSelect = "Player")
        {
            using (var item = shellKey.CreateSubKey(subName))
            {
                item.SetValue("", label);
                item.SetValue("Icon", icon);
                if (!string.IsNullOrEmpty(multiSelect))
                    item.SetValue("MultiSelectModel", multiSelect);
                using (var c = item.CreateSubKey("command")) c.SetValue("", command);
            }
        }

        public static void OpenWindowsDefaultAppsSettings()
        {
            try { Process.Start(new ProcessStartInfo("ms-settings:defaultapps") { UseShellExecute = true }); } catch { }
        }

        public static void Uninstall()
        {
            CleanupLegacyFlatKeys();
            foreach (var ext in AllArchiveExts)
            {
                try
                {
                    using (var ek = Registry.CurrentUser.OpenSubKey(@"Software\Classes\" + ext, true))
                    {
                        if (ek != null && string.Equals(ek.GetValue("") as string, ProgId, StringComparison.OrdinalIgnoreCase))
                            ek.DeleteValue("", false);
                    }
                }
                catch { }
            }
            TryDeleteTree(@"Software\Classes\.ayz");
            TryDeleteTree(@"Software\Classes\.asyc");
            TryDeleteTree(@"Software\Classes\" + ProgId);
            TryDeleteTree(@"Software\Classes\Applications\Asym.exe");
            TryDeleteTree(@"Software\Asym");
            try
            {
                using (var ra = Registry.CurrentUser.OpenSubKey(@"Software\RegisteredApplications", true))
                    if (ra != null) ra.DeleteValue("Asym", false);
            }
            catch { }
            TryDeleteTree(@"Software\Classes\*\shell\AsymPackMenu");
            TryDeleteTree(@"Software\Classes\Directory\shell\AsymPackMenu");
            TryDeleteTree(@"Software\Classes\AllFilesystemObjects\shell\AsymPackMenu");
            SHChangeNotify(0x08000000, 0x3000, IntPtr.Zero, IntPtr.Zero);
        }

        private static void TryDeleteTree(string subkey)
        {
            try { Registry.CurrentUser.DeleteSubKeyTree(subkey, false); } catch { }
        }
    }
}
