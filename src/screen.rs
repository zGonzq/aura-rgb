//! TFT del AK820 Pro por USB. FF13 envía comandos, FF68 solo bloques RGB565.
use crate::keyboard::{self, Report};
use hidapi::{DeviceInfo, HidApi, HidDevice};
use image::{AnimationDecoder, ImageDecoder, ImageFormat, ImageReader, Rgb, RgbImage};
use std::{
    io::{Cursor, Read},
    path::Path,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows_sys::Win32::System::{SystemInformation::GetLocalTime, Threading::GetSystemTimes};

pub const SIZE: u32 = 128;
const BLOCK: usize = 4096;
const HEADER: usize = 256;
const FRAME_BYTES: usize = SIZE as usize * SIZE as usize * 2;
const MAX_FILE: usize = 12 * 1024 * 1024;
pub const MAX_FRAMES: usize = 140;

pub struct Media(Vec<Frame>);

struct Frame {
    pixels: RgbImage,
    /// The keyboard encodes delays as one byte per frame in 2 ms units.
    ticks: u8,
}

impl Media {
    pub fn still(pixels: RgbImage) -> Self {
        Self(vec![Frame { pixels, ticks: 100 }])
    }

    pub fn frame_count(&self) -> usize {
        self.0.len()
    }

    pub fn preview(&self, elapsed: Duration) -> (usize, &RgbImage, Duration) {
        let total: u128 = self.0.iter().map(|frame| u128::from(frame.ticks) * 2).sum();
        let mut position = elapsed.as_millis() % total;
        for (index, frame) in self.0.iter().enumerate() {
            let millis = u128::from(frame.ticks) * 2;
            if position < millis {
                return (
                    index,
                    &frame.pixels,
                    Duration::from_millis((millis - position) as u64),
                );
            }
            position -= millis;
        }
        unreachable!("position is within the animation");
    }

    pub fn blocks(&self) -> usize {
        (HEADER + self.frame_count() * FRAME_BYTES).div_ceil(BLOCK)
    }
}

fn collection(api: &HidApi, page: u16, usage: u16) -> Result<&DeviceInfo, String> {
    let mut devices = api.device_list().filter(|d| {
        d.vendor_id() == 0x0C45
            && d.product_id() == 0x8009
            && d.usage_page() == page
            && d.usage() == usage
    });
    let first = devices
        .next()
        .ok_or("Conecta el AK820 Pro por cable USB.")?;
    if devices.next().is_some() {
        return Err(
            "Hay más de un AK820 Pro conectado. Deja conectado el que quieres configurar.".into(),
        );
    }
    Ok(first)
}

pub fn available(api: &HidApi) -> bool {
    collection(api, 0xFF13, 1).is_ok() && collection(api, 0xFF68, 0x61).is_ok()
}

fn open_control(api: &HidApi) -> Result<HidDevice, String> {
    // This control collection also exists on revisions without TFT.
    collection(api, 0xFF68, 0x61)?;
    collection(api, 0xFF13, 1)?
        .open_device(api)
        .map_err(|e| e.to_string())
}

fn send_command(dev: &HidDevice, report: &Report) -> Result<(), String> {
    keyboard::feature(dev, report, false)?;
    thread::sleep(Duration::from_millis(220));
    let deadline = Instant::now() + Duration::from_secs(3);
    let op = report[2];
    loop {
        let mut response = [0u8; 65];
        if let Ok(count) = dev.get_feature_report(&mut response) {
            if count >= 5 && response[1] == 0x04 && response[2] == op && response[4] != 0 {
                return match response[4] {
                    1 => Ok(()),
                    code => Err(format!(
                        "La pantalla rechazó el comando {op:#04X} (estado {code:#04X})."
                    )),
                };
            }
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "El teclado no confirmó el comando de pantalla {op:#04X}."
            ));
        }
        thread::sleep(Duration::from_millis(60));
    }
}

fn clock_packet(t: SYSTEMTIME) -> Result<Report, String> {
    let year = t
        .wYear
        .checked_sub(2000)
        .filter(|y| *y < 100)
        .ok_or("La fecha del PC debe estar entre 2000 y 2099.")?;
    let mut body = [0; 65];
    body[1..12].copy_from_slice(&[
        0,
        1,
        0x5A,
        year as u8,
        t.wMonth as u8,
        t.wDay as u8,
        t.wHour as u8,
        t.wMinute as u8,
        t.wSecond as u8,
        0,
        t.wDayOfWeek as u8,
    ]);
    body[63..].copy_from_slice(&[0xAA, 0x55]);
    Ok(body)
}

