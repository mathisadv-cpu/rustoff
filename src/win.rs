//! Tout ce qui parle directement à Windows : processus, fenêtres, compteurs mémoire.

use std::{collections::HashMap, ffi::c_void, mem::size_of};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Dxgi::*, Gdi::*},
        Networking::WinHttp::*,
        Security::{Cryptography::*, *},
        Storage::FileSystem::*,
        System::{
            Performance::*, ProcessStatus::*, Registry::*, RemoteDesktop::*, SystemInformation::*, Threading::*,
        },
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::*,
};

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQuerySystemInformation(class: i32, buf: *mut c_void, len: u32, ret: *mut u32) -> i32;
    fn NtSetSystemInformation(class: i32, buf: *const c_void, len: u32) -> i32;
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Ferme le handle en sortant de portée.
pub struct Owned(pub HANDLE);
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

// ---------------------------------------------------------------- Processus

/// Début de SYSTEM_PROCESS_INFORMATION, tel que Windows 10 et 11 (64 bits) le remplissent.
#[repr(C)]
struct RawProcess {
    next: u32,
    threads: u32,
    private_ws: i64,
    hard_faults: u32,
    threads_peak: u32,
    cycles: u64,
    created: i64,
    user: i64,
    kernel: i64,
    name: UNICODE_STRING,
    priority: i32,
    pid: usize,
    parent: usize,
    handles: u32,
    session: u32,
}

#[derive(Clone, Debug)]
pub struct Process {
    pub pid: u32,
    /// Date de création : avec le pid, identifie un processus sans ambiguïté.
    pub created: i64,
    pub session: u32,
    pub ram: u64,
    /// Temps processeur cumulé, en unités de 100 ns.
    pub cpu: i64,
}

pub fn processes() -> Vec<Process> {
    // Un Vec<u64> garantit l'alignement de la structure.
    let mut buf = vec![0u64; 128 * 1024];
    loop {
        let bytes = (buf.len() * 8) as u32;
        let mut need = 0;
        let st = unsafe { NtQuerySystemInformation(5, buf.as_mut_ptr().cast(), bytes, &mut need) };
        if st == 0 {
            break;
        }
        if st != 0xC0000004u32 as i32 || buf.len() > 32 << 20 {
            return Vec::new();
        }
        buf.resize((need as usize / 8 + 8192).max(buf.len() * 2), 0);
    }
    let mut out = Vec::with_capacity(400);
    let mut p = buf.as_ptr().cast::<u8>();
    loop {
        let r = unsafe { &*p.cast::<RawProcess>() };
        if r.pid > 4 {
            out.push(Process {
                pid: r.pid as u32,
                created: r.created,
                session: r.session,
                ram: r.private_ws.max(0) as u64,
                cpu: r.user + r.kernel,
            });
        }
        if r.next == 0 {
            return out;
        }
        p = unsafe { p.add(r.next as usize) };
    }
}

pub fn own_session() -> u32 {
    let mut s = 0;
    unsafe {
        let _ = ProcessIdToSessionId(GetCurrentProcessId(), &mut s);
    }
    s
}

fn open(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> Option<Owned> {
    unsafe { OpenProcess(access, false, pid).ok().map(Owned) }
}

pub fn exe_path(pid: u32) -> Option<String> {
    let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let mut buf = vec![0u16; 2048];
    let mut len = buf.len() as u32;
    unsafe { QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).ok()? };
    Some(String::from_utf16_lossy(&buf[..len as usize]))
}

/// Ouvre un processus seulement si c'est encore celui qu'on avait observé :
/// Windows réutilise les pid.
fn open_same(pid: u32, created: i64, access: PROCESS_ACCESS_RIGHTS) -> Option<Owned> {
    let h = open(pid, access | PROCESS_QUERY_LIMITED_INFORMATION)?;
    let (mut c, mut e, mut k, mut u) = Default::default();
    unsafe { GetProcessTimes(h.0, &mut c, &mut e, &mut k, &mut u).ok()? };
    let c = (c.dwHighDateTime as i64) << 32 | c.dwLowDateTime as i64;
    (c == created).then_some(h)
}

