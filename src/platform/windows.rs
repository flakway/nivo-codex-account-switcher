//! Native Win32 helpers: user/session-scoped DACL security attributes,
//! motion preference query, fatal dialog, child UI process tracking, and
//! native tray balloon notifications.

use std::{
    ffi::c_void,
    os::windows::io::AsRawHandle,
    path::Path,
    process::{Child, Command, ExitStatus},
    ptr,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, GetLastError, HANDLE, HWND, LPARAM, LRESULT, LocalFree, WPARAM},
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SDDL_REVISION_1,
        },
        GetSecurityDescriptorDacl, GetTokenInformation, IsValidSecurityDescriptor,
        PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_GROUPS, TOKEN_QUERY, TOKEN_USER,
        TokenLogonSid, TokenSessionId, TokenUser,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
    UI::{
        Controls::WM_MOUSELEAVE,
        Shell::{
            DefSubclassProc, NIF_INFO, NIIF_INFO, NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY,
            NOTIFYICONDATAW, RemoveWindowSubclass, SetWindowSubclass, Shell_NotifyIconW,
        },
        WindowsAndMessaging::{
            IsWindowVisible, MB_ICONERROR, MessageBoxW, PostMessageW, SPI_GETCLIENTAREAANIMATION,
            SystemParametersInfoW, WM_NCDESTROY, WM_PAINT,
        },
    },
};

/// Encodes a Rust string as a NUL-terminated UTF-16 buffer for Win32 `*W` APIs.
pub fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Computes a deterministic 64-bit FNV-1a hash for a normalized Windows path.
/// Used to scope IPC pipes, events, and mutexes per data directory so isolated
/// test/benchmark runs never collide with a live user instance.
pub fn dir_hash(dir: &Path) -> u64 {
    let raw = dir.to_string_lossy();
    let trimmed = raw.trim_end_matches(['\\', '/']);
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in trimmed.bytes() {
        hash ^= u64::from(byte.to_ascii_lowercase());
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Returns the current Windows Terminal Services session ID (or `0` on failure).
pub fn current_session_id() -> u32 {
    let mut token: HANDLE = ptr::null_mut();
    let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) };
    if ok == 0 || token.is_null() {
        return 0;
    }
    let mut session_id = 0u32;
    let mut returned = 0u32;
    unsafe {
        let _ = GetTokenInformation(
            token,
            TokenSessionId,
            (&mut session_id as *mut u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
            &mut returned,
        );
        CloseHandle(token);
    }
    session_id
}

/// Queries whether Windows client-area animations are enabled.
pub fn windows_motion() -> bool {
    let mut on: i32 = 1;
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut on as *mut i32).cast::<c_void>(),
            0,
        );
    }
    on != 0
}

/// Displays a modal native Win32 error box.
pub fn fail(message: &str) {
    let text = wide_null(message);
    let title = wide_null("Nivo");
    unsafe {
        MessageBoxW(ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_ICONERROR);
    }
}

/// A delayed mouse-leave can arrive after the last frame of SW_HIDE. Winit
/// handles it as PointerGone and requests a redraw that Windows suppresses.
/// Deliver that redraw explicitly, even if the cursor left much later.
pub fn install_hidden_window_wake(hwnd: isize) {
    unsafe extern "system" fn on_message(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        id: usize,
        _: usize,
    ) -> LRESULT {
        // SAFETY: the subclass is installed on the window's owning thread,
        // holds no application state and is removed before destruction.
        unsafe {
            if msg == WM_NCDESTROY {
                RemoveWindowSubclass(hwnd, Some(on_message), id);
            } else if msg == WM_MOUSELEAVE && IsWindowVisible(hwnd) == 0 {
                post_paint_wake(hwnd as isize);
            }
            DefSubclassProc(hwnd, msg, wparam, lparam)
        }
    }
    unsafe {
        SetWindowSubclass(hwnd as HWND, Some(on_message), 1, 0);
    }
}

/// Posts a single `WM_PAINT` to wake a hidden winit/eframe window on demand.
pub fn post_paint_wake(hwnd: isize) {
    if hwnd != 0 {
        unsafe {
            PostMessageW(hwnd as HWND, WM_PAINT, 0, 0);
        }
    }
}

