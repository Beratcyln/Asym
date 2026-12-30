#!/usr/bin/env python3
"""
Asym Archiver — Linux & macOS Desktop GUI (x86_64 & ARM64)
Zero external pip dependencies (Python 3 + tkinter/ttk).
Full feature parity with Asym Archiver Windows:
- Automatic TR / EN language detection + live switcher
- Column header sort indicators (▲ / ▼)
- Live progress bar, active filename & ETA (--progress)
- Full Add dialog: Fast / Balanced / Max, AES-256-GCM password, Reed-Solomon Recovery (3%/5%/10%), Comment & Lock
- Repair Damaged Archive (Alt+R)
- Collapsible Archive Comments side panel (Alt+M) & Permanent Archive Lock (Alt+L)
- Batch Convert (.zip / .tar / .tar.gz -> .ayz) with savings summary
- Per-file modification timestamps (Modified column), conflict rename dialog, and Feedback / Bug Report dialog
"""
import datetime
import json
import locale
import os
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import webbrowser
import zipfile
import tkinter as tk
from tkinter import filedialog, messagebox, simpledialog, ttk

APP_VERSION = "1.0.2"
ARCHIVE_EXTS = (".ayz", ".asyc", ".zip", ".tar", ".tar.gz", ".tgz", ".gz", ".7z", ".rar", ".apk", ".jar")
DEPENDENT_RUN_EXTS = {".sh", ".appimage", ".exe", ".msi", ".bat", ".cmd", ".py", ".html", ".htm", ".jar", ".command"}

STRINGS = {
    "tr": {
        "title": "Asym Archiver",
        "menu_file": "Dosya",
        "menu_cmd": "Komutlar",
        "menu_tools": "Araçlar",
        "menu_opts": "Seçenekler",
        "menu_help": "Yardım",
        "menu_feedback": "Geri Bildirim",
        "open_arc": "Arşiv Aç...",
        "new_folder": "Yeni Klasör",
        "exit": "Çıkış",
        "add_arc": "Arşive Ekle (.ayz)...",
        "extract": "Çıkart...",
        "extract_sel": "Seçilileri Çıkart...",
        "test": "Doğrula (SHA-256)",
        "delete": "Sil",
        "repair": "Bozuk Arşivi Onar (Alt+R)...",
        "comment": "Arşiv Yorumu Paneli (Alt+M)",
        "edit_comment": "Arşiv Yorumunu Düzenle...",
        "lock_arc": "Arşivi Kalıcı Kilitle (Alt+L)",
        "batch_conv": "Toplu .ayz'ye Dönüştür...",
        "lang_menu": "Dil / Language",
        "about": "Asym Archiver Hakkında",
        "tb_add": "➕ Ekle",
        "tb_ext": "📤 Çıkart",
        "tb_test": "✔ Doğrula",
        "tb_view": "👁 Görüntüle",
        "tb_repair": "🔧 Onar",
        "tb_comment": "💬 Yorum",
        "tb_info": "ℹ Bilgi",
        "tb_del": "🗑 Sil",
        "filter": "Filtre:",
        "quick": "Hızlı Erişim",
        "home": "Ev Klasörü",
        "desktop": "Masaüstü",
        "downloads": "İndirilenler",
        "docs": "Belgeler",
        "root": "Kök (/)",
        "back_folder": "← Klasöre Dön",
        "col_name": "Ad",
        "col_size": "Boyut",
        "col_type": "Tür",
        "col_date": "Değiştirme Tarihi",
        "parent_dir": "Üst Klasör",
        "folder": "Klasör",
        "archive": "Arşiv",
        "file": "Dosya",
        "ready": "Hazır",
        "engine_ok": "Motor: Hazır",
        "engine_missing": "Motor: asym-cli bulunamadı",
        "comment_title": "Arşiv Yorumu",
        "save_comment": "Yorumu Kaydet",
        "locked_badge": "🔒 KİLİTLİ",
        "no_comment": "(Yorum yok)",
        "savings": "tasarruf",
        "items": "öğe",
        "total": "Toplam",
        "error": "Hata",
        "pw_title": "Parola",
        "pw_wrong": "Parola hatalı! Tekrar girin:",
        "pw_prompt": "Bu arşiv şifreli. Parolayı girin:",
        "test_ok": "Bütünlük testi geçti! Tüm dosyalar %100 sağlam.\nSüre: {sec:.2f} sn",
        "del_confirm": "{n} öğe kalıcı olarak silinsin mi?",
        "lock_confirm": "Bu arşiv KALICI olarak kilitlensin mi?\nKilitlendikten sonra değiştirilemez veya yorum eklenemez.",
        "lock_ok": "Arşiv kalıcı olarak kilitlendi.",
        "repair_ok": "Onarım tamamlandı!\nOnarılan sektör: {rep} / Hasarlı: {dmg}\nSHA-256 doğrulama: {sha}\nÇıktı: {out}",
        "pack_title": "Arşive Ekle — Asym Archiver",
        "pack_out": "Arşiv Dosyası:",
        "browse": "Gözat...",
        "pack_fmt": "Biçim:",
        "pack_preset": "Sıkıştırma:",
        "preset_fast": "Hızlı (En hızlı)",
        "preset_bal": "Dengeli (Önerilen — RAR hızı, 7z altı boyut)",
        "preset_max": "Maksimum (En küçük boyut)",
        "pack_rec": "Kurtarma Kaydı (Reed-Solomon):",
        "rec_none": "Yok (%0)",
        "pack_pw": "Parola (İsteğe bağlı, AES-256-GCM):",
        "pack_comment": "Arşiv Yorumu (İsteğe bağlı):",
        "pack_lock": "Oluşturduktan sonra arşivi kalıcı kilitle",
        "start": "Başlat",
        "cancel": "İptal",
        "feedback_title": "Geri Bildirim ve Hata Bildirimi",
        "feedback_body": (
            "Bir hata buldun, yeni bir dosya formatı eklenmesini istiyorsun ya da arayüz için bir önerin mi var?\n\n"
            "Geri bildirimler doğrudan GitHub Issues üzerinden takip edilir."
        ),
        "copy_info": "Bilgiyi Kopyala",
        "copied": "Kopyalandı ✓",
        "report_bug": "🐛 Hata Bildir",
        "suggest_feat": "💡 Özellik Öner",
        "conflict_title": "Aynı İsimde Dosya Zaten Var",
        "conflict_body": "Bu isimde bir dosya hedefte zaten bulunuyor:\n\nMevcut: {cur}\nYeni ad seçeneği: {new}",
        "conflict_rename": "Adını değiştirerek ekle ({new})",
        "conflict_replace": "Var olanı değiştir (Üzerine yaz)",
        "close": "Kapat",
        "batch_done": "Toplu dönüştürme tamamlandı!\nDönüştürülen: {cnt} arşiv\nÖnceki toplam: {before}\nYeni toplam (.ayz): {after}\nNet kazanç: {saved}",
    },
    "en": {
        "title": "Asym Archiver",
        "menu_file": "File",
        "menu_cmd": "Commands",
        "menu_tools": "Tools",
        "menu_opts": "Options",
        "menu_help": "Help",
        "menu_feedback": "Feedback",
        "open_arc": "Open Archive...",
        "new_folder": "New Folder",
        "exit": "Exit",
        "add_arc": "Add to Archive (.ayz)...",
        "extract": "Extract...",
        "extract_sel": "Extract Selected...",
        "test": "Verify (SHA-256)",
        "delete": "Delete",
        "repair": "Repair Damaged Archive (Alt+R)...",
        "comment": "Archive Comment Panel (Alt+M)",
        "edit_comment": "Edit Archive Comment...",
        "lock_arc": "Permanently Lock Archive (Alt+L)",
        "batch_conv": "Batch Convert to .ayz...",
        "lang_menu": "Language / Dil",
        "about": "About Asym Archiver",
        "tb_add": "➕ Add",
        "tb_ext": "📤 Extract",
        "tb_test": "✔ Verify",
        "tb_view": "👁 View",
        "tb_repair": "🔧 Repair",
        "tb_comment": "💬 Comment",
        "tb_info": "ℹ Info",
        "tb_del": "🗑 Delete",
        "filter": "Filter:",
        "quick": "Quick Access",
        "home": "Home",
        "desktop": "Desktop",
        "downloads": "Downloads",
        "docs": "Documents",
        "root": "Root (/)",
        "back_folder": "← Back to Folder",
        "col_name": "Name",
        "col_size": "Size",
        "col_type": "Type",
        "col_date": "Modified",
        "parent_dir": "Parent Folder",
        "folder": "Folder",
        "archive": "Archive",
        "file": "File",
        "ready": "Ready",
        "engine_ok": "Engine: Ready",
        "engine_missing": "Engine: asym-cli not found",
        "comment_title": "Archive Comment",
        "save_comment": "Save Comment",
        "locked_badge": "🔒 LOCKED",
        "no_comment": "(No comment)",
        "savings": "saved",
        "items": "items",
        "total": "Total",
        "error": "Error",
        "pw_title": "Password",
        "pw_wrong": "Wrong password! Try again:",
        "pw_prompt": "This archive is encrypted. Enter password:",
        "test_ok": "Integrity verified! All files 100% intact (SHA-256).\nElapsed: {sec:.2f} s",
        "del_confirm": "Permanently delete {n} item(s)?",
        "lock_confirm": "Permanently lock this archive?\nOnce locked, it cannot be modified or commented.",
        "lock_ok": "Archive permanently locked.",
        "repair_ok": "Repair complete!\nRepaired sectors: {rep} / Damaged: {dmg}\nSHA-256 verified: {sha}\nOutput: {out}",
        "pack_title": "Add to Archive — Asym Archiver",
        "pack_out": "Archive File:",
        "browse": "Browse...",
        "pack_fmt": "Format:",
        "pack_preset": "Compression:",
        "preset_fast": "Fast (Fastest)",
        "preset_bal": "Balanced (Recommended — RAR speed, beats 7z)",
        "preset_max": "Max (Smallest size)",
        "pack_rec": "Recovery Record (Reed-Solomon):",
        "rec_none": "None (0%)",
        "pack_pw": "Password (Optional, AES-256-GCM):",
        "pack_comment": "Archive Comment (Optional):",
        "pack_lock": "Permanently lock archive after creation",
        "start": "Start",
        "cancel": "Cancel",
        "feedback_title": "Feedback & Bug Report",
        "feedback_body": (
            "Found a bug, a format you want supported, or a UI improvement idea?\n\n"
            "Feedback is tracked directly on GitHub Issues."
        ),
        "copy_info": "Copy Info",
        "copied": "Copied ✓",
        "report_bug": "🐛 Report Bug",
        "suggest_feat": "💡 Suggest Feature",
        "conflict_title": "File Already Exists",
        "conflict_body": "A file with the same name already exists at the destination:\n\nExisting: {cur}\nNew name option: {new}",
        "conflict_rename": "Keep both — save as {new}",
        "conflict_replace": "Replace existing file",
        "close": "Close",
        "batch_done": "Batch conversion complete!\nConverted: {cnt} archive(s)\nBefore: {before}\nAfter (.ayz): {after}\nTotal saved: {saved}",
    },
}