pub fn sync_clock() -> Result<(), String> {
    let api = HidApi::new().map_err(|e| e.to_string())?;
    let control = open_control(&api)?;
    let _session = keyboard::Session::acquire()?;
    send_command(&control, &keyboard::header(0x18, 0))?;
    send_command(&control, &keyboard::header(0x28, 1))?;
    let mut local = SYSTEMTIME::default();
    unsafe {
        GetLocalTime(&mut local);
    }
    keyboard::feature(&control, &clock_packet(local)?, false)?;
    send_command(&control, &keyboard::header(0x02, 0))
}

fn encode(media: &Media) -> Vec<u8> {
    let mut bytes = vec![0xFF; BLOCK * media.blocks()];
    bytes[0] = media.frame_count() as u8;
    for (index, frame) in media.0.iter().enumerate() {
        bytes[1 + index] = frame.ticks;
        let offset = HEADER + index * FRAME_BYTES;
        let pixels = &mut bytes[offset..offset + FRAME_BYTES];
        for (word, &Rgb([r, g, b])) in pixels.chunks_exact_mut(2).zip(frame.pixels.pixels()) {
            let packed =
                (u16::from(r & 0xF8) << 8) | (u16::from(g & 0xFC) << 3) | (u16::from(b) >> 3);
            word.copy_from_slice(&packed.to_le_bytes());
        }
    }
    bytes
}

fn announce(blocks: u16) -> Report {
    let [low, high] = blocks.to_le_bytes();
    let mut report = keyboard::header(0x72, low);
    report[3] = 3;
    report[10] = high;
    report
}

pub fn send_media(media: &Media, mut progress: impl FnMut(usize, usize)) -> Result<(), String> {
    if !(1..=MAX_FRAMES).contains(&media.frame_count())
        || media
            .0
            .iter()
            .any(|frame| frame.pixels.dimensions() != (SIZE, SIZE))
    {
        return Err("Cada animación debe tener de 1 a 140 cuadros de 128 × 128.".into());
    }
    let payload = encode(media);
    let total = media.blocks();
    let api = HidApi::new().map_err(|e| e.to_string())?;
    let control = open_control(&api)?;
    let display = collection(&api, 0xFF68, 0x61)?
        .open_device(&api)
        .map_err(|e| e.to_string())?;
    let _session = keyboard::Session::acquire()?;
    send_command(&control, &keyboard::header(0x18, 0))?;
    send_command(&control, &announce(total as u16))?;
    progress(0, total);

    // Once the firmware accepts the announce, finish the entire transfer before committing.
    let mut report = [0; BLOCK + 1];
    for (index, bytes) in payload.chunks_exact(BLOCK).enumerate() {
        report[1..].copy_from_slice(bytes);
        match display.write(&report) {
            // windows-native reports zero when WriteFile completes synchronously.
            Ok(n) if n == 0 || n == report.len() => {}
            result => return Err(format!(
                "La transferencia se interrumpió en el bloque {} ({result:?}). Si el teclado queda cargando, desconéctalo y vuelve a conectarlo por USB.",
                index + 1
            )),
        }
        progress(index + 1, total);
        thread::sleep(Duration::from_millis(155));
    }
    send_command(&control, &keyboard::header(0x02, 0))
}

pub fn load_media(path: &Path) -> Result<Media, String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take((MAX_FILE + 1) as u64).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_FILE {
        return Err("La imagen supera el límite de 12 MB.".into());
    }
    let mut reader = ImageReader::new(Cursor::new(bytes.as_slice()))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(80 * 1024 * 1024);
    if reader.format() == Some(ImageFormat::Gif) {
        limits.max_image_width = Some(2048);
        limits.max_image_height = Some(2048);
        return decode_gif(&bytes, limits);
    }
    reader.limits(limits);
    let input = reader
        .decode()
        .map_err(|e| format!("No se pudo abrir la imagen. {e}"))?
        .into_rgba8();
    Ok(Media::still(fit(input)))
}

fn delay_ticks(delay: image::Delay) -> u8 {
    let (numerator, denominator) = delay.numer_denom_ms();
    if numerator == 0 {
        return 50;
    }
    let denominator = u64::from(denominator);
    ((u64::from(numerator) + denominator) / (2 * denominator)).clamp(15, 250) as u8
}

