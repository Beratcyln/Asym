using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using Microsoft.Win32;

namespace AsymApp
{
    public class AppPalette
    {
        public bool IsDark { get; set; }
        public SolidColorBrush Bg { get; set; }
        public SolidColorBrush Bar { get; set; }
        public SolidColorBrush MenuBg { get; set; }
        public SolidColorBrush Panel { get; set; }
        public SolidColorBrush HeaderBg { get; set; }
        public SolidColorBrush Hover { get; set; }
        public SolidColorBrush SelBg { get; set; }
        public SolidColorBrush SelBorder { get; set; }
        public SolidColorBrush Border { get; set; }
        public SolidColorBrush Text { get; set; }
        public SolidColorBrush SubText { get; set; }
        public SolidColorBrush Muted { get; set; }
        public SolidColorBrush Accent { get; set; }
        public SolidColorBrush AccentSoft { get; set; }
        public SolidColorBrush GreenFg { get; set; }
        public SolidColorBrush GreenBg { get; set; }
        public SolidColorBrush AmberFg { get; set; }
        public SolidColorBrush AmberBg { get; set; }
        public SolidColorBrush Danger { get; set; }
        public SolidColorBrush InputBg { get; set; }
        public SolidColorBrush IconAdd { get; set; }
        public SolidColorBrush IconExtract { get; set; }
        public SolidColorBrush IconTest { get; set; }
        public SolidColorBrush IconDanger { get; set; }

        private static SolidColorBrush B(string hex)
        {
            var b = (SolidColorBrush)new BrushConverter().ConvertFromString(hex);
            b.Freeze();
            return b;
        }

        // Authentic Windows 11 Charcoal Dark (ZERO sci-fi neon!)
        public static AppPalette Dark()
        {
            return new AppPalette
            {
                IsDark = true,
                Bg = B("#191919"),
                MenuBg = B("#1F1F1F"),
                Bar = B("#242424"),
                Panel = B("#1C1C1C"),
                HeaderBg = B("#262626"),
                Hover = B("#2E2E2E"),
                SelBg = B("#1F3A56"),
                SelBorder = B("#3A6EA5"),
                Border = B("#333333"),
                Text = B("#EFEFEF"),
                SubText = B("#B0B0B0"),
                Muted = B("#808080"),
                Accent = B("#4CC2FF"),
                AccentSoft = B("#1B3147"),
                GreenFg = B("#57D163"),
                GreenBg = B("#16311A"),
                AmberFg = B("#F2B84B"),
                AmberBg = B("#332711"),
                Danger = B("#F16C6C"),
                InputBg = B("#141414"),
                IconAdd = B("#4CC2FF"),
                IconExtract = B("#57D163"),
                IconTest = B("#F2B84B"),
                IconDanger = B("#F16C6C")
            };
        }

        // Authentic Windows 11 Explorer Light
        public static AppPalette Light()
        {
            return new AppPalette
            {
                IsDark = false,
                Bg = B("#F3F3F3"),
                MenuBg = B("#F9F9F9"),
                Bar = B("#F7F7F7"),
                Panel = B("#FFFFFF"),
                HeaderBg = B("#F5F5F5"),
                Hover = B("#EAEAEA"),
                SelBg = B("#CCE8FF"),
                SelBorder = B("#99D1FF"),
                Border = B("#DCDCDC"),
                Text = B("#1A1A1A"),
                SubText = B("#555555"),
                Muted = B("#787878"),
                Accent = B("#0067C0"),
                AccentSoft = B("#E3F2FD"),
                GreenFg = B("#107C10"),
                GreenBg = B("#DFF6DD"),
                AmberFg = B("#9D5D00"),
                AmberBg = B("#FFF4CE"),
                Danger = B("#C42B1C"),
                InputBg = B("#FFFFFF"),
                IconAdd = B("#0067C0"),
                IconExtract = B("#107C10"),
                IconTest = B("#C27803"),
                IconDanger = B("#C42B1C")
            };
        }
    }

    public static class DwmHelper
    {
        [DllImport("dwmapi.dll")]
        private static extern int DwmSetWindowAttribute(IntPtr hwnd, int attr, ref int attrValue, int attrSize);

