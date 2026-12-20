//! aura: luces RGB del PC. Sin argumentos abre la ventana (con icono en la bandeja);
//! con argumentos funciona como comando: aplica, guarda en cada dispositivo y termina.
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod animation;
mod board;
mod gui;
mod keyboard;
mod profile;
mod ram;
mod ram_pipe;
mod screen;
mod screen_panel;
mod service;
mod sys;

use hidapi::HidApi;
use std::process::ExitCode;

// #8EC5E8 del tema con gamma 2.2: en LEDs el valor sin corregir se ve casi blanco.
pub const DEFAULT_RGB: [u8; 3] = [0x46, 0x91, 0xCF];

const USAGE: &str = "uso:
  aura                 abre la ventana (aura --tray: arranca oculta en la bandeja)
  aura --info          solo lectura: estado de la placa y del teclado
  aura --info --ram    solo lectura del SMBus de la RAM (requiere administrador y PawnIO)
  aura --apply-profile  pide a AuraRam que aplique el perfil guardado
  aura --screen-info   comprueba la pantalla AK820 Pro por USB
  aura --screen-clock  sincroniza el reloj integrado del teclado
  aura --screen-cpu    carga una captura puntual de CPU y reemplaza la imagen
  aura --screen-image ARCHIVO  carga una imagen o GIF y reemplaza lo anterior
  aura --detect --ram  reasigna direcciones ENE y lee nombre/tabla de cada modulo (sin color)
  aura --ram [RRGGBB|rainbow]  color de la RAM (administrador); --no-save para probar
  aura [RRGGBB]        color fijo (por defecto 4691CF) y lo guarda
  aura rainbow         vuelve a los efectos de fabrica (arcoiris)
opciones:
  --placa | --teclado  aplica solo a ese dispositivo
  --no-save            placa: envia sin guardar (el teclado siempre guarda)";

pub fn hex(b: &[u8]) -> String {
    b.iter()
        .map(|x| format!("{x:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn parse_rgb(s: &str) -> Option<[u8; 3]> {
    let s = s.strip_prefix('#').unwrap_or(s);
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

fn run(args: &[String]) -> Result<(), String> {
    match args {
        [flag] if flag == "--screen-info" => {
            let api = HidApi::new().map_err(|e| e.to_string())?;
            return if screen::available(&api) {
                println!("AK820 Pro: control 0xFF13 y pantalla 0xFF68 por USB");
                Ok(())
            } else {
                Err("No se detectó una pantalla AK820 Pro por USB.".into())
            };
        }
        [flag] if flag == "--screen-clock" => return screen::sync_clock(),
        [flag] if flag == "--screen-cpu" => {
            let (percent, image) = screen::capture_cpu()?;
            screen::send_media(&screen::Media::still(image), |_, _| {})?;
            println!("Pantalla: captura de CPU al {percent}% enviada");
            return Ok(());
        }
        [flag, path] if flag == "--screen-image" => {
            let media = screen::load_media(std::path::Path::new(path))?;
            screen::send_media(&media, |_, _| {})?;
            println!("Pantalla: {} cuadros enviados", media.frame_count());
            return Ok(());
        }
        _ => {}
    }
    if args.iter().any(|arg| arg.starts_with("--screen-")) {
        return Err(USAGE.into());
    }
    if args == ["--apply-profile"] || args == ["--apply-ram-profile"] {
        return ram_pipe::apply();
    }
    if args == ["--init-profile"] {
        return gui::init_profile();
    }
    if args == ["--help"] {
        println!("{USAGE}");
        return Ok(());
    }
    if args.iter().filter(|arg| arg.starts_with("--")).any(|arg| {
        !matches!(
            arg.as_str(),
            "--info" | "--detect" | "--ram" | "--placa" | "--teclado" | "--no-save"
        )
    }) {
        return Err(USAGE.into());
    }
    let flag = |f: &str| args.iter().any(|a| a == f);
    let save = !flag("--no-save");
    let (only_board, only_kb) = (flag("--placa"), flag("--teclado"));
    let (do_board, do_kb) = (only_board || !only_kb, only_kb || !only_board);
    let rest: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| !a.starts_with("--"))
        .collect();
    let info = flag("--info");
    if info && !rest.is_empty() {
        return Err(USAGE.into());
    }
    let rainbow = rest == ["rainbow"];
    let rgb = match rest.as_slice() {
        [] | ["rainbow"] => DEFAULT_RGB,
        [c] => parse_rgb(c).ok_or(USAGE)?,
        _ => return Err(USAGE.into()),
    };

    // La consola accede directamente a la RAM. La interfaz usa AuraRam.
    if flag("--ram") {
        return match (info, flag("--detect")) {
            (true, false) => ram::info(),
            (false, true) => ram::detect(),
            (false, false) => {
                let mode = if rainbow {
                    ram::MODE_RAINBOW
                } else {
                    ram::MODE_STATIC
                };
                ram::set(mode, rgb, save)
            }
            _ => Err(USAGE.into()),
        };
    }
    let api = HidApi::new().map_err(|e| format!("hidapi: {e}"))?;

    if info {
        if do_board {
            board::info(&api)?;
        }
        if do_kb {
            keyboard::info(&api);
        }
        return Ok(());
    }

    let (done, errors) = apply_hid(&api, rainbow, rgb, save, do_board, do_kb);
    for line in done {
        println!("{line}");
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

/// Placa y teclado (no piden administrador). Devuelve (lineas de estado, errores).
pub fn apply_hid(
    api: &HidApi,
    rainbow: bool,
    rgb: [u8; 3],
    save: bool,
    do_board: bool,
    do_kb: bool,
) -> (Vec<String>, Vec<String>) {
    let (mut done, mut errors) = (Vec::new(), Vec::new());
    if do_board {
        let mode = if rainbow {
            board::MODE_RAINBOW
        } else {
            board::MODE_STATIC
        };
        match board::set(api, mode, if rainbow { [0; 3] } else { rgb }, save) {
            Ok(n) => done.push(format!(
                "placa: {n} zonas {}",
                if save { "(guardado)" } else { "(sin guardar)" }
            )),
            Err(e) => errors.push(e),
        }
    }
    if do_kb {
        let mode = if rainbow {
            keyboard::MODE_ROLLING
        } else {
            keyboard::MODE_STATIC
        };
        match keyboard::set(api, mode, rgb, rainbow) {
            Ok(true) => done.push("teclado: listo (guardado)".into()),
            Ok(false) => done.push("teclado: AK820 no conectado por cable, omitido".into()),
            Err(e) => errors.push(e),
        }
    }
    (done, errors)
}

fn main() -> ExitCode {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--service")) {
        return service::dispatch();
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args == ["--tray"] {
        let Some(show_event) = sys::first_instance() else {
            return ExitCode::SUCCESS; // ya estaba abierta: se le pidio mostrarse
        };
        return match gui::run(!args.is_empty(), show_event) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    sys::attach_console();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse() {
        assert_eq!(parse_rgb("8EC5E8"), Some([0x8E, 0xC5, 0xE8]));
        assert_eq!(parse_rgb("#8ec5e8"), Some([0x8E, 0xC5, 0xE8]));
        assert_eq!(parse_rgb("+EC5E8"), None);
        assert_eq!(parse_rgb("8EC5E"), None);
    }
}
