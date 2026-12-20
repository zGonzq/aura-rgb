//! Controlador ASUS Aura USB de la placa (0B05:1939).
//! Protocolo portado de OpenRGB: Controllers/AsusAuraUSBController/AsusAuraUSBController/
//! AsusAuraUSBController.cpp y AsusAuraMainboardController.cpp.

use crate::hex;
use hidapi::{HidApi, HidDevice};
use std::{thread, time::Duration};

const VID: u16 = 0x0B05;
const PID: u16 = 0x1939;
pub const MODE_STATIC: u8 = 0x01;
pub const MODE_RAINBOW: u8 = 0x05;

type Pkt = [u8; 65];

fn pkt(bytes: &[u8]) -> Pkt {
    let mut p = [0u8; 65];
    p[0] = 0xEC;
    p[1..=bytes.len()].copy_from_slice(bytes);
    p
}

fn effect_pkt(channel: u8, mode: u8, shutdown: bool) -> Pkt {
    pkt(&[0x35, channel, 0x00, shutdown as u8, mode])
}

/// Igual que SendColor de OpenRGB: el RGB de cada LED va en 5 + 3 * indice_global.
fn color_pkt(start: u8, count: u8, rgb: [u8; 3], shutdown: bool) -> Pkt {
    let mask = (((1u32 << count) - 1) << start) as u16;
    let mut p = pkt(&[0x36, (mask >> 8) as u8, mask as u8, shutdown as u8]);
    for i in 0..count as usize {
        let o = 5 + 3 * (start as usize + i);
        p[o..o + 3].copy_from_slice(&rgb);
    }
    p
}

#[derive(Debug, PartialEq)]
struct Zone {
    channel: u8,
    leds: u8,
    fixed: bool,
}

/// Port del constructor de AuraMainboardController: zonas en orden (placa primero, luego
/// cada conector ARGB con 1 LED en modo efecto) y canales que OpenRGB pone en modo directo.
fn plan(table: &[u8; 60], fw: &str, info: &[(u8, u8)]) -> (Vec<Zone>, Vec<u8>) {
    let mb_leds = table[0x1B];
    let argb = table[0x02] as usize;
    let mut fixed = Vec::new();
    let mut argb_ch: Vec<Option<u8>> = vec![None; argb];
    for &(ch, ty) in info {
        let idx = (ty & 0x0F) as usize;
        match ty & 0xF0 {
            0x10 => fixed.push(ch),
            0x20 if idx < argb => argb_ch[idx] = Some(ch),
            _ => {}
        }
    }
    let use_info = !info.is_empty()
        && (mb_leds == 0 || !fixed.is_empty())
        && argb_ch.iter().all(Option::is_some);
    let from_zero = fw.starts_with("AULA3-AR32");

    let mut zones = Vec::new();
    let mut next = 0u8;
    if mb_leds > 0 {
        let channel = if use_info {
            fixed[0]
        } else if from_zero {
            argb as u8
        } else {
            next += 1;
            0
        };
        zones.push(Zone {
            channel,
            leds: mb_leds,
            fixed: true,
        });
    }
    for ch in &argb_ch {
        let channel = if use_info { ch.unwrap() } else { next };
        zones.push(Zone {
            channel,
            leds: 1,
            fixed: false,
        });
        next += 1;
    }
    let direct = if use_info {
        info.iter().map(|e| e.0).collect()
    } else {
        zones.iter().map(|z| z.channel).collect()
    };
    (zones, direct)
}

// ---------- E/S HID ----------

fn send(dev: &HidDevice, p: &Pkt) -> Result<(), String> {
    dev.write(p)
        .map_err(|e| format!("error al escribir HID: {e}"))?;
    thread::sleep(Duration::from_millis(20)); // pausa entre paquetes, como aura-off
    Ok(())
}

fn clear_read(dev: &HidDevice) {
    let mut buf = [0u8; 65];
    for _ in 0..64 {
        if !matches!(dev.read_timeout(&mut buf, 10), Ok(n) if n > 0) {
            break;
        }
    }
}

fn read(dev: &HidDevice, ms: i32) -> Option<Pkt> {
    let mut buf = [0u8; 65];
    match dev.read_timeout(&mut buf, ms) {
        Ok(n) if n > 0 => Some(buf),
        _ => None,
    }
}

fn request(dev: &HidDevice, cmd: u8, expect: u8) -> Result<Pkt, String> {
    clear_read(dev);
    send(dev, &pkt(&[cmd]))?;
    match read(dev, 500) {
        Some(b) if b[1] == expect => Ok(b),
        Some(b) => Err(format!(
            "respuesta inesperada a {cmd:#04X}: {}",
            hex(&b[..8])
        )),
        None => Err(format!("sin respuesta a {cmd:#04X}")),
    }
}

