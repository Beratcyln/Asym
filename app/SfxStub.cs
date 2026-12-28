// Asym Archiver — Self-Extracting Archive (SFX) Native Windows Stub (.NET 4.8 WPF)
// Footer layout (48 bytes at EOF):
//   [0..8]   u64 LE engineOffset
//   [8..16]  u64 LE engineLen
//   [16..24] u64 LE archiveOffset
//   [24..32] u64 LE archiveLen
//   [32..36] u32 LE flags (bit0 = encrypted hint)
//   [36..40] u32 LE crc32(bytes 0..36)
//   [40..48] ASCII  "ASYMSFX1"

using System;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Interop;
using System.Windows.Media;
using Microsoft.Win32;

namespace AsymSfx
{
    public struct SfxFooter
    {
        public long EngineOffset;
        public long EngineLen;
        public long ArchiveOffset;
        public long ArchiveLen;
        public uint Flags;
    }

    public static class Program
    {
        private static readonly byte[] Magic = Encoding.ASCII.GetBytes("ASYMSFX1");

        [STAThread]
        public static int Main(string[] args)
        {
            string selfPath = Assembly.GetExecutingAssembly().Location;
            SfxFooter footer;
            if (!TryReadFooter(selfPath, out footer))
            {
                MessageBox.Show("Bu dosya geçerli bir Asym Archiver SFX arşivi içermiyor.", "Asym Archiver SFX", MessageBoxButton.OK, MessageBoxImage.Error);
                return 1;
            }

            // Silent CLI mode: MyArchive.exe -y [-o"C:\Dest"] [-p"password"]
            bool silent = false;
            string cliDest = null;
            string cliPw = "";
            for (int i = 0; i < args.Length; i++)
            {
                string a = args[i];
                if (a == "-y" || a == "--silent") silent = true;
                else if (a.StartsWith("-o")) cliDest = a.Length > 2 ? a.Substring(2).Trim('"') : (i + 1 < args.Length ? args[++i] : null);
                else if (a.StartsWith("-p")) cliPw = a.Length > 2 ? a.Substring(2).Trim('"') : (i + 1 < args.Length ? args[++i] : "");
            }

            if (silent)
            {
                string target = string.IsNullOrEmpty(cliDest)
                    ? Path.Combine(Path.GetDirectoryName(selfPath) ?? ".", Path.GetFileNameWithoutExtension(selfPath))
                    : cliDest;
                try
                {
                    ExtractSfxAsync(selfPath, footer, target, cliPw, null, CancellationToken.None).GetAwaiter().GetResult();
                    return 0;
                }
                catch (Exception ex)
                {
                    Console.Error.WriteLine("SFX ERROR: " + ex.Message);
                    return 2;
                }
            }

            var app = new Application();
            app.Run(new SfxWindow(selfPath, footer));
            return 0;
        }

        private static uint Crc32(byte[] buf, int offset, int len)
        {
            uint c = 0xFFFFFFFFu;
            for (int i = 0; i < len; i++)
            {
                c ^= buf[offset + i];
                for (int b = 0; b < 8; b++)
                    c = (c & 1) != 0 ? ((c >> 1) ^ 0xEDB88320u) : (c >> 1);
            }
            return ~c;
        }

        public static bool TryReadFooter(string exePath, out SfxFooter f)
        {
            f = new SfxFooter();
            try
            {
                using (var fs = File.OpenRead(exePath))
                {
                    if (fs.Length < 48) return false;
                    fs.Seek(-48, SeekOrigin.End);
                    byte[] buf = new byte[48];
                    if (fs.Read(buf, 0, 48) != 48) return false;
                    for (int i = 0; i < 8; i++) if (buf[40 + i] != Magic[i]) return false;
                    uint storedCrc = BitConverter.ToUInt32(buf, 36);
                    if (Crc32(buf, 0, 36) != storedCrc) return false;
                    f.EngineOffset = BitConverter.ToInt64(buf, 0);
                    f.EngineLen = BitConverter.ToInt64(buf, 8);
                    f.ArchiveOffset = BitConverter.ToInt64(buf, 16);
                    f.ArchiveLen = BitConverter.ToInt64(buf, 24);
                    f.Flags = BitConverter.ToUInt32(buf, 32);
                    if (f.EngineOffset <= 0 || f.EngineLen <= 0 || f.ArchiveOffset <= 0 || f.ArchiveLen <= 0) return false;
                    if (f.EngineOffset + f.EngineLen > fs.Length - 48) return false;
                    if (f.ArchiveOffset + f.ArchiveLen > fs.Length - 48) return false;
                    return true;
                }
            }
            catch { return false; }
        }

