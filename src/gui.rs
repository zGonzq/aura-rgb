//! Ventana de aura con icono en la bandeja. Cerrar la ventana la oculta; "Salir" del menu
//! de la bandeja termina el proceso.

use crate::profile::{self, hex, Config, Effect, Light, Step};
use crate::{board, keyboard, parse_rgb, sys, DEFAULT_RGB};
use eframe::egui::{
    self, ecolor::Hsva, widgets::color_picker, Color32, CornerRadius, RichText, Sense, Stroke,
    Theme, Vec2, ViewportCommand,
};
use hidapi::HidApi;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

static SHOW: AtomicBool = AtomicBool::new(false);
static QUIT: AtomicBool = AtomicBool::new(false);

const ACCENT: Color32 = Color32::from_rgb(0xC4, 0xB5, 0xFD);
const BG: Color32 = Color32::from_rgb(0x10, 0x10, 0x13);
const CARD: Color32 = Color32::from_rgb(0x19, 0x19, 0x1D);
const TEXT: Color32 = Color32::from_gray(244);
const MUTED: Color32 = Color32::from_gray(173);
const CONTROL: Color32 = Color32::from_rgb(36, 36, 41);
const BORDER: Color32 = Color32::from_rgb(51, 51, 57);
const OK: Color32 = Color32::from_rgb(0x5C, 0xD6, 0x8A);
const BAD: Color32 = Color32::from_rgb(0xF0, 0x6A, 0x6A);
const PRESETS: [(&str, [u8; 3]); 6] = [
    ("Celeste", DEFAULT_RGB),
    ("Blanco", [0xFF, 0xFF, 0xFF]),
    ("Rojo", [0xFF, 0x10, 0x10]),
    ("Verde", [0x10, 0xFF, 0x40]),
    ("Morado", [0x90, 0x20, 0xFF]),
    ("Naranja", [0xFF, 0x60, 0x00]),
];

fn config_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("aura").join("aura.cfg"))
}

/// None si es el primer arranque (no hay archivo).
fn load_config() -> Option<Config> {
    profile::read(&config_path()?).ok()
}

fn save_config(c: &Config) -> std::io::Result<()> {
    use std::io::Write;
    let path = config_path().ok_or_else(|| std::io::Error::other("falta APPDATA"))?;
    std::fs::create_dir_all(path.parent().unwrap())?;
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = std::fs::File::create(&temp)?;
    let written = file.write_all(c.to_text().as_bytes());
    drop(file);
    let result = written.and_then(|_| std::fs::rename(&temp, &path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

pub(crate) fn init_profile() -> Result<(), String> {
    use std::io::{ErrorKind, Write};
    let path = config_path().ok_or("falta APPDATA")?;
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(mut file) => {
            if let Err(error) = file.write_all(Config::default().to_text().as_bytes()) {
                drop(file);
                let _ = std::fs::remove_file(&path);
                return Err(error.to_string());
            }
            Ok(())
        }
        Err(error) if error.kind() == ErrorKind::AlreadyExists => profile::read(&path).map(|_| ()),
        Err(error) => Err(error.to_string()),
    }
}

/// Circulo del color (o anillo arcoiris) en RGBA, para la bandeja y la ventana.
fn icon_rgba(rgb: [u8; 3], rainbow: bool, size: u32) -> Vec<u8> {
    let c = size as f32 / 2.0;
    let mut px = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (dx, dy) = (x as f32 + 0.5 - c, y as f32 + 0.5 - c);
            let d = (dx * dx + dy * dy).sqrt();
            let alpha = ((c - 1.0 - d) + 0.5).clamp(0.0, 1.0); // borde suavizado
            let col = if rainbow {
                let hue = (dy.atan2(dx) / std::f32::consts::TAU + 0.5).fract();
                Color32::from(Hsva::new(hue, 0.85, 1.0, 1.0)).to_array()
            } else {
                [rgb[0], rgb[1], rgb[2], 255]
            };
            px.extend_from_slice(&[col[0], col[1], col[2], (alpha * 255.0) as u8]);
        }
    }
    px
}

