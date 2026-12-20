use crate::screen;
use eframe::egui::{self, Color32, RichText, TextureHandle, TextureOptions};
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Instant,
};
use windows_sys::Win32::UI::Controls::Dialogs::{
    CommDlgExtendedError, GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR,
    OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

#[derive(Default)]
pub struct Panel {
    job: Arc<Mutex<Job>>,
    prepared: Option<Prepared>,
    texture: Option<TextureHandle>,
    preview: Option<(Instant, usize)>,
}

struct Prepared {
    media: Arc<screen::Media>,
    title: String,
}

#[derive(Default)]
struct Job {
    busy: bool,
    status: Option<Result<String, String>>,
    prepared: Option<Prepared>,
    progress: Option<(usize, usize)>,
}

impl Panel {
    pub fn busy(&self) -> bool {
        self.job.lock().unwrap().busy
    }

    fn run(
        &self,
        ctx: &egui::Context,
        submit: impl FnOnce() -> Result<(String, Option<Prepared>), String> + Send + 'static,
    ) {
        let job = self.job.clone();
        let ctx = ctx.clone();
        {
            let mut state = job.lock().unwrap();
            state.busy = true;
            state.status = None;
            state.progress = None;
        }
        std::thread::spawn(move || {
            let result = submit();
            let mut state = job.lock().unwrap();
            state.busy = false;
            state.status = Some(result.map(|(message, image)| {
                state.prepared = image;
                message
            }));
            drop(state);
            ctx.request_repaint();
        });
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, screen_found: bool, lighting_busy: bool) {
        let (busy, status, image, progress) = {
            let mut job = self.job.lock().unwrap();
            (
                job.busy,
                job.status.clone(),
                job.prepared.take(),
                job.progress,
            )
        };
        if let Some(image) = image {
            self.prepared = Some(image);
            self.preview = None;
        }
        if !screen_found {
            ui.label("Conecta el AK820 Pro por USB para usar la pantalla.");
        }
        let enabled = !busy && !lighting_busy;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(enabled, egui::Button::new("Sincronizar hora"))
                .clicked()
            {
                self.run(ui.ctx(), || {
                    screen::sync_clock()?;
                    Ok(("Hora del PC enviada al reloj del teclado.".into(), None))
                });
            }
            if ui
                .add_enabled(enabled, egui::Button::new("Elegir imagen o GIF…"))
                .clicked()
            {
                match pick_image() {
                    Ok(Some(path)) => {
                        self.run(ui.ctx(), move || {
                            let media = Arc::new(screen::load_media(&path)?);
                            let title = path
                                .file_name()
                                .unwrap_or(path.as_os_str())
                                .to_string_lossy()
                                .into_owned();
                            Ok((
                                if media.frame_count() > 1 {
                                    "GIF listo para enviar.".into()
                                } else {
                                    "Imagen lista para enviar.".into()
                                },
                                Some(Prepared { media, title }),
                            ))
                        });
                    }
                    Err(error) => self.job.lock().unwrap().status = Some(Err(error)),
                    Ok(None) => {}
                }
            }
            if ui
                .add_enabled(enabled, egui::Button::new("Capturar CPU"))
                .clicked()
            {
                self.run(ui.ctx(), || {
                    let (percent, pixels) = screen::capture_cpu()?;
                    Ok((
                        "Captura lista para enviar.".into(),
                        Some(Prepared {
                            media: Arc::new(screen::Media::still(pixels)),
                            title: format!("CPU {percent}% · captura puntual"),
                        }),
                    ))
                });
            }
        });
        if let Some(image) = &self.prepared {
            let (started, last) = self.preview.unwrap_or((Instant::now(), usize::MAX));
            let (index, pixels, delay) = image.media.preview(started.elapsed());
            let count = image.media.frame_count();
            if last != index {
                let preview = egui::ColorImage::from_rgb([128, 128], pixels.as_raw());
                if let Some(texture) = &mut self.texture {
                    texture.set(preview, TextureOptions::NEAREST);
                } else {
                    self.texture = Some(ui.ctx().load_texture(
                        "Vista previa TFT",
                        preview,
                        TextureOptions::NEAREST,
                    ));
                }
                self.preview = Some((started, index));
            }
            let texture = self.texture.as_ref().unwrap().id();
            ui.horizontal(|ui| {
                let preview = ui.image((texture, egui::Vec2::splat(82.0)));
                if count > 1 && ui.is_rect_visible(preview.rect) && !busy {
                    ui.ctx().request_repaint_after(delay);
                }
                ui.vertical(|ui| {
                    ui.label(RichText::new(&image.title).strong());
                    if count > 1 {
                        let seconds = (image.media.blocks() as u64 * 155).div_ceil(1000) + 1;
                        ui.label(
                            RichText::new(format!("{count} cuadros · envío aprox. {seconds} s"))
                                .size(12.0),
                        );
                    }
                    let send = egui::Button::new("Enviar a pantalla");
                    if ui.add_enabled(enabled, send).clicked() {
                        let media = image.media.clone();
                        let job = self.job.clone();
                        let ctx = ui.ctx().clone();
                        self.run(ui.ctx(), move || {
                            screen::send_media(&media, |sent, total| {
                                job.lock().unwrap().progress = Some((sent, total));
                                ctx.request_repaint();
                            })?;
                            let message = if count > 1 {
                                format!("GIF de {count} cuadros enviado.")
                            } else {
                                "Imagen enviada al teclado.".into()
                            };
                            Ok((message, None))
                        });
                    }
                });
            });
            ui.label(
                RichText::new("Enviar reemplaza la imagen personalizada del teclado.").size(12.0),
            );
        }
        if busy {
            if let Some((sent, total)) = progress {
                ui.add(
                    egui::ProgressBar::new(sent as f32 / total as f32)
                        .text(format!("{sent} de {total} bloques")),
                );
                let message = if sent == total {
                    "Confirmando en el teclado…"
                } else {
                    "Enviando. Mantén el teclado conectado."
                };
                ui.label(message);
            } else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Procesando…");
                });
            }
        } else if let Some(result) = status {
            match result {
                Ok(message) => {
                    ui.label(RichText::new(message).color(Color32::from_rgb(117, 215, 167)));
                }
                Err(error) => {
                    ui.label(RichText::new(error).color(Color32::from_rgb(240, 133, 133)));
                }
            }
        }
    }
}

