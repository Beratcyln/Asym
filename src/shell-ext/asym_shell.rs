//! AsymShell.dll — Zero-dependency native Windows Explorer Context Menu Extension (IContextMenu + IShellExtInit)
//!
//! Solves two fundamental Windows static-verb limitations:
//! 1. Multi-select spawns ONE single Asym.exe process with ALL selected files/folders via a UTF-8 --list-file
//!    (works for 1, 50, or 10,000+ items without process storms or command-line length limits).
//! 2. Never triggers "Open File - Security Warning" (Zone.Identifier) prompts when compressing downloaded .exe/.msi files.
//!
//! Registered per-user under HKCU\Software\Classes (zero UAC / zero admin rights required).

#![allow(non_snake_case, non_camel_case_types, dead_code)]

use std::ffi::c_void;
use std::fs::File;
use std::io::Write;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};

// ==================== WIN32 TYPES & CONSTANTS ====================

type HRESULT = i32;
type BOOL = i32;
type UINT = u32;
type ULONG = u32;
type DWORD = u32;
type WORD = u16;
type WCHAR = u16;
type HANDLE = *mut c_void;
type HINSTANCE = *mut c_void;
type HMENU = *mut c_void;
type HWND = *mut c_void;
type HICON = *mut c_void;
type HBITMAP = *mut c_void;
type HDC = *mut c_void;
type HGDIOBJ = *mut c_void;
type HDROP = *mut c_void;

const S_OK: HRESULT = 0;
const S_FALSE: HRESULT = 1;
const E_NOINTERFACE: HRESULT = 0x80004002u32 as i32;
const E_POINTER: HRESULT = 0x80004003u32 as i32;
const E_FAIL: HRESULT = 0x80004005u32 as i32;
const E_INVALIDARG: HRESULT = 0x80070057u32 as i32;
const E_NOTIMPL: HRESULT = 0x80004001u32 as i32;
const CLASS_E_CLASSNOTAVAILABLE: HRESULT = 0x80040111u32 as i32;
const CLASS_E_NOAGGREGATION: HRESULT = 0x80040110u32 as i32;

const GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS: DWORD = 0x00000004;
const GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT: DWORD = 0x00000002;
const SM_CXSMICON: i32 = 49;
const SM_CYSMICON: i32 = 50;
const CMF_DEFAULTONLY: UINT = 0x00000001;

const CF_HDROP: WORD = 15;
const DVASPECT_CONTENT: DWORD = 1;
const TYMED_HGLOBAL: DWORD = 1;

const MF_BYPOSITION: UINT = 0x00000400;
const MF_STRING: UINT = 0x00000000;
const MF_SEPARATOR: UINT = 0x00000800;

const MIIM_BITMAP: UINT = 0x00000080;
const MIIM_ID: UINT = 0x00000002;
const MIIM_SUBMENU: UINT = 0x00000004;
const MIIM_STRING: UINT = 0x00000040;

const DI_NORMAL: UINT = 0x0003;
const BI_RGB: DWORD = 0;
const DIB_RGB_COLORS: UINT = 0;

