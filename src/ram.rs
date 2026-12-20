//! RAM XPG Spectrix (chips ENE) por el SMBus de AMD, via el driver PawnIO y su modulo firmado
//! SmbusPIIX4.bin (PawnIO.Modules 0.2.12, LGPL-2.1, sin modificar; ver assets/).
//! Operaciones copiadas de OpenRGB: Controllers/ENESMBusController/ENESMBusControllerDetect.cpp.
//!
//! Toda transaccion (lectura o escritura) pasa por `check_addr`, que rechaza cualquier direccion
//! fuera de 0x70..=0x77 (chips ENE de la RAM). La SPD (0x50..=0x57), su proteccion de escritura
//! (0x30..=0x37) y el resto del bus quedan inalcanzables.
//! Fase 2a (`detect`): reasigna direcciones desde 0x77 y lee nombre + tabla. No toca colores.

use std::ffi::c_void;
use std::ops::RangeInclusive;

pub const ENE_ADDRS: RangeInclusive<u8> = 0x70..=0x77;
const MODULE: &[u8] = include_bytes!("../assets/SmbusPIIX4.bin");
const DLL: &str = r"C:\Program Files\PawnIO\PawnIOLib.dll";
const MUTEX: &[u8] = b"Global\\Access_SMBUS.HTP.Method\0"; // el que comparten OpenRGB, HWiNFO, etc.
const READ: u64 = 1;
const WRITE: u64 = 0;
const PROTO_BYTE: u64 = 1;
const PROTO_BYTE_DATA: u64 = 2;
const PROTO_WORD_DATA: u64 = 3;
const PROTO_BLOCK_DATA: u64 = 5;

const ENE_DEFAULT: u8 = 0x77; // direccion de fabrica, compartida por todos los modulos
const REMAP_LAST: u8 = 0x76; // nunca se asigna 0x77 como direccion propia
const REG_DEVICE_NAME: u16 = 0x1000;
const REG_MICRON_CHECK: u16 = 0x1030;
const REG_CONFIG_TABLE: u16 = 0x1C00;
const REG_SLOT_INDEX: u16 = 0x80F8;
const REG_I2C_ADDRESS: u16 = 0x80F9;
const REG_DIRECT: u16 = 0x8020;
const REG_MODE: u16 = 0x8021;
const REG_SPEED: u16 = 0x8022;
const REG_DIRECTION: u16 = 0x8023;
const REG_APPLY: u16 = 0x80A0;
const REG_COLORS_EFFECT_V2: u16 = 0x8160;
const APPLY: u8 = 0x01;
const SAVE: u8 = 0xAA;
pub const MODE_STATIC: u8 = 1;
pub const MODE_RAINBOW: u8 = 5;
const VERIFIED_VERSION: &str = "AUDA0-E6K5-0101"; // leida en este equipo con --detect --ram

/// Versiones ENE que OpenRGB reconoce (ENESMBusController.cpp).
const KNOWN_VERSIONS: &[&str] = &[
    "LED-0116",
    "DIMM_LED-0102",
    "DIMM_LED-0103",
    "AUDA0-E6K5-0101",
    "AUMA0-E6K5-0106",
    "AUMA0-E6K5-0105",
    "AUMA0-E6K5-0104",
    "AUMA0-E8K4-0101",
    "AUMA0-E6K5-0107",
    "AUMA0-E6K5-1110",
    "AUMA0-E6K5-1111",
    "AUMA0-E6K5-1107",
    "AUMA0-E6K5-0008",
    "AUMA0-E6K5-1113",
    "AUMA0-E6K5-1114",
];

