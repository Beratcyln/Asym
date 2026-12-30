#!/usr/bin/env python3
"""
Asym Reproducible Open Benchmark (Windows / Linux / macOS)
Zero external Python dependencies.

Run on any folder or let it generate a deterministic 25.01 MiB mixed corpus,
then compare Asym (Fast, Balanced & Max) against locally installed 7-Zip Ultra
and RAR5 Max with 100% SHA-256 verification, exact tool versions, full command
lines, thread limits, peak memory (Peak RSS / Peak Working Set), and input
dataset breakdown.

Usage:
  python benchmarks/run_benchmark.py                                   # deterministic 25 MiB corpus
  python benchmarks/run_benchmark.py /path/to/folder --threads 8       # custom folder & thread limit
  python benchmarks/run_benchmark.py --threads 8 --json report.json    # save full JSON manifest & report
"""
import argparse
import ctypes
import hashlib
import json
import math
import os
import platform
import shutil
import struct
import subprocess
import sys
import tempfile
import time
from collections import defaultdict


# ==================== OS-EXACT PEAK MEMORY MEASUREMENT ====================

if os.name == "nt":
    class _PROCESS_MEMORY_COUNTERS(ctypes.Structure):
        _fields_ = [
            ("cb", ctypes.c_ulong),
            ("PageFaultCount", ctypes.c_ulong),
            ("PeakWorkingSetSize", ctypes.c_size_t),
            ("WorkingSetSize", ctypes.c_size_t),
            ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
            ("QuotaPagedPoolUsage", ctypes.c_size_t),
            ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
            ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
            ("PagefileUsage", ctypes.c_size_t),
            ("PeakPagefileUsage", ctypes.c_size_t),
        ]

    _psapi = ctypes.WinDLL("psapi", use_last_error=True)
    _GetProcessMemoryInfo = _psapi.GetProcessMemoryInfo
    _GetProcessMemoryInfo.argtypes = [
        ctypes.c_void_p,
        ctypes.POINTER(_PROCESS_MEMORY_COUNTERS),
        ctypes.c_ulong,
    ]
    _GetProcessMemoryInfo.restype = ctypes.c_int


def run_measured(cmd):
    """Run subprocess and return (elapsed_sec, peak_rss_bytes)."""
    t0 = time.perf_counter()
    proc = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    peak_bytes = None

    if os.name == "nt":
        rc = proc.wait()
        pmc = _PROCESS_MEMORY_COUNTERS()
        pmc.cb = ctypes.sizeof(pmc)
        try:
            handle = int(proc._handle)
            if _GetProcessMemoryInfo(handle, ctypes.byref(pmc), pmc.cb):
                peak_bytes = int(pmc.PeakWorkingSetSize)
        except Exception:
            peak_bytes = None
    else:
        _, status, rusage = os.wait4(proc.pid, 0)
        rc = os.waitstatus_to_exitcode(status) if hasattr(os, "waitstatus_to_exitcode") else (status >> 8)
        # Linux reports ru_maxrss in KiB; macOS reports bytes
        peak_bytes = int(rusage.ru_maxrss) if sys.platform == "darwin" else int(rusage.ru_maxrss) * 1024

    elapsed = time.perf_counter() - t0
    if rc != 0:
        raise subprocess.CalledProcessError(rc, cmd)
    return elapsed, peak_bytes


# ==================== DATASET MANIFEST & CORPUS ====================

def sha256_tree(root: str) -> dict:
    out = {}
    for dp, _, fns in os.walk(root):
        for fn in sorted(fns):
            fp = os.path.join(dp, fn)
            rel = os.path.relpath(fp, root).replace("\\", "/")
            h = hashlib.sha256()
            with open(fp, "rb") as f:
                while True:
                    b = f.read(1 << 20)
                    if not b:
                        break
                    h.update(b)
            out[rel] = h.hexdigest()
    return out