fn pick_image() -> Result<Option<PathBuf>, String> {
    let filter = windows_sys::core::w!(
        "Imágenes y GIF (PNG, JPG, BMP, GIF)\0*.png;*.jpg;*.jpeg;*.bmp;*.gif\0"
    );
    let mut buffer = [0u16; 32768];
    let mut dialog = OPENFILENAMEW::default();
    dialog.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    dialog.lpstrFilter = filter;
    dialog.nFilterIndex = 1;
    dialog.lpstrFile = buffer.as_mut_ptr();
    dialog.nMaxFile = buffer.len() as u32;
    dialog.lpstrTitle = windows_sys::core::w!("Imagen para la pantalla del teclado");
    dialog.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
    unsafe {
        let foreground = GetForegroundWindow();
        let mut owner_pid = 0;
        GetWindowThreadProcessId(foreground, &mut owner_pid);
        if owner_pid == std::process::id() {
            dialog.hwndOwner = foreground;
        }
        if GetOpenFileNameW(&mut dialog) == 0 {
            let error = CommDlgExtendedError();
            return if error == 0 {
                Ok(None)
            } else {
                Err(format!("No se pudo abrir el selector ({error:#X})."))
            };
        }
    }
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    Ok(Some(PathBuf::from(OsString::from_wide(&buffer[..end]))))
}