type Handle = *mut c_void;
type OpenFn = unsafe extern "system" fn(*mut Handle) -> i32;
type LoadFn = unsafe extern "system" fn(Handle, *const u8, usize) -> i32;
type ExecFn = unsafe extern "system" fn(
    Handle,
    *const u8,
    *const u64,
    usize,
    *mut u64,
    usize,
    *mut usize,
) -> i32;
type CloseFn = unsafe extern "system" fn(Handle) -> i32;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> Handle;
    fn FreeLibrary(module: Handle) -> i32;
    fn GetProcAddress(module: Handle, name: *const u8) -> *const c_void;
    fn CreateMutexA(attr: *const c_void, initial: i32, name: *const u8) -> Handle;
    fn WaitForSingleObject(h: Handle, ms: u32) -> u32;
    fn ReleaseMutex(h: Handle) -> i32;
    fn CloseHandle(h: Handle) -> i32;
}

/// Unica puerta de seguridad: ninguna transaccion sale fuera de los chips ENE de la RAM.
fn check_addr(addr: u8) -> Result<(), String> {
    if ENE_ADDRS.contains(&addr) {
        Ok(())
    } else {
        Err(format!(
            "BLOQUEADO: direccion SMBus {addr:#04X} fuera de 0x70..=0x77"
        ))
    }
}

struct Library(Handle);

impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            FreeLibrary(self.0);
        }
    }
}

struct Bus {
    _library: Library,
    pawn: Handle,
    mutex: Handle,
    exec: ExecFn,
    close: CloseFn,
}

impl Bus {
    fn open() -> Result<Bus, String> {
        unsafe {
            let wide: Vec<u16> = DLL.encode_utf16().chain([0]).collect();
            let lib = LoadLibraryW(wide.as_ptr());
            if lib.is_null() {
                return Err(format!("no se pudo cargar {DLL}; ¿esta instalado PawnIO?"));
            }
            let library = Library(lib);
            let sym = |n: &[u8]| {
                let p = GetProcAddress(lib, n.as_ptr());
                if p.is_null() {
                    Err(format!("PawnIOLib sin {:?}", n))
                } else {
                    Ok(p)
                }
            };
            let open: OpenFn = std::mem::transmute(sym(b"pawnio_open\0")?);
            let load: LoadFn = std::mem::transmute(sym(b"pawnio_load\0")?);
            let exec: ExecFn = std::mem::transmute(sym(b"pawnio_execute\0")?);
            let close: CloseFn = std::mem::transmute(sym(b"pawnio_close\0")?);

            let mut pawn: Handle = std::ptr::null_mut();
            let hr = open(&mut pawn);
            if hr != 0 {
                return Err(format!(
                    "pawnio_open fallo ({:#010X}); ejecuta aura como administrador",
                    hr as u32
                ));
            }
            let hr = load(pawn, MODULE.as_ptr(), MODULE.len());
            if hr != 0 {
                close(pawn);
                return Err(format!(
                    "PawnIO rechazo SmbusPIIX4.bin ({:#010X})",
                    hr as u32
                ));
            }
            let mutex = CreateMutexA(std::ptr::null(), 0, MUTEX.as_ptr());
            if mutex.is_null() {
                close(pawn);
                return Err("no se pudo crear el mutex global del SMBus".into());
            }
            Ok(Bus {
                _library: library,
                pawn,
                mutex,
                exec,
                close,
            })
        }
    }

    /// Ejecuta un ioctl del modulo con el mutex global del SMBus tomado.
    fn ioctl(&self, name: &[u8], input: &[u64], out: &mut [u64]) -> Result<i32, String> {
        unsafe {
            let w = WaitForSingleObject(self.mutex, 5000);
            if w != 0 && w != 0x80 {
                return Err("el SMBus esta ocupado por otro programa (mutex)".into());
            }
            let mut ret = 0usize;
            let hr = (self.exec)(
                self.pawn,
                name.as_ptr(),
                input.as_ptr(),
                input.len(),
                out.as_mut_ptr(),
                out.len(),
                &mut ret,
            );
            ReleaseMutex(self.mutex);
            Ok(hr)
        }
    }

