//! Servicio propio de Windows. El SCM inicia PawnIO antes de llamar a service_main.
//! La ruta del perfil se fija al instalar, ya que SYSTEM tiene otro APPDATA.
use std::ffi::c_void;
use std::process::ExitCode;
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_CALL_NOT_IMPLEMENTED, HANDLE, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Services::*;
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateWaitableTimerExW, SetEvent, SetWaitableTimer, WaitForMultipleObjects,
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, INFINITE, TIMER_ALL_ACCESS,
};
use windows_sys::Win32::UI::WindowsAndMessaging::PBT_APMRESUMEAUTOMATIC;

enum Event {
    Resume,
    Stop,
    Apply(mpsc::Sender<bool>),
}
struct EventQueue {
    sender: mpsc::Sender<Event>,
    // The unnamed event lives for the service process, like the sender.
    wake: usize,
}

impl EventQueue {
    fn send(&self, event: Event) -> bool {
        if self.sender.send(event).is_err() {
            return false;
        }
        if self.wake != 0 {
            unsafe {
                SetEvent(self.wake as HANDLE);
            }
        }
        true
    }
}

struct FrameTimer(HANDLE);

impl FrameTimer {
    fn new() -> Self {
        let timer = unsafe {
            CreateWaitableTimerExW(
                std::ptr::null(),
                std::ptr::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            )
        };
        Self(timer)
    }

    fn wait(&self, wake: usize, delay: Duration) -> Option<bool> {
        if self.0.is_null() || wake == 0 {
            return None;
        }
        let due = -(delay.as_nanos().div_ceil(100).clamp(1, i64::MAX as u128) as i64);
        let handles = [wake as HANDLE, self.0];
        unsafe {
            if SetWaitableTimer(self.0, &due, 0, None, std::ptr::null(), 0) == 0 {
                return None;
            }
            match WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) {
                WAIT_OBJECT_0 => Some(true),
                n if n == WAIT_OBJECT_0 + 1 => Some(false),
                _ => None,
            }
        }
    }
}

impl Drop for FrameTimer {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

static EVENTS: OnceLock<EventQueue> = OnceLock::new();
const NAME: windows_sys::core::PCWSTR = windows_sys::core::w!("AuraRam");

pub fn dispatch() -> ExitCode {
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: NAME.cast_mut(),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    if unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) } == 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn event(control: u32, kind: u32) -> Option<Event> {
    match (control, kind) {
        (SERVICE_CONTROL_STOP, _) => Some(Event::Stop),
        (SERVICE_CONTROL_POWEREVENT, PBT_APMRESUMEAUTOMATIC) => Some(Event::Resume),
        _ => None,
    }
}

unsafe extern "system" fn handle(control: u32, kind: u32, _: *mut c_void, _: *mut c_void) -> u32 {
    if let Some(message) = event(control, kind) {
        if let Some(tx) = EVENTS.get() {
            tx.send(message);
        }
    } else if control != SERVICE_CONTROL_INTERROGATE && control != SERVICE_CONTROL_POWEREVENT {
        return ERROR_CALL_NOT_IMPLEMENTED;
    }
    0
}

