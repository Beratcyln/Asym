using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Threading;
using System.Threading.Tasks;

namespace AsymApp
{
    public class ArchiveEntry
    {
        public string FullPath { get; set; }
        public string Name { get; set; }
        public long Size { get; set; }
        public bool IsDir { get; set; }
        public string TypeLabel { get; set; }
        public DateTime? Modified { get; set; }
    }

    public class ArchiveListing
    {
        public string ArchivePath { get; set; }
        public string Format { get; set; }
        public bool IsEncrypted { get; set; }
        public long ArchiveBytes { get; set; }
        public long RawBytes { get; set; }
        public List<ArchiveEntry> Entries { get; set; }
        public ArchiveListing() { Entries = new List<ArchiveEntry>(); }
    }

    public class ProgressInfo
    {
        public string Stage { get; set; }
        public long DoneBytes { get; set; }
        public long TotalBytes { get; set; }
        public double Percent { get; set; }
        public double SpeedMBps { get; set; }
        public double ElapsedSec { get; set; }
        public string CurrentFile { get; set; }
    }

    public class ConvertResult
    {
        public long OldBytes { get; set; }
        public long NewBytes { get; set; }
        public double ElapsedSec { get; set; }
        public double SavedPercent { get { return OldBytes > 0 ? (1.0 - (double)NewBytes / OldBytes) * 100.0 : 0.0; } }
    }

    public class RepairResult
    {
        public int RepairedSectors { get; set; }
        public int DamagedSectors { get; set; }
        public int TotalSectors { get; set; }
        public int SectorSize { get; set; }
        public bool Sha256Verified { get; set; }
        public double ElapsedSec { get; set; }
    }

    public class ArchiveMetaInfo
    {
        public bool Locked { get; set; }
        public bool HasRecovery { get; set; }
        public int RecoveryPct { get; set; }
        public string Comment { get; set; }
    }

    public static class ArchiveBackend
    {
        public static string FindAsymCli()
        {
            string asmDir = Path.GetDirectoryName(typeof(ArchiveBackend).Assembly.Location) ?? AppDomain.CurrentDomain.BaseDirectory;
            string baseDir = AppDomain.CurrentDomain.BaseDirectory;
            string[] candidates = new[]
            {
                Path.Combine(asmDir, "asym-cli.exe"),
                Path.Combine(asmDir, "asym-t10-opt.exe"),
                Path.Combine(baseDir, "asym-cli.exe"),
                Path.Combine(baseDir, "asym-t10-opt.exe"),
                Path.Combine(asmDir, "bin", "asym-cli.exe"),
                Path.Combine(asmDir, "bin", "asym-t10-opt.exe"),
                Path.Combine(asmDir, "..", "bin", "asym-cli.exe"),
                Path.Combine(asmDir, "..", "bin", "asym-t10-opt.exe")
            };
            foreach (var c in candidates)
            {
                try { string full = Path.GetFullPath(c); if (File.Exists(full)) return full; } catch { }
            }
            return null;
        }

        public static string Find7z()
        {
            string[] candidates = new[]
            {
                @"C:\Program Files\7-Zip\7z.exe",
                @"C:\Program Files (x86)\7-Zip\7z.exe"
            };
            foreach (var c in candidates) if (File.Exists(c)) return c;
            return FindOnPath("7z.exe") ?? FindOnPath("7zr.exe");
        }

        public static string FindUnrar()
        {
            string[] candidates = new[]
            {
                @"C:\Program Files\WinRAR\UnRAR.exe",
                @"C:\Program Files\WinRAR\Rar.exe",
                @"C:\Program Files (x86)\WinRAR\UnRAR.exe"
            };
            foreach (var c in candidates) if (File.Exists(c)) return c;
            return FindOnPath("UnRAR.exe") ?? FindOnPath("Rar.exe");
        }

        private static string FindOnPath(string exe)
        {
            string pathEnv = Environment.GetEnvironmentVariable("PATH") ?? "";
            foreach (var dir in pathEnv.Split(Path.PathSeparator))
            {
                if (string.IsNullOrWhiteSpace(dir)) continue;
                try
                {
                    string full = Path.Combine(dir.Trim(), exe);
                    if (File.Exists(full)) return full;
                }
                catch { }
            }
            return null;
        }

        public static bool IsSupportedArchive(string path)
        {
            string low = (path ?? "").ToLowerInvariant();
            if (low.EndsWith(".001") && (low.Contains(".ayz.") || low.Contains(".asyc."))) return true;
            string[] exts = { ".ayz", ".asyc", ".zip", ".tar", ".tar.gz", ".tgz", ".gz", ".7z", ".rar", ".apk", ".jar", ".xz", ".bz2", ".cab", ".iso" };
            return exts.Any(e => low.EndsWith(e));
        }

        public static string DetectFormat(string path)
        {
            string low = (path ?? "").ToLowerInvariant();
            if (low.EndsWith(".ayz") || (low.EndsWith(".001") && low.Contains(".ayz."))) return "AYZ";
            if (low.EndsWith(".asyc") || (low.EndsWith(".001") && low.Contains(".asyc."))) return "AYZ";
            if (low.EndsWith(".tar.gz") || low.EndsWith(".tgz")) return "TAR.GZ";
            if (low.EndsWith(".tar")) return "TAR";
            if (low.EndsWith(".gz")) return "GZ";
            if (low.EndsWith(".zip") || low.EndsWith(".jar") || low.EndsWith(".apk") || low.EndsWith(".docx") || low.EndsWith(".xlsx") || low.EndsWith(".pptx") || low.EndsWith(".epub")) return "ZIP";
            if (low.EndsWith(".7z") || low.EndsWith(".xz") || low.EndsWith(".bz2") || low.EndsWith(".cab") || low.EndsWith(".iso")) return "7Z";
            if (low.EndsWith(".rar")) return "RAR";
            return "AYZ";
        }

        public static string ClassifyType(string name, bool isDir)
        {
            if (isDir) return "Klasör";
            string ext = Path.GetExtension(name ?? "").ToLowerInvariant().TrimStart('.');
            if (string.IsNullOrEmpty(ext)) return "Dosya";
            return ext.ToUpperInvariant();
        }

        public static string FormatBytes(long bytes)
        {
            if (bytes < 0) bytes = 0;
            if (bytes < 1024) return bytes + " B";
            double v = bytes;
            string[] units = { "B", "KB", "MB", "GB", "TB" };
            int u = 0;
            while (v >= 1024.0 && u < units.Length - 1) { v /= 1024.0; u++; }
            return v >= 100 ? v.ToString("0.0") + " " + units[u] : v.ToString("0.00") + " " + units[u];
        }

        public static string GenerateNumberedName(string name, HashSet<string> existingLower, bool isDir)
        {
            if (existingLower == null || !existingLower.Contains(name.ToLowerInvariant()))
                return name;
            string stem = isDir ? name : Path.GetFileNameWithoutExtension(name);
            string ext = isDir ? "" : Path.GetExtension(name);
            if (!isDir && name.EndsWith(".tar.gz", StringComparison.OrdinalIgnoreCase))
            {
                stem = name.Substring(0, name.Length - 7);
                ext = ".tar.gz";
            }
            for (int i = 1; i < 10000; i++)
            {
                string cand = string.Format("{0} ({1}){2}", stem, i, ext);
                if (!existingLower.Contains(cand.ToLowerInvariant())) return cand;
            }
            return stem + "_" + DateTime.Now.Ticks + ext;
        }

        public static string MakeUniquePath(string path, bool isDir)
        {
            if ((!isDir && !File.Exists(path)) || (isDir && !Directory.Exists(path) && !File.Exists(path)))
                return path;
            string dir = Path.GetDirectoryName(path) ?? ".";
            string baseName = isDir ? Path.GetFileName(path) : Path.GetFileNameWithoutExtension(path);
            string ext = isDir ? "" : Path.GetExtension(path);
            if (!isDir && path.ToLowerInvariant().EndsWith(".tar.gz"))
            {
                baseName = Path.GetFileName(path).Substring(0, Path.GetFileName(path).Length - 7);
                ext = ".tar.gz";
            }
            for (int i = 1; i < 10000; i++)
            {
                string cand = Path.Combine(dir, string.Format("{0} ({1}){2}", baseName, i, ext));
                if (!File.Exists(cand) && !Directory.Exists(cand)) return cand;
            }
            return path + "_" + DateTime.Now.Ticks;
        }

        private static string SafeJoin(string destRoot, string relEntry)
        {
            string norm = (relEntry ?? "").Replace('\\', '/').TrimStart('/');
            if (norm.Contains("..") || norm.Contains(":"))
                throw new InvalidOperationException("Güvenli olmayan arşiv yolu reddedildi: " + relEntry);
            string fullRoot = Path.GetFullPath(destRoot);
            if (!fullRoot.EndsWith(Path.DirectorySeparatorChar.ToString()))
                fullRoot += Path.DirectorySeparatorChar;
            string combined = Path.GetFullPath(Path.Combine(fullRoot, norm.Replace('/', Path.DirectorySeparatorChar)));
            if (!combined.StartsWith(fullRoot, StringComparison.OrdinalIgnoreCase))
                throw new InvalidOperationException("Klasör dışına kaçış engellendi: " + relEntry);
            return combined;
        }

        // ==================== PROCESS RUNNER ====================
        private static async Task<Tuple<int, string, string>> RunProcessAsync(
            string exe, List<string> args, Dictionary<string, string> env,
            Action<ProgressInfo> onProgress, CancellationToken ct)
        {
            var psi = new ProcessStartInfo
            {
                FileName = exe,
                Arguments = string.Join(" ", args.Select(QuoteArg)),
                UseShellExecute = false,
                CreateNoWindow = true,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
                StandardOutputEncoding = Encoding.UTF8,
                StandardErrorEncoding = Encoding.UTF8
            };
            if (env != null)
            {
                foreach (var kv in env) psi.EnvironmentVariables[kv.Key] = kv.Value;
            }

            var stdout = new StringBuilder();
            var stderr = new StringBuilder();
            var sw = Stopwatch.StartNew();

            using (var proc = new Process { StartInfo = psi, EnableRaisingEvents = true })
            {
                proc.OutputDataReceived += (s, e) => { if (e.Data != null) lock (stdout) stdout.AppendLine(e.Data); };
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
                            string curFile = parts.Length >= 5 ? parts[4].Trim() : "";
                            double sec = Math.Max(0.01, sw.Elapsed.TotalSeconds);
                            double pct = tot > 0 ? Math.Min(100.0, (double)done * 100.0 / tot) : 0.0;
                            onProgress(new ProgressInfo
                            {
                                Stage = parts[1],
                                DoneBytes = done,
                                TotalBytes = tot,
                                Percent = pct,
                                SpeedMBps = (done / (1024.0 * 1024.0)) / sec,
                                ElapsedSec = sec,
                                CurrentFile = curFile
                            });
                        }
                    }
                    else
                    {
                        lock (stderr) stderr.AppendLine(e.Data);
                    }
                };