def detect_lang() -> str:
    env_lang = (os.environ.get("LC_ALL") or os.environ.get("LANG") or "").lower()
    if env_lang.startswith("tr"):
        return "tr"
    try:
        loc = (locale.getlocale()[0] or "").lower()
        if loc.startswith("tr"):
            return "tr"
    except Exception:
        pass
    return "en"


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


def open_with_os(path: str):
    sysname = platform.system().lower()
    if sysname == "darwin":
        subprocess.Popen(["open", path])
    elif sysname == "windows":
        os.startfile(path)  # type: ignore[attr-defined]
    else:
        subprocess.Popen(["xdg-open", path])


def find_cli() -> str:
    here = os.path.dirname(os.path.abspath(__file__))
    mach = platform.machine().lower()
    sysname = platform.system().lower()
    is_arm = mach in ("aarch64", "arm64")
    cands = [
        os.path.join(here, "asym-cli"),
        os.path.join(here, "asym-cli.exe"),
    ]
    if sysname == "darwin":
        cands += [
            os.path.join(here, "asym-cli-macos-arm64"),
            os.path.join(here, "..", "bin", "asym-cli-macos-arm64"),
        ]
    else:
        tag = "arm64" if is_arm else "x64"
        cands += [
            os.path.join(here, f"asym-cli-linux-{tag}"),
            os.path.join(here, "..", "bin", f"asym-cli-linux-{tag}"),
        ]
    cands += [
        os.path.join(here, "..", "bin", "asym-cli"),
        os.path.join(here, "..", "bin", "asym-t10-opt.exe"),
        shutil.which("asym-cli") or "",
        "/usr/local/bin/asym-cli",
        os.path.expanduser("~/.local/bin/asym-cli"),
    ]
    for c in cands:
        if c and os.path.isfile(c) and (sysname == "windows" or os.access(c, os.X_OK)):
            return c
    return ""


