using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Security.Cryptography;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace AsymApp
{
    public class PackRequest
    {
        public List<string> Sources { get; set; }
        public string OutputPath { get; set; }
        public string Format { get; set; }
        public string Preset { get; set; }
        public string Password { get; set; }
        public int Threads { get; set; }
        public long SplitBytes { get; set; }
        public bool VerifyAfter { get; set; }
        public bool DeleteSourcesAfter { get; set; }
        public int RecoveryPct { get; set; }
        public bool CreateSfx { get; set; }
        public bool ShutdownAfter { get; set; }
        public PackRequest() { Sources = new List<string>(); Format = "AYZ"; Preset = "balanced"; }
    }

    public class ExtractRequest
    {
        public string DestFolder { get; set; }
        public bool IntoSubfolder { get; set; }
        public bool OpenFolderAfter { get; set; }
        public bool ShutdownAfter { get; set; }
    }

    public class BatchConvertRequest
    {
        public List<string> Sources { get; set; }
        public string OutputDir { get; set; }
        public string Preset { get; set; }
        public int RecoveryPct { get; set; }
        public bool ShutdownAfter { get; set; }
        public BatchConvertRequest() { Sources = new List<string>(); Preset = "balanced"; }
    }

    public class ConvertRequest
    {
        public string SourceArchive { get; set; }
        public string DestAsyc { get; set; }
        public string Preset { get; set; }
        public ConvertRequest() { Preset = "balanced"; }
    }

    public static class UiFactory
    {
        public static Button MakeButton(string text, AppPalette pal, bool primary = false, double height = 31, double padH = 14)
        {
            var btn = new Button
            {
                Content = text,
                Height = height,
                Padding = new Thickness(padH, 0, padH, 0),
                FontFamily = new FontFamily("Segoe UI"),
                FontSize = 12.5,
                FontWeight = primary ? FontWeights.SemiBold : FontWeights.Normal,
                Foreground = primary ? Brushes.White : pal.Text,
                Background = primary ? (Brush)pal.Accent : pal.Bar,
                BorderBrush = primary ? (Brush)pal.Accent : pal.Border,
                BorderThickness = new Thickness(1),
                Cursor = Cursors.Hand
            };
            var tpl = new ControlTemplate(typeof(Button));
            var bd = new FrameworkElementFactory(typeof(Border));
            bd.Name = "bd";
            bd.SetValue(Border.CornerRadiusProperty, new CornerRadius(4));
            bd.SetValue(Border.BackgroundProperty, new TemplateBindingExtension(Button.BackgroundProperty));
            bd.SetValue(Border.BorderBrushProperty, new TemplateBindingExtension(Button.BorderBrushProperty));
            bd.SetValue(Border.BorderThicknessProperty, new TemplateBindingExtension(Button.BorderThicknessProperty));
            bd.SetValue(Border.PaddingProperty, new TemplateBindingExtension(Button.PaddingProperty));
            var cp = new FrameworkElementFactory(typeof(ContentPresenter));
            cp.SetValue(ContentPresenter.HorizontalAlignmentProperty, HorizontalAlignment.Center);
            cp.SetValue(ContentPresenter.VerticalAlignmentProperty, VerticalAlignment.Center);
            bd.AppendChild(cp);
            tpl.VisualTree = bd;

            var trigHover = new Trigger { Property = UIElement.IsMouseOverProperty, Value = true };
            if (!primary)
                trigHover.Setters.Add(new Setter(Border.BackgroundProperty, pal.Hover, "bd"));
            else
                trigHover.Setters.Add(new Setter(UIElement.OpacityProperty, 0.88, "bd"));
            tpl.Triggers.Add(trigHover);

            var trigDis = new Trigger { Property = UIElement.IsEnabledProperty, Value = false };
            trigDis.Setters.Add(new Setter(UIElement.OpacityProperty, 0.42, "bd"));
            tpl.Triggers.Add(trigDis);

            btn.Template = tpl;
            return btn;
        }

        public static TextBox MakeTextBox(AppPalette pal, string text = "", double height = 30)
        {
            return new TextBox
            {
                Text = text ?? "",
                Height = height,
                VerticalContentAlignment = VerticalAlignment.Center,
                Padding = new Thickness(8, 0, 8, 0),
                FontFamily = new FontFamily("Segoe UI"),
                FontSize = 12.5,
                Background = pal.InputBg,
                Foreground = pal.Text,
                CaretBrush = pal.Accent,
                BorderBrush = pal.Border,
                BorderThickness = new Thickness(1)
            };
        }

        public static CheckBox MakeCheck(string text, AppPalette pal, bool isChecked = false)
        {
            return new CheckBox
            {
                Content = text,
                IsChecked = isChecked,
                Foreground = pal.Text,
                FontSize = 12.5,
                VerticalContentAlignment = VerticalAlignment.Center,
                Margin = new Thickness(0, 4, 0, 4)
            };
        }

        public static string PickFolder(string title, string initialPath = null)
        {
            using (var dlg = new System.Windows.Forms.FolderBrowserDialog())
            {
                dlg.Description = title;
                dlg.ShowNewFolderButton = true;
                if (!string.IsNullOrEmpty(initialPath) && Directory.Exists(initialPath)) dlg.SelectedPath = initialPath;
                if (dlg.ShowDialog() == System.Windows.Forms.DialogResult.OK)
                    return dlg.SelectedPath;
            }
            return null;
        }

        public static void ApplyDialogTheme(Window win, AppPalette pal)
        {
            win.Resources[typeof(ComboBox)] = UiTemplates.CreateComboBoxStyle(pal);
            win.Resources[typeof(ComboBoxItem)] = UiTemplates.CreateComboBoxItemStyle(pal);
            win.Resources[typeof(System.Windows.Controls.Primitives.ScrollBar)] = UiTemplates.CreateScrollBarStyle(pal);
        }
    }

    // ==================== WINRAR-STYLE MINI PROGRESS DIALOG FOR RIGHT-CLICK QUICK ACTIONS ====================
    public class QuickOperationWindow : Window
    {
        private readonly AppPalette _pal;
        private readonly TextBlock _titleTxt;
        private readonly TextBlock _fileTxt;
        private readonly TextBlock _statLeft;
        private readonly TextBlock _statRight;
        private readonly Border _progFill;
        private readonly Button _cancelBtn;
        private readonly CancellationTokenSource _cts = new CancellationTokenSource();
        private readonly Func<Action<string, ProgressInfo>, CancellationToken, Task<string>> _work;
        private bool _done;

        public QuickOperationWindow(AppPalette pal, string winTitle, string initialFile, Func<Action<string, ProgressInfo>, CancellationToken, Task<string>> work)
        {
            _pal = pal;
            _work = work;

            Title = winTitle + " — Asym Archiver";
            Width = 490;
            Height = 245;
            ResizeMode = ResizeMode.CanMinimize;
            WindowStartupLocation = WindowStartupLocation.CenterScreen;
            Background = pal.Bg;
            Foreground = pal.Text;
            FontFamily = new FontFamily("Segoe UI");
            UiFactory.ApplyDialogTheme(this, pal);

            var root = new Grid { Margin = new Thickness(20, 16, 20, 16) };
            root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
            root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });

            var sp = new StackPanel();
            _titleTxt = new TextBlock { Text = winTitle, FontSize = 15, FontWeight = FontWeights.SemiBold, Foreground = pal.Text };
            sp.Children.Add(_titleTxt);

            _fileTxt = new TextBlock { Text = initialFile ?? "", FontSize = 12, Foreground = pal.SubText, Margin = new Thickness(0, 5, 0, 14), TextTrimming = TextTrimming.CharacterEllipsis };
            sp.Children.Add(_fileTxt);

            var statRow = new DockPanel { Margin = new Thickness(0, 0, 0, 6) };
            _statRight = new TextBlock { Text = "0%", FontSize = 12, FontWeight = FontWeights.SemiBold, Foreground = pal.Accent };
            DockPanel.SetDock(_statRight, Dock.Right);
            statRow.Children.Add(_statRight);
            _statLeft = new TextBlock { Text = AppSettings.Lang == "en" ? "Preparing..." : "Hazırlanıyor...", FontSize = 11.5, Foreground = pal.Muted };
            statRow.Children.Add(_statLeft);
            sp.Children.Add(statRow);

            var track = new Border { Height = 10, CornerRadius = new CornerRadius(5), Background = pal.Border };
            _progFill = new Border { Height = 10, Width = 8, CornerRadius = new CornerRadius(5), Background = pal.Accent, HorizontalAlignment = HorizontalAlignment.Left };
            track.Child = _progFill;
            sp.Children.Add(track);

            root.Children.Add(sp);

            var foot = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 16, 0, 0) };
            var bgBtn = UiFactory.MakeButton(AppSettings.Lang == "en" ? "Background" : "Arka Plana Al", pal, false, 30, 12);
            bgBtn.Margin = new Thickness(0, 0, 8, 0);
            bgBtn.Click += (s, e) => WindowState = WindowState.Minimized;

            _cancelBtn = UiFactory.MakeButton(L.T("cancel"), pal, false, 30, 14);
            _cancelBtn.Click += (s, e) =>
            {
                if (_done) { Close(); return; }
                _cancelBtn.IsEnabled = false;
                _statLeft.Text = AppSettings.Lang == "en" ? "Cancelling..." : "İptal ediliyor...";
                try { _cts.Cancel(); } catch { }
            };
            foot.Children.Add(bgBtn);
            foot.Children.Add(_cancelBtn);
            Grid.SetRow(foot, 1);
            root.Children.Add(foot);

            Content = root;
            Closing += (s, e) => { if (!_done) { try { _cts.Cancel(); } catch { } } };
            Loaded += async (s, e) =>
            {
                DwmHelper.ApplyTitleBarTheme(this, pal.IsDark);
                await RunAsync();
            };
        }

        private async Task RunAsync()
        {
            try
            {
                string finalMsg = await _work((curItem, p) =>
                {
                    Dispatcher.BeginInvoke(new Action(() =>
                    {
                        bool isEn = AppSettings.Lang == "en";
                        if (p != null && !string.IsNullOrEmpty(p.CurrentFile))
                            _fileTxt.Text = p.CurrentFile;
                        else if (!string.IsNullOrEmpty(curItem))
                            _fileTxt.Text = curItem;

                        if (p != null)
                        {
                            string st = (p.Stage ?? "").ToLowerInvariant();
                            if (st == "scan")
                            {
                                double pulse = 18.0 + ((p.DoneBytes % 25) * 2.5);
                                _progFill.Width = Math.Min(110, pulse);
                                _statRight.Text = isEn ? "Scanning" : "Taranıyor";
                                _statLeft.Text = isEn
                                    ? string.Format("Scanning files: {0:N0} found  ·  {1:0.0}s", p.DoneBytes, p.ElapsedSec)
                                    : string.Format("Dosyalar taranıyor: {0:N0} bulundu  ·  {1:0.0}s", p.DoneBytes, p.ElapsedSec);
                            }
                            else if (st == "hash")
                            {
                                double pct = Math.Max(2.0, Math.Min(18.0, 2.0 + p.Percent * 0.16));
                                _progFill.Width = Math.Max(8, Math.Min(450, 450.0 * pct / 100.0));
                                _statRight.Text = string.Format("{0:0}%", pct);
                                string bytesStr = p.TotalBytes > 0
                                    ? string.Format("{0} / {1}", ArchiveBackend.FormatBytes(p.DoneBytes), ArchiveBackend.FormatBytes(p.TotalBytes))
                                    : "";
                                _statLeft.Text = (isEn ? "Indexing: " : "Hazırlanıyor: ") + bytesStr + string.Format("  ·  {0:0.0}s", p.ElapsedSec);
                            }
                            else
                            {
                                double dispPct = st == "pack" ? (18.0 + p.Percent * 0.82) : p.Percent;
                                double pct = Math.Max(1.0, Math.Min(100.0, dispPct));
                                _progFill.Width = Math.Max(8, Math.Min(450, 450.0 * pct / 100.0));
                                _statRight.Text = string.Format("{0:0}%", pct);
                                string bytesStr = p.TotalBytes > 0
                                    ? string.Format("{0} / {1}", ArchiveBackend.FormatBytes(p.DoneBytes), ArchiveBackend.FormatBytes(p.TotalBytes))
                                    : "";
                                string spd = p.SpeedMBps > 0.1 ? string.Format("  ·  {0:0.0} MB/s", p.SpeedMBps) : "";
                                string eta = "";
                                if (p.Percent >= 3.0 && p.Percent < 99.5 && p.ElapsedSec >= 0.5)
                                {
                                    double remSec = p.ElapsedSec * (100.0 - p.Percent) / p.Percent;
                                    if (remSec >= 1.0 && remSec < 36000.0)
                                        eta = isEn
                                            ? string.Format("  ·  ~{0:0}s left", remSec)
                                            : string.Format("  ·  ~{0:0} sn kaldı", remSec);
                                }
                                _statLeft.Text = string.Format("{0}{1}  ·  {2:0.0}s{3}", bytesStr, spd, p.ElapsedSec, eta);
                            }
                        }
                    }));
                }, _cts.Token);

                _done = true;
                _progFill.Width = 450;
                _statRight.Text = "100%";
                if (!string.IsNullOrEmpty(finalMsg))
                {
                    // Show completion message briefly only when caller explicitly requests confirmation (e.g. Integrity Test)
                    MessageBox.Show(this, finalMsg, "Asym Archiver", MessageBoxButton.OK, MessageBoxImage.Information);
                }
                Close();
            }
            catch (OperationCanceledException)
            {
                _done = true;
                Close();
            }
            catch (Exception ex)
            {
                _done = true;
                MessageBox.Show(this, ex.Message, "Asym Archiver", MessageBoxButton.OK, MessageBoxImage.Error);
                Close();
            }
        }
    }

    // ==================== FEEDBACK & BUG REPORT DIALOG ====================
    public class FeedbackDialog : Window
    {
        public FeedbackDialog(AppPalette pal)
        {
            bool isEn = AppSettings.Lang == "en";
            Title = isEn ? "Feedback & Bug Report" : "Geri Bildirim ve Hata Bildirimi";
            Width = 500;
            SizeToContent = SizeToContent.Height;
            ResizeMode = ResizeMode.NoResize;
            WindowStartupLocation = WindowStartupLocation.CenterOwner;
            Background = pal.Bg;
            Foreground = pal.Text;
            FontFamily = new FontFamily("Segoe UI");
            UiFactory.ApplyDialogTheme(this, pal);
            Loaded += (s, e) => DwmHelper.ApplyTitleBarTheme(this, pal.IsDark);

            string arch = Environment.GetEnvironmentVariable("PROCESSOR_ARCHITECTURE") ?? (Environment.Is64BitOperatingSystem ? "AMD64" : "x86");
            string sysInfo = string.Format("Asym Archiver v1.0.1 | OS: {0} ({1}) | Lang: {2}",
                Environment.OSVersion.VersionString, arch, AppSettings.Lang.ToUpperInvariant());

            var sp = new StackPanel { Margin = new Thickness(20, 16, 20, 18) };
            sp.Children.Add(new TextBlock
            {
                Text = isEn ? "💬 Send Feedback or Report a Bug" : "💬 Geri Bildirim Gönder veya Hata Bildir",
                FontSize = 15,
                FontWeight = FontWeights.SemiBold,
                Foreground = pal.Text,
                Margin = new Thickness(0, 0, 0, 8)
            });
            sp.Children.Add(new TextBlock
            {
                Text = isEn
                    ? "Found a bug, a format you want supported, or a UI improvement idea?\nFeedback is tracked directly on GitHub Issues — fast, transparent, and no account spam."
                    : "Bir hata buldun, yeni bir dosya formatı eklenmesini istiyorsun ya da arayüz için bir önerin mi var?\nGeri bildirimler doğrudan GitHub Issues üzerinden takip edilir.",
                FontSize = 12,
                Foreground = pal.SubText,
                TextWrapping = TextWrapping.Wrap,
                LineHeight = 18,
                Margin = new Thickness(0, 0, 0, 12)
            });

            var infoBox = new Border
            {
                Background = pal.Panel,
                BorderBrush = pal.Border,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(5),
                Padding = new Thickness(10, 8, 10, 8),
                Margin = new Thickness(0, 0, 0, 14)
            };
            var infoDock = new DockPanel();
            var bCopy = UiFactory.MakeButton(isEn ? "Copy Info" : "Bilgiyi Kopyala", pal, false, 26, 10);
            bCopy.Click += (s, e) =>
            {
                try { Clipboard.SetText(sysInfo); bCopy.Content = isEn ? "Copied ✓" : "Kopyalandı ✓"; } catch { }
            };
            DockPanel.SetDock(bCopy, Dock.Right);
            infoDock.Children.Add(bCopy);
            infoDock.Children.Add(new TextBlock
            {
                Text = sysInfo,
                FontSize = 11,
                Foreground = pal.SubText,
                VerticalAlignment = VerticalAlignment.Center,
                TextTrimming = TextTrimming.CharacterEllipsis,
                Margin = new Thickness(0, 0, 8, 0)
            });
            infoBox.Child = infoDock;
            sp.Children.Add(infoBox);

            var row = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right };
            var bFeature = UiFactory.MakeButton(isEn ? "💡 Suggest Feature" : "💡 Özellik Öner", pal, false, 32, 12);
            bFeature.Click += (s, e) => { try { Process.Start(new ProcessStartInfo("https://github.com/Beratcyln/Asym/issues/new?template=feature_request.md") { UseShellExecute = true }); } catch { } };
            var bBug = UiFactory.MakeButton(isEn ? "🐛 Report Bug" : "🐛 Hata Bildir", pal, true, 32, 14);
            bBug.Margin = new Thickness(8, 0, 0, 0);
            bBug.Click += (s, e) => { try { Process.Start(new ProcessStartInfo("https://github.com/Beratcyln/Asym/issues/new?template=bug_report.md") { UseShellExecute = true }); } catch { } };
            var bClose = UiFactory.MakeButton(L.T("close"), pal, false, 32, 12);
            bClose.Margin = new Thickness(8, 0, 0, 0);
            bClose.Click += (s, e) => Close();
            row.Children.Add(bFeature); row.Children.Add(bBug); row.Children.Add(bClose);
            sp.Children.Add(row);
            Content = sp;
        }
    }

    // ==================== FILE CONFLICT RESOLUTION DIALOG ====================
    public enum ConflictAction { Rename, Replace, Skip, Cancel }

    public class FileConflictDialog : Window
    {
        public ConflictAction Choice { get; private set; }
        public bool ApplyToAll { get; private set; }

        public FileConflictDialog(AppPalette pal, string existingName, string suggestedName, bool showApplyAll)
        {
            Choice = ConflictAction.Cancel;
            bool isEn = AppSettings.Lang == "en";
            Title = isEn ? "File Already Exists" : "Aynı İsimde Dosya Zaten Var";
            Width = 500;
            SizeToContent = SizeToContent.Height;
            ResizeMode = ResizeMode.NoResize;
            WindowStartupLocation = WindowStartupLocation.CenterOwner;
            Background = pal.Bg;
            Foreground = pal.Text;
            FontFamily = new FontFamily("Segoe UI");
            UiFactory.ApplyDialogTheme(this, pal);
            Loaded += (s, e) => DwmHelper.ApplyTitleBarTheme(this, pal.IsDark);

            var sp = new StackPanel { Margin = new Thickness(20, 16, 20, 18) };
            sp.Children.Add(new TextBlock
            {
                Text = isEn ? "A file with the same name already exists" : "Bu isimde bir öğe hedefte zaten bulunuyor",
                FontSize = 14.5,
                FontWeight = FontWeights.SemiBold,
                Foreground = pal.Text,
                Margin = new Thickness(0, 0, 0, 8)
            });

            var nameBox = new Border
            {
                Background = pal.Panel,
                BorderBrush = pal.Border,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(5),
                Padding = new Thickness(10, 8, 10, 8),
                Margin = new Thickness(0, 0, 0, 10)
            };
            var nsp = new StackPanel();
            nsp.Children.Add(new TextBlock
            {
                Text = (isEn ? "Existing: " : "Mevcut: ") + existingName,
                FontSize = 12,
                FontWeight = FontWeights.SemiBold,
                Foreground = pal.Text,
                TextTrimming = TextTrimming.CharacterEllipsis
            });
            nsp.Children.Add(new TextBlock
            {
                Text = (isEn ? "New name option: " : "Yeni ad seçeneği: ") + suggestedName,
                FontSize = 11.5,
                Foreground = pal.Accent,
                Margin = new Thickness(0, 3, 0, 0),
                TextTrimming = TextTrimming.CharacterEllipsis
            });
            nameBox.Child = nsp;
            sp.Children.Add(nameBox);

            CheckBox cbAll = null;
            if (showApplyAll)
            {
                cbAll = new CheckBox
                {
                    Content = isEn ? "Apply this choice to all remaining conflicts" : "Bu seçimi kalan tüm çakışmalara uygula",
                    Foreground = pal.SubText,
                    FontSize = 12,
                    Margin = new Thickness(0, 0, 0, 12)
                };
                sp.Children.Add(cbAll);
            }

            var bRename = UiFactory.MakeButton(
                isEn ? ("Keep both — add as \"" + suggestedName + "\"") : ("Adını değiştirerek ekle  (\"" + suggestedName + "\")"),
                pal, true, 34, 14);
            bRename.HorizontalAlignment = HorizontalAlignment.Stretch;
            bRename.Margin = new Thickness(0, 0, 0, 7);
            bRename.Click += (s, e) => { Choice = ConflictAction.Rename; ApplyToAll = cbAll != null && cbAll.IsChecked == true; DialogResult = true; };

            var bReplace = UiFactory.MakeButton(
                isEn ? "Replace existing file" : "Var olanı değiştir (Üzerine yaz)",
                pal, false, 32, 14);
            bReplace.HorizontalAlignment = HorizontalAlignment.Stretch;
            bReplace.Margin = new Thickness(0, 0, 0, 7);
            bReplace.Click += (s, e) => { Choice = ConflictAction.Replace; ApplyToAll = cbAll != null && cbAll.IsChecked == true; DialogResult = true; };

            var bSkip = UiFactory.MakeButton(
                isEn ? (showApplyAll ? "Skip this file" : "Cancel") : (showApplyAll ? "Bu dosyadan vazgeç (Atla)" : "Vazgeç"),
                pal, false, 32, 14);
            bSkip.HorizontalAlignment = HorizontalAlignment.Stretch;
            bSkip.Click += (s, e) => { Choice = showApplyAll ? ConflictAction.Skip : ConflictAction.Cancel; ApplyToAll = cbAll != null && cbAll.IsChecked == true; DialogResult = false; };

            sp.Children.Add(bRename);
            sp.Children.Add(bReplace);
            sp.Children.Add(bSkip);
            Content = sp;
        }
    }

    // ==================== 1. WINRAR-STYLE CREATE ARCHIVE DIALOG ====================
    public class CreateArchiveDialog : Window
    {
        public PackRequest Result { get; private set; }
        private readonly List<string> _sources = new List<string>();
        private readonly ListBox _srcList;
        private readonly TextBox _outBox;
        private readonly ComboBox _fmtBox;
        private readonly ComboBox _lvlBox;
        private readonly ComboBox _splitBox;
        private readonly ComboBox _thrBox;
        private readonly ComboBox _recBox;
        private readonly PasswordBox _pwBox;
        private readonly StackPanel _pwPanel;
        private readonly CheckBox _chkVerify;
        private readonly CheckBox _chkDelSrc;
        private readonly CheckBox _chkSfx;
        private readonly CheckBox _chkShutdown;

        public CreateArchiveDialog(AppPalette pal, List<string> initialSources, string currentDir)
        {
            Title = L.T("create_title");
            Width = 600;
            Height = 685;
            WindowStartupLocation = WindowStartupLocation.CenterOwner;
            ResizeMode = ResizeMode.NoResize;
            Background = pal.Bg;
            Foreground = pal.Text;
            FontFamily = new FontFamily("Segoe UI");
            UiFactory.ApplyDialogTheme(this, pal);
            Loaded += (s, e) => DwmHelper.ApplyTitleBarTheme(this, pal.IsDark);

            var root = new Grid { Margin = new Thickness(18, 14, 18, 14) };
            root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
            root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });

            var body = new StackPanel();

            // Output Archive Path (top — just like WinRAR!)
            body.Children.Add(new TextBlock { Text = L.T("output_lbl"), FontSize = 12, Foreground = pal.SubText, Margin = new Thickness(0, 0, 0, 4) });
            var outRow = new DockPanel { Margin = new Thickness(0, 0, 0, 12) };
            var bBrowse = UiFactory.MakeButton(L.T("browse"), pal, false, 30, 12);
            bBrowse.Margin = new Thickness(6, 0, 0, 0);
            DockPanel.SetDock(bBrowse, Dock.Right);
            outRow.Children.Add(bBrowse);
            _outBox = UiFactory.MakeTextBox(pal);
            outRow.Children.Add(_outBox);
            body.Children.Add(outRow);

            // Sources List
            var srcHdr = new DockPanel { Margin = new Thickness(0, 0, 0, 4) };
            srcHdr.Children.Add(new TextBlock { Text = L.T("sources_lbl"), FontSize = 12, Foreground = pal.SubText, VerticalAlignment = VerticalAlignment.Center });
            var srcBtns = new StackPanel { Orientation = Orientation.Horizontal };
            DockPanel.SetDock(srcBtns, Dock.Right);
            var bAddF = UiFactory.MakeButton(L.T("add_files"), pal, false, 25, 9);
            var bAddD = UiFactory.MakeButton(L.T("add_folder"), pal, false, 25, 9); bAddD.Margin = new Thickness(5, 0, 0, 0);
            var bClr = UiFactory.MakeButton(L.T("clear"), pal, false, 25, 9); bClr.Margin = new Thickness(5, 0, 0, 0);
            srcBtns.Children.Add(bAddF); srcBtns.Children.Add(bAddD); srcBtns.Children.Add(bClr);
            srcHdr.Children.Add(srcBtns);
            body.Children.Add(srcHdr);

            _srcList = new ListBox
            {
                Height = 84,
                Background = pal.InputBg,
                Foreground = pal.Text,
                BorderBrush = pal.Border,
                BorderThickness = new Thickness(1),
                FontSize = 12,
                Margin = new Thickness(0, 0, 0, 12)
            };
            body.Children.Add(_srcList);

            // Format + Method grid
            var g1 = new Grid { Margin = new Thickness(0, 0, 0, 10) };
            g1.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            g1.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(10) });
            g1.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1.8, GridUnitType.Star) });

            var pFmt = new StackPanel();
            pFmt.Children.Add(new TextBlock { Text = L.T("format_lbl"), FontSize = 12, Foreground = pal.SubText, Margin = new Thickness(0, 0, 0, 4) });
            _fmtBox = new ComboBox { Height = 30, FontSize = 12.5 };
            _fmtBox.Items.Add(".ayz (Asym)");
            _fmtBox.Items.Add(".zip (ZIP)");
            _fmtBox.Items.Add(".tar.gz (TAR.GZ)");
            _fmtBox.SelectedIndex = 0;
            pFmt.Children.Add(_fmtBox);
            g1.Children.Add(pFmt);

            var pLvl = new StackPanel(); Grid.SetColumn(pLvl, 2);
            pLvl.Children.Add(new TextBlock { Text = L.T("level_lbl"), FontSize = 12, Foreground = pal.SubText, Margin = new Thickness(0, 0, 0, 4) });
            _lvlBox = new ComboBox { Height = 30, FontSize = 12.5 };
            _lvlBox.Items.Add(L.T("lvl_fast"));
            _lvlBox.Items.Add(L.T("lvl_bal"));
            _lvlBox.Items.Add(L.T("lvl_max"));
            _lvlBox.SelectedIndex = 1;
            pLvl.Children.Add(_lvlBox);
            g1.Children.Add(pLvl);
            body.Children.Add(g1);

            // Split Volume + Recovery Record + Threads grid
            var g2 = new Grid { Margin = new Thickness(0, 0, 0, 10) };
            g2.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1.2, GridUnitType.Star) });
            g2.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(10) });
            g2.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1.3, GridUnitType.Star) });
            g2.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(10) });
            g2.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(0.8, GridUnitType.Star) });

            var pSplit = new StackPanel();
            pSplit.Children.Add(new TextBlock { Text = L.T("split_lbl"), FontSize = 12, Foreground = pal.SubText, Margin = new Thickness(0, 0, 0, 4) });
            _splitBox = new ComboBox { Height = 30, FontSize = 12.5 };
            _splitBox.Items.Add(L.T("split_none"));
            _splitBox.Items.Add("10 MB");
            _splitBox.Items.Add("50 MB");
            _splitBox.Items.Add("100 MB");
            _splitBox.Items.Add("500 MB");
            _splitBox.Items.Add("700 MB (CD)");
            _splitBox.Items.Add("1 GB");
            _splitBox.Items.Add("4 GB (FAT32)");
            _splitBox.SelectedIndex = 0;
            pSplit.Children.Add(_splitBox);
            g2.Children.Add(pSplit);

            var pRec = new StackPanel(); Grid.SetColumn(pRec, 2);
            pRec.Children.Add(new TextBlock { Text = L.T("rec_lbl"), FontSize = 12, Foreground = pal.SubText, Margin = new Thickness(0, 0, 0, 4) });
            _recBox = new ComboBox { Height = 30, FontSize = 12.5 };
            _recBox.Items.Add(L.T("rec_none"));
            _recBox.Items.Add("%3 (Hafif Koruma)");
            _recBox.Items.Add("%5 (Önerilen — WinRAR Standart)");
            _recBox.Items.Add("%10 (Yüksek Koruma)");
            _recBox.SelectedIndex = 0;
            pRec.Children.Add(_recBox);
            g2.Children.Add(pRec);

            var pThr = new StackPanel(); Grid.SetColumn(pThr, 4);
            pThr.Children.Add(new TextBlock { Text = L.T("threads_lbl"), FontSize = 12, Foreground = pal.SubText, Margin = new Thickness(0, 0, 0, 4) });
            _thrBox = new ComboBox { Height = 30, FontSize = 12.5 };
            _thrBox.Items.Add(L.T("auto_threads"));
            foreach (int t in new[] { 1, 2, 4, 8, 12, 16 })
                if (t <= Math.Max(4, Environment.ProcessorCount)) _thrBox.Items.Add(t.ToString());
            _thrBox.SelectedIndex = 0;
            pThr.Children.Add(_thrBox);
            g2.Children.Add(pThr);
            body.Children.Add(g2);

            // Password section
            _pwPanel = new StackPanel { Margin = new Thickness(0, 0, 0, 10) };
            _pwPanel.Children.Add(new TextBlock { Text = L.T("pw_lbl"), FontSize = 12, Foreground = pal.SubText, Margin = new Thickness(0, 0, 0, 4) });
            _pwBox = new PasswordBox
            {
                Height = 30,
                VerticalContentAlignment = VerticalAlignment.Center,
                Padding = new Thickness(8, 0, 8, 0),
                FontSize = 12.5,
                Background = pal.InputBg,
                Foreground = pal.Text,
                CaretBrush = pal.Accent,
                BorderBrush = pal.Border,
                BorderThickness = new Thickness(1)
            };
            _pwPanel.Children.Add(_pwBox);
            _pwPanel.Children.Add(new TextBlock { Text = L.T("pw_ph"), FontSize = 11, Foreground = pal.Muted, Margin = new Thickness(0, 3, 0, 0) });
            body.Children.Add(_pwPanel);

            // WinRAR-style archiving options
            var optBox = new Border { Background = pal.Panel, BorderBrush = pal.Border, BorderThickness = new Thickness(1), CornerRadius = new CornerRadius(4), Padding = new Thickness(10, 6, 10, 6) };
            var optSp = new StackPanel();
            _chkSfx = UiFactory.MakeCheck(L.T("opt_sfx"), pal, false);
            _chkVerify = UiFactory.MakeCheck(L.T("opt_verify"), pal, false);
            _chkDelSrc = UiFactory.MakeCheck(L.T("opt_del_src"), pal, false);
            _chkShutdown = UiFactory.MakeCheck(L.T("opt_shutdown"), pal, false);
            optSp.Children.Add(_chkSfx);
            optSp.Children.Add(_chkVerify);
            optSp.Children.Add(_chkDelSrc);
            optSp.Children.Add(_chkShutdown);
            optBox.Child = optSp;
            body.Children.Add(optBox);

            root.Children.Add(body);

            var foot = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 12, 0, 0) };
            Grid.SetRow(foot, 1);
            var bCancel = UiFactory.MakeButton(L.T("cancel"), pal, false, 32, 18);
            var bOk = UiFactory.MakeButton(L.T("start_pack"), pal, true, 32, 20); bOk.Margin = new Thickness(8, 0, 0, 0); bOk.IsDefault = true;
            foot.Children.Add(bCancel); foot.Children.Add(bOk);
            root.Children.Add(foot);
            Content = root;

            if (initialSources != null)
            {
                foreach (var s in initialSources) AddSource(s);
                SuggestOutput(currentDir);
            }

            _fmtBox.SelectionChanged += (s, e) =>
            {
                bool isAyz = _fmtBox.SelectedIndex == 0;
                _pwPanel.IsEnabled = isAyz;
                _pwPanel.Opacity = isAyz ? 1.0 : 0.4;
                _chkSfx.IsEnabled = isAyz;
                if (!isAyz) _chkSfx.IsChecked = false;
                UpdateOutputExt(currentDir);
            };
            _chkSfx.Click += (s, e) => UpdateOutputExt(currentDir);
            bAddF.Click += (s, e) =>
            {
                var ofd = new Microsoft.Win32.OpenFileDialog { Multiselect = true };
                if (ofd.ShowDialog(this) == true) { foreach (var f in ofd.FileNames) AddSource(f); SuggestOutput(currentDir); }
            };
            bAddD.Click += (s, e) =>
            {
                var d = UiFactory.PickFolder(L.T("add_folder"), currentDir);
                if (!string.IsNullOrEmpty(d)) { AddSource(d); SuggestOutput(currentDir); }
            };
            bClr.Click += (s, e) => { _sources.Clear(); _srcList.Items.Clear(); };
            bBrowse.Click += (s, e) =>
            {
                var sfd = new Microsoft.Win32.SaveFileDialog
                {
                    Filter = "Asym Archive (*.ayz)|*.ayz|ZIP Archive (*.zip)|*.zip|TAR.GZ Archive (*.tar.gz)|*.tar.gz",
                    FilterIndex = _fmtBox.SelectedIndex + 1,
                    FileName = Path.GetFileName(_outBox.Text)
                };
                if (sfd.ShowDialog(this) == true) _outBox.Text = sfd.FileName;
            };
            bCancel.Click += (s, e) => DialogResult = false;
            bOk.Click += (s, e) =>
            {
                if (_sources.Count == 0) return;
                if (string.IsNullOrWhiteSpace(_outBox.Text)) SuggestOutput(currentDir);
                string fmt = _fmtBox.SelectedIndex == 0 ? "AYZ" : (_fmtBox.SelectedIndex == 1 ? "ZIP" : "TAR.GZ");
                string preset = _lvlBox.SelectedIndex == 0 ? "fast" : (_lvlBox.SelectedIndex == 2 ? "max" : "balanced");
                int thr = 0; if (_thrBox.SelectedIndex > 0) int.TryParse(_thrBox.SelectedItem.ToString(), out thr);
                long[] splitMap = { 0, 10L << 20, 50L << 20, 100L << 20, 500L << 20, 700L << 20, 1024L << 20, 4096L << 20 };
                long spBytes = (_splitBox.SelectedIndex >= 0 && _splitBox.SelectedIndex < splitMap.Length) ? splitMap[_splitBox.SelectedIndex] : 0;
                int[] recMap = { 0, 3, 5, 10 };
                int recPct = (fmt == "AYZ" && _recBox.SelectedIndex >= 0 && _recBox.SelectedIndex < recMap.Length) ? recMap[_recBox.SelectedIndex] : 0;
                Result = new PackRequest
                {
                    Sources = new List<string>(_sources),
                    OutputPath = _outBox.Text.Trim(),
                    Format = fmt,
                    Preset = preset,
                    Password = fmt == "AYZ" ? _pwBox.Password : "",
                    Threads = thr,
                    SplitBytes = spBytes,
                    VerifyAfter = _chkVerify.IsChecked == true,
                    DeleteSourcesAfter = _chkDelSrc.IsChecked == true,
                    RecoveryPct = recPct,
                    CreateSfx = fmt == "AYZ" && _chkSfx.IsChecked == true,
                    ShutdownAfter = _chkShutdown.IsChecked == true
                };
                DialogResult = true;
            };
        }

        private void AddSource(string p) { if (string.IsNullOrWhiteSpace(p) || _sources.Contains(p)) return; _sources.Add(p); _srcList.Items.Add(p); }
        private string SelectedExt()
        {
            if (_fmtBox.SelectedIndex == 0) return (_chkSfx != null && _chkSfx.IsChecked == true) ? ".exe" : ".ayz";
            return _fmtBox.SelectedIndex == 1 ? ".zip" : ".tar.gz";
        }
        private void SuggestOutput(string fallbackDir)
        {
            if (_sources.Count == 0 || !string.IsNullOrWhiteSpace(_outBox.Text)) return;
            string first = _sources[0].TrimEnd('\\', '/');
            string dir = Path.GetDirectoryName(first) ?? fallbackDir ?? Environment.GetFolderPath(Environment.SpecialFolder.Desktop);
            string name = _sources.Count == 1
                ? (Directory.Exists(first) ? Path.GetFileName(first) : Path.GetFileNameWithoutExtension(first))
                : Path.GetFileName(dir.TrimEnd('\\', '/'));
            if (string.IsNullOrEmpty(name)) name = "archive";
            _outBox.Text = ArchiveBackend.MakeUniquePath(Path.Combine(dir, name + SelectedExt()), false);
        }
        private void UpdateOutputExt(string fallbackDir)
        {
            if (string.IsNullOrWhiteSpace(_outBox.Text)) { SuggestOutput(fallbackDir); return; }
            string p = _outBox.Text.Trim();
            foreach (var ext in new[] { ".tar.gz", ".ayz", ".asyc", ".zip", ".exe" })
                if (p.EndsWith(ext, StringComparison.OrdinalIgnoreCase)) { p = p.Substring(0, p.Length - ext.Length); break; }
            _outBox.Text = p + SelectedExt();
        }
    }

    // ==================== 2. WINRAR-STYLE EXTRACT DIALOG ====================
    public class ExtractDialog : Window
    {
        public ExtractRequest Result { get; private set; }
        public ExtractDialog(AppPalette pal, string archivePath, string defaultDir)
        {
            Title = L.T("ext_title");
            Width = 500;
            Height = 280;
            WindowStartupLocation = WindowStartupLocation.CenterOwner;
            ResizeMode = ResizeMode.NoResize;
            Background = pal.Bg;
            Foreground = pal.Text;
            FontFamily = new FontFamily("Segoe UI");
            UiFactory.ApplyDialogTheme(this, pal);
            Loaded += (s, e) => DwmHelper.ApplyTitleBarTheme(this, pal.IsDark);

            var sp = new StackPanel { Margin = new Thickness(18, 14, 18, 14) };
            sp.Children.Add(new TextBlock { Text = Path.GetFileName(archivePath), FontSize = 13.5, FontWeight = FontWeights.SemiBold, Margin = new Thickness(0, 0, 0, 10) });
            sp.Children.Add(new TextBlock { Text = L.T("ext_dest"), FontSize = 12, Foreground = pal.SubText, Margin = new Thickness(0, 0, 0, 4) });
            var row = new DockPanel { Margin = new Thickness(0, 0, 0, 12) };
            var bb = UiFactory.MakeButton(L.T("browse"), pal, false, 30, 12);
            bb.Margin = new Thickness(6, 0, 0, 0); DockPanel.SetDock(bb, Dock.Right); row.Children.Add(bb);
            var tb = UiFactory.MakeTextBox(pal, defaultDir); row.Children.Add(tb);
            sp.Children.Add(row);

            var chkSub = UiFactory.MakeCheck(L.T("ext_sub"), pal, true);
            var chkOpen = UiFactory.MakeCheck(L.T("ext_open"), pal, false);
            var chkShut = UiFactory.MakeCheck(L.T("opt_shutdown"), pal, false);
            sp.Children.Add(chkSub); sp.Children.Add(chkOpen); sp.Children.Add(chkShut);

            var foot = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 14, 0, 0) };
            var bc = UiFactory.MakeButton(L.T("cancel"), pal, false, 32, 16);
            var bo = UiFactory.MakeButton(L.T("ext_start"), pal, true, 32, 22); bo.Margin = new Thickness(8, 0, 0, 0); bo.IsDefault = true;
            foot.Children.Add(bc); foot.Children.Add(bo);
            sp.Children.Add(foot);
            Content = sp;

            bb.Click += (s, e) => { var d = UiFactory.PickFolder(L.T("ext_dest"), tb.Text); if (!string.IsNullOrEmpty(d)) tb.Text = d; };
            bc.Click += (s, e) => DialogResult = false;
            bo.Click += (s, e) =>
            {
                if (string.IsNullOrWhiteSpace(tb.Text)) return;
                Result = new ExtractRequest { DestFolder = tb.Text.Trim(), IntoSubfolder = chkSub.IsChecked == true, OpenFolderAfter = chkOpen.IsChecked == true, ShutdownAfter = chkShut.IsChecked == true };
                DialogResult = true;
            };
        }
    }

    // ==================== 3. ARCHIVE INFO DIALOG (Alt+I) ====================
    public class ArchiveInfoDialog : Window
    {
        public ArchiveInfoDialog(AppPalette pal, ArchiveListing listing, string sha256, ArchiveMetaInfo meta = null)
        {
            Title = L.T("info_title") + " — " + Path.GetFileName(listing.ArchivePath);
            Width = 530;
            Height = 400;
            WindowStartupLocation = WindowStartupLocation.CenterOwner;
            ResizeMode = ResizeMode.NoResize;
            Background = pal.Bg;
            Foreground = pal.Text;
            FontFamily = new FontFamily("Segoe UI");
            UiFactory.ApplyDialogTheme(this, pal);
            Loaded += (s, e) => DwmHelper.ApplyTitleBarTheme(this, pal.IsDark);

            var sp = new StackPanel { Margin = new Thickness(18, 14, 18, 14) };
            int fileCnt = listing.Entries.Count(x => !x.IsDir);
            int dirCnt = listing.Entries.Count(x => x.IsDir);
            double ratio = listing.RawBytes > 0 ? (listing.ArchiveBytes * 100.0 / listing.RawBytes) : 100.0;
            double saved = Math.Max(0, 100.0 - ratio);

            string recLabel = (meta != null && meta.HasRecovery) ? string.Format("%{0} Reed-Solomon (Onarılabilir)", meta.RecoveryPct) : "Yok";
            string lockLabel = (meta != null && meta.Locked) ? "Kilitli (Salt-Okunur)" : "Normal";
            var rows = new[]
            {
                Tuple.Create("Arşiv Adı", Path.GetFileName(listing.ArchivePath)),
                Tuple.Create("Konum", Path.GetDirectoryName(listing.ArchivePath) ?? ""),
                Tuple.Create("Biçim", listing.Format + (listing.IsEncrypted ? "  (AES-256-GCM Şifreli)" : "  (Şifresiz)")),
                Tuple.Create("Kurtarma Kaydı", recLabel + "  ·  Durum: " + lockLabel),
                Tuple.Create("İçerik", string.Format("{0} dosya, {1} klasör", fileCnt, dirCnt)),
                Tuple.Create("Orijinal Boyut", listing.RawBytes > 0 ? ArchiveBackend.FormatBytes(listing.RawBytes) : "—"),
                Tuple.Create("Arşiv Boyutu", ArchiveBackend.FormatBytes(listing.ArchiveBytes)),
                Tuple.Create("Sıkıştırma Oranı", listing.RawBytes > 0 ? string.Format("{0:0.0}%  ({1:0.0}% tasarruf)", ratio, saved) : "—"),
                Tuple.Create("SHA-256", sha256 ?? "—")
            };

            var card = new Border { Background = pal.Panel, BorderBrush = pal.Border, BorderThickness = new Thickness(1), CornerRadius = new CornerRadius(4), Padding = new Thickness(12, 8, 12, 8) };
            var g = new Grid();
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(130) });
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            for (int i = 0; i < rows.Length; i++)
            {
                g.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
                var k = new TextBlock { Text = rows[i].Item1, FontSize = 12, Foreground = pal.SubText, Margin = new Thickness(0, 4, 8, 4) };
                var v = new TextBox { Text = rows[i].Item2, IsReadOnly = true, BorderThickness = new Thickness(0), Background = Brushes.Transparent, Foreground = pal.Text, FontSize = 12, FontFamily = i == 8 ? new FontFamily("Consolas") : new FontFamily("Segoe UI"), Margin = new Thickness(0, 3, 0, 3) };
                Grid.SetRow(k, i); Grid.SetColumn(k, 0);
                Grid.SetRow(v, i); Grid.SetColumn(v, 1);
                g.Children.Add(k); g.Children.Add(v);
            }
            card.Child = g;
            sp.Children.Add(card);

            var foot = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 14, 0, 0) };
            var bCopy = UiFactory.MakeButton("SHA-256 Kopyala", pal, false, 30, 12);
            bCopy.Click += (s, e) => { try { Clipboard.SetText(sha256 ?? ""); } catch { } };
            var bClose = UiFactory.MakeButton(L.T("close"), pal, true, 30, 20); bClose.Margin = new Thickness(8, 0, 0, 0);
            bClose.Click += (s, e) => Close();
            foot.Children.Add(bCopy); foot.Children.Add(bClose);
            sp.Children.Add(foot);
            Content = sp;
        }
    }

    // ==================== 4. LIVE BENCHMARK DIALOG (Alt+B) ====================
    public class BenchmarkDialog : Window
    {
        private CancellationTokenSource _cts;
        public BenchmarkDialog(AppPalette pal)
        {
            Title = L.T("bench_title");
            Width = 480;
            Height = 330;
            WindowStartupLocation = WindowStartupLocation.CenterOwner;
            ResizeMode = ResizeMode.NoResize;
            Background = pal.Bg;
            Foreground = pal.Text;
            FontFamily = new FontFamily("Segoe UI");
            UiFactory.ApplyDialogTheme(this, pal);
            Loaded += (s, e) => DwmHelper.ApplyTitleBarTheme(this, pal.IsDark);
            Closed += (s, e) => { try { if (_cts != null) _cts.Cancel(); } catch { } };

            var sp = new StackPanel { Margin = new Thickness(18, 14, 18, 14) };
            sp.Children.Add(new TextBlock { Text = L.T("bench_title"), FontSize = 15, FontWeight = FontWeights.SemiBold, Margin = new Thickness(0, 0, 0, 4) });
            var sub = new TextBlock { Text = string.Format("İşlemci: {0} mantıksal çekirdek · 20 MB karma veri (JSON + yapısal ikili + kod)", Environment.ProcessorCount), FontSize = 12, Foreground = pal.SubText, Margin = new Thickness(0, 0, 0, 12) };
            sp.Children.Add(sub);

            var box = new Border { Background = pal.Panel, BorderBrush = pal.Border, BorderThickness = new Thickness(1), CornerRadius = new CornerRadius(4), Padding = new Thickness(14), Height = 160 };
            var outTxt = new TextBlock { Text = "Test hazırlanıyor...", FontFamily = new FontFamily("Consolas"), FontSize = 12.5, Foreground = pal.Text, TextWrapping = TextWrapping.Wrap };
            box.Child = outTxt;
            sp.Children.Add(box);

            var foot = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 14, 0, 0) };
            var bRun = UiFactory.MakeButton("Tekrar Ölç", pal, false, 31, 14);
            var bClose = UiFactory.MakeButton(L.T("close"), pal, true, 31, 20); bClose.Margin = new Thickness(8, 0, 0, 0);
            foot.Children.Add(bRun); foot.Children.Add(bClose);
            sp.Children.Add(foot);
            Content = sp;

            Func<Task> runBench = async () =>
            {
                bRun.IsEnabled = false;
                _cts = new CancellationTokenSource();
                outTxt.Text = "Sıkıştırma ve açma ölçülüyor (SHA-256 doğrulamalı)...";
                try
                {
                    var res = await ArchiveBackend.RunBenchmarkAsync(0, _cts.Token);
                    outTxt.Text = string.Format(
                        "Durum             : BAŞARILI (%100 SHA-256)\n" +
                        "Çekirdek          : {0}\n" +
                        "Veri Boyutu       : {1}  →  {2}  ({3:0.0}% oran)\n" +
                        "Paketleme Hızı    : {4:0.0} MB/sn  ({5:0.00} sn)\n" +
                        "Açma Hızı         : {6:0.0} MB/sn  ({7:0.00} sn)",
                        res.Threads,
                        ArchiveBackend.FormatBytes(res.RawBytes),
                        ArchiveBackend.FormatBytes(res.ArchiveBytes),
                        res.RatioPct,
                        res.PackMBps, res.PackSec,
                        res.OpenMBps, res.OpenSec);
                }
                catch (Exception ex) { outTxt.Text = "Hata: " + ex.Message; }
                finally { bRun.IsEnabled = true; }
            };

            bRun.Click += async (s, e) => await runBench();
            bClose.Click += (s, e) => Close();
            Loaded += async (s, e) => await runBench();
        }
    }

    // ==================== 5. FIND FILES DIALOG (Ctrl+F) ====================
    public class FindDialog : Window
    {
        public string SelectedPath { get; private set; }
        public FindDialog(AppPalette pal, string rootDir, ArchiveListing openArchive)
        {
            Title = L.T("find_title");
            Width = 620;
            Height = 440;
            WindowStartupLocation = WindowStartupLocation.CenterOwner;
            Background = pal.Bg;
            Foreground = pal.Text;
            FontFamily = new FontFamily("Segoe UI");
            UiFactory.ApplyDialogTheme(this, pal);
            Loaded += (s, e) => DwmHelper.ApplyTitleBarTheme(this, pal.IsDark);

            var g = new Grid { Margin = new Thickness(16, 12, 16, 12) };
            g.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            g.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
            g.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });

            var top = new DockPanel { Margin = new Thickness(0, 0, 0, 10) };
            var bGo = UiFactory.MakeButton(L.T("tb_find"), pal, true, 30, 18);
            bGo.Margin = new Thickness(8, 0, 0, 0); bGo.IsDefault = true;
            DockPanel.SetDock(bGo, Dock.Right); top.Children.Add(bGo);
            var tb = UiFactory.MakeTextBox(pal, "", 30);
            top.Children.Add(tb);
            g.Children.Add(top);

            var lb = new ListBox { Background = pal.Panel, Foreground = pal.Text, BorderBrush = pal.Border, BorderThickness = new Thickness(1), FontSize = 12 };
            Grid.SetRow(lb, 1);
            g.Children.Add(lb);

            var foot = new DockPanel { Margin = new Thickness(0, 10, 0, 0) };
            Grid.SetRow(foot, 2);
            var st = new TextBlock { Text = openArchive != null ? ("Arşiv: " + Path.GetFileName(openArchive.ArchivePath)) : ("Klasör: " + rootDir), FontSize = 12, Foreground = pal.SubText, VerticalAlignment = VerticalAlignment.Center };
            var bClose = UiFactory.MakeButton(L.T("close"), pal, false, 30, 16);
            DockPanel.SetDock(bClose, Dock.Right); foot.Children.Add(bClose);
            foot.Children.Add(st);
            g.Children.Add(foot);
            Content = g;

            bGo.Click += async (s, e) =>
            {
                string q = tb.Text.Trim();
                if (string.IsNullOrEmpty(q)) return;
                lb.Items.Clear();
                st.Text = "Aranıyor...";
                var matches = await Task.Run(() =>
                {
                    var res = new List<string>();
                    if (openArchive != null)
                    {
                        foreach (var ent in openArchive.Entries)
                            if (ent.FullPath.IndexOf(q, StringComparison.OrdinalIgnoreCase) >= 0) res.Add(ent.FullPath);
                    }
                    else if (Directory.Exists(rootDir))
                    {
                        var stack = new Stack<string>();
                        stack.Push(rootDir);
                        while (stack.Count > 0 && res.Count < 500)
                        {
                            string d = stack.Pop();
                            try
                            {
                                foreach (var f in Directory.GetFiles(d))
                                    if (Path.GetFileName(f).IndexOf(q, StringComparison.OrdinalIgnoreCase) >= 0) res.Add(f);
                                foreach (var sub in Directory.GetDirectories(d))
                                {
                                    if (Path.GetFileName(sub).IndexOf(q, StringComparison.OrdinalIgnoreCase) >= 0) res.Add(sub);
                                    stack.Push(sub);
                                }
                            }
                            catch { }
                        }
                    }
                    return res;
                });
                foreach (var m in matches) lb.Items.Add(m);
                st.Text = string.Format("{0} sonuç bulundu.", matches.Count);
            };
            lb.MouseDoubleClick += (s, e) => { if (lb.SelectedItem != null) { SelectedPath = lb.SelectedItem.ToString(); DialogResult = true; } };
            bClose.Click += (s, e) => DialogResult = false;
            Loaded += (s, e) => tb.Focus();
        }
    }

    // ==================== 6. WIZARD DIALOG (WinRAR Sihirbaz) ====================
    public class WizardDialog : Window
    {
        public string Choice { get; private set; }
        public WizardDialog(AppPalette pal)
        {
            Title = L.T("wiz_title");
            Width = 440;
            Height = 300;
            WindowStartupLocation = WindowStartupLocation.CenterOwner;
            ResizeMode = ResizeMode.NoResize;
            Background = pal.Bg;
            Foreground = pal.Text;
            FontFamily = new FontFamily("Segoe UI");
            UiFactory.ApplyDialogTheme(this, pal);
            Loaded += (s, e) => DwmHelper.ApplyTitleBarTheme(this, pal.IsDark);

            var sp = new StackPanel { Margin = new Thickness(20, 16, 20, 16) };
            sp.Children.Add(new TextBlock { Text = "Ne yapmak istiyorsunuz?", FontSize = 15, FontWeight = FontWeights.SemiBold, Margin = new Thickness(0, 0, 0, 14) });

            Action<string, string, string> addChoice = (tag, title, desc) =>
            {
                var b = new Border { Background = pal.Panel, BorderBrush = pal.Border, BorderThickness = new Thickness(1), CornerRadius = new CornerRadius(5), Padding = new Thickness(12, 10, 12, 10), Margin = new Thickness(0, 0, 0, 8), Cursor = Cursors.Hand };
                var st = new StackPanel();
                st.Children.Add(new TextBlock { Text = title, FontSize = 13, FontWeight = FontWeights.SemiBold, Foreground = pal.Text });
                st.Children.Add(new TextBlock { Text = desc, FontSize = 11.5, Foreground = pal.SubText });
                b.Child = st;
                b.MouseEnter += (s, e) => { b.Background = pal.Hover; b.BorderBrush = pal.Accent; };
                b.MouseLeave += (s, e) => { b.Background = pal.Panel; b.BorderBrush = pal.Border; };
                b.MouseLeftButtonUp += (s, e) => { Choice = tag; DialogResult = true; };
                sp.Children.Add(b);
            };
            addChoice("extract", "Bir arşivi çıkart", ".ayz, .zip, .rar, .7z veya .tar.gz dosyasını klasöre aç");
            addChoice("pack", "Yeni arşiv oluştur", "Dosya veya klasörleri sıkıştır (isteğe bağlı AES-256 şifreli)");
            addChoice("convert", "Eski arşivi Asym'e dönüştür", "ZIP / RAR / 7z arşivini daha küçük .ayz dosyasına çevir");
            Content = sp;
        }
    }

    // ==================== 7. SIMPLE INPUT / RENAME DIALOG ====================
    public class InputDialog : Window
    {
        public string Value { get; private set; }
        public InputDialog(AppPalette pal, string title, string prompt, string initial)
        {
            Title = title;
            Width = 400;
            Height = 180;
            WindowStartupLocation = WindowStartupLocation.CenterOwner;
            ResizeMode = ResizeMode.NoResize;
            Background = pal.Bg;
            Foreground = pal.Text;
            FontFamily = new FontFamily("Segoe UI");
            UiFactory.ApplyDialogTheme(this, pal);
            Loaded += (s, e) => DwmHelper.ApplyTitleBarTheme(this, pal.IsDark);

            var sp = new StackPanel { Margin = new Thickness(18, 14, 18, 14) };
            sp.Children.Add(new TextBlock { Text = prompt, FontSize = 12.5, Foreground = pal.SubText, Margin = new Thickness(0, 0, 0, 8) });
            var tb = UiFactory.MakeTextBox(pal, initial, 32);
            sp.Children.Add(tb);
            var row = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 14, 0, 0) };
            var bc = UiFactory.MakeButton(L.T("cancel"), pal, false, 30, 14);
            var bo = UiFactory.MakeButton(L.T("ok"), pal, true, 30, 18); bo.Margin = new Thickness(8, 0, 0, 0); bo.IsDefault = true;
            row.Children.Add(bc); row.Children.Add(bo);
            sp.Children.Add(row);
            Content = sp;
            Loaded += (s, e) => { tb.Focus(); tb.SelectAll(); };
            bc.Click += (s, e) => DialogResult = false;
            bo.Click += (s, e) => { Value = tb.Text.Trim(); DialogResult = true; };
        }
    }

    // ==================== 8. PASSWORD / CONVERT / SETTINGS ====================
    public class PasswordDialog : Window
    {
        public string Password { get; private set; }
        public PasswordDialog(AppPalette pal, string fileName, bool wasWrong = false)
        {
            Title = L.T("pw_title");
            Width = 410;
            Height = 220;
            WindowStartupLocation = WindowStartupLocation.CenterOwner;
            ResizeMode = ResizeMode.NoResize;
            Background = pal.Bg;
            Foreground = pal.Text;
            FontFamily = new FontFamily("Segoe UI");
            UiFactory.ApplyDialogTheme(this, pal);
            Loaded += (s, e) => DwmHelper.ApplyTitleBarTheme(this, pal.IsDark);

            var sp = new StackPanel { Margin = new Thickness(18, 14, 18, 14) };
            sp.Children.Add(new TextBlock { Text = Path.GetFileName(fileName), FontSize = 14, FontWeight = FontWeights.SemiBold, Margin = new Thickness(0, 0, 0, 6) });
            sp.Children.Add(new TextBlock { Text = wasWrong ? L.T("wrong_pw") : L.T("pw_msg"), TextWrapping = TextWrapping.Wrap, FontSize = 12, Foreground = wasWrong ? pal.Danger : pal.SubText, Margin = new Thickness(0, 0, 0, 10) });
            var pb = new PasswordBox { Height = 32, VerticalContentAlignment = VerticalAlignment.Center, Padding = new Thickness(8, 0, 8, 0), FontSize = 13, Background = pal.InputBg, Foreground = pal.Text, CaretBrush = pal.Accent, BorderBrush = pal.Border, BorderThickness = new Thickness(1), Margin = new Thickness(0, 0, 0, 14) };
            sp.Children.Add(pb);
            var row = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right };
            var bc = UiFactory.MakeButton(L.T("cancel"), pal, false, 31, 14);
            var bo = UiFactory.MakeButton(L.T("ok"), pal, true, 31, 20); bo.Margin = new Thickness(8, 0, 0, 0); bo.IsDefault = true;
            row.Children.Add(bc); row.Children.Add(bo);
            sp.Children.Add(row);
            Content = sp;
            Loaded += (s, e) => pb.Focus();
            bc.Click += (s, e) => DialogResult = false;
            bo.Click += (s, e) => { Password = pb.Password; DialogResult = true; };
        }
    }

    public class ConvertDialog : Window
    {
        public ConvertRequest Result { get; private set; }
        public ConvertDialog(AppPalette pal, string initialSrc = null)
        {
            Title = L.T("conv_title");
            Width = 530;
            Height = 320;
            WindowStartupLocation = WindowStartupLocation.CenterOwner;
            ResizeMode = ResizeMode.NoResize;
            Background = pal.Bg;
            Foreground = pal.Text;
            FontFamily = new FontFamily("Segoe UI");
            UiFactory.ApplyDialogTheme(this, pal);
            Loaded += (s, e) => DwmHelper.ApplyTitleBarTheme(this, pal.IsDark);

            var sp = new StackPanel { Margin = new Thickness(18, 14, 18, 14) };
            sp.Children.Add(new TextBlock { Text = L.T("conv_src"), FontSize = 12, Foreground = pal.SubText, Margin = new Thickness(0, 0, 0, 4) });
            var r1 = new DockPanel { Margin = new Thickness(0, 0, 0, 10) };
            var b1 = UiFactory.MakeButton(L.T("browse"), pal, false, 30, 12); b1.Margin = new Thickness(6, 0, 0, 0); DockPanel.SetDock(b1, Dock.Right); r1.Children.Add(b1);
            var tSrc = UiFactory.MakeTextBox(pal, initialSrc ?? ""); r1.Children.Add(tSrc);
            sp.Children.Add(r1);

            sp.Children.Add(new TextBlock { Text = L.T("conv_dst"), FontSize = 12, Foreground = pal.SubText, Margin = new Thickness(0, 0, 0, 4) });
            var r2 = new DockPanel { Margin = new Thickness(0, 0, 0, 10) };
            var b2 = UiFactory.MakeButton(L.T("browse"), pal, false, 30, 12); b2.Margin = new Thickness(6, 0, 0, 0); DockPanel.SetDock(b2, Dock.Right); r2.Children.Add(b2);
            var tDst = UiFactory.MakeTextBox(pal); r2.Children.Add(tDst);
            sp.Children.Add(r2);

            sp.Children.Add(new TextBlock { Text = L.T("level_lbl"), FontSize = 12, Foreground = pal.SubText, Margin = new Thickness(0, 0, 0, 4) });
            var lvl = new ComboBox { Height = 30, FontSize = 12.5, Margin = new Thickness(0, 0, 0, 16) };
            lvl.Items.Add(L.T("lvl_fast")); lvl.Items.Add(L.T("lvl_bal")); lvl.Items.Add(L.T("lvl_max")); lvl.SelectedIndex = 1;
            sp.Children.Add(lvl);

            var foot = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right };
            var bc = UiFactory.MakeButton(L.T("cancel"), pal, false, 32, 16);
            var bs = UiFactory.MakeButton(L.T("conv_start"), pal, true, 32, 20); bs.Margin = new Thickness(8, 0, 0, 0); bs.IsDefault = true;
            foot.Children.Add(bc); foot.Children.Add(bs);
            sp.Children.Add(foot);
            Content = sp;

            Action suggest = () =>
            {
                if (File.Exists(tSrc.Text))
                {
                    string dir = Path.GetDirectoryName(tSrc.Text) ?? ".";
                    string bn = Path.GetFileNameWithoutExtension(tSrc.Text);
                    if (bn.EndsWith(".tar", StringComparison.OrdinalIgnoreCase)) bn = bn.Substring(0, bn.Length - 4);
                    tDst.Text = ArchiveBackend.MakeUniquePath(Path.Combine(dir, bn + ".ayz"), false);
                }
            };
            suggest();
            b1.Click += (s, e) => { var ofd = new Microsoft.Win32.OpenFileDialog { Filter = "Archives (*.zip;*.tar;*.tar.gz;*.tgz;*.gz;*.7z;*.rar;*.asyc)|*.zip;*.tar;*.tar.gz;*.tgz;*.gz;*.7z;*.rar;*.asyc|All|*.*" }; if (ofd.ShowDialog(this) == true) { tSrc.Text = ofd.FileName; suggest(); } };
            b2.Click += (s, e) => { var sfd = new Microsoft.Win32.SaveFileDialog { Filter = "Asym Archive (*.ayz)|*.ayz", FileName = Path.GetFileName(tDst.Text) }; if (sfd.ShowDialog(this) == true) tDst.Text = sfd.FileName; };
            bc.Click += (s, e) => DialogResult = false;
            bs.Click += (s, e) => { if (!File.Exists(tSrc.Text)) return; if (string.IsNullOrWhiteSpace(tDst.Text)) suggest(); Result = new ConvertRequest { SourceArchive = tSrc.Text.Trim(), DestAsyc = tDst.Text.Trim(), Preset = lvl.SelectedIndex == 0 ? "fast" : (lvl.SelectedIndex == 2 ? "max" : "balanced") }; DialogResult = true; };
        }
    }

    public class SettingsDialog : Window
    {
        public bool ChangedAppearance { get; private set; }
        public SettingsDialog(AppPalette pal)
        {
            Title = L.T("settings_title");
            Width = 560;
            Height = 545;
            WindowStartupLocation = WindowStartupLocation.CenterOwner;
            ResizeMode = ResizeMode.NoResize;
            Background = pal.Bg;
            Foreground = pal.Text;
            FontFamily = new FontFamily("Segoe UI");
            UiFactory.ApplyDialogTheme(this, pal);
            Loaded += (s, e) => DwmHelper.ApplyTitleBarTheme(this, pal.IsDark);

            var sp = new StackPanel { Margin = new Thickness(18, 14, 18, 14) };
            var g = new Grid { Margin = new Thickness(0, 0, 0, 10) };
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(12) });
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });

            var pLang = new StackPanel();
            pLang.Children.Add(new TextBlock { Text = L.T("lang_lbl"), FontSize = 12, Foreground = pal.SubText, Margin = new Thickness(0, 0, 0, 4) });
            var cbLang = new ComboBox { Height = 30, FontSize = 12.5 }; cbLang.Items.Add("Türkçe"); cbLang.Items.Add("English"); cbLang.SelectedIndex = AppSettings.Lang == "en" ? 1 : 0;
            pLang.Children.Add(cbLang); g.Children.Add(pLang);

            var pTheme = new StackPanel(); Grid.SetColumn(pTheme, 2);
            pTheme.Children.Add(new TextBlock { Text = L.T("theme_lbl"), FontSize = 12, Foreground = pal.SubText, Margin = new Thickness(0, 0, 0, 4) });
            var cbTheme = new ComboBox { Height = 30, FontSize = 12.5 }; cbTheme.Items.Add(L.T("theme_dark")); cbTheme.Items.Add(L.T("theme_light")); cbTheme.SelectedIndex = AppSettings.IsDark ? 0 : 1;
            pTheme.Children.Add(cbTheme); g.Children.Add(pTheme);
            sp.Children.Add(g);

            var chkRow = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 0, 0, 8) };
            var chkHidden = UiFactory.MakeCheck(L.T("mi_hidden"), pal, AppSettings.ShowHidden);
            var chkDual = UiFactory.MakeCheck(L.T("mi_dual"), pal, AppSettings.DualPane);
            chkDual.Margin = new Thickness(20, 4, 0, 4);
            chkRow.Children.Add(chkHidden); chkRow.Children.Add(chkDual);
            sp.Children.Add(chkRow);

            // WinRAR-style File Associations & Windows Default Integration Card
            var shCard = new Border { Background = pal.Panel, BorderBrush = pal.Border, BorderThickness = new Thickness(1), CornerRadius = new CornerRadius(4), Padding = new Thickness(12), Margin = new Thickness(0, 2, 0, 10) };
            var shSp = new StackPanel();
            shSp.Children.Add(new TextBlock { Text = L.T("shell_lbl"), FontSize = 12.5, FontWeight = FontWeights.SemiBold, Margin = new Thickness(0, 0, 0, 3) });
            var shSt = new TextBlock { FontSize = 11.5, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 0, 0, 8) };
            shSp.Children.Add(shSt);

            var curAssoc = ShellIntegration.GetAssociatedExts();
            bool anyInstalled = ShellIntegration.IsInstalled();
            var extChecks = new Dictionary<string, CheckBox>();
            var extGrid = new System.Windows.Controls.Primitives.UniformGrid { Columns = 5, Margin = new Thickness(0, 0, 0, 10) };
            foreach (var ext in ShellIntegration.AllArchiveExts)
            {
                bool on = anyInstalled ? curAssoc.Contains(ext) : ShellIntegration.DefaultExts.Contains(ext);
                var cb = new CheckBox
                {
                    Content = ext.ToUpperInvariant(),
                    IsChecked = on,
                    Foreground = pal.Text,
                    FontSize = 12,
                    Margin = new Thickness(0, 3, 6, 3)
                };
                if (ext == ".ayz") { cb.IsChecked = true; cb.IsEnabled = false; }
                extChecks[ext] = cb;
                extGrid.Children.Add(cb);
            }
            shSp.Children.Add(extGrid);

            var shBtns = new StackPanel { Orientation = Orientation.Horizontal };
            var bApply = UiFactory.MakeButton(L.T("shell_install"), pal, true, 29, 12);
            var bAll = UiFactory.MakeButton("Hepsini Seç", pal, false, 29, 10); bAll.Margin = new Thickness(6, 0, 0, 0);
            var bWinDef = UiFactory.MakeButton("Windows Varsayılanlar...", pal, false, 29, 10); bWinDef.Margin = new Thickness(6, 0, 0, 0);
            var bRem = UiFactory.MakeButton(L.T("shell_remove"), pal, false, 29, 10); bRem.Margin = new Thickness(6, 0, 0, 0);
            shBtns.Children.Add(bApply); shBtns.Children.Add(bAll); shBtns.Children.Add(bWinDef); shBtns.Children.Add(bRem);
            shSp.Children.Add(shBtns);
            shSp.Children.Add(new TextBlock
            {
                Text = "Not: Windows 11'de .zip/.rar gibi önceden atanmış uzantıları kesin varsayılan yapmak için 'Windows Varsayılanlar...' üzerinden Asym'i seçebilirsiniz.",
                FontSize = 11,
                Foreground = pal.Muted,
                TextWrapping = TextWrapping.Wrap,
                Margin = new Thickness(0, 8, 0, 0)
            });
            shCard.Child = shSp;
            sp.Children.Add(shCard);

            Action refreshShell = () =>
            {
                var linked = ShellIntegration.GetAssociatedExts();
                bool on = ShellIntegration.IsInstalled();
                shSt.Text = on ? (L.T("shell_on") + " (" + linked.Count + " uzantı)") : L.T("shell_off");
                shSt.Foreground = on ? pal.GreenFg : pal.SubText;
            };
            refreshShell();

            bAll.Click += (s, e) => { foreach (var kv in extChecks) kv.Value.IsChecked = true; };
            bApply.Click += (s, e) =>
            {
                try
                {
                    var chosen = extChecks.Where(kv => kv.Value.IsChecked == true).Select(kv => kv.Key).ToList();
                    ShellIntegration.Install(System.Reflection.Assembly.GetExecutingAssembly().Location, chosen);
                    refreshShell();
                    MessageBox.Show(this, string.Format("{0} uzantı Asym simgesi ve sağ tık menüsüyle bağlandı!", chosen.Count), L.T("app_title"), MessageBoxButton.OK, MessageBoxImage.Information);
                }
                catch (Exception ex) { MessageBox.Show(this, ex.Message, L.T("app_title")); }
            };
            bWinDef.Click += (s, e) => ShellIntegration.OpenWindowsDefaultAppsSettings();
            bRem.Click += (s, e) =>
            {
                try { ShellIntegration.Uninstall(); refreshShell(); }
                catch (Exception ex) { MessageBox.Show(this, ex.Message, L.T("app_title")); }
            };

            var tCard = new Border { Background = pal.Panel, BorderBrush = pal.Border, BorderThickness = new Thickness(1), CornerRadius = new CornerRadius(4), Padding = new Thickness(10), Margin = new Thickness(0, 0, 0, 10) };
            var tSp = new StackPanel();
            tSp.Children.Add(new TextBlock { Text = L.T("tools_lbl"), FontSize = 12, FontWeight = FontWeights.SemiBold, Margin = new Thickness(0, 0, 0, 3) });
            bool has7z = ArchiveBackend.Find7z() != null;
            bool hasRar = ArchiveBackend.FindUnrar() != null;
            tSp.Children.Add(new TextBlock { Text = "Doğal: .ayz (AES-256-GCM + .001) · .asyc · .zip · .tar · .tar.gz · .gz", FontSize = 11.5, Foreground = pal.GreenFg });
            tSp.Children.Add(new TextBlock { Text = "Harici araç: 7z (.7z/.xz/.bz2/.cab/.iso: " + (has7z ? "Hazır" : "Yok") + ") · UnRAR (.rar: " + (hasRar ? "Hazır" : "Yok") + ")", FontSize = 11.5, Foreground = pal.SubText, Margin = new Thickness(0, 2, 0, 0) });
            tCard.Child = tSp;
            sp.Children.Add(tCard);

            var foot = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right };
            var bClose = UiFactory.MakeButton(L.T("close"), pal, true, 31, 20);
            foot.Children.Add(bClose);
            sp.Children.Add(foot);
            Content = sp;

            cbLang.SelectionChanged += (s, e) => { string nl = cbLang.SelectedIndex == 1 ? "en" : "tr"; if (nl != AppSettings.Lang) { AppSettings.Lang = nl; AppSettings.Save(); ChangedAppearance = true; } };
            cbTheme.SelectionChanged += (s, e) => { bool nd = cbTheme.SelectedIndex == 0; if (nd != AppSettings.IsDark) { AppSettings.IsDark = nd; AppSettings.Save(); ChangedAppearance = true; } };
            chkHidden.Click += (s, e) => { AppSettings.ShowHidden = chkHidden.IsChecked == true; AppSettings.Save(); ChangedAppearance = true; };
            chkDual.Click += (s, e) => { AppSettings.DualPane = chkDual.IsChecked == true; AppSettings.Save(); ChangedAppearance = true; };
            bClose.Click += (s, e) => Close();
        }
    }

    // ==================== ARCHIVE COMMENT DIALOG (Alt+M) ====================
    public class CommentDialog : Window
    {
        public string CommentText { get; private set; }
        public CommentDialog(AppPalette pal, string archiveName, string currentComment, bool isLocked)
        {
            bool isEn = AppSettings.Lang == "en";
            Title = (isEn ? "Archive Comment" : "Arşiv Yorumu") + " — " + archiveName;
            Width = 520;
            Height = 360;
            WindowStartupLocation = WindowStartupLocation.CenterOwner;
            Background = pal.Bg;
            Foreground = pal.Text;
            FontFamily = new FontFamily("Segoe UI");
            UiFactory.ApplyDialogTheme(this, pal);
            Loaded += (s, e) => DwmHelper.ApplyTitleBarTheme(this, pal.IsDark);

            var g = new Grid { Margin = new Thickness(18, 14, 18, 14) };
            g.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            g.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
            g.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });

            var hdr = new TextBlock
            {
                Text = isLocked
                    ? (isEn ? "🔒 This archive is locked (read-only comment)." : "🔒 Bu arşiv kilitli (yorum salt-okunur).")
                    : (isEn ? "Add or edit a note embedded inside this .ayz archive:" : "Bu .ayz arşivinin içine gömülecek açıklamayı / notu yazın:"),
                FontSize = 12,
                Foreground = isLocked ? pal.AmberFg : pal.SubText,
                Margin = new Thickness(0, 0, 0, 8)
            };
            g.Children.Add(hdr);

            var tb = new TextBox
            {
                Text = currentComment ?? "",
                IsReadOnly = isLocked,
                AcceptsReturn = true,
                TextWrapping = TextWrapping.Wrap,
                VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
                Background = pal.InputBg,
                Foreground = pal.Text,
                CaretBrush = pal.Accent,
                BorderBrush = pal.Border,
                BorderThickness = new Thickness(1),
                Padding = new Thickness(10),
                FontSize = 12.5
            };
            Grid.SetRow(tb, 1);
            g.Children.Add(tb);

            var foot = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 12, 0, 0) };
            Grid.SetRow(foot, 2);
            var bc = UiFactory.MakeButton(isLocked ? L.T("close") : L.T("cancel"), pal, isLocked, 31, 16);
            bc.Click += (s, e) => DialogResult = false;
            foot.Children.Add(bc);
            if (!isLocked)
            {
                var bs = UiFactory.MakeButton(isEn ? "Save Comment" : "Yorumu Kaydet", pal, true, 31, 18);
                bs.Margin = new Thickness(8, 0, 0, 0);
                bs.Click += (s, e) => { CommentText = tb.Text; DialogResult = true; };
                foot.Children.Add(bs);
            }
            g.Children.Add(foot);
            Content = g;
            Loaded += (s, e) => tb.Focus();
        }
    }

    // ==================== BATCH CONVERT DIALOG ====================
    public class BatchConvertDialog : Window
    {
        public BatchConvertRequest Result { get; private set; }
        public BatchConvertDialog(AppPalette pal, string defaultDir)
        {
            bool isEn = AppSettings.Lang == "en";
            Title = isEn ? "Batch Convert Archives to Asym (.ayz)" : "Toplu Dönüştür (Çoklu Arşiv → .ayz)";
            Width = 580;
            Height = 470;
            WindowStartupLocation = WindowStartupLocation.CenterOwner;
            ResizeMode = ResizeMode.NoResize;
            Background = pal.Bg;
            Foreground = pal.Text;
            FontFamily = new FontFamily("Segoe UI");
            UiFactory.ApplyDialogTheme(this, pal);
            Loaded += (s, e) => DwmHelper.ApplyTitleBarTheme(this, pal.IsDark);

            var files = new List<string>();
            var sp = new StackPanel { Margin = new Thickness(18, 14, 18, 14) };

            var hdr = new DockPanel { Margin = new Thickness(0, 0, 0, 6) };
            hdr.Children.Add(new TextBlock { Text = isEn ? "Archives to convert (.zip, .rar, .7z, .tar.gz):" : "Dönüştürülecek arşivler (.zip, .rar, .7z, .tar.gz):", FontSize = 12, Foreground = pal.SubText, VerticalAlignment = VerticalAlignment.Center });
            var bRow = new StackPanel { Orientation = Orientation.Horizontal };
            DockPanel.SetDock(bRow, Dock.Right);
            var bAddF = UiFactory.MakeButton(isEn ? "+ Add Archives" : "+ Arşiv Ekle", pal, false, 26, 10);
            var bAddD = UiFactory.MakeButton(isEn ? "+ Folder" : "+ Klasör Tara", pal, false, 26, 10); bAddD.Margin = new Thickness(6, 0, 0, 0);
            var bClr = UiFactory.MakeButton(L.T("clear"), pal, false, 26, 10); bClr.Margin = new Thickness(6, 0, 0, 0);
            bRow.Children.Add(bAddF); bRow.Children.Add(bAddD); bRow.Children.Add(bClr);
            hdr.Children.Add(bRow);
            sp.Children.Add(hdr);

            var lb = new ListBox { Height = 150, Background = pal.InputBg, Foreground = pal.Text, BorderBrush = pal.Border, BorderThickness = new Thickness(1), FontSize = 12, Margin = new Thickness(0, 0, 0, 12) };
            sp.Children.Add(lb);

            sp.Children.Add(new TextBlock { Text = isEn ? "Output Folder:" : "Hedef Klasör:", FontSize = 12, Foreground = pal.SubText, Margin = new Thickness(0, 0, 0, 4) });
            var outRow = new DockPanel { Margin = new Thickness(0, 0, 0, 12) };
            var bOut = UiFactory.MakeButton(L.T("browse"), pal, false, 30, 12); bOut.Margin = new Thickness(6, 0, 0, 0); DockPanel.SetDock(bOut, Dock.Right); outRow.Children.Add(bOut);
            var tOut = UiFactory.MakeTextBox(pal, defaultDir); outRow.Children.Add(tOut);
            sp.Children.Add(outRow);

            var g = new Grid { Margin = new Thickness(0, 0, 0, 10) };
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1.4, GridUnitType.Star) });
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(10) });
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });

            var p1 = new StackPanel();
            p1.Children.Add(new TextBlock { Text = L.T("level_lbl"), FontSize = 12, Foreground = pal.SubText, Margin = new Thickness(0, 0, 0, 4) });
            var cbLvl = new ComboBox { Height = 30, FontSize = 12.5 };
            cbLvl.Items.Add(L.T("lvl_fast")); cbLvl.Items.Add(L.T("lvl_bal")); cbLvl.Items.Add(L.T("lvl_max")); cbLvl.SelectedIndex = 1;
            p1.Children.Add(cbLvl); g.Children.Add(p1);

            var p2 = new StackPanel(); Grid.SetColumn(p2, 2);
            p2.Children.Add(new TextBlock { Text = L.T("rec_lbl"), FontSize = 12, Foreground = pal.SubText, Margin = new Thickness(0, 0, 0, 4) });
            var cbRec = new ComboBox { Height = 30, FontSize = 12.5 };
            cbRec.Items.Add(L.T("rec_none")); cbRec.Items.Add("%3"); cbRec.Items.Add("%5"); cbRec.Items.Add("%10"); cbRec.SelectedIndex = 0;
            p2.Children.Add(cbRec); g.Children.Add(p2);
            sp.Children.Add(g);

            var chkShut = UiFactory.MakeCheck(L.T("opt_shutdown"), pal, false);
            sp.Children.Add(chkShut);

            var foot = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 14, 0, 0) };
            var bc = UiFactory.MakeButton(L.T("cancel"), pal, false, 32, 16);
            var bs = UiFactory.MakeButton(isEn ? "Start Batch Convert" : "Toplu Dönüştürmeyi Başlat", pal, true, 32, 18); bs.Margin = new Thickness(8, 0, 0, 0); bs.IsDefault = true;
            foot.Children.Add(bc); foot.Children.Add(bs);
            sp.Children.Add(foot);
            Content = sp;

            Action<string> addOne = p =>
            {
                if (!File.Exists(p) || files.Contains(p)) return;
                string fmt = ArchiveBackend.DetectFormat(p);
                if (fmt == "ZIP" || fmt == "RAR" || fmt == "7Z" || fmt == "TAR" || fmt == "TAR.GZ" || fmt == "GZ" || fmt == "ASYC")
                {
                    files.Add(p);
                    lb.Items.Add(p);
                }
            };

            bAddF.Click += (s, e) =>
            {
                var ofd = new Microsoft.Win32.OpenFileDialog { Multiselect = true, Filter = "Archives (*.zip;*.rar;*.7z;*.tar;*.tar.gz;*.tgz;*.gz;*.asyc)|*.zip;*.rar;*.7z;*.tar;*.tar.gz;*.tgz;*.gz;*.asyc|All|*.*" };
                if (ofd.ShowDialog(this) == true) foreach (var f in ofd.FileNames) addOne(f);
            };
            bAddD.Click += (s, e) =>
            {
                var d = UiFactory.PickFolder(isEn ? "Scan folder for archives" : "Arşiv içeren klasörü seç", defaultDir);
                if (!string.IsNullOrEmpty(d) && Directory.Exists(d))
                    foreach (var f in Directory.GetFiles(d)) addOne(f);
            };
            bClr.Click += (s, e) => { files.Clear(); lb.Items.Clear(); };
            bOut.Click += (s, e) => { var d = UiFactory.PickFolder(isEn ? "Output Folder" : "Hedef Klasör", tOut.Text); if (!string.IsNullOrEmpty(d)) tOut.Text = d; };
            bc.Click += (s, e) => DialogResult = false;
            bs.Click += (s, e) =>
            {
                if (files.Count == 0 || string.IsNullOrWhiteSpace(tOut.Text)) return;
                int[] rmap = { 0, 3, 5, 10 };
                Result = new BatchConvertRequest
                {
                    Sources = new List<string>(files),
                    OutputDir = tOut.Text.Trim(),
                    Preset = cbLvl.SelectedIndex == 0 ? "fast" : (cbLvl.SelectedIndex == 2 ? "max" : "balanced"),
                    RecoveryPct = rmap[Math.Max(0, cbRec.SelectedIndex)],
                    ShutdownAfter = chkShut.IsChecked == true
                };
                DialogResult = true;
            };
        }
    }

    // ==================== SAFE 15-SECOND SHUTDOWN COUNTDOWN ====================
    public class ShutdownCountdownDialog : Window
    {
        public static void TriggerWithCountdown(AppPalette pal, Window owner)
        {
            var dlg = new ShutdownCountdownDialog(pal);
            if (owner != null && owner.IsVisible) dlg.Owner = owner;
            dlg.ShowDialog();
        }

        public ShutdownCountdownDialog(AppPalette pal)
        {
            bool isEn = AppSettings.Lang == "en";
            Title = isEn ? "Scheduled Shutdown — Asym Archiver" : "Bilgisayar Kapatılıyor — Asym Archiver";
            Width = 420;
            Height = 190;
            ResizeMode = ResizeMode.NoResize;
            Topmost = true;
            WindowStartupLocation = WindowStartupLocation.CenterScreen;
            Background = pal.Bg;
            Foreground = pal.Text;
            FontFamily = new FontFamily("Segoe UI");
            UiFactory.ApplyDialogTheme(this, pal);
            Loaded += (s, e) => DwmHelper.ApplyTitleBarTheme(this, pal.IsDark);

            int rem = 15;
            var sp = new StackPanel { Margin = new Thickness(20, 16, 20, 16) };
            sp.Children.Add(new TextBlock { Text = isEn ? "Operation completed successfully!" : "İşlem başarıyla tamamlandı!", FontSize = 14.5, FontWeight = FontWeights.SemiBold, Foreground = pal.GreenFg, Margin = new Thickness(0, 0, 0, 8) });
            var lbl = new TextBlock { FontSize = 12.5, Foreground = pal.Text, Margin = new Thickness(0, 0, 0, 18) };
            Action upd = () => lbl.Text = isEn
                ? string.Format("Your PC will shut down in {0} seconds...", rem)
                : string.Format("Bilgisayarınız {0} saniye içinde kapatılacak...", rem);
            upd();
            sp.Children.Add(lbl);

            var foot = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right };
            var bCancel = UiFactory.MakeButton(isEn ? "Cancel Shutdown" : "Kapatmayı İptal Et", pal, true, 32, 18);
            foot.Children.Add(bCancel);
            sp.Children.Add(foot);
            Content = sp;

            var timer = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromSeconds(1) };
            timer.Tick += (s, e) =>
            {
                rem--;
                if (rem <= 0)
                {
                    timer.Stop();
                    try { Process.Start(new ProcessStartInfo("shutdown.exe", "/s /t 5") { UseShellExecute = false, CreateNoWindow = true }); } catch { }
                    Close();
                }
                else upd();
            };
            bCancel.Click += (s, e) => { timer.Stop(); Close(); };
            Closed += (s, e) => timer.Stop();
            timer.Start();
        }
    }

    // ==================== PROPERTIES DIALOG WITH ASYNC SHA-256 (ALT+ENTER) ====================
    public class PropertiesDialog : Window
    {
        private readonly CancellationTokenSource _cts = new CancellationTokenSource();

        public PropertiesDialog(AppPalette pal, List<BrowserItem> items, string currentDir, ArchiveListing openArchive)
        {
            bool isEn = AppSettings.Lang == "en";
            Title = isEn ? "Properties — Asym Archiver" : "Özellikler — Asym Archiver";
            Width = 500;
            SizeToContent = SizeToContent.Height;
            ResizeMode = ResizeMode.NoResize;
            WindowStartupLocation = WindowStartupLocation.CenterOwner;
            Background = pal.Bg;
            Foreground = pal.Text;
            FontFamily = new FontFamily("Segoe UI");
            UiFactory.ApplyDialogTheme(this, pal);
            Loaded += (s, e) => DwmHelper.ApplyTitleBarTheme(this, pal.IsDark);
            Closed += (s, e) => { try { _cts.Cancel(); _cts.Dispose(); } catch { } };
            PreviewKeyDown += (s, e) => { if (e.Key == Key.Escape) { Close(); e.Handled = true; } };

            var root = new StackPanel { Margin = new Thickness(20, 16, 20, 18) };
            bool inArchive = openArchive != null;
            bool isSingle = items != null && items.Count == 1;
            bool isEmptyDirSelf = !inArchive && (items == null || items.Count == 0) && !string.IsNullOrEmpty(currentDir) && Directory.Exists(currentDir);

            string titleName = isEmptyDirSelf
                ? Path.GetFileName(currentDir.TrimEnd('\\', '/'))
                : (isSingle ? items[0].Name : string.Format(isEn ? "{0} items selected" : "{0} öğe seçili", items != null ? items.Count : 0));
            if (string.IsNullOrEmpty(titleName)) titleName = currentDir ?? "";

            root.Children.Add(new TextBlock
            {
                Text = titleName,
                FontSize = 15,
                FontWeight = FontWeights.SemiBold,
                Foreground = pal.Text,
                TextTrimming = TextTrimming.CharacterEllipsis,
                Margin = new Thickness(0, 0, 0, 12)
            });

            var card = new Border
            {
                Background = pal.Panel,
                BorderBrush = pal.Border,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(6),
                Padding = new Thickness(14, 10, 14, 10)
            };
            var grid = new Grid();
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(132) });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });

            int row = 0;
            Func<string, string, TextBlock> addRow = (k, v) =>
            {
                grid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
                var tk = new TextBlock { Text = k, FontSize = 12, Foreground = pal.SubText, Margin = new Thickness(0, 4, 8, 4) };
                var tv = new TextBlock { Text = v, FontSize = 12, Foreground = pal.Text, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 4, 0, 4) };
                Grid.SetRow(tk, row); Grid.SetColumn(tk, 0);
                Grid.SetRow(tv, row); Grid.SetColumn(tv, 1);
                grid.Children.Add(tk); grid.Children.Add(tv);
                row++;
                return tv;
            };

            string typeStr = isEmptyDirSelf
                ? (isEn ? "File Folder" : "Dosya Klasörü")
                : (isSingle ? (items[0].TypeLabel ?? (items[0].IsDir ? (isEn ? "File Folder" : "Dosya Klasörü") : (isEn ? "File" : "Dosya"))) : (isEn ? "Multiple items" : "Birden fazla öğe"));
            addRow(isEn ? "Type:" : "Tür:", typeStr);

            string locStr = inArchive
                ? openArchive.ArchivePath
                : (isEmptyDirSelf ? (Path.GetDirectoryName(currentDir.TrimEnd('\\', '/')) ?? currentDir) : currentDir);
            addRow(isEn ? "Location:" : "Konum:", locStr ?? "");

            TextBlock sizeVal = addRow(isEn ? "Size:" : "Boyut:", isEn ? "Calculating..." : "Hesaplanıyor...");
            TextBlock containsVal = null;

            if (inArchive)
            {
                long rawTot = 0;
                int fCount = 0;
                if (items != null)
                {
                    foreach (var it in items)
                    {
                        if (it.IsDir)
                        {
                            string pfx = it.FullPath.TrimEnd('/') + "/";
                            foreach (var e in openArchive.Entries)
                                if (!e.IsDir && e.FullPath.TrimStart('/').StartsWith(pfx, StringComparison.OrdinalIgnoreCase)) { rawTot += e.Size; fCount++; }
                        }
                        else { rawTot += Math.Max(0, it.RawSize); fCount++; }
                    }
                }
                sizeVal.Text = string.Format("{0} ({1:N0} {2})", ArchiveBackend.FormatBytes(rawTot), rawTot, isEn ? "bytes" : "bayt");
                if (fCount > 1 || (isSingle && items[0].IsDir))
                    addRow(isEn ? "Contains:" : "İçerik:", string.Format(isEn ? "{0} file(s)" : "{0} dosya", fCount));
                if (isSingle && items[0].Modified > DateTime.MinValue)
                    addRow(isEn ? "Modified:" : "Değiştirilme:", items[0].Modified.ToString("dd.MM.yyyy HH:mm:ss"));
                double ratio = openArchive.RawBytes > 0 ? (100.0 * openArchive.ArchiveBytes / openArchive.RawBytes) : 100.0;
                addRow(isEn ? "Archive:" : "Arşiv:", string.Format("{0} · {1} → {2} ({3:0.0}%)", openArchive.Format, ArchiveBackend.FormatBytes(openArchive.RawBytes), ArchiveBackend.FormatBytes(openArchive.ArchiveBytes), ratio));
            }
            else
            {
                bool hasDir = isEmptyDirSelf || (items != null && items.Any(x => x.IsDir));
                if (hasDir || (items != null && items.Count > 1))
                    containsVal = addRow(isEn ? "Contains:" : "İçerik:", isEn ? "Scanning..." : "Taranıyor...");

                if (isSingle && !items[0].IsDir && File.Exists(items[0].FullPath))
                {
                    var fi = new FileInfo(items[0].FullPath);
                    sizeVal.Text = string.Format("{0} ({1:N0} {2})", ArchiveBackend.FormatBytes(fi.Length), fi.Length, isEn ? "bytes" : "bayt");
                    addRow(isEn ? "Created:" : "Oluşturulma:", fi.CreationTime.ToString("dd.MM.yyyy HH:mm:ss"));
                    addRow(isEn ? "Modified:" : "Değiştirilme:", fi.LastWriteTime.ToString("dd.MM.yyyy HH:mm:ss"));
                }
                else
                {
                    string singleDir = isEmptyDirSelf ? currentDir : (isSingle && items[0].IsDir ? items[0].FullPath : null);
                    if (!string.IsNullOrEmpty(singleDir) && Directory.Exists(singleDir))
                    {
                        var di = new DirectoryInfo(singleDir);
                        addRow(isEn ? "Created:" : "Oluşturulma:", di.CreationTime.ToString("dd.MM.yyyy HH:mm:ss"));
                        addRow(isEn ? "Modified:" : "Değiştirilme:", di.LastWriteTime.ToString("dd.MM.yyyy HH:mm:ss"));
                    }
                    var pathsToScan = isEmptyDirSelf
                        ? new List<string> { currentDir }
                        : (items != null ? items.Select(x => x.FullPath).ToList() : new List<string>());
                    var token = _cts.Token;
                    Task.Run(() =>
                    {
                        long totBytes = 0; int files = 0; int dirs = 0;
                        var stack = new Stack<string>();
                        foreach (var p in pathsToScan)
                        {
                            if (File.Exists(p)) { try { totBytes += new FileInfo(p).Length; files++; } catch { } }
                            else if (Directory.Exists(p)) { stack.Push(p); if (!isEmptyDirSelf && pathsToScan.Count > 1) dirs++; }
                        }
                        while (stack.Count > 0 && !token.IsCancellationRequested)
                        {
                            string cur = stack.Pop();
                            try
                            {
                                foreach (var f in Directory.GetFiles(cur))
                                {
                                    if (token.IsCancellationRequested) break;
                                    try { totBytes += new FileInfo(f).Length; files++; } catch { }
                                }
                                foreach (var sub in Directory.GetDirectories(cur)) { dirs++; stack.Push(sub); }
                            }
                            catch { }
                        }
                        if (!token.IsCancellationRequested)
                        {
                            Dispatcher.BeginInvoke(new Action(() =>
                            {
                                sizeVal.Text = string.Format("{0} ({1:N0} {2})", ArchiveBackend.FormatBytes(totBytes), totBytes, isEn ? "bytes" : "bayt");
                                if (containsVal != null)
                                    containsVal.Text = isEn
                                        ? string.Format("{0:N0} file(s), {1:N0} folder(s)", files, dirs)
                                        : string.Format("{0:N0} dosya, {1:N0} klasör", files, dirs);
                            }));
                        }
                    });
                }
            }

            card.Child = grid;
            root.Children.Add(card);

            // Async SHA-256 checksum card for single filesystem file
            string computedHash = null;
            if (!inArchive && isSingle && !items[0].IsDir && File.Exists(items[0].FullPath))
            {
                string targetFile = items[0].FullPath;
                var hashBox = new Border
                {
                    Background = pal.Panel,
                    BorderBrush = pal.Border,
                    BorderThickness = new Thickness(1),
                    CornerRadius = new CornerRadius(6),
                    Padding = new Thickness(12, 8, 12, 10),
                    Margin = new Thickness(0, 10, 0, 0)
                };
                var hsp = new StackPanel();
                var hHdr = new DockPanel { Margin = new Thickness(0, 0, 0, 5) };
                var bCopyHash = UiFactory.MakeButton(isEn ? "Copy SHA-256" : "SHA-256 Kopyala", pal, false, 24, 10);
                bCopyHash.FontSize = 11;
                bCopyHash.IsEnabled = false;
                DockPanel.SetDock(bCopyHash, Dock.Right);
                hHdr.Children.Add(bCopyHash);
                hHdr.Children.Add(new TextBlock { Text = "SHA-256", FontSize = 11.5, FontWeight = FontWeights.SemiBold, Foreground = pal.SubText, VerticalAlignment = VerticalAlignment.Center });
                hsp.Children.Add(hHdr);

                var hashTb = new TextBox
                {
                    Text = isEn ? "Computing SHA-256..." : "SHA-256 hesaplanıyor...",
                    IsReadOnly = true,
                    FontFamily = new FontFamily("Consolas"),
                    FontSize = 11.5,
                    Background = pal.InputBg,
                    Foreground = pal.Text,
                    BorderBrush = pal.Border,
                    BorderThickness = new Thickness(1),
                    Padding = new Thickness(6, 4, 6, 4)
                };
                hsp.Children.Add(hashTb);
                hashBox.Child = hsp;
                root.Children.Add(hashBox);

                bCopyHash.Click += (s, e) =>
                {
                    if (!string.IsNullOrEmpty(computedHash))
                    {
                        try { Clipboard.SetText(computedHash); bCopyHash.Content = isEn ? "Copied ✓" : "Kopyalandı ✓"; } catch { }
                    }
                };

                var token = _cts.Token;
                Task.Run(() =>
                {
                    try
                    {
                        using (var sha = SHA256.Create())
                        using (var fs = File.OpenRead(targetFile))
                        {
                            byte[] buf = new byte[1 << 20];
                            int n;
                            while ((n = fs.Read(buf, 0, buf.Length)) > 0)
                            {
                                if (token.IsCancellationRequested) return;
                                sha.TransformBlock(buf, 0, n, null, 0);
                            }
                            sha.TransformFinalBlock(new byte[0], 0, 0);
                            string hex = BitConverter.ToString(sha.Hash).Replace("-", "").ToLowerInvariant();
                            computedHash = hex;
                            Dispatcher.BeginInvoke(new Action(() =>
                            {
                                hashTb.Text = hex;
                                bCopyHash.IsEnabled = true;
                            }));
                        }
                    }
                    catch (Exception ex)
                    {
                        Dispatcher.BeginInvoke(new Action(() => hashTb.Text = ex.Message));
                    }
                });
            }

            var foot = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 14, 0, 0) };
            var bOk = UiFactory.MakeButton(L.T("ok"), pal, true, 30, 22);
            bOk.IsDefault = true;
            bOk.Click += (s, e) => Close();
            foot.Children.Add(bOk);
            root.Children.Add(foot);
            Content = root;
        }
    }

    // ==================== QUICK PREVIEW DIALOG (SPACE KEY — IMAGE & TEXT) ====================
    public class QuickPreviewDialog : Window
    {
        private static readonly HashSet<string> ImageExts = new HashSet<string>(StringComparer.OrdinalIgnoreCase)
        { ".png", ".jpg", ".jpeg", ".bmp", ".gif", ".ico", ".tif", ".tiff", ".webp" };

        private static readonly HashSet<string> TextExts = new HashSet<string>(StringComparer.OrdinalIgnoreCase)
        { ".txt", ".md", ".json", ".jsonl", ".xml", ".yaml", ".yml", ".csv", ".tsv", ".log", ".ini", ".cfg", ".conf", ".toml",
          ".rs", ".cs", ".c", ".h", ".cpp", ".hpp", ".py", ".js", ".ts", ".jsx", ".tsx", ".html", ".htm", ".css", ".scss",
          ".sql", ".sh", ".ps1", ".bat", ".cmd", ".java", ".go", ".kt", ".svg", ".gitignore", ".env" };

        public QuickPreviewDialog(AppPalette pal, string filePath, string displayName, string tempCleanupDir = null)
        {
            bool isEn = AppSettings.Lang == "en";
            Title = (displayName ?? Path.GetFileName(filePath)) + " — " + (isEn ? "Quick Preview" : "Hızlı Önizleme");
            Width = 820;
            Height = 580;
            MinWidth = 480;
            MinHeight = 340;
            WindowStartupLocation = WindowStartupLocation.CenterOwner;
            Background = pal.Bg;
            Foreground = pal.Text;
            FontFamily = new FontFamily("Segoe UI");
            UiFactory.ApplyDialogTheme(this, pal);
            Loaded += (s, e) => DwmHelper.ApplyTitleBarTheme(this, pal.IsDark);
            PreviewKeyDown += (s, e) =>
            {
                if (e.Key == Key.Escape || e.Key == Key.Space) { Close(); e.Handled = true; }
            };
            if (!string.IsNullOrEmpty(tempCleanupDir))
            {
                Closed += (s, e) => { try { if (Directory.Exists(tempCleanupDir)) Directory.Delete(tempCleanupDir, true); } catch { } };
            }

            var dock = new DockPanel();
            string ext = Path.GetExtension(filePath) ?? "";
            long fLen = File.Exists(filePath) ? new FileInfo(filePath).Length : 0;

            // Header bar
            var hdr = new Border { Background = pal.Panel, BorderBrush = pal.Border, BorderThickness = new Thickness(0, 0, 0, 1), Padding = new Thickness(14, 9, 14, 9) };
            var hDock = new DockPanel();
            var bOpenExt = UiFactory.MakeButton(isEn ? "Open with Default App" : "Varsayılan Uygulamada Aç", pal, false, 28, 12);
            bOpenExt.Click += (s, e) =>
            {
                try { Process.Start(new ProcessStartInfo(filePath) { UseShellExecute = true }); } catch { }
            };
            var bClose = UiFactory.MakeButton(isEn ? "Close (Space)" : "Kapat (Space)", pal, true, 28, 12);
            bClose.Margin = new Thickness(8, 0, 0, 0);
            bClose.Click += (s, e) => Close();
            var hBtns = new StackPanel { Orientation = Orientation.Horizontal };
            hBtns.Children.Add(bOpenExt); hBtns.Children.Add(bClose);
            DockPanel.SetDock(hBtns, Dock.Right);
            hDock.Children.Add(hBtns);

            var metaTxt = new TextBlock
            {
                Text = string.Format("{0}  ·  {1}", displayName ?? Path.GetFileName(filePath), ArchiveBackend.FormatBytes(fLen)),
                FontSize = 13,
                FontWeight = FontWeights.SemiBold,
                Foreground = pal.Text,
                VerticalAlignment = VerticalAlignment.Center,
                TextTrimming = TextTrimming.CharacterEllipsis
            };
            hDock.Children.Add(metaTxt);
            hdr.Child = hDock;
            DockPanel.SetDock(hdr, Dock.Top);
            dock.Children.Add(hdr);

            // Body
            if (ImageExts.Contains(ext) && File.Exists(filePath))
            {
                try
                {
                    var bmp = new BitmapImage();
                    bmp.BeginInit();
                    bmp.CacheOption = BitmapCacheOption.OnLoad;
                    bmp.UriSource = new Uri(filePath, UriKind.Absolute);
                    bmp.EndInit();
                    bmp.Freeze();
                    metaTxt.Text = string.Format("{0}  ·  {1} × {2} px  ·  {3}",
                        displayName ?? Path.GetFileName(filePath), bmp.PixelWidth, bmp.PixelHeight, ArchiveBackend.FormatBytes(fLen));
                    var wrap = new Border { Background = pal.IsDark ? new SolidColorBrush(Color.FromRgb(18, 18, 18)) : new SolidColorBrush(Color.FromRgb(235, 235, 235)), Padding = new Thickness(16) };
                    wrap.Child = new Image { Source = bmp, Stretch = Stretch.Uniform, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
                    dock.Children.Add(wrap);
                }
                catch
                {
                    dock.Children.Add(MakeFallbackView(pal, isEn, displayName ?? Path.GetFileName(filePath), fLen));
                }
            }
            else if (File.Exists(filePath) && (TextExts.Contains(ext) || IsLikelyTextFile(filePath)))
            {
                const int MAX_PREVIEW = 512 * 1024;
                string content = "";
                bool truncated = false;
                try
                {
                    using (var fs = File.OpenRead(filePath))
                    {
                        int toRead = (int)Math.Min(fs.Length, MAX_PREVIEW);
                        truncated = fs.Length > MAX_PREVIEW;
                        byte[] buf = new byte[toRead];
                        int got = fs.Read(buf, 0, toRead);
                        content = Encoding.UTF8.GetString(buf, 0, got);
                    }
                }
                catch (Exception ex) { content = ex.Message; }
                if (truncated)
                    metaTxt.Text += isEn ? "  (first 512 KB shown)" : "  (ilk 512 KB gösteriliyor)";

                var tb = new TextBox
                {
                    Text = content,
                    IsReadOnly = true,
                    FontFamily = new FontFamily("Consolas"),
                    FontSize = 12.5,
                    Background = pal.InputBg,
                    Foreground = pal.Text,
                    BorderThickness = new Thickness(0),
                    Padding = new Thickness(14, 10, 14, 10),
                    HorizontalScrollBarVisibility = ScrollBarVisibility.Auto,
                    VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
                    TextWrapping = TextWrapping.NoWrap
                };
                dock.Children.Add(tb);
            }
            else
            {
                dock.Children.Add(MakeFallbackView(pal, isEn, displayName ?? Path.GetFileName(filePath), fLen));
            }

            Content = dock;
        }

        private static bool IsLikelyTextFile(string path)
        {
            try
            {
                using (var fs = File.OpenRead(path))
                {
                    byte[] buf = new byte[Math.Min(4096, fs.Length)];
                    int n = fs.Read(buf, 0, buf.Length);
                    if (n == 0) return true;
                    int bad = 0;
                    for (int i = 0; i < n; i++)
                    {
                        byte b = buf[i];
                        if (b == 0) return false;
                        if (b < 32 && b != 9 && b != 10 && b != 13) bad++;
                    }
                    return bad * 100 < n * 5;
                }
            }
            catch { return false; }
        }

        private static UIElement MakeFallbackView(AppPalette pal, bool isEn, string name, long size)
        {
            var sp = new StackPanel { VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Center };
            sp.Children.Add(new TextBlock { Text = name, FontSize = 16, FontWeight = FontWeights.SemiBold, Foreground = pal.Text, HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, 0, 0, 6) });
            sp.Children.Add(new TextBlock { Text = ArchiveBackend.FormatBytes(size), FontSize = 13, Foreground = pal.SubText, HorizontalAlignment = HorizontalAlignment.Center, Margin = new Thickness(0, 0, 0, 10) });
            sp.Children.Add(new TextBlock
            {
                Text = isEn ? "Binary file — no inline preview available.\nUse 'Open with Default App' above." : "İkili dosya — satır içi önizleme yok.\nYukarıdaki 'Varsayılan Uygulamada Aç' butonunu kullanabilirsiniz.",
                FontSize = 12, Foreground = pal.Muted, TextAlignment = TextAlignment.Center
            });
            return sp;
        }
    }
}