#[derive(Default)]
struct Devices {
    board: bool,
    keyboard: bool,
    screen: bool,
}

fn scan() -> Devices {
    match HidApi::new() {
        Ok(api) => Devices {
            board: board::connected(&api),
            keyboard: keyboard::wired(&api),
            screen: crate::screen::available(&api),
        },
        Err(_) => Devices::default(),
    }
}

#[derive(Default)]
struct Job {
    busy: bool,
    lines: Vec<(bool, String)>,
    devices: Option<Devices>,
}

struct App {
    cfg: Config,
    applied: Config,
    hex_text: [String; 3],
    target: usize,
    autostart: bool,
    devices: Devices,
    job: Arc<Mutex<Job>>,
    screen: crate::screen_panel::Panel,
    tray: Option<TrayIcon>,
    autostart_error: Option<String>,
    /// Pasadas que quedan por re-ocultar la ventana (eframe la muestra tras el primer cuadro).
    hide_passes: u8,
}

fn alternating(a: [u8; 3], b: [u8; 3]) -> Vec<Step> {
    vec![Step { board: a, ram: b }, Step { board: b, ram: a }]
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, show_event: usize, hidden: bool) -> Self {
        style(&cc.egui_ctx);
        let (cfg, first_run) = match load_config() {
            Some(c) => (c, false),
            None => (Config::default(), true),
        };
        let mut autostart_error = None;
        if first_run {
            // Pedido del usuario: aura arranca con Windows salvo que se desactive.
            autostart_error = sys::set_autostart(true).err();
            let _ = save_config(&cfg);
        }

        let ctx = cc.egui_ctx.clone();
        std::thread::spawn(move || {
            while sys::wait_show_request(show_event) {
                SHOW.store(true, Ordering::Relaxed);
                ctx.request_repaint();
            }
        });

        App {
            hex_text: [cfg.board, cfg.keyboard, cfg.memory].map(|light| hex(light.rgb)),
            target: 0,
            applied: cfg.clone(),
            tray: make_tray(&cc.egui_ctx, &cfg),
            cfg,
            autostart: sys::autostart_enabled(),
            devices: scan(),
            job: Arc::default(),
            screen: Default::default(),
            autostart_error,
            hide_passes: if hidden { 3 } else { 0 },
        }
    }
    fn apply(&mut self, ctx: &egui::Context) {
        let cfg = self.cfg.clone();
        if let Err(error) = save_config(&cfg) {
            self.job.lock().unwrap().lines =
                vec![(false, format!("No se pudo guardar el perfil. {error}"))];
            return;
        }
        self.applied = cfg.clone();
        if let Some(t) = &self.tray {
            let image = icon_rgba(cfg.board.rgb, cfg.board.effect == Effect::Rainbow, 32);
            let _ = t.set_icon(tray_icon::Icon::from_rgba(image, 32, 32).ok());
        }
        let job = self.job.clone();
        *job.lock().unwrap() = Job {
            busy: true,
            ..Job::default()
        };
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let requested = std::time::SystemTime::now();
            let result = crate::ram_pipe::apply();
            let path = std::env::current_exe()
                .ok()
                .map(|exe| exe.with_file_name("cambio-ram.log"));
            let log = path.and_then(|p| {
                let modified = p.metadata().ok()?.modified().ok()?;
                (modified >= requested)
                    .then(|| std::fs::read_to_string(p).ok())
                    .flatten()
            });
            let mut lines = log
                .as_deref()
                .into_iter()
                .flat_map(str::lines)
                .filter_map(|line| {
                    line.strip_prefix("+ ")
                        .map(|s| (true, s.to_owned()))
                        .or_else(|| line.strip_prefix("! ").map(|s| (false, s.to_owned())))
                })
                .collect::<Vec<_>>();
            if let Err(e) = result {
                lines.push((false, format!("Servicio Aura. {e}")));
            }
            *job.lock().unwrap() = Job {
                busy: false,
                lines,
                devices: Some(scan()),
            };
            ctx.request_repaint();
        });
    }
}