        public static void ApplyTitleBarTheme(Window win, bool dark)
        {
            try
            {
                var hwnd = new WindowInteropHelper(win).Handle;
                if (hwnd == IntPtr.Zero) return;
                int v = dark ? 1 : 0;
                DwmSetWindowAttribute(hwnd, 20, ref v, sizeof(int));
                DwmSetWindowAttribute(hwnd, 19, ref v, sizeof(int));
            }
            catch { }
        }
    }

    public static class AppSettings
    {
        private static string SettingsDir { get { return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "Asym"); } }
        private static string SettingsFile { get { return Path.Combine(SettingsDir, "settings.ini"); } }

        public static bool IsDark = true;
        public static string Lang = "tr";
        public static bool DualPane = false;
        public static bool ShowHidden = false;
        public static List<string> Favorites = new List<string>();
        public static List<string> Recent = new List<string>();

        public static bool DetectSystemDarkTheme()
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

        public static string DetectSystemLanguage()
        {
            try
            {
                string iso = CultureInfo.CurrentUICulture.TwoLetterISOLanguageName;
                if (string.Equals(iso, "tr", StringComparison.OrdinalIgnoreCase)) return "tr";
                return "en";
            }
            catch { return "en"; }
        }

        public static void Load()
        {
            // Match the user's Windows Light/Dark theme and UI language automatically on first run!
            IsDark = DetectSystemDarkTheme();
            Lang = DetectSystemLanguage();
            try
            {
                if (!File.Exists(SettingsFile)) return;
                Recent.Clear();
                Favorites.Clear();
                foreach (var line in File.ReadAllLines(SettingsFile))
                {
                    int eq = line.IndexOf('=');
                    if (eq <= 0) continue;
                    string k = line.Substring(0, eq).Trim();
                    string v = line.Substring(eq + 1).Trim();
                    if (k == "theme") IsDark = v != "light";
                    else if (k == "lang") Lang = (v == "en") ? "en" : "tr";
                    else if (k == "dual") DualPane = v == "1";
                    else if (k == "hidden") ShowHidden = v == "1";
                    else if (k == "fav" && (Directory.Exists(v) || File.Exists(v)) && !Favorites.Contains(v)) Favorites.Add(v);
                    else if (k == "recent" && File.Exists(v) && !Recent.Contains(v)) Recent.Add(v);
                }
            }
            catch { }
        }

        public static void Save()
        {
            try
            {
                Directory.CreateDirectory(SettingsDir);
                var lines = new List<string>
                {
                    "theme=" + (IsDark ? "dark" : "light"),
                    "lang=" + Lang,
                    "dual=" + (DualPane ? "1" : "0"),
                    "hidden=" + (ShowHidden ? "1" : "0")
                };
                foreach (var f in Favorites.Take(12)) lines.Add("fav=" + f);
                foreach (var r in Recent.Take(10)) lines.Add("recent=" + r);
                File.WriteAllLines(SettingsFile, lines);
            }
            catch { }
        }

        public static void AddRecent(string path)
        {
            if (string.IsNullOrWhiteSpace(path)) return;
            Recent.RemoveAll(x => string.Equals(x, path, StringComparison.OrdinalIgnoreCase));
            Recent.Insert(0, path);
            if (Recent.Count > 10) Recent.RemoveRange(10, Recent.Count - 10);
            Save();
        }

