use crate::{parse_rgb, DEFAULT_RGB};
use std::fmt::Write as _;

pub type Color = [u8; 3];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyPattern {
    pub mode: u8,
    key: &'static str,
    label: &'static str,
    pub color: bool,
}

impl KeyPattern {
    // Modes and color capability recorded in the AK820 vendor effect table.
    const ALL: [Self; 16] = [
        Self::new(2, "pulsacion", "Pulso al pulsar", true),
        Self::new(3, "extincion", "Extinción al pulsar", true),
        Self::new(4, "centelleo", "Centelleo", true),
        Self::new(5, "lluvia", "Lluvia de luces", true),
        Self::new(6, "mosaico", "Mosaico multicolor", false),
        Self::new(8, "espectro", "Ciclo multicolor", false),
        Self::new(9, "expansion", "Expansión desde el centro", true),
        Self::new(10, "barrido", "Barrido vertical", true),
        Self::new(12, "giro", "Onda giratoria", true),
        Self::new(13, "explosion", "Explosión reactiva", true),
        Self::new(14, "lanzamiento", "Lanzamiento reactivo", true),
        Self::new(15, "ondas", "Ondas al pulsar", true),
        Self::new(16, "corriente", "Corriente", true),
        Self::new(17, "latido", "Latido", true),
        Self::new(18, "inclinacion", "Ola inclinada", true),
        Self::new(19, "vaiven", "Vaivén", true),
    ];