def build_input_manifest(root: str, ref_hashes: dict) -> dict:
    files = []
    by_ext = defaultdict(lambda: {"files": 0, "bytes": 0})
    buckets = {
        "<64KiB": {"files": 0, "bytes": 0},
        "64KiB-1MiB": {"files": 0, "bytes": 0},
        ">=1MiB": {"files": 0, "bytes": 0},
    }
    total_bytes = 0
    for rel in sorted(ref_hashes.keys()):
        fp = os.path.join(root, rel.replace("/", os.sep))
        sz = os.path.getsize(fp)
        total_bytes += sz
        ext = os.path.splitext(rel)[1].lower() or "(no ext)"
        by_ext[ext]["files"] += 1
        by_ext[ext]["bytes"] += sz
        if sz < 65536:
            bkey = "<64KiB"
        elif sz < 1048576:
            bkey = "64KiB-1MiB"
        else:
            bkey = ">=1MiB"
        buckets[bkey]["files"] += 1
        buckets[bkey]["bytes"] += sz
        files.append({"path": rel, "bytes": sz, "sha256": ref_hashes[rel]})

    ext_summary = [
        {"ext": k, "files": v["files"], "bytes": v["bytes"], "mib": round(v["bytes"] / 1048576.0, 3)}
        for k, v in sorted(by_ext.items(), key=lambda kv: (-kv[1]["bytes"], kv[0]))
    ]
    return {
        "file_count": len(files),
        "raw_bytes": total_bytes,
        "raw_mib": round(total_bytes / 1048576.0, 3),
        "size_buckets": buckets,
        "by_extension": ext_summary,
        "files": files,
    }