        private static void CopySlice(FileStream src, long offset, long len, string dstPath)
        {
            src.Seek(offset, SeekOrigin.Begin);
            using (var dst = File.Create(dstPath))
            {
                byte[] buf = new byte[131072];
                long rem = len;
                while (rem > 0)
                {
                    int n = src.Read(buf, 0, (int)Math.Min(buf.Length, rem));
                    if (n <= 0) throw new EndOfStreamException("SFX payload truncated.");
                    dst.Write(buf, 0, n);
                    rem -= n;
                }
            }
        }

        public static async Task ExtractSfxAsync(string selfPath, SfxFooter footer, string destDir, string password, Action<double, string> onProgress, CancellationToken ct)
        {
            string tmpDir = Path.Combine(Path.GetTempPath(), "asym-sfx-" + Guid.NewGuid().ToString("N"));
            Directory.CreateDirectory(tmpDir);
            try
            {
                string cliExe = Path.Combine(tmpDir, "asym-cli.exe");
                string arcFile = Path.Combine(tmpDir, "payload.ayz");
                string stageOut = Path.Combine(tmpDir, "out");

                if (onProgress != null) onProgress(8, IsTr() ? "Motor hazırlanıyor..." : "Preparing engine...");
                await Task.Run(() =>
                {
                    using (var fs = File.OpenRead(selfPath))
                    {
                        CopySlice(fs, footer.EngineOffset, footer.EngineLen, cliExe);
                        CopySlice(fs, footer.ArchiveOffset, footer.ArchiveLen, arcFile);
                    }
                }, ct);

                var psi = new ProcessStartInfo
                {
                    FileName = cliExe,
                    Arguments = "unpack \"" + arcFile + "\" \"" + stageOut + "\" --progress" + (!string.IsNullOrEmpty(password) ? " --password-env ASYM_SFX_PW" : ""),
                    UseShellExecute = false,
                    CreateNoWindow = true,
                    RedirectStandardOutput = true,
                    RedirectStandardError = true,
                    StandardErrorEncoding = Encoding.UTF8
                };
                if (!string.IsNullOrEmpty(password)) psi.EnvironmentVariables["ASYM_SFX_PW"] = password;

                var errSb = new StringBuilder();
                using (var proc = new Process { StartInfo = psi })
                {
                    proc.ErrorDataReceived += (s, e) =>
                    {
                        if (e.Data == null) return;
                        if (e.Data.StartsWith("ASYM_PROGRESS "))
                        {
                            var parts = e.Data.Split(new[] { ' ' }, 5);
                            if (parts.Length >= 4 && onProgress != null)
                            {
                                long done = 0, tot = 0;
                                long.TryParse(parts[2], out done);
                                long.TryParse(parts[3], out tot);
                                double pct = tot > 0 ? Math.Min(98.0, 12.0 + (double)done * 84.0 / tot) : 25.0;
                                string fn = parts.Length >= 5 ? parts[4] : "";
                                onProgress(pct, string.IsNullOrEmpty(fn) ? (IsTr() ? "Çıkartılıyor..." : "Extracting...") : fn);
                            }
                        }
                        else lock (errSb) errSb.AppendLine(e.Data);
                    };
                    proc.Start();
                    proc.BeginOutputReadLine();
                    proc.BeginErrorReadLine();
                    using (ct.Register(() => { try { if (!proc.HasExited) proc.Kill(); } catch { } }))
                        await Task.Run(() => proc.WaitForExit());
                    ct.ThrowIfCancellationRequested();
                    if (proc.ExitCode != 0)
                    {
                        string err = errSb.ToString().Trim();
                        if (err.Contains("WRONG_PASSWORD")) throw new UnauthorizedAccessException(IsTr() ? "Parola hatalı!" : "Wrong password!");
                        if (err.Contains("ENCRYPTED_ARCHIVE")) throw new UnauthorizedAccessException("PASSWORD_REQUIRED");
                        throw new Exception(string.IsNullOrEmpty(err) ? "Çıkartma başarısız." : err);
                    }
                }

                if (onProgress != null) onProgress(97, IsTr() ? "Dosyalar yerleştiriliyor..." : "Placing extracted files...");
                await Task.Run(() => CopyDirMerge(stageOut, destDir), ct);
                if (onProgress != null) onProgress(100, IsTr() ? "Tamamlandı (%100 SHA-256 doğrulandı)!" : "Completed (100% SHA-256 verified)!");
            }
            finally
            {
                try { if (Directory.Exists(tmpDir)) Directory.Delete(tmpDir, true); } catch { }
            }
        }