    /// Puerto PIIX4 actual, sin cambiarlo (-1 = "no cambiar", segun SmbusPIIX4.p).
    fn current_port(&self) -> Result<u64, String> {
        let mut out = [0u64; 1];
        match self.ioctl(b"ioctl_piix4_port_sel\0", &[-1i64 as u64], &mut out)? {
            0 => Ok(out[0]),
            hr => Err(format!(
                "no se pudo consultar el puerto ({:#010X})",
                hr as u32
            )),
        }
    }

    /// Unica funcion que toca el bus. Devuelve None si el chip no responde (NACK).
    fn xfer(
        &self,
        addr: u8,
        rw: u64,
        cmd: u8,
        proto: u64,
        data: u64,
    ) -> Result<Option<u8>, String> {
        check_addr(addr)?;
        let mut out = [0u64; 1];
        let input = [addr as u64, rw, cmd as u64, proto, data];
        let len = if rw == WRITE { 5 } else { 4 };
        let hr = self.ioctl(b"ioctl_smbus_xfer\0", &input[..len], &mut out)?;
        Ok((hr == 0).then_some(out[0] as u8))
    }

    fn read(&self, addr: u8, cmd: u8, proto: u64) -> Result<Option<u8>, String> {
        self.xfer(addr, READ, cmd, proto, 0)
    }

    /// Una escritura sin respuesta es un error: no seguimos a ciegas.
    fn write(&self, addr: u8, cmd: u8, proto: u64, data: u16) -> Result<(), String> {
        match self.xfer(addr, WRITE, cmd, proto, data as u64)? {
            Some(_) => Ok(()),
            None => Err(format!(
                "escritura sin respuesta en {addr:#04X} (cmd {cmd:#04X}); me detengo"
            )),
        }
    }

    /// ENERegisterRead de OpenRGB: puntero de 16 bits (bytes invertidos) en cmd 0x00, valor en 0x81.
    fn ene_read(&self, addr: u8, reg: u16) -> Result<u8, String> {
        self.write(addr, 0x00, PROTO_WORD_DATA, reg.swap_bytes())?;
        self.read(addr, 0x81, PROTO_BYTE_DATA)?
            .ok_or(format!("{addr:#04X} no devolvio el registro {reg:#06X}"))
    }

    /// ENERegisterWrite de OpenRGB: puntero en cmd 0x00, valor en cmd 0x01.
    fn ene_write(&self, addr: u8, reg: u16, val: u8) -> Result<(), String> {
        self.write(addr, 0x00, PROTO_WORD_DATA, reg.swap_bytes())?;
        self.write(addr, 0x01, PROTO_BYTE_DATA, val as u16)
    }

    fn present(&self, addr: u8) -> Result<bool, String> {
        Ok(self.read(addr, 0, PROTO_BYTE)?.is_some()
            || self.read(addr, 0, PROTO_BYTE_DATA)?.is_some())
    }

    /// Firma ENE (solo lecturas): registros 0xA0..=0xAF devuelven 0x00..=0x0F.
    fn signature(&self, addr: u8) -> Result<Vec<Option<u8>>, String> {
        (0xA0..=0xAFu8)
            .map(|r| self.read(addr, r, PROTO_BYTE_DATA))
            .collect()
    }
}

fn is_ene(sig: &[Option<u8>]) -> bool {
    sig.iter().enumerate().all(|(i, v)| *v == Some(i as u8))
}

fn ascii(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    b[..end]
        .iter()
        .map(|&c| {
            if (0x20..0x7F).contains(&c) {
                c as char
            } else {
                '.'
            }
        })
        .collect()
}

impl Drop for Bus {
    fn drop(&mut self) {
        unsafe {
            (self.close)(self.pawn);
            CloseHandle(self.mutex);
        }
    }
}

/// Solo lectura: que direcciones ENE responden y si pasan la prueba de firma de OpenRGB
/// (registros 0xA0..=0xAF devuelven 0x00..=0x0F).
fn open_port0() -> Result<Bus, String> {
    let bus = Bus::open()?;
    let port = bus.current_port()?;
    println!("SMBus PIIX4: puerto actual {port}");
    if port != 0 {
        return Err("la RAM se espera en el puerto 0; no cambio de puerto, me detengo".into());
    }
    Ok(bus)
}