#[repr(C)]
#[derive(Copy, Clone, PartialEq, Eq)]
pub struct GUID {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

// {7A59E101-A57A-4C9B-9E21-4153594D5348}
const CLSID_ASYM_SHELL_EXT: GUID = GUID {
    data1: 0x7A59E101,
    data2: 0xA57A,
    data3: 0x4C9B,
    data4: [0x9E, 0x21, 0x41, 0x53, 0x59, 0x4D, 0x53, 0x48],
};

// {00000000-0000-0000-C000-000000000046}
const IID_IUNKNOWN: GUID = GUID {
    data1: 0x00000000,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};

// {00000001-0000-0000-C000-000000000046}
const IID_ICLASSFACTORY: GUID = GUID {
    data1: 0x00000001,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};

// {000214E8-0000-0000-C000-000000000046}
const IID_ISHELLEXTINIT: GUID = GUID {
    data1: 0x000214E8,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};

// {000214E4-0000-0000-C000-000000000046}
const IID_ICONTEXTMENU: GUID = GUID {
    data1: 0x000214E4,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};

#[repr(C)]
struct FORMATETC {
    cfFormat: WORD,
    ptd: *mut c_void,
    dwAspect: DWORD,
    lindex: i32,
    tymed: DWORD,
}

#[repr(C)]
struct STGMEDIUM {
    tymed: DWORD,
    hGlobal: HANDLE,
    pUnkForRelease: *mut c_void,
}

#[repr(C)]
struct MENUITEMINFOW {
    cbSize: UINT,
    fMask: UINT,
    fType: UINT,
    fState: UINT,
    wID: UINT,
    hSubMenu: HMENU,
    hbmpChecked: HBITMAP,
    hbmpUnchecked: HBITMAP,
    dwItemData: usize,
    dwTypeData: *mut WCHAR,
    cch: UINT,
    hbmpItem: HBITMAP,
}

#[repr(C)]
struct CMINVOKECOMMANDINFO {
    cbSize: DWORD,
    fMask: DWORD,
    hwnd: HWND,
    lpVerb: *const u8,
    lpParameters: *const u8,
    lpDirectory: *const u8,
    nShow: i32,
    dwHotKey: DWORD,
    hIcon: HICON,
}

#[repr(C)]
struct STARTUPINFOW {
    cb: DWORD,
    lpReserved: *mut WCHAR,
    lpDesktop: *mut WCHAR,
    lpTitle: *mut WCHAR,
    dwX: DWORD,
    dwY: DWORD,
    dwXSize: DWORD,
    dwYSize: DWORD,
    dwXCountChars: DWORD,
    dwYCountChars: DWORD,
    dwFillAttribute: DWORD,
    dwFlags: DWORD,
    wShowWindow: WORD,
    cbReserved2: WORD,
    lpReserved2: *mut u8,
    hStdInput: HANDLE,
    hStdOutput: HANDLE,
    hStdError: HANDLE,
}

#[repr(C)]
struct PROCESS_INFORMATION {
    hProcess: HANDLE,
    hThread: HANDLE,
    dwProcessId: DWORD,
    dwThreadId: DWORD,
}

#[repr(C)]
struct BITMAPINFOHEADER {
    biSize: DWORD,
    biWidth: i32,
    biHeight: i32,
    biPlanes: WORD,
    biBitCount: WORD,
    biCompression: DWORD,
    biSizeImage: DWORD,
    biXPelsPerMeter: i32,
    biYPelsPerMeter: i32,
    biClrUsed: DWORD,
    biClrImportant: DWORD,
}

#[repr(C)]
struct BITMAPINFO {
    bmiHeader: BITMAPINFOHEADER,
    bmiColors: [DWORD; 1],
}

#[repr(C)]
struct IDataObjectVtbl {
    QueryInterface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    AddRef: unsafe extern "system" fn(*mut c_void) -> ULONG,
    Release: unsafe extern "system" fn(*mut c_void) -> ULONG,
    GetData: unsafe extern "system" fn(*mut c_void, *const FORMATETC, *mut STGMEDIUM) -> HRESULT,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleExW(
        dwFlags: DWORD,
        lpModuleName: *const c_void,
        phModule: *mut HINSTANCE,
    ) -> BOOL;
    fn GetModuleFileNameW(hModule: HINSTANCE, lpFilename: *mut WCHAR, nSize: DWORD) -> DWORD;
    fn GlobalLock(hMem: HANDLE) -> *mut c_void;
    fn GlobalUnlock(hMem: HANDLE) -> BOOL;
    fn GetCurrentProcessId() -> DWORD;
    fn GetTickCount64() -> u64;
    fn GetUserDefaultUILanguage() -> WORD;
    fn CreateProcessW(
        lpApplicationName: *const WCHAR,
        lpCommandLine: *mut WCHAR,
        lpProcessAttributes: *mut c_void,
        lpThreadAttributes: *mut c_void,
        bInheritHandles: BOOL,
        dwCreationFlags: DWORD,
        lpEnvironment: *mut c_void,
        lpCurrentDirectory: *const WCHAR,
        lpStartupInfo: *const STARTUPINFOW,
        lpProcessInformation: *mut PROCESS_INFORMATION,
    ) -> BOOL;
    fn CloseHandle(hObject: HANDLE) -> BOOL;
}

#[link(name = "user32")]
extern "system" {
    fn CreatePopupMenu() -> HMENU;
    fn InsertMenuW(
        hMenu: HMENU,
        uPosition: UINT,
        uFlags: UINT,
        uIDNewItem: usize,
        lpNewItem: *const WCHAR,
    ) -> BOOL;
    fn InsertMenuItemW(
        hMenu: HMENU,
        item: UINT,
        fByPosition: BOOL,
        lpmi: *const MENUITEMINFOW,
    ) -> BOOL;
    fn DestroyIcon(hIcon: HICON) -> BOOL;
    fn DrawIconEx(
        hdc: HDC,
        xLeft: i32,
        yTop: i32,
        hIcon: HICON,
        cxWidth: i32,
        cyWidth: i32,
        istepIfAniCur: UINT,
        hbrFlickerFreeDraw: *mut c_void,
        diFlags: UINT,
    ) -> BOOL;
    fn GetDC(hWnd: HWND) -> HDC;
    fn ReleaseDC(hWnd: HWND, hDC: HDC) -> i32;
    fn GetSystemMetrics(nIndex: i32) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateCompatibleDC(hdc: HDC) -> HDC;
    fn DeleteDC(hdc: HDC) -> BOOL;
    fn CreateDIBSection(
        hdc: HDC,
        pbmi: *const BITMAPINFO,
        usage: UINT,
        ppvBits: *mut *mut c_void,
        hSection: HANDLE,
        offset: DWORD,
    ) -> HBITMAP;
    fn SelectObject(hdc: HDC, h: HGDIOBJ) -> HGDIOBJ;
    fn DeleteObject(ho: HGDIOBJ) -> BOOL;
}

#[link(name = "shell32")]
extern "system" {
    fn DragQueryFileW(hDrop: HDROP, iFile: UINT, lpszFile: *mut WCHAR, cch: UINT) -> UINT;
    fn ExtractIconExW(
        lpszFile: *const WCHAR,
        nIconIndex: i32,
        phiconLarge: *mut HICON,
        phiconSmall: *mut HICON,
        nIcons: UINT,
    ) -> UINT;
}

#[link(name = "ole32")]
extern "system" {
    fn ReleaseStgMedium(pmedium: *mut STGMEDIUM);
}

// ==================== GLOBALS ====================

static G_DLL_REFS: AtomicU32 = AtomicU32::new(0);
static G_SEQ: AtomicU32 = AtomicU32::new(1);

// ==================== HELPERS ====================

fn to_wide_nul(s: &str) -> Vec<WCHAR> {
    let mut v: Vec<WCHAR> = s.encode_utf16().collect();
    v.push(0);
    v
}

fn current_dll_hmodule() -> HINSTANCE {
    let mut hmod: HINSTANCE = null_mut();
    let ok = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            current_dll_hmodule as *const c_void,
            &mut hmod,
        )
    };
    if ok != 0 {
        hmod
    } else {
        null_mut()
    }
}