pub fn trim(pid: u32, created: i64) -> bool {
    open_same(pid, created, PROCESS_SET_QUOTA).is_some_and(|h| unsafe { K32EmptyWorkingSet(h.0).as_bool() })
}

pub fn terminate(pid: u32, created: i64) -> bool {
    open_same(pid, created, PROCESS_TERMINATE).is_some_and(|h| unsafe { TerminateProcess(h.0, 0).is_ok() })
}

pub fn is_running(pid: u32, created: i64) -> bool {
    open_same(pid, created, PROCESS_SYNCHRONIZE)
        .is_some_and(|h| unsafe { WaitForSingleObject(h.0, 0) == WAIT_TIMEOUT })
}

/// Nom lisible inscrit dans l'exécutable (« Discord », « Steam Client »…).
pub fn file_description(path: &str) -> Option<String> {
    let path = wide(path);
    unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(path.as_ptr()), None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(PCWSTR(path.as_ptr()), None, size, data.as_mut_ptr().cast()).ok()?;
        let query = |sub: &str| -> Option<(*mut c_void, u32)> {
            let sub = wide(sub);
            let (mut p, mut n) = (std::ptr::null_mut(), 0);
            (VerQueryValueW(data.as_ptr().cast(), PCWSTR(sub.as_ptr()), &mut p, &mut n).as_bool() && n > 0)
                .then_some((p, n))
        };
        let (p, n) = query("\\VarFileInfo\\Translation")?;
        if n < 4 {
            return None;
        }
        let lang = std::slice::from_raw_parts(p.cast::<u16>(), 2);
        let (p, n) = query(&format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription", lang[0], lang[1]))?;
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(p.cast::<u16>(), n as usize));
        let s = s.trim_end_matches('\0').trim();
        (!s.is_empty()).then(|| s.to_owned())
    }
}

pub fn windows_dir() -> String {
    let mut buf = [0u16; 260];
    let n = unsafe { GetSystemWindowsDirectoryW(Some(&mut buf)) } as usize;
    let mut s = String::from_utf16_lossy(&buf[..n]).to_lowercase();
    s.push('\\');
    s
}

// ------------------------------------------------------------------ Fenêtres

/// Fenêtres qu'un utilisateur considère comme ouvertes, même réduites, avec leur pid.
pub fn user_windows() -> Vec<(HWND, u32)> {
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> BOOL {
        unsafe {
            let out = &mut *(out.0 as *mut Vec<(HWND, u32)>);
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
            let tool = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
            // Une fenêtre masquée par le shell peut être sur un autre bureau virtuel :
            // dans le doute on la compte comme ouverte.
            if IsWindowVisible(h).as_bool() && !tool && cloaked & DWM_CLOAKED_APP == 0 && GetWindowTextLengthW(h) > 0 {
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                out.push((h, pid));
            }
            true.into()
        }
    }
    let mut out = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&raw mut out as isize));
    }
    out
}

pub fn ask_close(h: HWND) {
    unsafe {
        let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

pub struct Foreground {
    pub pid: u32,
    pub fullscreen: bool,
}

pub fn foreground() -> Option<Foreground> {
    unsafe {
        let h = GetForegroundWindow();
        if h.is_invalid() {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let mut r = RECT::default();
        let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let known = GetWindowRect(h, &mut r).is_ok()
            && GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m).as_bool();
        let s = m.rcMonitor;
        let covers = r.left <= s.left && r.top <= s.top && r.right >= s.right && r.bottom >= s.bottom;
        // Une fenêtre agrandie déborde de l'écran elle aussi, mais garde sa barre de titre.
        let caption = GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0;
        Some(Foreground { pid, fullscreen: known && covers && !caption && !IsZoomed(h).as_bool() })
    }
}

// ------------------------------------------------------------------- Mémoire

#[derive(Clone, Copy, Debug, Default)]
pub struct Ram {
    pub total: u64,
    /// Disponible tout de suite : libre + cache que Windows peut reprendre.
    pub available: u64,
}

pub fn ram() -> Ram {
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe {
        let _ = GlobalMemoryStatusEx(&mut m);
    }
    Ram { total: m.ullTotalPhys, available: m.ullAvailPhys }
}

#[derive(Clone, Debug)]
struct Adapter {
    name: String,
    /// Un écran virtuel (Meta, StarDesk…) fait apparaître la même carte plusieurs fois,
    /// sous des identifiants différents dont un seul porte la mémoire.
    luids: Vec<String>,
    total: u64,
}

/// La carte graphique qui a le plus de mémoire dédiée.
fn main_adapter() -> Option<Adapter> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        (0..)
            .map_while(|i| factory.EnumAdapters1(i).ok())
            .filter_map(|a| a.GetDesc1().ok())
            .filter(|d| d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0 && d.DedicatedVideoMemory > 0)
            .fold(None, |best: Option<Adapter>, d| {
                let total = d.DedicatedVideoMemory as u64;
                let luid = format!("luid_0x{:08x}_0x{:08x}", d.AdapterLuid.HighPart, d.AdapterLuid.LowPart);
                let name = String::from_utf16_lossy(&d.Description).trim_end_matches('\0').to_owned();
                match best {
                    Some(mut b) if b.total == total && b.name == name => {
                        b.luids.push(luid);
                        Some(b)
                    }
                    Some(b) if b.total >= total => Some(b),
                    _ => Some(Adapter { name, luids: vec![luid], total }),
                }
            })
    }
}

