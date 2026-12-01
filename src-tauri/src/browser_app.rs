use crate::capture::{copy_png_base64_to_clipboard, copy_text_to_clipboard};
use crate::log_line;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::AtomicIsize;
use std::sync::OnceLock;
use std::time::Duration;
use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const GEMINI_URL: &str = "https://gemini.google.com/app";
const VISUAL_SEARCH_URL: &str = "https://www.google.com/?olud";

static CACHED_BROWSER: OnceLock<Option<PathBuf>> = OnceLock::new();
static TRACKED_GEMINI_HWND: AtomicIsize = AtomicIsize::new(0);

fn find_chromium_browser() -> Option<PathBuf> {
    CACHED_BROWSER
        .get_or_init(|| {
            let local = std::env::var("LOCALAPPDATA").unwrap_or_default();

            let mut reg_cmd = Command::new("reg");
            reg_cmd.args([
                "query",
                r"HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice",
                "/v",
                "ProgId",
            ]);
            #[cfg(target_os = "windows")]
            reg_cmd.creation_flags(CREATE_NO_WINDOW);

            let prefer_edge = reg_cmd
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).contains("MSEdge"))
                .unwrap_or(false);

            let chrome_paths = [
                PathBuf::from(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
                PathBuf::from(r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe"),
                PathBuf::from(&local).join(r"Google\Chrome\Application\chrome.exe"),
            ];
            let edge_paths = [
                PathBuf::from(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"),
                PathBuf::from(r"C:\Program Files\Microsoft\Edge\Application\msedge.exe"),
            ];
            let other_paths = [
                PathBuf::from(r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe"),
                PathBuf::from(&local).join(r"BraveSoftware\Brave-Browser\Application\brave.exe"),
            ];

            let ordered: Vec<&PathBuf> = if prefer_edge {
                edge_paths
                    .iter()
                    .chain(chrome_paths.iter())
                    .chain(other_paths.iter())
                    .collect()
            } else {
                chrome_paths
                    .iter()
                    .chain(edge_paths.iter())
                    .chain(other_paths.iter())
                    .collect()
            };

            ordered.into_iter().find(|p| p.exists()).cloned()
        })
        .clone()
}

#[cfg(target_os = "windows")]
mod win_helpers {
    use super::TRACKED_GEMINI_HWND;
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::sync::atomic::Ordering;
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM, POINT};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY,
        VK_CONTROL,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, EnumWindows, GetCursorPos, GetWindowTextLengthW, GetWindowTextW,
        GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, SetForegroundWindow,
        SetWindowPos, ShowWindow, HWND_NOTOPMOST, HWND_TOP, SWP_NOMOVE, SWP_NOSIZE,
        SWP_SHOWWINDOW, SW_RESTORE,
    };

    fn get_process_exe_name(pid: u32) -> Option<String> {
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = vec![0u16; 512];
            let mut size = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut size,
            )
            .is_ok();
            let _ = CloseHandle(handle);
            if !ok || size == 0 {
                return None;
            }
            let full = String::from_utf16_lossy(&buf[..size as usize]);
            full.rsplit('\\').next().map(|s| s.to_lowercase())
        }
    }

    pub fn get_tracked_window_if_alive() -> Option<HWND> {
        let raw = TRACKED_GEMINI_HWND.load(Ordering::Relaxed);
        if raw == 0 {
            return None;
        }
        let hwnd = HWND(raw as *mut c_void);
        unsafe {
            if IsWindow(hwnd).as_bool() && IsWindowVisible(hwnd).as_bool() {
                let mut pid: u32 = 0;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                if let Some(exe) = get_process_exe_name(pid) {
                    if exe == "chrome.exe" || exe == "msedge.exe" || exe == "brave.exe" {
                        return Some(hwnd);
                    }
                }
            }
        }
        TRACKED_GEMINI_HWND.store(0, Ordering::Relaxed);
        None
    }

    pub fn remember_window(hwnd: HWND) {
        TRACKED_GEMINI_HWND.store(hwnd.0 as isize, Ordering::Relaxed);
    }

    pub fn list_chromium_app_hwnds() -> Vec<isize> {
        unsafe {
            struct ListCtx {
                hwnds: Vec<isize>,
            }
            unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
                let ctx = &mut *(lparam.0 as *mut ListCtx);
                if !IsWindowVisible(hwnd).as_bool() {
                    return BOOL(1);
                }
                let mut pid: u32 = 0;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                if let Some(exe) = get_process_exe_name(pid) {
                    if exe == "chrome.exe" || exe == "msedge.exe" || exe == "brave.exe" {
                        ctx.hwnds.push(hwnd.0 as isize);
                    }
                }
                BOOL(1)
            }
            let mut ctx = ListCtx { hwnds: Vec::new() };
            let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut ListCtx as isize));
            ctx.hwnds
        }
    }

    pub fn find_new_google_app_window(exclude_hwnds: &[isize]) -> Option<(HWND, String)> {
        unsafe {
            struct FindCtx<'a> {
                exclude: &'a [isize],
                found: Option<(HWND, String)>,
            }
            unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
                let ctx = &mut *(lparam.0 as *mut FindCtx<'_>);
                if ctx.exclude.contains(&(hwnd.0 as isize)) || !IsWindowVisible(hwnd).as_bool() {
                    return BOOL(1);
                }
                let len = GetWindowTextLengthW(hwnd);
                if len <= 0 {
                    return BOOL(1);
                }
                let mut buf = vec![0u16; (len + 1) as usize];
                let read = GetWindowTextW(hwnd, &mut buf);
                if read <= 0 {
                    return BOOL(1);
                }
                let title = String::from_utf16_lossy(&buf[..read as usize]);
                let lower = title.to_lowercase();

                if lower.contains("gemini") {
                    return BOOL(1);
                }

                let mut pid: u32 = 0;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                let Some(exe) = get_process_exe_name(pid) else {
                    return BOOL(1);
                };
                if exe != "chrome.exe" && exe != "msedge.exe" && exe != "brave.exe" {
                    return BOOL(1);
                }

                if lower.ends_with("- google chrome")
                    || lower.ends_with("- microsoft edge")
                    || lower.ends_with("- microsoft\u{200b} edge")
                    || lower.ends_with("- brave")
                {
                    return BOOL(1);
                }

                ctx.found = Some((hwnd, title));
                BOOL(0)
            }

            let mut ctx = FindCtx {
                exclude: exclude_hwnds,
                found: None,
            };
            let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut FindCtx<'_> as isize));
            ctx.found
        }
    }

    pub fn find_gemini_app_window() -> Option<(HWND, String)> {
        if let Some(h) = get_tracked_window_if_alive() {
            return Some((h, "<tracked-gemini-app>".to_string()));
        }

        unsafe {
            struct FindCtx {
                found: Option<(HWND, String)>,
            }
            unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
                let ctx = &mut *(lparam.0 as *mut FindCtx);
                if !IsWindowVisible(hwnd).as_bool() {
                    return BOOL(1);
                }
                let len = GetWindowTextLengthW(hwnd);
                if len <= 0 {
                    return BOOL(1);
                }
                let mut buf = vec![0u16; (len + 1) as usize];
                let read = GetWindowTextW(hwnd, &mut buf);
                if read <= 0 {
                    return BOOL(1);
                }
                let title = String::from_utf16_lossy(&buf[..read as usize]);
                let lower = title.to_lowercase();

                if !lower.contains("gemini") {
                    return BOOL(1);
                }

                let mut pid: u32 = 0;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                let Some(exe) = get_process_exe_name(pid) else {
                    return BOOL(1);
                };
                if exe != "chrome.exe" && exe != "msedge.exe" && exe != "brave.exe" {
                    return BOOL(1);
                }

                if lower.ends_with("- google chrome")
                    || lower.ends_with("- microsoft edge")
                    || lower.ends_with("- microsoft\u{200b} edge")
                    || lower.ends_with("- brave")
                {
                    return BOOL(1);
                }

                ctx.found = Some((hwnd, title));
                BOOL(0)
            }

            let mut ctx = FindCtx { found: None };
            let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut FindCtx as isize));
            ctx.found
        }
    }

    /// Safely docks and brings the Chrome Gemini app window to the front as a NORMAL window
    /// (never sets HWND_TOPMOST and never uses AttachThreadInput so other apps can always open/focus freely!).
    pub fn dock_and_focus_window(hwnd: HWND, dock_right: bool) {
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }

            if dock_right {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
                let mut mi = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                    let work = mi.rcWork;
                    let work_w = work.right - work.left;
                    let work_h = work.bottom - work.top;
                    let target_w = ((work_w as f64) * 0.34).clamp(480.0, 720.0) as i32;
                    let target_h = (work_h - 32).max(520);
                    let x = work.right - target_w - 14;
                    let y = work.top + 16;

                    let _ = SetWindowPos(
                        hwnd,
                        HWND_NOTOPMOST,
                        x,
                        y,
                        target_w,
                        target_h,
                        SWP_SHOWWINDOW,
                    );
                }
            } else {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                );
            }

            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid != 0 {
                let _ = AllowSetForegroundWindow(pid);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }

    pub fn send_ctrl_v() {
        unsafe {
            let make_key = |vk: VIRTUAL_KEY, key_up: bool| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: 0,
                        dwFlags: if key_up {
                            KEYEVENTF_KEYUP
                        } else {
                            Default::default()
                        },
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            };

            let vk_v = VIRTUAL_KEY(0x56);
            let inputs = [
                make_key(VK_CONTROL, false),
                make_key(vk_v, false),
                make_key(vk_v, true),
                make_key(VK_CONTROL, true),
            ];
            let _ = SendInput(&inputs, size_of::<INPUT>() as i32);
        }
    }
}