def generate_corpus(dest: str):
    os.makedirs(dest, exist_ok=True)
    # 1. Float64 scientific telemetry (.npy, 8 MiB)
    arr = bytearray(b"\x93NUMPY\x01\x00\x36\x00" + b"{'descr': '<f8', 'fortran_order': False, 'shape': (1048576,), }".ljust(54))
    for i in range(1048576):
        arr += struct.pack("<d", math.sin(i * 0.001) * 100.0 + math.cos(i * 0.0003) * 25.0 + ((i % 13) * 0.001))
    with open(os.path.join(dest, "sensor_f64.npy"), "wb") as f:
        f.write(arr)

    # 2. Float32 3D vertex mesh buffer (8 MiB)
    mesh = bytearray()
    for i in range(262144):
        t = i * 0.002
        mesh += struct.pack(
            "<8f",
            math.sin(t) * 50.0,
            math.cos(t) * 50.0,
            (i // 512) * 0.25,
            math.sin(t),
            math.cos(t),
            0.1,
            (i % 512) / 512.0,
            (i // 512) / 512.0,
        )
    with open(os.path.join(dest, "terrain_verts.vbuf"), "wb") as f:
        f.write(mesh)

    # 3. 24-bit stereo PCM WAV (2.52 MiB)
    pcm = bytearray()
    for i in range(44100 * 10):
        l = int(math.sin(i * 0.0628) * 2500000 + math.sin(i * 0.1256) * 800000)
        r = int(math.sin(i * 0.0628 + 0.1) * 2400000 + math.cos(i * 0.1256) * 750000)
        pcm += l.to_bytes(4, "little", signed=True)[:3] + r.to_bytes(4, "little", signed=True)[:3]
    hdr = b"RIFF" + struct.pack("<I", 36 + len(pcm)) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, 2, 44100, 44100 * 6, 6, 24) + b"data" + struct.pack("<I", len(pcm))
    with open(os.path.join(dest, "audio_24bit.wav"), "wb") as f:
        f.write(hdr + pcm)

    # 4. NDJSON telemetry logs (4.17 MiB)
    with open(os.path.join(dest, "events.jsonl"), "w", encoding="utf-8") as f:
        for i in range(45000):
            f.write(f'{{"ts":173530{i:06d},"svc":"gateway-{i%8}","status":{200 if i%17 else 502},"lat_us":{1200+(i*29)%800},"path":"/api/v2/items/{i%200}"}}\n')

    # 5. Structured source code (2.31 MiB)
    with open(os.path.join(dest, "engine_sample.rs"), "w", encoding="utf-8") as f:
        for i in range(24000):
            f.write(f"pub fn transform_block_{i%256}(input: &[u8], offset: usize) -> usize {{ input.len().wrapping_add({i} ^ offset) }}\n")


# ==================== TOOL DISCOVERY & VERSION DETECTION ====================

def find_asym() -> str:
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    cands = [
        os.path.join(root, "target", "release", "asym-cli.exe"),
        os.path.join(root, "target", "release", "asym-cli"),
        os.path.join(root, "bin", "asym-cli.exe"),
        os.path.join(root, "bin", "asym-t10-opt.exe"),
        os.path.join(root, "bin", "asym-cli"),
        os.path.join(root, "bin", "asym-cli-linux-x64"),
        os.path.join(root, "bin", "asym-cli-linux-arm64"),
        shutil.which("asym-cli") or "",
    ]
    for c in cands:
        if c and os.path.isfile(c):
            return c
    raise FileNotFoundError("asym-cli binary not found. Build it first with `cargo build --release`.")


def find_tool(names):
    for n in names:
        p = shutil.which(n)
        if p:
            return p
        for base in (r"C:\Program Files\7-Zip", r"C:\Program Files\WinRAR"):
            cand = os.path.join(base, n)
            if os.path.isfile(cand):
                return cand
    return None


def probe_version(cmd) -> str:
    try:
        r = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace", timeout=10)
        for line in (r.stdout or "").splitlines():
            s = line.strip()
            if s:
                return s
    except Exception:
        pass
    return "unknown"


def fmt_cmd(cmd, arc: str, corpus: str, ext: str) -> str:
    out = []
    for i, tok in enumerate(cmd):
        if i == 0:
            out.append(os.path.basename(tok))
        elif tok == arc:
            out.append("<archive>")
        elif tok == corpus:
            out.append("<corpus>")
        elif tok == os.path.join(corpus, "*"):
            out.append("<corpus>/*")
        elif tok == f"-o{ext}":
            out.append("-o<out>")
        elif tok == ext or tok == ext + os.sep:
            out.append("<out>")
        else:
            out.append(tok)
    return " ".join(out)


def fmt_mib(b) -> str:
    return f"{b / 1048576.0:.1f}" if b is not None else "n/a"


def main():
    parser = argparse.ArgumentParser(description="Asym reproducible open benchmark with versions, command lines, threads, peak RAM, and input manifest.")
    parser.add_argument("folder", nargs="?", help="Optional folder to benchmark (default: deterministic 25.01 MiB mixed corpus).")
    parser.add_argument("--threads", type=int, default=min(4, os.cpu_count() or 4), help="Thread limit passed to all tools (default: min(4, CPU count)).")
    parser.add_argument("--json", dest="json_out", help="Write full reproducible JSON report (including per-file SHA-256 manifest) to this path.")
    args = parser.parse_args()

    asym = find_asym()
    sz = find_tool(["7z", "7z.exe", "7zz"])
    rar = find_tool(["rar", "Rar.exe"])
    threads = max(1, args.threads)

    versions = {"asym": probe_version([asym, "--version"])}
    if sz:
        versions["7zip"] = probe_version([sz])
    if rar:
        versions["rar"] = probe_version([rar])

    tmp = tempfile.mkdtemp(prefix="asym-open-bench-")
    try:
        if args.folder and os.path.isdir(args.folder):
            corpus = os.path.abspath(args.folder)
            corpus_label = os.path.basename(corpus.rstrip("\\/")) or "custom-folder"
        else:
            corpus = os.path.join(tmp, "corpus")
            corpus_label = "deterministic-25mib-mixed"
            print("Generating deterministic mixed corpus...")
            generate_corpus(corpus)

        ref_hashes = sha256_tree(corpus)
        manifest = build_input_manifest(corpus, ref_hashes)

        print(f"\nSystem:  {platform.system()} {platform.release()} ({platform.machine()}) | Logical CPUs: {os.cpu_count()} | Thread limit: {threads}")
        print(f"Dataset: {corpus_label} ({manifest['raw_mib']:.2f} MiB, {manifest['file_count']} files)")
        print("Size buckets: " + ", ".join(
            f"{k}: {v['files']} files ({v['bytes']/1048576.0:.2f} MiB)" for k, v in manifest["size_buckets"].items() if v["files"] > 0
        ))
        print("Extensions:   " + ", ".join(
            f"{e['ext']} ({e['files']}f, {e['mib']:.2f} MiB)" for e in manifest["by_extension"][:12]
        ))
        print("Tools:")
        for k, v in versions.items():
            print(f"  - {k:<6}: {v}")

        print(
            f"\n{'Engine':<15} | {'Archive MiB':>11} | {'Pack (s)':>8} | {'Open (s)':>8} | "
            f"{'Pack RAM':>9} | {'Open RAM':>9} | {'SHA-256':>7}"
        )
        print("-" * 86)

        results = []

        def record(name, tool_key, arc_path, ext_path, pack_cmd, open_cmd, tp, pack_ram, to, open_ram, ok):
            arc_bytes = os.path.getsize(arc_path)
            print(
                f"{name:<15} | {arc_bytes/1048576.0:>11.3f} | {tp:>8.2f} | {to:>8.2f} | "
                f"{(fmt_mib(pack_ram)+' MiB'):>9} | {(fmt_mib(open_ram)+' MiB'):>9} | {('PASS' if ok else 'FAIL'):>7}"
            )
            results.append({
                "engine": name,
                "tool_version": versions.get(tool_key, "unknown"),
                "threads": threads,
                "pack_cmd": fmt_cmd(pack_cmd, arc_path, corpus, ext_path),
                "open_cmd": fmt_cmd(open_cmd, arc_path, corpus, ext_path),
                "archive_bytes": arc_bytes,
                "archive_mib": round(arc_bytes / 1048576.0, 3),
                "pack_s": round(tp, 3),
                "open_s": round(to, 3),
                "pack_peak_rss_mib": round(pack_ram / 1048576.0, 2) if pack_ram is not None else None,
                "open_peak_rss_mib": round(open_ram / 1048576.0, 2) if open_ram is not None else None,
                "sha256_verified": ok,
            })

        for preset in ("fast", "balanced", "max"):
            arc = os.path.join(tmp, f"out_{preset}.ayz")
            ext = os.path.join(tmp, f"ext_{preset}")
            pack_cmd = [asym, "pack", arc, corpus, "--preset", preset, "--threads", str(threads)]
            open_cmd = [asym, "unpack", arc, ext, "--threads", str(threads)]
            tp, pack_ram = run_measured(pack_cmd)
            to, open_ram = run_measured(open_cmd)
            inner = os.path.join(ext, os.path.basename(corpus))
            ok = sha256_tree(inner if os.path.isdir(inner) else ext) == ref_hashes
            record("Asym " + preset.capitalize(), "asym", arc, ext, pack_cmd, open_cmd, tp, pack_ram, to, open_ram, ok)
            shutil.rmtree(ext, ignore_errors=True)

        if sz:
            arc = os.path.join(tmp, "out.7z")
            ext = os.path.join(tmp, "ext_7z")
            pack_cmd = [sz, "a", "-t7z", "-mx=9", f"-mmt={threads}", arc, os.path.join(corpus, "*")]
            open_cmd = [sz, "x", arc, f"-o{ext}", f"-mmt={threads}", "-y"]
            tp, pack_ram = run_measured(pack_cmd)
            to, open_ram = run_measured(open_cmd)
            ok = sha256_tree(ext) == ref_hashes
            record("7-Zip Ultra", "7zip", arc, ext, pack_cmd, open_cmd, tp, pack_ram, to, open_ram, ok)
            shutil.rmtree(ext, ignore_errors=True)

        if rar:
            arc = os.path.join(tmp, "out.rar")
            ext = os.path.join(tmp, "ext_rar")
            os.makedirs(ext, exist_ok=True)
            pack_cmd = [rar, "a", "-m5", "-s", f"-mt{threads}", "-ep1", "-r", arc, os.path.join(corpus, "*")]
            open_cmd = [rar, "x", "-y", f"-mt{threads}", arc, ext + os.sep]
            tp, pack_ram = run_measured(pack_cmd)
            to, open_ram = run_measured(open_cmd)
            ok = sha256_tree(ext) == ref_hashes
            record("RAR5 Max", "rar", arc, ext, pack_cmd, open_cmd, tp, pack_ram, to, open_ram, ok)
            shutil.rmtree(ext, ignore_errors=True)

        print("\nCommand lines:")
        for r in results:
            print(f"  {r['engine']:<15} pack: {r['pack_cmd']}")
            print(f"  {'':<15} open: {r['open_cmd']}")

        if args.json_out:
            report = {
                "system": {
                    "os": platform.system(),
                    "release": platform.release(),
                    "arch": platform.machine(),
                    "logical_cpus": os.cpu_count(),
                    "thread_limit": threads,
                },
                "tools": versions,
                "dataset": corpus_label,
                "manifest": manifest,
                "results": results,
            }
            with open(args.json_out, "w", encoding="utf-8") as f:
                json.dump(report, f, indent=2)
            print(f"\nSaved JSON report & input manifest to: {args.json_out}")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    main()