    const fn new(mode: u8, key: &'static str, label: &'static str, color: bool) -> Self {
        Self {
            mode,
            key,
            label,
            color,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Fixed,
    Rainbow,
    Sequence,
    Breath,
    Cycle,
    Strobe,
    Stars,
    Star,
    Comet,
    Tide,
    Blend,
    Off,
    Key(KeyPattern),
}

impl Effect {
    pub const VISUAL: [Self; 12] = [
        Self::Fixed,
        Self::Breath,
        Self::Strobe,
        Self::Cycle,
        Self::Rainbow,
        Self::Stars,
        Self::Star,
        Self::Comet,
        Self::Tide,
        Self::Sequence,
        Self::Blend,
        Self::Off,
    ];
    pub fn keyboard() -> impl Iterator<Item = Self> {
        [Self::Fixed, Self::Breath, Self::Rainbow]
            .into_iter()
            .chain(KeyPattern::ALL.into_iter().map(Self::Key))
            .chain([Self::Off])
    }

    pub fn uses_palette(self) -> bool {
        matches!(self, Self::Sequence | Self::Blend)
    }

    pub fn uses_color(self) -> bool {
        matches!(
            self,
            Self::Fixed | Self::Breath | Self::Strobe | Self::Stars | Self::Comet | Self::Tide
        ) || matches!(self, Self::Key(pattern) if pattern.color)
    }
    pub fn keyboard_multicolor(self) -> bool {
        self == Self::Breath || matches!(self, Self::Key(pattern) if pattern.color)
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Fixed => "Color fijo",
            Self::Rainbow => "Arcoíris",
            Self::Sequence => "Secuencia",
            Self::Breath => "Respiración",
            Self::Cycle => "Ciclo de color",
            Self::Strobe => "Destello lento",
            Self::Stars => "Noche estrellada",
            Self::Star => "Estrella multicolor",
            Self::Comet => "Cometa",
            Self::Tide => "Marea",
            Self::Blend => "Fundido de colores",
            Self::Off => "Apagado",
            Self::Key(pattern) => pattern.label,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Fixed => "fijo",
            Self::Rainbow => "arcoiris",
            Self::Sequence => "secuencia",
            Self::Breath => "respiracion",
            Self::Cycle => "ciclo",
            Self::Strobe => "destello",
            Self::Stars => "estrellas",
            Self::Star => "estrella",
            Self::Comet => "cometa",
            Self::Tide => "marea",
            Self::Blend => "fundido",
            Self::Off => "apagado",
            Self::Key(pattern) => pattern.key,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Light {
    pub rgb: Color,
    pub effect: Effect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub board: Color,
    pub ram: Color,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub board: Light,
    pub keyboard: Light,
    pub key_speed: u8,
    pub key_multicolor: bool,
    pub memory: Light,
    pub ram: bool,
    pub save: bool,
    pub sync: bool,
    pub seconds: u8,
    pub steps: Vec<Step>,
}

pub const MAX_STEPS: usize = 6;

pub fn hex([r, g, b]: Color) -> String {
    format!("{r:02X}{g:02X}{b:02X}")
}

impl Default for Config {
    fn default() -> Self {
        let light = Light {
            rgb: DEFAULT_RGB,
            effect: Effect::Fixed,
        };
        Self {
            board: light,
            keyboard: light,
            key_speed: 3,
            key_multicolor: false,
            memory: light,
            ram: true,
            save: true,
            sync: false,
            seconds: 5,
            steps: vec![
                Step {
                    board: DEFAULT_RGB,
                    ram: [150, 48, 255],
                },
                Step {
                    board: [150, 48, 255],
                    ram: DEFAULT_RGB,
                },
            ],
        }
    }
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, String> {
        let invalid = || "perfil incompleto, inválido o no compatible".to_owned();
        let mut lines = text.lines();
        let mut field = |key: &str| {
            lines
                .next()
                .and_then(|line| line.split_once('='))
                .filter(|(k, _)| *k == key)
                .map(|(_, value)| value)
                .ok_or_else(invalid)
        };
        let read_flag = |v| match v {
            "0" => Ok(false),
            "1" => Ok(true),
            _ => Err(invalid()),
        };
        let read_light = |value: &str, allowed: &[Effect]| -> Result<Light, String> {
            let (mode, rgb) = value.split_once(',').ok_or_else(invalid)?;
            let effect = allowed
                .iter()
                .copied()
                .find(|effect| effect.key() == mode)
                .ok_or_else(invalid)?;
            Ok(Light {
                rgb: parse_rgb(rgb).ok_or_else(invalid)?,
                effect,
            })
        };
        let mut c = Config::default();
        if text.starts_with("color=") {
            let rgb = parse_rgb(field("color")?).ok_or_else(invalid)?;
            let effect = match field("modo")? {
                "fijo" => Effect::Fixed,
                "arcoiris" => Effect::Rainbow,
                _ => return Err(invalid()),
            };
            let light = Light { rgb, effect };
            c.board = light;
            c.keyboard = light;
            c.memory = light;
            c.ram = read_flag(field("ram")?)?;
            c.save = read_flag(field("guardar")?)?;
        } else {
            let version = field("version")?;
            if !matches!(version, "2" | "3" | "4") {
                return Err(invalid());
            }
            c.board = read_light(field("placa")?, &Effect::VISUAL)?;
            let keyboard_modes: Vec<_> = Effect::keyboard().collect();
            c.keyboard = read_light(field("teclado")?, &keyboard_modes)?;
            if version == "4" {
                c.key_speed = field("teclado_velocidad")?
                    .parse()
                    .ok()
                    .filter(|speed| *speed <= 5)
                    .ok_or_else(invalid)?;
                c.key_multicolor = read_flag(field("teclado_multicolor")?)?;
            }
            c.memory = read_light(field("memoria")?, &Effect::VISUAL)?;
            c.ram = read_flag(field("ram")?)?;
            c.save = read_flag(field("guardar")?)?;
            if version != "2" {
                c.sync = read_flag(field("sincronizar")?)?;
            }
            c.seconds = field("segundos")?
                .parse()
                .ok()
                .filter(|n| (3..=30).contains(n))
                .ok_or_else(invalid)?;
            c.steps = field("pasos")?
                .split(';')
                .take(MAX_STEPS + 1)
                .map(|step| {
                    let (b, r) = step.split_once(',').ok_or_else(invalid)?;
                    Ok(Step {
                        board: parse_rgb(b).ok_or_else(invalid)?,
                        ram: parse_rgb(r).ok_or_else(invalid)?,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            if !(2..=MAX_STEPS).contains(&c.steps.len()) {
                return Err(invalid());
            }
        }
        if lines.next().is_some() {
            return Err(invalid());
        }
        Ok(c)
    }

    pub fn to_text(&self) -> String {
        let mut out = String::from("version=4\n");
        for (name, light) in [
            ("placa", self.board),
            ("teclado", self.keyboard),
            ("memoria", self.memory),
        ] {
            writeln!(out, "{name}={},{}", light.effect.key(), hex(light.rgb)).unwrap();
            if name == "teclado" {
                writeln!(
                    out,
                    "teclado_velocidad={}\nteclado_multicolor={}",
                    self.key_speed,
                    u8::from(self.key_multicolor)
                )
                .unwrap();
            }
        }
        writeln!(
            out,
            "ram={}\nguardar={}\nsincronizar={}\nsegundos={}",
            u8::from(self.ram),
            u8::from(self.save),
            u8::from(self.sync),
            self.seconds
        )
        .unwrap();
        out.push_str("pasos=");
        for (i, step) in self.steps.iter().enumerate() {
            if i != 0 {
                out.push(';');
            }
            write!(out, "{},{}", hex(step.board), hex(step.ram)).unwrap();
        }
        out.push('\n');
        out
    }

    pub fn memory_light(&self) -> Light {
        if self.sync {
            self.board
        } else {
            self.memory
        }
    }
}

pub fn read(path: &std::path::Path) -> Result<Config, String> {
    use std::io::Read;
    use std::os::windows::fs::OpenOptionsExt;
    // SECURITY_SQOS_PRESENT (anonymous) and FILE_FLAG_OPEN_REPARSE_POINT.
    let mut text = String::new();
    std::fs::OpenOptions::new()
        .read(true)
        .security_qos_flags(0x10000)
        .custom_flags(0x00200000)
        .open(path)
        .and_then(|f| f.take(513).read_to_string(&mut text))
        .map_err(|e| e.to_string())?;
    if text.len() > 512 {
        return Err("perfil demasiado largo".into());
    }
    Config::parse(&text)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keyboard_options_persist_and_old_profiles_keep_factory_speed() {
        let original = Config::default().to_text();
        let old = original
            .replace("version=4", "version=3")
            .replace("teclado_velocidad=3\nteclado_multicolor=0\n", "");
        assert_eq!(Config::parse(&old).unwrap(), Config::default());
        let text = original
            .replace("teclado=fijo", "teclado=ondas")
            .replace("teclado_velocidad=3", "teclado_velocidad=5")
            .replace("teclado_multicolor=0", "teclado_multicolor=1");
        let cfg = Config::parse(&text).unwrap();
        assert_eq!(cfg.keyboard.effect, Effect::Key(KeyPattern::ALL[11]));
        assert_eq!(cfg.to_text(), text);
        assert!(Config::parse(&text.replace("placa=fijo", "placa=ondas")).is_err());
        assert!(Config::parse(&text.replace("velocidad=5", "velocidad=6")).is_err());
    }
    #[test]
    fn imports_the_legacy_color_for_each_device() {
        let c = Config::parse("color=FF1010\r\nmodo=fijo\r\nram=1\r\nguardar=0\r\n").unwrap();
        assert_eq!(c.board.rgb, [255, 16, 16]);
        assert_eq!(c.board, c.keyboard);
        assert_eq!(c.board, c.memory);
        assert!(!c.save);
    }

    #[test]
    fn keeps_distinct_colors_and_loops_synchronized_steps() {
        let mut c = Config::default();
        c.board.effect = Effect::Sequence;
        c.memory.effect = Effect::Sequence;
        c.keyboard = Light {
            rgb: [1, 2, 3],
            effect: Effect::Breath,
        };
        let saved = Config::parse(&c.to_text()).unwrap();
        assert_eq!(saved, c);
        use crate::animation::{sample, Target};
        use std::time::Duration;
        assert_eq!(
            sample(&saved, Target::Board, Duration::from_secs(5), 0, 1),
            c.steps[1].board
        );
        assert_eq!(
            sample(&saved, Target::Memory, Duration::from_secs(5), 0, 1),
            c.steps[1].ram
        );
        assert_eq!(
            sample(&saved, Target::Memory, Duration::from_secs(10), 0, 1),
            c.steps[0].ram
        );
        assert!(Config::parse(&c.to_text().replace("segundos=5", "segundos=1")).is_err());
        assert!(Config::parse(
            &c.to_text()
                .replace("teclado=respiracion", "teclado=secuencia")
        )
        .is_err());
    }
}