/// Reasignacion como DetectENESMBusDRAMControllers de OpenRGB, pero solo hacia 0x70..=0x76.
/// Si 0x77 ya no responde (reasignados desde el ultimo encendido), no escribe nada.
fn remap(bus: &Bus) -> Result<(), String> {
    if bus.present(ENE_DEFAULT)? && !is_ene(&bus.signature(ENE_DEFAULT)?) {
        return Err("en 0x77 responde algo que no es un chip ENE; me detengo".into());
    }
    let mut next = 0x70u8;
    for slot in 0..8u8 {
        if !bus.present(ENE_DEFAULT)? {
            break; // todos los modulos tienen ya direccion propia
        }
        while next <= REMAP_LAST && bus.present(next)? {
            next += 1;
        }
        if next > REMAP_LAST {
            println!("sin direcciones libres en 0x70..=0x76; dejo de reasignar");
            break;
        }
        bus.ene_write(ENE_DEFAULT, REG_SLOT_INDEX, slot)?;
        bus.ene_write(ENE_DEFAULT, REG_I2C_ADDRESS, next << 1)?;
        println!("ranura {slot} -> {next:#04X}");
        next += 1;
    }
    Ok(())
}

struct Module {
    addr: u8,
    version: String,
    table: Vec<u8>,
}

fn animation_block(addr: u8, colors: &[u8]) -> [u64; 9] {
    let mut packed = [0u8; 40];
    packed[0] = colors.len() as u8;
    packed[1..1 + colors.len()].copy_from_slice(colors);
    let mut input = [addr as u64, WRITE, 0x03, PROTO_BLOCK_DATA, 0, 0, 0, 0, 0];
    for (cell, bytes) in input[4..].iter_mut().zip(packed.chunks_exact(8)) {
        *cell = u64::from_le_bytes(bytes.try_into().unwrap());
    }
    input
}

fn write_animation_block(bus: &Bus, addr: u8, colors: &[u8]) -> Result<(), String> {
    check_addr(addr)?;
    if colors.is_empty() || colors.len() > 30 {
        return Err("Longitud de color inválida".into());
    }
    bus.write(
        addr,
        0x00,
        PROTO_WORD_DATA,
        REG_COLORS_EFFECT_V2.swap_bytes(),
    )?;
    let hr = bus.ioctl(
        b"ioctl_smbus_xfer\0",
        &animation_block(addr, colors),
        &mut [0; 5],
    )?;
    if hr != 0 {
        return Err(format!(
            "Escritura SMBus en bloque falló ({:#010X})",
            hr as u32
        ));
    }
    Ok(())
}

/// Chips ENE en sus direcciones propias (firma por lecturas, omitiendo Micron como OpenRGB).
fn modules(bus: &Bus) -> Result<Vec<Module>, String> {
    let mut out = Vec::new();
    for addr in 0x70..=REMAP_LAST {
        if !bus.present(addr)? || !is_ene(&bus.signature(addr)?) {
            continue;
        }
        let read = |reg: u16, n: u16| {
            (0..n)
                .map(|i| bus.ene_read(addr, reg + i))
                .collect::<Result<Vec<u8>, _>>()
        };
        if ascii(&read(REG_MICRON_CHECK, 16)?) == "Micron" {
            println!("{addr:#04X}: chip Micron, OpenRGB lo omite; lo omito");
            continue;
        }
        let version = ascii(&read(REG_DEVICE_NAME, 15)?);
        out.push(Module {
            addr,
            version,
            table: read(REG_CONFIG_TABLE, 64)?,
        });
    }
    Ok(out)
}

/// Bytes para el registro de color de efecto: el ENE espera R, B, G por LED.
fn effect_colors(rgb: [u8; 3], leds: usize) -> Vec<u8> {
    [rgb[0], rgb[2], rgb[1]].repeat(leds)
}