fn percent_encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push('+'),
            other => {
                out.push_str(&format!("%{:02X}", other));
            }
        }
    }
    out
}

pub fn validate_external_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("網址不可為空".to_string());
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err("網址包含無效的控制字元".to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:")) {
        return Err("為保護系統安全，僅允許開啟 https://、http:// 或 mailto: 連結".to_string());
    }
    Ok(trimmed.to_string())
}

/// Safely opens an external URL via Chromium `--app` side window or `tauri-plugin-opener`
/// (NEVER executes shell `cmd /C start`).
pub fn open_url_with_fallback(
    app: &AppHandle,
    raw_url: &str,
    side_window: bool,
) -> Result<(), String> {
    let target_url = validate_external_url(raw_url)?;
    let is_http = target_url.to_ascii_lowercase().starts_with("http");

    if side_window && is_http {
        if let Some(exe) = find_chromium_browser() {
            let url_clone = target_url.clone();
            std::thread::spawn(move || {
                #[cfg(target_os = "windows")]
                {
                    let before_hwnds = win_helpers::list_chromium_app_hwnds();
                    let _ = Command::new(&exe)
                        .arg(format!("--app={url_clone}"))
                        .arg("--new-window")
                        .arg("--window-size=620,840")
                        .spawn();

                    for _ in 0..35 {
                        std::thread::sleep(Duration::from_millis(160));
                        if let Some((h, title)) =
                            win_helpers::find_new_google_app_window(&before_hwnds)
                        {
                            log_line(&format!("side_url: opened '{title}'"));
                            win_helpers::dock_and_focus_window(h, true);
                            break;
                        }
                    }
                }
            });
            return Ok(());
        }
    }

    app.opener()
        .open_url(target_url, None::<&str>)
        .map_err(|e| format!("開啟外部連結失敗: {e}"))
}