unsafe extern "system" fn service_main(_: u32, _: *mut *mut u16) {
    let (tx, rx) = mpsc::channel();
    let wake = CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) as usize;
    if EVENTS.set(EventQueue { sender: tx, wake }).is_err() {
        if wake != 0 {
            CloseHandle(wake as HANDLE);
        }
        return;
    }
    let h = RegisterServiceCtrlHandlerExW(NAME, Some(handle), std::ptr::null());
    if h.is_null() {
        return;
    }
    let status = |state, code| {
        let s = SERVICE_STATUS {
            dwServiceType: SERVICE_WIN32_OWN_PROCESS,
            dwCurrentState: state,
            dwControlsAccepted: if state == SERVICE_RUNNING {
                SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_POWEREVENT
            } else {
                0
            },
            dwWin32ExitCode: code,
            ..Default::default()
        };
        SetServiceStatus(h, &s)
    };
    let Some(profile) = std::env::args_os().nth(2) else {
        status(SERVICE_STOPPED, 87);
        return;
    };
    if status(SERVICE_RUNNING, 0) == 0 {
        return;
    }
    let log = std::env::current_exe()
        .unwrap()
        .with_file_name("servicio-ram.log");
    let profile = std::path::Path::new(&profile);
    if let Some(sid) = std::env::args().nth(3) {
        let events = EVENTS.get().unwrap();
        if let Err(error) =
            crate::ram_pipe::listen(&sid, move |reply| events.send(Event::Apply(reply)))
        {
            let _ = std::fs::write(log.with_file_name("canal-ram.log"), error.to_string());
        }
    }
    let apply = |reply: Option<mpsc::Sender<bool>>, reason: &str, previous: &mut Playback| {
        let result = crate::profile::read(profile).map(|cfg| {
            // An unchanged keyboard effect never needs another flash write on Apply.
            let applied_keyboard = previous.applied_keyboard;
            *previous = Playback::new(cfg, applied_keyboard);
            previous.apply_all(reply.is_some())
        });
        let target = if reply.is_some() {
            log.with_file_name("cambio-ram.log")
        } else {
            log.clone()
        };
        let lines = match &result {
            Ok(lines) => lines
                .iter()
                .map(|(ok, text)| format!("{} {text}", if *ok { "+" } else { "!" }))
                .collect::<Vec<_>>()
                .join("\n"),
            Err(e) => format!("! {e}"),
        };
        let _ = std::fs::write(target, format!("{reason}\n{lines}\n"));
        if let Some(reply) = reply {
            let _ = reply.send(result.is_ok_and(|lines| lines.iter().all(|(ok, _)| *ok)));
        }
    };

    let mut playback = Playback::default();
    let timer = FrameTimer::new();
    apply(None, "Arranque", &mut playback);
    loop {
        let event = if let Ok(event) = rx.try_recv() {
            event
        } else if let Some(delay) = playback.wait_time() {
            match if delay.is_zero() {
                Some(false)
            } else {
                timer.wait(wake, delay)
            } {
                Some(true) => continue,
                Some(false) => {
                    playback.tick(&log);
                    continue;
                }
                None => {}
            }
            match rx.recv_timeout(playback.wait_time().unwrap_or_default()) {
                Ok(event) => event,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    playback.tick(&log);
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            let Ok(event) = rx.recv() else { break };
            event
        };
        match event {
            Event::Resume => {
                playback.applied_keyboard = None;
                apply(None, "Reanudación", &mut playback);
            }
            Event::Apply(reply) => apply(Some(reply), "Perfil aplicado", &mut playback),
            Event::Stop => break,
        }
    }
    status(SERVICE_STOPPED, 0);
}

use crate::{
    animation::{self, Target},
    board, keyboard,
    profile::{Config, Effect, Light},
    ram,
};
use hidapi::HidApi;

#[derive(Default)]
struct Playback {
    cfg: Option<Config>,
    applied_keyboard: Option<keyboard::Command>,
    started: Option<Instant>,
    board_stream: Option<board::Stream>,
    ram_stream: Option<ram::Stream>,
    next_step: Option<Instant>,
    retry: Option<Instant>,
    pending: [bool; 3],
    logged_steps: usize,
    timing: TimingSample,
}

#[derive(Default)]
struct TimingSample {
    previous: Option<Instant>,
    intervals: Vec<Duration>,
    longest_write: Duration,
    complete: bool,
}

impl TimingSample {
    fn observe(&mut self, started: Instant, scheduled: Instant, log: &std::path::Path) {
        if self.complete {
            return;
        }
        let Some(previous) = self.previous.replace(started) else {
            return;
        };
        // Ignore the deliberate pause between sequence transitions, never a late wake.
        if scheduled.saturating_duration_since(previous) > Duration::from_millis(50) {
            return;
        }
        let interval = started.saturating_duration_since(previous);
        self.intervals.push(interval);
        self.longest_write = self.longest_write.max(started.elapsed());
        if self.intervals.len() == 60 {
            self.intervals.sort_unstable();
            let total: Duration = self.intervals.iter().sum();
            let millis = |value: Duration| value.as_secs_f64() * 1000.0;
            let report = format!(
                "60 intervalos · {:.1} cuadros/s · p95 {:.2} ms · máximo {:.2} ms · escritura máxima {:.2} ms\n",
                60.0 / total.as_secs_f64(), millis(self.intervals[56]),
                millis(self.intervals[59]), millis(self.longest_write)
            );
            let _ = std::fs::write(log.with_file_name("cadencia.log"), report);
            self.complete = true;
        }
    }
}
impl Playback {
    fn new(cfg: Config, applied_keyboard: Option<keyboard::Command>) -> Self {
        Self {
            cfg: Some(cfg),
            applied_keyboard,
            ..Default::default()
        }
    }