fn get_asym_exe_path() -> Option<String> {
    let hmod = current_dll_hmodule();
    if hmod.is_null() {
        return None;
    }
    let mut buf = vec![0u16; 32768];
    let len = unsafe { GetModuleFileNameW(hmod, buf.as_mut_ptr(), buf.len() as DWORD) } as usize;
    if len == 0 || len >= buf.len() {
        return None;
    }
    let dll_path = String::from_utf16_lossy(&buf[..len]);
    let p = std::path::Path::new(&dll_path);
    let dir = p.parent()?;
    let exe = dir.join("Asym.exe");
    if exe.exists() {
        return Some(exe.to_string_lossy().into_owned());
    }
    None
}

fn detect_english() -> bool {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let cfg = std::path::Path::new(&local)
            .join("Asym")
            .join("settings.txt");
        if let Ok(text) = std::fs::read_to_string(cfg) {
            for line in text.lines() {
                let l = line.trim();
                if let Some(val) = l.strip_prefix("lang=") {
                    return val.trim().eq_ignore_ascii_case("en");
                }
            }
        }
    }
    // Primary language ID: LANG_TURKISH = 0x1F
    let lang_id = unsafe { GetUserDefaultUILanguage() } & 0x03FF;
    lang_id != 0x1F
}

fn is_supported_archive(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    const EXTS: &[&str] = &[
        ".ayz", ".asyc", ".zip", ".rar", ".7z", ".tar", ".gz", ".tgz", ".jar", ".xz", ".bz2",
        ".cab", ".iso",
    ];
    if EXTS.iter().any(|e| lower.ends_with(e)) {
        return true;
    }
    // Split volume .ayz.001 / .asyc.001
    lower.ends_with(".ayz.001") || lower.ends_with(".asyc.001")
}