fn make_tray(ctx: &egui::Context, cfg: &Config) -> Option<TrayIcon> {
    let open = MenuItem::new("Abrir aura", true, None);
    let quit = MenuItem::new("Salir", true, None);
    let menu = Menu::new();
    menu.append(&open).ok()?;
    menu.append(&quit).ok()?;
    let (open_id, quit_id) = (open.id().clone(), quit.id().clone());

    let c = ctx.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
        if e.id == open_id {
            SHOW.store(true, Ordering::Relaxed);
        } else if e.id == quit_id {
            QUIT.store(true, Ordering::Relaxed);
        }
        c.request_repaint();
    })));
    let c = ctx.clone();
    TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
        let open = matches!(
            e,
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } | TrayIconEvent::DoubleClick { .. }
        );
        if open {
            SHOW.store(true, Ordering::Relaxed);
            c.request_repaint();
        }
    }));

    TrayIconBuilder::new()
        .with_tooltip("aura")
        .with_icon(
            tray_icon::Icon::from_rgba(
                icon_rgba(cfg.board.rgb, cfg.board.effect == Effect::Rainbow, 32),
                32,
                32,
            )
            .ok()?,
        )
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()
        .ok()
}

fn style(ctx: &egui::Context) {
    ctx.set_theme(Theme::Dark);
    let mut fonts = egui::FontDefinitions::default();
    let proportional = egui::FontFamily::Proportional;
    let mut heading = fonts.families[&proportional].clone();
    if let Some(windows) = std::env::var_os("WINDIR") {
        let folder = PathBuf::from(windows).join("Fonts");
        for (name, file, family) in [
            (
                "Segoe UI",
                "segoeui.ttf",
                fonts.families.get_mut(&proportional).unwrap(),
            ),
            ("Segoe UI Semibold", "seguisb.ttf", &mut heading),
        ] {
            if let Ok(data) = std::fs::read(folder.join(file)) {
                fonts
                    .font_data
                    .insert(name.into(), Arc::new(egui::FontData::from_owned(data)));
                family.insert(0, name.into());
            }
        }
    }
    fonts.families.insert(heading_font(16.0).family, heading);
    ctx.set_fonts(fonts);
    ctx.style_mut_of(Theme::Dark, |s| {
        use egui::{FontId, TextStyle};
        s.text_styles
            .insert(TextStyle::Body, FontId::proportional(14.0));
        s.text_styles
            .insert(TextStyle::Button, FontId::proportional(13.0));
        s.spacing.item_spacing = Vec2::new(8.0, 10.0);
        s.spacing.button_padding = Vec2::new(12.0, 7.0);

        let v = &mut s.visuals;
        v.override_text_color = Some(TEXT);
        v.panel_fill = BG;
        v.window_fill = CARD;
        v.extreme_bg_color = BG;
        v.selection.bg_fill = ACCENT.gamma_multiply(0.35);
        v.selection.stroke = Stroke::new(1.0, TEXT);
        for (widget, fill) in [
            (&mut v.widgets.inactive, CONTROL),
            (&mut v.widgets.hovered, Color32::from_gray(49)),
            (&mut v.widgets.active, Color32::from_gray(62)),
        ] {
            widget.corner_radius = CornerRadius::same(6);
            widget.bg_fill = fill;
            widget.weak_bg_fill = fill;
            widget.bg_stroke = Stroke::new(1.0, BORDER);
        }
    });
}

fn heading_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("heading".into()))
}

