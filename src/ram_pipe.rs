use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::ptr::null_mut;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::{
    Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW, SECURITY_ATTRIBUTES,
};
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Pipes::*;

const PIPE: &str = r"\\.\pipe\AuraRam.ApplyProfile.v1";
const APPLY: u8 = 1;
const SUCCESS: u8 = 0;
const FAILED: u8 = 1;
// FILE_APPEND_DATA has the same bit as FILE_CREATE_PIPE_INSTANCE on a pipe.
const CLIENT_ACCESS: u32 = FILE_GENERIC_READ | (FILE_GENERIC_WRITE & !FILE_APPEND_DATA);

fn pending(pipe: &File) -> io::Result<u32> {
    let mut bytes = 0;
    if unsafe {
        PeekNamedPipe(
            pipe.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            &mut bytes,
            null_mut(),
        )
    } == 0
    {
        Err(io::Error::last_os_error())
    } else {
        Ok(bytes)
    }
}

fn read_byte(pipe: &mut File, timeout: Duration) -> io::Result<u8> {
    let deadline = Instant::now() + timeout;
    loop {
        let count = pending(pipe)?;
        if count > 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "mensaje invalido",
            ));
        }
        if count == 1 {
            let mut byte = [0];
            pipe.read_exact(&mut byte)?;
            return Ok(byte[0]);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "el servicio no respondio a tiempo",
            ));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn apply() -> Result<(), String> {
    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(true)
        .access_mode(CLIENT_ACCESS)
        .security_qos_flags(SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION);
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut pipe = loop {
        match options.open(PIPE) {
            Ok(pipe) => break pipe,
            Err(error)
                if Instant::now() < deadline
                    && matches!(
                        error.raw_os_error().map(|e| e as u32),
                        Some(ERROR_PIPE_BUSY | ERROR_FILE_NOT_FOUND)
                    ) =>
            {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(error) => return Err(format!("no se pudo conectar con AuraRam: {error}")),
        }
    };
    pipe.write_all(&[APPLY]).map_err(|e| e.to_string())?;
    match read_byte(&mut pipe, Duration::from_secs(25)).map_err(|e| e.to_string())? {
        SUCCESS => Ok(()),
        FAILED => Err("Uno o más dispositivos quedaron pendientes. Revisa cambio-ram.log.".into()),
        _ => Err("respuesta desconocida de AuraRam".into()),
    }
}

pub fn listen(
    sid: &str,
    on_apply: impl Fn(mpsc::Sender<bool>) -> bool + Send + 'static,
) -> io::Result<()> {
    if !sid.starts_with("S-1-") || !sid[4..].bytes().all(|b| b.is_ascii_digit() || b == b'-') {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "SID invalido"));
    }
    let sddl: Vec<u16> = format!("D:P(A;;GA;;;SY)(A;;{CLIENT_ACCESS:#x};;;{sid})")
        .encode_utf16()
        .chain([0])
        .collect();
    let mut descriptor = null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut descriptor,
            null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let attrs = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let name: Vec<u16> = PIPE.encode_utf16().chain([0]).collect();
    let handle = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            64,
            64,
            0,
            &attrs,
        )
    };
    let err = io::Error::last_os_error();
    unsafe {
        LocalFree(descriptor);
    }
    if handle == INVALID_HANDLE_VALUE {
        return Err(err);
    }
    let mut pipe = unsafe { File::from_raw_handle(handle) };
    std::thread::Builder::new()
        .name("AuraRam pipe".into())
        .spawn(move || loop {
            if unsafe { ConnectNamedPipe(pipe.as_raw_handle(), null_mut()) } == 0
                && unsafe { GetLastError() } != ERROR_PIPE_CONNECTED
            {
                // A client can close before ConnectNamedPipe sees the connection.
                unsafe {
                    DisconnectNamedPipe(pipe.as_raw_handle());
                }
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
            if read_byte(&mut pipe, Duration::from_millis(500)).ok() == Some(APPLY) {
                let (tx, rx) = mpsc::channel();
                if !on_apply(tx) {
                    return;
                }
                let reply = if rx.recv_timeout(Duration::from_secs(24)) == Ok(true) {
                    SUCCESS
                } else {
                    FAILED
                };
                if pipe.write_all(&[reply]).is_ok() {
                    // Let the client read the result. Bound the wait even for a client that never closes.
                    let deadline = Instant::now() + Duration::from_secs(1);
                    while Instant::now() < deadline && pending(&pipe).is_ok() {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                }
            }
            unsafe {
                DisconnectNamedPipe(pipe.as_raw_handle());
            }
        })?;
    Ok(())
}