/// Fase 2b. Como DeviceUpdateMode + DeviceUpdateLEDs (+ SaveMode) de OpenRGB, solo para la
/// version verificada en este equipo (AUDA0-E6K5-0101: colores de efecto v2 en 0x8160).
pub fn set(mode: u8, rgb: [u8; 3], save: bool) -> Result<(), String> {
    apply(mode, rgb, save, false)
}

pub fn restore(mode: u8, rgb: [u8; 3]) -> Result<(), String> {
    apply(mode, rgb, false, true)
}

fn matches(bus: &Bus, m: &Module, mode: u8, rgb: [u8; 3]) -> Result<bool, String> {
    if bus.ene_read(m.addr, REG_DIRECT)? != 0 || bus.ene_read(m.addr, REG_MODE)? != mode {
        return Ok(false);
    }
    if mode == MODE_STATIC {
        for (i, byte) in effect_colors(rgb, m.table[2] as usize)
            .into_iter()
            .enumerate()
        {
            if bus.ene_read(m.addr, REG_COLORS_EFFECT_V2 + i as u16)? != byte {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn apply(mode: u8, rgb: [u8; 3], save: bool, boot: bool) -> Result<(), String> {
    let bus = open_port0()?;
    remap(&bus)?;
    let mods = verified_modules(&bus, boot)?;
    for m in &mods {
        let a = m.addr;
        init_mode(&bus, a, mode)?;
        if mode == MODE_STATIC {
            for (i, b) in effect_colors(rgb, m.table[0x02] as usize)
                .into_iter()
                .enumerate()
            {
                bus.ene_write(a, REG_COLORS_EFFECT_V2 + i as u16, b)?;
            }
            bus.ene_write(a, REG_APPLY, APPLY)?;
        }
        if save {
            bus.ene_write(a, REG_APPLY, SAVE)?;
        }
    }
    if boot {
        std::thread::sleep(std::time::Duration::from_millis(350));
        for m in &mods {
            if !matches(&bus, m, mode, rgb)? {
                return Err(format!(
                    "{:#04X}: el modo o color leido no coincide",
                    m.addr
                ));
            }
        }
    }
    println!(
        "RAM: {} modulos {}",
        mods.len(),
        if save { "(guardado)" } else { "(sin guardar)" }
    );
    Ok(())
}

fn verified_modules(bus: &Bus, exact: bool) -> Result<Vec<Module>, String> {
    let mods = modules(bus)?;
    if mods.is_empty() {
        return Err("no se encontro ningun modulo ENE".into());
    }
    for m in &mods {
        if m.version != VERIFIED_VERSION {
            return Err(format!(
                "{:#04X}: version \"{}\" no verificada; no escribo",
                m.addr, m.version
            ));
        }
        let leds = m.table[0x02] as usize;
        if !(1..=10).contains(&leds) {
            return Err(format!(
                "{:#04X}: {leds} LEDs fuera de rango (1..=10); no escribo",
                m.addr
            ));
        }
    }
    if exact && (mods.len() != 2 || bus.present(ENE_DEFAULT)?) {
        return Err(format!(
            "deteccion incompleta: {} de 2 XPG asignadas",
            mods.len()
        ));
    }
    Ok(mods)
}

fn init_mode(bus: &Bus, addr: u8, mode: u8) -> Result<(), String> {
    bus.ene_write(addr, REG_MODE, mode)?;
    bus.ene_write(addr, REG_SPEED, 0)?;
    bus.ene_write(addr, REG_DIRECTION, 0)?;
    bus.ene_write(addr, REG_APPLY, APPLY)?;
    bus.ene_write(addr, REG_DIRECT, 0)?;
    bus.ene_write(addr, REG_APPLY, APPLY)
}

pub struct Stream {
    bus: Bus,
    modules: Vec<Module>,
    previous: [Option<[u8; 30]>; 2],
    blocks: [bool; 2],
}

struct BusLock(Handle);

impl Drop for BusLock {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0);
        }
    }
}

impl Stream {
    pub fn open() -> Result<Self, String> {
        let bus = open_port0()?;
        remap(&bus)?;
        let modules = verified_modules(&bus, true)?;
        for module in &modules {
            init_mode(&bus, module.addr, MODE_STATIC)?;
        }
        Ok(Self {
            bus,
            modules,
            previous: [None; 2],
            blocks: [true; 2],
        })
    }

    pub fn paint(
        &mut self,
        sample: impl Fn(usize, usize) -> [u8; 3],
        verify: bool,
    ) -> Result<(), String> {
        let frames: [[u8; 30]; 2] = std::array::from_fn(|slot| {
            let mut bytes = [0; 30];
            let leds = usize::from(self.modules[slot].table[2]);
            for (index, chunk) in bytes[..leds * 3].chunks_exact_mut(3).enumerate() {
                let [r, g, b] = sample(index, leds);
                chunk.copy_from_slice(&[r, b, g]);
            }
            bytes
        });
        let dirty =
            std::array::from_fn::<_, 2, _>(|slot| self.previous[slot] != Some(frames[slot]));
        if !verify && !dirty.contains(&true) {
            return Ok(());
        }
        if !matches!(
            unsafe { WaitForSingleObject(self.bus.mutex, 100) },
            0 | 0x80
        ) {
            return Err("SMBus ocupado".into());
        }
        let _lock = BusLock(self.bus.mutex);
        if self.bus.current_port()? != 0 {
            return Err("El puerto SMBus cambió".into());
        }
        for (slot, m) in self.modules.iter().enumerate() {
            if !dirty[slot] {
                continue;
            }
            let bytes = &frames[slot][..usize::from(m.table[2]) * 3];
            if self.blocks[slot] && write_animation_block(&self.bus, m.addr, bytes).is_err() {
                self.blocks[slot] = false;
            }
            if !self.blocks[slot] {
                write_changed_bytes(&self.bus, m.addr, bytes, self.previous[slot].as_ref())?;
            }
        }
        for (slot, module) in self.modules.iter().enumerate() {
            if dirty[slot] {
                self.bus.ene_write(module.addr, REG_APPLY, APPLY)?;
            }
            if verify {
                let bytes = &frames[slot][..usize::from(module.table[2]) * 3];
                if !check_frame(&self.bus, module.addr, bytes)? {
                    self.blocks[slot] = false;
                    write_changed_bytes(&self.bus, module.addr, bytes, None)?;
                    self.bus.ene_write(module.addr, REG_APPLY, APPLY)?;
                    if !check_frame(&self.bus, module.addr, bytes)? {
                        return Err(format!("{:#04X}: el color leído no coincide", module.addr));
                    }
                }
            }
            self.previous[slot] = Some(frames[slot]);
        }
        Ok(())
    }

    pub fn uses_blocks(&self) -> bool {
        self.blocks.iter().all(|&block| block)
    }
}

fn check_frame(bus: &Bus, addr: u8, bytes: &[u8]) -> Result<bool, String> {
    for (i, &byte) in bytes.iter().enumerate() {
        if bus.ene_read(addr, REG_COLORS_EFFECT_V2 + i as u16)? != byte {
            return Ok(false);
        }
    }
    Ok(true)
}

fn write_changed_bytes(
    bus: &Bus,
    addr: u8,
    bytes: &[u8],
    previous: Option<&[u8; 30]>,
) -> Result<(), String> {
    for (i, &byte) in bytes.iter().enumerate() {
        if !previous.is_some_and(|old| old[i] == byte) {
            bus.ene_write(addr, REG_COLORS_EFFECT_V2 + i as u16, byte)?;
        }
    }
    Ok(())
}

/// Fase 2a: reasigna y muestra nombre y tabla de cada chip. No escribe modo ni color.
pub fn detect() -> Result<(), String> {
    let bus = open_port0()?;
    remap(&bus)?;
    let mods = modules(&bus)?;
    for Module {
        addr,
        version,
        table,
    } in &mods
    {
        println!(
            "\n{addr:#04X}: version \"{version}\" ({})",
            if KNOWN_VERSIONS.contains(&version.as_str()) {
                "conocida por OpenRGB"
            } else {
                "DESCONOCIDA"
            }
        );
        for (i, row) in table.chunks(16).enumerate() {
            println!("  tabla {:02X}: {}", i * 16, crate::hex(row));
        }
        println!(
            "  LEDs: [0x02] = {}   [0x03] = {}",
            table[0x02], table[0x03]
        );
    }
    if mods.is_empty() {
        println!("\nAVISO: ningun chip ENE respondio en su nueva direccion");
    }
    Ok(())
}

pub fn info() -> Result<(), String> {
    let bus = open_port0()?;
    let mut found = 0;
    for addr in ENE_ADDRS {
        if !bus.present(addr)? {
            println!("  {addr:#04X}: sin respuesta");
            continue;
        }
        let sig = bus.signature(addr)?;
        let ene = is_ene(&sig);
        found += ene as u32;
        let shown: Vec<String> = sig
            .iter()
            .map(|v| v.map_or("--".into(), |b| format!("{b:02X}")))
            .collect();
        println!(
            "  {addr:#04X}: responde; registros A0..AF = {}  -> {}",
            shown.join(" "),
            if ene { "chip ENE" } else { "NO es ENE" }
        );
    }
    println!("chips ENE detectados: {found}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animation_block_packs_length_and_color_bytes() {
        let input = animation_block(0x71, &[0x12, 0x34, 0x56]);
        assert_eq!(input[..4], [0x71, WRITE, 0x03, PROTO_BLOCK_DATA]);
        assert_eq!(input[4].to_le_bytes(), [3, 0x12, 0x34, 0x56, 0, 0, 0, 0]);
        assert_eq!(input[5..], [0; 4]);
    }

    #[test]
    fn guard_allows_only_ene() {
        for a in 0x70..=0x77u8 {
            assert!(check_addr(a).is_ok());
        }
        for a in (0x00..0x70u8).chain(0x78..=0xFF) {
            assert!(check_addr(a).is_err(), "{a:#04X} deberia estar bloqueada");
        }
    }

    #[test]
    fn ene_pointer_matches_openrgb() {
        // OpenRGB: ((reg << 8) & 0xFF00) | ((reg >> 8) & 0x00FF)
        for reg in [
            REG_DEVICE_NAME,
            REG_CONFIG_TABLE,
            REG_SLOT_INDEX,
            REG_I2C_ADDRESS,
            0x80A0,
        ] {
            assert_eq!(
                reg.swap_bytes(),
                ((reg << 8) & 0xFF00) | ((reg >> 8) & 0x00FF)
            );
        }
        assert_eq!(REG_SLOT_INDEX.swap_bytes(), 0xF880);
    }

    #[test]
    fn remap_never_reaches_default() {
        assert!(REMAP_LAST < ENE_DEFAULT && ENE_ADDRS.contains(&REMAP_LAST));
        assert!(check_addr(REMAP_LAST << 1).is_err()); // el valor 0xEC se escribe como dato, no como direccion
    }

    #[test]
    fn effect_colors_are_rbg() {
        let c = effect_colors([0x46, 0x91, 0xCF], 8);
        assert_eq!(c.len(), 24);
        assert!(c.chunks(3).all(|x| x == [0x46, 0xCF, 0x91]));
        assert_eq!(REG_COLORS_EFFECT_V2 + 23, 0x8177); // sigue dentro del bloque v2 de 30 bytes
    }

    #[test]
    fn ascii_name() {
        assert_eq!(ascii(b"AUMA0-E6K5-0107\0"), "AUMA0-E6K5-0107");
        assert_eq!(ascii(b"Micron\0\0\0\0\0\0\0\0\0\0"), "Micron");
    }
}