fn titlebar(ui: &mut egui::Ui) {
    let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
    egui::Panel::top("titlebar")
        .exact_size(44.0)
        .resizable(false)
        .frame(egui::Frame::new().fill(BG))
        .show(ui, |ui| {
            let (bar, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 44.0), Sense::hover());
            let p = ui.painter();
            let position = bar.left_center() + Vec2::new(22.0, 0.0);
            p.circle_stroke(position, 6.5, Stroke::new(1.6, ACCENT));
            p.circle_filled(position, 2.0, ACCENT);
            p.text(
                position + Vec2::new(14.0, 0.0),
                egui::Align2::LEFT_CENTER,
                "Aura",
                heading_font(15.0),
                TEXT,
            );
            p.hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1.0, BORDER));

            let button_width = 45.0;
            let drag_area = egui::Rect::from_min_max(
                bar.min,
                bar.right_bottom() - Vec2::new(3.0 * button_width, 0.0),
            );
            let drag = ui.interact(
                drag_area,
                ui.scope_id().with("drag"),
                Sense::click_and_drag(),
            );
            if drag.double_clicked() {
                ui.ctx()
                    .send_viewport_cmd(ViewportCommand::Maximized(!maximized));
            } else if drag.drag_started() {
                ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
            }
            for (idx, (glyph, hint, cmd)) in [
                ("−", "Minimizar", ViewportCommand::Minimized(true)),
                (
                    if maximized { "❐" } else { "□" },
                    if maximized { "Restaurar" } else { "Maximizar" },
                    ViewportCommand::Maximized(!maximized),
                ),
                ("×", "Ocultar en la bandeja", ViewportCommand::Close),
            ]
            .into_iter()
            .enumerate()
            {
                let button_rect = egui::Rect::from_min_size(
                    egui::pos2(drag_area.right() + idx as f32 * button_width, bar.top()),
                    Vec2::new(button_width, 43.0),
                );
                let button = ui.put(
                    button_rect,
                    egui::Button::new(RichText::new(glyph).size(19.0))
                        .frame_when_inactive(false)
                        .corner_radius(0),
                );
                button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, hint));
                if button.on_hover_text(hint).clicked() {
                    ui.ctx().send_viewport_cmd(cmd);
                }
            }
        });
}

fn settings_card(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(10)
        .inner_margin(16)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).font(heading_font(16.0)));
            body(ui);
        });
}

fn status_badge(ui: &mut egui::Ui, text: &str, active: bool) {
    let fg = if active { OK } else { MUTED };
    egui::Frame::new()
        .fill(if active {
            Color32::from_rgb(23, 44, 35)
        } else {
            CONTROL
        })
        .corner_radius(9)
        .inner_margin(egui::Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.0).color(fg));
        });
}

fn device_row(ui: &mut egui::Ui, name: &str, model: &str, state: &str, active: bool) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(RichText::new(name).strong());
            ui.label(RichText::new(model).size(12.0).color(MUTED));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            status_badge(ui, state, active);
        });
    });
}

fn paint_color(ui: &mut egui::Ui, light: Light) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 86.0), Sense::hover());
    let painter = ui.painter();
    if light.effect == Effect::Rainbow {
        let mut mesh = egui::Mesh::default();
        for i in 0..=32 {
            let fraction = i as f32 / 32.0;
            let x = egui::lerp(rect.x_range(), fraction);
            let hue = fraction * 0.87;
            mesh.colored_vertex(
                egui::pos2(x, rect.top()),
                Hsva::new(hue, 0.54, 1.0, 1.0).into(),
            );
            mesh.colored_vertex(
                egui::pos2(x, rect.bottom()),
                Hsva::new(hue, 0.82, 0.81, 1.0).into(),
            );
            if i > 0 {
                let v = 2 * (i - 1);
                mesh.add_triangle(v, v + 1, v + 2);
                mesh.add_triangle(v + 2, v + 1, v + 3);
            }
        }
        painter.add(egui::Shape::mesh(mesh));
    } else {
        let [r, g, b] = light.rgb;
        painter.rect_filled(rect, 6, Color32::from_rgb(r, g, b));
    }
    painter.rect_stroke(
        rect,
        if light.effect == Effect::Rainbow {
            0
        } else {
            6
        },
        Stroke::new(1.0, Color32::from_white_alpha(34)),
        egui::StrokeKind::Inside,
    );
}