        public static void AddFavorite(string path)
        {
            if (string.IsNullOrWhiteSpace(path)) return;
            if (!Favorites.Any(x => string.Equals(x, path, StringComparison.OrdinalIgnoreCase)))
            {
                Favorites.Add(path);
                Save();
            }
        }
    }

    public static class L
    {
        private static readonly Dictionary<string, string> Tr = new Dictionary<string, string>
        {
            { "app_title", "Asym Archiver" },
            { "m_file", "Dosya" },
            { "m_commands", "Komutlar" },
            { "m_tools", "Araçlar" },
            { "m_favorites", "Favoriler" },
            { "m_options", "Seçenekler" },
            { "m_help", "Yardım" },
            { "m_donate", "♥ Destekle" },
            { "mi_open_arc", "Arşiv Aç..." },
            { "mi_add_fav", "Geçerli Klasörü Favorilere Ekle" },
            { "mi_exit", "Çıkış" },
            { "mi_add", "Arşive Ekle... (Alt+A)" },
            { "mi_extract", "Belirtilen Klasöre Çıkart... (Alt+E)" },
            { "mi_extract_here", "Buraya Çıkart" },
            { "mi_test", "Arşivi Doğrula (Alt+T)" },
            { "mi_view", "Dosyayı Görüntüle (Enter)" },
            { "mi_delete", "Sil — Geri Dönüşüm Kutusu (Del)" },
            { "mi_rename", "Yeniden Adlandır (F2)" },
            { "mi_new_folder", "Yeni Klasör" },
            { "mi_find", "Dosya Bul... (Ctrl+F)" },
            { "mi_wizard", "Sihirbaz..." },
            { "mi_info", "Arşiv Bilgisi... (Alt+I)" },
            { "mi_convert", "Arşivi Asym'e Dönüştür..." },
            { "mi_batch_convert", "Toplu Dönüştür (Çoklu Arşiv)..." },
            { "mi_repair", "Bozuk Arşivi Onar... (Alt+R)" },
            { "mi_comment", "Arşiv Yorumu... (Alt+M)" },
            { "mi_lock", "Arşivi Kilitle (Salt-Okunur)... (Alt+L)" },
            { "mi_bench", "Hız Testi / Benchmark... (Alt+B)" },
            { "mi_dual", "İki Panelli Görünüm (F9)" },
            { "mi_hidden", "Gizli Dosyaları Göster" },
            { "mi_settings", "Ayarlar & Sağ Tık Menüsü..." },
            { "mi_about", "Asym Archiver Hakkında..." },
            { "mi_check_updates", "Güncellemeleri Kontrol Et (GitHub)" },
            { "mi_sponsor", "♥ Projeyi Destekle (Sponsor / Bağış)" },
            { "ctx_ext_sel", "Seçilileri Klasöre Çıkart..." },
            { "ctx_ext_sel_here", "Seçilileri Buraya Çıkart" },
            { "ctx_ext_all", "Tüm Arşivi Çıkart... (Alt+E)" },
            { "ctx_add_files", "Arşive Dosya Ekle..." },
            { "ctx_add_folder", "Arşive Klasör Ekle..." },
            { "ctx_del_arc", "Seçilileri Arşivden Sil (Del)" },
            { "ctx_exit_arc", "Arşivden Çık (Klasöre Dön)" },
            { "ctx_refresh", "Yenile (F5)" },
            { "ctx_pack_dir", "Bu Klasörü Sıkıştır (.ayz)..." },
            { "ctx_open_exp", "Windows Gezgini'nde Aç" },
            { "ctx_open_asym", "Asym Archiver ile Aç (Enter)" },
            { "ctx_copy_path", "Yolu Kopyala" },
            { "ctx_open_dir", "Klasörü Aç (Enter)" },
            { "ctx_open_file", "Aç (Enter)" },
            { "ctx_preview", "Önizle / Aç (Enter)" },
            { "ctx_quick_pack", "Hızlı Sıkıştır" },
            { "ctx_ext_sub_sfx", "\" Klasörüne Çıkart" },
            { "tb_add", "Ekle" },
            { "tb_extract", "Çıkart" },
            { "tb_test", "Doğrula" },
            { "tb_view", "Görüntüle" },
            { "tb_delete", "Sil" },
            { "tb_find", "Bul" },
            { "tb_wizard", "Sihirbaz" },
            { "tb_info", "Bilgi" },
            { "tb_convert", "Dönüştür" },
            { "tb_bench", "Kıyasla" },
            { "tb_split", "2 Panel" },
            { "tb_settings", "Ayarlar" },
            { "col_name", "Ad" },
            { "col_size", "Boyut" },
            { "col_packed", "Sıkıştırılmış" },
            { "col_type", "Tür" },
            { "col_date", "Değiştirme Tarihi" },
            { "tree_quick", "Hızlı Erişim" },
            { "tree_desktop", "Masaüstü" },
            { "tree_downloads", "İndirilenler" },
            { "tree_documents", "Belgeler" },
            { "tree_pictures", "Resimler" },
            { "tree_drives", "Bu Bilgisayar" },
            { "tree_favs", "Favoriler" },
            { "tree_recent", "Son Arşivler" },
            { "filter_hint", "Klasörde filtrele..." },
            { "ready", "Hazır" },
            { "cancel", "İptal" },
            { "ok", "Tamam" },
            { "close", "Kapat" },
            { "browse", "Gözat..." },
            { "folder_type", "Dosya Klasörü" },
            { "parent_dir", "Üst Klasör" },
            { "archive_type", "Arşiv" },
            { "file_type", "Dosya" },
            { "create_title", "Arşiv Adı ve Parametreleri" },
            { "sources_lbl", "Arşivlenecek Öğeler" },
            { "output_lbl", "Arşiv Adı ve Yolu" },
            { "format_lbl", "Arşiv Biçimi" },
            { "level_lbl", "Sıkıştırma Yöntemi" },
            { "lvl_fast", "Hızlı (En yüksek paketleme hızı)" },
            { "lvl_bal", "Dengeli (Önerilen — RAR hızı, 7z altı boyut)" },
            { "lvl_max", "Maksimum (En küçük dosya boyutu)" },
            { "split_lbl", "Ciltlere Böl" },
            { "split_none", "Bölme (Tek dosya)" },
            { "rec_lbl", "Kurtarma Kaydı (Bozulmaya Karşı Koruma)" },
            { "rec_none", "Yok (En küçük boyut)" },
            { "pw_lbl", "Parola Belirle (AES-256-GCM · dosya adlarını da şifreler)" },
            { "pw_ph", "Şifresiz bırakmak için boş geçin" },
            { "threads_lbl", "Çekirdek" },
            { "auto_threads", "Otomatik" },
            { "opt_verify", "Arşivledikten sonra bütünlüğü doğrula (SHA-256)" },
            { "opt_del_src", "Arşivledikten sonra kaynak dosyaları Geri Dönüşüm Kutusuna taşı" },
            { "opt_sfx", "Kendini açan arşiv oluştur (.exe SFX — Asym kurulu olmadan açılır)" },
            { "opt_shutdown", "İşlem bitince bilgisayarı kapat (15 sn iptal edilebilir)" },
            { "start_pack", "Arşivi Oluştur" },
            { "ext_title", "Çıkartma Yolu ve Seçenekleri" },
            { "ext_dest", "Hedef Klasör" },
            { "ext_sub", "Arşiv adında yeni alt klasöre çıkart" },
            { "ext_open", "Çıkartma bitince klasörü aç" },
            { "ext_start", "Çıkart" },
            { "pw_title", "Parola Girin" },
            { "pw_msg", "Bu arşiv AES-256-GCM ile şifrelenmiş. Açmak için parolayı yazın:" },
            { "wrong_pw", "Parola hatalı veya arşiv bozulmuş." },
            { "settings_title", "Ayarlar & Windows Entegrasyonu" },
            { "lang_lbl", "Dil / Language" },
            { "theme_lbl", "Tema" },
            { "theme_dark", "Koyu (Windows 11)" },
            { "theme_light", "Açık (Windows 11)" },
            { "shell_lbl", "Windows Sağ Tık Menüsü & Varsayılan Arşiv Uzantıları" },
            { "shell_on", "Aktif — Seçili uzantılar Asym simgesi ve sağ tık menüsüyle bağlı" },
            { "shell_off", "Kurulu değil — Aşağıdan uzantıları seçip tek tıkla kurabilirsiniz" },
            { "shell_install", "Seçili Uzantıları Uygula" },
            { "shell_remove", "Entegrasyonu Kaldır" },
            { "tools_lbl", "Motor & Desteklenen Formatlar" },
            { "conv_title", "Arşivi Asym (.ayz) Biçimine Dönüştür" },
            { "conv_src", "Kaynak Arşiv (.zip, .tar.gz, .7z, .rar)" },
            { "conv_dst", "Yeni Asym Arşivi (.ayz)" },
            { "conv_start", "Dönüştür" },
            { "info_title", "Arşiv Bilgisi" },
            { "bench_title", "Asym Performans ve Donanım Testi" },
            { "find_title", "Dosya Bul" },
            { "wiz_title", "Asym Sihirbazı" },
            { "test_ok", "Bütünlük testi geçti! Tüm dosyalar %100 sağlam (SHA-256 doğrulandı)." },
            { "unpack_ok", "Çıkartma tamamlandı." },
            { "pack_ok", "Arşiv oluşturuldu." },
            { "add_files", "+ Dosya" },
            { "add_folder", "+ Klasör" },
            { "clear", "Temizle" }
        };

        private static readonly Dictionary<string, string> En = new Dictionary<string, string>
        {
            { "app_title", "Asym Archiver" },
            { "m_file", "File" },
            { "m_commands", "Commands" },
            { "m_tools", "Tools" },
            { "m_favorites", "Favorites" },
            { "m_options", "Options" },
            { "m_help", "Help" },
            { "m_donate", "♥ Donate" },
            { "mi_open_arc", "Open Archive..." },
            { "mi_add_fav", "Add Current Folder to Favorites" },
            { "mi_exit", "Exit" },
            { "mi_add", "Add to Archive... (Alt+A)" },
            { "mi_extract", "Extract to Specified Folder... (Alt+E)" },
            { "mi_extract_here", "Extract Here" },
            { "mi_test", "Test Archive Integrity (Alt+T)" },
            { "mi_view", "View / Open File (Enter)" },
            { "mi_delete", "Delete — Recycle Bin (Del)" },
            { "mi_rename", "Rename (F2)" },
            { "mi_new_folder", "New Folder" },
            { "mi_find", "Find Files... (Ctrl+F)" },
            { "mi_wizard", "Wizard..." },
            { "mi_info", "Archive Info... (Alt+I)" },
            { "mi_convert", "Convert Archive to Asym..." },
            { "mi_batch_convert", "Batch Convert Archives..." },
            { "mi_repair", "Repair Damaged Archive... (Alt+R)" },
            { "mi_comment", "Archive Comment... (Alt+M)" },
            { "mi_lock", "Lock Archive (Read-Only)... (Alt+L)" },
            { "mi_bench", "Benchmark... (Alt+B)" },
            { "mi_dual", "Dual-Pane View (F9)" },
            { "mi_hidden", "Show Hidden Files" },
            { "mi_settings", "Settings & Context Menu..." },
            { "mi_about", "About Asym Archiver..." },
            { "mi_check_updates", "Check for Updates (GitHub)" },
            { "mi_sponsor", "♥ Support Project (Sponsor / Donate)" },
            { "ctx_ext_sel", "Extract Selected to Folder..." },
            { "ctx_ext_sel_here", "Extract Selected Here" },
            { "ctx_ext_all", "Extract Entire Archive... (Alt+E)" },
            { "ctx_add_files", "Add Files to Archive..." },
            { "ctx_add_folder", "Add Folder to Archive..." },
            { "ctx_del_arc", "Delete Selected from Archive (Del)" },
            { "ctx_exit_arc", "Exit Archive (Back to Folder)" },
            { "ctx_refresh", "Refresh (F5)" },
            { "ctx_pack_dir", "Compress This Folder (.ayz)..." },
            { "ctx_open_exp", "Open in Windows Explorer" },
            { "ctx_open_asym", "Open with Asym Archiver (Enter)" },
            { "ctx_copy_path", "Copy Path" },
            { "ctx_open_dir", "Open Folder (Enter)" },
            { "ctx_open_file", "Open (Enter)" },
            { "ctx_preview", "Preview / Open (Enter)" },
            { "ctx_quick_pack", "Quick Compress" },
            { "ctx_ext_sub_sfx", "\" Folder" },
            { "tb_add", "Add" },
            { "tb_extract", "Extract" },
            { "tb_test", "Test" },
            { "tb_view", "View" },
            { "tb_delete", "Delete" },
            { "tb_find", "Find" },
            { "tb_wizard", "Wizard" },
            { "tb_info", "Info" },
            { "tb_convert", "Convert" },
            { "tb_bench", "Bench" },
            { "tb_split", "2 Panes" },
            { "tb_settings", "Settings" },
            { "col_name", "Name" },
            { "col_size", "Size" },
            { "col_packed", "Packed" },
            { "col_type", "Type" },
            { "col_date", "Modified" },
            { "tree_quick", "Quick Access" },
            { "tree_desktop", "Desktop" },
            { "tree_downloads", "Downloads" },
            { "tree_documents", "Documents" },
            { "tree_pictures", "Pictures" },
            { "tree_drives", "This PC" },
            { "tree_favs", "Favorites" },
            { "tree_recent", "Recent Archives" },
            { "filter_hint", "Filter folder..." },
            { "ready", "Ready" },
            { "cancel", "Cancel" },
            { "ok", "OK" },
            { "close", "Close" },
            { "browse", "Browse..." },
            { "folder_type", "File Folder" },
            { "parent_dir", "Parent Folder" },
            { "archive_type", "Archive" },
            { "file_type", "File" },
            { "create_title", "Archive Name and Parameters" },
            { "sources_lbl", "Items to Archive" },
            { "output_lbl", "Archive Name & Path" },
            { "format_lbl", "Archive Format" },
            { "level_lbl", "Compression Method" },
            { "lvl_fast", "Fast (Maximum packing speed)" },
            { "lvl_bal", "Balanced (Recommended — RAR speed, smaller than 7z)" },
            { "lvl_max", "Maximum (Smallest archive size)" },
            { "split_lbl", "Split to Volumes" },
            { "split_none", "No split (Single file)" },
            { "rec_lbl", "Recovery Record (Damage Protection)" },
            { "rec_none", "None (Smallest size)" },
            { "pw_lbl", "Set Password (AES-256-GCM · encrypts filenames too)" },
            { "pw_ph", "Leave blank for no encryption" },
            { "threads_lbl", "Threads" },
            { "auto_threads", "Auto" },
            { "opt_verify", "Test archived files after packing (SHA-256)" },
            { "opt_del_src", "Move source files to Recycle Bin after packing" },
            { "opt_sfx", "Create self-extracting archive (.exe SFX — opens without Asym installed)" },
            { "opt_shutdown", "Shut down PC after completion (15s cancelable countdown)" },
            { "start_pack", "Create Archive" },
            { "ext_title", "Extraction Path and Options" },
            { "ext_dest", "Destination Folder" },
            { "ext_sub", "Extract into subfolder named after archive" },
            { "ext_open", "Open folder when finished" },
            { "ext_start", "Extract" },
            { "pw_title", "Enter Password" },
            { "pw_msg", "This archive is encrypted with AES-256-GCM. Enter password:" },
            { "wrong_pw", "Wrong password or corrupted archive." },
            { "settings_title", "Settings & Windows Integration" },
            { "lang_lbl", "Language" },
            { "theme_lbl", "Theme" },
            { "theme_dark", "Dark (Windows 11)" },
            { "theme_light", "Light (Windows 11)" },
            { "shell_lbl", "Windows Context Menu & Default Archive Extensions" },
            { "shell_on", "Active — Selected extensions linked with Asym icon & right-click menu" },
            { "shell_off", "Not installed — Pick extensions below and apply with one click" },
            { "shell_install", "Apply Selected Extensions" },
            { "shell_remove", "Remove Integration" },
            { "tools_lbl", "Engine & Supported Formats" },
            { "conv_title", "Convert Archive to Asym (.ayz)" },
            { "conv_src", "Source Archive (.zip, .tar.gz, .7z, .rar)" },
            { "conv_dst", "Target Asym Archive (.ayz)" },
            { "conv_start", "Convert" },
            { "info_title", "Archive Information" },
            { "bench_title", "Asym Performance Benchmark" },
            { "find_title", "Find Files" },
            { "wiz_title", "Asym Wizard" },
            { "test_ok", "Integrity test passed! All files are 100% intact (SHA-256 verified)." },
            { "unpack_ok", "Extraction complete." },
            { "pack_ok", "Archive created." },
            { "add_files", "+ Files" },
            { "add_folder", "+ Folder" },
            { "clear", "Clear" }
        };

        public static string T(string key)
        {
            var dict = AppSettings.Lang == "en" ? En : Tr;
            string v;
            return dict.TryGetValue(key, out v) ? v : key;
        }
    }
}