#[derive(Clone, Debug, Default)]
pub struct Counters {
    /// RAM occupée par le cache de fichiers et d'applications.
    pub cache: u64,
    pub vram_used: u64,
    pub vram_total: u64,
    pub gpu: String,
    pub vram_by_pid: HashMap<u32, u64>,
}

/// Compteurs de performance de Windows. Lisibles sans droits administrateur.
pub struct Sampler {
    query: PDH_HQUERY,
    cache: Vec<PDH_HCOUNTER>,
    vram_process: Option<PDH_HCOUNTER>,
    vram_adapter: Option<PDH_HCOUNTER>,
    adapter: Option<Adapter>,
}

impl Sampler {
    pub fn new() -> Self {
        let mut query = PDH_HQUERY::default();
        unsafe { PdhOpenQueryW(None, 0, &mut query) };
        let add = |path: &str| {
            let path = wide(path);
            let mut c = PDH_HCOUNTER::default();
            (unsafe { PdhAddEnglishCounterW(query, PCWSTR(path.as_ptr()), 0, &mut c) } == 0).then_some(c)
        };
        Self {
            query,
            cache: ["Normal Priority", "Reserve", "Core"]
                .iter()
                .filter_map(|n| add(&format!("\\Memory\\Standby Cache {n} Bytes")))
                .collect(),
            vram_process: add("\\GPU Process Memory(*)\\Dedicated Usage"),
            vram_adapter: add("\\GPU Adapter Memory(*)\\Dedicated Usage"),
            adapter: main_adapter(),
        }
    }

    fn value(c: PDH_HCOUNTER) -> u64 {
        let mut v = PDH_FMT_COUNTERVALUE::default();
        unsafe {
            if PdhGetFormattedCounterValue(c, PDH_FMT_LARGE, None, &mut v) == 0 {
                v.Anonymous.largeValue.max(0) as u64
            } else {
                0
            }
        }
    }

    fn instances(c: PDH_HCOUNTER, mut each: impl FnMut(&str, u64)) {
        let (mut bytes, mut count) = (0u32, 0u32);
        unsafe {
            PdhGetFormattedCounterArrayW(c, PDH_FMT_LARGE, &mut bytes, &mut count, None);
            if bytes == 0 {
                return;
            }
            let mut buf = vec![0u64; bytes as usize / 8 + 1];
            let items = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            if PdhGetFormattedCounterArrayW(c, PDH_FMT_LARGE, &mut bytes, &mut count, Some(items)) != 0 {
                return;
            }
            for it in std::slice::from_raw_parts(items, count as usize) {
                // 0 : valeur valide, 1 : valide et nouvelle.
                if it.FmtValue.CStatus <= 1 {
                    let name = it.szName.to_string().unwrap_or_default().to_lowercase();
                    each(&name, it.FmtValue.Anonymous.largeValue.max(0) as u64);
                }
            }
        }
    }