fn decode_gif(bytes: &[u8], limits: image::Limits) -> Result<Media, String> {
    let mut decoder = image::codecs::gif::GifDecoder::new(Cursor::new(bytes))
        .map_err(|e| format!("No se pudo abrir el GIF. {e}"))?;
    decoder
        .set_limits(limits)
        .map_err(|e| format!("GIF fuera de los límites. {e}"))?;
    let mut frames = Vec::new();
    for frame in decoder.into_frames() {
        if frames.len() == MAX_FRAMES {
            return Err(format!(
                "El GIF supera el límite del teclado de {MAX_FRAMES} cuadros."
            ));
        }
        let frame = frame.map_err(|e| format!("Cuadro GIF inválido. {e}"))?;
        let ticks = delay_ticks(frame.delay());
        frames.push(Frame {
            pixels: fit(frame.into_buffer()),
            ticks,
        });
    }
    if frames.is_empty() {
        return Err("El GIF no contiene cuadros.".into());
    }
    Ok(Media(frames))
}

fn fit(input: image::RgbaImage) -> RgbImage {
    let input = image::DynamicImage::ImageRgba8(input)
        .thumbnail(SIZE, SIZE)
        .into_rgba8();
    let mut out = RgbImage::from_pixel(SIZE, SIZE, Rgb([12, 14, 22]));
    let x0 = (SIZE - input.width()) / 2;
    let y0 = (SIZE - input.height()) / 2;
    for (x, y, pixel) in input.enumerate_pixels() {
        let background = out.get_pixel_mut(x + x0, y + y0);
        let alpha = u16::from(pixel[3]);
        for c in 0..3 {
            background[c] =
                ((u16::from(pixel[c]) * alpha + u16::from(background[c]) * (255 - alpha) + 127)
                    / 255) as u8;
        }
    }
    out
}

fn cpu_times() -> Result<[u64; 3], String> {
    let (mut idle, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok([idle, kernel, user]
        .map(|t| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)))
}

fn cpu_load(before: [u64; 3], after: [u64; 3]) -> Option<u8> {
    let idle = after[0].checked_sub(before[0])?;
    let total = after[1]
        .checked_sub(before[1])?
        .checked_add(after[2].checked_sub(before[2])?)?;
    (total > 0).then(|| (100.0 * (total.saturating_sub(idle) as f64 / total as f64)).round() as u8)
}

pub fn capture_cpu() -> Result<(u8, RgbImage), String> {
    let start = cpu_times()?;
    thread::sleep(Duration::from_millis(450));
    let percent = cpu_load(start, cpu_times()?).ok_or("No se pudo medir la actividad de CPU.")?;
    let mut now = SYSTEMTIME::default();
    unsafe {
        GetLocalTime(&mut now);
    }
    Ok((percent, cpu_card(percent, now.wHour, now.wMinute)))
}

fn rect(img: &mut RgbImage, x: u32, y: u32, width: u32, height: u32, color: [u8; 3]) {
    for yy in y..(y + height).min(SIZE) {
        for xx in x..(x + width).min(SIZE) {
            img.put_pixel(xx, yy, Rgb(color));
        }
    }
}

fn text(img: &mut RgbImage, x: u32, y: u32, content: &str, scale: u32, color: [u8; 3]) {
    for (col, ch) in content.bytes().enumerate() {
        let bits = match ch {
            b'0' => [14, 17, 19, 21, 25, 17, 14],
            b'1' => [4, 12, 4, 4, 4, 4, 14],
            b'2' => [14, 17, 1, 2, 4, 8, 31],
            b'3' => [30, 1, 1, 14, 1, 1, 30],
            b'4' => [2, 6, 10, 18, 31, 2, 2],
            b'5' => [31, 16, 16, 30, 1, 1, 30],
            b'6' => [14, 16, 16, 30, 17, 17, 14],
            b'7' => [31, 1, 2, 4, 8, 8, 8],
            b'8' => [14, 17, 17, 14, 17, 17, 14],
            b'9' => [14, 17, 17, 15, 1, 1, 14],
            b'%' => [17, 2, 4, 8, 17, 0, 0],
            b':' => [0, 4, 4, 0, 4, 4, 0],
            b'C' => [14, 17, 16, 16, 16, 17, 14],
            b'P' => [30, 17, 17, 30, 16, 16, 16],
            b'U' => [17, 17, 17, 17, 17, 17, 14],
            b'M' => [17, 27, 21, 21, 17, 17, 17],
            b'E' => [31, 16, 16, 30, 16, 16, 31],
            b'S' => [15, 16, 16, 14, 1, 1, 30],
            b'T' => [31, 4, 4, 4, 4, 4, 4],
            b'R' => [30, 17, 17, 30, 20, 18, 17],
            b'A' => [14, 17, 17, 31, 17, 17, 17],
            _ => [0; 7],
        };
        for (row, mask) in bits.into_iter().enumerate() {
            for bit in 0..5 {
                if mask & (1 << (4 - bit)) != 0 {
                    rect(
                        img,
                        x + (col as u32 * 6 + bit) * scale,
                        y + row as u32 * scale,
                        scale,
                        scale,
                        color,
                    );
                }
            }
        }
    }
}