impl App {
    fn lighting(&mut self, ui: &mut egui::Ui) {
        settings_card(ui, "Iluminación", |ui| {
            ui.horizontal(|ui| {
                for (index, name) in ["Placa", "Teclado", "RAM"].into_iter().enumerate() {
                    if ui.selectable_label(self.target == index, name).clicked() {
                        self.target = index;
                    }
                }
            });
            if ui
                .checkbox(&mut self.cfg.sync, "Sincronizar placa y RAM")
                .on_hover_text("La RAM comparte los colores, el efecto y el ritmo de la placa.")
                .changed()
                && self.cfg.sync
            {
                self.cfg.ram = true;
            }
            let keyboard = self.target == 1;
            if self.target == 2 && !self.cfg.ram {
                ui.label(
                    RichText::new("Activa Controlar memoria XPG para aplicar sus cambios.")
                        .color(MUTED),
                );
            }
            if self.target == 2 && self.cfg.sync {
                let mut light = self.cfg.memory_light();
                if light.effect.uses_palette() {
                    light.rgb = self.cfg.steps[0].board;
                }
                if light.effect == Effect::Off {
                    light.rgb = [0; 3];
                }
                ui.label(
                    RichText::new(format!("Vinculada a la placa · {}", light.effect.label()))
                        .color(MUTED),
                );
                paint_color(ui, light);
                if ui.button("Editar efecto de la placa").clicked() {
                    self.target = 0;
                }
                return;
            }
            let light = match self.target {
                0 => &mut self.cfg.board,
                1 => &mut self.cfg.keyboard,
                _ => &mut self.cfg.memory,
            };
            egui::ComboBox::from_id_salt("effect")
                .selected_text(light.effect.label())
                .width(ui.available_width())
                .height(320.0)
                .show_ui(ui, |ui| {
                    if keyboard {
                        for effect in Effect::keyboard() {
                            ui.selectable_value(&mut light.effect, effect, effect.label());
                        }
                    } else {
                        for effect in Effect::VISUAL {
                            ui.selectable_value(&mut light.effect, effect, effect.label());
                        }
                    }
                });
            if keyboard && !matches!(light.effect, Effect::Fixed | Effect::Off) {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Velocidad");
                    ui.add(egui::DragValue::new(&mut self.cfg.key_speed).range(0..=5))
                        .on_hover_text("Velocidad del efecto nativo del AK820");
                    if light.effect.keyboard_multicolor() {
                        ui.checkbox(&mut self.cfg.key_multicolor, "Multicolor");
                    }
                });
            }
            if light.effect.uses_palette() {
                paint_color(
                    ui,
                    Light {
                        effect: Effect::Fixed,
                        rgb: if self.target == 0 {
                            self.cfg.steps[0].board
                        } else {
                            self.cfg.steps[0].ram
                        },
                    },
                );
                ui.label(
                    RichText::new("Edita los colores en Paleta de animación.")
                        .size(12.0)
                        .color(MUTED),
                );
                return;
            }
            let multicolor = keyboard
                && ((!light.effect.uses_color() && light.effect != Effect::Off)
                    || (light.effect.keyboard_multicolor() && self.cfg.key_multicolor));
            let preview = match light.effect {
                Effect::Off => Light {
                    rgb: [0; 3],
                    ..*light
                },
                _ if multicolor || light.effect == Effect::Cycle => Light {
                    effect: Effect::Rainbow,
                    ..*light
                },
                _ => *light,
            };
            paint_color(ui, preview);
            if multicolor || !light.effect.uses_color() {
                return;
            }
            let hex_value = &mut self.hex_text[self.target];
            ui.horizontal(|ui| {
                ui.label(RichText::new("Color").strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let edit = egui::TextEdit::singleline(hex_value)
                        .desired_width(76.0)
                        .char_limit(7)
                        .font(egui::TextStyle::Monospace)
                        .hint_text("RRGGBB");
                    if ui
                        .add_sized([82.0, 28.0], edit)
                        .on_hover_text("Color hexadecimal")
                        .changed()
                    {
                        if let Some(rgb) = parse_rgb(hex_value.trim()) {
                            light.rgb = rgb;
                        }
                    }
                    ui.label(RichText::new("#").color(MUTED));
                    if color_picker::color_edit_button_srgb(ui, &mut light.rgb)
                        .on_hover_text("Selector de color")
                        .changed()
                    {
                        *hex_value = hex(light.rgb);
                    }
                });
            });
            if parse_rgb(hex_value.trim()).is_none() {
                ui.label(
                    RichText::new("Escribe un color de seis dígitos hexadecimales.")
                        .size(12.0)
                        .color(BAD),
                );
            }
            ui.horizontal_wrapped(|ui| {
                for (name, rgb) in PRESETS {
                    let selected = light.rgb == rgb;
                    let color = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
                    let button =
                        egui::Button::new("")
                            .fill(color)
                            .corner_radius(6)
                            .stroke(Stroke::new(
                                if selected { 2.0 } else { 1.0 },
                                if selected {
                                    TEXT
                                } else {
                                    Color32::from_white_alpha(42)
                                },
                            ));
                    let response = ui.add_sized(Vec2::splat(26.0), button);
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(egui::Role::Button, true, selected, name)
                    });
                    if response.on_hover_text(name).clicked() {
                        light.rgb = rgb;
                        *hex_value = hex(rgb);
                    }
                }
            });
        });

        if self.cfg.board.effect.uses_palette() || self.cfg.memory_light().effect.uses_palette() {
            self.sequence_editor(ui);
        } else if crate::animation::next_frame(&self.cfg, std::time::Duration::ZERO).is_some() {
            settings_card(ui, "Ritmo", |ui| {
                ui.horizontal(|ui| {
                    ui.label("Duración por ciclo");
                    ui.add(
                        egui::DragValue::new(&mut self.cfg.seconds)
                            .range(3..=30)
                            .suffix(" s"),
                    );
                });
            });
        }
    }

    fn sequence_editor(&mut self, ui: &mut egui::Ui) {
        settings_card(ui, "Paleta de animación", |ui| {
            ui.label(
                RichText::new(if self.cfg.sync {
                    "Ambos dispositivos comparten los colores de esta paleta."
                } else {
                    "Define el color de cada dispositivo en cada paso."
                })
                .size(12.0)
                .color(MUTED),
            );
            ui.horizontal_wrapped(|ui| {
                if ui.button("Aurora").clicked() {
                    self.cfg.steps = alternating([70, 145, 207], [145, 55, 255]);
                }
                if ui.button("Atardecer").clicked() {
                    self.cfg.steps = alternating([255, 110, 24], [235, 30, 110]);
                }
                if ui.button("Océano").clicked() {
                    self.cfg.steps = alternating([17, 75, 240], [0, 210, 150]);
                }
            });
            ui.horizontal(|ui| {
                ui.label("Duración por paso").on_hover_text(
                    "Secuencia mantiene el color y suaviza el cambio al final de cada paso.",
                );
                ui.add(
                    egui::DragValue::new(&mut self.cfg.seconds)
                        .range(3..=30)
                        .suffix(" s"),
                );
            });
            let can_remove = self.cfg.steps.len() > 2;
            let mut remove = None;
            for (index, step) in self.cfg.steps.iter_mut().enumerate() {
                ui.push_id(index, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(format!("{}", index + 1));
                        ui.label("Placa");
                        color_picker::color_edit_button_srgb(ui, &mut step.board)
                            .on_hover_text("Color de la placa en este paso");
                        if !self.cfg.sync {
                            ui.label("RAM");
                            color_picker::color_edit_button_srgb(ui, &mut step.ram)
                                .on_hover_text("Color de la RAM en este paso");
                        }
                        if ui
                            .add_enabled(can_remove, egui::Button::new("×"))
                            .on_hover_text("Quitar paso")
                            .clicked()
                        {
                            remove = Some(index);
                        }
                    });
                });
            }
            if let Some(index) = remove {
                self.cfg.steps.remove(index);
            }
            if ui
                .add_enabled(
                    self.cfg.steps.len() < crate::profile::MAX_STEPS,
                    egui::Button::new("Añadir paso"),
                )
                .clicked()
            {
                self.cfg.steps.push(*self.cfg.steps.last().unwrap());
            }
        });
    }

    fn devices_and_settings(&mut self, ui: &mut egui::Ui) {
        if self.target == 1 {
            let lighting_busy = self.job.lock().unwrap().busy;
            settings_card(ui, "Pantalla del teclado", |ui| {
                self.screen.ui(ui, self.devices.screen, lighting_busy);
            });
        }
        settings_card(ui, "Dispositivos", |ui| {
            device_row(
                ui,
                "Placa base",
                "ASUS Aura",
                if self.devices.board {
                    "Conectada"
                } else {
                    "No detectada"
                },
                self.devices.board,
            );
            ui.separator();
            device_row(
                ui,
                "Teclado",
                "AJAZZ AK820",
                if self.devices.keyboard {
                    "Por cable"
                } else {
                    "Sin cable"
                },
                self.devices.keyboard,
            );
            ui.separator();
            ui.checkbox(&mut self.cfg.ram, "Controlar memoria XPG")
                .on_hover_text("El servicio AuraRam recupera el perfil al arrancar Windows.");
        });
        settings_card(ui, "Preferencias", |ui| {
            ui.checkbox(&mut self.cfg.save, "Guardar el efecto en la placa")
                .on_hover_text(
                    "El perfil de los tres dispositivos se restaura siempre al iniciar Windows.",
                );
            if ui
                .checkbox(&mut self.autostart, "Abrir Aura en la bandeja al iniciar")
                .changed()
            {
                self.autostart_error = sys::set_autostart(self.autostart).err();
                self.autostart = sys::autostart_enabled();
            }
            if let Some(error) = &self.autostart_error {
                ui.label(
                    RichText::new(format!("No se pudo cambiar el inicio. {error}")).color(BAD),
                );
            }
        });
    }

    fn action_bar(&mut self, ui: &mut egui::Ui, busy: bool, lines: &[(bool, String)]) {
        egui::Panel::bottom("actions")
            .exact_size(66.0)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(22, 13)),
            )
            .show(ui, |ui| {
                let pending = self.cfg != self.applied;
                let valid_color = [self.cfg.board, self.cfg.keyboard, self.cfg.memory]
                    .into_iter()
                    .zip(self.hex_text.iter())
                    .enumerate()
                    .all(|(index, (light, value))| {
                        (index == 2 && (self.cfg.sync || !self.cfg.ram))
                            || (index == 1
                                && light.effect.keyboard_multicolor()
                                && self.cfg.key_multicolor)
                            || !light.effect.uses_color()
                            || parse_rgb(value.trim()).is_some()
                    });
                ui.horizontal(|ui| {
                    if busy {
                        ui.spinner();
                    }
                    let failed = lines.iter().any(|(ok, _)| !ok);
                    let status = if busy {
                        "Aplicando…"
                    } else if pending {
                        "Cambios sin aplicar"
                    } else if failed {
                        "Revisa el resultado"
                    } else if lines.is_empty() {
                        "Perfil guardado"
                    } else {
                        "Perfil aplicado"
                    };
                    ui.label(RichText::new(status).size(12.0).color(if failed {
                        BAD
                    } else {
                        MUTED
                    }));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let label = if pending || lines.is_empty() {
                            "Aplicar"
                        } else {
                            "Aplicar de nuevo"
                        };
                        let button = egui::Button::new(RichText::new(label).strong().color(BG))
                            .fill(ACCENT)
                            .stroke(Stroke::NONE)
                            .min_size(Vec2::new(142.0, 34.0));
                        if ui
                            .add_enabled(!busy && !self.screen.busy() && valid_color, button)
                            .clicked()
                        {
                            self.apply(ui.ctx());
                        }
                    });
                });
            });
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if QUIT.load(Ordering::Relaxed) {
            if self.screen.busy() {
                return;
            }
            self.tray = None; // quita el icono de la bandeja antes de salir
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if self.hide_passes > 0 && !SHOW.load(Ordering::Relaxed) {
            self.hide_passes -= 1;
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
            ctx.request_repaint();
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        }
        if SHOW.swap(false, Ordering::Relaxed) {
            self.hide_passes = 0;
            self.devices = scan();
            ctx.send_viewport_cmd(ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        }
        if let Some(d) = self.job.lock().unwrap().devices.take() {
            self.devices = d;
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let (busy, lines) = {
            let job = self.job.lock().unwrap();
            (job.busy, job.lines.clone())
        };

        titlebar(ui);
        self.action_bar(ui, busy, &lines);
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG).inner_margin(22))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Iluminación del PC").font(heading_font(27.0)));
                        ui.label(
                            RichText::new("Edita cada dispositivo y aplica el perfil completo.")
                                .color(MUTED),
                        );
                        ui.add_space(6.0);
                        if ui.available_width() >= 580.0 {
                            ui.columns(2, |columns| {
                                self.lighting(&mut columns[0]);
                                self.devices_and_settings(&mut columns[1]);
                            });
                        } else {
                            self.lighting(ui);
                            self.devices_and_settings(ui);
                        }
                        if !lines.is_empty() {
                            ui.add_space(4.0);
                            settings_card(ui, "Última aplicación", |ui| {
                                for (ok, line) in &lines {
                                    ui.horizontal(|ui| {
                                        let (dot, _) = ui
                                            .allocate_exact_size(Vec2::splat(7.0), Sense::hover());
                                        ui.painter().circle_filled(
                                            dot.center(),
                                            3.0,
                                            if *ok { OK } else { BAD },
                                        );
                                        ui.label(RichText::new(line).size(12.0).color(if *ok {
                                            MUTED
                                        } else {
                                            BAD
                                        }));
                                    });
                                }
                            });
                        }
                    });
            });

        if !ui.input(|i| i.viewport().maximized.unwrap_or(false)) {
            let corner = ui.ctx().viewport_rect().right_bottom();
            let grip = egui::Rect::from_min_max(corner - Vec2::splat(13.0), corner);
            let handle = ui
                .interact(grip, ui.scope_id().with("resize"), Sense::drag())
                .on_hover_cursor(egui::CursorIcon::ResizeNwSe);
            for offset in [5.0, 9.0] {
                ui.painter().line_segment(
                    [
                        corner - Vec2::new(offset, 2.0),
                        corner - Vec2::new(2.0, offset),
                    ],
                    Stroke::new(1.0, MUTED),
                );
            }
            if handle.drag_started() {
                ui.ctx().send_viewport_cmd(ViewportCommand::BeginResize(
                    egui::ResizeDirection::SouthEast,
                ));
            }
        }
    }
}

pub fn run(hidden: bool, show_event: usize) -> eframe::Result {
    let cfg = load_config().unwrap_or_default();
    let icon = egui::IconData {
        rgba: icon_rgba(cfg.board.rgb, cfg.board.effect == Effect::Rainbow, 64),
        width: 64,
        height: 64,
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Aura")
            .with_decorations(false)
            .with_inner_size([760.0, 610.0])
            .with_min_inner_size([390.0, 430.0])
            .with_visible(!hidden)
            .with_icon(icon),
        ..Default::default()
    };
    eframe::run_native(
        "aura",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, show_event, hidden)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_is_round() {
        let px = icon_rgba([1, 2, 3], false, 32);
        assert_eq!(px.len(), 32 * 32 * 4);
        assert_eq!(px[3], 0); // esquina transparente
        let mid = (16 * 32 + 16) * 4;
        assert_eq!(&px[mid..mid + 4], &[1, 2, 3, 255]);
    }
}