fn create_menu_icon_bitmap() -> HBITMAP {
    let exe = match get_asym_exe_path() {
        Some(p) => p,
        None => return null_mut(),
    };
    let wexe = to_wide_nul(&exe);
    let mut hicon_small: HICON = null_mut();
    let count = unsafe { ExtractIconExW(wexe.as_ptr(), 0, null_mut(), &mut hicon_small, 1) };
    if count == 0 || hicon_small.is_null() {
        return null_mut();
    }

    let cx = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64);
    let cy = unsafe { GetSystemMetrics(SM_CYSMICON) }.clamp(16, 64);
    let mut bmi: BITMAPINFO = unsafe { zeroed() };
    bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as DWORD;
    bmi.bmiHeader.biWidth = cx;
    bmi.bmiHeader.biHeight = -cy; // top-down 32-bit ARGB DIB
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    let mut bits: *mut c_void = null_mut();
    let screen_dc = unsafe { GetDC(null_mut()) };
    let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };
    let hbmp =
        unsafe { CreateDIBSection(screen_dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0) };
    if !hbmp.is_null() && !mem_dc.is_null() {
        let old = unsafe { SelectObject(mem_dc, hbmp) };
        unsafe {
            DrawIconEx(mem_dc, 0, 0, hicon_small, cx, cy, 0, null_mut(), DI_NORMAL);
            SelectObject(mem_dc, old);
        }
    }
    unsafe {
        if !mem_dc.is_null() {
            DeleteDC(mem_dc);
        }
        if !screen_dc.is_null() {
            ReleaseDC(null_mut(), screen_dc);
        }
        DestroyIcon(hicon_small);
    }
    hbmp
}

fn spawn_asym(args: &str) -> bool {
    let exe = match get_asym_exe_path() {
        Some(p) => p,
        None => return false,
    };
    let cmd_line = format!("\"{}\" {}", exe, args);
    let mut wcmd = to_wide_nul(&cmd_line);
    let wexe = to_wide_nul(&exe);
    let mut si: STARTUPINFOW = unsafe { zeroed() };
    si.cb = size_of::<STARTUPINFOW>() as DWORD;
    let mut pi: PROCESS_INFORMATION = unsafe { zeroed() };

    let ok = unsafe {
        CreateProcessW(
            wexe.as_ptr(),
            wcmd.as_mut_ptr(),
            null_mut(),
            null_mut(),
            0,
            0,
            null_mut(),
            null(),
            &si,
            &mut pi,
        )
    };
    if ok != 0 {
        unsafe {
            if !pi.hProcess.is_null() {
                CloseHandle(pi.hProcess);
            }
            if !pi.hThread.is_null() {
                CloseHandle(pi.hThread);
            }
        }
        true
    } else {
        false
    }
}

fn write_selection_list_file(files: &[String]) -> Option<String> {
    let tmp = std::env::temp_dir();
    let pid = unsafe { GetCurrentProcessId() };
    let tick = unsafe { GetTickCount64() };
    let seq = G_SEQ.fetch_add(1, Ordering::Relaxed);
    let path = tmp.join(format!("asym-sel-{}-{}-{}.txt", pid, tick, seq));
    let mut f = File::create(&path).ok()?;
    for item in files {
        writeln!(f, "{}", item).ok()?;
    }
    let _ = f.flush();
    Some(path.to_string_lossy().into_owned())
}

// ==================== COMMAND ACTIONS ====================

#[derive(Copy, Clone, Debug)]
enum CmdAction {
    OpenArchive,
    ExtractHere,
    ExtractFolder,
    ExtractDialog,
    TestArchive,
    PackDialog,
    PackBalanced,
    PackFast,
    PackMax,
}

// ==================== COM VTABLES ====================

#[repr(C)]
struct IShellExtInitVtbl {
    QueryInterface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    AddRef: unsafe extern "system" fn(*mut c_void) -> ULONG,
    Release: unsafe extern "system" fn(*mut c_void) -> ULONG,
    Initialize:
        unsafe extern "system" fn(*mut c_void, *const c_void, *mut c_void, *mut c_void) -> HRESULT,
}