/// Opens web text search or web visual search in a compact Chromium side window
/// docked on the right side of the current monitor, or falls back to `tauri-plugin-opener`.
pub fn open_google_search_app(
    app: &AppHandle,
    image_data_url: Option<String>,
    query: Option<String>,
) -> Result<(), String> {
    let clean_query = query
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let has_image = clean_query.is_none()
        && image_data_url
            .as_deref()
            .map(|s| !s.is_empty())
            .unwrap_or(false);

    if has_image {
        if let Some(ref img) = image_data_url {
            copy_png_base64_to_clipboard(img)?;
        }
    }

    let target_url = if let Some(ref q) = clean_query {
        format!(
            "https://www.google.com/search?q={}",
            percent_encode_query(q)
        )
    } else {
        VISUAL_SEARCH_URL.to_string()
    };

    let browser_exe = find_chromium_browser();
    if browser_exe.is_none() {
        return app
            .opener()
            .open_url(target_url, None::<&str>)
            .map_err(|e| format!("開啟搜尋網頁失敗: {e}"));
    }

    std::thread::spawn(move || {
        #[cfg(target_os = "windows")]
        {
            if let Some(exe) = browser_exe {
                let before_hwnds = win_helpers::list_chromium_app_hwnds();
                let _ = Command::new(&exe)
                    .arg(format!("--app={target_url}"))
                    .arg("--new-window")
                    .arg("--window-size=560,840")
                    .spawn();

                let mut found = None;
                for _ in 0..40 {
                    std::thread::sleep(Duration::from_millis(160));
                    if let Some((h, title)) = win_helpers::find_new_google_app_window(&before_hwnds) {
                        log_line(&format!("search_app: opened '{title}'"));
                        found = Some(h);
                        break;
                    }
                }

                if let Some(hwnd) = found {
                    win_helpers::dock_and_focus_window(hwnd, true);
                    if has_image {
                        std::thread::sleep(Duration::from_millis(1300));
                        if let Some(ref img) = image_data_url {
                            let _ = copy_png_base64_to_clipboard(img);
                        }
                        win_helpers::dock_and_focus_window(hwnd, false);
                        std::thread::sleep(Duration::from_millis(80));
                        win_helpers::send_ctrl_v();
                    }
                }
            }
        }
    });

    Ok(())
}