class AsymLinuxApp(tk.Tk):
    def __init__(self, initial_path: str = ""):
        super().__init__()
        self.lang = detect_lang()
        self.cli = find_cli()
        self.cur_dir = os.path.expanduser("~")
        self.open_archive = None
        self.arc_subdir = ""
        self.history_back = []
        self.busy = False
        self.rows_meta = {}
        self.sort_col = "name"
        self.sort_asc = True
        self.comment_visible = False

        self.geometry("1160x710")
        self.minsize(860, 520)
        self._apply_dark_theme()
        self._build_ui()

        if initial_path and os.path.isfile(initial_path) and is_archive(initial_path):
            self.after(50, lambda: self.open_archive_file(initial_path))
        else:
            if initial_path and os.path.isdir(initial_path):
                self.cur_dir = initial_path
            self.refresh_view()

    def t(self, key: str, **kw) -> str:
        val = STRINGS.get(self.lang, STRINGS["en"]).get(key, key)
        return val.format(**kw) if kw else val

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

    def _set_lang(self, lang: str):
        if lang == self.lang:
            return
        self.lang = lang
        for w in self.winfo_children():
            w.destroy()
        self._build_ui()
        self.refresh_view()

    def _build_ui(self):
        plat = "macOS" if platform.system().lower() == "darwin" else "Linux"
        self.title(f"{self.t('title')} — {plat}")

        # 1. Menu bar
        mb = tk.Menu(self, bg="#252525", fg=self.fg, activebackground="#353535", activeforeground="#FFFFFF", bd=0)
        m_file = tk.Menu(mb, tearoff=0, bg="#252525", fg=self.fg, activebackground="#353535", activeforeground="#FFFFFF")
        m_file.add_command(label=self.t("open_arc"), command=self.cmd_pick_archive)
        m_file.add_command(label=self.t("new_folder"), command=self.cmd_new_folder)
        m_file.add_separator()
        m_file.add_command(label=self.t("exit"), command=self.destroy)
        mb.add_cascade(label=self.t("menu_file"), menu=m_file)

        m_cmd = tk.Menu(mb, tearoff=0, bg="#252525", fg=self.fg, activebackground="#353535", activeforeground="#FFFFFF")
        m_cmd.add_command(label=self.t("add_arc"), command=self.cmd_add)
        m_cmd.add_command(label=self.t("extract"), command=self.cmd_extract)
        m_cmd.add_command(label=self.t("extract_sel"), command=self.cmd_extract_selected)
        m_cmd.add_command(label=self.t("test"), command=self.cmd_test)
        m_cmd.add_separator()
        m_cmd.add_command(label=self.t("delete"), command=self.cmd_delete)
        mb.add_cascade(label=self.t("menu_cmd"), menu=m_cmd)

        m_tools = tk.Menu(mb, tearoff=0, bg="#252525", fg=self.fg, activebackground="#353535", activeforeground="#FFFFFF")
        m_tools.add_command(label=self.t("repair"), command=self.cmd_repair)
        m_tools.add_command(label=self.t("comment"), command=self.toggle_comment_panel)
        m_tools.add_command(label=self.t("edit_comment"), command=self.cmd_edit_comment)
        m_tools.add_command(label=self.t("lock_arc"), command=self.cmd_lock_archive)
        m_tools.add_separator()
        m_tools.add_command(label=self.t("batch_conv"), command=self.cmd_batch_convert)
        mb.add_cascade(label=self.t("menu_tools"), menu=m_tools)

        m_opts = tk.Menu(mb, tearoff=0, bg="#252525", fg=self.fg, activebackground="#353535", activeforeground="#FFFFFF")
        m_lang = tk.Menu(m_opts, tearoff=0, bg="#252525", fg=self.fg, activebackground="#353535", activeforeground="#FFFFFF")
        m_lang.add_command(label="Türkçe", command=lambda: self._set_lang("tr"))
        m_lang.add_command(label="English", command=lambda: self._set_lang("en"))
        m_opts.add_cascade(label=self.t("lang_menu"), menu=m_lang)
        mb.add_cascade(label=self.t("menu_opts"), menu=m_opts)

        m_help = tk.Menu(mb, tearoff=0, bg="#252525", fg=self.fg, activebackground="#353535", activeforeground="#FFFFFF")
        m_help.add_command(label=self.t("menu_feedback"), command=self.cmd_feedback)
        m_help.add_separator()
        m_help.add_command(label=self.t("about"), command=self.cmd_about)
        mb.add_cascade(label=self.t("menu_help"), menu=m_help)

        mb.add_command(label=self.t("menu_feedback"), command=self.cmd_feedback)
        self.config(menu=mb)

        # 2. Classic WinRAR-style Toolbar
        tb = tk.Frame(self, bg=self.bar, pady=6, padx=8, highlightbackground=self.border, highlightthickness=1)
        tb.pack(fill=tk.X)
        buttons = [
            (self.t("tb_add"), self.cmd_add, self.accent),
            (self.t("tb_ext"), self.cmd_extract, "#57D163"),
            (self.t("tb_test"), self.cmd_test, "#F2B84B"),
            (self.t("tb_view"), self.cmd_open_selected, self.fg),
            (self.t("tb_repair"), self.cmd_repair, "#E89B48"),
            (self.t("tb_comment"), self.toggle_comment_panel, "#A78BFA"),
            (self.t("tb_info"), self.cmd_info, self.fg),
            (self.t("tb_del"), self.cmd_delete, "#F16C6C"),
        ]
        for lbl, fn, col in buttons:
            b = tk.Button(tb, text=lbl, command=fn, bg=self.bar, fg=col,
                          activebackground=self.hover, activeforeground="#FFFFFF",
                          relief=tk.FLAT, padx=10, pady=6, font=("DejaVu Sans", 10, "bold"), cursor="hand2")
            b.pack(side=tk.LEFT, padx=2)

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
        tk.Label(nav, text=self.t("filter"), bg="#1F1F1F", fg=self.sub, font=("DejaVu Sans", 9)).pack(side=tk.RIGHT, padx=4)

        # 4. Main Split: Left Sidebar + Center File/Archive Table + Optional Right Comment Panel
        self.paned = tk.PanedWindow(self, orient=tk.HORIZONTAL, bg=self.border, sashwidth=3, bd=0)
        self.paned.pack(fill=tk.BOTH, expand=True)

        side = tk.Frame(self.paned, bg=self.panel, width=195)
        self.paned.add(side, minsize=150)
        tk.Label(side, text=self.t("quick"), bg=self.panel, fg=self.sub,
                 font=("DejaVu Sans", 9, "bold"), anchor="w").pack(fill=tk.X, padx=10, pady=(10, 4))
        self.side_btns = {}
        home = os.path.expanduser("~")
        places = [
            (self.t("home"), home),
            (self.t("desktop"), os.path.join(home, "Desktop")),
            (self.t("downloads"), os.path.join(home, "Downloads")),
            (self.t("docs"), os.path.join(home, "Documents")),
            (self.t("root"), "/"),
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

        right = tk.Frame(self.paned, bg=self.panel)
        self.paned.add(right, minsize=460)

        # Archive banner
        self.banner = tk.Frame(right, bg="#1B3147", padx=10, pady=6)
        self.banner_lbl = tk.Label(self.banner, text="", bg="#1B3147", fg=self.accent, font=("DejaVu Sans", 10, "bold"))
        self.banner_lbl.pack(side=tk.LEFT)
        tk.Button(self.banner, text=self.t("back_folder"), command=self.close_archive,
                  bg="#284664", fg="#FFFFFF", relief=tk.FLAT, padx=10, pady=2, cursor="hand2").pack(side=tk.RIGHT)

        cols = ("size", "type", "date")
        self.tree = ttk.Treeview(right, columns=cols, selectmode="extended")
        self.tree.heading("#0", text=self.t("col_name"), anchor="w", command=lambda: self._sort_by("name"))
        self.tree.heading("size", text=self.t("col_size"), anchor="e", command=lambda: self._sort_by("size"))
        self.tree.heading("type", text=self.t("col_type"), anchor="w", command=lambda: self._sort_by("type"))
        self.tree.heading("date", text=self.t("col_date"), anchor="w", command=lambda: self._sort_by("date"))
        self.tree.column("#0", width=380, stretch=True)
        self.tree.column("size", width=105, anchor="e", stretch=False)
        self.tree.column("type", width=110, anchor="w", stretch=False)
        self.tree.column("date", width=140, anchor="w", stretch=False)
        self._update_sort_headers()

        ysb = ttk.Scrollbar(right, orient=tk.VERTICAL, command=self.tree.yview)
        self.tree.configure(yscrollcommand=ysb.set)
        self.tree.pack(side=tk.LEFT, fill=tk.BOTH, expand=True)
        ysb.pack(side=tk.RIGHT, fill=tk.Y)

        # Collapsible Right Comment Side Panel (WinRAR-style)
        self.comment_frame = tk.Frame(self.paned, bg="#1E1E1E", width=260)
        hdr_c = tk.Frame(self.comment_frame, bg="#252525", padx=8, pady=6)
        hdr_c.pack(fill=tk.X)
        tk.Label(hdr_c, text="💬 " + self.t("comment_title"), bg="#252525", fg=self.accent,
                 font=("DejaVu Sans", 9, "bold")).pack(side=tk.LEFT)
        tk.Button(hdr_c, text="✕", command=self.toggle_comment_panel, bg="#252525", fg=self.sub,
                  relief=tk.FLAT, cursor="hand2").pack(side=tk.RIGHT)
        self.comment_text = tk.Text(self.comment_frame, bg="#141414", fg=self.fg, insertbackground=self.accent,
                                    relief=tk.FLAT, wrap=tk.WORD, font=("DejaVu Sans", 9), padx=8, pady=8)
        self.comment_text.pack(fill=tk.BOTH, expand=True, padx=6, pady=6)
        self.btn_save_comment = tk.Button(self.comment_frame, text=self.t("save_comment"), command=self._save_comment_from_panel,
                                          bg="#0078D4", fg="#FFFFFF", relief=tk.FLAT, pady=5, cursor="hand2",
                                          font=("DejaVu Sans", 9, "bold"))
        self.btn_save_comment.pack(fill=tk.X, padx=6, pady=(0, 8))

        self.tree.bind("<Double-1>", lambda e: self.cmd_open_selected())
        self.tree.bind("<Return>", lambda e: self.cmd_open_selected())
        self.tree.bind("<space>", lambda e: self.cmd_quick_preview())
        self.tree.bind("<BackSpace>", lambda e: self.go_up())
        self.tree.bind("<Delete>", lambda e: self.cmd_delete())
        self.tree.bind("<Button-3>", self._show_context_menu)
        self.bind("<Control-a>", self._cmd_select_all_real)
        self.bind("<Control-A>", self._cmd_select_all_real)
        self.bind("<Alt-Return>", lambda e: self.cmd_properties())
        self.bind("<Alt-r>", lambda e: self.cmd_repair())
        self.bind("<Alt-m>", lambda e: self.toggle_comment_panel())
        self.bind("<Alt-l>", lambda e: self.cmd_lock_archive())

        # 5. Status bar with live progress
        st = tk.Frame(self, bg="#1F1F1F", pady=5, padx=10)
        st.pack(fill=tk.X)
        self.status_lbl = tk.Label(st, text=self.t("ready"), bg="#1F1F1F", fg=self.sub, font=("DejaVu Sans", 9))
        self.status_lbl.pack(side=tk.LEFT)
        self.prog = ttk.Progressbar(st, style="Dark.Horizontal.TProgressbar", length=200, mode="determinate", maximum=100)
        cli_txt = self.t("engine_ok") if self.cli else self.t("engine_missing")
        tk.Label(st, text=f"Asym v{APP_VERSION} · {cli_txt}", bg="#1F1F1F", fg="#787878", font=("DejaVu Sans", 9)).pack(side=tk.RIGHT)

    def _sort_by(self, col: str):
        if self.sort_col == col:
            self.sort_asc = not self.sort_asc
        else:
            self.sort_col = col
            self.sort_asc = True
        self._update_sort_headers()
        self.refresh_view()

    def _update_sort_headers(self):
        arrow = " ▲" if self.sort_asc else " ▼"
        self.tree.heading("#0", text=self.t("col_name") + (arrow if self.sort_col == "name" else ""))
        self.tree.heading("size", text=self.t("col_size") + (arrow if self.sort_col == "size" else ""))
        self.tree.heading("type", text=self.t("col_type") + (arrow if self.sort_col == "type" else ""))
        self.tree.heading("date", text=self.t("col_date") + (arrow if self.sort_col == "date" else ""))

    def toggle_comment_panel(self):
        if self.comment_visible:
            self.paned.forget(self.comment_frame)
            self.comment_visible = False
        else:
            self.paned.add(self.comment_frame, minsize=220)
            self.comment_visible = True
            self._refresh_comment_panel()

    def _refresh_comment_panel(self):
        if not self.comment_visible:
            return
        self.comment_text.configure(state=tk.NORMAL)
        self.comment_text.delete("1.0", tk.END)
        arc = self.open_archive
        if arc and arc["format"] in ("AYZ", "ASYC"):
            c = arc.get("comment", "")
            locked = arc.get("locked", False)
            self.comment_text.insert("1.0", c if c else self.t("no_comment"))
            self.btn_save_comment.configure(state=tk.DISABLED if locked else tk.NORMAL)
            if locked:
                self.comment_text.configure(state=tk.DISABLED)
        else:
            self.comment_text.insert("1.0", self.t("no_comment"))
            self.btn_save_comment.configure(state=tk.DISABLED)

    def _save_comment_from_panel(self):
        arc = self.open_archive
        if not arc or arc["format"] not in ("AYZ", "ASYC") or not self.cli:
            return
        txt = self.comment_text.get("1.0", tk.END).strip()
        if txt == self.t("no_comment"):
            txt = ""

        def work():
            p = subprocess.run([self.cli, "meta", arc["path"], "--comment", txt], capture_output=True, text=True)
            if p.returncode != 0:
                raise RuntimeError(p.stderr.strip() or "Failed to update comment")
            arc["comment"] = txt

        self._run_bg("Updating comment...", work, lambda _: self._refresh_comment_panel())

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
                cm.add_command(label=self.t("tb_view"), command=self.cmd_open_selected)
                if len(sel) == 1 and not sel[0].get("is_dir"):
                    cm.add_command(label="Quick Preview (Space)" if self.lang == "en" else "Hızlı Önizleme (Space)", command=self.cmd_quick_preview)
                cm.add_command(label=self.t("extract_sel"), command=self.cmd_extract_selected)
                cm.add_separator()
            cm.add_command(label=self.t("extract"), command=self.cmd_extract)
            cm.add_command(label=self.t("test"), command=self.cmd_test)
            cm.add_command(label=self.t("comment"), command=self.toggle_comment_panel)
            cm.add_command(label=self.t("lock_arc"), command=self.cmd_lock_archive)
            cm.add_command(label=self.t("tb_info"), command=self.cmd_info)
            cm.add_command(label="Properties (Alt+Enter)" if self.lang == "en" else "Özellikler (Alt+Enter)", command=self.cmd_properties)
            cm.add_separator()
            cm.add_command(label=self.t("back_folder"), command=self.close_archive)
        elif not sel:
            cm.add_command(label=self.t("new_folder"), command=self.cmd_new_folder)
            cm.add_command(label="↻", command=self.refresh_view)
            cm.add_separator()
            cm.add_command(label=self.t("add_arc"), command=lambda: self.pack_paths([self.cur_dir]))
            cm.add_command(label="Properties (Alt+Enter)" if self.lang == "en" else "Özellikler (Alt+Enter)", command=self.cmd_properties)
        elif len(sel) == 1 and sel[0]["is_archive"]:
            cm.add_command(label=self.t("open_arc"), command=self.cmd_open_selected)
            cm.add_separator()
            cm.add_command(label=self.t("extract"), command=self.cmd_extract)
            cm.add_command(label=self.t("test"), command=self.cmd_test)
            cm.add_command(label=self.t("repair"), command=self.cmd_repair)
            cm.add_command(label=self.t("lock_arc"), command=self.cmd_lock_archive)
            cm.add_command(label=self.t("tb_info"), command=self.cmd_info)
            cm.add_separator()
            cm.add_command(label=self.t("delete"), command=self.cmd_delete)
            cm.add_command(label="Properties (Alt+Enter)" if self.lang == "en" else "Özellikler (Alt+Enter)", command=self.cmd_properties)
        else:
            if len(sel) == 1:
                cm.add_command(label=self.t("tb_view"), command=self.cmd_open_selected)
                if not sel[0].get("is_dir"):
                    cm.add_command(label="Quick Preview (Space)" if self.lang == "en" else "Hızlı Önizleme (Space)", command=self.cmd_quick_preview)
                cm.add_separator()
            cm.add_command(label=self.t("add_arc"), command=self.cmd_add)
            cm.add_separator()
            cm.add_command(label=self.t("delete"), command=self.cmd_delete)
            cm.add_command(label="Properties (Alt+Enter)" if self.lang == "en" else "Özellikler (Alt+Enter)", command=self.cmd_properties)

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

    def _fmt_mtime(self, ts) -> str:
        if not ts or ts <= 0:
            return ""
        try:
            return datetime.datetime.fromtimestamp(ts).strftime("%d.%m.%Y %H:%M")
        except Exception:
            return ""

    def _sort_key_tuple(self, is_dir: bool, name: str, size: int, typ: str, mtime: float = 0.0):
        if self.sort_col == "size":
            return size
        elif self.sort_col == "type":
            return typ.lower()
        elif self.sort_col == "date":
            return mtime
        return name.lower()

    def refresh_view(self):
        self.tree.delete(*self.tree.get_children())
        self.rows_meta.clear()
        flt = self.filter_var.get().strip().lower()

        if self.open_archive:
            arc = self.open_archive
            self.banner.pack(fill=tk.X, before=self.tree)
            ratio = (1.0 - arc["archive_bytes"] / max(1, arc["raw_bytes"])) * 100.0 if arc["raw_bytes"] > 0 else 0.0
            lock_txt = f" · {self.t('locked_badge')}" if arc.get("locked") else ""
            self.banner_lbl.config(
                text=f"{os.path.basename(arc['path'])} · {arc['format']}{lock_txt} · {fmt_bytes(arc['raw_bytes'])} → {fmt_bytes(arc['archive_bytes'])} ({max(0, ratio):.1f}% {self.t('savings')}) · {len(arc['entries'])} {self.t('items')}"
            )
            self.addr_var.set(arc["path"] + ("/" + self.arc_subdir if self.arc_subdir else ""))
            iid = self.tree.insert("", tk.END, text="📁 ..", values=("", self.t("parent_dir"), ""))
            self.rows_meta[iid] = {"is_parent": True}

            prefix = (self.arc_subdir + "/") if self.arc_subdir else ""
            dir_mtime = {}
            dirs_list = []
            files_list = []
            for e in arc["entries"]:
                full = e["name"].lstrip("/")
                mt = float(e.get("mtime", 0) or 0)
                if flt:
                    if flt not in full.lower():
                        continue
                    is_d = e.get("is_dir", False)
                    typ = self.t("folder") if is_d else (os.path.splitext(full)[1].lstrip(".").upper() or self.t("file"))
                    (dirs_list if is_d else files_list).append((full, full, 0 if is_d else e["size"], typ, is_d, mt))
                    continue
                if not full.startswith(prefix):
                    continue
                rest = full[len(prefix):]
                if not rest:
                    continue
                if "/" in rest:
                    dname = rest.split("/", 1)[0]
                    if dname not in dir_mtime:
                        dir_mtime[dname] = mt
                    elif mt > dir_mtime[dname]:
                        dir_mtime[dname] = mt
                elif not e.get("is_dir"):
                    typ = os.path.splitext(rest)[1].lstrip(".").upper() or self.t("file")
                    files_list.append((rest, full, e["size"], typ, False, mt))

            for dname, mt in dir_mtime.items():
                dirs_list.append((dname, prefix + dname + "/", 0, self.t("folder"), True, mt))

            dirs_list.sort(key=lambda r: self._sort_key_tuple(True, r[0], r[2], r[3], r[5]), reverse=not self.sort_asc)
            files_list.sort(key=lambda r: self._sort_key_tuple(False, r[0], r[2], r[3], r[5]), reverse=not self.sort_asc)
            for disp, full, sz, typ, is_d, mt in dirs_list + files_list:
                icon = "📁 " if is_d else "📄 "
                iid = self.tree.insert("", tk.END, text=icon + disp, values=("" if is_d else fmt_bytes(sz), typ, self._fmt_mtime(mt)))
                self.rows_meta[iid] = {"path": full, "is_dir": is_d, "is_archive": False}
            self.status_lbl.config(text=f"{self.t('archive')}: {len(arc['entries'])} {self.t('items')}")
            if arc.get("comment") and not self.comment_visible:
                self.toggle_comment_panel()
            else:
                self._refresh_comment_panel()
        else:
            self.banner.pack_forget()
            self.addr_var.set(self.cur_dir)
            par = os.path.dirname(self.cur_dir)
            if par and par != self.cur_dir and not flt:
                iid = self.tree.insert("", tk.END, text="📁 ..", values=("", self.t("parent_dir"), ""))
                self.rows_meta[iid] = {"is_parent": True}
            try:
                dirs_list = []
                files_list = []
                total_sz = 0
                cnt = 0
                for ent in os.scandir(self.cur_dir):
                    if ent.name.startswith("."):
                        continue
                    if flt and flt not in ent.name.lower():
                        continue
                    is_d = ent.is_dir()
                    is_a = (not is_d) and is_archive(ent.path)
                    try:
                        st = ent.stat()
                        sz = 0 if is_d else st.st_size
                        mt = float(st.st_mtime)
                    except OSError:
                        sz = 0
                        mt = 0.0
                    total_sz += sz
                    cnt += 1
                    typ = self.t("folder") if is_d else (self.t("archive") if is_a else (os.path.splitext(ent.name)[1].lstrip(".").upper() or self.t("file")))
                    (dirs_list if is_d else files_list).append((ent.name, ent.path, sz, typ, is_d, is_a, mt))

                dirs_list.sort(key=lambda r: self._sort_key_tuple(True, r[0], r[2], r[3], r[6]), reverse=not self.sort_asc)
                files_list.sort(key=lambda r: self._sort_key_tuple(False, r[0], r[2], r[3], r[6]), reverse=not self.sort_asc)
                for nm, fp, sz, typ, is_d, is_a, mt in dirs_list + files_list:
                    icon = "📁 " if is_d else ("🗜 " if is_a else "📄 ")
                    iid = self.tree.insert("", tk.END, text=icon + nm, values=("" if is_d else fmt_bytes(sz), typ, self._fmt_mtime(mt)))
                    self.rows_meta[iid] = {"path": fp, "is_dir": is_d, "is_archive": is_a}
                self.status_lbl.config(text=f"{self.t('total')}: {cnt} {self.t('items')} ({fmt_bytes(total_sz)})")
            except Exception as ex:
                self.status_lbl.config(text=f"{self.t('error')}: {ex}")
            self._refresh_comment_panel()
        self._sync_sidebar()

    def _run_cli_with_progress(self, cmd, env, prefix_label: str):
        """Runs asym-cli with --progress and updates status bar + determinate progressbar live."""
        full_cmd = list(cmd) + ["--progress"]
        t0 = time.time()
        proc = subprocess.Popen(full_cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env)
        stderr_lines = []

        def read_err():
            for line in proc.stderr:
                s = line.strip()
                if s.startswith("ASYM_PROGRESS "):
                    parts = s.split(" ", 4)
                    if len(parts) >= 4:
                        try:
                            done_b = int(parts[2])
                            tot_b = max(1, int(parts[3]))
                            pct = min(100, int(done_b * 100 / tot_b))
                            item = parts[4].strip() if len(parts) >= 5 else ""
                            elapsed = max(0.05, time.time() - t0)
                            eta = f" · ~{elapsed * (100 - pct) / pct:.0f}s" if 2 <= pct < 100 else ""
                            msg = f"{prefix_label} {pct}%{eta}" + (f" · {os.path.basename(item)}" if item else "")
                            self.after(0, lambda m=msg, p=pct: self._set_progress(m, p))
                            continue
                        except Exception:
                            pass
                stderr_lines.append(line)

        th = threading.Thread(target=read_err, daemon=True)
        th.start()
        out = proc.stdout.read()
        th.join()
        rc = proc.wait()
        return rc, out, "".join(stderr_lines)

    def _set_progress(self, msg: str, pct: int):
        self.status_lbl.config(text=msg)
        self.prog.configure(mode="determinate", value=max(0, min(100, pct)))

    def _run_bg(self, label: str, fn, on_done=None, determinate: bool = False):
        if self.busy:
            return
        self.busy = True
        self.status_lbl.config(text=label)
        self.prog.configure(mode="determinate" if determinate else "indeterminate", value=0)
        self.prog.pack(side=tk.RIGHT, padx=10)
        if not determinate:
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
            self.status_lbl.config(text=f"{self.t('error')}: {err}")
            messagebox.showerror(self.t("title"), err)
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
                    raise RuntimeError(self.t("engine_missing"))
                cmd = [self.cli, "list", path, "--json"]
                env = os.environ.copy()
                if password:
                    cmd += ["--password-env", "ASYM_GUI_PW"]
                    env["ASYM_GUI_PW"] = password
                p = subprocess.run(cmd, capture_output=True, text=True, env=env)
                if p.returncode != 0:
                    if "ENCRYPTED_ARCHIVE" in p.stderr or "WRONG_PASSWORD" in p.stderr:
                        return {"need_pw": True, "wrong": "WRONG_PASSWORD" in p.stderr}
                    raise RuntimeError(p.stderr.strip() or "Archive could not be opened.")
                data = json.loads(p.stdout)
                comment = ""
                locked = False
                try:
                    mp = subprocess.run([self.cli, "meta", path, "--json"], capture_output=True, text=True)
                    if mp.returncode == 0 and mp.stdout.strip().startswith("{"):
                        md = json.loads(mp.stdout)
                        comment = md.get("comment", "") or ""
                        locked = bool(md.get("locked", False))
                except Exception:
                    pass
                return {
                    "path": path,
                    "format": "AYZ" if low.endswith(".ayz") else "ASYC",
                    "entries": data.get("files", []),
                    "raw_bytes": data.get("raw_bytes", 0),
                    "archive_bytes": arc_bytes,
                    "password": password,
                    "comment": comment,
                    "locked": locked,
                }
            if low.endswith((".zip", ".apk", ".jar")):
                entries = []
                raw = 0
                with zipfile.ZipFile(path, "r") as zf:
                    for info in zf.infolist():
                        raw += info.file_size
                        mt = 0
                        try:
                            mt = int(datetime.datetime(*info.date_time).timestamp())
                        except Exception:
                            mt = 0
                        entries.append({"name": info.filename, "size": info.file_size, "mtime": mt, "is_dir": info.is_dir()})
                return {"path": path, "format": "ZIP", "entries": entries, "raw_bytes": raw, "archive_bytes": arc_bytes, "password": "", "comment": "", "locked": False}
            if low.endswith((".tar", ".tar.gz", ".tgz")):
                entries = []
                raw = 0
                with tarfile.open(path, "r:*") as tf:
                    for m in tf.getmembers():
                        raw += m.size
                        entries.append({"name": m.name, "size": m.size, "mtime": int(m.mtime or 0), "is_dir": m.isdir()})
                return {"path": path, "format": "TAR", "entries": entries, "raw_bytes": raw, "archive_bytes": arc_bytes, "password": "", "comment": "", "locked": False}
            raise RuntimeError("External tool (7z/unrar) required for this format.")

        def done(res):
            if res.get("need_pw"):
                msg = self.t("pw_wrong") if res.get("wrong") else self.t("pw_prompt")
                pw = simpledialog.askstring(self.t("pw_title"), msg, show="*", parent=self)
                if pw:
                    self.open_archive_file(path, pw)
                return
            self.open_archive = res
            self.arc_subdir = ""
            self.cur_dir = os.path.dirname(os.path.abspath(path))

        self._run_bg(os.path.basename(path) + "...", work, done)

    def cmd_pick_archive(self):
        p = filedialog.askopenfilename(title=self.t("open_arc"), filetypes=[("Archives", "*.ayz *.asyc *.zip *.tar *.tar.gz *.tgz"), ("All", "*.*")])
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
                ext = os.path.splitext(meta["path"])[1].lower()
                if ext in DEPENDENT_RUN_EXTS:
                    # Extract full archive to temp so sibling libs/assets are present beside the runnable file
                    tmp = tempfile.mkdtemp(prefix="asym-run-")
                    rel = meta["path"].lstrip("/")
                    def work_all():
                        arc = self.open_archive
                        if arc["format"] in ("AYZ", "ASYC"):
                            cmd = [self.cli, "unpack", arc["path"], tmp]
                            env = os.environ.copy()
                            if arc["password"]:
                                cmd += ["--password-env", "ASYM_GUI_PW"]
                                env["ASYM_GUI_PW"] = arc["password"]
                            p = subprocess.run(cmd, capture_output=True, text=True, env=env)
                            if p.returncode != 0:
                                raise RuntimeError(p.stderr.strip())
                        elif arc["format"] == "ZIP":
                            with zipfile.ZipFile(arc["path"], "r") as zf:
                                zf.extractall(tmp)
                        elif arc["format"] == "TAR":
                            with tarfile.open(arc["path"], "r:*") as tf:
                                tf.extractall(tmp)
                        return os.path.join(tmp, rel)
                    self._run_bg(os.path.basename(rel) + "...", work_all, lambda p: open_with_os(p))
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
            open_with_os(meta["path"])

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

        self._run_bg(member + "...", work, lambda _: open_with_os(dst))

    def cmd_add(self):
        sel = self._selected_items()
        paths = [x["path"] for x in sel] if (self.open_archive is None and sel) else []
        if not paths:
            chosen = filedialog.askopenfilenames(title=self.t("add_arc"))
            if not chosen:
                return
            paths = list(chosen)
        self.pack_paths(paths)

    def pack_paths(self, paths):
        base = os.path.splitext(os.path.basename(paths[0].rstrip("/")))[0] if len(paths) == 1 else os.path.basename(self.cur_dir.rstrip("/")) or "archive"
        default_out = os.path.join(self.cur_dir, base + ".ayz")

        dlg = tk.Toplevel(self)
        dlg.title(self.t("pack_title"))
        dlg.configure(bg=self.bg)
        dlg.geometry("540x430")
        dlg.transient(self)
        dlg.grab_set()

        out_var = tk.StringVar(value=default_out)
        preset_var = tk.StringVar(value="balanced")
        rec_var = tk.StringVar(value="0")
        pw_var = tk.StringVar()
        comment_var = tk.StringVar()
        lock_var = tk.BooleanVar(value=False)

        pad = dict(padx=14, pady=4)
        tk.Label(dlg, text=self.t("pack_out"), bg=self.bg, fg=self.sub, anchor="w").pack(fill=tk.X, padx=14, pady=(12, 2))
        row1 = tk.Frame(dlg, bg=self.bg)
        row1.pack(fill=tk.X, **pad)
        tk.Entry(row1, textvariable=out_var, bg="#141414", fg=self.fg, insertbackground=self.accent, relief=tk.FLAT).pack(side=tk.LEFT, fill=tk.X, expand=True, ipady=4)

        def pick_out():
            p = filedialog.asksaveasfilename(parent=dlg, initialdir=self.cur_dir, initialfile=base + ".ayz",
                                             defaultextension=".ayz", filetypes=[("Asym (*.ayz)", "*.ayz"), ("ZIP (*.zip)", "*.zip")])
            if p:
                out_var.set(p)

        tk.Button(row1, text=self.t("browse"), command=pick_out, bg="#2C2C2C", fg=self.fg, relief=tk.FLAT, padx=10).pack(side=tk.RIGHT, padx=(6, 0))

        tk.Label(dlg, text=self.t("pack_preset"), bg=self.bg, fg=self.sub, anchor="w").pack(fill=tk.X, padx=14, pady=(8, 2))
        pr_frame = tk.Frame(dlg, bg=self.bg)
        pr_frame.pack(fill=tk.X, **pad)
        for val, key in (("fast", "preset_fast"), ("balanced", "preset_bal"), ("max", "preset_max")):
            tk.Radiobutton(pr_frame, text=self.t(key), variable=preset_var, value=val,
                           bg=self.bg, fg=self.fg, selectcolor="#141414", activebackground=self.bg, activeforeground=self.fg, anchor="w").pack(fill=tk.X)

        tk.Label(dlg, text=self.t("pack_rec"), bg=self.bg, fg=self.sub, anchor="w").pack(fill=tk.X, padx=14, pady=(8, 2))
        rec_frame = tk.Frame(dlg, bg=self.bg)
        rec_frame.pack(fill=tk.X, **pad)
        for val, lbl in (("0", self.t("rec_none")), ("3", "3%"), ("5", "5%"), ("10", "10%")):
            tk.Radiobutton(rec_frame, text=lbl, variable=rec_var, value=val,
                           bg=self.bg, fg=self.fg, selectcolor="#141414", activebackground=self.bg, activeforeground=self.fg).pack(side=tk.LEFT, padx=(0, 12))

        tk.Label(dlg, text=self.t("pack_pw"), bg=self.bg, fg=self.sub, anchor="w").pack(fill=tk.X, padx=14, pady=(8, 2))
        tk.Entry(dlg, textvariable=pw_var, show="*", bg="#141414", fg=self.fg, insertbackground=self.accent, relief=tk.FLAT).pack(fill=tk.X, padx=14, ipady=4)

        tk.Label(dlg, text=self.t("pack_comment"), bg=self.bg, fg=self.sub, anchor="w").pack(fill=tk.X, padx=14, pady=(8, 2))
        tk.Entry(dlg, textvariable=comment_var, bg="#141414", fg=self.fg, insertbackground=self.accent, relief=tk.FLAT).pack(fill=tk.X, padx=14, ipady=4)

        tk.Checkbutton(dlg, text=self.t("pack_lock"), variable=lock_var, bg=self.bg, fg=self.fg,
                       selectcolor="#141414", activebackground=self.bg, activeforeground=self.fg, anchor="w").pack(fill=tk.X, padx=14, pady=(8, 4))

        chosen = {"ok": False}

        def on_ok():
            chosen["ok"] = True
            dlg.destroy()

        btn_row = tk.Frame(dlg, bg=self.bg)
        btn_row.pack(fill=tk.X, padx=14, pady=12)
        tk.Button(btn_row, text=self.t("cancel"), command=dlg.destroy, bg="#2C2C2C", fg=self.fg, relief=tk.FLAT, padx=14, pady=5).pack(side=tk.RIGHT)
        tk.Button(btn_row, text=self.t("start"), command=on_ok, bg="#0078D4", fg="#FFFFFF", relief=tk.FLAT, padx=18, pady=5, font=("DejaVu Sans", 9, "bold")).pack(side=tk.RIGHT, padx=(0, 8))

        self.wait_window(dlg)
        if not chosen["ok"]:
            return
        out = out_var.get().strip()
        if not out:
            return
        if os.path.exists(out):
            choice, new_path = self._ask_file_conflict(out)
            if choice == "cancel":
                return
            if choice == "rename":
                out = new_path
        preset = preset_var.get()
        rec_pct = int(rec_var.get())
        pw = pw_var.get()
        comment = comment_var.get().strip()
        lock = lock_var.get()

        def work():
            t0 = time.time()
            if out.lower().endswith((".ayz", ".asyc")):
                if not self.cli:
                    raise RuntimeError(self.t("engine_missing"))
                if os.path.exists(out):
                    os.remove(out)
                cmd = [self.cli, "pack", out] + paths + ["--preset", preset]
                if rec_pct in (3, 5, 10):
                    cmd += ["--recovery", str(rec_pct)]
                if comment:
                    cmd += ["--comment", comment]
                if lock:
                    cmd.append("--lock")
                env = os.environ.copy()
                if pw:
                    cmd += ["--password-env", "ASYM_GUI_PW"]
                    env["ASYM_GUI_PW"] = pw
                rc, _, err = self._run_cli_with_progress(cmd, env, os.path.basename(out))
                if rc != 0:
                    raise RuntimeError(err.strip() or "Pack failed.")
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

        self._run_bg(os.path.basename(out) + "...", work,
                     lambda sec: self.status_lbl.config(text=f"{os.path.basename(out)} ({fmt_bytes(os.path.getsize(out))} · {sec:.2f} s)"),
                     determinate=out.lower().endswith((".ayz", ".asyc")))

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
        dest = filedialog.askdirectory(title=self.t("extract"), initialdir=self.cur_dir)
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
                    rc, _, err = self._run_cli_with_progress(cmd, env, os.path.basename(arc_path))
                    if rc != 0:
                        raise RuntimeError(err.strip() or "Extract failed.")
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

        self._run_bg(os.path.basename(arc_path) + "...", work,
                     lambda sec: self.status_lbl.config(text=f"OK ({sec:.2f} s)"),
                     determinate=arc_path.lower().endswith((".ayz", ".asyc")))

    def cmd_extract_selected(self):
        if not self.open_archive:
            self.cmd_extract()
            return
        sel = self._selected_items()
        if not sel:
            self.cmd_extract()
            return
        dest = filedialog.askdirectory(title=self.t("extract_sel"), initialdir=self.cur_dir)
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
                    rc, _, err = self._run_cli_with_progress(cmd, env, os.path.basename(arc["path"]))
                    if rc != 0:
                        raise RuntimeError(err.strip())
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

        self._run_bg(f"{len(sel)} {self.t('items')}...", work,
                     lambda _: self.status_lbl.config(text=f"OK ({len(sel)} {self.t('items')})"),
                     determinate=arc["format"] in ("AYZ", "ASYC"))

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
                rc, _, err = self._run_cli_with_progress(cmd, env, "SHA-256")
                if rc != 0:
                    raise RuntimeError(err.strip() or "Verification failed!")
            elif arc.lower().endswith(".zip"):
                with zipfile.ZipFile(arc, "r") as zf:
                    bad = zf.testzip()
                    if bad:
                        raise RuntimeError(f"Corrupt entry: {bad}")
            return time.time() - t0

        self._run_bg("SHA-256...", work,
                     lambda sec: messagebox.showinfo(self.t("title"), self.t("test_ok", sec=sec)),
                     determinate=arc.lower().endswith((".ayz", ".asyc")))

    def cmd_repair(self):
        arc = self._active_archive_path()
        if not arc or not arc.lower().endswith((".ayz", ".asyc")):
            arc = filedialog.askopenfilename(title=self.t("repair"), filetypes=[("Asym (*.ayz *.asyc)", "*.ayz *.asyc")])
            if not arc:
                return
        if not self.cli:
            messagebox.showerror(self.t("title"), self.t("engine_missing"))
            return
        base, ext = os.path.splitext(arc)
        out_path = filedialog.asksaveasfilename(title=self.t("repair"), initialdir=os.path.dirname(arc),
                                                initialfile=os.path.basename(base) + "_repaired" + ext, defaultextension=ext)
        if not out_path:
            return

        def work():
            p = subprocess.run([self.cli, "repair", arc, out_path], capture_output=True, text=True)
            if p.returncode != 0:
                raise RuntimeError(p.stderr.strip() or p.stdout.strip() or "Repair failed.")
            info = {}
            for line in p.stdout.splitlines():
                if line.strip().startswith("{"):
                    info = json.loads(line.strip())
            return (info, out_path)

        self._run_bg("Reed-Solomon...", work, lambda res: messagebox.showinfo(
            self.t("title"),
            self.t("repair_ok", rep=res[0].get("repaired_sectors", 0), dmg=res[0].get("damaged_sectors", 0),
                   sha=res[0].get("sha256_verified", True), out=res[1])
        ))

    def cmd_edit_comment(self):
        arc = self._active_archive_path()
        if not arc or not arc.lower().endswith((".ayz", ".asyc")):
            return
        if not self.cli:
            return
        cur = self.open_archive.get("comment", "") if (self.open_archive and self.open_archive["path"] == arc) else ""
        txt = simpledialog.askstring(self.t("comment_title"), self.t("pack_comment"), initialvalue=cur, parent=self)
        if txt is None:
            return

        def work():
            p = subprocess.run([self.cli, "meta", arc, "--comment", txt], capture_output=True, text=True)
            if p.returncode != 0:
                raise RuntimeError(p.stderr.strip() or "Failed to set comment.")
            if self.open_archive and self.open_archive["path"] == arc:
                self.open_archive["comment"] = txt

        self._run_bg("...", work, lambda _: self._refresh_comment_panel())

    def cmd_lock_archive(self):
        arc = self._active_archive_path()
        if not arc or not arc.lower().endswith((".ayz", ".asyc")) or not self.cli:
            return
        if not messagebox.askyesno(self.t("title"), self.t("lock_confirm")):
            return

        def work():
            p = subprocess.run([self.cli, "meta", arc, "--lock"], capture_output=True, text=True)
            if p.returncode != 0:
                raise RuntimeError(p.stderr.strip() or "Failed to lock archive.")
            if self.open_archive and self.open_archive["path"] == arc:
                self.open_archive["locked"] = True

        self._run_bg("...", work, lambda _: messagebox.showinfo(self.t("title"), self.t("lock_ok")))

    def cmd_batch_convert(self):
        if not self.cli:
            messagebox.showerror(self.t("title"), self.t("engine_missing"))
            return
        files = filedialog.askopenfilenames(title=self.t("batch_conv"), filetypes=[("Archives", "*.zip *.tar *.tar.gz *.tgz"), ("All", "*.*")])
        if not files:
            return

        def work():
            before_tot = 0
            after_tot = 0
            converted = 0
            for fp in files:
                low = fp.lower()
                before_tot += os.path.getsize(fp)
                stage = tempfile.mkdtemp(prefix="asym-conv-")
                try:
                    if low.endswith(".zip"):
                        with zipfile.ZipFile(fp, "r") as zf:
                            zf.extractall(stage)
                    elif low.endswith((".tar", ".tar.gz", ".tgz")):
                        with tarfile.open(fp, "r:*") as tf:
                            tf.extractall(stage)
                    else:
                        continue
                    out_ayz = os.path.splitext(fp)[0] + ".ayz"
                    if os.path.exists(out_ayz):
                        out_ayz = os.path.splitext(fp)[0] + "_asym.ayz"
                    items = [os.path.join(stage, x) for x in os.listdir(stage)]
                    if not items:
                        continue
                    p = subprocess.run([self.cli, "pack", out_ayz] + items + ["--preset", "balanced"], capture_output=True, text=True)
                    if p.returncode != 0:
                        raise RuntimeError(p.stderr.strip() or f"Convert failed: {fp}")
                    after_tot += os.path.getsize(out_ayz)
                    converted += 1
                finally:
                    shutil.rmtree(stage, ignore_errors=True)
            return (converted, before_tot, after_tot)

        def done(res):
            cnt, bef, aft = res
            saved = max(0, bef - aft)
            pct = (saved * 100.0 / bef) if bef > 0 else 0.0
            messagebox.showinfo(self.t("title"), self.t("batch_done", cnt=cnt, before=fmt_bytes(bef), after=fmt_bytes(aft), saved=f"{fmt_bytes(saved)} ({pct:.1f}%)"))

        self._run_bg(self.t("batch_conv"), work, done)

    def cmd_info(self):
        if self.open_archive:
            a = self.open_archive
            lock_txt = f"\nStatus: {self.t('locked_badge')}" if a.get("locked") else ""
            messagebox.showinfo(self.t("tb_info"), f"{a['path']}\n{a['format']}{lock_txt}\n{len(a['entries'])} {self.t('items')}\n{fmt_bytes(a['raw_bytes'])} → {fmt_bytes(a['archive_bytes'])}")
            return
        arc = self._active_archive_path()
        if arc:
            messagebox.showinfo(self.t("tb_info"), f"{arc}\n{fmt_bytes(os.path.getsize(arc))}")

    def cmd_delete(self):
        if self.open_archive:
            return
        sel = self._selected_items()
        if not sel:
            return
        if not messagebox.askyesno(self.t("delete"), self.t("del_confirm", n=len(sel))):
            return
        for it in sel:
            try:
                if os.path.isdir(it["path"]):
                    shutil.rmtree(it["path"])
                elif os.path.isfile(it["path"]):
                    os.remove(it["path"])
            except Exception as ex:
                messagebox.showerror(self.t("title"), str(ex))
        self.refresh_view()

    def cmd_new_folder(self):
        if self.open_archive:
            return
        name = simpledialog.askstring(self.t("new_folder"), self.t("new_folder") + ":", initialvalue=self.t("new_folder"), parent=self)
        if name:
            os.makedirs(os.path.join(self.cur_dir, name), exist_ok=True)
            self.refresh_view()

    def _make_numbered_path(self, path: str) -> str:
        d = os.path.dirname(path) or "."
        bn = os.path.basename(path)
        if bn.lower().endswith(".tar.gz"):
            stem, ext = bn[:-7], ".tar.gz"
        else:
            stem, ext = os.path.splitext(bn)
        for i in range(1, 10000):
            cand = os.path.join(d, f"{stem} ({i}){ext}")
            if not os.path.exists(cand):
                return cand
        return path

    def _ask_file_conflict(self, target_path: str):
        new_path = self._make_numbered_path(target_path)
        dlg = tk.Toplevel(self)
        dlg.title(self.t("conflict_title"))
        dlg.configure(bg=self.bg)
        dlg.geometry("470x230")
        dlg.transient(self)
        dlg.grab_set()
        res = {"choice": "cancel"}
        tk.Label(dlg, text=self.t("conflict_body", cur=os.path.basename(target_path), new=os.path.basename(new_path)),
                 bg=self.bg, fg=self.fg, justify=tk.LEFT, wraplength=430, anchor="w",
                 font=("DejaVu Sans", 9)).pack(fill=tk.X, padx=18, pady=(16, 12))
        def pick(c):
            res["choice"] = c
            dlg.destroy()
        tk.Button(dlg, text=self.t("conflict_rename", new=os.path.basename(new_path)), command=lambda: pick("rename"),
                  bg="#0078D4", fg="#FFFFFF", relief=tk.FLAT, pady=6, cursor="hand2", font=("DejaVu Sans", 9, "bold")).pack(fill=tk.X, padx=18, pady=3)
        tk.Button(dlg, text=self.t("conflict_replace"), command=lambda: pick("replace"),
                  bg="#2C2C2C", fg=self.fg, relief=tk.FLAT, pady=6, cursor="hand2").pack(fill=tk.X, padx=18, pady=3)
        tk.Button(dlg, text=self.t("cancel"), command=lambda: pick("cancel"),
                  bg="#2C2C2C", fg=self.fg, relief=tk.FLAT, pady=6, cursor="hand2").pack(fill=tk.X, padx=18, pady=3)
        self.wait_window(dlg)
        return res["choice"], new_path

    def cmd_feedback(self):
        dlg = tk.Toplevel(self)
        dlg.title(self.t("feedback_title"))
        dlg.configure(bg=self.bg)
        dlg.geometry("510x260")
        dlg.transient(self)
        dlg.grab_set()
        sys_info = f"Asym Archiver v{APP_VERSION} | OS: {platform.system()} {platform.release()} ({platform.machine()}) | Lang: {self.lang.upper()}"
        tk.Label(dlg, text="💬  " + self.t("feedback_title"), bg=self.bg, fg=self.accent, font=("DejaVu Sans", 12, "bold"), anchor="w").pack(fill=tk.X, padx=18, pady=(16, 8))
        tk.Label(dlg, text=self.t("feedback_body"), bg=self.bg, fg=self.fg, justify=tk.LEFT, wraplength=470, anchor="w", font=("DejaVu Sans", 9)).pack(fill=tk.X, padx=18, pady=4)
        info_row = tk.Frame(dlg, bg="#141414", padx=8, pady=6)
        info_row.pack(fill=tk.X, padx=18, pady=(8, 4))
        tk.Label(info_row, text=sys_info, bg="#141414", fg=self.sub, font=("DejaVu Sans", 8), anchor="w").pack(side=tk.LEFT, fill=tk.X, expand=True)
        btn_cp = tk.Button(info_row, text=self.t("copy_info"), bg="#2C2C2C", fg=self.fg, relief=tk.FLAT, padx=8, pady=2, cursor="hand2")
        def do_copy():
            self.clipboard_clear()
            self.clipboard_append(sys_info)
            btn_cp.config(text=self.t("copied"))
        btn_cp.config(command=do_copy)
        btn_cp.pack(side=tk.RIGHT)
        row = tk.Frame(dlg, bg=self.bg)
        row.pack(fill=tk.X, padx=18, pady=14)
        tk.Button(row, text=self.t("report_bug"), command=lambda: webbrowser.open("https://github.com/Beratcyln/Asym/issues/new?template=bug_report.md"),
                  bg="#0078D4", fg="#FFFFFF", relief=tk.FLAT, padx=12, pady=6, cursor="hand2").pack(side=tk.LEFT)
        tk.Button(row, text=self.t("suggest_feat"), command=lambda: webbrowser.open("https://github.com/Beratcyln/Asym/issues/new?template=feature_request.md"),
                  bg="#2C2C2C", fg=self.fg, relief=tk.FLAT, padx=12, pady=6, cursor="hand2").pack(side=tk.LEFT, padx=8)
        tk.Button(row, text=self.t("close"), command=dlg.destroy, bg="#2C2C2C", fg=self.fg, relief=tk.FLAT, padx=12, pady=6, cursor="hand2").pack(side=tk.RIGHT)

    def _cmd_select_all_real(self, event=None):
        if isinstance(self.focus_get(), (tk.Entry, tk.Text)):
            return
        real_ids = [iid for iid in self.tree.get_children() if not self.rows_meta.get(iid, {}).get("is_parent")]
        self.tree.selection_set(real_ids)
        return "break"

    def cmd_properties(self):
        import hashlib
        is_en = self.lang == "en"
        sel = self._selected_items()
        dlg = tk.Toplevel(self)
        dlg.title("Properties — Asym Archiver" if is_en else "Özellikler — Asym Archiver")
        dlg.configure(bg=self.bg)
        dlg.geometry("500x310")
        dlg.transient(self)
        dlg.bind("<Escape>", lambda e: dlg.destroy())

        if self.open_archive:
            arc = self.open_archive
            name = sel[0]["name"] if len(sel) == 1 else (f"{len(sel)} items" if sel else os.path.basename(arc["path"]))
            raw_tot = sum(x.get("size", 0) for x in sel) if sel else arc["raw_bytes"]
            info = (f"{'Name' if is_en else 'Ad'}: {name}\n"
                    f"{'Archive' if is_en else 'Arşiv'}: {arc['path']}\n"
                    f"{'Size' if is_en else 'Boyut'}: {fmt_bytes(raw_tot)} ({raw_tot:,} B)\n"
                    f"{'Archive Size' if is_en else 'Arşiv Boyutu'}: {fmt_bytes(arc['archive_bytes'])}")
            tk.Label(dlg, text=info, bg=self.bg, fg=self.fg, justify=tk.LEFT, anchor="w", wraplength=460, font=("DejaVu Sans", 9)).pack(fill=tk.X, padx=18, pady=16)
            tk.Button(dlg, text=self.t("close"), command=dlg.destroy, bg="#0078D4", fg="#FFFFFF", relief=tk.FLAT, padx=16, pady=5).pack(side=tk.RIGHT, padx=18, pady=10)
            return

        target = sel[0]["path"] if len(sel) == 1 else (self.cur_dir if not sel else None)
        if target and os.path.isfile(target):
            st = os.stat(target)
            info = (f"{'Name' if is_en else 'Ad'}: {os.path.basename(target)}\n"
                    f"{'Location' if is_en else 'Konum'}: {os.path.dirname(target)}\n"
                    f"{'Size' if is_en else 'Boyut'}: {fmt_bytes(st.st_size)} ({st.st_size:,} B)\n"
                    f"{'Modified' if is_en else 'Değiştirilme'}: {self._fmt_mtime(st.st_mtime)}")
            tk.Label(dlg, text=info, bg=self.bg, fg=self.fg, justify=tk.LEFT, anchor="w", wraplength=460, font=("DejaVu Sans", 9)).pack(fill=tk.X, padx=18, pady=(16, 8))
            h_var = tk.StringVar(value="Computing SHA-256..." if is_en else "SHA-256 hesaplanıyor...")
            tk.Label(dlg, text="SHA-256:", bg=self.bg, fg=self.sub, anchor="w", font=("DejaVu Sans", 8, "bold")).pack(fill=tk.X, padx=18)
            h_ent = tk.Entry(dlg, textvariable=h_var, state="readonly", readonlybackground="#141414", fg=self.fg, relief=tk.FLAT, font=("DejaVu Sans Mono", 8))
            h_ent.pack(fill=tk.X, padx=18, pady=4)
            btn_row = tk.Frame(dlg, bg=self.bg)
            btn_row.pack(fill=tk.X, padx=18, pady=12)
            b_cp = tk.Button(btn_row, text="Copy SHA-256" if is_en else "SHA-256 Kopyala", state=tk.DISABLED,
                             command=lambda: (self.clipboard_clear(), self.clipboard_append(h_var.get())),
                             bg="#2C2C2C", fg=self.fg, relief=tk.FLAT, padx=12, pady=5)
            b_cp.pack(side=tk.LEFT)
            tk.Button(btn_row, text=self.t("close"), command=dlg.destroy, bg="#0078D4", fg="#FFFFFF", relief=tk.FLAT, padx=16, pady=5).pack(side=tk.RIGHT)
            def calc_sha():
                try:
                    h = hashlib.sha256()
                    with open(target, "rb") as f:
                        for chunk in iter(lambda: f.read(1 << 20), b""):
                            h.update(chunk)
                    digest = h.hexdigest()
                    self.after(0, lambda: (h_var.set(digest), b_cp.config(state=tk.NORMAL)) if dlg.winfo_exists() else None)
                except Exception as ex:
                    self.after(0, lambda: h_var.set(str(ex)) if dlg.winfo_exists() else None)
            threading.Thread(target=calc_sha, daemon=True).start()
        else:
            paths = [x["path"] for x in sel] if sel else [self.cur_dir]
            tot_b = 0
            f_cnt = 0
            for p in paths:
                if os.path.isfile(p):
                    tot_b += os.path.getsize(p); f_cnt += 1
                elif os.path.isdir(p):
                    for dp, _, fns in os.walk(p):
                        for fn in fns:
                            try: tot_b += os.path.getsize(os.path.join(dp, fn)); f_cnt += 1
                            except OSError: pass
            info = (f"{'Location' if is_en else 'Konum'}: {self.cur_dir}\n"
                    f"{'Items' if is_en else 'Öğeler'}: {f_cnt:,} {'file(s)' if is_en else 'dosya'}\n"
                    f"{'Total Size' if is_en else 'Toplam Boyut'}: {fmt_bytes(tot_b)} ({tot_b:,} B)")
            tk.Label(dlg, text=info, bg=self.bg, fg=self.fg, justify=tk.LEFT, anchor="w", wraplength=460, font=("DejaVu Sans", 9)).pack(fill=tk.X, padx=18, pady=16)
            tk.Button(dlg, text=self.t("close"), command=dlg.destroy, bg="#0078D4", fg="#FFFFFF", relief=tk.FLAT, padx=16, pady=5).pack(side=tk.RIGHT, padx=18, pady=10)

    def cmd_quick_preview(self):
        sel = self._selected_items()
        if len(sel) != 1 or sel[0].get("is_dir"):
            return
        item = sel[0]
        def show_file(fp: str, cleanup_dir: str = ""):
            dlg = tk.Toplevel(self)
            dlg.title(f"{item['name']} — {'Quick Preview' if self.lang == 'en' else 'Hızlı Önizleme'}")
            dlg.configure(bg=self.bg)
            dlg.geometry("760x540")
            dlg.transient(self)
            def on_close(e=None):
                dlg.destroy()
                if cleanup_dir:
                    shutil.rmtree(cleanup_dir, ignore_errors=True)
            dlg.protocol("WM_DELETE_WINDOW", on_close)
            dlg.bind("<Escape>", on_close)
            dlg.bind("<space>", on_close)
            ext = os.path.splitext(fp)[1].lower()
            if ext in (".png", ".gif", ".ppm", ".pgm"):
                try:
                    img = tk.PhotoImage(file=fp)
                    lbl = tk.Label(dlg, image=img, bg="#111111")
                    lbl._img_ref = img
                    lbl.pack(fill=tk.BOTH, expand=True, padx=12, pady=12)
                    return
                except Exception:
                    pass
            try:
                with open(fp, "rb") as f:
                    raw = f.read(512 * 1024)
                if b"\x00" in raw[:4096]:
                    raise ValueError("binary")
                txt = tk.Text(dlg, bg="#141414", fg=self.fg, font=("DejaVu Sans Mono", 9), relief=tk.FLAT, padx=12, pady=10)
                txt.insert("1.0", raw.decode("utf-8", errors="replace"))
                txt.configure(state=tk.DISABLED)
                txt.pack(fill=tk.BOTH, expand=True)
            except Exception:
                tk.Label(dlg, text=f"{item['name']}\n{fmt_bytes(os.path.getsize(fp))}", bg=self.bg, fg=self.fg, font=("DejaVu Sans", 11)).pack(expand=True)

        if self.open_archive:
            arc = self.open_archive
            stage = tempfile.mkdtemp(prefix="asym-prev-")
            def work():
                out_f = os.path.join(stage, os.path.basename(item["path"]))
                if arc["format"] in ("AYZ", "ASYC") and self.cli:
                    cmd = [self.cli, "extract-file", arc["path"], item["path"], out_f]
                    env = os.environ.copy()
                    if arc["password"]:
                        cmd += ["--password-env", "ASYM_GUI_PW"]
                        env["ASYM_GUI_PW"] = arc["password"]
                    p = subprocess.run(cmd, env=env, capture_output=True, text=True)
                    if p.returncode != 0:
                        raise RuntimeError(p.stderr.strip() or "Preview extract failed")
                elif arc["format"] == "ZIP":
                    with zipfile.ZipFile(arc["path"], "r") as zf:
                        with zf.open(item["path"]) as src, open(out_f, "wb") as dst:
                            shutil.copyfileobj(src, dst)
                return out_f
            self._run_bg(item["name"] + "...", work, lambda fp: show_file(fp, stage))
        elif os.path.isfile(item["path"]):
            show_file(item["path"])

    def cmd_about(self):
        plat = "macOS" if platform.system().lower() == "darwin" else "Linux"
        messagebox.showinfo(self.t("about"), f"Asym Archiver v{APP_VERSION} ({plat})\n\nIndependent 100% lossless compression engine (.ayz) & multi-format desktop archiver.\nLicense: GNU GPL v3.0 + Commercial License\nGitHub: github.com/Beratcyln/Asym")


if __name__ == "__main__":
    arg = sys.argv[1] if len(sys.argv) > 1 else ""
    app = AsymLinuxApp(arg)
    app.mainloop()
