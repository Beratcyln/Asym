#!/usr/bin/env python3
"""
Asym Reproducible Open Benchmark (Windows / Linux / macOS)
Run on any folder or let it generate a realistic deterministic mixed corpus,
then compare Asym (Fast, Balanced & Max) against locally installed 7-Zip Ultra and RAR5 Max
with 100% SHA-256 verification.

Usage:
  python benchmarks/run_benchmark.py                  # generates 25 MB deterministic corpus
  python benchmarks/run_benchmark.py /path/to/folder  # benchmarks your own folder
"""
import hashlib
import math
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import time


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


def generate_corpus(dest: str):
    os.makedirs(dest, exist_ok=True)
    # 1. Float64 scientific telemetry (.npy, 8 MB)
    arr = bytearray(b"\x93NUMPY\x01\x00\x36\x00" + b"{'descr': '<f8', 'fortran_order': False, 'shape': (1048576,), }".ljust(54))
    for i in range(1048576):
        arr += struct.pack("<d", math.sin(i * 0.001) * 100.0 + math.cos(i * 0.0003) * 25.0 + ((i % 13) * 0.001))
    open(os.path.join(dest, "sensor_f64.npy"), "wb").write(arr)

    # 2. Float32 3D vertex mesh buffer (8 MB)
    mesh = bytearray()
    for i in range(262144):
        t = i * 0.002
        mesh += struct.pack("<8f", math.sin(t) * 50.0, math.cos(t) * 50.0, (i // 512) * 0.25,
                            math.sin(t), math.cos(t), 0.1, (i % 512) / 512.0, (i // 512) / 512.0)
    open(os.path.join(dest, "terrain_verts.vbuf"), "wb").write(mesh)

    # 3. 24-bit stereo PCM WAV (2.6 MB)
    pcm = bytearray()
    for i in range(44100 * 10):
        l = int(math.sin(i * 0.0628) * 2500000 + math.sin(i * 0.1256) * 800000)
        r = int(math.sin(i * 0.0628 + 0.1) * 2400000 + math.cos(i * 0.1256) * 750000)
        pcm += l.to_bytes(4, "little", signed=True)[:3] + r.to_bytes(4, "little", signed=True)[:3]
    hdr = b"RIFF" + struct.pack("<I", 36 + len(pcm)) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, 2, 44100, 44100 * 6, 6, 24) + b"data" + struct.pack("<I", len(pcm))
    open(os.path.join(dest, "audio_24bit.wav"), "wb").write(hdr + pcm)

    # 4. NDJSON telemetry logs (4 MB)
    with open(os.path.join(dest, "events.jsonl"), "w", encoding="utf-8") as f:
        for i in range(45000):
            f.write(f'{{"ts":173530{i:06d},"svc":"gateway-{i%8}","status":{200 if i%17 else 502},"lat_us":{1200+(i*29)%800},"path":"/api/v2/items/{i%200}"}}\n')

    # 5. Structured source code (2 MB)
    with open(os.path.join(dest, "engine_sample.rs"), "w", encoding="utf-8") as f:
        for i in range(24000):
            f.write(f"pub fn transform_block_{i%256}(input: &[u8], offset: usize) -> usize {{ input.len().wrapping_add({i} ^ offset) }}\n")


def find_asym() -> str:
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    cands = [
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
    raise FileNotFoundError("asym-cli binary not found. Build it first or place it in bin/.")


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


def main():
    asym = find_asym()
    sz = find_tool(["7z", "7z.exe", "7zz"])
    rar = find_tool(["rar", "Rar.exe"])
    threads = min(4, os.cpu_count() or 4)

    tmp = tempfile.mkdtemp(prefix="asym-open-bench-")
    try:
        if len(sys.argv) > 1 and os.path.isdir(sys.argv[1]):
            corpus = os.path.abspath(sys.argv[1])
        else:
            corpus = os.path.join(tmp, "corpus")
            print("Generating deterministic mixed corpus...")
            generate_corpus(corpus)

        ref_hashes = sha256_tree(corpus)
        raw_bytes = sum(os.path.getsize(os.path.join(dp, fn)) for dp, _, fns in os.walk(corpus) for fn in fns)
        print(f"\nDataset: {corpus} ({raw_bytes / 1048576:.2f} MiB, {len(ref_hashes)} files) | Threads: {threads}\n")
        print(f"{'Engine':<18} | {'Archive MiB':>11} | {'Pack (s)':>8} | {'Open (s)':>8} | {'SHA-256':>8}")
        print("-" * 65)

        for preset in ("fast", "balanced", "max"):
            arc = os.path.join(tmp, f"out_{preset}.ayz")
            ext = os.path.join(tmp, f"ext_{preset}")
            t0 = time.perf_counter()
            subprocess.run([asym, "pack", arc, corpus, "--preset", preset, "--threads", str(threads)], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            tp = time.perf_counter() - t0
            t1 = time.perf_counter()
            subprocess.run([asym, "unpack", arc, ext, "--threads", str(threads)], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            to = time.perf_counter() - t1
            inner = os.path.join(ext, os.path.basename(corpus))
            ok = sha256_tree(inner if os.path.isdir(inner) else ext) == ref_hashes
            print(f"{'Asym ' + preset.capitalize():<18} | {os.path.getsize(arc)/1048576:>11.3f} | {tp:>8.2f} | {to:>8.2f} | {'PASS' if ok else 'FAIL':>8}")
            shutil.rmtree(ext, ignore_errors=True)

        if sz:
            arc = os.path.join(tmp, "out.7z")
            ext = os.path.join(tmp, "ext_7z")
            t0 = time.perf_counter()
            subprocess.run([sz, "a", "-t7z", "-mx=9", f"-mmt={threads}", arc, os.path.join(corpus, "*")], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            tp = time.perf_counter() - t0
            t1 = time.perf_counter()
            subprocess.run([sz, "x", arc, f"-o{ext}", "-y"], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            to = time.perf_counter() - t1
            ok = sha256_tree(ext) == ref_hashes
            print(f"{'7-Zip Ultra':<18} | {os.path.getsize(arc)/1048576:>11.3f} | {tp:>8.2f} | {to:>8.2f} | {'PASS' if ok else 'FAIL':>8}")

        if rar:
            arc = os.path.join(tmp, "out.rar")
            ext = os.path.join(tmp, "ext_rar")
            os.makedirs(ext, exist_ok=True)
            t0 = time.perf_counter()
            subprocess.run([rar, "a", "-m5", "-s", f"-mt{threads}", "-ep1", "-r", arc, os.path.join(corpus, "*")], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            tp = time.perf_counter() - t0
            t1 = time.perf_counter()
            subprocess.run([rar, "x", "-y", f"-mt{threads}", arc, ext + os.sep], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            to = time.perf_counter() - t1
            ok = sha256_tree(ext) == ref_hashes
            print(f"{'RAR5 Max':<18} | {os.path.getsize(arc)/1048576:>11.3f} | {tp:>8.2f} | {to:>8.2f} | {'PASS' if ok else 'FAIL':>8}")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    main()