    fn apply_all(&mut self, save: bool) -> Vec<(bool, String)> {
        let lines = self.apply_targets([true; 3], save, Duration::ZERO);
        self.started = Some(Instant::now());
        self.schedule_next_step(Duration::ZERO);
        lines
    }

    fn apply_targets(
        &mut self,
        targets: [bool; 3],
        save: bool,
        elapsed: Duration,
    ) -> Vec<(bool, String)> {
        let Some(cfg) = &self.cfg else {
            return Vec::new();
        };
        let board_light = cfg.board;
        let ram_light = cfg.memory_light();
        let mut lines = Vec::new();
        if targets[2] && cfg.ram {
            let mode = if ram_light.effect == Effect::Rainbow {
                ram::MODE_RAINBOW
            } else {
                ram::MODE_STATIC
            };
            let result = if animation::streamed(ram_light, cfg.sync) {
                let initialize = self.ram_stream.is_none();
                if initialize {
                    ram::Stream::open().map(|stream| self.ram_stream = Some(stream))
                } else {
                    Ok(())
                }
                .and_then(|()| {
                    self.ram_stream.as_mut().unwrap().paint(
                        |pixel, count| {
                            animation::sample(cfg, Target::Memory, elapsed, pixel, count)
                        },
                        initialize,
                    )
                })
            } else {
                let rgb = if ram_light.effect == Effect::Off {
                    [0; 3]
                } else {
                    ram_light.rgb
                };
                ram::restore(mode, rgb)
            };
            if result.is_err() {
                self.ram_stream = None;
            }
            self.pending[2] = result.is_err();
            lines.push(device_result(
                "RAM",
                result.map(|()| {
                    let transport = match self.ram_stream.as_ref() {
                        Some(stream) if stream.uses_blocks() => " · bloque SMBus",
                        Some(_) => " · bytes SMBus",
                        None => "",
                    };
                    format!(
                        "2 XPG · {} · #{}{}",
                        ram_light.effect.label(),
                        crate::profile::hex(animation::sample(cfg, Target::Memory, elapsed, 0, 1)),
                        transport,
                    )
                }),
            ));
        }
        let keyboard_command = targets[1].then(|| keyboard::Command::from_profile(cfg));
        let change_keyboard = keyboard_command.as_ref().is_some_and(|command| {
            command.is_err() || self.applied_keyboard.as_ref() != command.as_ref().ok()
        });
        if targets[0] || change_keyboard {
            let board_streamed = animation::streamed(board_light, cfg.sync);
            let api = (change_keyboard || !board_streamed || self.board_stream.is_none())
                .then(|| HidApi::new().map_err(|e| e.to_string()));
            let get_api = || api.as_ref().unwrap().as_ref().map_err(Clone::clone);
            if targets[0] {
                let rainbow = board_light.effect == Effect::Rainbow;
                let mode = if rainbow {
                    board::MODE_RAINBOW
                } else {
                    board::MODE_STATIC
                };
                let result = if board_streamed {
                    if self.board_stream.is_none() {
                        get_api()
                            .and_then(board::Stream::open)
                            .map(|stream| self.board_stream = Some(stream))
                    } else {
                        Ok(())
                    }
                    .and_then(|()| {
                        self.board_stream.as_mut().unwrap().paint(|pixel, count| {
                            animation::sample(cfg, Target::Board, elapsed, pixel, count)
                        })
                    })
                    .map(|()| {
                        format!(
                            "{} · #{}",
                            board_light.effect.label(),
                            crate::profile::hex(animation::sample(
                                cfg,
                                Target::Board,
                                elapsed,
                                0,
                                1
                            ))
                        )
                    })
                } else {
                    get_api()
                        .and_then(|api| {
                            board::set(
                                api,
                                mode,
                                if rainbow || board_light.effect == Effect::Off {
                                    [0; 3]
                                } else {
                                    board_light.rgb
                                },
                                save && cfg.save,
                            )
                        })
                        .map(|n| format!("{n} zonas · {}", label(board_light)))
                };
                if result.is_err() {
                    self.board_stream = None;
                }
                self.pending[0] = result.is_err();
                lines.push(device_result("Placa", result));
            }
            if let Some(command) = keyboard_command.filter(|_| change_keyboard) {
                let applied = command.as_ref().ok().copied();
                let result = command.and_then(|command| {
                    get_api().and_then(|api| {
                        if keyboard::apply(api, command)? {
                            Ok(keyboard_label(cfg))
                        } else {
                            Err("pendiente de conexión por cable".into())
                        }
                    })
                });
                self.pending[1] = result.is_err();
                if result.is_ok() {
                    self.applied_keyboard = applied;
                }
                lines.push(device_result("Teclado", result));
            } else if targets[1] {
                lines.push(device_result("Teclado", Ok(keyboard_label(cfg))));
            }
        }
        if !cfg.ram && targets[2] {
            lines.push(device_result("RAM", Ok("control desactivado".into())));
        }
        self.retry = self
            .pending
            .into_iter()
            .any(|p| p)
            .then(|| Instant::now() + Duration::from_secs(8));
        lines
    }

