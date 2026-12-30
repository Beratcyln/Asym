using System;
using System.Collections.Generic;
using System.Collections.Specialized;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Data;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace AsymApp
{
    public class BrowserItem
    {
        public ImageSource Icon { get; set; }
        public string Name { get; set; }
        public string SizeText { get; set; }
        public long RawSize { get; set; }
        public string TypeLabel { get; set; }
        public string DateText { get; set; }
        public DateTime Modified { get; set; }
        public string FullPath { get; set; }
        public bool IsDir { get; set; }
        public bool IsParent { get; set; }
        public bool IsArchive { get; set; }
    }

    public class MainWindow : Window
    {
        private AppPalette _pal;
        private CancellationTokenSource _cts;
        private bool _busy;

        // Navigation & archive state for Primary Pane
        private string _curDir;
        private ArchiveListing _openArchive;
        private ArchiveMetaInfo _openArchiveMeta;
        private string _openArchivePassword;
        private string _archiveSubDir = "";
        private readonly Stack<string> _backStack = new Stack<string>();
        private readonly Stack<string> _fwdStack = new Stack<string>();
        private readonly List<string> _addrHistory = new List<string>();
        private string _sortCol = "Name";
        private bool _sortAsc = true;
        private readonly Dictionary<string, Tuple<GridViewColumnHeader, string>> _sortHeaders = new Dictionary<string, Tuple<GridViewColumnHeader, string>>();

        // Secondary Pane state (F9 Dual-Pane mode like 7-Zip!)
        private string _curDir2;

        // UI controls
        private Grid _rootGrid;
        private TreeView _navTree;
        private TextBox _addrBox;
        private TextBox _filterBox;
        private Border _archiveBanner;
        private TextBlock _archiveBannerTxt;
        private Border _commentPanel;
        private TextBox _commentPanelTxt;
        private ListView _list1;
        private ListView _list2;
        private Grid _list1Wrap;
        private Canvas _marqueeCanvas;
        private System.Windows.Shapes.Rectangle _marqueeRect;
        private bool _isMarquee;
        private bool _marqueeCtrl;
        private bool _marqueeShift;
        private HashSet<BrowserItem> _marqueeBaseSel;
        private ListViewItem _deferPlainSelectItem;
        private Point _marqueeOrigin;
        private bool _dragCandidate;
        private Point _dragStartPt;
        private bool _isInternalDrag;
        private bool _syncingTree;
        private TextBox _addrBox2;
        private TextBlock _statusLeft;
        private TextBlock _statusRight;
        private Border _progTrack;
        private Border _progFill;
        private Button _cancelBtn;

        private Style _ctxMenuStyle;
        private Style _menuItemStyle;
        private Style _sepStyle;

        public bool InitialArchivePreloaded { get; private set; }

        public MainWindow(string initialArchive = null, string initialDir = null)
        {
            Width = 1160;
            Height = 720;
            MinWidth = 860;
            MinHeight = 540;
            WindowStartupLocation = WindowStartupLocation.CenterScreen;
            AllowDrop = true;
            UseLayoutRounding = true;
            SnapsToDevicePixels = true;
            FontFamily = new FontFamily("Segoe UI");

            _curDir = !string.IsNullOrEmpty(initialDir) && Directory.Exists(initialDir)
                ? initialDir
                : Environment.GetFolderPath(Environment.SpecialFolder.Desktop);
            if (string.IsNullOrEmpty(_curDir) || !Directory.Exists(_curDir)) _curDir = @"C:\";
            _curDir2 = !string.IsNullOrEmpty(initialDir) && Directory.Exists(initialDir)
                ? initialDir
                : Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
            CleanupOldTempPreviewDirs();
            if (string.IsNullOrEmpty(_curDir2) || !Directory.Exists(_curDir2)) _curDir2 = @"C:\";

            // INSTANT DOUBLE-CLICK OPEN (<1 ms in-process manifest read BEFORE painting Frame 1, skips Desktop scan!)
            if (!string.IsNullOrEmpty(initialArchive) && File.Exists(initialArchive))
            {
                string parentDir = Path.GetDirectoryName(initialArchive);
                if (!string.IsNullOrEmpty(parentDir) && Directory.Exists(parentDir)) _curDir = parentDir;
                string fmt = ArchiveBackend.DetectFormat(initialArchive);
                if (fmt == "AYZ" || fmt == "ASYC")
                {
                    var fast = ArchiveBackend.TryListAsymFast(initialArchive, new FileInfo(initialArchive).Length);
                    if (fast != null && !fast.IsEncrypted)
                    {
                        _openArchive = fast;
                        _archiveSubDir = DetectSingleRootFolder(fast);
                        InitialArchivePreloaded = true;
                        AppSettings.AddRecent(initialArchive);
                    }
                }
                else if (fmt == "ZIP")
                {
                    try
                    {
                        var fastZ = ArchiveBackend.ListArchiveAsync(initialArchive, null, CancellationToken.None).Result;
                        if (fastZ != null)
                        {
                            _openArchive = fastZ;
                            _archiveSubDir = DetectSingleRootFolder(fastZ);
                            InitialArchivePreloaded = true;
                            AppSettings.AddRecent(initialArchive);
                        }
                    }
                    catch { }
                }
            }

            Drop += OnWindowDrop;
            DragOver += OnWindowDragOver;
            PreviewKeyDown += OnWindowKeyDown;
            Loaded += (s, e) => DwmHelper.ApplyTitleBarTheme(this, _pal.IsDark);

            RebuildUi();
        }

        private void RebuildUi()
        {
            _pal = AppSettings.IsDark ? AppPalette.Dark() : AppPalette.Light();
            Title = (_openArchive != null ? Path.GetFileName(_openArchive.ArchivePath) + " — " : "") + "Asym Archiver";
            Background = _pal.Bg;
            Foreground = _pal.Text;
            DwmHelper.ApplyTitleBarTheme(this, _pal.IsDark);

            // Apply authentic Dark/Light Win11 styles for ALL menus, context menus, and separators
            _ctxMenuStyle = UiTemplates.CreateContextMenuStyle(_pal);
            _menuItemStyle = UiTemplates.CreateMenuItemStyle(_pal);
            _sepStyle = UiTemplates.CreateSeparatorStyle(_pal);
            Resources[typeof(ContextMenu)] = _ctxMenuStyle;
            Resources[typeof(MenuItem)] = _menuItemStyle;
            Resources[typeof(Separator)] = _sepStyle;
            Resources[typeof(ScrollBar)] = UiTemplates.CreateScrollBarStyle(_pal);

            _rootGrid = new Grid();
            _rootGrid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto }); // 0: Menu Bar
            _rootGrid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto }); // 1: WinRAR Icon Toolbar
            _rootGrid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto }); // 2: Nav + Address + Filter
            _rootGrid.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) }); // 3: Tree + File Panes
            _rootGrid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto }); // 4: Status Bar

            var menu = BuildMenuBar();
            Grid.SetRow(menu, 0);
            _rootGrid.Children.Add(menu);

            var tb = BuildToolbar();
            Grid.SetRow(tb, 1);
            _rootGrid.Children.Add(tb);

            var nav = BuildNavBar();
            Grid.SetRow(nav, 2);
            _rootGrid.Children.Add(nav);

            var ws = BuildWorkspace();
            Grid.SetRow(ws, 3);
            _rootGrid.Children.Add(ws);

            var st = BuildStatusBar();
            Grid.SetRow(st, 4);
            _rootGrid.Children.Add(st);

            Content = _rootGrid;
            RefreshPrimaryView();
            if (AppSettings.DualPane && _list2 != null) RefreshSecondaryView();
            // Defer drive/tree enumeration until AFTER Frame 1 is painted (makes startup instant!)
            Dispatcher.BeginInvoke(System.Windows.Threading.DispatcherPriority.Background, new Action(() => PopulateNavTree()));
        }

        // ==================== 0. CLASSIC MENU BAR ====================
        private UIElement BuildMenuBar()
        {
            var bar = new Border { Background = _pal.MenuBg, BorderBrush = _pal.Border, BorderThickness = new Thickness(0, 0, 0, 1) };
            var m = new Menu { Background = Brushes.Transparent, Foreground = _pal.Text, FontSize = 12, Padding = new Thickness(6, 2, 6, 2) };

            var mFile = MakeMenu(L.T("m_file"));
            mFile.Items.Add(MakeMi(L.T("mi_open_arc"), async () => await PickAndOpenArchiveAsync()));
            mFile.Items.Add(MakeMi(L.T("mi_new_folder"), () => CreateNewFolder()));
            mFile.Items.Add(new Separator());
            mFile.Items.Add(MakeMi(L.T("mi_exit"), () => Close()));

            var mCmd = MakeMenu(L.T("m_commands"));
            mCmd.Items.Add(MakeMi(L.T("mi_add"), () => CmdAddArchive()));
            mCmd.Items.Add(MakeMi(L.T("mi_extract"), async () => await CmdExtractToAsync()));
            mCmd.Items.Add(MakeMi(L.T("mi_extract_here"), async () => await CmdExtractHereAsync()));
            mCmd.Items.Add(MakeMi(L.T("mi_test"), async () => await CmdTestAsync()));
            mCmd.Items.Add(new Separator());
            mCmd.Items.Add(MakeMi(L.T("mi_view"), async () => await CmdOpenOrViewAsync()));
            mCmd.Items.Add(MakeMi(L.T("mi_rename"), () => CmdRename()));
            mCmd.Items.Add(MakeMi(L.T("mi_delete"), () => CmdDelete()));

            var mTools = MakeMenu(L.T("m_tools"));
            mTools.Items.Add(MakeMi(L.T("mi_wizard"), async () => await CmdWizardAsync()));
            mTools.Items.Add(MakeMi(L.T("mi_find"), () => CmdFind()));
            mTools.Items.Add(MakeMi(L.T("mi_info"), async () => await CmdInfoAsync()));
            mTools.Items.Add(MakeMi(L.T("mi_convert"), async () => await CmdConvertAsync()));
            mTools.Items.Add(MakeMi(L.T("mi_batch_convert"), async () => await CmdBatchConvertAsync()));
            mTools.Items.Add(MakeMi(L.T("mi_repair"), async () => await CmdRepairAsync()));
            mTools.Items.Add(new Separator());
            mTools.Items.Add(MakeMi(L.T("mi_comment"), async () => await CmdCommentAsync()));
            mTools.Items.Add(MakeMi(L.T("mi_lock"), async () => await CmdLockArchiveAsync()));
            mTools.Items.Add(new Separator());
            mTools.Items.Add(MakeMi(L.T("mi_bench"), () => CmdBenchmark()));

            var mFav = MakeMenu(L.T("m_favorites"));
            mFav.Items.Add(MakeMi(L.T("mi_add_fav"), () => { if (_openArchive == null && Directory.Exists(_curDir)) { AppSettings.AddFavorite(_curDir); PopulateNavTree(); } }));
            if (AppSettings.Favorites.Count > 0)
            {
                mFav.Items.Add(new Separator());
                foreach (var fp in AppSettings.Favorites.ToList())
                {
                    string cap = fp;
                    mFav.Items.Add(MakeMi(Path.GetFileName(cap) + "  (" + cap + ")", () => NavigateToDirectory(cap)));
                }
            }

            var mOpt = MakeMenu(L.T("m_options"));
            mOpt.Items.Add(MakeMi(L.T("mi_dual"), () => { AppSettings.DualPane = !AppSettings.DualPane; AppSettings.Save(); RebuildUi(); }));
            mOpt.Items.Add(MakeMi(L.T("mi_hidden"), () => { AppSettings.ShowHidden = !AppSettings.ShowHidden; AppSettings.Save(); RefreshPrimaryView(); }));
            mOpt.Items.Add(new Separator());
            mOpt.Items.Add(MakeMi(L.T("mi_settings"), () => ShowSettingsDialog()));

            var mHelp = MakeMenu(L.T("m_help"));
            mHelp.Items.Add(MakeMi(L.T("mi_check_updates"), () =>
            {
                try { Process.Start(new ProcessStartInfo("https://github.com/Beratcyln/Asym/releases") { UseShellExecute = true }); } catch { }
            }));
            mHelp.Items.Add(MakeMi(L.T("mi_feedback"), () =>
            {
                var fd = new FeedbackDialog(_pal) { Owner = this };
                fd.ShowDialog();
            }));
            mHelp.Items.Add(MakeMenuSep());
            mHelp.Items.Add(MakeMi(L.T("mi_about"), () =>
            {
                string aboutMsg = AppSettings.Lang == "en"
                    ? "Asym Archiver · v1.0.0\n\n" +
                      "Independent, 100% lossless compression engine and modern multi-format file & archive manager built from scratch.\n\n" +
                      "• Native formats: .ayz (AES-256-GCM + Split .001), .asyc, .zip, .tar, .tar.gz, .gz\n" +
                      "• External formats: .7z, .rar, .xz, .bz2, .cab, .iso (via installed tools)\n" +
                      "• License: Dual License — GNU GPL v3.0 (Free/Open Source) + Commercial License\n" +
                      "• GitHub: github.com/Beratcyln/Asym"
                    : "Asym Arşivleyici · v1.0.0\n\n" +
                      "Sıfırdan geliştirilmiş bağımsız, %100 kayıpsız sıkıştırma motoru ve çok formatlı dosya yöneticisi.\n\n" +
                      "• Doğal formatlar: .ayz (AES-256-GCM + Ciltli .001), .asyc, .zip, .tar, .tar.gz, .gz\n" +
                      "• Harici formatlar: .7z, .rar, .xz, .bz2, .cab, .iso (kurulu araçlarla otomatik)\n" +
                      "• Lisans: Çift Lisans — GNU GPL v3.0 (Ücretsiz/Açık Kaynak) + Ticari Lisans\n" +
                      "• GitHub: github.com/Beratcyln/Asym";
                MessageBox.Show(this, aboutMsg, "Asym Archiver", MessageBoxButton.OK, MessageBoxImage.Information);
            }));

            var mFeedback = MakeMenu(L.T("m_feedback"));
            mFeedback.Foreground = _pal.Accent;
            mFeedback.Click += (s, e) =>
            {
                var fd = new FeedbackDialog(_pal) { Owner = this };
                fd.ShowDialog();
            };

            m.Items.Add(mFile); m.Items.Add(mCmd); m.Items.Add(mTools);
            m.Items.Add(mFav); m.Items.Add(mOpt); m.Items.Add(mHelp); m.Items.Add(mFeedback);
            bar.Child = m;
            return bar;
        }

        private MenuItem MakeMenu(string header)
        {
            return new MenuItem { Header = header, Style = _menuItemStyle, Foreground = _pal.Text };
        }

        private MenuItem MakeMi(string header, Action click, bool bold = false, bool enabled = true)
        {
            var mi = new MenuItem
            {
                Header = header,
                Style = _menuItemStyle,
                Foreground = _pal.Text,
                FontWeight = bold ? FontWeights.SemiBold : FontWeights.Normal,
                IsEnabled = enabled
            };
            mi.Click += (s, e) => click();
            return mi;
        }

        private Separator MakeMenuSep()
        {
            return new Separator { Style = _sepStyle };
        }

        // ==================== 1. WINRAR-STYLE BIG ICON TOOLBAR ====================
        private UIElement BuildToolbar()
        {
            var bar = new Border
            {
                Background = _pal.Bar,
                BorderBrush = _pal.Border,
                BorderThickness = new Thickness(0, 0, 0, 1),
                Padding = new Thickness(8, 5, 8, 5)
            };
            var sp = new StackPanel { Orientation = Orientation.Horizontal };

            sp.Children.Add(MakeToolBtn("add", L.T("tb_add"), _pal.IconAdd, () => CmdAddArchive()));
            sp.Children.Add(MakeToolBtn("extract", L.T("tb_extract"), _pal.IconExtract, async () => await CmdExtractToAsync()));
            sp.Children.Add(MakeToolBtn("test", L.T("tb_test"), _pal.IconTest, async () => await CmdTestAsync()));
            sp.Children.Add(MakeToolBtn("view", L.T("tb_view"), _pal.Text, async () => await CmdOpenOrViewAsync()));
            sp.Children.Add(MakeToolBtn("delete", L.T("tb_delete"), _pal.IconDanger, () => CmdDelete()));
            sp.Children.Add(MakeSep());
            sp.Children.Add(MakeToolBtn("find", L.T("tb_find"), _pal.Text, () => CmdFind()));
            sp.Children.Add(MakeToolBtn("wizard", L.T("tb_wizard"), _pal.Accent, async () => await CmdWizardAsync()));
            sp.Children.Add(MakeToolBtn("info", L.T("tb_info"), _pal.Text, async () => await CmdInfoAsync()));
            sp.Children.Add(MakeToolBtn("convert", L.T("tb_convert"), _pal.Accent, async () => await CmdConvertAsync()));
            sp.Children.Add(MakeToolBtn("bench", L.T("tb_bench"), _pal.Text, () => CmdBenchmark()));
            sp.Children.Add(MakeSep());
            sp.Children.Add(MakeToolBtn("split", L.T("tb_split"), AppSettings.DualPane ? _pal.Accent : _pal.Text, () => { AppSettings.DualPane = !AppSettings.DualPane; AppSettings.Save(); RebuildUi(); }, AppSettings.DualPane));
            sp.Children.Add(MakeToolBtn("settings", L.T("tb_settings"), _pal.Text, () => ShowSettingsDialog()));

            bar.Child = sp;
            return bar;
        }

        private UIElement MakeSep()
        {
            return new Border { Width = 1, Height = 34, Background = _pal.Border, Margin = new Thickness(6, 2, 6, 2) };
        }

        private Button MakeToolBtn(string iconKind, string label, Brush iconBrush, Action onClick, bool active = false)
        {
            var st = new StackPanel { HorizontalAlignment = HorizontalAlignment.Center };
            var ic = VectorIcons.Make(iconKind, iconBrush, 20);
            st.Children.Add(ic);
            st.Children.Add(new TextBlock
            {
                Text = label,
                FontSize = 11,
                Foreground = active ? _pal.Accent : _pal.Text,
                HorizontalAlignment = HorizontalAlignment.Center,
                Margin = new Thickness(0, 3, 0, 0)
            });

            var btn = new Button
            {
                Content = st,
                MinWidth = 60,
                Height = 46,
                Padding = new Thickness(8, 4, 8, 3),
                Margin = new Thickness(1, 0, 1, 0),
                Background = active ? (Brush)_pal.AccentSoft : Brushes.Transparent,
                BorderBrush = active ? (Brush)_pal.SelBorder : Brushes.Transparent,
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

            var hov = new Trigger { Property = UIElement.IsMouseOverProperty, Value = true };
            hov.Setters.Add(new Setter(Border.BackgroundProperty, _pal.Hover, "bd"));
            hov.Setters.Add(new Setter(Border.BorderBrushProperty, _pal.Border, "bd"));
            tpl.Triggers.Add(hov);

            btn.Template = tpl;
            btn.Click += (s, e) => onClick();
            return btn;
        }

        // ==================== 2. NAVIGATION + ADDRESS + FILTER BAR ====================
        private UIElement BuildNavBar()
        {
            var bar = new Border
            {
                Background = _pal.MenuBg,
                BorderBrush = _pal.Border,
                BorderThickness = new Thickness(0, 0, 0, 1),
                Padding = new Thickness(8, 5, 8, 5)
            };
            var dock = new DockPanel();

            var leftBtns = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 0, 8, 0) };
            leftBtns.Children.Add(MakeIconBtn("back", () => GoBack()));
            leftBtns.Children.Add(MakeIconBtn("fwd", () => GoForward()));
            leftBtns.Children.Add(MakeIconBtn("up", () => GoUp()));
            leftBtns.Children.Add(MakeIconBtn("refresh", () => RefreshPrimaryView()));
            DockPanel.SetDock(leftBtns, Dock.Left);
            dock.Children.Add(leftBtns);

            // Right Filter box with crisp placeholder
            var fWrap = new Grid { Width = 210, Height = 28, Margin = new Thickness(8, 0, 0, 0) };
            _filterBox = UiFactory.MakeTextBox(_pal, "", 28);
            var fPh = new TextBlock { Text = L.T("filter_hint"), FontSize = 11.5, Foreground = _pal.Muted, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(9, 0, 8, 0), IsHitTestVisible = false };
            _filterBox.TextChanged += (s, e) =>
            {
                fPh.Visibility = string.IsNullOrEmpty(_filterBox.Text) ? Visibility.Visible : Visibility.Collapsed;
                RefreshPrimaryView();
            };
            fWrap.Children.Add(_filterBox);
            fWrap.Children.Add(fPh);
            DockPanel.SetDock(fWrap, Dock.Right);
            dock.Children.Add(fWrap);

            // Editable Address Bar + History Dropdown (▾)
            var addrWrap = new Grid { Height = 28 };
            _addrBox = UiFactory.MakeTextBox(_pal, _curDir, 28);
            _addrBox.Padding = new Thickness(8, 3, 28, 3);
            _addrBox.KeyDown += async (s, e) =>
            {
                if (e.Key == Key.Enter)
                {
                    string target = _addrBox.Text.Trim();
                    if (Directory.Exists(target)) NavigateToDirectory(target);
                    else if (File.Exists(target) && ArchiveBackend.IsSupportedArchive(target)) await OpenArchiveAsync(target);
                }
            };
            var histBtn = new Button
            {
                Content = "▾",
                Width = 24,
                Height = 24,
                HorizontalAlignment = HorizontalAlignment.Right,
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(0, 0, 2, 0),
                Background = Brushes.Transparent,
                BorderBrush = Brushes.Transparent,
                Foreground = _pal.SubText,
                FontSize = 11,
                Cursor = Cursors.Hand,
                ToolTip = AppSettings.Lang == "en" ? "Recent locations" : "Son konumlar"
            };
            histBtn.Click += (s, e) => ShowAddressHistoryMenu(addrWrap);
            addrWrap.Children.Add(_addrBox);
            addrWrap.Children.Add(histBtn);
            dock.Children.Add(addrWrap);

            bar.Child = dock;
            return bar;
        }

        private Button MakeIconBtn(string kind, Action onClick)
        {
            var btn = new Button
            {
                Content = VectorIcons.Make(kind, _pal.Text, 15),
                Width = 28,
                Height = 28,
                Margin = new Thickness(0, 0, 3, 0),
                Background = Brushes.Transparent,
                BorderBrush = Brushes.Transparent,
                BorderThickness = new Thickness(1),
                Cursor = Cursors.Hand
            };
            var tpl = new ControlTemplate(typeof(Button));
            var bd = new FrameworkElementFactory(typeof(Border));
            bd.Name = "bd";
            bd.SetValue(Border.CornerRadiusProperty, new CornerRadius(4));
            bd.SetValue(Border.BackgroundProperty, new TemplateBindingExtension(Button.BackgroundProperty));
            var cp = new FrameworkElementFactory(typeof(ContentPresenter));
            cp.SetValue(ContentPresenter.HorizontalAlignmentProperty, HorizontalAlignment.Center);
            cp.SetValue(ContentPresenter.VerticalAlignmentProperty, VerticalAlignment.Center);
            bd.AppendChild(cp);
            tpl.VisualTree = bd;
            var hov = new Trigger { Property = UIElement.IsMouseOverProperty, Value = true };
            hov.Setters.Add(new Setter(Border.BackgroundProperty, _pal.Hover, "bd"));
            tpl.Triggers.Add(hov);
            btn.Template = tpl;
            btn.Click += (s, e) => onClick();
            return btn;
        }

        // ==================== 3. MAIN WORKSPACE (LEFT TREE + FILE PANES) ====================
        private UIElement BuildWorkspace()
        {
            var g = new Grid();
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(210), MinWidth = 140 });
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(4) });
            g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            if (AppSettings.DualPane)
            {
                g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(5) });
                g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            }

            // Left Folder Tree Sidebar
            var treeWrap = new Border { Background = _pal.Panel, BorderBrush = _pal.Border, BorderThickness = new Thickness(0, 0, 1, 0) };
            _navTree = new TreeView
            {
                Background = Brushes.Transparent,
                Foreground = _pal.Text,
                BorderThickness = new Thickness(0),
                Padding = new Thickness(4, 6, 4, 6),
                FontSize = 12.5
            };
            ScrollViewer.SetHorizontalScrollBarVisibility(_navTree, ScrollBarVisibility.Disabled);
            var tviStyle = UiTemplates.CreateTreeViewItemStyle(_pal);
            _navTree.ItemContainerStyle = tviStyle;
            _navTree.Resources[typeof(TreeViewItem)] = tviStyle;
            treeWrap.Child = _navTree;
            g.Children.Add(treeWrap);

            var sp1 = new GridSplitter { HorizontalAlignment = HorizontalAlignment.Stretch, Background = Brushes.Transparent, Cursor = Cursors.SizeWE };
            Grid.SetColumn(sp1, 1);
            g.Children.Add(sp1);

            // Primary Pane (Archive Banner + File ListView)
            var p1 = new Grid();
            p1.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            p1.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });

            _archiveBanner = new Border
            {
                Background = _pal.AccentSoft,
                BorderBrush = _pal.Border,
                BorderThickness = new Thickness(0, 0, 0, 1),
                Padding = new Thickness(10, 5, 10, 5),
                Visibility = Visibility.Collapsed
            };
            var abDock = new DockPanel();
            var bExitArc = UiFactory.MakeButton("← Klasöre Dön", _pal, false, 24, 10);
            bExitArc.Click += (s, e) => CloseArchive();
            DockPanel.SetDock(bExitArc, Dock.Right);
            abDock.Children.Add(bExitArc);
            _archiveBannerTxt = new TextBlock { FontSize = 12, FontWeight = FontWeights.SemiBold, Foreground = _pal.Accent, VerticalAlignment = VerticalAlignment.Center };
            abDock.Children.Add(_archiveBannerTxt);
            _archiveBanner.Child = abDock;
            p1.Children.Add(_archiveBanner);

            var listAndComment = new Grid();
            listAndComment.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            listAndComment.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            _list1Wrap = new Grid { ClipToBounds = true };
            _list1 = BuildFileListView(true);
            _list1Wrap.Children.Add(_list1);

            // Translucent rubber-band marquee selection overlay (strictly clipped to file list!)
            _marqueeCanvas = new Canvas { IsHitTestVisible = false, ClipToBounds = true };
            _marqueeRect = new System.Windows.Shapes.Rectangle
            {
                Fill = new SolidColorBrush(Color.FromArgb(48, 76, 194, 255)),
                Stroke = _pal.Accent,
                StrokeThickness = 1,
                RadiusX = 2,
                RadiusY = 2,
                Visibility = Visibility.Collapsed
            };
            _marqueeCanvas.Children.Add(_marqueeRect);
            _list1Wrap.Children.Add(_marqueeCanvas);
            listAndComment.Children.Add(_list1Wrap);

            // Collapsible WinRAR-style Archive Comment Side Panel
            _commentPanel = new Border
            {
                Width = 240,
                Background = _pal.Panel,
                BorderBrush = _pal.Border,
                BorderThickness = new Thickness(1, 0, 0, 0),
                Padding = new Thickness(10, 8, 10, 8),
                Visibility = Visibility.Collapsed
            };
            var cpGrid = new Grid();
            cpGrid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            cpGrid.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
            cpGrid.Children.Add(new TextBlock { Text = AppSettings.Lang == "en" ? "Archive Comment" : "Arşiv Yorumu", FontSize = 11.5, FontWeight = FontWeights.SemiBold, Foreground = _pal.Accent, Margin = new Thickness(0, 0, 0, 6) });
            _commentPanelTxt = new TextBox
            {
                IsReadOnly = true,
                TextWrapping = TextWrapping.Wrap,
                VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
                Background = Brushes.Transparent,
                Foreground = _pal.Text,
                BorderThickness = new Thickness(0),
                FontSize = 12
            };
            Grid.SetRow(_commentPanelTxt, 1);
            cpGrid.Children.Add(_commentPanelTxt);
            _commentPanel.Child = cpGrid;
            Grid.SetColumn(_commentPanel, 1);
            listAndComment.Children.Add(_commentPanel);

            Grid.SetRow(listAndComment, 1);
            p1.Children.Add(listAndComment);
            Grid.SetColumn(p1, 2);
            g.Children.Add(p1);

            // Optional 2nd Pane (F9 Dual-Pane like 7-Zip!)
            if (AppSettings.DualPane)
            {
                var sp2 = new GridSplitter { HorizontalAlignment = HorizontalAlignment.Stretch, Background = _pal.Border, Cursor = Cursors.SizeWE };
                Grid.SetColumn(sp2, 3);
                g.Children.Add(sp2);

                var p2 = new Grid();
                p2.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
                p2.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });

                var bar2 = new Border { Background = _pal.MenuBg, BorderBrush = _pal.Border, BorderThickness = new Thickness(0, 0, 0, 1), Padding = new Thickness(6, 4, 6, 4) };
                var d2 = new DockPanel();
                var up2 = MakeIconBtn("up", () =>
                {
                    var par = Directory.GetParent(_curDir2);
                    if (par != null) { _curDir2 = par.FullName; RefreshSecondaryView(); }
                });
                DockPanel.SetDock(up2, Dock.Left); d2.Children.Add(up2);
                _addrBox2 = UiFactory.MakeTextBox(_pal, _curDir2, 26);
                _addrBox2.KeyDown += (s, e) => { if (e.Key == Key.Enter && Directory.Exists(_addrBox2.Text.Trim())) { _curDir2 = _addrBox2.Text.Trim(); RefreshSecondaryView(); } };
                d2.Children.Add(_addrBox2);
                bar2.Child = d2;
                p2.Children.Add(bar2);

                _list2 = BuildFileListView(false);
                Grid.SetRow(_list2, 1);
                p2.Children.Add(_list2);
                Grid.SetColumn(p2, 4);
                g.Children.Add(p2);
            }

            return g;
        }

        private ListView BuildFileListView(bool isPrimary)
        {
            var lv = new ListView
            {
                Background = _pal.Panel,
                Foreground = _pal.Text,
                BorderThickness = new Thickness(0),
                FontSize = 12.5,
                SelectionMode = SelectionMode.Extended
            };
            VirtualizingPanel.SetIsVirtualizing(lv, true);
            VirtualizingPanel.SetVirtualizationMode(lv, VirtualizationMode.Recycling);

            lv.ItemContainerStyle = UiTemplates.CreateListViewItemStyle(_pal);

            // Custom flat column header (NO white default WPF borders!)
            var hdrStyle = new Style(typeof(GridViewColumnHeader));
            hdrStyle.Setters.Add(new Setter(Control.ForegroundProperty, _pal.SubText));
            hdrStyle.Setters.Add(new Setter(Control.FontWeightProperty, FontWeights.SemiBold));
            hdrStyle.Setters.Add(new Setter(Control.FontSizeProperty, 11.5));
            var hdrTpl = new ControlTemplate(typeof(GridViewColumnHeader));
            var hdrBd = new FrameworkElementFactory(typeof(Border));
            hdrBd.SetValue(Border.BackgroundProperty, _pal.HeaderBg);
            hdrBd.SetValue(Border.BorderBrushProperty, _pal.Border);
            hdrBd.SetValue(Border.BorderThicknessProperty, new Thickness(0, 0, 1, 1));
            hdrBd.SetValue(Border.PaddingProperty, new Thickness(8, 6, 8, 6));
            var hdrCp = new FrameworkElementFactory(typeof(ContentPresenter));
            hdrCp.SetValue(ContentPresenter.VerticalAlignmentProperty, VerticalAlignment.Center);
            hdrCp.SetValue(ContentPresenter.HorizontalAlignmentProperty, HorizontalAlignment.Left);
            hdrBd.AppendChild(hdrCp);
            hdrTpl.VisualTree = hdrBd;
            hdrStyle.Setters.Add(new Setter(Control.TemplateProperty, hdrTpl));

            var gv = new GridView { ColumnHeaderContainerStyle = hdrStyle };

            // Name column with real Windows 16x16 Shell Icon + crisp filename!
            var nameTpl = new DataTemplate();
            var spF = new FrameworkElementFactory(typeof(StackPanel));
            spF.SetValue(StackPanel.OrientationProperty, Orientation.Horizontal);
            spF.SetValue(StackPanel.VerticalAlignmentProperty, VerticalAlignment.Center);
            spF.SetValue(FrameworkElement.TagProperty, "NameHitBox");
            spF.SetValue(FrameworkElement.HorizontalAlignmentProperty, HorizontalAlignment.Left);
            var imgF = new FrameworkElementFactory(typeof(Image));
            imgF.SetValue(Image.WidthProperty, 16.0);
            imgF.SetValue(Image.HeightProperty, 16.0);
            imgF.SetValue(Image.MarginProperty, new Thickness(0, 0, 7, 0));
            imgF.SetBinding(Image.SourceProperty, new Binding("Icon"));
            var txtF = new FrameworkElementFactory(typeof(TextBlock));
            txtF.SetValue(TextBlock.VerticalAlignmentProperty, VerticalAlignment.Center);
            txtF.SetBinding(TextBlock.TextProperty, new Binding("Name"));
            spF.AppendChild(imgF);
            spF.AppendChild(txtF);
            nameTpl.VisualTree = spF;

            if (isPrimary) _sortHeaders.Clear();
            gv.Columns.Add(new GridViewColumn { Header = MakeSortHeader(L.T("col_name"), "Name", isPrimary), Width = AppSettings.DualPane ? 175 : 330, CellTemplate = nameTpl });
            gv.Columns.Add(new GridViewColumn { Header = MakeSortHeader(L.T("col_size"), "Size", isPrimary), Width = AppSettings.DualPane ? 72 : 92, DisplayMemberBinding = new Binding("SizeText") });
            gv.Columns.Add(new GridViewColumn { Header = MakeSortHeader(L.T("col_type"), "Type", isPrimary), Width = AppSettings.DualPane ? 95 : 128, DisplayMemberBinding = new Binding("TypeLabel") });
            if (!AppSettings.DualPane)
                gv.Columns.Add(new GridViewColumn { Header = MakeSortHeader(L.T("col_date"), "Date", isPrimary), Width = 145, DisplayMemberBinding = new Binding("DateText") });
            if (isPrimary) UpdateSortHeaders();
            lv.View = gv;

            if (isPrimary)
            {
                lv.Padding = new Thickness(0, 0, 0, 52);
                lv.SelectionChanged += (s, e) => UpdateStatusCounts();
                lv.MouseDoubleClick += async (s, e) => await CmdOpenOrViewAsync();
                lv.ContextMenu = new ContextMenu { Style = _ctxMenuStyle };
                lv.ContextMenuOpening += OnList1ContextMenuOpening;
                lv.PreviewMouseRightButtonDown += OnList1PreviewRightMouseDown;
                lv.PreviewMouseLeftButtonDown += OnList1PreviewLeftMouseDown;
                lv.PreviewMouseMove += OnList1PreviewMouseMove;
                lv.PreviewMouseLeftButtonUp += OnList1PreviewLeftMouseUp;
            }
            else
            {
                lv.AllowDrop = true;
                lv.DragOver += OnPane2DragOver;
                lv.Drop += OnPane2Drop;
                lv.MouseDoubleClick += async (s, e) =>
                {
                    var it = lv.SelectedItem as BrowserItem;
                    if (it == null) return;
                    if (it.IsParent) { var par = Directory.GetParent(_curDir2); if (par != null) { _curDir2 = par.FullName; RefreshSecondaryView(); } }
                    else if (it.IsDir) { _curDir2 = it.FullPath; RefreshSecondaryView(); }
                    else if (it.IsArchive) { await OpenArchiveAsync(it.FullPath); }
                    else { try { Process.Start(new ProcessStartInfo(it.FullPath) { UseShellExecute = true }); } catch { } }
                };
            }
            return lv;
        }

        // ==================== CONTEXT-AWARE DYNAMIC RIGHT-CLICK MENU ====================
        private static T FindAncestor<T>(DependencyObject d) where T : DependencyObject
        {
            while (d != null)
            {
                if (d is T) return (T)d;
                d = VisualTreeHelper.GetParent(d);
            }
            return null;
        }

        private void OnList1PreviewRightMouseDown(object sender, MouseButtonEventArgs e)
        {
            var dep = e.OriginalSource as DependencyObject;
            var lvi = FindAncestor<ListViewItem>(dep);
            if (lvi == null)
            {
                // Right-clicked empty space → clear selection so Empty Space menu shows!
                _list1.SelectedItems.Clear();
            }
            else if (!lvi.IsSelected)
            {
                _list1.SelectedItems.Clear();
                lvi.IsSelected = true;
            }
        }

        private void OnList1ContextMenuOpening(object sender, ContextMenuEventArgs e)
        {
            var cm = _list1.ContextMenu;
            if (cm == null) return;
            cm.Style = _ctxMenuStyle;
            cm.Items.Clear();

            var sel = SelectedRealItems();

            // CASE 4: INSIDE AN OPEN ARCHIVE
            if (_openArchive != null)
            {
                bool canEdit = ArchiveBackend.CanEditArchive(_openArchive.ArchivePath);
                if (sel.Count > 0)
                {
                    if (sel.Count == 1)
                    {
                        cm.Items.Add(MakeMi(sel[0].IsDir ? L.T("ctx_open_dir") : L.T("ctx_preview"), async () => await CmdOpenOrViewAsync(), true));
                        if (!sel[0].IsDir)
                            cm.Items.Add(MakeMi(AppSettings.Lang == "en" ? "Quick Preview  (Space)" : "Hızlı Önizleme  (Space)", async () => await CmdQuickPreviewAsync()));
                    }
                    cm.Items.Add(MakeMi(L.T("ctx_ext_sel"), async () => await CmdExtractSelectedAsync(false), sel.Count > 1));
                    cm.Items.Add(MakeMi(L.T("ctx_ext_sel_here"), async () => await CmdExtractSelectedAsync(true)));
                    cm.Items.Add(MakeMi(AppSettings.Lang == "en" ? "Copy  (Ctrl+C)" : "Kopyala  (Ctrl+C)", () => CmdCopyToClipboard(false)));
                    cm.Items.Add(MakeMenuSep());
                    cm.Items.Add(MakeMi(L.T("ctx_ext_all"), async () => await CmdExtractToAsync()));
                    if (canEdit)
                    {
                        cm.Items.Add(MakeMenuSep());
                        cm.Items.Add(MakeMi(L.T("ctx_add_files"), async () => await CmdAddFilesToOpenArchiveAsync()));
                        cm.Items.Add(MakeMi(L.T("ctx_add_folder"), async () => await CmdAddFolderToOpenArchiveAsync()));
                        if (ClipboardHasFiles())
                            cm.Items.Add(MakeMi(AppSettings.Lang == "en" ? "Paste into Archive  (Ctrl+V)" : "Arşive Yapıştır  (Ctrl+V)", async () => await CmdPasteFromClipboardAsync()));
                        cm.Items.Add(MakeMi(L.T("ctx_del_arc"), async () => await CmdDeleteSelectedFromArchiveAsync()));
                    }
                    cm.Items.Add(MakeMenuSep());
                    cm.Items.Add(MakeMi(L.T("mi_test"), async () => await CmdTestAsync()));
                    cm.Items.Add(MakeMi(L.T("mi_info"), async () => await CmdInfoAsync()));
                    cm.Items.Add(MakeMi(AppSettings.Lang == "en" ? "Properties  (Alt+Enter)" : "Özellikler  (Alt+Enter)", () => CmdProperties()));
                }
                else
                {
                    cm.Items.Add(MakeMi(L.T("ctx_ext_all"), async () => await CmdExtractToAsync(), true));
                    if (canEdit)
                    {
                        cm.Items.Add(MakeMenuSep());
                        cm.Items.Add(MakeMi(L.T("ctx_add_files"), async () => await CmdAddFilesToOpenArchiveAsync()));
                        cm.Items.Add(MakeMi(L.T("ctx_add_folder"), async () => await CmdAddFolderToOpenArchiveAsync()));
                        if (ClipboardHasFiles())
                            cm.Items.Add(MakeMi(AppSettings.Lang == "en" ? "Paste into Archive  (Ctrl+V)" : "Arşive Yapıştır  (Ctrl+V)", async () => await CmdPasteFromClipboardAsync()));
                    }
                    cm.Items.Add(MakeMenuSep());
                    cm.Items.Add(MakeMi(L.T("mi_test"), async () => await CmdTestAsync()));
                    cm.Items.Add(MakeMi(L.T("mi_info"), async () => await CmdInfoAsync()));
                    cm.Items.Add(MakeMenuSep());
                    cm.Items.Add(MakeMi(L.T("ctx_exit_arc"), () => CloseArchive()));
                }
                return;
            }

            // CASE 1: EMPTY SPACE IN NORMAL FOLDER
            if (sel.Count == 0)
            {
                if (ClipboardHasFiles())
                {
                    cm.Items.Add(MakeMi(AppSettings.Lang == "en" ? "Paste  (Ctrl+V)" : "Yapıştır  (Ctrl+V)", async () => await CmdPasteFromClipboardAsync(), true));
                    cm.Items.Add(MakeMenuSep());
                }
                cm.Items.Add(MakeMi(L.T("mi_new_folder"), () => CreateNewFolder()));
                cm.Items.Add(MakeMi(L.T("ctx_refresh"), () => RefreshPrimaryView()));
                cm.Items.Add(MakeMenuSep());
                cm.Items.Add(MakeMi(L.T("ctx_pack_dir"), () => ShowCreateDialog(new List<string> { _curDir })));
                cm.Items.Add(MakeMi(L.T("mi_add_fav"), () => { if (Directory.Exists(_curDir)) { AppSettings.AddFavorite(_curDir); PopulateNavTree(); } }));
                cm.Items.Add(MakeMenuSep());
                cm.Items.Add(MakeMi(L.T("ctx_open_exp"), () => { try { Process.Start(new ProcessStartInfo("explorer.exe", "\"" + _curDir + "\"") { UseShellExecute = true }); } catch { } }));
                cm.Items.Add(MakeMi(AppSettings.Lang == "en" ? "Properties  (Alt+Enter)" : "Özellikler  (Alt+Enter)", () => CmdProperties()));
                return;
            }

            // CASE 3: SINGLE ARCHIVE FILE SELECTED IN NORMAL FOLDER
            if (sel.Count == 1 && sel[0].IsArchive)
            {
                var arcItem = sel[0];
                string stem = Path.GetFileNameWithoutExtension(arcItem.Name);
                if (stem.EndsWith(".ayz", StringComparison.OrdinalIgnoreCase) || stem.EndsWith(".asyc", StringComparison.OrdinalIgnoreCase))
                    stem = Path.GetFileNameWithoutExtension(stem);
                string fmt = ArchiveBackend.DetectFormat(arcItem.FullPath);

                cm.Items.Add(MakeMi(L.T("ctx_open_asym"), async () => await CmdOpenOrViewAsync(), true));
                cm.Items.Add(MakeMenuSep());
                cm.Items.Add(MakeMi(L.T("mi_extract"), async () => await CmdExtractToAsync()));
                cm.Items.Add(MakeMi(L.T("mi_extract_here"), async () => await CmdExtractHereDirectAsync(arcItem.FullPath, false)));
                string subLbl = AppSettings.Lang == "en" ? ("Extract to \"" + stem + "\\\"") : ("\"" + stem + "\\" + L.T("ctx_ext_sub_sfx"));
                cm.Items.Add(MakeMi(subLbl, async () => await CmdExtractHereDirectAsync(arcItem.FullPath, true)));
                cm.Items.Add(MakeMenuSep());
                cm.Items.Add(MakeMi(L.T("mi_test"), async () => await CmdTestAsync()));
                cm.Items.Add(MakeMi(L.T("mi_info"), async () => await CmdInfoAsync()));
                if (fmt != "AYZ")
                    cm.Items.Add(MakeMi(L.T("mi_convert"), async () => await CmdConvertAsync()));
                cm.Items.Add(MakeMenuSep());
                cm.Items.Add(MakeMi(AppSettings.Lang == "en" ? "Cut  (Ctrl+X)" : "Kes  (Ctrl+X)", () => CmdCopyToClipboard(true)));
                cm.Items.Add(MakeMi(AppSettings.Lang == "en" ? "Copy  (Ctrl+C)" : "Kopyala  (Ctrl+C)", () => CmdCopyToClipboard(false)));
                cm.Items.Add(MakeMenuSep());
                cm.Items.Add(MakeMi(L.T("mi_rename"), () => CmdRename()));
                cm.Items.Add(MakeMi(L.T("mi_delete"), () => CmdDelete()));
                cm.Items.Add(MakeMi(L.T("ctx_copy_path"), () => CopySelectedPaths(sel)));
                cm.Items.Add(MakeMenuSep());
                cm.Items.Add(MakeMi(AppSettings.Lang == "en" ? "Properties  (Alt+Enter)" : "Özellikler  (Alt+Enter)", () => CmdProperties()));
                return;
            }

            // CASE 2: NORMAL FILE(S) / FOLDER(S) SELECTED (NO IRRELEVANT ARCHIVE ACTIONS!)
            if (sel.Count == 1)
            {
                cm.Items.Add(MakeMi(sel[0].IsDir ? L.T("ctx_open_dir") : L.T("ctx_open_file"), async () => await CmdOpenOrViewAsync(), true));
                if (!sel[0].IsDir)
                    cm.Items.Add(MakeMi(AppSettings.Lang == "en" ? "Quick Preview  (Space)" : "Hızlı Önizleme  (Space)", async () => await CmdQuickPreviewAsync()));
                cm.Items.Add(MakeMenuSep());
            }
            string quickName = sel.Count == 1
                ? (sel[0].IsDir ? sel[0].Name : Path.GetFileNameWithoutExtension(sel[0].Name))
                : Path.GetFileName(_curDir.TrimEnd('\\', '/'));
            if (string.IsNullOrEmpty(quickName)) quickName = "Archive";
            cm.Items.Add(MakeMi(L.T("mi_add"), () => CmdAddArchive(), sel.Count > 1));
            cm.Items.Add(MakeMi(L.T("ctx_quick_pack") + " → \"" + quickName + ".ayz\"", async () => await QuickPackMultipleAsync(sel.Select(x => x.FullPath).ToList(), quickName)));
            cm.Items.Add(MakeMenuSep());
            cm.Items.Add(MakeMi(AppSettings.Lang == "en" ? "Cut  (Ctrl+X)" : "Kes  (Ctrl+X)", () => CmdCopyToClipboard(true)));
            cm.Items.Add(MakeMi(AppSettings.Lang == "en" ? "Copy  (Ctrl+C)" : "Kopyala  (Ctrl+C)", () => CmdCopyToClipboard(false)));
            if (ClipboardHasFiles())
                cm.Items.Add(MakeMi(AppSettings.Lang == "en" ? "Paste  (Ctrl+V)" : "Yapıştır  (Ctrl+V)", async () => await CmdPasteFromClipboardAsync()));
            cm.Items.Add(MakeMenuSep());
            if (sel.Count == 1) cm.Items.Add(MakeMi(L.T("mi_rename"), () => CmdRename()));
            cm.Items.Add(MakeMi(L.T("mi_delete"), () => CmdDelete()));
            cm.Items.Add(MakeMi(L.T("ctx_copy_path"), () => CopySelectedPaths(sel)));
            cm.Items.Add(MakeMenuSep());
            cm.Items.Add(MakeMi(AppSettings.Lang == "en" ? "Properties  (Alt+Enter)" : "Özellikler  (Alt+Enter)", () => CmdProperties()));
        }

        private void CopySelectedPaths(List<BrowserItem> items)
        {
            if (items == null || items.Count == 0) return;
            try { Clipboard.SetText(string.Join(Environment.NewLine, items.Select(x => x.FullPath))); } catch { }
        }

        // ==================== RUBBER-BAND MARQUEE MULTI-SELECT + DRAG-OUT ====================
        private double GetListHeaderHeight()
        {
            try
            {
                var hdr = FindVisualChild<GridViewHeaderRowPresenter>(_list1);
                if (hdr != null && hdr.ActualHeight > 4) return hdr.ActualHeight;
            }
            catch { }
            return 28.0;
        }

        private static T FindVisualChild<T>(DependencyObject parent) where T : DependencyObject
        {
            if (parent == null) return null;
            int n = VisualTreeHelper.GetChildrenCount(parent);
            for (int i = 0; i < n; i++)
            {
                var child = VisualTreeHelper.GetChild(parent, i);
                if (child is T) return (T)child;
                var nested = FindVisualChild<T>(child);
                if (nested != null) return nested;
            }
            return null;
        }

        private Point ClampToListViewport(Point pt)
        {
            double headerH = GetListHeaderHeight();
            double maxX = Math.Max(0, _list1Wrap.ActualWidth - 2);
            double maxY = Math.Max(headerH, _list1Wrap.ActualHeight - 2);
            return new Point(
                Math.Max(0, Math.Min(maxX, pt.X)),
                Math.Max(headerH, Math.Min(maxY, pt.Y)));
        }

        private void BeginMarqueeAt(Point origin)
        {
            _dragCandidate = false;
            _deferPlainSelectItem = null;
            _isMarquee = true;
            _marqueeOrigin = ClampToListViewport(origin);
            _marqueeCtrl = (Keyboard.Modifiers & ModifierKeys.Control) != 0;
            _marqueeShift = (Keyboard.Modifiers & ModifierKeys.Shift) != 0;
            _marqueeBaseSel = new HashSet<BrowserItem>(
                _list1.SelectedItems.Cast<BrowserItem>().Where(x => x != null && !x.IsParent));
            if (!_marqueeCtrl && !_marqueeShift)
                _list1.SelectedItems.Clear();

            Canvas.SetLeft(_marqueeRect, _marqueeOrigin.X);
            Canvas.SetTop(_marqueeRect, _marqueeOrigin.Y);
            _marqueeRect.Width = 0;
            _marqueeRect.Height = 0;
            _marqueeRect.Visibility = Visibility.Visible;
            _list1.CaptureMouse();
            _list1.Focus();
        }

        private void OnList1PreviewLeftMouseDown(object sender, MouseButtonEventArgs e)
        {
            var dep = e.OriginalSource as DependencyObject;
            if (FindAncestor<ScrollBar>(dep) != null || FindAncestor<GridViewColumnHeader>(dep) != null)
                return;

            // Because ListViewItem uses HorizontalAlignment=Left, each row stops cleanly right at the end
            // of the "Modified" column. Clicking on a row selects/drags files; clicking to the right of
            // "Modified" or below the last row hits empty space (lvi == null) and starts marquee selection!
            var lvi = FindAncestor<ListViewItem>(dep);
            if (lvi != null)
            {
                _deferPlainSelectItem = null;
                var bi = lvi.DataContext as BrowserItem;
                if (bi == null || bi.IsParent)
                {
                    _dragCandidate = false;
                    return;
                }

                // Native Windows Explorer Ctrl+Click / Shift+Click / Ctrl+Shift+Click:
                // Never swallow modifier clicks so WPF Extended SelectionMode works identically to Windows!
                if (Keyboard.Modifiers != ModifierKeys.None)
                {
                    _dragCandidate = false;
                    return;
                }

                if (e.ClickCount == 1)
                {
                    _dragCandidate = true;
                    _dragStartPt = e.GetPosition(_list1);
                    // Pressing on an already-multi-selected item preserves the selection so the user can
                    // drag all selected items out; if they release without dragging, MouseUp selects just this row.
                    if (lvi.IsSelected && _list1.SelectedItems.Count > 1)
                    {
                        _deferPlainSelectItem = lvi;
                        _list1.Focus();
                        e.Handled = true;
                    }
                }
                return;
            }

            // Clicked on EMPTY SPACE (right of Modified column OR below rows) → start Rubber-Band Marquee!
            BeginMarqueeAt(e.GetPosition(_list1Wrap));
            e.Handled = true;
        }

        private void OnList1PreviewMouseMove(object sender, MouseEventArgs e)
        {
            if (_isMarquee)
            {
                if (e.LeftButton != MouseButtonState.Pressed) { EndMarquee(); return; }
                Point rawCur = e.GetPosition(_list1Wrap);
                Point cur = ClampToListViewport(rawCur);

                // Smooth edge auto-scroll when dragging near top/bottom of a long list
                var sv = FindVisualChild<ScrollViewer>(_list1);
                if (sv != null)
                {
                    double headerH = GetListHeaderHeight();
                    if (rawCur.Y > _list1Wrap.ActualHeight - 10) sv.LineDown();
                    else if (rawCur.Y < headerH + 6) sv.LineUp();
                }

                double x = Math.Min(_marqueeOrigin.X, cur.X);
                double y = Math.Min(_marqueeOrigin.Y, cur.Y);
                double w = Math.Abs(cur.X - _marqueeOrigin.X);
                double h = Math.Abs(cur.Y - _marqueeOrigin.Y);
                Canvas.SetLeft(_marqueeRect, x);
                Canvas.SetTop(_marqueeRect, y);
                _marqueeRect.Width = w;
                _marqueeRect.Height = h;

                var selBox = new Rect(x, y, Math.Max(1, w), Math.Max(1, h));
                bool ctrl = _marqueeCtrl || (Keyboard.Modifiers & ModifierKeys.Control) != 0;
                bool shift = _marqueeShift || (Keyboard.Modifiers & ModifierKeys.Shift) != 0;
                for (int i = 0; i < _list1.Items.Count; i++)
                {
                    var lvi = _list1.ItemContainerGenerator.ContainerFromIndex(i) as ListViewItem;
                    if (lvi == null) continue;
                    var bi = lvi.DataContext as BrowserItem;
                    if (bi == null || bi.IsParent) { lvi.IsSelected = false; continue; }
                    try
                    {
                        var bounds = lvi.TransformToAncestor(_list1Wrap).TransformBounds(new Rect(0, 0, lvi.ActualWidth, lvi.ActualHeight));
                        bool hit = selBox.IntersectsWith(bounds);
                        bool wasSel = _marqueeBaseSel != null && _marqueeBaseSel.Contains(bi);
                        if (ctrl) lvi.IsSelected = hit ? !wasSel : wasSel;      // Windows Explorer Ctrl+Drag: XOR toggle!
                        else if (shift) lvi.IsSelected = hit || wasSel;         // Windows Explorer Shift+Drag: add!
                        else lvi.IsSelected = hit;                              // Plain Drag: select box contents
                    }
                    catch { }
                }
                return;
            }

            if (_dragCandidate && e.LeftButton == MouseButtonState.Pressed && !_busy)
            {
                Point cur = e.GetPosition(_list1);
                if (Math.Abs(cur.X - _dragStartPt.X) > SystemParameters.MinimumHorizontalDragDistance + 2 ||
                    Math.Abs(cur.Y - _dragStartPt.Y) > SystemParameters.MinimumVerticalDragDistance + 2)
                {
                    _dragCandidate = false;
                    _deferPlainSelectItem = null;
                    StartDragOutSelected();
                }
            }
        }

        private void OnList1PreviewLeftMouseUp(object sender, MouseButtonEventArgs e)
        {
            if (_isMarquee)
            {
                EndMarquee();
                e.Handled = true;
                return;
            }
            if (_deferPlainSelectItem != null)
            {
                var lvi = _deferPlainSelectItem;
                _deferPlainSelectItem = null;
                _dragCandidate = false;
                _list1.SelectedItems.Clear();
                lvi.IsSelected = true;
                lvi.Focus();
                UpdateStatusCounts();
                e.Handled = true;
                return;
            }
            _dragCandidate = false;
        }

        private void EndMarquee()
        {
            _isMarquee = false;
            _marqueeBaseSel = null;
            _marqueeCtrl = false;
            _marqueeShift = false;
            _marqueeRect.Visibility = Visibility.Collapsed;
            if (_list1.IsMouseCaptured) _list1.ReleaseMouseCapture();
            UpdateStatusCounts();
        }

        private void StartDragOutSelected()
        {
            var sel = SelectedRealItems();
            if (sel.Count == 0) return;

            string[] dropPaths = null;
            if (_openArchive != null)
            {
                // Drag-out extraction from inside an open archive → Desktop, Explorer folder, or Pane 2!
                string stageDir = Path.Combine(Path.GetTempPath(), "asym-drag", Guid.NewGuid().ToString("N").Substring(0, 8));
                var oldCursor = Cursor;
                try
                {
                    Cursor = Cursors.Wait;
                    _statusLeft.Text = "Sürüklemek için çıkartılıyor...";
                    var memberPaths = sel.Select(x => x.FullPath).ToList();
                    var extracted = Task.Run(() => ArchiveBackend.ExtractSelectedEntriesAsync(
                        _openArchive.ArchivePath, memberPaths, _archiveSubDir, stageDir, _openArchivePassword, null, CancellationToken.None)).Result;
                    if (extracted != null && extracted.Count > 0)
                        dropPaths = extracted.ToArray();
                }
                catch (Exception ex)
                {
                    SetProgress("Sürükleme hatası: " + ex.Message, null);
                    return;
                }
                finally
                {
                    Cursor = oldCursor;
                    UpdateStatusCounts();
                }
            }
            else
            {
                dropPaths = sel.Select(x => x.FullPath).Where(p => File.Exists(p) || Directory.Exists(p)).ToArray();
            }

            if (dropPaths == null || dropPaths.Length == 0) return;
            _isInternalDrag = true;
            try
            {
                var data = new DataObject(DataFormats.FileDrop, dropPaths);
                DragDrop.DoDragDrop(_list1, data, DragDropEffects.Copy);
            }
            finally
            {
                _isInternalDrag = false;
            }
        }

        private void OnPane2DragOver(object sender, DragEventArgs e)
        {
            e.Effects = e.Data.GetDataPresent(DataFormats.FileDrop) ? DragDropEffects.Copy : DragDropEffects.None;
            e.Handled = true;
        }

        private void OnPane2Drop(object sender, DragEventArgs e)
        {
            e.Handled = true;
            if (!e.Data.GetDataPresent(DataFormats.FileDrop) || !Directory.Exists(_curDir2)) return;
            var files = (string[])e.Data.GetData(DataFormats.FileDrop);
            if (files == null || files.Length == 0) return;
            int copied = 0;
            foreach (var src in files)
            {
                try
                {
                    if (File.Exists(src))
                    {
                        string dst = Path.Combine(_curDir2, Path.GetFileName(src));
                        if (!string.Equals(Path.GetFullPath(src), Path.GetFullPath(dst), StringComparison.OrdinalIgnoreCase))
                        {
                            File.Copy(src, dst, true);
                            copied++;
                        }
                    }
                    else if (Directory.Exists(src))
                    {
                        string dst = Path.Combine(_curDir2, Path.GetFileName(src.TrimEnd('\\', '/')));
                        if (!string.Equals(Path.GetFullPath(src), Path.GetFullPath(dst), StringComparison.OrdinalIgnoreCase))
                        {
                            ArchiveBackend.CopyDirectoryRecursive(src, dst);
                            copied++;
                        }
                    }
                }
                catch { }
            }
            RefreshSecondaryView();
            SetProgress(string.Format("{0} öğe 2. panele kopyalandı.", copied), null);
        }

        private GridViewColumnHeader MakeSortHeader(string label, string colKey, bool isPrimary)
        {
            var h = new GridViewColumnHeader { Content = label, Cursor = Cursors.Hand };
            if (isPrimary)
            {
                _sortHeaders[colKey] = Tuple.Create(h, label);
                h.Click += (s, e) =>
                {
                    if (_sortCol == colKey) _sortAsc = !_sortAsc;
                    else { _sortCol = colKey; _sortAsc = true; }
                    UpdateSortHeaders();
                    RefreshPrimaryView();
                };
            }
            return h;
        }

        private void UpdateSortHeaders()
        {
            foreach (var kv in _sortHeaders)
            {
                var h = kv.Value.Item1;
                string lbl = kv.Value.Item2;
                if (kv.Key == _sortCol)
                {
                    var sp = new StackPanel { Orientation = Orientation.Horizontal };
                    sp.Children.Add(new TextBlock { Text = lbl, VerticalAlignment = VerticalAlignment.Center, Foreground = _pal.Text });
                    sp.Children.Add(new TextBlock
                    {
                        Text = _sortAsc ? "  ▲" : "  ▼",
                        FontSize = 9.5,
                        VerticalAlignment = VerticalAlignment.Center,
                        Foreground = _pal.Accent,
                        Margin = new Thickness(1, 1, 0, 0)
                    });
                    h.Content = sp;
                }
                else
                {
                    h.Content = lbl;
                }
            }
        }

        // Legacy static menu removed — replaced by OnList1ContextMenuOpening dynamic context-aware menu.

        // ==================== LEFT NAVIGATION TREE ====================
        private void PopulateNavTree()
        {
            if (_navTree == null) return;
            _navTree.Items.Clear();

            var quick = MakeTreeGroup(L.T("tree_quick"), true);
            AddTreeLink(quick, L.T("tree_desktop"), Environment.GetFolderPath(Environment.SpecialFolder.Desktop), ShellIcons.GetFolderIcon());
            string dl = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "Downloads");
            if (Directory.Exists(dl)) AddTreeLink(quick, L.T("tree_downloads"), dl, ShellIcons.GetFolderIcon());
            AddTreeLink(quick, L.T("tree_documents"), Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments), ShellIcons.GetFolderIcon());
            AddTreeLink(quick, L.T("tree_pictures"), Environment.GetFolderPath(Environment.SpecialFolder.MyPictures), ShellIcons.GetFolderIcon());
            _navTree.Items.Add(quick);

            var pc = MakeTreeGroup(L.T("tree_drives"), true);
            foreach (var drv in DriveInfo.GetDrives())
            {
                try
                {
                    if (!drv.IsReady) continue;
                    string lbl = string.IsNullOrEmpty(drv.VolumeLabel) ? drv.Name.TrimEnd('\\') : (drv.VolumeLabel + " (" + drv.Name.TrimEnd('\\') + ")");
                    var di = MakeTreeFolderNode(lbl, drv.RootDirectory.FullName, ShellIcons.GetDriveIcon(drv.Name));
                    pc.Items.Add(di);
                }
                catch { }
            }
            _navTree.Items.Add(pc);

            if (AppSettings.Favorites.Count > 0)
            {
                var fav = MakeTreeGroup(L.T("tree_favs"), true);
                foreach (var fp in AppSettings.Favorites.Where(Directory.Exists))
                    AddTreeLink(fav, Path.GetFileName(fp.TrimEnd('\\')), fp, ShellIcons.GetFolderIcon());
                _navTree.Items.Add(fav);
            }

            var validRec = AppSettings.Recent.Where(File.Exists).Take(6).ToList();
            if (validRec.Count > 0)
            {
                var rec = MakeTreeGroup(L.T("tree_recent"), true);
                foreach (var rp in validRec)
                {
                    string cap = rp;
                    var item = MakeTreeLeaf(Path.GetFileName(cap), ShellIcons.GetFileIcon(cap));
                    item.Tag = cap;
                    item.Selected += async (s, e) => { e.Handled = true; if (!_syncingTree) await OpenArchiveAsync(cap); };
                    rec.Items.Add(item);
                }
                _navTree.Items.Add(rec);
            }
            SyncNavTreeSelection();
        }

        private void SyncNavTreeSelection()
        {
            if (_navTree == null) return;
            string activeTarget = _openArchive != null ? _openArchive.ArchivePath : _curDir;
            if (string.IsNullOrEmpty(activeTarget)) return;
            string normTarget = activeTarget.TrimEnd('\\');
            _syncingTree = true;
            try
            {
                SelectMatchingTreeNode(_navTree.Items, normTarget);
            }
            finally
            {
                _syncingTree = false;
            }
        }

        private bool SelectMatchingTreeNode(ItemCollection items, string normTarget)
        {
            bool found = false;
            foreach (var obj in items)
            {
                var tvi = obj as TreeViewItem;
                if (tvi == null) continue;
                string tag = tvi.Tag as string;
                bool match = !string.IsNullOrEmpty(tag) &&
                    string.Equals(tag.TrimEnd('\\'), normTarget, StringComparison.OrdinalIgnoreCase);
                if (match && !found)
                {
                    tvi.IsSelected = true;
                    found = true;
                }
                else
                {
                    if (tvi.IsSelected) tvi.IsSelected = false;
                }
                if (tvi.Items.Count > 0 && !(tvi.Items.Count == 1 && tvi.Items[0] == null))
                {
                    if (SelectMatchingTreeNode(tvi.Items, normTarget)) found = true;
                }
            }
            return found;
        }

        private TreeViewItem MakeTreeGroup(string title, bool expanded)
        {
            return new TreeViewItem
            {
                Header = new TextBlock { Text = title, FontWeight = FontWeights.SemiBold, FontSize = 11.5, Foreground = _pal.SubText },
                IsExpanded = expanded
            };
        }

        private TreeViewItem MakeTreeLeaf(string title, ImageSource icon)
        {
            var sp = new StackPanel { Orientation = Orientation.Horizontal };
            if (icon != null) sp.Children.Add(new Image { Source = icon, Width = 15, Height = 15, Margin = new Thickness(0, 0, 6, 0) });
            sp.Children.Add(new TextBlock { Text = title, FontSize = 12, Foreground = _pal.Text, VerticalAlignment = VerticalAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis, MaxWidth = 148 });
            return new TreeViewItem { Header = sp };
        }

        private void AddTreeLink(TreeViewItem parent, string title, string path, ImageSource icon)
        {
            if (string.IsNullOrEmpty(path) || !Directory.Exists(path)) return;
            var item = MakeTreeLeaf(title, icon);
            item.Tag = path;
            item.Selected += (s, e) => { e.Handled = true; if (!_syncingTree) NavigateToDirectory(path); };
            parent.Items.Add(item);
        }

        private TreeViewItem MakeTreeFolderNode(string title, string fullPath, ImageSource icon)
        {
            var item = MakeTreeLeaf(title, icon);
            item.Tag = fullPath;
            item.Items.Add(null); // lazy expand placeholder
            item.Expanded += (s, e) =>
            {
                if (item.Items.Count == 1 && item.Items[0] == null)
                {
                    item.Items.Clear();
                    try
                    {
                        foreach (var dir in Directory.GetDirectories(fullPath).OrderBy(x => x, StringComparer.OrdinalIgnoreCase).Take(60))
                        {
                            var info = new DirectoryInfo(dir);
                            if (!AppSettings.ShowHidden && (info.Attributes & (FileAttributes.Hidden | FileAttributes.System)) != 0) continue;
                            item.Items.Add(MakeTreeFolderNode(info.Name, info.FullName, ShellIcons.GetFolderIcon()));
                        }
                    }
                    catch { }
                }
            };
            item.Selected += (s, e) => { e.Handled = true; if (!_syncingTree) NavigateToDirectory(fullPath); };
            return item;
        }

        // ==================== REFRESH FILE / ARCHIVE LISTS ====================
        private void RefreshPrimaryView()
        {
            if (_list1 == null) return;
            string filter = _filterBox != null ? _filterBox.Text.Trim() : "";

            if (_openArchive != null)
            {
                Title = Path.GetFileName(_openArchive.ArchivePath) + " — Asym";
                _addrBox.Text = _openArchive.ArchivePath + (string.IsNullOrEmpty(_archiveSubDir) ? "" : ("\\" + _archiveSubDir.Replace('/', '\\')));
                _archiveBanner.Visibility = Visibility.Visible;
                string ratioStr = _openArchive.RawBytes > 0
                    ? string.Format("{0} → {1} ({2:0.0}% tasarruf)", ArchiveBackend.FormatBytes(_openArchive.RawBytes), ArchiveBackend.FormatBytes(_openArchive.ArchiveBytes), Math.Max(0, (1.0 - (double)_openArchive.ArchiveBytes / _openArchive.RawBytes) * 100.0))
                    : ArchiveBackend.FormatBytes(_openArchive.ArchiveBytes);
                _archiveBannerTxt.Text = string.Format("{0}  ·  {1}{2}  ·  {3}  ·  {4} öğe",
                    Path.GetFileName(_openArchive.ArchivePath),
                    _openArchive.Format,
                    _openArchive.IsEncrypted ? " (AES-256 Şifreli)" : "",
                    ratioStr,
                    _openArchive.Entries.Count);

                var rows = BuildArchiveRows(_openArchive, _archiveSubDir, filter);
                _list1.ItemsSource = SortRows(rows);
            }
            else
            {
                Title = "Asym — " + _curDir;
                _addrBox.Text = _curDir;
                _archiveBanner.Visibility = Visibility.Collapsed;
                var rows = BuildFsRows(_curDir, filter);
                _list1.ItemsSource = SortRows(rows);
            }
            UpdateStatusCounts();
            SyncNavTreeSelection();
        }

        private void RefreshSecondaryView()
        {
            if (_list2 == null || _addrBox2 == null) return;
            _addrBox2.Text = _curDir2;
            _list2.ItemsSource = SortRows(BuildFsRows(_curDir2, ""));
        }

        private List<BrowserItem> BuildFsRows(string dir, string filter)
        {
            var rows = new List<BrowserItem>();
            if (!Directory.Exists(dir)) return rows;

            var parent = Directory.GetParent(dir);
            if (parent != null && string.IsNullOrEmpty(filter))
            {
                rows.Add(new BrowserItem
                {
                    Icon = ShellIcons.GetUpIcon(),
                    Name = "..",
                    SizeText = "",
                    RawSize = -2,
                    TypeLabel = L.T("parent_dir"),
                    DateText = "",
                    FullPath = parent.FullName,
                    IsDir = true,
                    IsParent = true
                });
            }

            try
            {
                foreach (var d in Directory.GetDirectories(dir))
                {
                    var di = new DirectoryInfo(d);
                    if (!AppSettings.ShowHidden && (di.Attributes & (FileAttributes.Hidden | FileAttributes.System)) != 0) continue;
                    if (!string.IsNullOrEmpty(filter) && di.Name.IndexOf(filter, StringComparison.OrdinalIgnoreCase) < 0) continue;
                    rows.Add(new BrowserItem
                    {
                        Icon = ShellIcons.GetFolderIcon(),
                        Name = di.Name,
                        SizeText = "",
                        RawSize = -1,
                        TypeLabel = L.T("folder_type"),
                        DateText = di.LastWriteTime.ToString("dd.MM.yyyy HH:mm"),
                        Modified = di.LastWriteTime,
                        FullPath = di.FullName,
                        IsDir = true
                    });
                }
                foreach (var f in Directory.GetFiles(dir))
                {
                    var fi = new FileInfo(f);
                    if (!AppSettings.ShowHidden && (fi.Attributes & (FileAttributes.Hidden | FileAttributes.System)) != 0) continue;
                    if (!string.IsNullOrEmpty(filter) && fi.Name.IndexOf(filter, StringComparison.OrdinalIgnoreCase) < 0) continue;
                    bool isArc = ArchiveBackend.IsSupportedArchive(fi.FullName);
                    string ext = fi.Extension.TrimStart('.').ToUpperInvariant();
                    string tLbl = isArc ? (ArchiveBackend.DetectFormat(fi.FullName) + " " + L.T("archive_type")) : (string.IsNullOrEmpty(ext) ? L.T("file_type") : (ext + " " + L.T("file_type")));
                    rows.Add(new BrowserItem
                    {
                        Icon = ShellIcons.GetFileIcon(fi.FullName),
                        Name = fi.Name,
                        SizeText = ArchiveBackend.FormatBytes(fi.Length),
                        RawSize = fi.Length,
                        TypeLabel = tLbl,
                        DateText = fi.LastWriteTime.ToString("dd.MM.yyyy HH:mm"),
                        Modified = fi.LastWriteTime,
                        FullPath = fi.FullName,
                        IsDir = false,
                        IsArchive = isArc
                    });
                }
            }
            catch { }
            return rows;
        }

        private List<BrowserItem> BuildArchiveRows(ArchiveListing arc, string subDir, string filter)
        {
            var rows = new List<BrowserItem>();
            if (string.IsNullOrEmpty(filter))
            {
                rows.Add(new BrowserItem
                {
                    Icon = ShellIcons.GetUpIcon(),
                    Name = "..",
                    SizeText = "",
                    RawSize = -2,
                    TypeLabel = string.IsNullOrEmpty(subDir) ? "Klasöre Dön" : L.T("parent_dir"),
                    DateText = "",
                    FullPath = "",
                    IsDir = true,
                    IsParent = true
                });
            }

            if (!string.IsNullOrEmpty(filter))
            {
                foreach (var e in arc.Entries)
                {
                    if (e.FullPath.IndexOf(filter, StringComparison.OrdinalIgnoreCase) < 0) continue;
                    rows.Add(new BrowserItem
                    {
                        Icon = e.IsDir ? ShellIcons.GetFolderIcon() : ShellIcons.GetFileIcon(e.Name),
                        Name = e.Name,
                        SizeText = e.IsDir ? "" : ArchiveBackend.FormatBytes(e.Size),
                        RawSize = e.IsDir ? -1 : e.Size,
                        TypeLabel = e.IsDir ? L.T("folder_type") : e.TypeLabel,
                        DateText = e.Modified.HasValue ? e.Modified.Value.ToString("dd.MM.yyyy HH:mm") : "",
                        Modified = e.Modified ?? DateTime.MinValue,
                        FullPath = e.FullPath,
                        IsDir = e.IsDir
                    });
                }
                return rows;
            }

            string prefix = string.IsNullOrEmpty(subDir) ? "" : (subDir + "/");
            var dirMap = new Dictionary<string, BrowserItem>(StringComparer.OrdinalIgnoreCase);
            foreach (var e in arc.Entries)
            {
                string clean = e.FullPath.TrimStart('/');
                if (!clean.StartsWith(prefix, StringComparison.OrdinalIgnoreCase)) continue;
                string rest = clean.Substring(prefix.Length);
                if (string.IsNullOrEmpty(rest)) continue;
                int slash = rest.IndexOf('/');
                if (slash >= 0)
                {
                    string dName = rest.Substring(0, slash);
                    BrowserItem existingDir;
                    if (!dirMap.TryGetValue(dName, out existingDir))
                    {
                        existingDir = new BrowserItem
                        {
                            Icon = ShellIcons.GetFolderIcon(),
                            Name = dName,
                            SizeText = "",
                            RawSize = -1,
                            TypeLabel = L.T("folder_type"),
                            DateText = e.Modified.HasValue ? e.Modified.Value.ToString("dd.MM.yyyy HH:mm") : "",
                            Modified = e.Modified ?? DateTime.MinValue,
                            FullPath = prefix + dName + "/",
                            IsDir = true
                        };
                        dirMap[dName] = existingDir;
                        rows.Add(existingDir);
                    }
                    else if (e.Modified.HasValue && e.Modified.Value > existingDir.Modified)
                    {
                        existingDir.Modified = e.Modified.Value;
                        existingDir.DateText = e.Modified.Value.ToString("dd.MM.yyyy HH:mm");
                    }
                }
                else if (!e.IsDir)
                {
                    rows.Add(new BrowserItem
                    {
                        Icon = ShellIcons.GetFileIcon(e.Name),
                        Name = e.Name,
                        SizeText = ArchiveBackend.FormatBytes(e.Size),
                        RawSize = e.Size,
                        TypeLabel = e.TypeLabel,
                        DateText = e.Modified.HasValue ? e.Modified.Value.ToString("dd.MM.yyyy HH:mm") : "",
                        Modified = e.Modified ?? DateTime.MinValue,
                        FullPath = e.FullPath,
                        IsDir = false
                    });
                }
            }
            return rows;
        }

        private List<BrowserItem> SortRows(List<BrowserItem> rows)
        {
            var parent = rows.Where(r => r.IsParent).ToList();
            var rest = rows.Where(r => !r.IsParent);
            IEnumerable<BrowserItem> ordered;
            switch (_sortCol)
            {
                case "Size":
                    ordered = _sortAsc ? rest.OrderByDescending(r => r.IsDir).ThenBy(r => r.RawSize) : rest.OrderByDescending(r => r.IsDir).ThenByDescending(r => r.RawSize);
                    break;
                case "Type":
                    ordered = _sortAsc ? rest.OrderByDescending(r => r.IsDir).ThenBy(r => r.TypeLabel) : rest.OrderByDescending(r => r.IsDir).ThenByDescending(r => r.TypeLabel);
                    break;
                case "Date":
                    ordered = _sortAsc ? rest.OrderByDescending(r => r.IsDir).ThenBy(r => r.Modified) : rest.OrderByDescending(r => r.IsDir).ThenByDescending(r => r.Modified);
                    break;
                default:
                    ordered = _sortAsc ? rest.OrderByDescending(r => r.IsDir).ThenBy(r => r.Name, StringComparer.OrdinalIgnoreCase) : rest.OrderByDescending(r => r.IsDir).ThenByDescending(r => r.Name, StringComparer.OrdinalIgnoreCase);
                    break;
            }
            parent.AddRange(ordered);
            return parent;
        }

        // ==================== 4. COMPACT NATIVE STATUS BAR ====================
        private UIElement BuildStatusBar()
        {
            var bar = new Border
            {
                Background = _pal.MenuBg,
                BorderBrush = _pal.Border,
                BorderThickness = new Thickness(0, 1, 0, 0),
                Padding = new Thickness(10, 5, 10, 5)
            };
            var dock = new DockPanel();

            _cancelBtn = UiFactory.MakeButton(L.T("cancel"), _pal, false, 22, 10);
            _cancelBtn.Visibility = Visibility.Collapsed;
            _cancelBtn.Margin = new Thickness(8, 0, 0, 0);
            _cancelBtn.Click += (s, e) => { try { if (_cts != null) _cts.Cancel(); } catch { } };
            DockPanel.SetDock(_cancelBtn, Dock.Right);
            dock.Children.Add(_cancelBtn);

            _statusRight = new TextBlock
            {
                Text = "Asym v1.0.0  ·  " + (AppSettings.Lang == "en" ? "Context Menu: " + (ShellIntegration.IsInstalled() ? "On" : "Off") : "Sağ Tık: " + (ShellIntegration.IsInstalled() ? "Aktif" : "Kapalı")),
                FontSize = 11.5,
                Foreground = _pal.Muted,
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(12, 0, 0, 0)
            };
            DockPanel.SetDock(_statusRight, Dock.Right);
            dock.Children.Add(_statusRight);

            _progTrack = new Border
            {
                Width = 170,
                Height = 7,
                CornerRadius = new CornerRadius(3.5),
                Background = _pal.Border,
                VerticalAlignment = VerticalAlignment.Center,
                Visibility = Visibility.Collapsed,
                Margin = new Thickness(12, 0, 0, 0)
            };
            _progFill = new Border { Width = 0, Height = 7, CornerRadius = new CornerRadius(3.5), Background = _pal.Accent, HorizontalAlignment = HorizontalAlignment.Left };
            _progTrack.Child = _progFill;
            DockPanel.SetDock(_progTrack, Dock.Right);
            dock.Children.Add(_progTrack);

            _statusLeft = new TextBlock { Text = L.T("ready"), FontSize = 11.5, Foreground = _pal.SubText, VerticalAlignment = VerticalAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis };
            dock.Children.Add(_statusLeft);

            bar.Child = dock;
            return bar;
        }

        private void UpdateStatusCounts()
        {
            if (_list1 == null || _statusLeft == null || _busy) return;
            var all = (_list1.ItemsSource as IEnumerable<BrowserItem> ?? Enumerable.Empty<BrowserItem>()).Where(x => !x.IsParent).ToList();
            var sel = _list1.SelectedItems.Cast<BrowserItem>().Where(x => !x.IsParent).ToList();
            long totB = all.Where(x => !x.IsDir && x.RawSize > 0).Sum(x => x.RawSize);
            long selB = sel.Where(x => !x.IsDir && x.RawSize > 0).Sum(x => x.RawSize);
            bool isEn = AppSettings.Lang == "en";
            if (sel.Count > 0)
                _statusLeft.Text = isEn
                    ? string.Format("Selected: {0} items ({1})   |   Total: {2} items ({3})", sel.Count, ArchiveBackend.FormatBytes(selB), all.Count, ArchiveBackend.FormatBytes(totB))
                    : string.Format("Seçili: {0} öğe ({1})   |   Toplam: {2} öğe ({3})", sel.Count, ArchiveBackend.FormatBytes(selB), all.Count, ArchiveBackend.FormatBytes(totB));
            else
                _statusLeft.Text = isEn
                    ? string.Format("Total: {0} items ({1})", all.Count, ArchiveBackend.FormatBytes(totB))
                    : string.Format("Toplam: {0} öğe ({1})", all.Count, ArchiveBackend.FormatBytes(totB));
        }

        private void SetProgress(string msg, double? pct, string rightInfo = null)
        {
            Dispatcher.Invoke(() =>
            {
                _statusLeft.Text = msg;
                if (pct.HasValue)
                {
                    _progTrack.Visibility = Visibility.Visible;
                    _progFill.Width = Math.Max(4, Math.Min(170, 170.0 * pct.Value / 100.0));
                }
                else _progTrack.Visibility = Visibility.Collapsed;
                if (rightInfo != null) _statusRight.Text = rightInfo;
            });
        }

        private async Task RunWorkAsync(string msg, Func<Action<ProgressInfo>, CancellationToken, Task> work)
        {
            if (_busy) return;
            _busy = true;
            _cts = new CancellationTokenSource();
            _cancelBtn.Visibility = Visibility.Visible;
            SetProgress(msg, 3, "");
            try
            {
                Action<ProgressInfo> onProg = p =>
                {
                    string label = !string.IsNullOrEmpty(p.CurrentFile) ? (msg + "  —  " + p.CurrentFile) : msg;
                    string info = p.SpeedMBps > 0.1
                        ? string.Format("{0:0}%  ·  {1:0.0} MB/sn  ·  {2:0.0}s", p.Percent, p.SpeedMBps, p.ElapsedSec)
                        : string.Format("{0:0}%  ·  {1:0.0}s", p.Percent, p.ElapsedSec);
                    SetProgress(label, p.Percent, info);
                };
                await work(onProg, _cts.Token);
            }
            catch (OperationCanceledException) { SetProgress(L.T("cancel"), null); }
            catch (Exception ex)
            {
                SetProgress("Hata: " + ex.Message, null);
                MessageBox.Show(this, ex.Message, "Asym", MessageBoxButton.OK, MessageBoxImage.Error);
            }
            finally
            {
                _busy = false;
                _cancelBtn.Visibility = Visibility.Collapsed;
                _progTrack.Visibility = Visibility.Collapsed;
                _statusRight.Text = "Asym v1.0.0  ·  " + (AppSettings.Lang == "en" ? "Context Menu: " + (ShellIntegration.IsInstalled() ? "On" : "Off") : "Sağ Tık: " + (ShellIntegration.IsInstalled() ? "Aktif" : "Kapalı"));
                if (_cts != null) { _cts.Dispose(); _cts = null; }
                UpdateStatusCounts();
            }
        }

        // ==================== NAVIGATION ACTIONS ====================
        private void RecordAddressHistory(string path)
        {
            if (string.IsNullOrWhiteSpace(path)) return;
            _addrHistory.RemoveAll(x => string.Equals(x, path, StringComparison.OrdinalIgnoreCase));
            _addrHistory.Insert(0, path);
            if (_addrHistory.Count > 18) _addrHistory.RemoveRange(18, _addrHistory.Count - 18);
        }

        private void ShowAddressHistoryMenu(UIElement anchor)
        {
            var cm = new ContextMenu { Style = _ctxMenuStyle, PlacementTarget = anchor, Placement = PlacementMode.Bottom };
            var items = new List<string>(_addrHistory);
            foreach (var rec in AppSettings.Recent)
                if (!items.Any(x => string.Equals(x, rec, StringComparison.OrdinalIgnoreCase)) && File.Exists(rec))
                    items.Add(rec);
            foreach (var def in new[] {
                Environment.GetFolderPath(Environment.SpecialFolder.Desktop),
                Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "Downloads"),
                Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments) })
                if (!string.IsNullOrEmpty(def) && Directory.Exists(def) && !items.Any(x => string.Equals(x, def, StringComparison.OrdinalIgnoreCase)))
                    items.Add(def);

            foreach (var path in items.Take(16))
            {
                string captured = path;
                bool isArc = File.Exists(captured) && ArchiveBackend.IsSupportedArchive(captured);
                string lbl = (isArc ? "📦 " : "📁 ") + captured;
                cm.Items.Add(MakeMi(lbl, async () =>
                {
                    if (Directory.Exists(captured)) NavigateToDirectory(captured);
                    else if (File.Exists(captured) && ArchiveBackend.IsSupportedArchive(captured)) await OpenArchiveAsync(captured);
                }));
            }
            if (cm.Items.Count > 0) cm.IsOpen = true;
        }

        public void NavigateToDirectory(string dir)
        {
            if (!Directory.Exists(dir)) return;
            if (_openArchive == null && !string.Equals(_curDir, dir, StringComparison.OrdinalIgnoreCase))
                _backStack.Push(_curDir);
            _fwdStack.Clear();
            _openArchive = null;
            _openArchiveMeta = null;
            _openArchivePassword = null;
            _archiveSubDir = "";
            if (_commentPanel != null) _commentPanel.Visibility = Visibility.Collapsed;
            _curDir = dir;
            RecordAddressHistory(dir);
            if (_filterBox != null) _filterBox.Text = "";
            RefreshPrimaryView();
        }

        private void CloseArchive()
        {
            _openArchive = null;
            _openArchiveMeta = null;
            _openArchivePassword = null;
            _archiveSubDir = "";
            if (_commentPanel != null) _commentPanel.Visibility = Visibility.Collapsed;
            RefreshPrimaryView();
        }

        private void GoBack()
        {
            if (_openArchive != null) { CloseArchive(); return; }
            if (_backStack.Count == 0) return;
            _fwdStack.Push(_curDir);
            _curDir = _backStack.Pop();
            RefreshPrimaryView();
        }

        private void GoForward()
        {
            if (_fwdStack.Count == 0) return;
            _backStack.Push(_curDir);
            _curDir = _fwdStack.Pop();
            RefreshPrimaryView();
        }

        private void GoUp()
        {
            if (_openArchive != null)
            {
                if (string.IsNullOrEmpty(_archiveSubDir)) { CloseArchive(); return; }
                int idx = _archiveSubDir.LastIndexOf('/');
                _archiveSubDir = idx > 0 ? _archiveSubDir.Substring(0, idx) : "";
                RefreshPrimaryView();
                return;
            }
            var par = Directory.GetParent(_curDir);
            if (par != null) NavigateToDirectory(par.FullName);
        }

        // ==================== CORE WINRAR COMMANDS ====================
        private List<BrowserItem> SelectedRealItems()
        {
            if (_list1 == null) return new List<BrowserItem>();
            return _list1.SelectedItems.Cast<BrowserItem>().Where(x => !x.IsParent).ToList();
        }

        private string SelectedArchivePath()
        {
            if (_openArchive != null) return _openArchive.ArchivePath;
            var sel = SelectedRealItems().FirstOrDefault(x => x.IsArchive);
            return sel != null ? sel.FullPath : null;
        }

        public async Task OpenArchiveAsync(string path)
        {
            if (!File.Exists(path)) return;
            string pw = null;
            while (true)
            {
                try
                {
                    ArchiveListing listing = null;
                    await RunWorkAsync("Açılıyor: " + Path.GetFileName(path), async (prog, ct) =>
                    {
                        listing = await ArchiveBackend.ListArchiveAsync(path, pw, ct);
                    });
                    if (listing == null) return;
                    if (listing.IsEncrypted && listing.Entries.Count == 0 && pw == null)
                    {
                        var pd = new PasswordDialog(_pal, path, false) { Owner = this };
                        if (pd.ShowDialog() != true) return;
                        pw = pd.Password;
                        continue;
                    }
                    _openArchive = listing;
                    _openArchiveMeta = await ArchiveBackend.GetArchiveMetaAsync(path, CancellationToken.None);
                    _openArchivePassword = pw;
                    _archiveSubDir = DetectSingleRootFolder(listing);
                    string parentDir = Path.GetDirectoryName(path);
                    if (!string.IsNullOrEmpty(parentDir) && Directory.Exists(parentDir)) _curDir = parentDir;
                    AppSettings.AddRecent(path);
                    PopulateNavTree();
                    RefreshPrimaryView();
                    UpdateCommentPanel();
                    return;
                }
                catch (UnauthorizedAccessException uex)
                {
                    var pd = new PasswordDialog(_pal, path, uex.Message == "WRONG_PASSWORD") { Owner = this };
                    if (pd.ShowDialog() != true) return;
                    pw = pd.Password;
                }
            }
        }

        private string DetectSingleRootFolder(ArchiveListing listing)
        {
            if (listing == null || listing.Entries.Count == 0) return "";
            string firstDir = null;
            foreach (var e in listing.Entries)
            {
                string clean = e.FullPath.TrimStart('/');
                int slash = clean.IndexOf('/');
                if (slash <= 0) return "";
                string top = clean.Substring(0, slash);
                if (firstDir == null) firstDir = top;
                else if (!string.Equals(firstDir, top, StringComparison.OrdinalIgnoreCase)) return "";
            }
            return firstDir ?? "";
        }

        private async Task PickAndOpenArchiveAsync()
        {
            var ofd = new Microsoft.Win32.OpenFileDialog { Filter = "All Archives (*.ayz;*.asyc;*.001;*.zip;*.tar;*.tar.gz;*.tgz;*.gz;*.7z;*.rar;*.xz;*.bz2;*.cab;*.iso)|*.ayz;*.asyc;*.001;*.zip;*.tar;*.tar.gz;*.tgz;*.gz;*.7z;*.rar;*.xz;*.bz2;*.cab;*.iso|All|*.*" };
            if (ofd.ShowDialog(this) == true) await OpenArchiveAsync(ofd.FileName);
        }

        private static readonly HashSet<string> DependentRunExts = new HashSet<string>(StringComparer.OrdinalIgnoreCase)
        {
            ".exe", ".msi", ".bat", ".cmd", ".com", ".ps1", ".vbs", ".wsf", ".html", ".htm", ".jar", ".py"
        };

        private static void CleanupOldTempPreviewDirs()
        {
            Task.Run(() =>
            {
                foreach (var sub in new[] { "asym-view", "asym-run", "asym-drag" })
                {
                    try
                    {
                        string root = Path.Combine(Path.GetTempPath(), sub);
                        if (!Directory.Exists(root)) continue;
                        foreach (var d in Directory.GetDirectories(root))
                        {
                            try
                            {
                                if ((DateTime.UtcNow - Directory.GetLastWriteTimeUtc(d)).TotalHours > 12)
                                    Directory.Delete(d, true);
                            }
                            catch { }
                        }
                    }
                    catch { }
                }
            });
        }

        private async Task CmdOpenOrViewAsync()
        {
            var it = _list1.SelectedItem as BrowserItem;
            if (it == null) return;
            if (it.IsParent) { GoUp(); return; }

            if (_openArchive != null)
            {
                if (it.IsDir)
                {
                    _archiveSubDir = it.FullPath.TrimEnd('/');
                    if (_filterBox != null) _filterBox.Text = "";
                    RefreshPrimaryView();
                    return;
                }
                string ext = Path.GetExtension(it.Name ?? "");
                if (DependentRunExts.Contains(ext))
                {
                    // WinRAR-style smart launch: extract full archive to temp so sibling DLLs,
                    // configs, and resource folders are all available beside the .exe!
                    string stageRoot = Path.Combine(Path.GetTempPath(), "asym-run", Guid.NewGuid().ToString("N").Substring(0, 10));
                    string relClean = it.FullPath.TrimStart('/').Replace('/', Path.DirectorySeparatorChar);
                    await RunWorkAsync((AppSettings.Lang == "en" ? "Preparing executable & resources: " : "Çalıştırmak için arşiv geçici hazırlanıyor: ") + it.Name, async (prog, ct) =>
                    {
                        await ArchiveBackend.UnpackArchiveAsync(_openArchive.ArchivePath, stageRoot, _openArchivePassword, 0, prog, ct);
                        string targetExe = Path.Combine(stageRoot, relClean);
                        if (!File.Exists(targetExe))
                        {
                            var found = Directory.GetFiles(stageRoot, it.Name, SearchOption.AllDirectories).FirstOrDefault();
                            if (!string.IsNullOrEmpty(found)) targetExe = found;
                        }
                        if (!File.Exists(targetExe)) throw new FileNotFoundException(it.Name);
                        Process.Start(new ProcessStartInfo(targetExe)
                        {
                            UseShellExecute = true,
                            WorkingDirectory = Path.GetDirectoryName(targetExe) ?? stageRoot
                        });
                    });
                    return;
                }
                await RunWorkAsync("Önizleme açılıyor: " + it.Name, async (prog, ct) =>
                {
                    string tmpF = Path.Combine(Path.GetTempPath(), "asym-view", Guid.NewGuid().ToString("N").Substring(0, 8), it.Name);
                    await ArchiveBackend.ExtractSingleFileAsync(_openArchive.ArchivePath, it.FullPath, tmpF, _openArchivePassword, ct);
                    Process.Start(new ProcessStartInfo(tmpF) { UseShellExecute = true });
                });
                return;
            }

            if (it.IsDir) { NavigateToDirectory(it.FullPath); return; }
            if (it.IsArchive) { await OpenArchiveAsync(it.FullPath); return; }
            try { Process.Start(new ProcessStartInfo(it.FullPath) { UseShellExecute = true }); } catch (Exception ex) { MessageBox.Show(this, ex.Message, "Asym"); }
        }

        public async void CmdAddArchive()
        {
            if (_openArchive != null && ArchiveBackend.CanEditArchive(_openArchive.ArchivePath))
            {
                await CmdAddFilesToOpenArchiveAsync();
                return;
            }
            var sources = _openArchive == null ? SelectedRealItems().Select(x => x.FullPath).ToList() : new List<string>();
            ShowCreateDialog(sources);
        }

        public async void ShowCreateDialog(List<string> initialSources)
        {
            var dlg = new CreateArchiveDialog(_pal, initialSources, _curDir) { Owner = this };
            if (dlg.ShowDialog() != true || dlg.Result == null) return;
            var req = dlg.Result;
            if (File.Exists(req.OutputPath))
            {
                string uniqueFull = ArchiveBackend.MakeUniquePath(req.OutputPath, false);
                var cd = new FileConflictDialog(_pal, Path.GetFileName(req.OutputPath), Path.GetFileName(uniqueFull), false) { Owner = this };
                cd.ShowDialog();
                if (cd.Choice == ConflictAction.Cancel || cd.Choice == ConflictAction.Skip) return;
                if (cd.Choice == ConflictAction.Rename) req.OutputPath = uniqueFull;
            }

            bool succeeded = false;
            await RunWorkAsync("Sıkıştırılıyor: " + Path.GetFileName(req.OutputPath), async (prog, ct) =>
            {
                string finalArc = req.OutputPath;
                double sec;
                if (req.CreateSfx && req.Format == "AYZ")
                {
                    string tmpAyz = Path.Combine(Path.GetTempPath(), "asym-sfx-src-" + Guid.NewGuid().ToString("N") + ".ayz");
                    try
                    {
                        sec = await ArchiveBackend.PackArchiveAsync(tmpAyz, req.Sources, "AYZ", req.Preset, req.Password, req.Threads, 0, prog, ct, req.RecoveryPct);
                        if (req.VerifyAfter) await ArchiveBackend.TestArchiveAsync(tmpAyz, req.Password, req.Threads, prog, ct);
                        SetProgress("Kendini açan .exe oluşturuluyor...", 96, "");
                        await Task.Run(() => ArchiveBackend.BuildSfxExecutable(req.OutputPath, tmpAyz, !string.IsNullOrEmpty(req.Password)), ct);
                    }
                    finally { try { if (File.Exists(tmpAyz)) File.Delete(tmpAyz); } catch { } }
                }
                else
                {
                    sec = await ArchiveBackend.PackArchiveAsync(req.OutputPath, req.Sources, req.Format, req.Preset, req.Password, req.Threads, 0, prog, ct, req.RecoveryPct);
                    if (req.SplitBytes > 0)
                    {
                        var parts = ArchiveBackend.SplitFileIntoVolumes(req.OutputPath, req.SplitBytes);
                        if (parts.Count > 0) finalArc = parts[0];
                    }
                    if (req.VerifyAfter)
                    {
                        await ArchiveBackend.TestArchiveAsync(finalArc, req.Password, req.Threads, prog, ct);
                    }
                }
                if (req.DeleteSourcesAfter)
                {
                    ArchiveBackend.SendToRecycleBin(req.Sources);
                }
                AppSettings.AddRecent(finalArc);
                long sz = File.Exists(finalArc) ? new FileInfo(finalArc).Length : 0;
                SetProgress(string.Format("{0} ({1} · {2:0.00} sn)", L.T("pack_ok"), ArchiveBackend.FormatBytes(sz), sec), null);
                succeeded = true;
            });
            PopulateNavTree();
            RefreshPrimaryView();
            if (succeeded && req.ShutdownAfter) ShutdownCountdownDialog.TriggerWithCountdown(_pal, this);
        }

        private async Task CmdExtractToAsync()
        {
            string arc = SelectedArchivePath();
            if (arc == null) { await PickAndOpenArchiveAsync(); return; }
            string defDir = AppSettings.DualPane && Directory.Exists(_curDir2) ? _curDir2 : (Path.GetDirectoryName(arc) ?? _curDir);
            var dlg = new ExtractDialog(_pal, arc, defDir) { Owner = this };
            if (dlg.ShowDialog() != true || dlg.Result == null) return;
            await ExtractArchiveWithOptionsAsync(arc, dlg.Result);
        }

        private async Task CmdExtractHereAsync()
        {
            string arc = SelectedArchivePath();
            if (arc == null) return;
            await ExtractArchiveWithOptionsAsync(arc, new ExtractRequest { DestFolder = Path.GetDirectoryName(arc) ?? _curDir, IntoSubfolder = false, OpenFolderAfter = false });
        }

        private async Task CmdExtractHereDirectAsync(string arc, bool intoSubfolder)
        {
            if (string.IsNullOrEmpty(arc) || !File.Exists(arc)) return;
            await ExtractArchiveWithOptionsAsync(arc, new ExtractRequest { DestFolder = Path.GetDirectoryName(arc) ?? _curDir, IntoSubfolder = intoSubfolder, OpenFolderAfter = false });
        }

        private async Task CmdExtractSelectedAsync(bool here)
        {
            if (_openArchive == null) return;
            var sel = SelectedRealItems();
            if (sel.Count == 0) { await CmdExtractToAsync(); return; }

            string destDir = Path.GetDirectoryName(_openArchive.ArchivePath) ?? _curDir;
            if (!here)
            {
                var fbd = new System.Windows.Forms.FolderBrowserDialog
                {
                    Description = "Seçili öğelerin çıkartılacağı hedef klasörü seçin",
                    SelectedPath = AppSettings.DualPane && Directory.Exists(_curDir2) ? _curDir2 : destDir
                };
                if (fbd.ShowDialog() != System.Windows.Forms.DialogResult.OK) return;
                destDir = fbd.SelectedPath;
            }

            var memberPaths = sel.Select(x => x.FullPath).ToList();
            await RunWorkAsync(string.Format("Seçili {0} öğe çıkartılıyor...", sel.Count), async (prog, ct) =>
            {
                var sw = Stopwatch.StartNew();
                string stageDir = CreateSameDriveStageDir(destDir);
                try
                {
                    await ArchiveBackend.ExtractSelectedEntriesAsync(_openArchive.ArchivePath, memberPaths, _archiveSubDir, stageDir, _openArchivePassword, prog, ct);
                    MergeStagedExtractWithConflicts(stageDir, destDir);
                }
                finally
                {
                    try { if (Directory.Exists(stageDir)) Directory.Delete(stageDir, true); } catch { }
                }
                SetProgress(string.Format("{0} öğe çıkartıldı ({1:0.00} sn)", sel.Count, sw.Elapsed.TotalSeconds), null);
            });
            if (AppSettings.DualPane) RefreshSecondaryView();
        }

        private async Task CmdAddFilesToOpenArchiveAsync()
        {
            if (_openArchive == null || !ArchiveBackend.CanEditArchive(_openArchive.ArchivePath)) return;
            var ofd = new Microsoft.Win32.OpenFileDialog { Multiselect = true, Title = "Arşive eklenecek dosyaları seçin" };
            if (ofd.ShowDialog(this) != true || ofd.FileNames.Length == 0) return;
            await AddPathsToOpenArchiveAsync(ofd.FileNames.ToList());
        }

        private async Task CmdAddFolderToOpenArchiveAsync()
        {
            if (_openArchive == null || !ArchiveBackend.CanEditArchive(_openArchive.ArchivePath)) return;
            var fbd = new System.Windows.Forms.FolderBrowserDialog { Description = "Arşive eklenecek klasörü seçin" };
            if (fbd.ShowDialog() != System.Windows.Forms.DialogResult.OK) return;
            await AddPathsToOpenArchiveAsync(new List<string> { fbd.SelectedPath });
        }

        private async Task AddPathsToOpenArchiveAsync(List<string> paths)
        {
            if (_openArchive == null || paths == null || paths.Count == 0) return;
            string arcPath = _openArchive.ArchivePath;
            string pw = _openArchivePassword;
            string sub = _archiveSubDir;

            // Collect existing entry names at current archive subfolder for conflict detection
            string prefix = string.IsNullOrEmpty(sub) ? "" : (sub.Trim('/') + "/");
            var existingNames = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (var e in _openArchive.Entries)
            {
                string clean = e.FullPath.TrimStart('/');
                if (!clean.StartsWith(prefix, StringComparison.OrdinalIgnoreCase)) continue;
                string rest = clean.Substring(prefix.Length);
                if (string.IsNullOrEmpty(rest)) continue;
                int slash = rest.IndexOf('/');
                string top = slash >= 0 ? rest.Substring(0, slash) : rest;
                if (!string.IsNullOrEmpty(top)) existingNames.Add(top.ToLowerInvariant());
            }

            // Detect conflicts upfront and ask user cleanly (Rename (1)/(2)..., Replace, or Skip/Cancel)
            var renameMap = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            var conflicts = paths.Where(p => existingNames.Contains(Path.GetFileName(p.TrimEnd('\\', '/')).ToLowerInvariant())).ToList();
            ConflictAction? applyAll = null;
            int activeCount = 0;

            foreach (var src in paths)
            {
                bool isDir = Directory.Exists(src);
                string baseName = Path.GetFileName(src.TrimEnd('\\', '/'));
                if (!existingNames.Contains(baseName.ToLowerInvariant()))
                {
                    existingNames.Add(baseName.ToLowerInvariant());
                    activeCount++;
                    continue;
                }

                string suggested = ArchiveBackend.GenerateNumberedName(baseName, existingNames, isDir);
                ConflictAction act;
                if (applyAll.HasValue)
                {
                    act = applyAll.Value;
                }
                else
                {
                    var cd = new FileConflictDialog(_pal, baseName, suggested, conflicts.Count > 1) { Owner = this };
                    cd.ShowDialog();
                    act = cd.Choice;
                    if (cd.ApplyToAll && (act == ConflictAction.Rename || act == ConflictAction.Replace || act == ConflictAction.Skip))
                        applyAll = act;
                }

                if (act == ConflictAction.Cancel)
                {
                    if (conflicts.Count == 1) return;
                    renameMap[src] = "";
                }
                else if (act == ConflictAction.Skip)
                {
                    renameMap[src] = "";
                }
                else if (act == ConflictAction.Rename)
                {
                    renameMap[src] = suggested;
                    existingNames.Add(suggested.ToLowerInvariant());
                    activeCount++;
                }
                else // Replace
                {
                    renameMap[src] = baseName;
                    activeCount++;
                }
            }

            if (activeCount == 0) return;

            await RunWorkAsync("Arşive ekleniyor: " + Path.GetFileName(arcPath), async (prog, ct) =>
            {
                await ArchiveBackend.AddEntriesToArchiveAsync(arcPath, paths, sub, pw, prog, ct, renameMap);
                _openArchive = await ArchiveBackend.ListArchiveAsync(arcPath, pw, ct);
                SetProgress(string.Format("{0} öğe arşive eklendi ve SHA-256 doğrulandı.", activeCount), null);
            });
            RefreshPrimaryView();
        }

        private async Task CmdDeleteSelectedFromArchiveAsync()
        {
            if (_openArchive == null || !ArchiveBackend.CanEditArchive(_openArchive.ArchivePath)) return;
            var sel = SelectedRealItems();
            if (sel.Count == 0) return;
            var r = MessageBox.Show(this,
                string.Format("Seçili {0} öğe '{1}' arşivinden kalıcı olarak silinsin mi?", sel.Count, Path.GetFileName(_openArchive.ArchivePath)),
                "Asym", MessageBoxButton.YesNo, MessageBoxImage.Warning);
            if (r != MessageBoxResult.Yes) return;

            string arcPath = _openArchive.ArchivePath;
            string pw = _openArchivePassword;
            var memberPaths = sel.Select(x => x.FullPath).ToList();
            await RunWorkAsync("Arşivden siliniyor...", async (prog, ct) =>
            {
                await ArchiveBackend.DeleteEntriesFromArchiveAsync(arcPath, memberPaths, pw, prog, ct);
                _openArchive = await ArchiveBackend.ListArchiveAsync(arcPath, pw, ct);
                SetProgress(string.Format("{0} öğe arşivden silindi ve güncellendi.", sel.Count), null);
            });
            RefreshPrimaryView();
        }

        private async Task QuickPackMultipleAsync(List<string> sources, string baseName)
        {
            if (sources == null || sources.Count == 0) return;
            string outArc = ArchiveBackend.MakeUniquePath(Path.Combine(_curDir, baseName + ".ayz"), false);
            await RunWorkAsync("Hızlı sıkıştırılıyor: " + Path.GetFileName(outArc), async (prog, ct) =>
            {
                double sec = await ArchiveBackend.PackArchiveAsync(outArc, sources, "AYZ", "balanced", "", 0, 0, prog, ct);
                SetProgress(string.Format("{0} ({1} · {2:0.00} sn)", L.T("pack_ok"), ArchiveBackend.FormatBytes(new FileInfo(outArc).Length), sec), null);
                AppSettings.AddRecent(outArc);
            });
            PopulateNavTree();
            RefreshPrimaryView();
        }

        private async Task ExtractArchiveWithOptionsAsync(string arc, ExtractRequest opt)
        {
            string pw = (_openArchive != null && _openArchive.ArchivePath == arc) ? _openArchivePassword : null;
            if (pw == null && (ArchiveBackend.DetectFormat(arc) == "AYZ" || ArchiveBackend.DetectFormat(arc) == "ASYC"))
            {
                var probe = await ArchiveBackend.ListArchiveAsync(arc, null, CancellationToken.None);
                if (probe.IsEncrypted)
                {
                    var pd = new PasswordDialog(_pal, arc, false) { Owner = this };
                    if (pd.ShowDialog() != true) return;
                    pw = pd.Password;
                }
            }
            string stem = Path.GetFileNameWithoutExtension(arc);
            if (stem.EndsWith(".ayz", StringComparison.OrdinalIgnoreCase) || stem.EndsWith(".asyc", StringComparison.OrdinalIgnoreCase)) stem = Path.GetFileNameWithoutExtension(stem);
            string target = opt.IntoSubfolder
                ? ArchiveBackend.MakeUniquePath(Path.Combine(opt.DestFolder, stem), true)
                : opt.DestFolder;

            bool succeeded = false;
            await RunWorkAsync("Çıkartılıyor: " + Path.GetFileName(arc), async (prog, ct) =>
            {
                bool checkConflicts = !opt.IntoSubfolder && Directory.Exists(target) && Directory.EnumerateFileSystemEntries(target).Any();
                double sec;
                if (checkConflicts)
                {
                    string stageDir = CreateSameDriveStageDir(target);
                    try
                    {
                        sec = await ArchiveBackend.UnpackArchiveAsync(arc, stageDir, pw, 0, prog, ct);
                        MergeStagedExtractWithConflicts(stageDir, target);
                    }
                    finally
                    {
                        try { if (Directory.Exists(stageDir)) Directory.Delete(stageDir, true); } catch { }
                    }
                }
                else
                {
                    sec = await ArchiveBackend.UnpackArchiveAsync(arc, target, pw, 0, prog, ct);
                }
                SetProgress(string.Format("{0} ({1:0.00} sn)", L.T("unpack_ok"), sec), null);
                if (opt.OpenFolderAfter) Process.Start(new ProcessStartInfo("explorer.exe", "\"" + target + "\"") { UseShellExecute = true });
                succeeded = true;
            });
            RefreshPrimaryView();
            if (AppSettings.DualPane) RefreshSecondaryView();
            if (succeeded && opt.ShutdownAfter) ShutdownCountdownDialog.TriggerWithCountdown(_pal, this);
        }

        private static string CreateSameDriveStageDir(string destDir)
        {
            try
            {
                Directory.CreateDirectory(destDir);
                string local = Path.Combine(destDir, ".asym-ext-" + Guid.NewGuid().ToString("N").Substring(0, 8));
                Directory.CreateDirectory(local);
                return local;
            }
            catch
            {
                string tmp = Path.Combine(Path.GetTempPath(), "asym-ext-" + Guid.NewGuid().ToString("N").Substring(0, 8));
                Directory.CreateDirectory(tmp);
                return tmp;
            }
        }

        private void MergeStagedExtractWithConflicts(string stageDir, string destDir)
        {
            if (!Directory.Exists(stageDir)) return;
            Directory.CreateDirectory(destDir);
            var stagedFiles = Directory.GetFiles(stageDir, "*", SearchOption.AllDirectories);
            int conflictCount = 0;
            foreach (var sf in stagedFiles)
            {
                string rel = sf.Substring(stageDir.Length).TrimStart('\\', '/');
                if (File.Exists(Path.Combine(destDir, rel))) conflictCount++;
            }

            // Ensure empty directories from archive are also created
            foreach (var sd in Directory.GetDirectories(stageDir, "*", SearchOption.AllDirectories))
            {
                string relD = sd.Substring(stageDir.Length).TrimStart('\\', '/');
                try { Directory.CreateDirectory(Path.Combine(destDir, relD)); } catch { }
            }

            ConflictAction? applyAll = null;
            foreach (var sf in stagedFiles)
            {
                string rel = sf.Substring(stageDir.Length).TrimStart('\\', '/');
                string dst = Path.Combine(destDir, rel);
                string dstPar = Path.GetDirectoryName(dst);
                if (!string.IsNullOrEmpty(dstPar)) Directory.CreateDirectory(dstPar);

                if (File.Exists(dst))
                {
                    string suggestedFull = ArchiveBackend.MakeUniquePath(dst, false);
                    ConflictAction act;
                    if (applyAll.HasValue)
                    {
                        act = applyAll.Value;
                    }
                    else
                    {
                        ConflictAction picked = ConflictAction.Skip;
                        bool all = false;
                        Dispatcher.Invoke(() =>
                        {
                            var cd = new FileConflictDialog(_pal, Path.GetFileName(dst), Path.GetFileName(suggestedFull), conflictCount > 1) { Owner = this };
                            cd.ShowDialog();
                            picked = cd.Choice;
                            all = cd.ApplyToAll;
                        });
                        act = picked;
                        if (all && (act == ConflictAction.Rename || act == ConflictAction.Replace || act == ConflictAction.Skip))
                            applyAll = act;
                    }

                    if (act == ConflictAction.Cancel) break;
                    if (act == ConflictAction.Skip) continue;
                    if (act == ConflictAction.Rename) dst = suggestedFull;
                    else if (act == ConflictAction.Replace)
                    {
                        try { File.Delete(dst); } catch { }
                    }
                }

                try { File.Move(sf, dst); }
                catch
                {
                    File.Copy(sf, dst, true);
                    try { File.Delete(sf); } catch { }
                }
            }
        }

        private void CmdProperties()
        {
            var sel = SelectedRealItems();
            var dlg = new PropertiesDialog(_pal, sel, _curDir, _openArchive) { Owner = this };
            dlg.ShowDialog();
        }

        private async Task CmdQuickPreviewAsync()
        {
            if (_busy) return;
            var sel = SelectedRealItems();
            if (sel.Count != 1 || sel[0].IsDir) return;
            var item = sel[0];

            if (_openArchive != null)
            {
                string tmpDir = Path.Combine(Path.GetTempPath(), "asym-prev-" + Guid.NewGuid().ToString("N").Substring(0, 8));
                string extractedPath = null;
                await RunWorkAsync((AppSettings.Lang == "en" ? "Previewing: " : "Önizleniyor: ") + item.Name, async (prog, ct) =>
                {
                    var paths = await ArchiveBackend.ExtractSelectedEntriesAsync(
                        _openArchive.ArchivePath, new List<string> { item.FullPath }, _archiveSubDir, tmpDir, _openArchivePassword, prog, ct);
                    if (paths != null && paths.Count > 0 && File.Exists(paths[0])) extractedPath = paths[0];
                });
                if (!string.IsNullOrEmpty(extractedPath) && File.Exists(extractedPath))
                {
                    var dlg = new QuickPreviewDialog(_pal, extractedPath, item.Name, tmpDir) { Owner = this };
                    dlg.ShowDialog();
                }
                else
                {
                    try { if (Directory.Exists(tmpDir)) Directory.Delete(tmpDir, true); } catch { }
                }
                return;
            }

            if (File.Exists(item.FullPath))
            {
                var dlg = new QuickPreviewDialog(_pal, item.FullPath, item.Name) { Owner = this };
                dlg.ShowDialog();
            }
        }

        private async Task CmdTestAsync()
        {
            string arc = SelectedArchivePath();
            if (arc == null) return;
            string pw = (_openArchive != null && _openArchive.ArchivePath == arc) ? _openArchivePassword : null;
            if (pw == null && (ArchiveBackend.DetectFormat(arc) == "AYZ" || ArchiveBackend.DetectFormat(arc) == "ASYC"))
            {
                var probe = await ArchiveBackend.ListArchiveAsync(arc, null, CancellationToken.None);
                if (probe.IsEncrypted)
                {
                    var pd = new PasswordDialog(_pal, arc, false) { Owner = this };
                    if (pd.ShowDialog() != true) return;
                    pw = pd.Password;
                }
            }
            await RunWorkAsync("Doğrulanıyor (SHA-256): " + Path.GetFileName(arc), async (prog, ct) =>
            {
                double sec = await ArchiveBackend.TestArchiveAsync(arc, pw, 0, prog, ct);
                MessageBox.Show(this, string.Format("{0}\n\nArşiv: {1}\nSüre: {2:0.00} sn", L.T("test_ok"), Path.GetFileName(arc), sec), "Asym", MessageBoxButton.OK, MessageBoxImage.Information);
            });
        }

        private async Task CmdInfoAsync()
        {
            string arc = SelectedArchivePath();
            if (arc == null) return;
            ArchiveListing listing = (_openArchive != null && _openArchive.ArchivePath == arc) ? _openArchive : null;
            string pw = listing != null ? _openArchivePassword : null;
            if (listing == null)
            {
                listing = await ArchiveBackend.ListArchiveAsync(arc, pw, CancellationToken.None);
            }
            string sha = await ArchiveBackend.ComputeFileSha256Async(arc);
            var meta = await ArchiveBackend.GetArchiveMetaAsync(arc, CancellationToken.None);
            var dlg = new ArchiveInfoDialog(_pal, listing, sha, meta) { Owner = this };
            dlg.ShowDialog();
        }

        private async Task CmdRepairAsync()
        {
            string arc = SelectedArchivePath();
            if (arc == null || (ArchiveBackend.DetectFormat(arc) != "AYZ" && ArchiveBackend.DetectFormat(arc) != "ASYC"))
            {
                var ofd = new Microsoft.Win32.OpenFileDialog { Filter = "Asym Archives (*.ayz;*.asyc)|*.ayz;*.asyc|All|*.*" };
                if (ofd.ShowDialog(this) != true) return;
                arc = ofd.FileName;
            }
            string dir = Path.GetDirectoryName(arc) ?? _curDir;
            string defOut = ArchiveBackend.MakeUniquePath(Path.Combine(dir, Path.GetFileNameWithoutExtension(arc) + "_repaired" + Path.GetExtension(arc)), false);
            var sfd = new Microsoft.Win32.SaveFileDialog
            {
                Title = "Onarılan Arşivi Kaydet",
                Filter = "Asym Archive (*.ayz)|*.ayz|All|*.*",
                FileName = Path.GetFileName(defOut),
                InitialDirectory = dir
            };
            if (sfd.ShowDialog(this) != true) return;

            await RunWorkAsync("Onarılıyor (Reed-Solomon): " + Path.GetFileName(arc), async (prog, ct) =>
            {
                var res = await ArchiveBackend.RepairArchiveAsync(arc, sfd.FileName, prog, ct);
                string msg = res.RepairedSectors > 0
                    ? string.Format("Arşiv başarıyla onarıldı! (%100 SHA-256 doğrulandı)\n\nOnarılan sektör: {0} / {1} ({2} B)\nSüre: {3:0.00} sn\nYeni dosya: {4}",
                        res.RepairedSectors, res.TotalSectors, res.SectorSize, res.ElapsedSec, Path.GetFileName(sfd.FileName))
                    : string.Format("Arşiv zaten %100 sağlam (hasarlı sektör bulunmadı) ve yeni dosyaya doğrulamalı kopyalandı.\n\nSüre: {0:0.00} sn", res.ElapsedSec);
                MessageBox.Show(this, msg, "Asym Archiver", MessageBoxButton.OK, MessageBoxImage.Information);
            });
            RefreshPrimaryView();
        }

        private void UpdateCommentPanel()
        {
            if (_commentPanel == null || _commentPanelTxt == null) return;
            if (_openArchive != null && _openArchiveMeta != null && !string.IsNullOrWhiteSpace(_openArchiveMeta.Comment))
            {
                _commentPanelTxt.Text = _openArchiveMeta.Comment;
                _commentPanel.Visibility = Visibility.Visible;
            }
            else
            {
                _commentPanel.Visibility = Visibility.Collapsed;
            }
            if (_openArchive != null && _openArchiveMeta != null && _archiveBannerTxt != null)
            {
                string badges = "";
                if (_openArchiveMeta.Locked) badges += "  ·  🔒 Kilitli";
                if (_openArchiveMeta.HasRecovery) badges += string.Format("  ·  🛡️ %{0} Kurtarma", _openArchiveMeta.RecoveryPct);
                if (!string.IsNullOrEmpty(badges) && !_archiveBannerTxt.Text.Contains("🔒") && !_archiveBannerTxt.Text.Contains("🛡️"))
                    _archiveBannerTxt.Text += badges;
            }
        }

        private async Task CmdCommentAsync()
        {
            string arc = SelectedArchivePath();
            if (arc == null || (ArchiveBackend.DetectFormat(arc) != "AYZ" && ArchiveBackend.DetectFormat(arc) != "ASYC"))
            {
                MessageBox.Show(this, "Yorum eklemek/görmek için bir .ayz arşivi seçin veya açın.", "Asym Archiver", MessageBoxButton.OK, MessageBoxImage.Information);
                return;
            }
            var meta = await ArchiveBackend.GetArchiveMetaAsync(arc, CancellationToken.None);
            var dlg = new CommentDialog(_pal, Path.GetFileName(arc), meta.Comment, meta.Locked) { Owner = this };
            if (dlg.ShowDialog() != true) return;
            await RunWorkAsync("Yorum kaydediliyor: " + Path.GetFileName(arc), async (prog, ct) =>
            {
                var updated = await ArchiveBackend.SetArchiveMetaAsync(arc, dlg.CommentText ?? "", false, ct);
                if (_openArchive != null && string.Equals(_openArchive.ArchivePath, arc, StringComparison.OrdinalIgnoreCase))
                    _openArchiveMeta = updated;
            });
            UpdateCommentPanel();
            RefreshPrimaryView();
        }

        private async Task CmdLockArchiveAsync()
        {
            string arc = SelectedArchivePath();
            if (arc == null || (ArchiveBackend.DetectFormat(arc) != "AYZ" && ArchiveBackend.DetectFormat(arc) != "ASYC"))
            {
                MessageBox.Show(this, "Kilitlemek için bir .ayz arşivi seçin veya açın.", "Asym Archiver", MessageBoxButton.OK, MessageBoxImage.Information);
                return;
            }
            var meta = await ArchiveBackend.GetArchiveMetaAsync(arc, CancellationToken.None);
            if (meta.Locked)
            {
                MessageBox.Show(this, "Bu arşiv zaten kilitli (salt-okunur).", "Asym Archiver", MessageBoxButton.OK, MessageBoxImage.Information);
                return;
            }
            var ans = MessageBox.Show(this,
                string.Format("'{0}' arşivi kalıcı olarak kilitlensin mi?\n\nKilitlenen arşive sonradan dosya eklenemez, dosya silinemez ve yorumu değiştirilemez (WinRAR Arşiv Kilidi).", Path.GetFileName(arc)),
                "Asym Archiver — Arşiv Kilidi", MessageBoxButton.YesNo, MessageBoxImage.Warning);
            if (ans != MessageBoxResult.Yes) return;
            await RunWorkAsync("Arşiv kilitleniyor: " + Path.GetFileName(arc), async (prog, ct) =>
            {
                var updated = await ArchiveBackend.SetArchiveMetaAsync(arc, null, true, ct);
                if (_openArchive != null && string.Equals(_openArchive.ArchivePath, arc, StringComparison.OrdinalIgnoreCase))
                    _openArchiveMeta = updated;
            });
            UpdateCommentPanel();
            MessageBox.Show(this, "Arşiv başarıyla kilitlendi (salt-okunur).", "Asym Archiver", MessageBoxButton.OK, MessageBoxImage.Information);
        }

        private async Task CmdBatchConvertAsync()
        {
            var dlg = new BatchConvertDialog(_pal, _curDir) { Owner = this };
            if (dlg.ShowDialog() != true || dlg.Result == null) return;
            var req = dlg.Result;
            Directory.CreateDirectory(req.OutputDir);
            bool succeeded = false;
            long totalOld = 0, totalNew = 0;
            int okCount = 0;
            await RunWorkAsync("Toplu dönüştürme başlatılıyor...", async (prog, ct) =>
            {
                for (int i = 0; i < req.Sources.Count; i++)
                {
                    ct.ThrowIfCancellationRequested();
                    string src = req.Sources[i];
                    string bn = Path.GetFileNameWithoutExtension(src);
                    if (bn.EndsWith(".tar", StringComparison.OrdinalIgnoreCase)) bn = bn.Substring(0, bn.Length - 4);
                    string dst = ArchiveBackend.MakeUniquePath(Path.Combine(req.OutputDir, bn + ".ayz"), false);
                    double basePct = i * 100.0 / req.Sources.Count;
                    double spanPct = 100.0 / req.Sources.Count;
                    var res = await ArchiveBackend.ConvertToAsymAsync(src, dst, req.Preset, null, null, 0, p =>
                    {
                        prog(new ProgressInfo
                        {
                            Stage = "convert",
                            Percent = basePct + p.Percent * spanPct / 100.0,
                            SpeedMBps = p.SpeedMBps,
                            ElapsedSec = p.ElapsedSec,
                            CurrentFile = string.Format("[{0}/{1}] {2}", i + 1, req.Sources.Count, Path.GetFileName(src))
                        });
                    }, ct, req.RecoveryPct);
                    totalOld += res.OldBytes;
                    totalNew += res.NewBytes;
                    okCount++;
                }
                succeeded = true;
            });
            RefreshPrimaryView();
            if (succeeded)
            {
                double saved = totalOld > 0 ? (1.0 - (double)totalNew / totalOld) * 100.0 : 0.0;
                if (!req.ShutdownAfter)
                {
                    MessageBox.Show(this,
                        string.Format("Toplu dönüştürme tamamlandı!\n\nDönüştürülen arşiv: {0}\nEski toplam: {1}\nYeni Asym toplam: {2}\nToplam tasarruf: {3:0.0}%",
                            okCount, ArchiveBackend.FormatBytes(totalOld), ArchiveBackend.FormatBytes(totalNew), saved),
                        "Asym Archiver", MessageBoxButton.OK, MessageBoxImage.Information);
                }
                else
                {
                    ShutdownCountdownDialog.TriggerWithCountdown(_pal, this);
                }
            }
        }

        private async Task CmdConvertAsync()
        {
            string src = SelectedArchivePath();
            if (src != null && (ArchiveBackend.DetectFormat(src) == "AYZ" || ArchiveBackend.DetectFormat(src) == "ASYC")) src = null;
            var dlg = new ConvertDialog(_pal, src) { Owner = this };
            if (dlg.ShowDialog() != true || dlg.Result == null) return;
            var req = dlg.Result;
            await RunWorkAsync("Dönüştürülüyor → " + Path.GetFileName(req.DestAsyc), async (prog, ct) =>
            {
                var res = await ArchiveBackend.ConvertToAsymAsync(req.SourceArchive, req.DestAsyc, req.Preset, null, null, 0, prog, ct);
                MessageBox.Show(this,
                    string.Format("Dönüştürme tamamlandı!\n\nEski boyut: {0}\nYeni Asym: {1}\nTasarruf: {2:0.0}%  ({3:0.00} sn)",
                        ArchiveBackend.FormatBytes(res.OldBytes), ArchiveBackend.FormatBytes(res.NewBytes), res.SavedPercent, res.ElapsedSec),
                    "Asym", MessageBoxButton.OK, MessageBoxImage.Information);
            });
            RefreshPrimaryView();
        }

        private void CmdBenchmark()
        {
            var dlg = new BenchmarkDialog(_pal) { Owner = this };
            dlg.ShowDialog();
        }

        private void CmdFind()
        {
            var dlg = new FindDialog(_pal, _curDir, _openArchive) { Owner = this };
            if (dlg.ShowDialog() == true && !string.IsNullOrEmpty(dlg.SelectedPath))
            {
                if (_openArchive == null)
                {
                    if (Directory.Exists(dlg.SelectedPath)) NavigateToDirectory(dlg.SelectedPath);
                    else if (File.Exists(dlg.SelectedPath)) NavigateToDirectory(Path.GetDirectoryName(dlg.SelectedPath));
                }
            }
        }

        private async Task CmdWizardAsync()
        {
            var dlg = new WizardDialog(_pal) { Owner = this };
            if (dlg.ShowDialog() != true) return;
            if (dlg.Choice == "extract") await CmdExtractToAsync();
            else if (dlg.Choice == "pack") CmdAddArchive();
            else if (dlg.Choice == "convert") await CmdConvertAsync();
        }

        private async void CmdDelete(bool permanent = false)
        {
            if (_openArchive != null)
            {
                if (ArchiveBackend.CanEditArchive(_openArchive.ArchivePath))
                    await CmdDeleteSelectedFromArchiveAsync();
                return;
            }
            var sel = SelectedRealItems();
            if (sel.Count == 0) return;
            bool isEn = AppSettings.Lang == "en";
            if (permanent)
            {
                string msg = isEn
                    ? string.Format("Permanently delete {0} item(s)? This cannot be undone.", sel.Count)
                    : string.Format("{0} öğe KALICI olarak silinsin mi? Bu işlem geri alınamaz.", sel.Count);
                var r = MessageBox.Show(this, msg, "Asym", MessageBoxButton.YesNo, MessageBoxImage.Warning);
                if (r == MessageBoxResult.Yes)
                {
                    foreach (var it in sel)
                    {
                        try
                        {
                            if (it.IsDir && Directory.Exists(it.FullPath)) Directory.Delete(it.FullPath, true);
                            else if (File.Exists(it.FullPath)) File.Delete(it.FullPath);
                        }
                        catch (Exception ex) { MessageBox.Show(this, ex.Message, "Asym", MessageBoxButton.OK, MessageBoxImage.Error); }
                    }
                    RefreshPrimaryView();
                }
                return;
            }
            string recycleMsg = isEn
                ? string.Format("Move {0} item(s) to the Recycle Bin?", sel.Count)
                : string.Format("{0} öğe Geri Dönüşüm Kutusuna taşınsın mı?", sel.Count);
            var rc = MessageBox.Show(this, recycleMsg, "Asym", MessageBoxButton.YesNo, MessageBoxImage.Question);
            if (rc == MessageBoxResult.Yes)
            {
                ArchiveBackend.SendToRecycleBin(sel.Select(x => x.FullPath));
                RefreshPrimaryView();
            }
        }

        private static bool ClipboardHasFiles()
        {
            try { return Clipboard.ContainsFileDropList(); } catch { return false; }
        }

        private void CmdSelectAllReal()
        {
            if (_list1 == null) return;
            _list1.SelectedItems.Clear();
            foreach (var obj in _list1.Items)
            {
                var bi = obj as BrowserItem;
                if (bi != null && !bi.IsParent)
                    _list1.SelectedItems.Add(bi);
            }
            UpdateStatusCounts();
        }

        private void CmdCopyToClipboard(bool cut)
        {
            var sel = SelectedRealItems();
            if (sel.Count == 0) return;
            if (_openArchive != null && cut) return; // Can't cut from inside an archive

            string[] paths = null;
            if (_openArchive != null)
            {
                string stageDir = Path.Combine(Path.GetTempPath(), "asym-clip", Guid.NewGuid().ToString("N").Substring(0, 8));
                var oldCur = Cursor;
                try
                {
                    Cursor = Cursors.Wait;
                    _statusLeft.Text = AppSettings.Lang == "en" ? "Preparing files for clipboard..." : "Panoya kopyalanıyor...";
                    var memberPaths = sel.Select(x => x.FullPath).ToList();
                    var extracted = Task.Run(() => ArchiveBackend.ExtractSelectedEntriesAsync(
                        _openArchive.ArchivePath, memberPaths, _archiveSubDir, stageDir, _openArchivePassword, null, CancellationToken.None)).Result;
                    if (extracted != null && extracted.Count > 0) paths = extracted.ToArray();
                }
                catch (Exception ex) { SetProgress("Hata: " + ex.Message, null); return; }
                finally { Cursor = oldCur; }
            }
            else
            {
                paths = sel.Select(x => x.FullPath).Where(p => File.Exists(p) || Directory.Exists(p)).ToArray();
            }

            if (paths == null || paths.Length == 0) return;
            try
            {
                var sc = new StringCollection();
                sc.AddRange(paths);
                var data = new DataObject();
                data.SetFileDropList(sc);
                byte[] dropEffect = new byte[] { (byte)(cut ? 2 : 5), 0, 0, 0 }; // DROPEFFECT_MOVE=2, COPY|LINK=5
                data.SetData("Preferred DropEffect", new MemoryStream(dropEffect));
                Clipboard.SetDataObject(data, true);
                bool isEn = AppSettings.Lang == "en";
                _statusLeft.Text = cut
                    ? (isEn ? string.Format("Cut {0} item(s) to clipboard", paths.Length) : string.Format("{0} öğe kesildi", paths.Length))
                    : (isEn ? string.Format("Copied {0} item(s) to clipboard", paths.Length) : string.Format("{0} öğe panoya kopyalandı", paths.Length));
            }
            catch { }
        }

        private async Task CmdPasteFromClipboardAsync()
        {
            if (_busy) return;
            StringCollection sc = null;
            bool isMove = false;
            try
            {
                if (!Clipboard.ContainsFileDropList()) return;
                sc = Clipboard.GetFileDropList();
                var data = Clipboard.GetDataObject();
                if (data != null && data.GetDataPresent("Preferred DropEffect"))
                {
                    var ms = data.GetData("Preferred DropEffect") as MemoryStream;
                    if (ms != null && ms.Length >= 1 && (ms.ToArray()[0] & 2) != 0)
                        isMove = true;
                }
            }
            catch { return; }
            if (sc == null || sc.Count == 0) return;
            var sources = sc.Cast<string>().Where(p => File.Exists(p) || Directory.Exists(p)).ToList();
            if (sources.Count == 0) return;

            if (_openArchive != null)
            {
                if (ArchiveBackend.CanEditArchive(_openArchive.ArchivePath))
                    await AddPathsToOpenArchiveAsync(sources);
                return;
            }

            if (!Directory.Exists(_curDir)) return;
            int done = 0;
            foreach (var src in sources)
            {
                try
                {
                    string name = Path.GetFileName(src.TrimEnd('\\', '/'));
                    string dst = Path.Combine(_curDir, name);
                    bool samePath = string.Equals(Path.GetFullPath(src), Path.GetFullPath(dst), StringComparison.OrdinalIgnoreCase);
                    if (samePath)
                    {
                        if (isMove) continue;
                        dst = ArchiveBackend.MakeUniquePath(dst, Directory.Exists(src));
                    }
                    else if (File.Exists(dst) || Directory.Exists(dst))
                    {
                        dst = ArchiveBackend.MakeUniquePath(dst, Directory.Exists(src));
                    }

                    if (Directory.Exists(src))
                    {
                        if (isMove) Directory.Move(src, dst);
                        else CopyDirectoryRecursive(src, dst);
                        done++;
                    }
                    else if (File.Exists(src))
                    {
                        if (isMove) File.Move(src, dst);
                        else File.Copy(src, dst, false);
                        done++;
                    }
                }
                catch (Exception ex) { MessageBox.Show(this, ex.Message, "Asym", MessageBoxButton.OK, MessageBoxImage.Error); }
            }
            if (isMove && done > 0) try { Clipboard.Clear(); } catch { }
            RefreshPrimaryView();
            if (done > 0)
            {
                bool isEn = AppSettings.Lang == "en";
                _statusLeft.Text = isMove
                    ? (isEn ? string.Format("Moved {0} item(s)", done) : string.Format("{0} öğe taşındı", done))
                    : (isEn ? string.Format("Pasted {0} item(s)", done) : string.Format("{0} öğe yapıştırıldı", done));
            }
        }

        private static void CopyDirectoryRecursive(string srcDir, string dstDir)
        {
            Directory.CreateDirectory(dstDir);
            foreach (var f in Directory.GetFiles(srcDir))
                File.Copy(f, Path.Combine(dstDir, Path.GetFileName(f)), true);
            foreach (var sub in Directory.GetDirectories(srcDir))
                CopyDirectoryRecursive(sub, Path.Combine(dstDir, Path.GetFileName(sub)));
        }

        private void CmdRename()
        {
            if (_openArchive != null) return;
            var it = SelectedRealItems().FirstOrDefault();
            if (it == null) return;
            var dlg = new InputDialog(_pal, L.T("mi_rename"), "Yeni ad:", it.Name) { Owner = this };
            if (dlg.ShowDialog() == true && !string.IsNullOrWhiteSpace(dlg.Value) && dlg.Value != it.Name)
            {
                try
                {
                    string dst = Path.Combine(Path.GetDirectoryName(it.FullPath), dlg.Value);
                    if (it.IsDir) Directory.Move(it.FullPath, dst);
                    else File.Move(it.FullPath, dst);
                    RefreshPrimaryView();
                }
                catch (Exception ex) { MessageBox.Show(this, ex.Message, "Asym"); }
            }
        }

        private void CreateNewFolder()
        {
            if (_openArchive != null) return;
            var dlg = new InputDialog(_pal, L.T("mi_new_folder"), "Klasör adı:", "Yeni Klasör") { Owner = this };
            if (dlg.ShowDialog() == true && !string.IsNullOrWhiteSpace(dlg.Value))
            {
                try { Directory.CreateDirectory(Path.Combine(_curDir, dlg.Value)); RefreshPrimaryView(); }
                catch (Exception ex) { MessageBox.Show(this, ex.Message, "Asym"); }
            }
        }

        public void ShowSettingsDialog()
        {
            var dlg = new SettingsDialog(_pal) { Owner = this };
            dlg.ShowDialog();
            if (dlg.ChangedAppearance) RebuildUi();
            else _statusRight.Text = "Asym v1.0.0  ·  " + (AppSettings.Lang == "en" ? "Context Menu: " + (ShellIntegration.IsInstalled() ? "On" : "Off") : "Sağ Tık: " + (ShellIntegration.IsInstalled() ? "Aktif" : "Kapalı"));
        }

        public async Task QuickPackAsync(string preset, string sourcePath)
        {
            string clean = sourcePath.TrimEnd('\\', '/');
            string dir = Path.GetDirectoryName(clean) ?? _curDir;
            string name = Directory.Exists(clean) ? Path.GetFileName(clean) : Path.GetFileNameWithoutExtension(clean);
            string outArc = ArchiveBackend.MakeUniquePath(Path.Combine(dir, name + ".ayz"), false);
            NavigateToDirectory(dir);
            await RunWorkAsync("Sıkıştırılıyor (" + preset + "): " + Path.GetFileName(outArc), async (prog, ct) =>
            {
                double sec = await ArchiveBackend.PackArchiveAsync(outArc, new List<string> { clean }, "AYZ", preset, "", 0, 0, prog, ct);
                SetProgress(string.Format("{0} ({1} · {2:0.00} sn)", L.T("pack_ok"), ArchiveBackend.FormatBytes(new FileInfo(outArc).Length), sec), null);
                AppSettings.AddRecent(outArc);
            });
            RefreshPrimaryView();
        }

        public async Task QuickExtractAsync(string archivePath, bool intoSubfolder)
        {
            string dir = Path.GetDirectoryName(archivePath) ?? _curDir;
            NavigateToDirectory(dir);
            await ExtractArchiveWithOptionsAsync(archivePath, new ExtractRequest { DestFolder = dir, IntoSubfolder = intoSubfolder, OpenFolderAfter = true });
        }

        // ==================== KEYBOARD SHORTCUTS & DRAG-DROP ====================
        private async void OnWindowKeyDown(object sender, KeyEventArgs e)
        {
            if (Keyboard.FocusedElement is TextBox)
            {
                if (e.Key == Key.Escape)
                {
                    if (_filterBox != null && Keyboard.FocusedElement == _filterBox && !string.IsNullOrEmpty(_filterBox.Text))
                        _filterBox.Text = "";
                    _list1.Focus();
                    e.Handled = true;
                }
                return;
            }

            var mods = Keyboard.Modifiers;
            if (e.Key == Key.F5) { RefreshPrimaryView(); e.Handled = true; }
            else if (e.Key == Key.F9) { AppSettings.DualPane = !AppSettings.DualPane; AppSettings.Save(); RebuildUi(); e.Handled = true; }
            else if (e.Key == Key.F2) { CmdRename(); e.Handled = true; }
            else if (e.Key == Key.Delete) { CmdDelete((mods & ModifierKeys.Shift) != 0); e.Handled = true; }
            else if (e.Key == Key.Back) { GoUp(); e.Handled = true; }
            else if (mods == ModifierKeys.Alt && (e.SystemKey == Key.Enter || e.SystemKey == Key.Return)) { CmdProperties(); e.Handled = true; }
            else if (e.Key == Key.Enter) { await CmdOpenOrViewAsync(); e.Handled = true; }
            else if (mods == ModifierKeys.None && e.Key == Key.Space) { await CmdQuickPreviewAsync(); e.Handled = true; }
            else if (e.Key == Key.Escape)
            {
                if (_filterBox != null && !string.IsNullOrEmpty(_filterBox.Text)) _filterBox.Text = "";
                else if (_list1 != null) { _list1.SelectedItems.Clear(); UpdateStatusCounts(); }
                e.Handled = true;
            }
            else if (mods == ModifierKeys.Control && e.Key == Key.A) { CmdSelectAllReal(); e.Handled = true; }
            else if (mods == ModifierKeys.Control && e.Key == Key.C) { CmdCopyToClipboard(false); e.Handled = true; }
            else if (mods == ModifierKeys.Control && e.Key == Key.X) { CmdCopyToClipboard(true); e.Handled = true; }
            else if (mods == ModifierKeys.Control && e.Key == Key.V) { await CmdPasteFromClipboardAsync(); e.Handled = true; }
            else if (mods == ModifierKeys.Control && e.Key == Key.F) { CmdFind(); e.Handled = true; }
            else if (mods == ModifierKeys.Control && e.Key == Key.L) { if (_addrBox != null) { _addrBox.Focus(); _addrBox.SelectAll(); } e.Handled = true; }
            else if (mods == (ModifierKeys.Control | ModifierKeys.Shift) && e.Key == Key.N) { CreateNewFolder(); e.Handled = true; }
            else if (mods == ModifierKeys.Alt && e.SystemKey == Key.Left) { GoBack(); e.Handled = true; }
            else if (mods == ModifierKeys.Alt && e.SystemKey == Key.Right) { GoForward(); e.Handled = true; }
            else if (mods == ModifierKeys.Alt && e.SystemKey == Key.Up) { GoUp(); e.Handled = true; }
            else if (mods == ModifierKeys.Alt && e.SystemKey == Key.D) { if (_addrBox != null) { _addrBox.Focus(); _addrBox.SelectAll(); } e.Handled = true; }
            else if (mods == ModifierKeys.Alt && e.SystemKey == Key.A) { CmdAddArchive(); e.Handled = true; }
            else if (mods == ModifierKeys.Alt && e.SystemKey == Key.E) { await CmdExtractToAsync(); e.Handled = true; }
            else if (mods == ModifierKeys.Alt && e.SystemKey == Key.T) { await CmdTestAsync(); e.Handled = true; }
            else if (mods == ModifierKeys.Alt && e.SystemKey == Key.I) { await CmdInfoAsync(); e.Handled = true; }
            else if (mods == ModifierKeys.Alt && e.SystemKey == Key.B) { CmdBenchmark(); e.Handled = true; }
            else if (mods == ModifierKeys.Alt && e.SystemKey == Key.R) { await CmdRepairAsync(); e.Handled = true; }
            else if (mods == ModifierKeys.Alt && e.SystemKey == Key.M) { await CmdCommentAsync(); e.Handled = true; }
            else if (mods == ModifierKeys.Alt && e.SystemKey == Key.L) { await CmdLockArchiveAsync(); e.Handled = true; }
        }

        private void OnWindowDragOver(object sender, DragEventArgs e)
        {
            e.Effects = e.Data.GetDataPresent(DataFormats.FileDrop) ? DragDropEffects.Copy : DragDropEffects.None;
            e.Handled = true;
        }

        private async void OnWindowDrop(object sender, DragEventArgs e)
        {
            if (_isInternalDrag) return;
            if (!e.Data.GetDataPresent(DataFormats.FileDrop)) return;
            var files = (string[])e.Data.GetData(DataFormats.FileDrop);
            if (files == null || files.Length == 0) return;
            if (_openArchive != null && ArchiveBackend.CanEditArchive(_openArchive.ArchivePath))
            {
                var r = MessageBox.Show(this,
                    string.Format("Bırakılan {0} öğe açık olan '{1}' arşivine eklensin mi?", files.Length, Path.GetFileName(_openArchive.ArchivePath)),
                    "Asym", MessageBoxButton.YesNo, MessageBoxImage.Question);
                if (r == MessageBoxResult.Yes)
                    await AddPathsToOpenArchiveAsync(files.ToList());
                return;
            }
            if (files.Length == 1 && File.Exists(files[0]) && ArchiveBackend.IsSupportedArchive(files[0]))
                await OpenArchiveAsync(files[0]);
            else
                ShowCreateDialog(files.ToList());
        }

        public void CapturePng(string outPath)
        {
            UpdateLayout();
            var rtb = new RenderTargetBitmap((int)ActualWidth, (int)ActualHeight, 96, 96, PixelFormats.Pbgra32);
            rtb.Render(this);
            var enc = new PngBitmapEncoder();
            enc.Frames.Add(BitmapFrame.Create(rtb));
            Directory.CreateDirectory(Path.GetDirectoryName(Path.GetFullPath(outPath)));
            using (var fs = File.Create(outPath)) enc.Save(fs);
        }
    }
}