fn channel_info(dev: &HidDevice) -> Result<Vec<(u8, u8, u8)>, String> {
    let mut out = Vec::new();
    for ch in 0..16u8 {
        clear_read(dev);
        send(dev, &pkt(&[0x31, ch]))?;
        send(dev, &pkt(&[0xB1]))?;
        match read(dev, 500) {
            Some(b) if b[1] == 0x31 && b[2] == ch && b[3] != 0 => out.push((ch, b[3], b[5])),
            _ => break,
        }
    }
    Ok(out)
}

struct Device {
    dev: HidDevice,
    fw: String,
    table: [u8; 60],
    info: Vec<(u8, u8, u8)>,
}

fn open(api: &HidApi, verbose: bool) -> Result<Device, String> {
    let ifaces: Vec<_> = api
        .device_list()
        .filter(|d| d.vendor_id() == VID && d.product_id() == PID)
        .collect();
    if verbose {
        for d in &ifaces {
            println!(
                "interfaz {}  usage_page {:#06X}  usage {:#06X}",
                d.interface_number(),
                d.usage_page(),
                d.usage()
            );
        }
    }
    let info = ifaces
        .iter()
        .find(|d| d.usage_page() == 0xFF72)
        .or(ifaces.first())
        .ok_or("no se encontro el controlador Aura 0B05:1939")?;
    let dev = info
        .open_device(api)
        .map_err(|e| format!("no se pudo abrir: {e}"))?;

    let b = request(&dev, 0x82, 0x02)?;
    let fw_bytes = &b[2..18];
    let end = fw_bytes.iter().position(|&c| c == 0).unwrap_or(16);
    let fw = String::from_utf8_lossy(&fw_bytes[..end]).into_owned();
    if verbose {
        println!("firmware: {fw:?}");
    }
    if !fw.starts_with("AULA3-") {
        return Err(format!(
            "el firmware {fw:?} no empieza por \"AULA3-\"; me detengo"
        ));
    }

    let b = request(&dev, 0xB0, 0x30)?;
    let mut table = [0u8; 60];
    table.copy_from_slice(&b[4..64]);
    let info = channel_info(&dev)?;
    Ok(Device {
        dev,
        fw,
        table,
        info,
    })
}

pub fn info(api: &HidApi) -> Result<(), String> {
    let d = open(api, true)?;
    println!("tabla de configuracion (60 bytes):");
    for (i, row) in d.table.chunks(6).enumerate() {
        println!("  {:02X}: {}", i * 6, hex(row));
    }
    println!(
        "canales ARGB [0x02] = {}   LEDs de placa [0x1B] = {}   cabezales RGB [0x1D] = {}",
        d.table[0x02], d.table[0x1B], d.table[0x1D]
    );
    if d.info.is_empty() {
        println!("info de canales (0x31/0xB1): sin respuesta, se usa el reparto por defecto");
    }
    for (ch, ty, max) in &d.info {
        println!("canal de efecto {ch}: tipo {ty:#04X}, max LEDs {max}");
    }
    let simple: Vec<_> = d.info.iter().map(|e| (e.0, e.1)).collect();
    let (zones, _) = plan(&d.table, &d.fw, &simple);
    let mut start = 0;
    for z in &zones {
        println!(
            "zona {:<6} canal {}  LEDs {}..{}",
            if z.fixed { "placa" } else { "ARGB" },
            z.channel,
            start,
            start + z.leds as u32
        );
        start += z.leds as u32;
    }
    Ok(())
}

pub fn connected(api: &HidApi) -> bool {
    api.device_list()
        .any(|d| d.vendor_id() == VID && d.product_id() == PID)
}

pub struct Stream {
    device: HidDevice,
    previous: Option<Pkt>,
}

impl Stream {
    pub fn open(api: &HidApi) -> Result<Self, String> {
        let d = open(api, false)?;
        let simple = d.info.iter().map(|e| (e.0, e.1)).collect::<Vec<_>>();
        let (zones, channels) = plan(&d.table, &d.fw, &simple);
        validate_zones(&zones)?;
        for channel in channels {
            send(&d.dev, &effect_pkt(channel, MODE_STATIC, false))?;
        }
        Ok(Self {
            device: d.dev,
            previous: None,
        })
    }

    pub fn paint(&mut self, sample: impl Fn(usize, usize) -> [u8; 3]) -> Result<(), String> {
        let mut packet = color_pkt(0, 16, [0; 3], false);
        for (index, led) in packet[5..53].chunks_exact_mut(3).enumerate() {
            led.copy_from_slice(&sample(index, 16));
        }
        if self.previous == Some(packet) {
            return Ok(());
        }
        match self.device.write(&packet) {
            Ok(n) if n == packet.len() => {
                self.previous = Some(packet);
                Ok(())
            }
            Ok(n) => Err(format!("paquete de la placa incompleto ({n} bytes)")),
            Err(e) => Err(e.to_string()),
        }
    }
}