        private static void CopyDirMerge(string src, string dst)
        {
            Directory.CreateDirectory(dst);
            foreach (var f in Directory.GetFiles(src))
                File.Copy(f, Path.Combine(dst, Path.GetFileName(f)), true);
            foreach (var d in Directory.GetDirectories(src))
                CopyDirMerge(d, Path.Combine(dst, Path.GetFileName(d)));
        }

        public static bool IsTr()
        {
            try { return string.Equals(CultureInfo.CurrentUICulture.TwoLetterISOLanguageName, "tr", StringComparison.OrdinalIgnoreCase); }
            catch { return false; }
        }

        public static bool IsDark()
        {
            try
            {
                using (var k = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"))
                    if (k != null) { object v = k.GetValue("AppsUseLightTheme"); if (v is int) return ((int)v) == 0; }
            }
            catch { }
            return true;
        }
    }

    public class SfxWindow : Window
    {
        [DllImport("dwmapi.dll")]
        private static extern int DwmSetWindowAttribute(IntPtr hwnd, int attr, ref int val, int sz);

        private readonly string _selfPath;
        private readonly SfxFooter _footer;
        private readonly TextBox _destBox;
        private readonly PasswordBox _pwBox;
        private readonly CheckBox _openChk;
        private readonly TextBlock _statTxt;
        private readonly Border _progFill;
        private readonly Button _goBtn;
        private readonly Button _cancelBtn;
        private CancellationTokenSource _cts;

        private static SolidColorBrush B(string hex) { var b = (SolidColorBrush)new BrushConverter().ConvertFromString(hex); b.Freeze(); return b; }

        public SfxWindow(string selfPath, SfxFooter footer)
        {
            _selfPath = selfPath;
            _footer = footer;
            bool tr = Program.IsTr();
            bool dark = Program.IsDark();
            bool isEnc = (footer.Flags & 1) != 0;

            var bg = B(dark ? "#1B1B1B" : "#F3F3F3");
            var card = B(dark ? "#252525" : "#FFFFFF");
            var bd = B(dark ? "#383838" : "#D5D5D5");
            var fg = B(dark ? "#F0F0F0" : "#1A1A1A");
            var sub = B(dark ? "#A6A6A6" : "#555555");
            var acc = B(dark ? "#4CC2FF" : "#0067C0");

            string stem = Path.GetFileNameWithoutExtension(selfPath);
            string defDest = Path.Combine(Path.GetDirectoryName(selfPath) ?? Environment.GetFolderPath(Environment.SpecialFolder.Desktop), stem);

            Title = stem + " — Asym Archiver SFX";
            Width = 510;
            SizeToContent = SizeToContent.Height;
            MinHeight = isEnc ? 355 : 300;
            ResizeMode = ResizeMode.NoResize;
            WindowStartupLocation = WindowStartupLocation.CenterScreen;
            Background = bg;
            Foreground = fg;
            FontFamily = new FontFamily("Segoe UI");
            Loaded += (s, e) => { try { int v = dark ? 1 : 0; DwmSetWindowAttribute(new WindowInteropHelper(this).Handle, 20, ref v, 4); } catch { } };

            var sp = new StackPanel { Margin = new Thickness(20, 16, 20, 20) };
            sp.Children.Add(new TextBlock { Text = Path.GetFileName(selfPath), FontSize = 15, FontWeight = FontWeights.SemiBold, Foreground = fg });
            sp.Children.Add(new TextBlock { Text = tr ? "Kendini Açan Asym Arşivi (SFX · %100 SHA-256 doğrulamalı)" : "Asym Self-Extracting Archive (SFX · 100% SHA-256 verified)", FontSize = 11.5, Foreground = sub, Margin = new Thickness(0, 2, 0, 14) });

            sp.Children.Add(new TextBlock { Text = tr ? "Hedef Klasör:" : "Destination Folder:", FontSize = 12, Foreground = sub, Margin = new Thickness(0, 0, 0, 4) });
            var row = new DockPanel { Margin = new Thickness(0, 0, 0, 10) };
            var browse = new Button { Content = tr ? "Gözat..." : "Browse...", Height = 30, Padding = new Thickness(12, 0, 12, 0), Margin = new Thickness(6, 0, 0, 0), Background = card, Foreground = fg, BorderBrush = bd };
            DockPanel.SetDock(browse, Dock.Right);
            row.Children.Add(browse);
            _destBox = new TextBox { Text = defDest, Height = 30, VerticalContentAlignment = VerticalAlignment.Center, Padding = new Thickness(8, 0, 8, 0), Background = card, Foreground = fg, BorderBrush = bd, CaretBrush = fg };
            row.Children.Add(_destBox);
            sp.Children.Add(row);

            if (isEnc)
            {
                sp.Children.Add(new TextBlock { Text = tr ? "Parola (AES-256-GCM):" : "Password (AES-256-GCM):", FontSize = 12, Foreground = sub, Margin = new Thickness(0, 0, 0, 4) });
                _pwBox = new PasswordBox { Height = 30, VerticalContentAlignment = VerticalAlignment.Center, Padding = new Thickness(8, 0, 8, 0), Background = card, Foreground = fg, BorderBrush = bd, Margin = new Thickness(0, 0, 0, 10) };
                sp.Children.Add(_pwBox);
            }

            _openChk = new CheckBox { Content = tr ? "Çıkartma bitince klasörü aç" : "Open folder when finished", IsChecked = true, Foreground = fg, FontSize = 12, Margin = new Thickness(0, 0, 0, 12) };
            sp.Children.Add(_openChk);

            _statTxt = new TextBlock { Text = tr ? "Hazır" : "Ready", FontSize = 11.5, Foreground = sub, Margin = new Thickness(0, 0, 0, 5), TextTrimming = TextTrimming.CharacterEllipsis };
            sp.Children.Add(_statTxt);
            var track = new Border { Height = 8, CornerRadius = new CornerRadius(4), Background = bd, Margin = new Thickness(0, 0, 0, 14) };
            _progFill = new Border { Height = 8, Width = 0, CornerRadius = new CornerRadius(4), Background = acc, HorizontalAlignment = HorizontalAlignment.Left };
            track.Child = _progFill;
            sp.Children.Add(track);

            var foot = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 4, 0, 2) };
            _cancelBtn = new Button { Content = tr ? "İptal" : "Cancel", Height = 32, MinWidth = 84, Padding = new Thickness(16, 0, 16, 0), Background = card, Foreground = fg, BorderBrush = bd };
            _goBtn = new Button { Content = tr ? "Çıkart" : "Extract", Height = 32, MinWidth = 96, Padding = new Thickness(22, 0, 22, 0), Margin = new Thickness(8, 0, 0, 0), Background = acc, Foreground = B("#FFFFFF"), BorderBrush = acc, FontWeight = FontWeights.SemiBold, IsDefault = true };
            foot.Children.Add(_cancelBtn); foot.Children.Add(_goBtn);
            sp.Children.Add(foot);
            Content = sp;