fn cpu_card(percent: u8, hour: u16, minute: u16) -> RgbImage {
    let mut img = RgbImage::from_pixel(SIZE, SIZE, Rgb([12, 14, 24]));
    let accent = [122, 228, 224];
    rect(&mut img, 10, 10, 3, 17, accent);
    text(&mut img, 19, 11, "CPU", 2, accent);
    text(&mut img, 10, 38, &format!("{percent}%"), 4, [242, 246, 255]);
    rect(&mut img, 10, 81, 108, 6, [38, 50, 72]);
    rect(&mut img, 10, 81, 108 * u32::from(percent) / 100, 6, accent);
    rect(&mut img, 10, 99, 108, 1, [46, 57, 79]);
    text(&mut img, 10, 109, "MUESTRA", 1, [179, 192, 217]);
    text(
        &mut img,
        89,
        109,
        &format!("{hour:02}:{minute:02}"),
        1,
        [225, 232, 249],
    );
    img
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tft_packets_keep_the_windows_report_id_separate() {
        let mut img = RgbImage::from_pixel(SIZE, SIZE, Rgb([0, 0, 0]));
        img.put_pixel(0, 0, Rgb([255, 0, 0]));
        img.put_pixel(1, 0, Rgb([0, 255, 0]));
        img.put_pixel(2, 0, Rgb([0, 0, 255]));
        let bytes = encode(&Media::still(img));
        assert_eq!(bytes.len(), BLOCK * 9);
        assert_eq!(&bytes[..4], &[1, 100, 255, 255]);
        assert_eq!(&bytes[HEADER..HEADER + 6], &[0, 248, 224, 7, 31, 0]);
        assert_eq!(bytes[HEADER + SIZE as usize * SIZE as usize * 2], 255);
        let t = SYSTEMTIME {
            wYear: 2026,
            wMonth: 12,
            wDay: 20,
            wHour: 17,
            wMinute: 40,
            wSecond: 8,
            ..Default::default()
        };
        let packet = clock_packet(t).unwrap();
        assert_eq!(&packet[..12], &[0, 0, 1, 0x5A, 26, 12, 20, 17, 40, 8, 0, 0]);
        assert_eq!(&packet[63..], &[0xAA, 0x55]);
    }

    #[test]
    fn cpu_load_accounts_for_idle_in_kernel_time() {
        assert_eq!(cpu_load([100, 200, 50], [170, 290, 60]), Some(30));
        assert_eq!(cpu_load([100, 200, 50], [100, 200, 50]), None);
        assert_eq!(cpu_card(100, 17, 45).dimensions(), (SIZE, SIZE));
    }

    #[test]
    fn gif_preserves_both_frames_and_their_delays() {
        let mut gif = Vec::new();
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut gif);
            for (color, delay) in [([255, 0, 0, 255], 40), ([0, 0, 255, 255], 300)] {
                let pixels = image::RgbaImage::from_pixel(SIZE, SIZE, image::Rgba(color));
                encoder
                    .encode_frame(image::Frame::from_parts(
                        pixels,
                        0,
                        0,
                        image::Delay::from_numer_denom_ms(delay, 1),
                    ))
                    .unwrap();
            }
        }
        let media = decode_gif(&gif, image::Limits::default()).unwrap();
        assert_eq!(media.frame_count(), 2);
        assert_eq!(media.preview(Duration::from_millis(45)).0, 1);
        assert_eq!(media.preview(Duration::from_millis(340)).0, 0);
        let bytes = encode(&media);
        assert_eq!(bytes.len(), 17 * BLOCK);
        assert_eq!(&bytes[..3], &[2, 20, 150]);
        assert_eq!(&bytes[HEADER..HEADER + 2], &[0, 248]);
        assert_eq!(
            &bytes[HEADER + FRAME_BYTES..HEADER + FRAME_BYTES + 2],
            &[31, 0]
        );
        assert_eq!(&announce(481)[9..11], &[0xE1, 0x01]);
    }
}