#[repr(C)]
struct IContextMenuVtbl {
    QueryInterface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    AddRef: unsafe extern "system" fn(*mut c_void) -> ULONG,
    Release: unsafe extern "system" fn(*mut c_void) -> ULONG,
    QueryContextMenu:
        unsafe extern "system" fn(*mut c_void, HMENU, UINT, UINT, UINT, UINT) -> HRESULT,
    InvokeCommand: unsafe extern "system" fn(*mut c_void, *const CMINVOKECOMMANDINFO) -> HRESULT,
    GetCommandString:
        unsafe extern "system" fn(*mut c_void, usize, UINT, *mut UINT, *mut u8, UINT) -> HRESULT,
}

#[repr(C)]
struct IClassFactoryVtbl {
    QueryInterface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    AddRef: unsafe extern "system" fn(*mut c_void) -> ULONG,
    Release: unsafe extern "system" fn(*mut c_void) -> ULONG,
    CreateInstance: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT,
    LockServer: unsafe extern "system" fn(*mut c_void, BOOL) -> HRESULT,
}

// ==================== ASYM CONTEXT MENU OBJECT ====================

#[repr(C)]
struct AsymContextMenu {
    vtbl_init: *const IShellExtInitVtbl,
    vtbl_menu: *const IContextMenuVtbl,
    ref_count: AtomicU32,
    files: Vec<String>,
    single_archive: bool,
    is_english: bool,
    icon_bmp: HBITMAP,
    actions: Vec<CmdAction>,
}

const VTBL_INIT: IShellExtInitVtbl = IShellExtInitVtbl {
    QueryInterface: init_query_interface,
    AddRef: init_add_ref,
    Release: init_release,
    Initialize: init_initialize,
};

const VTBL_MENU: IContextMenuVtbl = IContextMenuVtbl {
    QueryInterface: menu_query_interface,
    AddRef: menu_add_ref,
    Release: menu_release,
    QueryContextMenu: menu_query_context_menu,
    InvokeCommand: menu_invoke_command,
    GetCommandString: menu_get_command_string,
};

impl AsymContextMenu {
    fn new_boxed() -> *mut AsymContextMenu {
        G_DLL_REFS.fetch_add(1, Ordering::AcqRel);
        let obj = Box::new(AsymContextMenu {
            vtbl_init: &VTBL_INIT,
            vtbl_menu: &VTBL_MENU,
            ref_count: AtomicU32::new(1),
            files: Vec::new(),
            single_archive: false,
            is_english: detect_english(),
            icon_bmp: create_menu_icon_bitmap(),
            actions: Vec::new(),
        });
        Box::into_raw(obj)
    }

    unsafe fn from_menu_ptr(this: *mut c_void) -> *mut AsymContextMenu {
        (this as *mut u8).sub(size_of::<*const IShellExtInitVtbl>()) as *mut AsymContextMenu
    }

    unsafe fn qi(obj: *mut AsymContextMenu, riid: *const GUID, ppv: *mut *mut c_void) -> HRESULT {
        if ppv.is_null() {
            return E_POINTER;
        }
        *ppv = null_mut();
        if riid.is_null() {
            return E_INVALIDARG;
        }
        let iid = *riid;
        if iid == IID_IUNKNOWN || iid == IID_ISHELLEXTINIT {
            *ppv = (&mut (*obj).vtbl_init) as *mut _ as *mut c_void;
            Self::add_ref(obj);
            S_OK
        } else if iid == IID_ICONTEXTMENU {
            *ppv = (&mut (*obj).vtbl_menu) as *mut _ as *mut c_void;
            Self::add_ref(obj);
            S_OK
        } else {
            E_NOINTERFACE
        }
    }

    unsafe fn add_ref(obj: *mut AsymContextMenu) -> ULONG {
        (*obj).ref_count.fetch_add(1, Ordering::AcqRel) + 1
    }

    unsafe fn release(obj: *mut AsymContextMenu) -> ULONG {
        let prev = (*obj).ref_count.fetch_sub(1, Ordering::AcqRel);
        if prev == 1 {
            let mut boxed = Box::from_raw(obj);
            if !boxed.icon_bmp.is_null() {
                DeleteObject(boxed.icon_bmp);
                boxed.icon_bmp = null_mut();
            }
            drop(boxed);
            G_DLL_REFS.fetch_sub(1, Ordering::AcqRel);
            0
        } else {
            prev - 1
        }
    }
}

unsafe extern "system" fn init_query_interface(
    this: *mut c_void,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    AsymContextMenu::qi(this as *mut AsymContextMenu, riid, ppv)
}

unsafe extern "system" fn init_add_ref(this: *mut c_void) -> ULONG {
    AsymContextMenu::add_ref(this as *mut AsymContextMenu)
}