    pub fn read(&self) -> Counters {
        unsafe { PdhCollectQueryData(self.query) };
        let mut out = Counters { cache: self.cache.iter().map(|&c| Self::value(c)).sum(), ..Default::default() };
        let Some(a) = &self.adapter else { return out };
        out.gpu = a.name.clone();
        out.vram_total = a.total;
        let mut used = vec![0; a.luids.len()];
        if let Some(c) = self.vram_adapter {
            Self::instances(c, |name, v| {
                if let Some(i) = a.luids.iter().position(|l| name.contains(l)) {
                    used[i] += v;
                }
            });
        }
        let Some((active, &most)) = used.iter().enumerate().max_by_key(|(_, v)| **v) else { return out };
        out.vram_used = most;
        if let Some(c) = self.vram_process {
            Self::instances(c, |name, v| {
                if name.contains(&a.luids[active])
                    && let Some(pid) = parse_pid(name)
                {
                    *out.vram_by_pid.entry(pid).or_default() += v;
                }
            });
        }
        out
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

/// `pid_1234_luid_0x…` → 1234
fn parse_pid(instance: &str) -> Option<u32> {
    instance.strip_prefix("pid_")?.split('_').next()?.parse().ok()
}

// -------------------------------------------------------------------- Droits

pub fn is_elevated() -> bool {
    unsafe {
        let mut t = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t).is_err() {
            return false;
        }
        let t = Owned(t);
        let mut e = TOKEN_ELEVATION::default();
        let mut n = 0;
        GetTokenInformation(t.0, TokenElevation, Some((&raw mut e).cast()), size_of::<TOKEN_ELEVATION>() as u32, &mut n)
            .is_ok()
            && e.TokenIsElevated != 0
    }
}

fn enable_privilege(name: PCWSTR) -> bool {
    unsafe {
        let mut t = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut t).is_err() {
            return false;
        }
        let t = Owned(t);
        let mut p = TOKEN_PRIVILEGES { PrivilegeCount: 1, ..Default::default() };
        p.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        // AdjustTokenPrivileges réussit même quand le droit manque : seul GetLastError le dit.
        LookupPrivilegeValueW(None, name, &mut p.Privileges[0].Luid).is_ok()
            && AdjustTokenPrivileges(t.0, false, Some(&p), 0, None, None).is_ok()
            && GetLastError() == ERROR_SUCCESS
    }
}

/// Vide le cache mémoire de Windows. Demande les droits administrateur.
pub fn purge_cache() -> bool {
    const MEMORY_LIST: i32 = 80;
    const FLUSH_MODIFIED: i32 = 3;
    const PURGE_STANDBY: i32 = 4;
    if !enable_privilege(w!("SeProfileSingleProcessPrivilege")) {
        return false;
    }
    let run = |cmd: i32| unsafe { NtSetSystemInformation(MEMORY_LIST, (&raw const cmd).cast(), 4) } >= 0;
    run(FLUSH_MODIFIED);
    run(PURGE_STANDBY)
}

/// Relance Rustoff en administrateur. Faux si l'utilisateur refuse.
pub fn relaunch_elevated() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let exe = wide(&exe.to_string_lossy());
    let r = unsafe { ShellExecuteW(None, w!("runas"), PCWSTR(exe.as_ptr()), w!("--relaunch"), None, SW_SHOWNORMAL) };
    r.0 as isize > 32
}

// ------------------------------------------------------- Démarrage de Windows

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

pub fn autostart() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, w!("Rustoff"), RRF_RT_REG_SZ, None, None, None).is_ok() }
}

pub fn set_autostart(on: bool) -> bool {
    unsafe {
        if !on {
            return RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, w!("Rustoff")).is_ok();
        }
        let Ok(exe) = std::env::current_exe() else { return false };
        let cmd = wide(&format!("\"{}\" --tray", exe.display()));
        let bytes = (cmd.len() * 2) as u32;
        RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, w!("Rustoff"), REG_SZ.0, Some(cmd.as_ptr().cast()), bytes).is_ok()
    }
}

// ------------------------------------------------------------------- Internet

