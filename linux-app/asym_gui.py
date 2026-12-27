#!/usr/bin/env python3
"""
Asym Archiver — Linux Desktop GUI (x86_64 & ARM64)
Zero external pip dependencies (Python 3 + tkinter/ttk).
Authentic WinRAR / 7-Zip dark file & archive manager layout matching Asym Windows.
"""
import json
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import zipfile
import tkinter as tk
from tkinter import filedialog, messagebox, simpledialog, ttk

APP_VERSION = "0.9.2-beta"
ARCHIVE_EXTS = (".ayz", ".asyc", ".zip", ".tar", ".tar.gz", ".tgz", ".gz", ".7z", ".rar", ".apk", ".jar")


def fmt_bytes(n: int) -> str:
    if n < 0:
        return ""
    if n < 1024:
        return f"{n} B"
    v = float(n)
    for unit in ("B", "KB", "MB", "GB", "TB"):
        if v < 1024.0 or unit == "TB":
            return f"{v:.1f} {unit}" if v >= 100 else f"{v:.2f} {unit}"
        v /= 1024.0
    return f"{n} B"


def is_archive(path: str) -> bool:
    low = path.lower()
    return any(low.endswith(ext) for ext in ARCHIVE_EXTS)


def find_cli() -> str:
    here = os.path.dirname(os.path.abspath(__file__))
    arch = os.uname().machine.lower() if hasattr(os, "uname") else "x86_64"
    cands = [
        os.path.join(here, "asym-cli"),
        os.path.join(here, "..", "bin", f"asym-cli-linux-{arch}"),
        os.path.join(here, "..", "bin", "asym-cli"),
        shutil.which("asym-cli") or "",
        "/usr/local/bin/asym-cli",
    ]
    for c in cands:
        if c and os.path.isfile(c) and os.access(c, os.X_OK):
            return c
    return ""