unsafe extern "system" fn init_release(this: *mut c_void) -> ULONG {
    AsymContextMenu::release(this as *mut AsymContextMenu)
}

unsafe extern "system" fn init_initialize(
    this: *mut c_void,
    _pidl_folder: *const c_void,
    p_data_obj: *mut c_void,
    _hkey_prog_id: *mut c_void,
) -> HRESULT {
    let obj = &mut *(this as *mut AsymContextMenu);
    obj.files.clear();
    obj.single_archive = false;
    obj.is_english = detect_english();

    if p_data_obj.is_null() {
        return E_INVALIDARG;
    }

    let fe = FORMATETC {
        cfFormat: CF_HDROP,
        ptd: null_mut(),
        dwAspect: DVASPECT_CONTENT,
        lindex: -1,
        tymed: TYMED_HGLOBAL,
    };
    let mut stg: STGMEDIUM = zeroed();
    let vtbl = *(p_data_obj as *const *const IDataObjectVtbl);
    if vtbl.is_null() {
        return E_FAIL;
    }
    let hr = ((*vtbl).GetData)(p_data_obj, &fe, &mut stg);
    if hr < 0 {
        return hr;
    }

    if !stg.hGlobal.is_null() {
        let hdrop = GlobalLock(stg.hGlobal) as HDROP;
        if !hdrop.is_null() {
            let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, null_mut(), 0);
            obj.files.reserve(count as usize);
            let mut wbuf: Vec<WCHAR> = Vec::new();
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, null_mut(), 0);
                if len == 0 {
                    continue;
                }
                wbuf.resize((len + 1) as usize, 0);
                let got = DragQueryFileW(hdrop, i, wbuf.as_mut_ptr(), len + 1);
                if got > 0 {
                    let s = String::from_utf16_lossy(&wbuf[..got as usize]);
                    if !s.is_empty() {
                        obj.files.push(s);
                    }
                }
            }
            GlobalUnlock(stg.hGlobal);
        }
    }
    ReleaseStgMedium(&mut stg);

    if obj.files.is_empty() {
        return E_FAIL;
    }
    obj.single_archive = obj.files.len() == 1 && is_supported_archive(&obj.files[0]);
    S_OK
}

unsafe extern "system" fn menu_query_interface(
    this: *mut c_void,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    AsymContextMenu::qi(AsymContextMenu::from_menu_ptr(this), riid, ppv)
}

unsafe extern "system" fn menu_add_ref(this: *mut c_void) -> ULONG {
    AsymContextMenu::add_ref(AsymContextMenu::from_menu_ptr(this))
}

unsafe extern "system" fn menu_release(this: *mut c_void) -> ULONG {
    AsymContextMenu::release(AsymContextMenu::from_menu_ptr(this))
}