struct Http(*mut c_void);
impl Drop for Http {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

/// Télécharge en HTTPS. Le certificat est vérifié par Windows, et une redirection
/// vers une adresse non chiffrée est refusée (comportement par défaut de WinHTTP).
pub fn https_get(host: &str, path: &str, max: usize) -> Result<Vec<u8>> {
    let check = |h: *mut c_void| if h.is_null() { Err(Error::from_thread()) } else { Ok(Http(h)) };
    let (host, path) = (wide(host), wide(path));
    unsafe {
        let session = check(WinHttpOpen(w!("Rustoff"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, None, None, 0))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 30_000)?;
        let connection = check(WinHttpConnect(session.0, PCWSTR(host.as_ptr()), 443, 0))?;
        let request = check(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            PCWSTR(path.as_ptr()),
            None,
            None,
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
        let (mut status, mut size) = (0u32, 4u32);
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            None,
            Some((&raw mut status).cast()),
            &mut size,
            std::ptr::null_mut(),
        )?;
        if status != 200 {
            return Err(Error::new(E_FAIL, format!("réponse HTTP {status}")));
        }
        let mut out = Vec::new();
        let mut chunk = vec![0u8; 64 << 10];
        loop {
            let mut read = 0;
            WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), chunk.len() as u32, &mut read)?;
            if read == 0 {
                return Ok(out);
            }
            out.extend_from_slice(&chunk[..read as usize]);
            if out.len() > max {
                return Err(Error::new(E_FAIL, "réponse trop grosse"));
            }
        }
    }
}

pub fn sha256(data: &[u8]) -> String {
    let mut out = [0u8; 32];
    let ok = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) }.is_ok();
    if ok { out.iter().map(|b| format!("{b:02x}")).collect() } else { String::new() }
}

// ---------------------------------------------------------- Instance unique

const SHOW_EVENT: PCWSTR = w!("Local\\Rustoff.Show");

/// Événement partagé entre instances. `None` si Rustoff tourne déjà.
pub fn claim_instance(wait: bool) -> Option<Owned> {
    for _ in 0..if wait { 50 } else { 1 } {
        unsafe {
            if let Ok(h) = CreateEventW(None, false, false, SHOW_EVENT) {
                let existed = GetLastError() == ERROR_ALREADY_EXISTS;
                let h = Owned(h);
                if !existed {
                    return Some(h);
                }
            }
        }
        if wait {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    None
}

/// Demande à l'instance déjà ouverte de montrer sa fenêtre.
pub fn show_other_instance() {
    unsafe {
        match OpenEventW(EVENT_MODIFY_STATE, false, SHOW_EVENT) {
            Ok(h) => {
                let _ = SetEvent(Owned(h).0);
            }
            Err(_) => {
                MessageBoxW(None, w!("Rustoff est déjà ouvert : son icône est près de l'horloge."), w!("Rustoff"), MB_OK);
            }
        }
    }
}

pub fn wait_show_request(event: &Owned) -> bool {
    unsafe { WaitForSingleObject(event.0, INFINITE) == WAIT_OBJECT_0 }
}

// SAFETY : un handle d'événement est utilisable depuis n'importe quel thread.
unsafe impl Send for Owned {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pid_from_instance_name() {
        assert_eq!(parse_pid("pid_2648_luid_0x00000000_0x0000f79a_phys_0"), Some(2648));
        assert_eq!(parse_pid("luid_0x0"), None);
    }

    #[test]
    fn finds_itself() {
        let me = std::process::id();
        let p = processes().into_iter().find(|p| p.pid == me).unwrap();
        assert!(p.ram > 0);
        assert_eq!(p.session, own_session());
        // La date de création doit correspondre à celle de GetProcessTimes.
        assert!(is_running(me, p.created));
        assert!(!is_running(me, p.created + 1));
        assert!(exe_path(me).unwrap().to_lowercase().ends_with(".exe"));
    }

    #[test]
    fn memory_is_plausible() {
        let r = ram();
        assert!(r.total > 1 << 30 && r.available < r.total);
        let c = Sampler::new().read();
        assert!(c.cache < r.total);
        // Le bureau occupe toujours un peu de VRAM quand il y a une vraie carte.
        assert!(c.vram_total == 0 || c.vram_used > 0);
    }
}
