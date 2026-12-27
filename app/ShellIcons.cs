using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Shapes;
using Brush = System.Windows.Media.Brush;
using Brushes = System.Windows.Media.Brushes;
using Path = System.IO.Path;

namespace AsymApp
{
    public static class ShellIcons
    {
        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        private struct SHFILEINFO
        {
            public IntPtr hIcon;
            public int iIcon;
            public uint dwAttributes;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)]
            public string szDisplayName;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 80)]
            public string szTypeName;
        }

        [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
        private static extern IntPtr SHGetFileInfo(string pszPath, uint dwFileAttributes, ref SHFILEINFO psfi, uint cbSizeFileInfo, uint uFlags);

        [DllImport("user32.dll", SetLastError = true)]
        private static extern bool DestroyIcon(IntPtr hIcon);

        private const uint SHGFI_ICON = 0x100;
        private const uint SHGFI_SMALLICON = 0x1;
        private const uint SHGFI_USEFILEATTRIBUTES = 0x10;
        private const uint FILE_ATTRIBUTE_DIRECTORY = 0x10;
        private const uint FILE_ATTRIBUTE_NORMAL = 0x80;

        private static readonly Dictionary<string, ImageSource> Cache = new Dictionary<string, ImageSource>(StringComparer.OrdinalIgnoreCase);
        private static ImageSource _folderIcon;
        private static ImageSource _driveIcon;
        private static ImageSource _asymIcon;
        private static ImageSource _upIcon;

        public static ImageSource GetUpIcon()
        {
            if (_upIcon != null) return _upIcon;
            _upIcon = GetFolderIcon();
            return _upIcon;
        }

        public static ImageSource GetFolderIcon()
        {
            if (_folderIcon != null) return _folderIcon;
            _folderIcon = ExtractIconByAttr("folder", FILE_ATTRIBUTE_DIRECTORY, true);
            return _folderIcon;
        }

        public static ImageSource GetDriveIcon(string drivePath)
        {
            ImageSource src;
            if (Cache.TryGetValue("DRV:" + drivePath, out src)) return src;
            src = ExtractIconReal(drivePath) ?? _driveIcon ?? (_driveIcon = ExtractIconReal(@"C:\"));
            if (src != null) Cache["DRV:" + drivePath] = src;
            return src;
        }

        public static ImageSource GetAsymIcon()
        {
            if (_asymIcon != null) return _asymIcon;
            try
            {
                string exe = System.Reflection.Assembly.GetExecutingAssembly().Location;
                using (Icon ic = Icon.ExtractAssociatedIcon(exe))
                {
                    if (ic != null)
                    {
                        var bs = Imaging.CreateBitmapSourceFromHIcon(ic.Handle, Int32Rect.Empty, BitmapSizeOptions.FromWidthAndHeight(18, 18));
                        bs.Freeze();
                        _asymIcon = bs;
                        return _asymIcon;
                    }
                }
            }
            catch { }
            return GetFileIcon(".zip");
        }

        public static ImageSource GetFileIcon(string pathOrName)
        {
            if (string.IsNullOrEmpty(pathOrName)) return GetFolderIcon();
            string ext = Path.GetExtension(pathOrName).ToLowerInvariant();
            string low = pathOrName.ToLowerInvariant();
            if (ext == ".ayz" || ext == ".asyc" || low.Contains(".ayz.") || low.Contains(".asyc.")) return GetAsymIcon();

            // Per-file icons for .exe / .ico / .lnk if path exists on disk
            if ((ext == ".exe" || ext == ".ico" || ext == ".lnk") && File.Exists(pathOrName))
            {
                ImageSource exImg;
                if (Cache.TryGetValue("EX:" + pathOrName, out exImg)) return exImg;
                exImg = ExtractIconReal(pathOrName);
                if (exImg != null) { Cache["EX:" + pathOrName] = exImg; return exImg; }
            }

            string key = string.IsNullOrEmpty(ext) ? "__noext__" : ext;
            ImageSource cached;
            if (Cache.TryGetValue(key, out cached)) return cached;

            ImageSource img = ExtractIconByAttr("file" + ext, FILE_ATTRIBUTE_NORMAL, true);
            if (img != null) Cache[key] = img;
            return img;
        }

        private static ImageSource ExtractIconByAttr(string name, uint attrs, bool useAttr)
        {
            try
            {
                var shfi = new SHFILEINFO();
                uint flags = SHGFI_ICON | SHGFI_SMALLICON | (useAttr ? SHGFI_USEFILEATTRIBUTES : 0);
                SHGetFileInfo(name, attrs, ref shfi, (uint)Marshal.SizeOf(shfi), flags);
                if (shfi.hIcon == IntPtr.Zero) return null;
                try
                {
                    var bs = Imaging.CreateBitmapSourceFromHIcon(shfi.hIcon, Int32Rect.Empty, BitmapSizeOptions.FromEmptyOptions());
                    bs.Freeze();
                    return bs;
                }
                finally { DestroyIcon(shfi.hIcon); }
            }
            catch { return null; }
        }

        private static ImageSource ExtractIconReal(string fullPath)
        {
            return ExtractIconByAttr(fullPath, 0, false);
        }
    }

    public static class VectorIcons
    {
        // Crisp 20x20 Fluent/Win11 vector stroke icons for toolbar buttons (ZERO emojis!)
        public static UIElement Make(string kind, Brush stroke, double size = 20)
        {
            string data;
            switch (kind)
            {
                case "add": // Archive box + plus
                    data = "M3,7 L12,3 L21,7 L21,17 L12,21 L3,17 Z M3,7 L12,11 L21,7 M12,11 L12,21 M16,3 L20,3 M18,1 L18,5";
                    break;
                case "extract": // Box with arrow going out up
                    data = "M4,13 L4,19 L20,19 L20,13 M12,15 L12,4 M8,8 L12,4 L16,8";
                    break;
                case "test": // Shield check
                    data = "M12,3 L19,6 L19,12 C19,16.5 15.8,19.8 12,21 C8.2,19.8 5,16.5 5,12 L5,6 Z M8.5,12.2 L11,14.7 L15.8,9.5";
                    break;
                case "view": // Eye
                    data = "M2,12 C4.5,7.5 8,5.5 12,5.5 C16,5.5 19.5,7.5 22,12 C19.5,16.5 16,18.5 12,18.5 C8,18.5 4.5,16.5 2,12 Z M12,9.2 A2.8,2.8 0 1,0 12.01,9.2";
                    break;
                case "delete": // Trash can
                    data = "M4,6 L20,6 M9,6 L9,4 L15,4 L15,6 M6,6 L7,20 L17,20 L18,6 M10,10 L10,16 M14,10 L14,16";
                    break;
                case "find": // Magnifying glass
                    data = "M10.5,4 A6.5,6.5 0 1,0 10.51,4 Z M15.4,15.4 L20.5,20.5";
                    break;
                case "wizard": // Spark / Wand
                    data = "M4,20 L15,9 M13,7 L17,11 M16,3 L16,6 M20,7 L17,7 M8,4 L8,7 M6.5,5.5 L9.5,5.5";
                    break;
                case "info": // Circle i
                    data = "M12,3 A9,9 0 1,0 12.01,3 Z M12,10.5 L12,16.5 M12,7.3 L12,8.1";
                    break;
                case "convert": // Double opposite arrows
                    data = "M4,9 L19,9 M15,5 L19,9 L15,13 M20,15 L5,15 M9,11 L5,15 L9,19";
                    break;
                case "bench": // Speedometer gauge
                    data = "M4,17 A8.5,8.5 0 1,1 20,17 M12,14 L16.5,9.5 M12,14 A1.2,1.2 0 1,0 12.01,14";
                    break;
                case "split": // Dual pane columns
                    data = "M3,5 L21,5 L21,19 L3,19 Z M12,5 L12,19";
                    break;
                case "settings": // Sliders
                    data = "M4,7 L20,7 M4,12 L20,12 M4,17 L20,17 M9,5 L9,9 M15,10 L15,14 M11,15 L11,19";
                    break;
                case "back":
                    data = "M15,6 L9,12 L15,18";
                    break;
                case "fwd":
                    data = "M9,6 L15,12 L9,18";
                    break;
                case "up":
                    data = "M12,19 L12,6 M6,11 L12,5 L18,11";
                    break;
                case "refresh":
                    data = "M19,12 A7,7 0 1,1 16.5,6.6 M17,3.5 L17,7.5 L13,7.5";
                    break;
                default:
                    data = "M4,4 L20,4 L20,20 L4,20 Z";
                    break;
            }
            var vb = new Viewbox { Width = size, Height = size, Stretch = Stretch.Uniform };
            var cv = new Canvas { Width = 24, Height = 24 };
            var p = new System.Windows.Shapes.Path
            {
                Data = Geometry.Parse(data),
                Stroke = stroke,
                StrokeThickness = 1.75,
                StrokeStartLineCap = PenLineCap.Round,
                StrokeEndLineCap = PenLineCap.Round,
                StrokeLineJoin = PenLineJoin.Round,
                Fill = Brushes.Transparent
            };
            cv.Children.Add(p);
            vb.Child = cv;
            return vb;
        }
    }
}