unsafe extern "system" fn menu_query_context_menu(
    this: *mut c_void,
    hmenu: HMENU,
    index_menu: UINT,
    id_cmd_first: UINT,
    id_cmd_last: UINT,
    u_flags: UINT,
) -> HRESULT {
    if (u_flags & CMF_DEFAULTONLY) != 0 {
        return S_OK;
    }
    let obj = &mut *AsymContextMenu::from_menu_ptr(this);
    if obj.files.is_empty() {
        return S_OK;
    }

    let hsub = CreatePopupMenu();
    if hsub.is_null() {
        return S_OK;
    }

    obj.actions.clear();
    let en = obj.is_english;
    let mut sub_pos: UINT = 0;

    let mut add_item = |pos: &mut UINT, label: &str, act: CmdAction| {
        let idx = obj.actions.len() as UINT;
        let cmd_id = id_cmd_first.wrapping_add(idx);
        if cmd_id > id_cmd_last {
            return;
        }
        let w = to_wide_nul(label);
        InsertMenuW(
            hsub,
            *pos,
            MF_BYPOSITION | MF_STRING,
            cmd_id as usize,
            w.as_ptr(),
        );
        *pos += 1;
        obj.actions.push(act);
    };

    if obj.single_archive {
        add_item(
            &mut sub_pos,
            if en {
                "Open with Asym Archiver"
            } else {
                "Asym Archiver ile Aç"
            },
            CmdAction::OpenArchive,
        );
        add_item(
            &mut sub_pos,
            if en {
                "Extract Here"
            } else {
                "Buraya Çıkart"
            },
            CmdAction::ExtractHere,
        );
        add_item(
            &mut sub_pos,
            if en {
                "Extract to Folder"
            } else {
                "Klasöre Çıkart"
            },
            CmdAction::ExtractFolder,
        );
        add_item(
            &mut sub_pos,
            if en {
                "Extract to Specified Folder..."
            } else {
                "Belirtilen Klasöre Çıkart..."
            },
            CmdAction::ExtractDialog,
        );
        add_item(
            &mut sub_pos,
            if en {
                "Verify Integrity (SHA-256)"
            } else {
                "Arşivi Doğrula (SHA-256)"
            },
            CmdAction::TestArchive,
        );
        InsertMenuW(hsub, sub_pos, MF_BYPOSITION | MF_SEPARATOR, 0, null());
        sub_pos += 1;
    }

    add_item(
        &mut sub_pos,
        if en {
            "Add to Archive (Settings & Password)..."
        } else {
            "Arşive Ekle (Ayarlar & Şifre)..."
        },
        CmdAction::PackDialog,
    );
    add_item(
        &mut sub_pos,
        if en {
            "Compress Balanced (.ayz — Recommended)"
        } else {
            "Dengeli Sıkıştır (.ayz — Önerilen)"
        },
        CmdAction::PackBalanced,
    );
    add_item(
        &mut sub_pos,
        if en {
            "Compress Fast (.ayz)"
        } else {
            "Hızlı Sıkıştır (.ayz)"
        },
        CmdAction::PackFast,
    );
    add_item(
        &mut sub_pos,
        if en {
            "Compress Max (.ayz)"
        } else {
            "Maksimum Sıkıştır (.ayz)"
        },
        CmdAction::PackMax,
    );

    let parent_offset = obj.actions.len() as UINT;
    let parent_id = id_cmd_first.wrapping_add(parent_offset);
    let mut parent_label = to_wide_nul("Asym Archiver");
    let mut mii: MENUITEMINFOW = zeroed();
    mii.cbSize = size_of::<MENUITEMINFOW>() as UINT;
    mii.fMask = MIIM_SUBMENU
        | MIIM_STRING
        | MIIM_ID
        | if !obj.icon_bmp.is_null() {
            MIIM_BITMAP
        } else {
            0
        };
    mii.wID = parent_id;
    mii.hSubMenu = hsub;
    mii.dwTypeData = parent_label.as_mut_ptr();
    mii.hbmpItem = obj.icon_bmp;

    InsertMenuItemW(hmenu, index_menu, 1, &mii);

    // Return MAKE_HRESULT(SEVERITY_SUCCESS, 0, total_ids_used)
    (parent_offset + 1) as HRESULT
}

unsafe extern "system" fn menu_invoke_command(
    this: *mut c_void,
    pici: *const CMINVOKECOMMANDINFO,
) -> HRESULT {
    if pici.is_null() {
        return E_INVALIDARG;
    }
    let verb_raw = (*pici).lpVerb as usize;
    if (verb_raw >> 16) != 0 {
        // String verb not supported
        return E_FAIL;
    }
    let offset = verb_raw & 0xFFFF;
    let obj = &*AsymContextMenu::from_menu_ptr(this);
    let act = match obj.actions.get(offset) {
        Some(a) => *a,
        None => return E_INVALIDARG,
    };

    if obj.files.is_empty() {
        return E_FAIL;
    }

    let ok = match act {
        CmdAction::OpenArchive => spawn_asym(&format!("--open \"{}\"", obj.files[0])),
        CmdAction::ExtractHere => spawn_asym(&format!("--quick-extract-here \"{}\"", obj.files[0])),
        CmdAction::ExtractFolder => {
            spawn_asym(&format!("--quick-extract-folder \"{}\"", obj.files[0]))
        }
        CmdAction::ExtractDialog => spawn_asym(&format!("--extract-dialog \"{}\"", obj.files[0])),
        CmdAction::TestArchive => spawn_asym(&format!("--quick-test \"{}\"", obj.files[0])),
        CmdAction::PackDialog => {
            if let Some(lf) = write_selection_list_file(&obj.files) {
                spawn_asym(&format!("--pack-dialog --list-file \"{}\"", lf))
            } else {
                false
            }
        }
        CmdAction::PackBalanced => {
            if let Some(lf) = write_selection_list_file(&obj.files) {
                spawn_asym(&format!("--quick-pack balanced --list-file \"{}\"", lf))
            } else {
                false
            }
        }
        CmdAction::PackFast => {
            if let Some(lf) = write_selection_list_file(&obj.files) {
                spawn_asym(&format!("--quick-pack fast --list-file \"{}\"", lf))
            } else {
                false
            }
        }
        CmdAction::PackMax => {
            if let Some(lf) = write_selection_list_file(&obj.files) {
                spawn_asym(&format!("--quick-pack max --list-file \"{}\"", lf))
            } else {
                false
            }
        }
    };

    if ok {
        S_OK
    } else {
        E_FAIL
    }
}

