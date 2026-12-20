//! Integración con Win32 para la consola, la instancia única y el inicio automático.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, SetEvent, WaitForSingleObject, INFINITE,
};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "aura";

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

/// Para el modo comando: el exe es de subsistema "windows" y sin esto no imprime nada.
pub fn attach_console() {
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

/// Some(evento) si es la primera instancia. Si ya hay una abierta, le pide que muestre
/// su ventana y devuelve None. El evento con nombre hace de marca de instancia unica.
pub fn first_instance() -> Option<usize> {
    let name = wide("Local\\aura-rgb-show");
    let ev = unsafe { CreateEventW(null_mut(), 0, 0, name.as_ptr()) };
    if ev.is_null() {
        return Some(0); // sin evento: sin instancia unica, pero la app funciona
    }
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe {
            SetEvent(ev);
            CloseHandle(ev);
        }
        return None;
    }
    Some(ev as usize) // vive hasta que termina el proceso
}

/// Bloquea hasta que otra instancia pida mostrar la ventana. false si no hay evento.
pub fn wait_show_request(ev: usize) -> bool {
    ev != 0 && unsafe { WaitForSingleObject(ev as _, INFINITE) } == 0
}

fn run_command() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(format!("\"{}\" --tray", exe.display()))
}

/// El autoinicio esta activo si el valor de HKCU\...\Run apunta a este mismo exe.
pub fn autostart_enabled() -> bool {
    let (key, value) = (wide(RUN_KEY), wide(RUN_VALUE));
    let mut buf = [0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if rc != 0 {
        return false;
    }
    let got = String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1)]);
    run_command().is_ok_and(|want| got.eq_ignore_ascii_case(&want))
}

pub fn set_autostart(on: bool) -> Result<(), String> {
    let (key, value) = (wide(RUN_KEY), wide(RUN_VALUE));
    let rc = if on {
        let data = wide(&run_command()?);
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                REG_SZ,
                data.as_ptr().cast(),
                (data.len() * 2) as u32,
            )
        }
    } else {
        match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr()) } {
            2 => 0, // ERROR_FILE_NOT_FOUND: ya estaba desactivado
            rc => rc,
        }
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(format!("registro: error {rc}"))
    }
}