fn validate_zones(zones: &[Zone]) -> Result<(), String> {
    let total: u32 = zones.iter().map(|z| z.leds as u32).sum();
    if zones.is_empty() || total > 16 {
        return Err(format!(
            "plan de zonas no soportado ({total} LEDs); revisa --info"
        ));
    }
    Ok(())
}

/// Devuelve cuantas zonas se pintaron.
pub fn set(api: &HidApi, mode: u8, rgb: [u8; 3], save: bool) -> Result<usize, String> {
    let d = open(api, false)?;
    let simple: Vec<_> = d.info.iter().map(|e| (e.0, e.1)).collect();
    let (zones, channels) = plan(&d.table, &d.fw, &simple);
    validate_zones(&zones)?;
    let dev = &d.dev;

    // Sin el SetGen1 + modo directo de OpenRGB: en este equipo (AULA3-AR42) deja los canales
    // en negro. Secuencia de aura-off (probada en 0B05:1939): efecto por canal y el mismo
    // color en los 16 huecos de la mascara, asi no depende del indice de cada conector.
    for &ch in &channels {
        send(dev, &effect_pkt(ch, mode, false))?;
        send(dev, &color_pkt(0, 16, rgb, false))?;
    }
    if save {
        // DeviceSaveMode de OpenRGB: efecto de apagado solo en canales fijos, luego commit.
        for z in zones.iter().filter(|z| z.fixed) {
            send(dev, &effect_pkt(z.channel, mode, true))?;
            send(dev, &color_pkt(0, 16, rgb, true))?;
        }
        send(dev, &pkt(&[0x3F, 0x55]))?;
    }
    Ok(zones.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: [u8; 3] = [0x8E, 0xC5, 0xE8];

    #[test]
    fn color_first_led() {
        let p = color_pkt(0, 1, C, false);
        assert_eq!(&p[..8], &[0xEC, 0x36, 0x00, 0x01, 0x00, 0x8E, 0xC5, 0xE8]);
        assert!(p[8..].iter().all(|&b| b == 0));
    }

    #[test]
    fn color_offset_mask_and_position() {
        let p = color_pkt(3, 2, C, true);
        assert_eq!(&p[..5], &[0xEC, 0x36, 0x00, 0x18, 0x01]); // mask 0b11000
        assert!(p[5..14].iter().all(|&b| b == 0));
        assert_eq!(&p[14..20], &[0x8E, 0xC5, 0xE8, 0x8E, 0xC5, 0xE8]);
        assert!(p[20..].iter().all(|&b| b == 0));
    }

    #[test]
    fn color_all_slots() {
        let p = color_pkt(0, 16, C, false);
        assert_eq!(&p[..5], &[0xEC, 0x36, 0xFF, 0xFF, 0x00]);
        assert!(p[5..53].chunks(3).all(|c| c == C));
        assert!(p[53..].iter().all(|&b| b == 0));
    }

    #[test]
    fn color_high_mask_byte() {
        let p = color_pkt(8, 4, C, false);
        assert_eq!((p[2], p[3]), (0x0F, 0x00));
    }

    #[test]
    fn effect_and_commit() {
        assert_eq!(
            &effect_pkt(2, MODE_STATIC, false)[..6],
            &[0xEC, 0x35, 2, 0, 0, 1]
        );
        assert_eq!(
            &effect_pkt(0, MODE_STATIC, true)[..6],
            &[0xEC, 0x35, 0, 0, 1, 1]
        );
        assert_eq!(&pkt(&[0x3F, 0x55])[..4], &[0xEC, 0x3F, 0x55, 0x00]);
    }

    fn table(argb: u8, mb: u8) -> [u8; 60] {
        let mut t = [0u8; 60];
        t[0x02] = argb;
        t[0x1B] = mb;
        t
    }

    #[test]
    fn plan_fallback() {
        let (z, d) = plan(&table(2, 3), "AULA3-6K75", &[]);
        assert_eq!(
            z,
            vec![
                Zone {
                    channel: 0,
                    leds: 3,
                    fixed: true
                },
                Zone {
                    channel: 1,
                    leds: 1,
                    fixed: false
                },
                Zone {
                    channel: 2,
                    leds: 1,
                    fixed: false
                },
            ]
        );
        assert_eq!(d, vec![0, 1, 2]);
    }

    #[test]
    fn plan_ar32_argb_from_zero() {
        let (z, _) = plan(&table(2, 3), "AULA3-AR32-0207", &[]);
        let ch: Vec<_> = z.iter().map(|z| z.channel).collect();
        assert_eq!(ch, vec![2, 0, 1]);
    }

    #[test]
    fn plan_channel_info() {
        let (z, d) = plan(
            &table(2, 3),
            "AULA3-6K75",
            &[(0, 0x21), (1, 0x20), (2, 0x10)],
        );
        let ch: Vec<_> = z.iter().map(|z| z.channel).collect();
        assert_eq!(ch, vec![2, 1, 0]);
        assert_eq!(d, vec![0, 1, 2]);
    }
}