/// Owned Win32 `SECURITY_ATTRIBUTES` with a protected DACL restricted to the
/// current logon session SID (falling back to the current user SID if no logon
/// SID exists in the process token).
///
/// The DACL uses SDDL `D:P(A;;GA;;;<SID>)`:
/// - `P` (Protected): blocks inheritance of permissive parent ACEs.
/// - `(A;;GA;;;<SID>)`: grants `GENERIC_ALL` exclusively to the current logon
///   session / user SID; all other users, services, and remote clients are denied.
pub struct UserSecurityAttributes {
    sddl: String,
    descriptor: PSECURITY_DESCRIPTOR,
    attrs: SECURITY_ATTRIBUTES,
}

impl UserSecurityAttributes {
    /// Builds a protected DACL scoped to the current logon session / user SID.
    pub fn current_user() -> Result<Self, String> {
        let sid_string = current_logon_or_user_sid()?;
        let sddl = format!("D:P(A;;GA;;;{sid_string})");
        let wide_sddl = wide_null(&sddl);
        let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide_sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                ptr::null_mut(),
            )
        };
        if ok == 0 || descriptor.is_null() {
            return Err(format!(
                "ConvertStringSecurityDescriptorToSecurityDescriptorW failed (err={})",
                unsafe { GetLastError() }
            ));
        }
        let attrs = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        Ok(Self {
            sddl,
            descriptor,
            attrs,
        })
    }

    pub fn as_ptr(&self) -> *const SECURITY_ATTRIBUTES {
        &self.attrs
    }

    pub fn sddl(&self) -> &str {
        &self.sddl
    }

    /// Validates that the underlying Win32 security descriptor is well-formed
    /// and carries an explicit, non-NULL DACL.
    pub fn is_valid(&self) -> bool {
        if self.descriptor.is_null() {
            return false;
        }
        unsafe {
            if IsValidSecurityDescriptor(self.descriptor) == 0 {
                return false;
            }
            let mut dacl_present: i32 = 0;
            let mut dacl = ptr::null_mut();
            let mut dacl_defaulted: i32 = 0;
            if GetSecurityDescriptorDacl(
                self.descriptor,
                &mut dacl_present,
                &mut dacl,
                &mut dacl_defaulted,
            ) == 0
            {
                return false;
            }
            dacl_present != 0 && !dacl.is_null()
        }
    }
}

impl Drop for UserSecurityAttributes {
    fn drop(&mut self) {
        if !self.descriptor.is_null() {
            unsafe {
                LocalFree(self.descriptor);
            }
            self.descriptor = ptr::null_mut();
        }
    }
}

fn sid_to_string(sid: *mut c_void) -> Result<String, String> {
    let mut wide_ptr: *mut u16 = ptr::null_mut();
    let ok = unsafe { ConvertSidToStringSidW(sid, &mut wide_ptr) };
    if ok == 0 || wide_ptr.is_null() {
        return Err(format!("ConvertSidToStringSidW failed (err={})", unsafe {
            GetLastError()
        }));
    }
    let result = unsafe {
        let mut len = 0usize;
        while *wide_ptr.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(wide_ptr, len);
        let text = String::from_utf16_lossy(slice);
        LocalFree(wide_ptr.cast::<c_void>());
        text
    };
    Ok(result)
}

fn query_token_info(token: HANDLE, class: i32) -> Result<Vec<u8>, u32> {
    let mut needed: u32 = 0;
    unsafe {
        let _ = GetTokenInformation(token, class, ptr::null_mut(), 0, &mut needed);
    }
    if needed == 0 {
        return Err(unsafe { GetLastError() });
    }
    let mut buf = vec![0u8; needed as usize];
    let ok = unsafe {
        GetTokenInformation(
            token,
            class,
            buf.as_mut_ptr().cast::<c_void>(),
            needed,
            &mut needed,
        )
    };
    if ok == 0 {
        return Err(unsafe { GetLastError() });
    }
    Ok(buf)
}

fn current_logon_or_user_sid() -> Result<String, String> {
    let mut token: HANDLE = ptr::null_mut();
    let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) };
    if ok == 0 || token.is_null() {
        return Err(format!("OpenProcessToken failed (err={})", unsafe {
            GetLastError()
        }));
    }
    let result = (|| {
        // Prefer TokenLogonSid (scopes strictly to the current logon session).
        if let Ok(buf) = query_token_info(token, TokenLogonSid) {
            if buf.len() >= std::mem::size_of::<TOKEN_GROUPS>() {
                let groups = unsafe { &*(buf.as_ptr().cast::<TOKEN_GROUPS>()) };
                if groups.GroupCount > 0 && !groups.Groups[0].Sid.is_null() {
                    if let Ok(sid) = sid_to_string(groups.Groups[0].Sid) {
                        return Ok(sid);
                    }
                }
            }
        }
        // Fallback to TokenUser when no logon SID is attached to the token.
        let buf = query_token_info(token, TokenUser)
            .map_err(|err| format!("GetTokenInformation(TokenUser) failed (err={err})"))?;
        if buf.len() < std::mem::size_of::<TOKEN_USER>() {
            return Err("TokenUser buffer too small".into());
        }
        let user = unsafe { &*(buf.as_ptr().cast::<TOKEN_USER>()) };
        sid_to_string(user.User.Sid)
    })();
    unsafe {
        CloseHandle(token);
    }
    result
}