unsafe extern "system" fn menu_get_command_string(
    _this: *mut c_void,
    _id_cmd: usize,
    _u_type: UINT,
    _pw_reserved: *mut UINT,
    _psz_name: *mut u8,
    _cch_max: UINT,
) -> HRESULT {
    E_NOTIMPL
}

// ==================== CLASS FACTORY ====================

#[repr(C)]
struct AsymClassFactory {
    vtbl: *const IClassFactoryVtbl,
    ref_count: AtomicU32,
}

const VTBL_FACTORY: IClassFactoryVtbl = IClassFactoryVtbl {
    QueryInterface: cf_query_interface,
    AddRef: cf_add_ref,
    Release: cf_release,
    CreateInstance: cf_create_instance,
    LockServer: cf_lock_server,
};

unsafe extern "system" fn cf_query_interface(
    this: *mut c_void,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() {
        return E_POINTER;
    }
    *ppv = null_mut();
    if riid.is_null() {
        return E_INVALIDARG;
    }
    let iid = *riid;
    if iid == IID_IUNKNOWN || iid == IID_ICLASSFACTORY {
        *ppv = this;
        cf_add_ref(this);
        S_OK
    } else {
        E_NOINTERFACE
    }
}

unsafe extern "system" fn cf_add_ref(this: *mut c_void) -> ULONG {
    let cf = &*(this as *mut AsymClassFactory);
    cf.ref_count.fetch_add(1, Ordering::AcqRel) + 1
}

unsafe extern "system" fn cf_release(this: *mut c_void) -> ULONG {
    let cf = &*(this as *mut AsymClassFactory);
    let prev = cf.ref_count.fetch_sub(1, Ordering::AcqRel);
    if prev == 1 {
        let _ = Box::from_raw(this as *mut AsymClassFactory);
        G_DLL_REFS.fetch_sub(1, Ordering::AcqRel);
        0
    } else {
        prev - 1
    }
}

unsafe extern "system" fn cf_create_instance(
    _this: *mut c_void,
    p_unk_outer: *mut c_void,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() {
        return E_POINTER;
    }
    *ppv = null_mut();
    if !p_unk_outer.is_null() {
        return CLASS_E_NOAGGREGATION;
    }
    let obj = AsymContextMenu::new_boxed();
    let hr = AsymContextMenu::qi(obj, riid, ppv);
    AsymContextMenu::release(obj);
    hr
}

unsafe extern "system" fn cf_lock_server(_this: *mut c_void, f_lock: BOOL) -> HRESULT {
    if f_lock != 0 {
        G_DLL_REFS.fetch_add(1, Ordering::AcqRel);
    } else {
        G_DLL_REFS.fetch_sub(1, Ordering::AcqRel);
    }
    S_OK
}

// ==================== DLL EXPORTS ====================

#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    rclsid: *const GUID,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    std::panic::catch_unwind(|| {
        if ppv.is_null() {
            return E_POINTER;
        }
        *ppv = null_mut();
        if rclsid.is_null() || riid.is_null() {
            return E_INVALIDARG;
        }
        if *rclsid != CLSID_ASYM_SHELL_EXT {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        G_DLL_REFS.fetch_add(1, Ordering::AcqRel);
        let cf = Box::into_raw(Box::new(AsymClassFactory {
            vtbl: &VTBL_FACTORY,
            ref_count: AtomicU32::new(1),
        }));
        let hr = cf_query_interface(cf as *mut c_void, riid, ppv);
        cf_release(cf as *mut c_void);
        hr
    })
    .unwrap_or(E_FAIL)
}

#[no_mangle]
pub unsafe extern "system" fn DllCanUnloadNow() -> HRESULT {
    if G_DLL_REFS.load(Ordering::Acquire) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}