pub fn open_gemini_browser_app(
    image_data_url: Option<String>,
    prompt: Option<String>,
) -> Result<(), String> {
    let has_image = image_data_url
        .as_deref()
        .map(|s| !s.is_empty())
        .unwrap_or(false);

    if let Some(ref img) = image_data_url {
        if !img.is_empty() {
            copy_png_base64_to_clipboard(img)?;
        }
    }

    let browser_exe = find_chromium_browser();

    std::thread::spawn(move || {
        #[cfg(target_os = "windows")]
        {
            let existing = win_helpers::find_gemini_app_window();

            let (hwnd_opt, was_fresh_launch) = if let Some((h, title)) = existing {
                log_line(&format!("browser_app: reusing '{title}'"));
                win_helpers::remember_window(h);
                win_helpers::dock_and_focus_window(h, false);
                (Some(h), false)
            } else if let Some(exe) = browser_exe {
                let _ = Command::new(&exe)
                    .arg(format!("--app={GEMINI_URL}"))
                    .arg("--new-window")
                    .arg("--window-size=540,840")
                    .spawn();

                let mut found = None;
                for _ in 0..40 {
                    std::thread::sleep(Duration::from_millis(180));
                    if let Some((h, title)) = win_helpers::find_gemini_app_window() {
                        log_line(&format!("browser_app: spawned & tracked '{title}'"));
                        win_helpers::remember_window(h);
                        found = Some(h);
                        break;
                    }
                }
                if let Some(h) = found {
                    win_helpers::dock_and_focus_window(h, true);
                }
                (found, true)
            } else {
                (None, false)
            };

            if let Some(hwnd) = hwnd_opt {
                if has_image {
                    std::thread::sleep(Duration::from_millis(if was_fresh_launch {
                        1700
                    } else {
                        220
                    }));
                    win_helpers::dock_and_focus_window(hwnd, false);
                    std::thread::sleep(Duration::from_millis(70));
                    win_helpers::send_ctrl_v();

                    if let Some(ref p) = prompt {
                        let trimmed = p.trim();
                        if !trimmed.is_empty() {
                            std::thread::sleep(Duration::from_millis(420));
                            if copy_text_to_clipboard(trimmed).is_ok() {
                                win_helpers::send_ctrl_v();
                            }
                        }
                    }
                }
            }
        }
    });

    Ok(())
}