            browse.Click += (s, e) =>
            {
                using (var dlg = new System.Windows.Forms.FolderBrowserDialog { SelectedPath = _destBox.Text })
                    if (dlg.ShowDialog() == System.Windows.Forms.DialogResult.OK) _destBox.Text = dlg.SelectedPath;
            };
            _cancelBtn.Click += (s, e) => { if (_cts != null) { try { _cts.Cancel(); } catch { } } else Close(); };
            _goBtn.Click += async (s, e) => await StartExtractAsync(tr);
        }

        private async Task StartExtractAsync(bool tr)
        {
            string dest = _destBox.Text.Trim();
            if (string.IsNullOrEmpty(dest)) return;
            _goBtn.IsEnabled = false;
            _cts = new CancellationTokenSource();
            try
            {
                string pw = _pwBox != null ? _pwBox.Password : "";
                await Program.ExtractSfxAsync(_selfPath, _footer, dest, pw, (pct, msg) =>
                {
                    Dispatcher.BeginInvoke(new Action(() =>
                    {
                        _progFill.Width = Math.Max(4, Math.Min(456, 456.0 * pct / 100.0));
                        _statTxt.Text = msg;
                    }));
                }, _cts.Token);
                if (_openChk.IsChecked == true && Directory.Exists(dest))
                    try { Process.Start(new ProcessStartInfo("explorer.exe", "\"" + dest + "\"") { UseShellExecute = true }); } catch { }
                Close();
            }
            catch (OperationCanceledException)
            {
                _statTxt.Text = tr ? "İptal edildi." : "Cancelled.";
            }
            catch (Exception ex)
            {
                MessageBox.Show(this, ex.Message, "Asym Archiver SFX", MessageBoxButton.OK, MessageBoxImage.Error);
            }
            finally
            {
                _cts = null;
                _goBtn.IsEnabled = true;
            }
        }
    }
}