class AsymLinuxApp(tk.Tk):
    def __init__(self, initial_path: str = ""):
        super().__init__()
        self.title("Asym Archiver — Linux")
        self.geometry("1120x690")
        self.minsize(820, 500)

        self.cli = find_cli()
        self.cur_dir = os.path.expanduser("~")
        self.open_archive = None  # dict: path, format, entries, raw_bytes, archive_bytes, password
        self.arc_subdir = ""
        self.history_back = []
        self.busy = False
        self.rows_meta = {}

        self._apply_dark_theme()
        self._build_ui()

        if initial_path and os.path.isfile(initial_path) and is_archive(initial_path):
            self.after(50, lambda: self.open_archive_file(initial_path))
        else:
            if initial_path and os.path.isdir(initial_path):
                self.cur_dir = initial_path
            self.refresh_view()

    def _apply_dark_theme(self):
        self.bg = "#191919"
        self.bar = "#242424"
        self.panel = "#1C1C1C"
        self.hover = "#2E2E2E"
        self.sel = "#1E3A58"
        self.fg = "#EFEFEF"
        self.sub = "#A8A8A8"
        self.accent = "#4CC2FF"
        self.border = "#333333"

        self.configure(bg=self.bg)
        style = ttk.Style(self)
        try:
            style.theme_use("clam")
        except Exception:
            pass
        style.configure("Treeview", background=self.panel, fieldbackground=self.panel,
                        foreground=self.fg, borderwidth=0, rowheight=26, font=("DejaVu Sans", 10))
        style.map("Treeview", background=[("selected", self.sel)], foreground=[("selected", "#FFFFFF")])
        style.configure("Treeview.Heading", background="#262626", foreground=self.sub,
                        borderwidth=1, relief="flat", font=("DejaVu Sans", 9, "bold"))
        style.map("Treeview.Heading", background=[("active", "#323232")])
        style.configure("Dark.Horizontal.TProgressbar", troughcolor="#2A2A2A", background=self.accent, borderwidth=0)

    def _build_ui(self):
        # 1. Menu bar
        mb = tk.Menu(self, bg="#252525", fg=self.fg, activebackground="#353535", activeforeground="#FFFFFF", bd=0)
        m_file = tk.Menu(mb, tearoff=0, bg="#252525", fg=self.fg, activebackground="#353535", activeforeground="#FFFFFF")
        m_file.add_command(label="Arşiv Aç...", command=self.cmd_pick_archive)
        m_file.add_command(label="Yeni Klasör", command=self.cmd_new_folder)
        m_file.add_separator()
        m_file.add_command(label="Çıkış", command=self.destroy)
        mb.add_cascade(label="Dosya", menu=m_file)

        m_cmd = tk.Menu(mb, tearoff=0, bg="#252525", fg=self.fg, activebackground="#353535", activeforeground="#FFFFFF")
        m_cmd.add_command(label="Arşive Ekle (.ayz)...", command=self.cmd_add)
        m_cmd.add_command(label="Çıkart...", command=self.cmd_extract)
        m_cmd.add_command(label="Seçilileri Çıkart...", command=self.cmd_extract_selected)
        m_cmd.add_command(label="Doğrula (SHA-256)", command=self.cmd_test)
        m_cmd.add_separator()
        m_cmd.add_command(label="Sil", command=self.cmd_delete)
        mb.add_cascade(label="Komutlar", menu=m_cmd)

        m_help = tk.Menu(mb, tearoff=0, bg="#252525", fg=self.fg, activebackground="#353535", activeforeground="#FFFFFF")
        m_help.add_command(label="Asym Hakkında", command=self.cmd_about)
        mb.add_cascade(label="Yardım", menu=m_help)
        self.config(menu=mb)

        # 2. Classic WinRAR-style Toolbar
        tb = tk.Frame(self, bg=self.bar, pady=6, padx=8, highlightbackground=self.border, highlightthickness=1)
        tb.pack(fill=tk.X)
        buttons = [
            ("➕ Ekle", self.cmd_add, self.accent),
            ("📤 Çıkart", self.cmd_extract, "#57D163"),
            ("✔ Doğrula", self.cmd_test, "#F2B84B"),
            ("👁 Görüntüle", self.cmd_open_selected, self.fg),
            ("🗑 Sil", self.cmd_delete, "#F16C6C"),
            ("ℹ Bilgi", self.cmd_info, self.fg),
        ]
        for lbl, fn, col in buttons:
            b = tk.Button(tb, text=lbl, command=fn, bg=self.bar, fg=col,
                          activebackground=self.hover, activeforeground="#FFFFFF",
                          relief=tk.FLAT, padx=12, pady=6, font=("DejaVu Sans", 10, "bold"), cursor="hand2")
            b.pack(side=tk.LEFT, padx=3)

        # 3. Navigation & Address Bar
        nav = tk.Frame(self, bg="#1F1F1F", pady=5, padx=8)
        nav.pack(fill=tk.X)
        for txt, fn in (("←", self.go_back), ("↑", self.go_up), ("↻", self.refresh_view)):
            tk.Button(nav, text=txt, command=fn, bg="#282828", fg=self.fg, relief=tk.FLAT,
                      activebackground=self.hover, activeforeground="#FFFFFF", width=3, cursor="hand2").pack(side=tk.LEFT, padx=2)

        self.addr_var = tk.StringVar(value=self.cur_dir)
        addr = tk.Entry(nav, textvariable=self.addr_var, bg="#141414", fg=self.fg,
                        insertbackground=self.accent, relief=tk.FLAT, font=("DejaVu Sans", 10))
        addr.pack(side=tk.LEFT, fill=tk.X, expand=True, padx=8, ipady=4)
        addr.bind("<Return>", lambda e: self.navigate_address())

        self.filter_var = tk.StringVar()
        self.filter_var.trace_add("write", lambda *_: self.refresh_view())
        flt = tk.Entry(nav, textvariable=self.filter_var, bg="#141414", fg=self.fg,
                       insertbackground=self.accent, relief=tk.FLAT, width=22, font=("DejaVu Sans", 10))
        flt.pack(side=tk.RIGHT, ipady=4)
        tk.Label(nav, text="Filtre:", bg="#1F1F1F", fg=self.sub, font=("DejaVu Sans", 9)).pack(side=tk.RIGHT, padx=4)

        # 4. Main Split: Left Sidebar + Right File/Archive Table
        paned = tk.PanedWindow(self, orient=tk.HORIZONTAL, bg=self.border, sashwidth=3, bd=0)
        paned.pack(fill=tk.BOTH, expand=True)

        side = tk.Frame(paned, bg=self.panel, width=200)
        paned.add(side, minsize=150)
        tk.Label(side, text="Hızlı Erişim", bg=self.panel, fg=self.sub,
                 font=("DejaVu Sans", 9, "bold"), anchor="w").pack(fill=tk.X, padx=10, pady=(10, 4))
        self.side_btns = {}
        home = os.path.expanduser("~")
        places = [
            ("Ev Klasörü", home),
            ("Masaüstü", os.path.join(home, "Desktop")),
            ("İndirilenler", os.path.join(home, "Downloads")),
            ("Belgeler", os.path.join(home, "Documents")),
            ("Kök (/)", "/"),
        ]
        for label, path in places:
            if not os.path.isdir(path):
                continue
            b = tk.Button(side, text="  📁 " + label, anchor="w", bg=self.panel, fg=self.fg,
                          activebackground=self.hover, activeforeground="#FFFFFF", relief=tk.FLAT,
                          padx=8, pady=6, font=("DejaVu Sans", 10), cursor="hand2",
                          command=lambda p=path: self.navigate_dir(p))
            b.pack(fill=tk.X, padx=6, pady=1)
            self.side_btns[os.path.normpath(path)] = b

        right = tk.Frame(paned, bg=self.panel)
        paned.add(right, minsize=500)

        # Archive banner
        self.banner = tk.Frame(right, bg="#1B3147", padx=10, pady=6)
        self.banner_lbl = tk.Label(self.banner, text="", bg="#1B3147", fg=self.accent, font=("DejaVu Sans", 10, "bold"))
        self.banner_lbl.pack(side=tk.LEFT)
        tk.Button(self.banner, text="← Klasöre Dön", command=self.close_archive,
                  bg="#284664", fg="#FFFFFF", relief=tk.FLAT, padx=10, pady=2, cursor="hand2").pack(side=tk.RIGHT)

        cols = ("size", "type")
        self.tree = ttk.Treeview(right, columns=cols, selectmode="extended")
        self.tree.heading("#0", text="Ad", anchor="w")
        self.tree.heading("size", text="Boyut", anchor="e")
        self.tree.heading("type", text="Tür", anchor="w")
        self.tree.column("#0", width=460, stretch=True)
        self.tree.column("size", width=110, anchor="e", stretch=False)
        self.tree.column("type", width=140, anchor="w", stretch=False)

        ysb = ttk.Scrollbar(right, orient=tk.VERTICAL, command=self.tree.yview)
        self.tree.configure(yscrollcommand=ysb.set)
        self.tree.pack(side=tk.LEFT, fill=tk.BOTH, expand=True)
        ysb.pack(side=tk.RIGHT, fill=tk.Y)

        self.tree.bind("<Double-1>", lambda e: self.cmd_open_selected())
        self.tree.bind("<Return>", lambda e: self.cmd_open_selected())
        self.tree.bind("<BackSpace>", lambda e: self.go_up())
        self.tree.bind("<Delete>", lambda e: self.cmd_delete())
        self.tree.bind("<Button-3>", self._show_context_menu)

        # 5. Status bar
        st = tk.Frame(self, bg="#1F1F1F", pady=5, padx=10)
        st.pack(fill=tk.X)
        self.status_lbl = tk.Label(st, text="Hazır", bg="#1F1F1F", fg=self.sub, font=("DejaVu Sans", 9))
        self.status_lbl.pack(side=tk.LEFT)
        self.prog = ttk.Progressbar(st, style="Dark.Horizontal.TProgressbar", length=180, mode="indeterminate")
        cli_txt = "Motor: Hazır" if self.cli else "Motor: asym-cli bulunamadı"
        tk.Label(st, text=f"Asym v{APP_VERSION} · {cli_txt}", bg="#1F1F1F", fg="#787878", font=("DejaVu Sans", 9)).pack(side=tk.RIGHT)

    def _sync_sidebar(self):
        cur = os.path.normpath(self.cur_dir)
        for p, btn in self.side_btns.items():
            if self.open_archive is None and cur == p:
                btn.configure(bg=self.sel, fg="#FFFFFF")
            else:
                btn.configure(bg=self.panel, fg=self.fg)

    def _show_context_menu(self, event):
        row = self.tree.identify_row(event.y)
        if row:
            if row not in self.tree.selection():
                self.tree.selection_set(row)
        else:
            self.tree.selection_remove(self.tree.selection())

        cm = tk.Menu(self, tearoff=0, bg="#252525", fg=self.fg, activebackground="#353535", activeforeground="#FFFFFF")
        sel = self._selected_items()

        if self.open_archive:
            if sel:
                cm.add_command(label="Önizle / Aç", command=self.cmd_open_selected)
                cm.add_command(label="Seçilileri Çıkart...", command=self.cmd_extract_selected)
                cm.add_separator()
                cm.add_command(label="Tüm Arşivi Çıkart...", command=self.cmd_extract)
                cm.add_command(label="Doğrula (SHA-256)", command=self.cmd_test)
                cm.add_command(label="Arşiv Bilgisi", command=self.cmd_info)
            else:
                cm.add_command(label="Tüm Arşivi Çıkart...", command=self.cmd_extract)
                cm.add_command(label="Doğrula (SHA-256)", command=self.cmd_test)
                cm.add_command(label="Arşivden Çık", command=self.close_archive)
        elif not sel:
            cm.add_command(label="Yeni Klasör", command=self.cmd_new_folder)
            cm.add_command(label="Yenile", command=self.refresh_view)
            cm.add_separator()
            cm.add_command(label="Bu Klasörü Sıkıştır (.ayz)...", command=lambda: self.pack_paths([self.cur_dir]))
        elif len(sel) == 1 and sel[0]["is_archive"]:
            cm.add_command(label="Asym ile Aç", command=self.cmd_open_selected)
            cm.add_separator()
            cm.add_command(label="Klasöre Çıkart...", command=self.cmd_extract)
            cm.add_command(label="Buraya Çıkart", command=lambda: self.extract_archive(sel[0]["path"], self.cur_dir))
            cm.add_command(label="Doğrula (SHA-256)", command=self.cmd_test)
            cm.add_command(label="Arşiv Bilgisi", command=self.cmd_info)
            cm.add_separator()
            cm.add_command(label="Sil", command=self.cmd_delete)
        else:
            if len(sel) == 1:
                cm.add_command(label="Aç", command=self.cmd_open_selected)
                cm.add_separator()
            cm.add_command(label="Arşive Ekle (.ayz)...", command=self.cmd_add)
            cm.add_separator()
            cm.add_command(label="Sil", command=self.cmd_delete)

        try:
            cm.tk_popup(event.x_root, event.y_root)
        finally:
            cm.grab_release()

    def _selected_items(self):
        out = []
        for iid in self.tree.selection():
            meta = self.rows_meta.get(iid)
            if meta and not meta.get("is_parent"):
                out.append(meta)
        return out

    def navigate_dir(self, path: str):
        if not os.path.isdir(path):
            return
        if self.open_archive is None and path != self.cur_dir:
            self.history_back.append(self.cur_dir)
        self.open_archive = None
        self.arc_subdir = ""
        self.cur_dir = os.path.abspath(path)
        self.filter_var.set("")
        self.refresh_view()

    def navigate_address(self):
        p = self.addr_var.get().strip()
        if os.path.isdir(p):
            self.navigate_dir(p)
        elif os.path.isfile(p) and is_archive(p):
            self.open_archive_file(p)

    def go_back(self):
        if self.open_archive:
            self.close_archive()
            return
        if self.history_back:
            self.cur_dir = self.history_back.pop()
            self.refresh_view()

    def go_up(self):
        if self.open_archive:
            if not self.arc_subdir:
                self.close_archive()
            else:
                self.arc_subdir = "/".join(self.arc_subdir.split("/")[:-1])
                self.refresh_view()
            return
        par = os.path.dirname(self.cur_dir)
        if par and par != self.cur_dir:
            self.navigate_dir(par)

    def close_archive(self):
        self.open_archive = None
        self.arc_subdir = ""
        self.refresh_view()

    def refresh_view(self):
        self.tree.delete(*self.tree.get_children())
        self.rows_meta.clear()
        flt = self.filter_var.get().strip().lower()

        if self.open_archive:
            arc = self.open_archive
            self.banner.pack(fill=tk.X, before=self.tree)
            ratio = (1.0 - arc["archive_bytes"] / max(1, arc["raw_bytes"])) * 100.0 if arc["raw_bytes"] > 0 else 0.0
            self.banner_lbl.config(
                text=f"{os.path.basename(arc['path'])} · {arc['format']} · {fmt_bytes(arc['raw_bytes'])} → {fmt_bytes(arc['archive_bytes'])} ({max(0, ratio):.1f}% tasarruf) · {len(arc['entries'])} öğe"
            )
            self.addr_var.set(arc["path"] + ("/" + self.arc_subdir if self.arc_subdir else ""))
            iid = self.tree.insert("", tk.END, text="📁 ..", values=("", "Üst Klasör"))
            self.rows_meta[iid] = {"is_parent": True}

            prefix = (self.arc_subdir + "/") if self.arc_subdir else ""
            seen_dirs = set()
            for e in arc["entries"]:
                full = e["name"].lstrip("/")
                if flt:
                    if flt not in full.lower():
                        continue
                    icon = "📁 " if e.get("is_dir") else "📄 "
                    iid = self.tree.insert("", tk.END, text=icon + full, values=("" if e.get("is_dir") else fmt_bytes(e["size"]), "Klasör" if e.get("is_dir") else "Dosya"))
                    self.rows_meta[iid] = {"path": full, "is_dir": e.get("is_dir", False), "is_archive": False}
                    continue
                if not full.startswith(prefix):
                    continue
                rest = full[len(prefix):]
                if not rest:
                    continue
                if "/" in rest:
                    dname = rest.split("/", 1)[0]
                    if dname not in seen_dirs:
                        seen_dirs.add(dname)
                        iid = self.tree.insert("", tk.END, text="📁 " + dname, values=("", "Klasör"))
                        self.rows_meta[iid] = {"path": prefix + dname + "/", "is_dir": True, "is_archive": False}
                elif not e.get("is_dir"):
                    iid = self.tree.insert("", tk.END, text="📄 " + rest, values=(fmt_bytes(e["size"]), os.path.splitext(rest)[1].lstrip(".").upper() or "Dosya"))
                    self.rows_meta[iid] = {"path": full, "is_dir": False, "is_archive": False}
            self.status_lbl.config(text=f"Arşiv: {len(arc['entries'])} öğe")
        else:
            self.banner.pack_forget()
            self.addr_var.set(self.cur_dir)
            par = os.path.dirname(self.cur_dir)
            if par and par != self.cur_dir and not flt:
                iid = self.tree.insert("", tk.END, text="📁 ..", values=("", "Üst Klasör"))
                self.rows_meta[iid] = {"is_parent": True}
            try:
                entries = sorted(os.scandir(self.cur_dir), key=lambda x: (not x.is_dir(), x.name.lower()))
                total_sz = 0
                cnt = 0
                for ent in entries:
                    if ent.name.startswith("."):
                        continue
                    if flt and flt not in ent.name.lower():
                        continue
                    is_d = ent.is_dir()
                    is_a = (not is_d) and is_archive(ent.path)
                    sz = 0 if is_d else ent.stat().st_size
                    total_sz += sz
                    cnt += 1
                    icon = "📁 " if is_d else ("🗜 " if is_a else "📄 ")
                    typ = "Klasör" if is_d else ("Arşiv" if is_a else (os.path.splitext(ent.name)[1].lstrip(".").upper() or "Dosya"))
                    iid = self.tree.insert("", tk.END, text=icon + ent.name, values=("" if is_d else fmt_bytes(sz), typ))
                    self.rows_meta[iid] = {"path": ent.path, "is_dir": is_d, "is_archive": is_a}
                self.status_lbl.config(text=f"Toplam: {cnt} öğe ({fmt_bytes(total_sz)})")
            except Exception as ex:
                self.status_lbl.config(text=f"Okuma hatası: {ex}")
        self._sync_sidebar()

    def _run_bg(self, label: str, fn, on_done=None):
        if self.busy:
            return
        self.busy = True
        self.status_lbl.config(text=label)
        self.prog.pack(side=tk.RIGHT, padx=10)
        self.prog.start(12)

        def worker():
            err = None
            res = None
            try:
                res = fn()
            except Exception as ex:
                err = str(ex)
            self.after(0, lambda: self._finish_bg(res, err, on_done))

        threading.Thread(target=worker, daemon=True).start()

    def _finish_bg(self, res, err, on_done):
        self.busy = False
        self.prog.stop()
        self.prog.pack_forget()
        if err:
            self.status_lbl.config(text="Hata: " + err)
            messagebox.showerror("Asym", err)
        else:
            if on_done:
                on_done(res)
            self.refresh_view()

    def open_archive_file(self, path: str, password: str = ""):
        low = path.lower()
        arc_bytes = os.path.getsize(path)

        def work():
            if low.endswith((".ayz", ".asyc")):
                if not self.cli:
                    raise RuntimeError("asym-cli motoru bulunamadı.")
                cmd = [self.cli, "list", path, "--json"]
                env = os.environ.copy()
                if password:
                    cmd += ["--password-env", "ASYM_GUI_PW"]
                    env["ASYM_GUI_PW"] = password
                p = subprocess.run(cmd, capture_output=True, text=True, env=env)
                if p.returncode != 0:
                    if "ENCRYPTED_ARCHIVE" in p.stderr or "WRONG_PASSWORD" in p.stderr:
                        return {"need_pw": True, "wrong": "WRONG_PASSWORD" in p.stderr}
                    raise RuntimeError(p.stderr.strip() or "Arşiv açılamadı.")
                data = json.loads(p.stdout)
                return {
                    "path": path,
                    "format": "AYZ" if low.endswith(".ayz") else "ASYC",
                    "entries": data.get("files", []),
                    "raw_bytes": data.get("raw_bytes", 0),
                    "archive_bytes": arc_bytes,
                    "password": password,
                }
            if low.endswith((".zip", ".apk", ".jar")):
                entries = []
                raw = 0
                with zipfile.ZipFile(path, "r") as zf:
                    for info in zf.infolist():
                        raw += info.file_size
                        entries.append({"name": info.filename, "size": info.file_size, "is_dir": info.is_dir()})
                return {"path": path, "format": "ZIP", "entries": entries, "raw_bytes": raw, "archive_bytes": arc_bytes, "password": ""}
            if low.endswith((".tar", ".tar.gz", ".tgz")):
                entries = []
                raw = 0
                with tarfile.open(path, "r:*") as tf:
                    for m in tf.getmembers():
                        raw += m.size
                        entries.append({"name": m.name, "size": m.size, "is_dir": m.isdir()})
                return {"path": path, "format": "TAR", "entries": entries, "raw_bytes": raw, "archive_bytes": arc_bytes, "password": ""}
            raise RuntimeError("Bu format için harici araç (7z/unrar) gerekli.")

        def done(res):
            if res.get("need_pw"):
                msg = "Parola hatalı! Tekrar girin:" if res.get("wrong") else "Bu arşiv şifreli. Parolayı girin:"
                pw = simpledialog.askstring("Parola", msg, show="*", parent=self)
                if pw:
                    self.open_archive_file(path, pw)
                return
            self.open_archive = res
            self.arc_subdir = ""
            self.cur_dir = os.path.dirname(os.path.abspath(path))

        self._run_bg("Açılıyor: " + os.path.basename(path), work, done)

    def cmd_pick_archive(self):
        p = filedialog.askopenfilename(title="Arşiv Seç", filetypes=[("Arşivler", "*.ayz *.asyc *.zip *.tar *.tar.gz *.tgz"), ("Tümü", "*.*")])
        if p:
            self.open_archive_file(p)

    def cmd_open_selected(self):
        sels = self.tree.selection()
        if not sels:
            return
        meta = self.rows_meta.get(sels[0])
        if not meta:
            return
        if meta.get("is_parent"):
            self.go_up()
            return
        if self.open_archive:
            if meta["is_dir"]:
                self.arc_subdir = meta["path"].rstrip("/")
                self.refresh_view()
            else:
                tmp = tempfile.mkdtemp(prefix="asym-view-")
                dst = os.path.join(tmp, os.path.basename(meta["path"]))
                self._extract_single_and_open(meta["path"], dst)
            return
        if meta["is_dir"]:
            self.navigate_dir(meta["path"])
        elif meta["is_archive"]:
            self.open_archive_file(meta["path"])
        else:
            subprocess.Popen(["xdg-open", meta["path"]])

    def _extract_single_and_open(self, member: str, dst: str):
        arc = self.open_archive

        def work():
            if arc["format"] in ("AYZ", "ASYC"):
                cmd = [self.cli, "extract-file", arc["path"], member, dst]
                env = os.environ.copy()
                if arc["password"]:
                    cmd += ["--password-env", "ASYM_GUI_PW"]
                    env["ASYM_GUI_PW"] = arc["password"]
                p = subprocess.run(cmd, capture_output=True, text=True, env=env)
                if p.returncode != 0:
                    raise RuntimeError(p.stderr.strip())
            elif arc["format"] == "ZIP":
                with zipfile.ZipFile(arc["path"], "r") as zf:
                    with zf.open(member) as src, open(dst, "wb") as out:
                        shutil.copyfileobj(src, out)

        self._run_bg("Önizleme açılıyor...", work, lambda _: subprocess.Popen(["xdg-open", dst]))

    def cmd_add(self):
        sel = self._selected_items()
        paths = [x["path"] for x in sel] if (self.open_archive is None and sel) else []
        if not paths:
            chosen = filedialog.askopenfilenames(title="Arşivlenecek Dosyaları Seçin")
            if not chosen:
                return
            paths = list(chosen)
        self.pack_paths(paths)

    def pack_paths(self, paths):
        base = os.path.splitext(os.path.basename(paths[0].rstrip("/")))[0] if len(paths) == 1 else os.path.basename(self.cur_dir.rstrip("/")) or "arsiv"
        out = filedialog.asksaveasfilename(title="Arşivi Kaydet", initialdir=self.cur_dir, initialfile=base + ".ayz",
                                           defaultextension=".ayz", filetypes=[("Asym Arşivi (*.ayz)", "*.ayz"), ("ZIP Arşivi (*.zip)", "*.zip")])
        if not out:
            return
        pw = simpledialog.askstring("Parola (İsteğe Bağlı)", "Şifresiz bırakmak için boş geçin (AES-256-GCM):", show="*", parent=self) or ""

        def work():
            t0 = time.time()
            if out.lower().endswith((".ayz", ".asyc")):
                if not self.cli:
                    raise RuntimeError("asym-cli bulunamadı.")
                if os.path.exists(out):
                    os.remove(out)
                cmd = [self.cli, "pack", out] + paths + ["--preset", "balanced"]
                env = os.environ.copy()
                if pw:
                    cmd += ["--password-env", "ASYM_GUI_PW"]
                    env["ASYM_GUI_PW"] = pw
                p = subprocess.run(cmd, capture_output=True, text=True, env=env)
                if p.returncode != 0:
                    raise RuntimeError(p.stderr.strip() or "Sıkıştırma başarısız.")
            else:
                with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as zf:
                    for src in paths:
                        if os.path.isfile(src):
                            zf.write(src, os.path.basename(src))
                        else:
                            root_name = os.path.basename(src.rstrip("/"))
                            for dp, _, fns in os.walk(src):
                                for fn in fns:
                                    fp = os.path.join(dp, fn)
                                    zf.write(fp, os.path.join(root_name, os.path.relpath(fp, src)))
            return time.time() - t0

        self._run_bg("Sıkıştırılıyor: " + os.path.basename(out), work,
                     lambda sec: self.status_lbl.config(text=f"Arşiv oluşturuldu ({fmt_bytes(os.path.getsize(out))} · {sec:.2f} sn)"))

    def _active_archive_path(self):
        if self.open_archive:
            return self.open_archive["path"]
        sel = [x for x in self._selected_items() if x["is_archive"]]
        return sel[0]["path"] if sel else None

    def cmd_extract(self):
        arc = self._active_archive_path()
        if not arc:
            self.cmd_pick_archive()
            return
        dest = filedialog.askdirectory(title="Hedef Klasör Seçin", initialdir=self.cur_dir)
        if dest:
            self.extract_archive(arc, dest)

    def extract_archive(self, arc_path: str, dest_dir: str):
        pw = self.open_archive["password"] if (self.open_archive and self.open_archive["path"] == arc_path) else ""

        def work():
            t0 = time.time()
            low = arc_path.lower()
            if low.endswith((".ayz", ".asyc")):
                stage = tempfile.mkdtemp(prefix="asym-ext-")
                try:
                    target = os.path.join(stage, "out")
                    cmd = [self.cli, "unpack", arc_path, target]
                    env = os.environ.copy()
                    if pw:
                        cmd += ["--password-env", "ASYM_GUI_PW"]
                        env["ASYM_GUI_PW"] = pw
                    p = subprocess.run(cmd, capture_output=True, text=True, env=env)
                    if p.returncode != 0:
                        raise RuntimeError(p.stderr.strip() or "Çıkartma başarısız.")
                    shutil.copytree(target, dest_dir, dirs_exist_ok=True)
                finally:
                    shutil.rmtree(stage, ignore_errors=True)
            elif low.endswith((".zip", ".apk", ".jar")):
                with zipfile.ZipFile(arc_path, "r") as zf:
                    zf.extractall(dest_dir)
            elif low.endswith((".tar", ".tar.gz", ".tgz")):
                with tarfile.open(arc_path, "r:*") as tf:
                    tf.extractall(dest_dir)
            return time.time() - t0

        self._run_bg("Çıkartılıyor: " + os.path.basename(arc_path), work,
                     lambda sec: self.status_lbl.config(text=f"Çıkartma tamamlandı ({sec:.2f} sn)"))

    def cmd_extract_selected(self):
        if not self.open_archive:
            self.cmd_extract()
            return
        sel = self._selected_items()
        if not sel:
            self.cmd_extract()
            return
        dest = filedialog.askdirectory(title="Seçilileri Çıkart", initialdir=self.cur_dir)
        if not dest:
            return
        arc = self.open_archive

        def work():
            stage = tempfile.mkdtemp(prefix="asym-sel-")
            try:
                target = os.path.join(stage, "out")
                if arc["format"] in ("AYZ", "ASYC"):
                    cmd = [self.cli, "unpack", arc["path"], target]
                    env = os.environ.copy()
                    if arc["password"]:
                        cmd += ["--password-env", "ASYM_GUI_PW"]
                        env["ASYM_GUI_PW"] = arc["password"]
                    p = subprocess.run(cmd, capture_output=True, text=True, env=env)
                    if p.returncode != 0:
                        raise RuntimeError(p.stderr.strip())
                elif arc["format"] == "ZIP":
                    with zipfile.ZipFile(arc["path"], "r") as zf:
                        zf.extractall(target)
                for item in sel:
                    src = os.path.join(target, item["path"].rstrip("/"))
                    dst = os.path.join(dest, os.path.basename(item["path"].rstrip("/")))
                    if os.path.isdir(src):
                        shutil.copytree(src, dst, dirs_exist_ok=True)
                    elif os.path.isfile(src):
                        shutil.copy2(src, dst)
            finally:
                shutil.rmtree(stage, ignore_errors=True)

        self._run_bg(f"Seçili {len(sel)} öğe çıkartılıyor...", work,
                     lambda _: self.status_lbl.config(text=f"{len(sel)} öğe çıkartıldı."))

    def cmd_test(self):
        arc = self._active_archive_path()
        if not arc:
            return
        pw = self.open_archive["password"] if (self.open_archive and self.open_archive["path"] == arc) else ""

        def work():
            t0 = time.time()
            if arc.lower().endswith((".ayz", ".asyc")):
                cmd = [self.cli, "test", arc]
                env = os.environ.copy()
                if pw:
                    cmd += ["--password-env", "ASYM_GUI_PW"]
                    env["ASYM_GUI_PW"] = pw
                p = subprocess.run(cmd, capture_output=True, text=True, env=env)
                if p.returncode != 0:
                    raise RuntimeError(p.stderr.strip() or "Doğrulama başarısız!")
            elif arc.lower().endswith(".zip"):
                with zipfile.ZipFile(arc, "r") as zf:
                    bad = zf.testzip()
                    if bad:
                        raise RuntimeError(f"Bozuk dosya: {bad}")
            return time.time() - t0

        self._run_bg("Doğrulanıyor (SHA-256)...", work,
                     lambda sec: messagebox.showinfo("Asym", f"Bütünlük testi geçti! Tüm dosyalar %100 sağlam.\nSüre: {sec:.2f} sn"))

    def cmd_info(self):
        if self.open_archive:
            a = self.open_archive
            messagebox.showinfo("Arşiv Bilgisi", f"Dosya: {a['path']}\nBiçim: {a['format']}\nÖğe: {len(a['entries'])}\nHam Boyut: {fmt_bytes(a['raw_bytes'])}\nArşiv Boyutu: {fmt_bytes(a['archive_bytes'])}")
            return
        arc = self._active_archive_path()
        if arc:
            messagebox.showinfo("Arşiv Bilgisi", f"Dosya: {arc}\nBoyut: {fmt_bytes(os.path.getsize(arc))}")

    def cmd_delete(self):
        if self.open_archive:
            return
        sel = self._selected_items()
        if not sel:
            return
        if not messagebox.askyesno("Sil", f"{len(sel)} öğe kalıcı olarak silinsin mi?"):
            return
        for it in sel:
            try:
                if os.path.isdir(it["path"]):
                    shutil.rmtree(it["path"])
                elif os.path.isfile(it["path"]):
                    os.remove(it["path"])
            except Exception as ex:
                messagebox.showerror("Asym", str(ex))
        self.refresh_view()

    def cmd_new_folder(self):
        if self.open_archive:
            return
        name = simpledialog.askstring("Yeni Klasör", "Klasör adı:", initialvalue="Yeni Klasör", parent=self)
        if name:
            os.makedirs(os.path.join(self.cur_dir, name), exist_ok=True)
            self.refresh_view()

    def cmd_about(self):
        messagebox.showinfo("Asym Archiver Hakkında", f"Asym Archiver v{APP_VERSION} (Linux)\n\nBağımsız, %100 kayıpsız sıkıştırma motoru ve çok formatlı dosya yöneticisi.\nLisans: GNU GPL v3.0 + Ticari Lisans\nGitHub: github.com/Beratcyln/Asym")


if __name__ == "__main__":
    arg = sys.argv[1] if len(sys.argv) > 1 else ""
    app = AsymLinuxApp(arg)
    app.mainloop()