    fn schedule_next_step(&mut self, elapsed: Duration) {
        self.next_step = self
            .cfg
            .as_ref()
            .and_then(|cfg| animation::next_frame(cfg, elapsed))
            .zip(self.started)
            .map(|(next, start)| start + next);
    }

    fn wait_time(&self) -> Option<Duration> {
        [self.next_step, self.retry]
            .into_iter()
            .flatten()
            .min()
            .map(|at| at.saturating_duration_since(Instant::now()))
    }

    fn tick(&mut self, log: &std::path::Path) {
        let Some(cfg) = &self.cfg else {
            return;
        };
        let now = Instant::now();
        let advance = self.next_step.is_some_and(|at| now >= at);
        let elapsed = self
            .started
            .map(|start| now.saturating_duration_since(start))
            .unwrap_or_default();
        let mut targets = if self.retry.is_some_and(|at| now >= at) {
            self.pending
        } else {
            [false; 3]
        };
        if advance {
            targets[0] |= !self.pending[0] && animation::streamed(cfg.board, cfg.sync);
            targets[2] |=
                !self.pending[2] && cfg.ram && animation::streamed(cfg.memory_light(), cfg.sync);
        }
        if targets.into_iter().any(|active| active) {
            let old = self.pending;
            let retry = self.retry;
            let results = self.apply_targets(targets, false, elapsed);
            if let Some(scheduled) = self.next_step.filter(|_| advance) {
                self.timing.observe(now, scheduled, log);
            }
            // Playing healthy lights must not postpone retrying an unplugged keyboard.
            if let Some(at) = retry.filter(|at| *at > now) {
                self.retry = self.retry.map(|next| next.min(at));
            }
            if old != self.pending {
                let _ = std::fs::write(
                    log.with_file_name("estado-perfil.log"),
                    results
                        .iter()
                        .map(|(_, detail)| detail.as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                );
            }
            if advance && self.logged_steps < self.cfg.as_ref().unwrap().steps.len() {
                let path = log.with_file_name("secuencia.log");
                let mut options = std::fs::OpenOptions::new();
                options.create(true);
                if self.logged_steps == 0 {
                    options.write(true).truncate(true);
                } else {
                    options.append(true);
                }
                if let Ok(mut out) = options.open(path) {
                    use std::io::Write;
                    let _ = writeln!(out, "+{} ms · {results:?}", elapsed.as_millis());
                }
                self.logged_steps += 1;
            }
        }
        if advance {
            self.schedule_next_step(elapsed);
        }
    }
}

fn device_result(device: &str, result: Result<String, String>) -> (bool, String) {
    match result {
        Ok(detail) => (true, format!("{device} · {detail}")),
        Err(error) => (false, format!("{device} · {error}")),
    }
}

fn label(light: Light) -> String {
    if light.effect == Effect::Rainbow {
        return light.effect.label().into();
    }
    format!(
        "{} #{}",
        light.effect.label(),
        crate::profile::hex(light.rgb)
    )
}

fn keyboard_label(cfg: &Config) -> String {
    let light = cfg.keyboard;
    if !light.effect.uses_color() || (cfg.key_multicolor && light.effect.keyboard_multicolor()) {
        return light.effect.label().into();
    }
    label(light)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_automatic_resume_reapplies() {
        assert!(event(SERVICE_CONTROL_POWEREVENT, 4).is_none());
        assert!(matches!(
            event(SERVICE_CONTROL_POWEREVENT, PBT_APMRESUMEAUTOMATIC),
            Some(Event::Resume)
        ));
        assert!(event(SERVICE_CONTROL_INTERROGATE, 0).is_none());
        assert!(matches!(event(SERVICE_CONTROL_STOP, 0), Some(Event::Stop)));
    }
}
