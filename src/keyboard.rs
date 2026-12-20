//! Teclado AJAZZ AK820 conectado por cable (0C45:8009), interfaz de configuracion con usage page 0xFF13.
//! Protocolo de hcristosm/ak820-linux (docs/PROTOCOL.md, ak820.py) y SpawW/ajazzctl (PROTOCOL.md),
//! ambos probados en 0C45:8009. El receptor 2.4G (0C45:FDFD) y el Bluetooth no aceptan configuracion.

use crate::profile::{Config, Effect};
use hidapi::{HidApi, HidDevice};
use std::ptr::null_mut;
use std::{thread, time::Duration};
use windows_sys::Win32::Foundation::{
    CloseHandle, LocalFree, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::{
    Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW, SECURITY_ATTRIBUTES,
};
use windows_sys::Win32::System::Threading::{
    CreateMutexExW, ReleaseMutex, WaitForSingleObject, MUTEX_MODIFY_STATE,
};

const VID: u16 = 0x0C45;
const PID: u16 = 0x8009;
const DONGLE_PID: u16 = 0xFDFD;
const USAGE_PAGE: u16 = 0xFF13;
pub const MODE_STATIC: u8 = 1;
pub const MODE_BREATH: u8 = 7;
pub const MODE_ROLLING: u8 = 11; // efecto de fabrica (default_mode=11 en rgb-keyboard.xml)
const BRIGHTNESS: u8 = 5; // 0..5
const SPEED: u8 = 3; // 0..5, valor de fabrica
const DELAY: Duration = Duration::from_millis(35); // cmd_delaytime del software oficial

/// Feature report de 65 bytes: [0] = report ID 0, luego los 64 bytes del comando.
pub(crate) type Report = [u8; 65];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Command {
    mode: u8,
    rgb: [u8; 3],
    multicolor: bool,
    speed: u8,
}

impl Command {
    pub fn from_profile(cfg: &Config) -> Result<Self, String> {
        let effect = cfg.keyboard.effect;
        let (mode, multicolor) = match effect {
            Effect::Fixed => (MODE_STATIC, false),
            Effect::Rainbow => (MODE_ROLLING, true),
            Effect::Breath => (MODE_BREATH, cfg.key_multicolor),
            Effect::Off => (0, false),
            Effect::Key(pattern) => (pattern.mode, !pattern.color || cfg.key_multicolor),
            _ => return Err("Efecto no compatible con el teclado AK820".into()),
        };
        Ok(Self {
            mode,
            rgb: if mode == 0 || multicolor {
                [0; 3]
            } else {
                cfg.keyboard.rgb
            },
            multicolor,
            speed: if mode == 0 || mode == MODE_STATIC {
                0
            } else {
                cfg.key_speed
            },
        })
    }
}

pub(crate) fn header(op: u8, count: u8) -> Report {
    let mut r = [0u8; 65];
    r[1] = 0x04;
    r[2] = op;
    r[9] = count;
    r
}

/// Paquete de efecto (va tras `04 13`): modo, RGB, arcoiris, brillo, velocidad, direccion, AA 55.
fn light(command: Command) -> Report {
    let mut r = [0u8; 65];
    r[1] = command.mode;
    r[2..5].copy_from_slice(&command.rgb);
    r[9] = u8::from(command.multicolor);
    r[10] = if command.mode == 0 { 0 } else { BRIGHTNESS };
    r[11] = command.speed;
    r[15] = 0xAA;
    r[16] = 0x55;
    r
}

/// Igual que el software oficial: pausa, SetFeature y, si hace falta, pausa + GetFeature.
/// No exige el ACK (byte 4 == 1): segun ajazzctl es intermitente por diseno.
pub(crate) fn feature(dev: &HidDevice, r: &Report, readback: bool) -> Result<(), String> {
    thread::sleep(DELAY);
    dev.send_feature_report(r)
        .map_err(|e| format!("teclado: error al escribir: {e}"))?;
    if readback {
        thread::sleep(DELAY);
        let mut b = [0u8; 65];
        let _ = dev.get_feature_report(&mut b);
    }
    Ok(())
}

pub(crate) struct Session(HANDLE);

impl Session {
    pub(crate) fn acquire() -> Result<Self, String> {
        // The UI and AuraRam run in different sessions. Both may acquire this lock.
        let mut descriptor = null_mut();
        let access = windows_sys::core::w!("D:P(A;;GA;;;SY)(A;;0x100001;;;IU)");
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                access,
                1,
                &mut descriptor,
                null_mut(),
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let attrs = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let handle = unsafe {
            CreateMutexExW(
                &attrs,
                windows_sys::core::w!("Global\\AuraRGB.AK820"),
                0,
                MUTEX_MODIFY_STATE | windows_sys::Win32::Storage::FileSystem::SYNCHRONIZE,
            )
        };
        let error = std::io::Error::last_os_error();
        unsafe {
            LocalFree(descriptor);
        }
        if handle.is_null() {
            return Err(format!(
                "No se pudo coordinar el acceso al teclado: {error}"
            ));
        }
        match unsafe { WaitForSingleObject(handle, 8000) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Self(handle)),
            _ => {
                unsafe {
                    CloseHandle(handle);
                }
                Err("El teclado está ocupado con otra transferencia.".into())
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

fn present(api: &HidApi, pid: u16) -> bool {
    api.device_list()
        .any(|d| d.vendor_id() == VID && d.product_id() == pid)
}

pub fn info(api: &HidApi) {
    let cfg = api
        .device_list()
        .find(|d| d.vendor_id() == VID && d.product_id() == PID && d.usage_page() == USAGE_PAGE);
    match cfg {
        Some(d) => println!(
            "teclado AK820: por cable, interfaz {} (0xFF13) lista",
            d.interface_number()
        ),
        None if present(api, PID) => {
            println!("teclado AK820: conectado, pero sin la interfaz 0xFF13")
        }
        None if present(api, DONGLE_PID) => {
            println!("teclado AK820: solo por 2.4G; conecta el cable para cambiarlo")
        }
        None => println!("teclado AK820: no encontrado"),
    }
}

/// true si el AK820 esta por cable con su interfaz de luces.
pub fn wired(api: &HidApi) -> bool {
    api.device_list()
        .any(|d| d.vendor_id() == VID && d.product_id() == PID && d.usage_page() == USAGE_PAGE)
}

/// Devuelve Ok(false) si el teclado no esta conectado por cable.
pub fn set(api: &HidApi, mode: u8, rgb: [u8; 3], rainbow: bool) -> Result<bool, String> {
    apply(
        api,
        Command {
            mode,
            rgb,
            multicolor: rainbow,
            speed: SPEED,
        },
    )
}

pub fn apply(api: &HidApi, command: Command) -> Result<bool, String> {
    let Some(d) = api
        .device_list()
        .find(|d| d.vendor_id() == VID && d.product_id() == PID && d.usage_page() == USAGE_PAGE)
    else {
        return Ok(false);
    };
    let dev = d
        .open_device(api)
        .map_err(|e| format!("teclado: no se pudo abrir: {e}"))?;
    let _session = Session::acquire()?;
    feature(&dev, &header(0x18, 0), true)?; // abre sesion
    feature(&dev, &header(0x13, 1), true)?; // sigue 1 paquete de efecto
    feature(&dev, &light(command), false)?;
    feature(&dev, &header(0x02, 0), true)?; // guarda y cierra
    feature(&dev, &header(0xF0, 0), false)?; // aplica
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_bytes() {
        let r = header(0x13, 1);
        assert_eq!(&r[..10], &[0x00, 0x04, 0x13, 0, 0, 0, 0, 0, 0, 0x01]);
        assert!(r[10..].iter().all(|&b| b == 0));
    }

    #[test]
    fn static_light_bytes() {
        let r = light(Command {
            mode: MODE_STATIC,
            rgb: [0x8E, 0xC5, 0xE8],
            multicolor: false,
            speed: SPEED,
        });
        assert_eq!(
            &r[..17],
            &[0x00, 0x01, 0x8E, 0xC5, 0xE8, 0, 0, 0, 0, 0x00, 0x05, 0x03, 0x00, 0, 0, 0xAA, 0x55]
        );
        assert!(r[17..].iter().all(|&b| b == 0));
    }

    #[test]
    fn rainbow_flag() {
        assert_eq!(
            light(Command {
                mode: MODE_ROLLING,
                rgb: [0; 3],
                multicolor: true,
                speed: SPEED
            })[9],
            1
        );
    }

    #[test]
    fn vendor_effects_map_to_the_full_firmware_table() {
        let mut cfg = Config {
            key_speed: 5,
            ..Config::default()
        };
        let mut modes: Vec<_> = Effect::keyboard()
            .map(|effect| {
                cfg.keyboard.effect = effect;
                let r = light(Command::from_profile(&cfg).unwrap());
                if matches!(r[1], 6 | 8) {
                    assert_eq!(r[9], 1);
                }
                if r[1] > 1 {
                    assert_eq!(r[11], 5);
                }
                r[1]
            })
            .collect();
        modes.sort_unstable();
        assert_eq!(modes, (0..20).collect::<Vec<_>>());
    }
}