                proc.Start();
                proc.BeginOutputReadLine();
                proc.BeginErrorReadLine();

                using (ct.Register(() => { try { if (!proc.HasExited) proc.Kill(); } catch { } }))
                {
                    await Task.Run(() => proc.WaitForExit());
                }
                ct.ThrowIfCancellationRequested();
                return Tuple.Create(proc.ExitCode, stdout.ToString(), stderr.ToString());
            }
        }

        private static string QuoteArg(string a)
        {
            if (string.IsNullOrEmpty(a)) return "\"\"";
            if (!a.Any(c => char.IsWhiteSpace(c) || c == '"')) return a;
            return "\"" + a.Replace("\\\"", "\\\\\"").Replace("\"", "\\\"") + "\"";
        }

        // ==================== LIST ARCHIVE ====================
        public static async Task<ArchiveListing> ListArchiveAsync(string archivePath, string password, CancellationToken ct)
        {
            string tempMerged = null;
            string workPath = ResolveSplitIfNeeded(archivePath, out tempMerged);
            try
            {
                var res = await ListArchiveCoreAsync(workPath, password, ct);
                res.ArchivePath = archivePath;
                return res;
            }
            finally { TryDeleteFile(tempMerged); }
        }

        private static async Task<ArchiveListing> ListArchiveCoreAsync(string archivePath, string password, CancellationToken ct)
        {
            string fmt = DetectFormat(archivePath);
            long arcBytes = new FileInfo(archivePath).Length;

            if (fmt == "AYZ" || fmt == "ASYC")
            {
                // Ultra-fast (<1 ms) in-process reader for unencrypted .ayz/.asyc & instant ASYE1 detection!
                if (string.IsNullOrEmpty(password))
                {
                    var fast = TryListAsymFast(archivePath, arcBytes);
                    if (fast != null) return fast;
                }
                string cli = FindAsymCli();
                if (cli == null) throw new FileNotFoundException("Asym motoru (asym-cli.exe) bulunamadı.");
                var args = new List<string> { "list", archivePath, "--json" };
                var env = new Dictionary<string, string>();
                if (!string.IsNullOrEmpty(password))
                {
                    args.Add("--password-env");
                    args.Add("ASYM_GUI_PW");
                    env["ASYM_GUI_PW"] = password;
                }
                var res = await RunProcessAsync(cli, args, env, null, ct);
                if (res.Item1 != 0)
                {
                    string err = res.Item3.Trim();
                    if (err.Contains("WRONG_PASSWORD")) throw new UnauthorizedAccessException("WRONG_PASSWORD");
                    if (err.Contains("ENCRYPTED_ARCHIVE")) throw new UnauthorizedAccessException("PASSWORD_REQUIRED");
                    throw new Exception(string.IsNullOrEmpty(err) ? "Arşiv okunamadı." : err);
                }
                var parsed = ParseAsymJsonList(archivePath, arcBytes, res.Item2.Trim());
                parsed.Format = archivePath.EndsWith(".asyc", StringComparison.OrdinalIgnoreCase) ? "ASYC" : "AYZ";
                return parsed;
            }

            if (fmt == "ZIP")
            {
                return await Task.Run(() =>
                {
                    var listing = new ArchiveListing { ArchivePath = archivePath, Format = "ZIP", ArchiveBytes = arcBytes };
                    using (var za = ZipFile.OpenRead(archivePath))
                    {
                        foreach (var e in za.Entries)
                        {
                            bool isDir = e.FullName.EndsWith("/") || e.FullName.EndsWith("\\");
                            string clean = e.FullName.Replace('\\', '/');
                            listing.RawBytes += e.Length;
                            listing.Entries.Add(new ArchiveEntry
                            {
                                FullPath = clean,
                                Name = Path.GetFileName(clean.TrimEnd('/')),
                                Size = e.Length,
                                IsDir = isDir,
                                TypeLabel = ClassifyType(clean, isDir),
                                Modified = e.LastWriteTime.Year > 1980 ? (DateTime?)e.LastWriteTime.LocalDateTime : null
                            });
                        }
                    }
                    return listing;
                }, ct);
            }

            if (fmt == "TAR" || fmt == "TAR.GZ")
            {
                return await Task.Run(() => ListTar(archivePath, fmt == "TAR.GZ", arcBytes), ct);
            }

            if (fmt == "GZ")
            {
                return await Task.Run(() =>
                {
                    var listing = new ArchiveListing { ArchivePath = archivePath, Format = "GZ", ArchiveBytes = arcBytes };
                    string innerName = Path.GetFileNameWithoutExtension(archivePath);
                    if (string.IsNullOrEmpty(innerName)) innerName = "content.bin";
                    long rawLen = 0;
                    using (var fs = File.OpenRead(archivePath))
                    using (var gz = new GZipStream(fs, CompressionMode.Decompress))
                    {
                        byte[] buf = new byte[65536];
                        int n;
                        while ((n = gz.Read(buf, 0, buf.Length)) > 0) rawLen += n;
                    }
                    listing.RawBytes = rawLen;
                    listing.Entries.Add(new ArchiveEntry { FullPath = innerName, Name = innerName, Size = rawLen, IsDir = false, TypeLabel = ClassifyType(innerName, false) });
                    return listing;
                }, ct);
            }

            if (fmt == "7Z")
            {
                string sz = Find7z();
                if (sz == null) throw new Exception("7Z_NOT_INSTALLED");
                var args = new List<string> { "l", "-slt", archivePath };
                if (!string.IsNullOrEmpty(password)) args.Add("-p" + password);
                var res = await RunProcessAsync(sz, args, null, null, ct);
                if (res.Item1 != 0) throw new Exception("7z arşivi okunamadı: " + res.Item3);
                return Parse7zSlt(archivePath, arcBytes, res.Item2);
            }

            if (fmt == "RAR")
            {
                string ur = FindUnrar();
                if (ur == null) throw new Exception("RAR_NOT_INSTALLED");
                var args = new List<string> { "lb", archivePath };
                if (!string.IsNullOrEmpty(password)) args.Add("-p" + password);
                var res = await RunProcessAsync(ur, args, null, null, ct);
                if (res.Item1 != 0) throw new Exception("RAR arşivi okunamadı: " + res.Item3);
                var listing = new ArchiveListing { ArchivePath = archivePath, Format = "RAR", ArchiveBytes = arcBytes };
                foreach (var rawLine in res.Item2.Split(new[] { '\r', '\n' }, StringSplitOptions.RemoveEmptyEntries))
                {
                    string clean = rawLine.Trim().Replace('\\', '/');
                    if (string.IsNullOrEmpty(clean)) continue;
                    bool isDir = clean.EndsWith("/");
                    listing.Entries.Add(new ArchiveEntry
                    {
                        FullPath = clean,
                        Name = Path.GetFileName(clean.TrimEnd('/')),
                        Size = 0,
                        IsDir = isDir,
                        TypeLabel = ClassifyType(clean, isDir)
                    });
                }
                return listing;
            }

            throw new NotSupportedException("Desteklenmeyen format: " + fmt);
        }

        // ==================== PACK ARCHIVE ====================
        public static async Task<double> PackArchiveAsync(
            string destArchive, List<string> sources, string format, string preset,
            string password, int threads, int memLimitMb,
            Action<ProgressInfo> onProgress, CancellationToken ct,
            int recoveryPct = 0, string comment = null, bool lockArchive = false)
        {
            var sw = Stopwatch.StartNew();
            string fmt = (format ?? "AYZ").ToUpperInvariant();

            if (fmt == "AYZ" || fmt == "ASYC")
            {
                string cli = FindAsymCli();
                if (cli == null) throw new FileNotFoundException("Asym motoru bulunamadı.");
                var args = new List<string> { "pack", destArchive };
                string tmpListPath = null;
                bool packStarted = false;
                try
                {
                    ct.ThrowIfCancellationRequested();
                    if (sources.Count > 16 || sources.Sum(path => (long)path.Length) > 3500)
                    {
                        tmpListPath = Path.Combine(Path.GetTempPath(), "asym-pack-src-" + Guid.NewGuid().ToString("N") + ".txt");
                        File.WriteAllLines(tmpListPath, sources, new UTF8Encoding(false));
                        args.Add("--sources-file"); args.Add(tmpListPath);
                    }
                    else
                    {
                        args.AddRange(sources);
                    }
                    args.Add("--preset"); args.Add(preset ?? "balanced");
                    if (threads > 0) { args.Add("--threads"); args.Add(threads.ToString()); }
                    if (memLimitMb >= 256) { args.Add("--mem-limit"); args.Add(memLimitMb.ToString()); }
                    if (recoveryPct > 0) { args.Add("--recovery"); args.Add(recoveryPct.ToString()); }
                    if (!string.IsNullOrEmpty(comment)) { args.Add("--comment"); args.Add(comment); }
                    if (lockArchive) { args.Add("--lock"); }
                    args.Add("--progress");
                    var env = new Dictionary<string, string>();
                    if (!string.IsNullOrEmpty(password))
                    {
                        args.Add("--password-env"); args.Add("ASYM_GUI_PW");
                        env["ASYM_GUI_PW"] = password;
                    }
                    ct.ThrowIfCancellationRequested();
                    if (File.Exists(destArchive)) File.Delete(destArchive);
                    packStarted = true;
                    var res = await RunProcessAsync(cli, args, env, onProgress, ct);
                    if (res.Item1 != 0) throw new Exception(string.IsNullOrWhiteSpace(res.Item3) ? "Sıkıştırma başarısız." : res.Item3.Trim());
                    return sw.Elapsed.TotalSeconds;
                }
                catch
                {
                    if (packStarted)
                    {
                        TryDeleteFile(destArchive);
                        TryDeleteFile(destArchive + ".tmp");
                    }
                    throw;
                }
                finally
                {
                    if (tmpListPath != null) TryDeleteFile(tmpListPath);
                }
            }

            if (fmt == "ZIP")
            {
                await Task.Run(() => PackZip(destArchive, sources, preset == "fast" ? CompressionLevel.Fastest : CompressionLevel.Optimal, onProgress, ct), ct);
                return sw.Elapsed.TotalSeconds;
            }

            if (fmt == "TAR.GZ")
            {
                await Task.Run(() => PackTarGz(destArchive, sources, onProgress, ct), ct);
                return sw.Elapsed.TotalSeconds;
            }

            throw new NotSupportedException("Paketleme formatı desteklenmiyor: " + fmt);
        }

        // ==================== UNPACK ARCHIVE ====================
        public static async Task<double> UnpackArchiveAsync(
            string archivePath, string destDir, string password, int threads,
            Action<ProgressInfo> onProgress, CancellationToken ct)
        {
            string tempMerged = null;
            string workPath = ResolveSplitIfNeeded(archivePath, out tempMerged);
            try { return await UnpackArchiveCoreAsync(workPath, destDir, password, threads, onProgress, ct); }
            finally { TryDeleteFile(tempMerged); }
        }

        private static async Task<double> UnpackArchiveCoreAsync(
            string archivePath, string destDir, string password, int threads,
            Action<ProgressInfo> onProgress, CancellationToken ct)
        {
            var sw = Stopwatch.StartNew();
            string fmt = DetectFormat(archivePath);

            if (fmt == "AYZ" || fmt == "ASYC")
            {
                string cli = FindAsymCli();
                if (cli == null) throw new FileNotFoundException("Asym motoru bulunamadı.");
                bool mergeIntoExisting = Directory.Exists(destDir);
                string unpackTarget = mergeIntoExisting
                    ? Path.Combine(Path.GetTempPath(), "asym-here-" + Guid.NewGuid().ToString("N"))
                    : destDir;
                try
                {
                    var args = new List<string> { "unpack", archivePath, unpackTarget, "--progress" };
                    if (threads > 0) { args.Add("--threads"); args.Add(threads.ToString()); }
                    var env = new Dictionary<string, string>();
                    if (!string.IsNullOrEmpty(password))
                    {
                        args.Add("--password-env"); args.Add("ASYM_GUI_PW");
                        env["ASYM_GUI_PW"] = password;
                    }
                    var res = await RunProcessAsync(cli, args, env, onProgress, ct);
                    if (res.Item1 != 0)
                    {
                        string err = res.Item3.Trim();
                        if (err.Contains("WRONG_PASSWORD")) throw new UnauthorizedAccessException("WRONG_PASSWORD");
                        if (err.Contains("ENCRYPTED_ARCHIVE")) throw new UnauthorizedAccessException("PASSWORD_REQUIRED");
                        throw new Exception(string.IsNullOrEmpty(err) ? "Çıkartma başarısız." : err);
                    }
                    if (mergeIntoExisting)
                    {
                        CopyDirectoryRecursive(unpackTarget, destDir);
                    }
                    return sw.Elapsed.TotalSeconds;
                }
                finally
                {
                    if (mergeIntoExisting)
                    {
                        try { if (Directory.Exists(unpackTarget)) Directory.Delete(unpackTarget, true); } catch { }
                    }
                }
            }

            if (fmt == "ZIP")
            {
                await Task.Run(() => ExtractZip(archivePath, destDir, onProgress, ct), ct);
                return sw.Elapsed.TotalSeconds;
            }

            if (fmt == "TAR" || fmt == "TAR.GZ")
            {
                await Task.Run(() => ExtractTar(archivePath, fmt == "TAR.GZ", destDir, onProgress, ct), ct);
                return sw.Elapsed.TotalSeconds;
            }

            if (fmt == "GZ")
            {
                await Task.Run(() =>
                {
                    Directory.CreateDirectory(destDir);
                    string outName = Path.GetFileNameWithoutExtension(archivePath);
                    if (string.IsNullOrEmpty(outName)) outName = "output.bin";
                    using (var fs = File.OpenRead(archivePath))
                    using (var gz = new GZipStream(fs, CompressionMode.Decompress))
                    using (var dst = File.Create(Path.Combine(destDir, outName)))
                        gz.CopyTo(dst);
                }, ct);
                return sw.Elapsed.TotalSeconds;
            }

            if (fmt == "7Z")
            {
                string sz = Find7z();
                if (sz == null) throw new Exception("7Z_NOT_INSTALLED");
                Directory.CreateDirectory(destDir);
                var args = new List<string> { "x", archivePath, "-o" + destDir, "-y" };
                if (!string.IsNullOrEmpty(password)) args.Add("-p" + password);
                var res = await RunProcessAsync(sz, args, null, null, ct);
                if (res.Item1 != 0) throw new Exception("7z çıkartma hatası: " + res.Item3);
                return sw.Elapsed.TotalSeconds;
            }

            if (fmt == "RAR")
            {
                string ur = FindUnrar();
                if (ur == null) throw new Exception("RAR_NOT_INSTALLED");
                Directory.CreateDirectory(destDir);
                var args = new List<string> { "x", "-y", archivePath, destDir.TrimEnd('\\') + "\\" };
                if (!string.IsNullOrEmpty(password)) args.Add("-p" + password);
                var res = await RunProcessAsync(ur, args, null, null, ct);
                if (res.Item1 != 0) throw new Exception("RAR çıkartma hatası: " + res.Item3);
                return sw.Elapsed.TotalSeconds;
            }

            throw new NotSupportedException("Desteklenmeyen format: " + fmt);
        }

        // ==================== EXTRACT SINGLE FILE (PREVIEW / SELECTIVE) ====================
        public static async Task ExtractSingleFileAsync(string archivePath, string memberPath, string destFile, string password, CancellationToken ct)
        {
            string fmt = DetectFormat(archivePath);
            Directory.CreateDirectory(Path.GetDirectoryName(Path.GetFullPath(destFile)));
            if (File.Exists(destFile)) File.Delete(destFile);

            if (fmt == "AYZ" || fmt == "ASYC")
            {
                string cli = FindAsymCli();
                if (cli == null) throw new FileNotFoundException("Asym motoru bulunamadı.");
                var args = new List<string> { "extract-file", archivePath, memberPath, destFile };
                var env = new Dictionary<string, string>();
                if (!string.IsNullOrEmpty(password))
                {
                    args.Add("--password-env"); args.Add("ASYM_GUI_PW");
                    env["ASYM_GUI_PW"] = password;
                }
                var res = await RunProcessAsync(cli, args, env, null, ct);
                if (res.Item1 != 0) throw new Exception(res.Item3.Trim());
                return;
            }

            if (fmt == "ZIP")
            {
                await Task.Run(() =>
                {
                    using (var za = ZipFile.OpenRead(archivePath))
                    {
                        var ent = za.Entries.FirstOrDefault(e => e.FullName.Replace('\\', '/') == memberPath);
                        if (ent == null) throw new FileNotFoundException("Üye bulunamadı: " + memberPath);
                        ent.ExtractToFile(destFile, true);
                    }
                }, ct);
                return;
            }

            // Fallback: extract to temp and copy target
            string tmp = Path.Combine(Path.GetTempPath(), "asym-sel-" + Guid.NewGuid().ToString("N"));
            try
            {
                await UnpackArchiveAsync(archivePath, tmp, password, 0, null, ct);
                string src = SafeJoin(tmp, memberPath);
                if (!File.Exists(src)) throw new FileNotFoundException("Dosya bulunamadı: " + memberPath);
                File.Copy(src, destFile, true);
            }
            finally
            {
                try { if (Directory.Exists(tmp)) Directory.Delete(tmp, true); } catch { }
            }
        }

        // ==================== SELECTIVE EXTRACT (FILES & SUBFOLDERS) ====================
        public static async Task<List<string>> ExtractSelectedEntriesAsync(
            string archivePath, List<string> memberPaths, string stripPrefix, string destDir,
            string password, Action<ProgressInfo> onProgress, CancellationToken ct)
        {
            var topExtracted = new List<string>();
            if (memberPaths == null || memberPaths.Count == 0) return topExtracted;
            Directory.CreateDirectory(destDir);

            string normStrip = (stripPrefix ?? "").Replace('\\', '/').Trim('/');
            if (!string.IsNullOrEmpty(normStrip)) normStrip += "/";
            string fmt = DetectFormat(archivePath);

            // Fast single-file path for .ayz/.asyc
            if ((fmt == "AYZ" || fmt == "ASYC") && memberPaths.Count == 1 && !memberPaths[0].EndsWith("/"))
            {
                string mp = memberPaths[0].Replace('\\', '/').TrimStart('/');
                string rel = (!string.IsNullOrEmpty(normStrip) && mp.StartsWith(normStrip, StringComparison.OrdinalIgnoreCase))
                    ? mp.Substring(normStrip.Length) : Path.GetFileName(mp);
                string dst = SafeJoin(destDir, rel);
                await ExtractSingleFileAsync(archivePath, mp, dst, password, ct);
                topExtracted.Add(dst);
                return topExtracted;
            }

            // Fast native selective path for ZIP
            if (fmt == "ZIP")
            {
                await Task.Run(() =>
                {
                    var normSel = memberPaths.Select(p => p.Replace('\\', '/').TrimStart('/')).ToList();
                    var seenTop = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                    using (var za = ZipFile.OpenRead(archivePath))
                    {
                        foreach (var e in za.Entries)
                        {
                            ct.ThrowIfCancellationRequested();
                            string ep = e.FullName.Replace('\\', '/').TrimStart('/');
                            bool matched = false;
                            foreach (var sel in normSel)
                            {
                                if (sel.EndsWith("/"))
                                {
                                    if (ep.StartsWith(sel, StringComparison.OrdinalIgnoreCase)) { matched = true; break; }
                                }
                                else if (string.Equals(ep, sel, StringComparison.OrdinalIgnoreCase))
                                {
                                    matched = true; break;
                                }
                            }
                            if (!matched) continue;
                            string rel = (!string.IsNullOrEmpty(normStrip) && ep.StartsWith(normStrip, StringComparison.OrdinalIgnoreCase))
                                ? ep.Substring(normStrip.Length) : ep;
                            if (string.IsNullOrEmpty(rel)) continue;
                            string dst = SafeJoin(destDir, rel);
                            if (ep.EndsWith("/"))
                            {
                                Directory.CreateDirectory(dst);
                            }
                            else
                            {
                                Directory.CreateDirectory(Path.GetDirectoryName(dst));
                                e.ExtractToFile(dst, true);
                            }
                            string firstSeg = rel.Split('/')[0];
                            string topFull = Path.Combine(destDir, firstSeg);
                            if (seenTop.Add(topFull)) topExtracted.Add(topFull);
                        }
                    }
                }, ct);
                return topExtracted;
            }

            // General selective path (AYZ multi-item / TAR / 7Z / RAR): unpack once to temp & copy selected items
            string tmp = Path.Combine(Path.GetTempPath(), "asym-sel-" + Guid.NewGuid().ToString("N"));
            try
            {
                await UnpackArchiveAsync(archivePath, tmp, password, 0, onProgress, ct);
                var seenTop = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                foreach (var rawMp in memberPaths)
                {
                    ct.ThrowIfCancellationRequested();
                    string mp = rawMp.Replace('\\', '/').TrimStart('/');
                    bool isDirSel = mp.EndsWith("/");
                    string cleanMp = mp.TrimEnd('/');
                    string src = SafeJoin(tmp, cleanMp);
                    string rel = (!string.IsNullOrEmpty(normStrip) && cleanMp.StartsWith(normStrip, StringComparison.OrdinalIgnoreCase))
                        ? cleanMp.Substring(normStrip.Length) : Path.GetFileName(cleanMp);
                    if (string.IsNullOrEmpty(rel)) rel = Path.GetFileName(cleanMp);
                    string dst = SafeJoin(destDir, rel);

                    if (isDirSel || Directory.Exists(src))
                    {
                        if (Directory.Exists(src))
                        {
                            CopyDirectoryRecursive(src, dst);
                            if (seenTop.Add(dst)) topExtracted.Add(dst);
                        }
                    }
                    else if (File.Exists(src))
                    {
                        Directory.CreateDirectory(Path.GetDirectoryName(dst));
                        File.Copy(src, dst, true);
                        if (seenTop.Add(dst)) topExtracted.Add(dst);
                    }
                }
                return topExtracted;
            }
            finally
            {
                try { if (Directory.Exists(tmp)) Directory.Delete(tmp, true); } catch { }
            }
        }

        // ==================== EDIT EXISTING ARCHIVE (ADD / DELETE IN-PLACE) ====================
        public static bool CanEditArchive(string archivePath)
        {
            if (string.IsNullOrEmpty(archivePath)) return false;
            if (archivePath.EndsWith(".001", StringComparison.OrdinalIgnoreCase)) return false;
            string fmt = DetectFormat(archivePath);
            return fmt == "AYZ" || fmt == "ASYC" || fmt == "ZIP";
        }

        public static async Task AddEntriesToArchiveAsync(
            string archivePath, List<string> localPaths, string targetSubDir, string password,
            Action<ProgressInfo> onProgress, CancellationToken ct,
            Dictionary<string, string> renameMap = null)
        {
            if (localPaths == null || localPaths.Count == 0) return;
            string fmt = DetectFormat(archivePath);
            string sub = (targetSubDir ?? "").Replace('\\', '/').Trim('/');

            if (fmt == "ZIP")
            {
                await Task.Run(() =>
                {
                    using (var za = ZipFile.Open(archivePath, ZipArchiveMode.Update))
                    {
                        foreach (var src in localPaths)
                        {
                            ct.ThrowIfCancellationRequested();
                            string mapped = null;
                            if (renameMap != null && renameMap.TryGetValue(src, out mapped))
                            {
                                if (string.IsNullOrEmpty(mapped)) continue; // Skip
                            }
                            string topName = !string.IsNullOrEmpty(mapped) ? mapped : Path.GetFileName(src.TrimEnd('\\', '/'));
                            var subItems = new List<Tuple<string, string, long, bool>>();
                            if (File.Exists(src))
                                subItems.Add(Tuple.Create(src, topName, new FileInfo(src).Length, false));
                            else if (Directory.Exists(src))
                                WalkDir(src, topName, subItems);

                            foreach (var f in subItems)
                            {
                                ct.ThrowIfCancellationRequested();
                                string entryName = string.IsNullOrEmpty(sub) ? f.Item2 : (sub + "/" + f.Item2);
                                entryName = entryName.Replace('\\', '/').TrimStart('/');
                                var old = za.Entries.FirstOrDefault(e => string.Equals(e.FullName.Replace('\\', '/'), entryName, StringComparison.OrdinalIgnoreCase));
                                if (old != null) old.Delete();
                                if (f.Item4) za.CreateEntry(entryName.TrimEnd('/') + "/");
                                else za.CreateEntryFromFile(f.Item1, entryName, CompressionLevel.Optimal);
                            }
                        }
                    }
                }, ct);
                return;
            }

            if (fmt == "AYZ" || fmt == "ASYC")
            {
                var meta = await GetArchiveMetaAsync(archivePath, ct);
                if (meta.Locked) throw new InvalidOperationException("Bu arşiv kilitli (salt-okunur) olduğu için değiştirilemez.");
                string tmp = Path.Combine(Path.GetTempPath(), "asym-edit-" + Guid.NewGuid().ToString("N"));
                string tmpArc = archivePath + ".tmp_edit";
                try
                {
                    await UnpackArchiveAsync(archivePath, tmp, password, 0, p =>
                    {
                        if (onProgress != null) onProgress(new ProgressInfo { Stage = "unpack", DoneBytes = p.DoneBytes, TotalBytes = p.TotalBytes, Percent = p.Percent * 0.35, SpeedMBps = p.SpeedMBps, ElapsedSec = p.ElapsedSec });
                    }, ct);

                    string destSub = string.IsNullOrEmpty(sub) ? tmp : SafeJoin(tmp, sub);
                    Directory.CreateDirectory(destSub);
                    foreach (var src in localPaths)
                    {
                        ct.ThrowIfCancellationRequested();
                        string mapped = null;
                        if (renameMap != null && renameMap.TryGetValue(src, out mapped))
                        {
                            if (string.IsNullOrEmpty(mapped)) continue; // Skip
                        }
                        string targetName = !string.IsNullOrEmpty(mapped) ? mapped : Path.GetFileName(src.TrimEnd('\\', '/'));
                        if (File.Exists(src))
                            File.Copy(src, Path.Combine(destSub, targetName), true);
                        else if (Directory.Exists(src))
                            CopyDirectoryRecursive(src, Path.Combine(destSub, targetName));
                    }

                    var roots = Directory.GetFileSystemEntries(tmp).ToList();
                    if (roots.Count == 0) throw new Exception("Arşiv boş bırakılamaz.");
                    if (File.Exists(tmpArc)) File.Delete(tmpArc);

                    await PackArchiveAsync(tmpArc, roots, "AYZ", "balanced", password, 0, 0, p =>
                    {
                        if (onProgress != null) onProgress(new ProgressInfo { Stage = "pack", DoneBytes = p.DoneBytes, TotalBytes = p.TotalBytes, Percent = 35.0 + p.Percent * 0.55, SpeedMBps = p.SpeedMBps, ElapsedSec = p.ElapsedSec });
                    }, ct, meta.HasRecovery ? meta.RecoveryPct : 0, meta.Comment, false);

                    await TestArchiveAsync(tmpArc, password, 0, null, ct);
                    ReplaceFileAtomic(tmpArc, archivePath);
                }
                finally
                {
                    TryDeleteFile(tmpArc);
                    try { if (Directory.Exists(tmp)) Directory.Delete(tmp, true); } catch { }
                }
                return;
            }

            throw new NotSupportedException("Bu arşiv biçimi yerinde düzenlemeyi desteklemiyor: " + fmt);
        }

        public static async Task DeleteEntriesFromArchiveAsync(
            string archivePath, List<string> memberPaths, string password,
            Action<ProgressInfo> onProgress, CancellationToken ct)
        {
            if (memberPaths == null || memberPaths.Count == 0) return;
            string fmt = DetectFormat(archivePath);
            var normSel = memberPaths.Select(p => p.Replace('\\', '/').TrimStart('/')).ToList();

            if (fmt == "ZIP")
            {
                await Task.Run(() =>
                {
                    using (var za = ZipFile.Open(archivePath, ZipArchiveMode.Update))
                    {
                        var toDel = new List<ZipArchiveEntry>();
                        foreach (var e in za.Entries)
                        {
                            string ep = e.FullName.Replace('\\', '/').TrimStart('/');
                            foreach (var sel in normSel)
                            {
                                if (sel.EndsWith("/"))
                                {
                                    if (ep.StartsWith(sel, StringComparison.OrdinalIgnoreCase)) { toDel.Add(e); break; }
                                }
                                else if (string.Equals(ep, sel, StringComparison.OrdinalIgnoreCase))
                                {
                                    toDel.Add(e); break;
                                }
                            }
                        }
                        foreach (var e in toDel) e.Delete();
                    }
                }, ct);
                return;
            }

            if (fmt == "AYZ" || fmt == "ASYC")
            {
                var meta = await GetArchiveMetaAsync(archivePath, ct);
                if (meta.Locked) throw new InvalidOperationException("Bu arşiv kilitli (salt-okunur) olduğu için silme yapılamaz.");
                string tmp = Path.Combine(Path.GetTempPath(), "asym-del-" + Guid.NewGuid().ToString("N"));
                string tmpArc = archivePath + ".tmp_del";
                try
                {
                    await UnpackArchiveAsync(archivePath, tmp, password, 0, p =>
                    {
                        if (onProgress != null) onProgress(new ProgressInfo { Stage = "unpack", DoneBytes = p.DoneBytes, TotalBytes = p.TotalBytes, Percent = p.Percent * 0.35, SpeedMBps = p.SpeedMBps, ElapsedSec = p.ElapsedSec });
                    }, ct);

                    foreach (var sel in normSel)
                    {
                        string clean = sel.TrimEnd('/');
                        string target = SafeJoin(tmp, clean);
                        if (Directory.Exists(target)) Directory.Delete(target, true);
                        else if (File.Exists(target)) File.Delete(target);
                    }

                    var roots = Directory.GetFileSystemEntries(tmp).ToList();
                    if (roots.Count == 0) throw new Exception("Arşivdeki son dosya silinemez — arşiv tamamen boş kalır.");
                    if (File.Exists(tmpArc)) File.Delete(tmpArc);

                    await PackArchiveAsync(tmpArc, roots, "AYZ", "balanced", password, 0, 0, p =>
                    {
                        if (onProgress != null) onProgress(new ProgressInfo { Stage = "pack", DoneBytes = p.DoneBytes, TotalBytes = p.TotalBytes, Percent = 35.0 + p.Percent * 0.55, SpeedMBps = p.SpeedMBps, ElapsedSec = p.ElapsedSec });
                    }, ct);

                    await TestArchiveAsync(tmpArc, password, 0, null, ct);
                    ReplaceFileAtomic(tmpArc, archivePath);
                }
                finally
                {
                    TryDeleteFile(tmpArc);
                    try { if (Directory.Exists(tmp)) Directory.Delete(tmp, true); } catch { }
                }
                return;
            }

            throw new NotSupportedException("Bu arşiv biçimi yerinde silmeyi desteklemiyor: " + fmt);
        }

        public static void CopyDirectoryRecursive(string srcDir, string dstDir)
        {
            Directory.CreateDirectory(dstDir);
            foreach (var f in Directory.GetFiles(srcDir))
                File.Copy(f, Path.Combine(dstDir, Path.GetFileName(f)), true);
            foreach (var d in Directory.GetDirectories(srcDir))
                CopyDirectoryRecursive(d, Path.Combine(dstDir, Path.GetFileName(d)));
        }

        private static void ReplaceFileAtomic(string tempFile, string destFile)
        {
            if (File.Exists(destFile))
            {
                string bak = destFile + ".bak_tmp";
                try
                {
                    if (File.Exists(bak)) File.Delete(bak);
                    File.Replace(tempFile, destFile, bak);
                    TryDeleteFile(bak);
                    return;
                }
                catch
                {
                    File.Delete(destFile);
                }
            }
            File.Move(tempFile, destFile);
        }

        // ==================== TEST INTEGRITY ====================
        public static async Task<double> TestArchiveAsync(string archivePath, string password, int threads, Action<ProgressInfo> onProgress, CancellationToken ct)
        {
            string tempMerged = null;
            string workPath = ResolveSplitIfNeeded(archivePath, out tempMerged);
            try { return await TestArchiveCoreAsync(workPath, password, threads, onProgress, ct); }
            finally { TryDeleteFile(tempMerged); }
        }

        private static async Task<double> TestArchiveCoreAsync(string archivePath, string password, int threads, Action<ProgressInfo> onProgress, CancellationToken ct)
        {
            var sw = Stopwatch.StartNew();
            string fmt = DetectFormat(archivePath);
            if (fmt == "AYZ" || fmt == "ASYC")
            {
                string cli = FindAsymCli();
                if (cli == null) throw new FileNotFoundException("Asym motoru bulunamadı.");
                var args = new List<string> { "test", archivePath, "--progress" };
                if (threads > 0) { args.Add("--threads"); args.Add(threads.ToString()); }
                var env = new Dictionary<string, string>();
                if (!string.IsNullOrEmpty(password))
                {
                    args.Add("--password-env"); args.Add("ASYM_GUI_PW");
                    env["ASYM_GUI_PW"] = password;
                }
                var res = await RunProcessAsync(cli, args, env, onProgress, ct);
                if (res.Item1 != 0)
                {
                    string err = res.Item3.Trim();
                    if (err.Contains("WRONG_PASSWORD")) throw new UnauthorizedAccessException("WRONG_PASSWORD");
                    if (err.Contains("ENCRYPTED_ARCHIVE")) throw new UnauthorizedAccessException("PASSWORD_REQUIRED");
                    throw new Exception(err);
                }
                return sw.Elapsed.TotalSeconds;
            }

            if (fmt == "ZIP")
            {
                await Task.Run(() =>
                {
                    using (var za = ZipFile.OpenRead(archivePath))
                    {
                        byte[] buf = new byte[65536];
                        foreach (var e in za.Entries)
                        {
                            ct.ThrowIfCancellationRequested();
                            if (e.FullName.EndsWith("/")) continue;
                            using (var s = e.Open()) while (s.Read(buf, 0, buf.Length) > 0) { }
                        }
                    }
                }, ct);
                return sw.Elapsed.TotalSeconds;
            }

            string tmp = Path.Combine(Path.GetTempPath(), "asym-tst-" + Guid.NewGuid().ToString("N"));
            try
            {
                await UnpackArchiveAsync(archivePath, tmp, password, threads, onProgress, ct);
                return sw.Elapsed.TotalSeconds;
            }
            finally
            {
                try { if (Directory.Exists(tmp)) Directory.Delete(tmp, true); } catch { }
            }
        }

        // ==================== CONVERT TO ASYM ====================
        public static async Task<ConvertResult> ConvertToAsymAsync(
            string srcArchive, string destAsyc, string preset, string srcPassword, string dstPassword,
            int threads, Action<ProgressInfo> onProgress, CancellationToken ct, int recoveryPct = 0)
        {
            var sw = Stopwatch.StartNew();
            long oldBytes = new FileInfo(srcArchive).Length;
            string tmp = Path.Combine(Path.GetTempPath(), "asym-conv-" + Guid.NewGuid().ToString("N"));
            try
            {
                await UnpackArchiveAsync(srcArchive, tmp, srcPassword, threads, p =>
                {
                    if (onProgress != null) onProgress(new ProgressInfo { Stage = "unpack", DoneBytes = p.DoneBytes, TotalBytes = p.TotalBytes, Percent = p.Percent * 0.4, SpeedMBps = p.SpeedMBps, ElapsedSec = sw.Elapsed.TotalSeconds });
                }, ct);

                var topItems = Directory.GetFileSystemEntries(tmp).ToList();
                if (topItems.Count == 0) throw new Exception("Kaynak arşiv boş.");
                await PackArchiveAsync(destAsyc, topItems, "AYZ", preset, dstPassword, threads, 0, p =>
                {
                    if (onProgress != null) onProgress(new ProgressInfo { Stage = "pack", DoneBytes = p.DoneBytes, TotalBytes = p.TotalBytes, Percent = 40.0 + p.Percent * 0.6, SpeedMBps = p.SpeedMBps, ElapsedSec = sw.Elapsed.TotalSeconds });
                }, ct, recoveryPct);

                return new ConvertResult
                {
                    OldBytes = oldBytes,
                    NewBytes = new FileInfo(destAsyc).Length,
                    ElapsedSec = sw.Elapsed.TotalSeconds
                };
            }
            finally
            {
                try { if (Directory.Exists(tmp)) Directory.Delete(tmp, true); } catch { }
            }
        }

        // ==================== NATIVE ZIP HELPERS ====================
        private static void PackZip(string destZip, List<string> sources, CompressionLevel level, Action<ProgressInfo> onProgress, CancellationToken ct)
        {
            if (File.Exists(destZip)) File.Delete(destZip);
            var files = CollectFiles(sources);
            long total = files.Sum(f => f.Item3);
            long done = 0;
            var sw = Stopwatch.StartNew();
            using (var za = ZipFile.Open(destZip, ZipArchiveMode.Create))
            {
                foreach (var f in files)
                {
                    ct.ThrowIfCancellationRequested();
                    if (f.Item4)
                    {
                        za.CreateEntry(f.Item2.TrimEnd('/') + "/");
                    }
                    else
                    {
                        za.CreateEntryFromFile(f.Item1, f.Item2, level);
                        done += f.Item3;
                        if (onProgress != null) onProgress(new ProgressInfo { Stage = "pack", DoneBytes = done, TotalBytes = Math.Max(1, total), Percent = total > 0 ? done * 100.0 / total : 100.0, SpeedMBps = (done / 1048576.0) / Math.Max(0.01, sw.Elapsed.TotalSeconds), ElapsedSec = sw.Elapsed.TotalSeconds });
                    }
                }
            }
        }

        private static void ExtractZip(string zipPath, string destDir, Action<ProgressInfo> onProgress, CancellationToken ct)
        {
            Directory.CreateDirectory(destDir);
            using (var za = ZipFile.OpenRead(zipPath))
            {
                long total = za.Entries.Sum(e => e.Length);
                long done = 0;
                var sw = Stopwatch.StartNew();
                foreach (var e in za.Entries)
                {
                    ct.ThrowIfCancellationRequested();
                    string target = SafeJoin(destDir, e.FullName);
                    if (e.FullName.EndsWith("/") || e.FullName.EndsWith("\\"))
                    {
                        Directory.CreateDirectory(target);
                    }
                    else
                    {
                        Directory.CreateDirectory(Path.GetDirectoryName(target));
                        e.ExtractToFile(target, true);
                        done += e.Length;
                        if (onProgress != null) onProgress(new ProgressInfo { Stage = "unpack", DoneBytes = done, TotalBytes = Math.Max(1, total), Percent = total > 0 ? done * 100.0 / total : 100.0, SpeedMBps = (done / 1048576.0) / Math.Max(0.01, sw.Elapsed.TotalSeconds), ElapsedSec = sw.Elapsed.TotalSeconds });
                    }
                }
            }
        }

        // ==================== PURE-C# POSIX TAR / TAR.GZ ====================
        private static ArchiveListing ListTar(string path, bool gzipped, long arcBytes)
        {
            var listing = new ArchiveListing { ArchivePath = path, Format = gzipped ? "TAR.GZ" : "TAR", ArchiveBytes = arcBytes };
            using (var fs = File.OpenRead(path))
            using (Stream st = gzipped ? (Stream)new GZipStream(fs, CompressionMode.Decompress) : fs)
            {
                byte[] hdr = new byte[512];
                string longName = null;
                while (ReadExact(st, hdr, 512) == 512)
                {
                    if (hdr.All(b => b == 0)) break;
                    string name = ReadTarString(hdr, 0, 100);
                    string prefix = ReadTarString(hdr, 345, 155);
                    if (!string.IsNullOrEmpty(prefix)) name = prefix + "/" + name;
                    long size = ReadTarOctal(hdr, 124, 12);
                    byte typeFlag = hdr[156];
                    if (typeFlag == (byte)'L')
                    {
                        byte[] nb = new byte[size];
                        ReadExact(st, nb, (int)size);
                        SkipTarPad(st, size);
                        longName = Encoding.UTF8.GetString(nb).TrimEnd('\0');
                        continue;
                    }
                    if (longName != null) { name = longName; longName = null; }
                    bool isDir = typeFlag == (byte)'5' || name.EndsWith("/");
                    if (typeFlag == 0 || typeFlag == (byte)'0' || typeFlag == (byte)'5')
                    {
                        string clean = name.Replace('\\', '/').TrimStart('/');
                        long mt = ReadTarOctal(hdr, 136, 12);
                        DateTime? mdt = null;
                        if (mt > 0 && mt < 4102444800L)
                            try { mdt = new DateTime(1970, 1, 1, 0, 0, 0, DateTimeKind.Utc).AddSeconds(mt).ToLocalTime(); } catch { }
                        listing.RawBytes += size;
                        listing.Entries.Add(new ArchiveEntry
                        {
                            FullPath = clean,
                            Name = Path.GetFileName(clean.TrimEnd('/')),
                            Size = size,
                            IsDir = isDir,
                            TypeLabel = ClassifyType(clean, isDir),
                            Modified = mdt
                        });
                    }
                    SkipStream(st, size);
                    SkipTarPad(st, size);
                }
            }
            return listing;
        }

        private static void ExtractTar(string path, bool gzipped, string destDir, Action<ProgressInfo> onProgress, CancellationToken ct)
        {
            Directory.CreateDirectory(destDir);
            using (var fs = File.OpenRead(path))
            using (Stream st = gzipped ? (Stream)new GZipStream(fs, CompressionMode.Decompress) : fs)
            {
                byte[] hdr = new byte[512];
                byte[] buf = new byte[65536];
                string longName = null;
                long done = 0;
                var sw = Stopwatch.StartNew();
                while (ReadExact(st, hdr, 512) == 512)
                {
                    ct.ThrowIfCancellationRequested();
                    if (hdr.All(b => b == 0)) break;
                    string name = ReadTarString(hdr, 0, 100);
                    string prefix = ReadTarString(hdr, 345, 155);
                    if (!string.IsNullOrEmpty(prefix)) name = prefix + "/" + name;
                    long size = ReadTarOctal(hdr, 124, 12);
                    byte typeFlag = hdr[156];
                    if (typeFlag == (byte)'L')
                    {
                        byte[] nb = new byte[size];
                        ReadExact(st, nb, (int)size);
                        SkipTarPad(st, size);
                        longName = Encoding.UTF8.GetString(nb).TrimEnd('\0');
                        continue;
                    }
                    if (longName != null) { name = longName; longName = null; }
                    if (typeFlag == (byte)'5' || name.EndsWith("/"))
                    {
                        string dirTarget = SafeJoin(destDir, name);
                        Directory.CreateDirectory(dirTarget);
                        SkipStream(st, size);
                    }
                    else if (typeFlag == 0 || typeFlag == (byte)'0')
                    {
                        string fileTarget = SafeJoin(destDir, name);
                        Directory.CreateDirectory(Path.GetDirectoryName(fileTarget));
                        using (var outFs = File.Create(fileTarget))
                        {
                            long rem = size;
                            while (rem > 0)
                            {
                                int want = (int)Math.Min(buf.Length, rem);
                                int got = st.Read(buf, 0, want);
                                if (got <= 0) throw new EndOfStreamException("Kesik TAR arşivi.");
                                outFs.Write(buf, 0, got);
                                rem -= got;
                                done += got;
                            }
                        }
                        if (onProgress != null) onProgress(new ProgressInfo { Stage = "unpack", DoneBytes = done, TotalBytes = done, Percent = 50, SpeedMBps = (done / 1048576.0) / Math.Max(0.01, sw.Elapsed.TotalSeconds), ElapsedSec = sw.Elapsed.TotalSeconds });
                    }
                    else
                    {
                        SkipStream(st, size);
                    }
                    SkipTarPad(st, size);
                }
            }
        }

        private static void PackTarGz(string destTarGz, List<string> sources, Action<ProgressInfo> onProgress, CancellationToken ct)
        {
            if (File.Exists(destTarGz)) File.Delete(destTarGz);
            var files = CollectFiles(sources);
            long total = files.Sum(f => f.Item3);
            long done = 0;
            var sw = Stopwatch.StartNew();
            using (var fs = File.Create(destTarGz))
            using (var gz = new GZipStream(fs, CompressionLevel.Optimal))
            {
                foreach (var f in files)
                {
                    ct.ThrowIfCancellationRequested();
                    string rel = f.Item2.Replace('\\', '/');
                    byte[] nameBytes = Encoding.UTF8.GetBytes(rel);
                    if (nameBytes.Length > 99)
                    {
                        WriteTarHeader(gz, "././@LongLink", nameBytes.Length + 1, (byte)'L');
                        gz.Write(nameBytes, 0, nameBytes.Length);
                        gz.WriteByte(0);
                        WriteTarPad(gz, nameBytes.Length + 1);
                    }
                    if (f.Item4)
                    {
                        WriteTarHeader(gz, rel.TrimEnd('/') + "/", 0, (byte)'5');
                    }
                    else
                    {
                        WriteTarHeader(gz, rel, f.Item3, (byte)'0');
                        using (var rf = File.OpenRead(f.Item1))
                        {
                            rf.CopyTo(gz);
                        }
                        WriteTarPad(gz, f.Item3);
                        done += f.Item3;
                        if (onProgress != null) onProgress(new ProgressInfo { Stage = "pack", DoneBytes = done, TotalBytes = Math.Max(1, total), Percent = total > 0 ? done * 100.0 / total : 100.0, SpeedMBps = (done / 1048576.0) / Math.Max(0.01, sw.Elapsed.TotalSeconds), ElapsedSec = sw.Elapsed.TotalSeconds });
                    }
                }
                byte[] eof = new byte[1024];
                gz.Write(eof, 0, eof.Length);
            }
        }

        private static void WriteTarHeader(Stream st, string name, long size, byte typeFlag)
        {
            byte[] h = new byte[512];
            byte[] nb = Encoding.UTF8.GetBytes(name);
            Array.Copy(nb, 0, h, 0, Math.Min(nb.Length, 99));
            WriteAscii(h, 100, typeFlag == (byte)'5' ? "0000755\0" : "0000644\0");
            WriteAscii(h, 108, "0000000\0");
            WriteAscii(h, 116, "0000000\0");
            WriteAscii(h, 124, Convert.ToString(size, 8).PadLeft(11, '0') + "\0");
            long unix = (long)(DateTime.UtcNow - new DateTime(1970, 1, 1)).TotalSeconds;
            WriteAscii(h, 136, Convert.ToString(unix, 8).PadLeft(11, '0') + "\0");
            for (int i = 148; i < 156; i++) h[i] = (byte)' ';
            h[156] = typeFlag;
            WriteAscii(h, 257, "ustar\0");
            WriteAscii(h, 263, "00");
            int sum = 0;
            for (int i = 0; i < 512; i++) sum += h[i];
            WriteAscii(h, 148, Convert.ToString(sum, 8).PadLeft(6, '0') + "\0 ");
            st.Write(h, 0, 512);
        }

        private static void WriteAscii(byte[] b, int off, string s) { var a = Encoding.ASCII.GetBytes(s); Array.Copy(a, 0, b, off, a.Length); }
        private static void WriteTarPad(Stream st, long size) { int r = (int)(size % 512); if (r > 0) { byte[] p = new byte[512 - r]; st.Write(p, 0, p.Length); } }
        private static int ReadExact(Stream s, byte[] b, int n) { int g = 0; while (g < n) { int r = s.Read(b, g, n - g); if (r <= 0) break; g += r; } return g; }
        private static void SkipStream(Stream s, long n) { byte[] tmp = new byte[8192]; while (n > 0) { int r = s.Read(tmp, 0, (int)Math.Min(tmp.Length, n)); if (r <= 0) break; n -= r; } }
        private static void SkipTarPad(Stream s, long size) { long r = size % 512; if (r > 0) SkipStream(s, 512 - r); }
        private static string ReadTarString(byte[] b, int off, int len) { int e = 0; while (e < len && b[off + e] != 0) e++; return Encoding.UTF8.GetString(b, off, e); }
        private static long ReadTarOctal(byte[] b, int off, int len) { string s = ReadTarString(b, off, len).Trim(); if (string.IsNullOrEmpty(s)) return 0; long v = 0; foreach (char c in s) if (c >= '0' && c <= '7') v = (v << 3) + (c - '0'); return v; }

        private static List<Tuple<string, string, long, bool>> CollectFiles(List<string> sources)
        {
            var list = new List<Tuple<string, string, long, bool>>();
            foreach (var src in sources)
            {
                if (File.Exists(src))
                {
                    list.Add(Tuple.Create(src, Path.GetFileName(src), new FileInfo(src).Length, false));
                }
                else if (Directory.Exists(src))
                {
                    string rootName = Path.GetFileName(src.TrimEnd('\\', '/'));
                    WalkDir(src, rootName, list);
                }
            }
            return list;
        }

        private static void WalkDir(string dir, string rel, List<Tuple<string, string, long, bool>> list)
        {
            var ents = Directory.GetFileSystemEntries(dir);
            if (ents.Length == 0)
            {
                list.Add(Tuple.Create(dir, rel + "/", 0L, true));
                return;
            }
            foreach (var f in Directory.GetFiles(dir))
                list.Add(Tuple.Create(f, rel + "/" + Path.GetFileName(f), new FileInfo(f).Length, false));
            foreach (var d in Directory.GetDirectories(dir))
                WalkDir(d, rel + "/" + Path.GetFileName(d), list);
        }

                // ==================== SUB-MILLISECOND IN-PROCESS .AYZ/.ASYC LISTER ====================
        public static ArchiveListing TryListAsymFast(string archivePath, long arcBytes)
        {
            try
            {
                using (var fs = File.OpenRead(archivePath))
                {
                    byte[] hdr = new byte[16];
                    if (fs.Read(hdr, 0, 16) < 16) return null;
                    string magic8 = Encoding.ASCII.GetString(hdr, 0, 8);
                    string fmtLabel = archivePath.EndsWith(".asyc", StringComparison.OrdinalIgnoreCase) ? "ASYC" : "AYZ";

                    // Instant encrypted archive detection (ASYE1) without spawning CLI!
                    if (magic8 == "ASYE1\0\0\0")
                    {
                        return new ArchiveListing { ArchivePath = archivePath, Format = fmtLabel, IsEncrypted = true, ArchiveBytes = arcBytes, RawBytes = 0 };
                    }
                    // APEB2 single-binary archive
                    if (magic8.StartsWith("APEB2"))
                    {
                        var l = new ArchiveListing { ArchivePath = archivePath, Format = fmtLabel, ArchiveBytes = arcBytes };
                        string bn = Path.GetFileNameWithoutExtension(archivePath);
                        l.Entries.Add(new ArchiveEntry { FullPath = bn, Name = bn, Size = arcBytes, IsDir = false, TypeLabel = "BIN" });
                        return l;
                    }
                    // Standard PURE/PUGR archive header: [0..8] magic, [8..12] cap, [12..16] metaLen
                    if (!(magic8.StartsWith("PUGR") || magic8.StartsWith("PURE") || magic8.StartsWith("PUSL")))
                        return null;
                    uint metaLen = BitConverter.ToUInt32(hdr, 12);
                    if (metaLen == 0 || metaLen > (128u << 20) || 16L + metaLen > arcBytes) return null;

                    byte[] meta = new byte[metaLen];
                    int got = 0;
                    while (got < (int)metaLen)
                    {
                        int n = fs.Read(meta, got, (int)metaLen - got);
                        if (n <= 0) return null;
                        got += n;
                    }

                    // Compact AMF1 / AMF4(raw flags=0) manifest (instant <0.5ms binary path!)
                    if (meta.Length >= 5 && meta[0] == (byte)'A' && meta[1] == (byte)'M' && meta[2] == (byte)'F' && meta[3] == (byte)'1')
                    {
                        return ParseAmf1Compact(archivePath, fmtLabel, arcBytes, meta);
                    }
                    if (meta.Length >= 6 && meta[0] == (byte)'A' && meta[1] == (byte)'M' && meta[2] == (byte)'F' && meta[3] == (byte)'4' && meta[4] == 0)
                    {
                        return ParseAmf4RawCompact(archivePath, fmtLabel, arcBytes, meta);
                    }
                    // Legacy JSON manifest
                    if (meta.Length >= 2 && meta[0] == (byte)'[')
                    {
                        string j = Encoding.UTF8.GetString(meta);
                        var res = ParseAsymJsonList(archivePath, arcBytes, "{\"encrypted\":false,\"files\":" + j + "}");
                        res.Format = fmtLabel;
                        res.RawBytes = res.Entries.Sum(e => e.Size);
                        return res;
                    }
                }
            }
            catch { }
            return null;
        }

        private static bool ReadVarU64(byte[] b, ref int p, out ulong val)
        {
            val = 0;
            for (int i = 0; i < 10; i++)
            {
                if (p >= b.Length) return false;
                byte x = b[p++];
                val |= ((ulong)(x & 127)) << (i * 7);
                if (x < 128) return true;
            }
            return false;
        }

        private static ArchiveListing ParseAmf1Compact(string archivePath, string fmtLabel, long arcBytes, byte[] b)
        {
            int p = 4;
            ulong count;
            if (!ReadVarU64(b, ref p, out count) || count == 0 || count > 500000) return null;
            var res = new ArchiveListing { ArchivePath = archivePath, Format = fmtLabel, ArchiveBytes = arcBytes };
            var prev = new List<byte>(256);
            long totalRaw = 0;
            for (ulong i = 0; i < count; i++)
            {
                ulong pre, suf, sz;
                if (!ReadVarU64(b, ref p, out pre) || !ReadVarU64(b, ref p, out suf)) return null;
                if ((int)pre > prev.Count || suf > 65535 || p + (int)suf > b.Length) return null;
                if ((int)pre < prev.Count) prev.RemoveRange((int)pre, prev.Count - (int)pre);
                for (int k = 0; k < (int)suf; k++) prev.Add(b[p++]);
                string name = Encoding.UTF8.GetString(prev.ToArray());
                if (!ReadVarU64(b, ref p, out sz)) return null;
                if (p + 33 > b.Length) return null;
                p += 33; // 1B block bits + 32B SHA-256
                bool isDir = name.EndsWith("/");
                long lsz = (long)sz;
                totalRaw += lsz;
                res.Entries.Add(new ArchiveEntry
                {
                    FullPath = name,
                    Name = Path.GetFileName(name.TrimEnd('/')),
                    Size = lsz,
                    IsDir = isDir,
                    TypeLabel = ClassifyType(name, isDir)
                });
            }
            res.RawBytes = totalRaw;
            return res;
        }

        private static bool ReadSignedVarI64(byte[] b, ref int p, out long val)
        {
            ulong zz;
            val = 0;
            if (!ReadVarU64(b, ref p, out zz)) return false;
            val = (long)(zz >> 1) ^ -((long)(zz & 1));
            return true;
        }

        private static DateTime? UnixToLocal(long sec)
        {
            if (sec <= 0 || sec > 4102444800L) return null;
            try { return new DateTime(1970, 1, 1, 0, 0, 0, DateTimeKind.Utc).AddSeconds(sec).ToLocalTime(); }
            catch { return null; }
        }

        private static ArchiveListing ParseAmf4RawCompact(string archivePath, string fmtLabel, long arcBytes, byte[] b)
        {
            int p = 5;
            ulong count;
            if (!ReadVarU64(b, ref p, out count) || count == 0 || count > 500000) return null;
            var res = new ArchiveListing { ArchivePath = archivePath, Format = fmtLabel, ArchiveBytes = arcBytes };
            var prev = new List<byte>(256);
            long totalRaw = 0;
            for (ulong i = 0; i < count; i++)
            {
                ulong pre, suf, sz;
                if (!ReadVarU64(b, ref p, out pre) || !ReadVarU64(b, ref p, out suf)) return null;
                if ((int)pre > prev.Count || suf > 65535 || p + (int)suf > b.Length) return null;
                if ((int)pre < prev.Count) prev.RemoveRange((int)pre, prev.Count - (int)pre);
                for (int k = 0; k < (int)suf; k++) prev.Add(b[p++]);
                string name = Encoding.UTF8.GetString(prev.ToArray());
                if (!ReadVarU64(b, ref p, out sz)) return null;
                if (p + 33 > b.Length) return null;
                p += 33;
                bool isDir = name.EndsWith("/");
                long lsz = (long)sz;
                totalRaw += lsz;
                res.Entries.Add(new ArchiveEntry
                {
                    FullPath = name,
                    Name = Path.GetFileName(name.TrimEnd('/')),
                    Size = lsz,
                    IsDir = isDir,
                    TypeLabel = ClassifyType(name, isDir)
                });
            }
            long prevMt = 0;
            for (int i = 0; i < res.Entries.Count; i++)
            {
                long delta;
                if (!ReadSignedVarI64(b, ref p, out delta)) return null;
                prevMt += delta;
                res.Entries[i].Modified = UnixToLocal(prevMt);
            }
            res.RawBytes = totalRaw;
            return res;
        }

        // ==================== MINIMAL ZERO-DEP JSON PARSER FOR ASYM LIST ====================
        private static ArchiveListing ParseAsymJsonList(string archivePath, long arcBytes, string json)
        {
            var res = new ArchiveListing { ArchivePath = archivePath, Format = "ASYC", ArchiveBytes = arcBytes };
            if (string.IsNullOrWhiteSpace(json)) return res;
            res.IsEncrypted = json.Contains("\"encrypted\":true");
            res.RawBytes = ExtractJsonLong(json, "\"raw_bytes\":");
            long ab = ExtractJsonLong(json, "\"archive_bytes\":");
            if (ab > 0) res.ArchiveBytes = ab;

            int idx = json.IndexOf("\"files\":[", StringComparison.Ordinal);
            if (idx < 0) return res;
            int p = idx + 9;
            while (p < json.Length)
            {
                int objStart = json.IndexOf('{', p);
                if (objStart < 0) break;
                int objEnd = json.IndexOf('}', objStart);
                if (objEnd < 0) break;
                int nameKey = json.IndexOf("\"name\":", objStart, StringComparison.Ordinal);
                if (nameKey < 0 || nameKey > objEnd) break;
                int np = nameKey + 7;
                string name = ParseJsonString(json, ref np);
                int sizeKey = json.IndexOf("\"size\":", np, StringComparison.Ordinal);
                if (sizeKey < 0 || sizeKey > objEnd) break;
                int sp = sizeKey + 7;
                long sz = ParseJsonInt(json, ref sp);
                long mt = 0;
                int mtKey = json.IndexOf("\"mtime\":", objStart, objEnd - objStart, StringComparison.Ordinal);
                if (mtKey >= 0) { int mp = mtKey + 8; mt = ParseJsonInt(json, ref mp); }
                int dirKey = json.IndexOf("\"is_dir\":", sp, StringComparison.Ordinal);
                bool isDir = dirKey > 0 && dirKey < objEnd && dirKey + 13 <= json.Length && json.Substring(dirKey + 9, 4) == "true";
                res.Entries.Add(new ArchiveEntry
                {
                    FullPath = name,
                    Name = Path.GetFileName(name.TrimEnd('/')),
                    Size = sz,
                    IsDir = isDir,
                    TypeLabel = ClassifyType(name, isDir),
                    Modified = UnixToLocal(mt)
                });
                p = objEnd + 1;
            }
            return res;
        }

        private static long ExtractJsonLong(string json, string key)
        {
            int i = json.IndexOf(key, StringComparison.Ordinal);
            if (i < 0) return 0;
            int p = i + key.Length;
            return ParseJsonInt(json, ref p);
        }

        private static long ParseJsonInt(string s, ref int p)
        {
            while (p < s.Length && !char.IsDigit(s[p])) p++;
            long v = 0;
            while (p < s.Length && char.IsDigit(s[p])) { v = v * 10 + (s[p] - '0'); p++; }
            return v;
        }

        private static string ParseJsonString(string s, ref int p)
        {
            while (p < s.Length && s[p] != '"') p++;
            if (p >= s.Length) return "";
            p++;
            var sb = new StringBuilder();
            while (p < s.Length)
            {
                char c = s[p++];
                if (c == '"') break;
                if (c == '\\' && p < s.Length)
                {
                    char e = s[p++];
                    if (e == '"' || e == '\\' || e == '/') sb.Append(e);
                    else if (e == 'n') sb.Append('\n');
                    else if (e == 'r') sb.Append('\r');
                    else if (e == 't') sb.Append('\t');
                    else if (e == 'u' && p + 4 <= s.Length)
                    {
                        int code = Convert.ToInt32(s.Substring(p, 4), 16);
                        p += 4;
                        sb.Append((char)code);
                    }
                }
                else sb.Append(c);
            }
            return sb.ToString();
        }

        private static ArchiveListing Parse7zSlt(string archivePath, long arcBytes, string text)
        {
            var res = new ArchiveListing { ArchivePath = archivePath, Format = "7Z", ArchiveBytes = arcBytes };
            bool inBody = false;
            string curPath = null; long curSize = 0; bool curDir = false; DateTime? curMod = null;
            foreach (var line in text.Split(new[] { '\r', '\n' }))
            {
                if (line.StartsWith("----------")) { inBody = true; continue; }
                if (!inBody) continue;
                if (string.IsNullOrWhiteSpace(line))
                {
                    if (!string.IsNullOrEmpty(curPath))
                    {
                        string clean = curPath.Replace('\\', '/');
                        res.RawBytes += curSize;
                        res.Entries.Add(new ArchiveEntry { FullPath = clean, Name = Path.GetFileName(clean.TrimEnd('/')), Size = curSize, IsDir = curDir, TypeLabel = ClassifyType(clean, curDir), Modified = curMod });
                    }
                    curPath = null; curSize = 0; curDir = false; curMod = null;
                    continue;
                }
                if (line.StartsWith("Path = ")) curPath = line.Substring(7).Trim();
                else if (line.StartsWith("Size = ")) long.TryParse(line.Substring(7).Trim(), out curSize);
                else if (line.StartsWith("Folder = ")) curDir = line.Substring(9).Trim() == "+";
                else if (line.StartsWith("Modified = "))
                {
                    DateTime dt;
                    if (DateTime.TryParse(line.Substring(11).Trim(), out dt)) curMod = dt;
                }
            }
            if (!string.IsNullOrEmpty(curPath))
            {
                string clean = curPath.Replace('\\', '/');
                res.RawBytes += curSize;
                res.Entries.Add(new ArchiveEntry { FullPath = clean, Name = Path.GetFileName(clean.TrimEnd('/')), Size = curSize, IsDir = curDir, TypeLabel = ClassifyType(clean, curDir), Modified = curMod });
            }
            return res;
        }

        // ==================== SPLIT VOLUMES (.001, .002, ...) ====================
        public static List<string> SplitFileIntoVolumes(string filePath, long volumeBytes)
        {
            var parts = new List<string>();
            if (volumeBytes <= 0 || !File.Exists(filePath)) return parts;
            long total = new FileInfo(filePath).Length;
            if (total <= volumeBytes) return parts;

            byte[] buf = new byte[1024 * 1024];
            int partNum = 1;
            using (var src = File.OpenRead(filePath))
            {
                long remTotal = total;
                while (remTotal > 0)
                {
                    string partPath = string.Format("{0}.{1:D3}", filePath, partNum);
                    long wantPart = Math.Min(volumeBytes, remTotal);
                    using (var dst = File.Create(partPath))
                    {
                        long left = wantPart;
                        while (left > 0)
                        {
                            int n = src.Read(buf, 0, (int)Math.Min(buf.Length, left));
                            if (n <= 0) break;
                            dst.Write(buf, 0, n);
                            left -= n;
                            remTotal -= n;
                        }
                    }
                    parts.Add(partPath);
                    partNum++;
                }
            }
            TryDeleteFile(filePath);
            return parts;
        }

        private static string ResolveSplitIfNeeded(string path, out string tempMerged)
        {
            tempMerged = null;
            if (string.IsNullOrEmpty(path) || !path.EndsWith(".001", StringComparison.OrdinalIgnoreCase))
                return path;
            string stem = path.Substring(0, path.Length - 4);
            string tmp = Path.Combine(Path.GetTempPath(), "asym-join-" + Guid.NewGuid().ToString("N") + Path.GetExtension(stem));
            byte[] buf = new byte[1024 * 1024];
            using (var dst = File.Create(tmp))
            {
                for (int i = 1; i < 1000; i++)
                {
                    string p = string.Format("{0}.{1:D3}", stem, i);
                    if (!File.Exists(p)) break;
                    using (var src = File.OpenRead(p))
                    {
                        int n;
                        while ((n = src.Read(buf, 0, buf.Length)) > 0) dst.Write(buf, 0, n);
                    }
                }
            }
            tempMerged = tmp;
            return tmp;
        }

        private static void TryDeleteFile(string p)
        {
            if (string.IsNullOrEmpty(p)) return;
            try { if (File.Exists(p)) File.Delete(p); } catch { }
        }

        // ==================== SHA-256 FINGERPRINT ====================
        public static async Task<string> ComputeFileSha256Async(string path)
        {
            return await Task.Run(() =>
            {
                using (var sha = SHA256.Create())
                using (var fs = File.OpenRead(path))
                    return BitConverter.ToString(sha.ComputeHash(fs)).Replace("-", "").ToLowerInvariant();
            });
        }

        // ==================== SAFE RECYCLE-BIN DELETE ====================
        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        private struct SHFILEOPSTRUCT
        {
            public IntPtr hwnd;
            public uint wFunc;
            public string pFrom;
            public string pTo;
            public ushort fFlags;
            public bool fAnyOperationsAborted;
            public IntPtr hNameMappings;
            public string lpszProgressTitle;
        }

        [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
        private static extern int SHFileOperation(ref SHFILEOPSTRUCT lpFileOp);

        public static bool SendToRecycleBin(IEnumerable<string> paths)
        {
            var valid = paths.Where(p => File.Exists(p) || Directory.Exists(p)).ToList();
            if (valid.Count == 0) return false;
            var op = new SHFILEOPSTRUCT
            {
                wFunc = 3, // FO_DELETE
                pFrom = string.Join("\0", valid) + "\0\0",
                fFlags = 0x0040 | 0x0010 | 0x0004 // FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT
            };
            return SHFileOperation(ref op) == 0 && !op.fAnyOperationsAborted;
        }

        // ==================== BUILT-IN LIVE BENCHMARK (Alt+B) ====================
        public class BenchmarkResult
        {
            public long RawBytes;
            public long ArchiveBytes;
            public double PackSec;
            public double OpenSec;
            public int Threads;
            public double PackMBps { get { return PackSec > 0 ? (RawBytes / 1048576.0) / PackSec : 0; } }
            public double OpenMBps { get { return OpenSec > 0 ? (RawBytes / 1048576.0) / OpenSec : 0; } }
            public double RatioPct { get { return RawBytes > 0 ? (ArchiveBytes * 100.0) / RawBytes : 100; } }
        }

        public static async Task<BenchmarkResult> RunBenchmarkAsync(int threads, CancellationToken ct)
        {
            string tmp = Path.Combine(Path.GetTempPath(), "asym-bench-" + Guid.NewGuid().ToString("N"));
            try
            {
                string srcDir = Path.Combine(tmp, "corpus");
                Directory.CreateDirectory(srcDir);
                // Build realistic 20 MB mixed benchmark payload (text/JSON + structured binary + logs)
                await Task.Run(() =>
                {
                    var sb = new StringBuilder();
                    for (int i = 0; i < 65000; i++)
                        sb.Append("{\"id\":").Append(i).Append(",\"service\":\"asym-core\",\"status\":\"ok\",\"latency_ms\":").Append((i * 17) % 250).Append(",\"msg\":\"lossless multi-core compression benchmark line\"}\n");
                    File.WriteAllText(Path.Combine(srcDir, "telemetry.jsonl"), sb.ToString());

                    byte[] bin = new byte[8 * 1024 * 1024];
                    for (int i = 0; i < bin.Length / 4; i++)
                    {
                        uint v = (uint)(100000 + i * 13 + (i % 7));
                        bin[i * 4] = (byte)(v & 0xFF);
                        bin[i * 4 + 1] = (byte)((v >> 8) & 0xFF);
                        bin[i * 4 + 2] = (byte)((v >> 16) & 0xFF);
                        bin[i * 4 + 3] = (byte)((v >> 24) & 0xFF);
                    }
                    File.WriteAllBytes(Path.Combine(srcDir, "structured.bin"), bin);

                    var code = new StringBuilder();
                    for (int i = 0; i < 32000; i++)
                        code.Append("pub fn process_block_").Append(i % 256).Append("(buf: &[u8], off: usize) -> usize { buf.len().wrapping_add(off) }\n");
                    File.WriteAllText(Path.Combine(srcDir, "source_code.rs"), code.ToString());
                }, ct);

                long rawBytes = Directory.GetFiles(srcDir).Sum(f => new FileInfo(f).Length);
                string arc = Path.Combine(tmp, "bench.asyc");
                int thr = threads > 0 ? threads : Math.Min(8, Math.Max(1, Environment.ProcessorCount));
                double packSec = await PackArchiveAsync(arc, new List<string> { srcDir }, "ASYC", "balanced", "", thr, 0, null, ct);
                long arcBytes = new FileInfo(arc).Length;
                string outDir = Path.Combine(tmp, "out");
                double openSec = await UnpackArchiveAsync(arc, outDir, "", thr, null, ct);
                return new BenchmarkResult { RawBytes = rawBytes, ArchiveBytes = arcBytes, PackSec = packSec, OpenSec = openSec, Threads = thr };
            }
            finally
            {
                try { if (Directory.Exists(tmp)) Directory.Delete(tmp, true); } catch { }
            }
        }

        // ==================== RECOVERY RECORD REPAIR & METADATA ====================
        public static async Task<RepairResult> RepairArchiveAsync(string damagedPath, string outputPath, Action<ProgressInfo> onProgress, CancellationToken ct)
        {
            string cli = FindAsymCli();
            if (cli == null) throw new FileNotFoundException("Asym motoru bulunamadı.");
            var sw = Stopwatch.StartNew();
            var res = await RunProcessAsync(cli, new List<string> { "repair", damagedPath, outputPath, "--progress" }, null, onProgress, ct);
            if (res.Item1 != 0)
                throw new Exception(string.IsNullOrWhiteSpace(res.Item3) ? "Arşiv onarılamadı." : res.Item3.Trim());
            string json = res.Item2.Trim();
            return new RepairResult
            {
                RepairedSectors = (int)ExtractJsonLong(json, "repaired_sectors"),
                DamagedSectors = (int)ExtractJsonLong(json, "damaged_sectors"),
                TotalSectors = (int)ExtractJsonLong(json, "total_sectors"),
                SectorSize = (int)ExtractJsonLong(json, "sector_size"),
                Sha256Verified = json.Contains("\"sha256_verified\":true"),
                ElapsedSec = sw.Elapsed.TotalSeconds
            };
        }

        public static async Task<ArchiveMetaInfo> GetArchiveMetaAsync(string archivePath, CancellationToken ct)
        {
            var info = new ArchiveMetaInfo { Comment = "" };
            string fmt = DetectFormat(archivePath);
            if (fmt != "AYZ" && fmt != "ASYC") return info;
            string cli = FindAsymCli();
            if (cli == null || !File.Exists(archivePath)) return info;
            try
            {
                var res = await RunProcessAsync(cli, new List<string> { "meta", archivePath }, null, null, ct);
                if (res.Item1 != 0) return info;
                string json = res.Item2.Trim();
                info.Locked = json.Contains("\"locked\":true");
                info.HasRecovery = json.Contains("\"has_recovery\":true");
                info.RecoveryPct = (int)ExtractJsonLong(json, "recovery_pct");
                info.Comment = ExtractJsonString(json, "comment");
            }
            catch { }
            return info;
        }

        public static async Task<ArchiveMetaInfo> SetArchiveMetaAsync(string archivePath, string comment, bool setLock, CancellationToken ct)
        {
            string cli = FindAsymCli();
            if (cli == null) throw new FileNotFoundException("Asym motoru bulunamadı.");
            var args = new List<string> { "meta", archivePath };
            if (comment != null) { args.Add("--comment"); args.Add(comment); }
            if (setLock) args.Add("--lock");
            var res = await RunProcessAsync(cli, args, null, null, ct);
            if (res.Item1 != 0)
                throw new Exception(string.IsNullOrWhiteSpace(res.Item3) ? "Arşiv bilgisi güncellenemedi." : res.Item3.Trim());
            return await GetArchiveMetaAsync(archivePath, ct);
        }

        private static string ExtractJsonString(string json, string key)
        {
            string pat = "\"" + key + "\":\"";
            int idx = json.IndexOf(pat, StringComparison.Ordinal);
            if (idx < 0) return "";
            idx += pat.Length;
            var sb = new StringBuilder();
            for (int i = idx; i < json.Length; i++)
            {
                char c = json[i];
                if (c == '\\' && i + 1 < json.Length)
                {
                    char n = json[++i];
                    if (n == 'n') sb.Append('\n');
                    else if (n == 'r') sb.Append('\r');
                    else if (n == 't') sb.Append('\t');
                    else sb.Append(n);
                }
                else if (c == '"') break;
                else sb.Append(c);
            }
            return sb.ToString();
        }

        // ==================== SELF-EXTRACTING ARCHIVE (.EXE SFX) BUILDER ====================
        public static string FindSfxStub()
        {
            string asmDir = Path.GetDirectoryName(typeof(ArchiveBackend).Assembly.Location) ?? AppDomain.CurrentDomain.BaseDirectory;
            string baseDir = AppDomain.CurrentDomain.BaseDirectory;
            string[] cands = new[]
            {
                Path.Combine(asmDir, "AsymSfxStub.exe"),
                Path.Combine(baseDir, "AsymSfxStub.exe"),
                Path.Combine(asmDir, "..", "app", "AsymSfxStub.exe")
            };
            foreach (var c in cands)
            {
                try { string full = Path.GetFullPath(c); if (File.Exists(full)) return full; } catch { }
            }
            return null;
        }

        private static uint Crc32Simple(byte[] buf, int offset, int len)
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

        public static void BuildSfxExecutable(string sfxOutPath, string ayzPath, bool isEncrypted)
        {
            string stub = FindSfxStub();
            if (stub == null) throw new FileNotFoundException("SFX şablonu (AsymSfxStub.exe) bulunamadı.");
            string cli = FindAsymCli();
            if (cli == null) throw new FileNotFoundException("Asym motoru (asym-cli.exe) bulunamadı.");

            Directory.CreateDirectory(Path.GetDirectoryName(Path.GetFullPath(sfxOutPath)) ?? ".");
            using (var outFs = File.Create(sfxOutPath))
            {
                using (var s = File.OpenRead(stub)) s.CopyTo(outFs);
                long engOff = outFs.Position;
                using (var s = File.OpenRead(cli)) s.CopyTo(outFs);
                long engLen = outFs.Position - engOff;
                long arcOff = outFs.Position;
                using (var s = File.OpenRead(ayzPath)) s.CopyTo(outFs);
                long arcLen = outFs.Position - arcOff;

                byte[] foot = new byte[48];
                Array.Copy(BitConverter.GetBytes(engOff), 0, foot, 0, 8);
                Array.Copy(BitConverter.GetBytes(engLen), 0, foot, 8, 8);
                Array.Copy(BitConverter.GetBytes(arcOff), 0, foot, 16, 8);
                Array.Copy(BitConverter.GetBytes(arcLen), 0, foot, 24, 8);
                Array.Copy(BitConverter.GetBytes(isEncrypted ? 1u : 0u), 0, foot, 32, 4);
                Array.Copy(BitConverter.GetBytes(Crc32Simple(foot, 0, 36)), 0, foot, 36, 4);
                Array.Copy(Encoding.ASCII.GetBytes("ASYMSFX1"), 0, foot, 40, 8);
                outFs.Write(foot, 0, 48);
                outFs.Flush();
            }
        }
    }
}