/// Handle to a spawned child `Nivo.exe --ui` process monitored by Core.
pub struct UiProcess {
    child: Child,
}

impl UiProcess {
    /// Spawns `Nivo.exe --ui --pipe <pipe_name>` (plus any optional extra args
    /// such as `--settings`).
    pub fn spawn(pipe_name: &str, extra_args: &[&str]) -> Result<Self, String> {
        let exe = std::env::current_exe()
            .map_err(|e| format!("Failed to locate current executable: {e}"))?;
        let mut cmd = Command::new(exe);
        cmd.arg("--ui").arg("--pipe").arg(pipe_name);
        for arg in extra_args {
            cmd.arg(arg);
        }
        let child = cmd
            .spawn()
            .map_err(|e| format!("Failed to spawn Nivo UI process: {e}"))?;
        Ok(Self { child })
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Returns the raw Win32 process `HANDLE` suitable for `WaitForSingleObject`
    /// or `MsgWaitForMultipleObjects` so Core detects UI exit/crash immediately.
    pub fn raw_handle(&self) -> HANDLE {
        self.child.as_raw_handle() as HANDLE
    }

    pub fn try_wait(&mut self) -> Result<Option<ExitStatus>, String> {
        self.child
            .try_wait()
            .map_err(|e| format!("Failed to poll UI process: {e}"))
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.try_wait(), Ok(None))
    }

    /// Force-terminates and reaps the UI child process if it is still running.
    pub fn terminate(&mut self) {
        if self.is_running() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn copy_wide_fixed<const N: usize>(dst: &mut [u16; N], text: &str) {
    dst.fill(0);
    for (slot, unit) in dst
        .iter_mut()
        .take(N.saturating_sub(1))
        .zip(text.encode_utf16())
    {
        *slot = unit;
    }
}

/// Shows a native Windows system tray balloon/toast notification via
/// `Shell_NotifyIconW` (`NIF_INFO`) bound to Core's hidden window `hwnd`.
///
/// If `already_added` is `false`, registers the icon slot (`NIM_ADD`);
/// otherwise updates it in place (`NIM_MODIFY`).
pub fn show_tray_balloon(
    hwnd: HWND,
    uid: u32,
    title: &str,
    body: &str,
    warning: bool,
    already_added: bool,
) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = uid;
    data.uFlags = NIF_INFO;
    data.dwInfoFlags = if warning { NIIF_WARNING } else { NIIF_INFO };
    copy_wide_fixed(&mut data.szInfoTitle, title);
    copy_wide_fixed(&mut data.szInfo, body);
    let msg = if already_added { NIM_MODIFY } else { NIM_ADD };
    unsafe { Shell_NotifyIconW(msg, &data) != 0 }
}

/// Removes a notification icon slot previously added by `show_tray_balloon`.
pub fn remove_tray_balloon(hwnd: HWND, uid: u32) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = uid;
    unsafe { Shell_NotifyIconW(NIM_DELETE, &data) != 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_security_attributes_has_protected_non_null_dacl() {
        let sa = UserSecurityAttributes::current_user().expect("create user DACL");
        assert!(
            sa.is_valid(),
            "security descriptor must be valid with non-null DACL"
        );
        assert!(
            sa.sddl().starts_with("D:P(A;;GA;;;S-1-5-"),
            "unexpected SDDL: {}",
            sa.sddl()
        );
        assert!(
            !sa.sddl().contains("WD") && !sa.sddl().contains("AN") && !sa.sddl().contains("NU"),
            "DACL must not allow Everyone, Anonymous, or Network: {}",
            sa.sddl()
        );
    }

    #[test]
    fn dir_hash_is_case_and_trailing_slash_insensitive() {
        let a = dir_hash(Path::new(r"C:\Temp\NivoData\Takt"));
        let b = dir_hash(Path::new(r"c:\temp\nivodata\takt\"));
        let c = dir_hash(Path::new(r"C:\Temp\NivoData\Other"));
        assert_eq!(a, b);
        assert_ne!(a, c);
    }
}
