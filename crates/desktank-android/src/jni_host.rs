//! The JNI entry points the Kotlin shim calls (`io.github.robhannan.desktank.Native`),
//! the render thread they feed, and the logcat logger.
//!
//! The shim initializes the process before forwarding host callbacks.
//! The render thread owns the GPU device, surfaces, tank and save store.
//! `surfaceDestroyed` waits for the surface to be dropped (up to
//! [`DESTROY_WAIT`]); `tankIsTall` reads the last published shape.
//! The render thread blocks on its channel while idle
//! and wakes on the tank's existing frame schedule while drawing (20 Hz
//! simulation, frames capped at 30 fps). Autosave and local-time updates use
//! those same wakeups.

use std::collections::HashMap;
use std::ffi::CString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Mutex, Once, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use desktank_platform::local_minute;
use desktank_render::{
    Card, Gpu, GpuOptions, HudInsets, Lighting, PaletteLayout, PaletteOrientation, SettingsContent,
    SettingsEvent, SettingsKey, SettingsWindow, Tank, TankConfig, TankSurface, TourSettings,
    UiSize, wgpu,
};
use desktank_sim::tools::{Button, PaletteItem, Tool};
use desktank_sim::{EcosystemMode, TankPreset, World, scene};
use jni::errors::ThrowRuntimeExAndDefault;
use jni::objects::{Global, JClass, JObject, JString, Reference as _};
use jni::sys::{jboolean, jfloat, jint, jlong};
use jni::{Env, EnvUnowned, JValue, JavaVM, jni_sig, jni_str};
use log::{Level, LevelFilter};
use ndk::native_window::NativeWindow;

use crate::brush::Brush;
use crate::palette_ui::{self, Action, PaletteUi, Preview};
use crate::persist::{
    BEFORE_PRESET_CHANGE, BEFORE_SCALE_CHANGE, BEFORE_SHAPE_CHANGE, Persistence, preset_world,
    start_world,
};
use crate::reply::{IntReply, Parked};
use crate::settings::{self, DebugOverlays, ModalAction, ModalTouch};
use crate::touch::{Admission, EdgeFilter, StrokeStart, Touch, TouchAction, TouchEvent};
use crate::{
    CellScale, Drawable, Event, Grid, HostId, HostKind, Hosts, ROTATION_GRACE, SEED, TankShape,
    TourPrefs, backend_order, can_draw, log_enabled, log_override, tour_seed,
};

/// Logcat tag for everything this crate logs, wgpu's lines included.
const TAG: &str = "DeskTank";

/// System property that forces a backend (`vulkan` or `gl`) for testing.
const BACKEND_PROPERTY: &str = "debug.desktank.backend";

/// System property that sets the log level for every crate.
const LOG_PROPERTY: &str = "debug.desktank.log";

/// Longest `surfaceDestroyed` waits for the render thread to let go of the
/// surface: well under the 5 s input-dispatch ANR, and longer than device
/// creation (up to about 450 ms on the devices tried).
/// A draw this slow is logged.
const SLOW_FRAME: Duration = Duration::from_millis(500);
const DESTROY_WAIT: Duration = Duration::from_secs(2);

/// The render thread's inbox; spawned on the first callback.
static RENDER: Mutex<Option<Sender<Command>>> = Mutex::new(None);
static SETTINGS: OnceLock<Settings> = OnceLock::new();
/// The Activity can start with Wide while the render thread loads the save.
static TANK_IS_TALL: AtomicBool = AtomicBool::new(false);
/// Lets the UI thread decide whether to consume a key without waiting for
/// an in-flight draw. Each open has its own flag so a late close cannot
/// clear a newer window, even for the same Activity.
static OPEN_SETTINGS: Mutex<Option<(HostId, Arc<AtomicBool>)>> = Mutex::new(None);
/// The same for the tank-tools palette.
static OPEN_PALETTE: Mutex<Option<(HostId, Arc<AtomicBool>)>> = Mutex::new(None);

struct Settings {
    files_dir: PathBuf,
    television: bool,
    backend: Option<String>,
    scale: CellScale,
    /// Relates Android's uptime clock (`MotionEvent` timestamps) to `Instant`.
    uptime: Duration,
    epoch: Instant,
}

impl Settings {
    fn now(&self) -> Duration {
        self.uptime + self.epoch.elapsed()
    }
}

/// One callback, for the render thread.
struct Command {
    id: HostId,
    callback: Callback,
}

enum Callback {
    Lifecycle(Event),
    Created(Option<NativeWindow>),
    /// Acknowledged once the surface is dropped.
    Destroyed(SyncSender<()>),
    Touch(TouchEvent, Duration),
    HudInsets(HudInsets),
    /// The margins where the system takes swipes: touches that start there
    /// are the system's, not the tank's.
    GestureInsets(HudInsets),
    /// The Activity was destroyed: drop its gesture margins.
    ForgetGestureInsets,
    /// The saved tool (see [`palette_ui::item_spec`]), from the shim's preferences.
    Tool(Option<String>),
    /// The saved brush radius ([`palette_ui::saved_radius`]), from the shim's
    /// preferences.
    BrushRadius(Option<u32>),
    /// The active-tool badge was tapped: put the tool down.
    PutToolDown,
    /// OLED mode on or off for the shared tank.
    Oled(bool),
    Lighting(Lighting),
    /// The UI size, as the shim saved it (see [`settings::ui_size`]).
    UiSize(i32),
    EasyMode(bool),
    EcosystemMode(EcosystemMode),
    DebugOverlays(DebugOverlays),
    NewTank(Replacement, IntReply),
    /// Resolve the Activity's orientation once the save or replacement is ready.
    TankShape(Option<String>, IntReply),
    /// The Dream's tour preferences, sent just before it starts.
    Tour(TourPrefs),
    SettingsListener(Option<SettingsListener>),
    OpenSettings(SettingsContent, SettingsTicket),
    /// The new rows, and a UI size step to apply in the same command (the
    /// settings row that changed it), so one frame draws both.
    UpdateSettings(SettingsContent, Option<UiSize>),
    SettingsKey(SettingsKey),
    /// Show the tank-tools palette, at a display density.
    OpenPalette(f64, SettingsTicket),
    PaletteKey(palette_ui::Key),
    PaletteListener(Option<SettingsListener>),
    /// Back: remove the inspect card from the tank, if one is pinned.
    DismissInspect,
}

/// No scale or shape change means reuse the current world's exact dimensions.
#[derive(Clone, Copy)]
struct Replacement {
    scale: Option<CellScale>,
    shape: Option<TankShape>,
    // A queued scale from an older app version still uses the stocked starter.
    preset: Option<TankPreset>,
}

/// Builds the reply for a Java `IntConsumer`, retained until the render thread resolves the request.
fn int_reply(env: &mut Env<'_>, target: JObject<'_>) -> jni::errors::Result<IntReply> {
    let vm = env.get_java_vm()?;
    let target = env.new_global_ref(target)?;
    Ok(IntReply::new(move |value: jint| {
        let result = vm.attach_current_thread(|env| {
            env.call_method(
                &target,
                jni_str!("accept"),
                jni_sig!((int) -> void),
                &[JValue::Int(value)],
            )?;
            Ok::<_, jni::errors::Error>(())
        });
        if let Err(e) = result {
            log::warn!("could not report the tank change: {e}");
        }
    }))
}

/// A Java Consumer<String>; its local event string is scoped to the callback.
struct SettingsListener {
    vm: JavaVM,
    target: Global<JObject<'static>>,
}

impl SettingsListener {
    fn send(&self, event: &str) {
        let result = self.vm.attach_current_thread(|env| {
            let value = env.new_string(event)?;
            env.call_method(
                &self.target,
                jni_str!("accept"),
                jni_sig!((java.lang.Object) -> void),
                &[JValue::Object(value.as_ref())],
            )?;
            Ok::<_, jni::errors::Error>(())
        });
        if let Err(e) = result {
            log::warn!("could not report a settings event: {e}");
        }
    }
}

struct SettingsTicket {
    owner: HostId,
    open: Arc<AtomicBool>,
}

impl Drop for SettingsTicket {
    fn drop(&mut self) {
        self.open.store(false, Ordering::Relaxed);
    }
}

struct SettingsSession {
    ticket: SettingsTicket,
    window: SettingsWindow,
    touch: ModalTouch,
}

/// The palette over the tank. Its state is built from the tank once there
/// is one, and its image is rebuilt only when `dirty`.
struct PaletteSession {
    ticket: SettingsTicket,
    ui: Option<PaletteUi>,
    touch: ModalTouch,
    /// Display density, for the slot size.
    density: f64,
    dirty: bool,
    layout_dirty: bool,
}

fn palette_orientation(host: Drawable, television: bool) -> PaletteOrientation {
    if !television && host.size.1 > host.size.0 {
        PaletteOrientation::Vertical
    } else {
        PaletteOrientation::Horizontal
    }
}

fn focus_of(window: &SettingsWindow) -> Option<String> {
    window.focused_key().map(str::to_owned)
}

/// Logs the window's focused row if it differs from `before`.
fn log_focus_change(window: &SettingsWindow, before: Option<&str>) {
    if let Some(key) = window.focused_key()
        && before != Some(key)
    {
        log::info!("settings: focus {key}");
    }
}

fn millis(time: jlong) -> Duration {
    Duration::from_millis(u64::try_from(time).unwrap_or(0))
}

/// Posts `command` to the render thread, starting it (and the logger) on
/// first use.
fn post(command: Command) {
    init_logging();
    let mut render = RENDER.lock().unwrap_or_else(PoisonError::into_inner);
    if render.is_none() {
        let Some(settings) = SETTINGS.get() else {
            log::error!("host callback before initialization");
            return;
        };
        log::info!("DeskTank {}", desktank_build_info::VERSION);
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new()
            .name("desktank-render".to_owned())
            .spawn(move || run(&rx, settings))
        {
            Ok(_) => *render = Some(tx),
            Err(e) => {
                log::error!("could not start the render thread: {e}");
                return;
            }
        }
    }
    if let Some(tx) = render.as_ref()
        && tx.send(command).is_err()
    {
        // Only if the thread has gone, which a panic (an abort in release)
        // or a closed channel would mean.
        log::error!("the render thread has stopped");
    }
}

/// The Android display, for [`wgpu::InstanceDescriptor::display`]: wgpu 30
/// needs a display handle to create any surface (Vulkan and GLES alike).
#[derive(Debug)]
struct AndroidDisplay;

impl raw_window_handle::HasDisplayHandle for AndroidDisplay {
    fn display_handle(
        &self,
    ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        Ok(raw_window_handle::DisplayHandle::android())
    }
}

/// A host's configured surface.
struct HostSurface {
    surface: TankSurface,
    /// When the surface was created, until its first frame is logged.
    created_at: Option<Instant>,
    /// The first observation of a drawable but mismatched Activity surface.
    mismatch_since: Option<Duration>,
}

impl HostSurface {
    fn update_rotation_wait(
        &mut self,
        host: Option<Drawable>,
        shape: TankShape,
        television: bool,
        now: Duration,
    ) {
        let waiting = host.is_some_and(|h| {
            !can_draw(
                shape,
                television,
                h.kind,
                h.size,
                Duration::ZERO,
                h.multi_window,
            )
        });
        if waiting {
            self.mismatch_since.get_or_insert(now);
        } else {
            self.mismatch_since = None;
        }
    }
}

/// The render thread's state.
struct Host {
    hosts: Hosts,
    /// The instance and device, created on the first surface and kept for
    /// the process's life so later surfaces start faster.
    gpu: Option<(wgpu::Instance, Gpu)>,
    surfaces: HashMap<HostId, HostSurface>,
    /// The shared tank, initialized on the first drawable surface and kept across hosts.
    tank: Option<Tank>,
    /// The active surface host and its last applied local minute.
    last_local_minute: Option<(HostId, u16)>,
    /// The active host whose first draw has been logged.
    first_frame_logged_for: Option<HostId>,
    /// A save can determine the orientation before a drawable surface exists.
    saved_world: Option<World>,
    shape: TankShape,
    persistence: Option<Persistence>,
    /// The host and size last drawn, so a change redraws.
    drawn: Option<Drawable>,
    settings: &'static Settings,
    touch: Touch,
    brush: Option<Brush>,
    /// OLED mode (true black water and air), from the shim's saved flag; kept
    /// here because it can arrive before the tank exists.
    oled: bool,
    lighting: Lighting,
    /// The UI size (HUD scale step), likewise kept for a tank not made yet.
    ui_size: UiSize,
    /// Keep a loaded world's setting until Kotlin sends the saved preference.
    easy_mode: Option<bool>,
    /// Like `easy_mode`: a loaded Full tank keeps its chemistry until the preference arrives.
    ecosystem_mode: Option<EcosystemMode>,
    debug_overlays: DebugOverlays,
    scale: CellScale,
    /// A replacement requested before a surface has a usable size.
    pending_tank: Parked<(Replacement, IntReply)>,
    /// The tour the Dream runs (D29): from the preferences it last started
    /// with, seeded once per start so a resize doesn't restart the tour.
    dream_tour: Option<TourSettings>,
    settings_window: Option<SettingsSession>,
    settings_listeners: HashMap<HostId, SettingsListener>,
    palette: Option<PaletteSession>,
    palette_listeners: HashMap<HostId, SettingsListener>,
    /// Whether the shim was last told an inspect card is pinned, so it takes
    /// Back only while there is one to dismiss.
    inspect_pinned: bool,
    /// The tool the brush uses, kept for the next tank.
    selected: Option<PaletteItem>,
    /// The tool saved in the shim's preferences, until a tank can resolve it.
    saved_tool: Option<String>,
    /// The brush radius saved in the shim's preferences, and the last one
    /// told to it: a new tank's brush starts with it.
    saved_radius: Option<u32>,
    /// The system gesture margins of each host's surface.
    gesture_insets: HashMap<HostId, HudInsets>,
    /// The touches the margins keep from the tank.
    edge_filter: EdgeFilter,
    /// Taps on the inspect card inside a side gesture margin, which act only
    /// as they lift (see [`Admission::TapOnly`]).
    card_touch: ModalTouch,
}

/// The render thread: applies commands and draws until every sender is
/// gone (never, in practice: the inbox is static).
fn run(rx: &Receiver<Command>, settings: &'static Settings) {
    let mut host = Host::new(settings);
    let mut wake_at: Option<Duration> = None;
    loop {
        let first = match wake_at {
            // Idle: no host draws, so block until a callback arrives.
            None => match rx.recv() {
                Ok(c) => Some(c),
                Err(_) => return,
            },
            Some(at) => match rx.recv_timeout(at.saturating_sub(settings.now())) {
                Ok(c) => Some(c),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            },
        };
        if let Some(command) = first {
            host.apply(command);
            // Bound each pass so a stream of touch samples can't starve a
            // frame. Keep sample order for the slop and long-press checks.
            for command in rx.try_iter().take(127) {
                host.apply(command);
            }
        }
        wake_at = host.frame();
    }
}

impl Host {
    fn new(settings: &'static Settings) -> Self {
        let dir = &settings.files_dir;
        let mut persistence = match Persistence::open(dir, settings.now()) {
            Ok(persist) => Some(persist),
            Err(e) => {
                log::warn!("could not open the tank store under {}: {e}", dir.display());
                None
            }
        };
        let saved_world = persistence.as_mut().and_then(Persistence::load);
        let shape = saved_world.as_ref().map_or(TankShape::Wide, |world| {
            TankShape::from_grid(world.width(), world.height())
        });
        TANK_IS_TALL.store(shape == TankShape::Tall, Ordering::Relaxed);
        Self {
            hosts: Hosts::default(),
            gpu: None,
            surfaces: HashMap::new(),
            tank: None,
            last_local_minute: None,
            first_frame_logged_for: None,
            saved_world,
            shape,
            persistence,
            drawn: None,
            settings,
            touch: Touch::default(),
            brush: None,
            oled: false,
            lighting: Lighting::default(),
            ui_size: UiSize::default(),
            easy_mode: None,
            ecosystem_mode: None,
            debug_overlays: DebugOverlays::default(),
            scale: settings.scale,
            pending_tank: Parked::default(),
            dream_tour: None,
            settings_window: None,
            settings_listeners: HashMap::new(),
            palette: None,
            palette_listeners: HashMap::new(),
            inspect_pinned: false,
            selected: None,
            saved_tool: None,
            saved_radius: None,
            gesture_insets: HashMap::new(),
            edge_filter: EdgeFilter::default(),
            card_touch: ModalTouch::default(),
        }
    }

    fn active(&self, now: Duration) -> Option<Drawable> {
        self.hosts.active_if(|host| {
            self.surfaces.get(&host.id).is_some_and(|surface| {
                can_draw(
                    self.shape,
                    self.settings.television,
                    host.kind,
                    host.size,
                    surface
                        .mismatch_since
                        .map_or(Duration::ZERO, |at| now.saturating_sub(at)),
                    host.multi_window,
                )
            })
        })
    }

    #[allow(clippy::too_many_lines)] // One dispatch table for host and settings callbacks.
    fn apply(&mut self, Command { id, callback }: Command) {
        let previous = self.active(self.settings.now());
        let event = match callback {
            Callback::Touch(event, at) => {
                if let Some(host) = previous.filter(|h| h.id == id && h.kind == HostKind::App) {
                    self.touch_input(host, event, at);
                }
                return;
            }
            Callback::HudInsets(insets) => {
                self.apply_hud_insets(id, insets, previous);
                return;
            }
            Callback::Oled(enabled) => {
                self.set_display(Some(enabled), None);
                return;
            }
            Callback::Lighting(lighting) => {
                self.lighting = lighting;
                if let Some(tank) = &mut self.tank {
                    tank.set_lighting(lighting);
                }
                return;
            }
            Callback::UiSize(index) => {
                self.set_display(None, Some(settings::ui_size(index)));
                return;
            }
            Callback::EasyMode(enabled) => {
                self.set_easy_mode(enabled);
                return;
            }
            Callback::EcosystemMode(mode) => {
                self.ecosystem_mode = Some(mode);
                if let Some(tank) = &mut self.tank
                    && settings::apply_ecosystem_mode(tank.world_mut(), mode)
                    && let Some(persist) = &mut self.persistence
                {
                    persist.mark_edited();
                }
                return;
            }
            Callback::DebugOverlays(overlays) => {
                self.set_debug_overlays(overlays);
                return;
            }
            Callback::NewTank(request, reply) => {
                self.request_new_tank(id, request, reply);
                return;
            }
            Callback::TankShape(extra, reply) => {
                self.apply_tank_shape(extra.as_deref());
                reply.send(i32::from(self.shape == TankShape::Tall));
                return;
            }
            Callback::Tour(prefs) => {
                let seed = tour_seed(
                    SEED,
                    u64::try_from(self.settings.now().as_millis()).unwrap_or(0),
                );
                self.dream_tour = prefs.settings(seed);
                // Apply the new settings at the next frame.
                self.drawn = None;
                return;
            }
            palette @ (Callback::OpenPalette(..)
            | Callback::PaletteKey(_)
            | Callback::PaletteListener(_)
            | Callback::DismissInspect
            | Callback::GestureInsets(_)
            | Callback::ForgetGestureInsets
            | Callback::Tool(_)
            | Callback::BrushRadius(_)
            | Callback::PutToolDown) => {
                self.palette_command(id, palette, previous);
                return;
            }
            Callback::SettingsListener(listener) => {
                if self.is_app(id)
                    && let Some(listener) = listener
                {
                    self.settings_listeners.insert(id, listener);
                } else {
                    self.settings_listeners.remove(&id);
                }
                return;
            }
            Callback::OpenSettings(content, ticket) => {
                self.open_settings(ticket, content, previous);
                return;
            }
            Callback::UpdateSettings(content, ui_size) => {
                self.update_settings(id, content, ui_size);
                return;
            }
            Callback::SettingsKey(key) => {
                self.settings_key(id, key, previous);
                return;
            }
            Callback::Created(window) => {
                if let Some(window) = window {
                    self.surface_created(id, window);
                }
                Event::SurfaceCreated
            }
            Callback::Destroyed(done) => {
                if let Some(session) = self.settings_for(id) {
                    session.touch = ModalTouch::default();
                }
                if let Some(session) = self.palette_for(id) {
                    session.touch = ModalTouch::default();
                }
                // Release the native window before acknowledging the callback
                // or starting disk I/O.
                self.surfaces.remove(&id);
                let _ = done.send(());
                Event::SurfaceDestroyed
            }
            Callback::Lifecycle(event) => event,
        };
        self.apply_lifecycle(id, event, previous);
    }

    fn apply_hud_insets(&mut self, id: HostId, insets: HudInsets, previous: Option<Drawable>) {
        if self.hosts.update_hud_insets(id, insets) {
            self.refit_hud(id, previous);
        }
    }

    /// The area the HUD fits in: the safe area above the bottom band where
    /// the system takes swipes, so none of its touch targets sit there.
    fn hud_area(&self, id: HostId) -> HudInsets {
        crate::touch::hud_area(
            self.hosts.hud_insets(id),
            self.gesture_insets.get(&id).copied().unwrap_or_default(),
        )
    }

    /// Lays the HUD out again after its area changed.
    fn refit_hud(&mut self, id: HostId, previous: Option<Drawable>) {
        let area = self.hud_area(id);
        if let Some(active) = previous.filter(|host| host.id == id)
            && let Some(tank) = &mut self.tank
        {
            tank.set_hud_viewport(area, palette_orientation(active, self.settings.television));
        }
        if let Some(session) = self.settings_for(id) {
            session.touch = ModalTouch::default();
        }
        if let Some(session) = self.palette_for(id) {
            session.touch = ModalTouch::default();
            session.layout_dirty = true;
        }
    }

    fn touch_input(&mut self, host: Drawable, event: TouchEvent, at: Duration) {
        self.prepare_active(host);
        // Edge starts on the tank get extra time for Android to claim a
        // swipe. Side HUD targets still act on lift, and the open palette
        // only takes edge taps on its own slots and cards.
        let mut admission = Admission::Taken;
        if self.settings_for(host.id).is_none() {
            let edges = self
                .gesture_insets
                .get(&host.id)
                .copied()
                .unwrap_or_default();
            let on_hud = if let TouchEvent::Down { point, .. } = event {
                self.on_hud(host, point)
            } else {
                false
            };
            admission = self.edge_filter.admit(event, edges, host.size, on_hud);
            if admission == Admission::Ignored {
                if matches!(event, TouchEvent::Down { .. }) {
                    self.touch_actions(host.size, |touch, emit| touch.cancel_placement(emit));
                }
                return;
            }
        }
        let insets = self.hud_area(host.id);
        if let Some(session) = self.settings_for(host.id) {
            let scroll = if let TouchEvent::Down { point: (x, y), .. } = event {
                session.window.fit_in(host.size, insets);
                session.window.can_drag(x, y)
            } else {
                false
            };
            match session.touch.handle(event, scroll) {
                Some(ModalAction::Tap((x, y))) => {
                    let before = focus_of(&session.window);
                    let result = session.window.tap(x, y);
                    log_focus_change(&session.window, before.as_deref());
                    self.settings_event(host.id, result);
                }
                Some(ModalAction::Scroll(pixels)) => session.window.drag_by(pixels),
                None => {}
            }
        } else if let Some(session) = self.palette_for(host.id) {
            // A palette tap acts as it lifts, so a tap-only gesture needs nothing more.
            if !matches!(admission, Admission::Edge(_))
                && let Some(ModalAction::Tap(point)) = session.touch.handle(event, false)
            {
                self.palette_tap(host, point);
            }
        } else if admission == Admission::TapOnly {
            self.card_tap(host, event);
        } else {
            if let TouchEvent::Down { density, .. } = event
                && let Some(tank) = &mut self.tank
            {
                // The card is drawn in target pixels: a dense display needs
                // a bigger scale to read it.
                tank.set_card_min_scale(card_scale_for(density));
            }
            let start = self
                .brush
                .as_ref()
                .zip(self.tank.as_ref())
                .map_or(StrokeStart::Held, |(brush, tank)| {
                    brush.stroke_start(tank.world())
                });
            self.touch_actions(host.size, |touch, emit| {
                if let Admission::Edge(edge) = admission {
                    touch.handle_edge(event, at, start, edge, emit);
                } else {
                    touch.handle(event, at, start, emit);
                }
            });
        }
    }

    fn apply_lifecycle(&mut self, id: HostId, event: Event, previous: Option<Drawable>) {
        if let Event::SurfaceChanged { width, height } = event {
            if previous.is_some_and(|host| host.id == id && host.size != (width, height)) {
                if let Some(session) = self.settings_for(id) {
                    session.touch = ModalTouch::default();
                }
                if let Some(session) = self.palette_for(id) {
                    session.touch = ModalTouch::default();
                }
            }
            if let (Some(s), Some((_, gpu))) = (self.surfaces.get_mut(&id), &self.gpu) {
                s.surface.resize(gpu, width, height);
            }
        }
        self.hosts.handle(id, event);
        if let Event::Started(_) | Event::Stopped = event {
            log::info!("host: {event:?}");
        }
        if event == Event::Stopped {
            // The request's reply reports 0 as it drops, so nothing parks across hosts.
            drop(self.pending_tank.take_for(id));
            self.close_settings(id);
            self.settings_listeners.remove(&id);
            self.close_palette(id);
            self.palette_listeners.remove(&id);
        }
        let now = self.settings.now();
        if let Some(surface) = self.surfaces.get_mut(&id) {
            surface.update_rotation_wait(
                self.hosts.get(id).and_then(|h| h.drawable(id)),
                self.shape,
                self.settings.television,
                now,
            );
        }
        let active = self.active(now);
        if previous.map(|h| h.id) != active.map(|h| h.id) {
            self.last_local_minute = None;
            self.first_frame_logged_for = None;
            self.drawn = None;
            if let Some(old) = previous.filter(|h| h.kind == HostKind::App) {
                self.cancel_touch(old.size);
                if let Some(session) = self.settings_for(old.id) {
                    session.touch = ModalTouch::default();
                }
                self.dismiss_palette(old.id);
            }
            if active.is_none()
                && let Some(tank) = &mut self.tank
            {
                tank.pause();
            }
        }

        let save_reason = match event {
            Event::Stopped => Some("host stopped"),
            Event::SurfaceDestroyed if previous.is_some_and(|h| h.id == id) => {
                Some("active surface destroyed")
            }
            _ => None,
        };
        if let (Some(why), Some(tank), Some(persist)) =
            (save_reason, &self.tank, &mut self.persistence)
        {
            persist.save(tank.world(), why, self.settings.now());
        }
    }

    fn is_app(&self, id: HostId) -> bool {
        self.hosts.get(id).and_then(crate::Lifecycle::kind) == Some(HostKind::App)
    }

    fn settings_for(&mut self, id: HostId) -> Option<&mut SettingsSession> {
        self.settings_window
            .as_mut()
            .filter(|s| s.ticket.owner == id)
    }

    fn open_settings(
        &mut self,
        ticket: SettingsTicket,
        content: SettingsContent,
        previous: Option<Drawable>,
    ) {
        let id = ticket.owner;
        if self.is_app(id) {
            // Settings is modal: it replaces an open palette.
            self.dismiss_palette(id);
            if let Some(host) = previous.filter(|h| h.id == id) {
                self.cancel_touch(host.size);
            }
            let window = SettingsWindow::new(content);
            // The tests wait for these lines: the window's state is what
            // the host holds, however late a slow display shows it.
            log::info!("settings: open");
            log_focus_change(&window, None);
            self.settings_window = Some(SettingsSession {
                ticket,
                window,
                touch: ModalTouch::default(),
            });
        } else {
            log::warn!("settings: not opened, host {id} is not running as the app");
        }
    }

    /// Applies new Settings rows and any UI size that came with them, so
    /// the one frame that follows draws both.
    fn update_settings(&mut self, id: HostId, content: SettingsContent, ui_size: Option<UiSize>) {
        if ui_size.is_some() {
            self.set_display(None, ui_size);
        }
        if let Some(session) = self.settings_for(id) {
            let before = focus_of(&session.window);
            session.window.update(content);
            log_focus_change(&session.window, before.as_deref());
        }
    }

    fn close_settings(&mut self, id: HostId) {
        if self.settings_for(id).is_some() {
            log::info!("settings: close");
            self.settings_window = None;
            if let Some(tank) = &mut self.tank {
                tank.set_settings_frame(None);
            }
        }
    }

    fn settings_key(&mut self, id: HostId, key: SettingsKey, previous: Option<Drawable>) {
        let insets = self.hud_area(id);
        if let Some(session) = self.settings_for(id) {
            if let Some(active) = previous.filter(|h| h.id == id) {
                session.window.fit_in(active.size, insets);
            }
            let before = focus_of(&session.window);
            let event = session.window.key(key);
            log_focus_change(&session.window, before.as_deref());
            self.settings_event(id, event);
        }
    }

    fn settings_event(&mut self, id: HostId, event: SettingsEvent) {
        if event == SettingsEvent::Closed {
            self.close_settings(id);
        }
        if let Some(listener) = self.settings_listeners.get(&id)
            && let Some(message) = settings::encode(event)
        {
            listener.send(&message);
        }
    }

    fn surface_created(&mut self, id: HostId, window: NativeWindow) {
        let created_at = Instant::now();
        let (width, height) = window_size(&window);
        match self.make_surface(window, width, height) {
            Ok(surface) => {
                self.surfaces.insert(
                    id,
                    HostSurface {
                        surface,
                        created_at: Some(created_at),
                        mismatch_since: None,
                    },
                );
            }
            Err(e) => log::error!("no GPU surface: {e}"),
        }
    }

    /// Makes a wgpu surface for `window`, creating the instance and device
    /// on first use: each backend in [`backend_order`] in turn until one
    /// gives an adapter that can present to it.
    fn make_surface(
        &mut self,
        window: NativeWindow,
        width: u32,
        height: u32,
    ) -> Result<TankSurface, String> {
        if let Some((instance, gpu)) = &self.gpu {
            let surface = instance
                .create_surface(wgpu::SurfaceTarget::from_window_without_display(window))
                .map_err(|e| e.to_string())?;
            return TankSurface::new(gpu, surface, width, height).map_err(|e| e.to_string());
        }
        let property = system_property(BACKEND_PROPERTY);
        let mut errors = Vec::new();
        for &backends in backend_order(property.as_deref(), self.settings.backend.as_deref()) {
            let mut desc =
                wgpu::InstanceDescriptor::new_with_display_handle(Box::new(AndroidDisplay));
            desc.backends = backends;
            let instance = wgpu::Instance::new(desc);
            let surface = match instance.create_surface(
                wgpu::SurfaceTarget::from_window_without_display(window.clone()),
            ) {
                Ok(s) => s,
                Err(e) => {
                    errors.push(format!("{backends:?}: {e}"));
                    continue;
                }
            };
            let gpu = match pollster::block_on(Gpu::new(
                &instance,
                Some(&surface),
                GpuOptions {
                    // Full-size camera attachments can stall or corrupt frames
                    // on emulated Vulkan. Two pixels per cell retain every
                    // sprite texel and reduce the first pass on TVs.
                    compact_camera: true,
                    ..GpuOptions::default()
                },
            )) {
                Ok(gpu) => gpu,
                Err(e) => {
                    errors.push(format!("{backends:?}: {e}"));
                    continue;
                }
            };
            let info = gpu.adapter.get_info();
            log::info!(
                "adapter: backend={:?} name={:?} type={:?} driver={:?} driver_info={:?} \
                 (property {BACKEND_PROPERTY}={property:?}, preference={:?}; failed before it: {errors:?})",
                info.backend,
                info.name,
                info.device_type,
                info.driver,
                info.driver_info,
                self.settings.backend,
            );
            // wgpu's default handler panics, which aborts the app. A surface
            // Android has already destroyed (a release that outlived
            // DESTROY_WAIT) fails `configure` this way; log it instead, and
            // the next draw sees the surface lost.
            gpu.device.on_uncaptured_error(std::sync::Arc::new(|e| {
                log::error!("GPU error: {e}");
            }));
            let surface =
                TankSurface::new(&gpu, surface, width, height).map_err(|e| e.to_string())?;
            self.gpu = Some((instance, gpu));
            return Ok(surface);
        }
        Err(format!("no backend worked: {errors:?}"))
    }

    fn apply_tank_shape(&mut self, extra: Option<&str>) {
        let Some(shape) = self.shape.replacement(extra, self.settings.television) else {
            return;
        };
        if let Err(e) = self.backup_current(BEFORE_SHAPE_CHANGE) {
            log::warn!("tank shape unchanged: {e}");
            return;
        }
        self.shape = shape;
        TANK_IS_TALL.store(shape == TankShape::Tall, Ordering::Relaxed);
        self.saved_world = None;
        self.tank = None;
        self.brush = None;
        self.touch = Touch::default();
        self.drawn = None;
        self.update_rotation_wait();
    }

    fn update_rotation_wait(&mut self) {
        let now = self.settings.now();
        for (&id, surface) in &mut self.surfaces {
            surface.mismatch_since = None;
            surface.update_rotation_wait(
                self.hosts.get(id).and_then(|h| h.drawable(id)),
                self.shape,
                self.settings.television,
                now,
            );
        }
    }

    fn current_world(&self) -> Option<&World> {
        self.tank
            .as_ref()
            .map(Tank::world)
            .or(self.saved_world.as_ref())
    }

    fn backup_current(&self, name: &str) -> Result<(), String> {
        let Some(world) = self.current_world() else {
            return Ok(());
        };
        let persist = self
            .persistence
            .as_ref()
            .ok_or("the current tank has no backup store")?;
        let path = persist
            .backup_for_change(world, name)
            .map_err(|e| format!("could not back up the current tank: {e}"))?;
        log::info!("tank backup: {}", path.display());
        Ok(())
    }

    fn palette_command(&mut self, id: HostId, callback: Callback, previous: Option<Drawable>) {
        match callback {
            Callback::OpenPalette(density, ticket) => self.open_palette(ticket, density, previous),
            Callback::PaletteKey(key) => {
                if let Some(host) = previous.filter(|h| h.id == id) {
                    let orientation = palette_orientation(host, self.settings.television);
                    self.palette_input(id, |ui, world, tools| {
                        ui.key(key, world, tools, orientation)
                    });
                }
            }
            Callback::GestureInsets(insets) => {
                let before = self.hud_area(id);
                self.gesture_insets.insert(id, insets);
                if self.hud_area(id) != before {
                    self.refit_hud(id, previous);
                }
            }
            Callback::ForgetGestureInsets => {
                self.gesture_insets.remove(&id);
            }
            Callback::Tool(spec) => {
                self.saved_tool = spec;
                self.restore_tool();
            }
            Callback::BrushRadius(radius) => {
                self.saved_radius = radius;
                if let (Some(radius), Some(brush)) = (radius, &mut self.brush) {
                    brush.restore_radius(radius);
                }
            }
            Callback::PutToolDown => {
                if self.is_app(id) {
                    self.palette_action(id, Action::Select(PaletteItem::Tool(Tool::Hand)));
                }
            }
            Callback::DismissInspect => {
                if self.is_app(id)
                    && let Some(tank) = &mut self.tank
                {
                    tank.set_inspected(None);
                }
                // The shim hears of it with the next frame, as when the card
                // goes by itself.
            }
            Callback::PaletteListener(Some(listener)) if self.is_app(id) => {
                self.palette_listeners.insert(id, listener);
                // A new listener hasn't been told about a card already up,
                // or which tool is in hand.
                self.inspect_pinned = false;
                self.sync_tool(false);
            }
            _ => {
                self.palette_listeners.remove(&id);
            }
        }
    }

    fn palette_for(&mut self, id: HostId) -> Option<&mut PaletteSession> {
        self.palette.as_mut().filter(|s| s.ticket.owner == id)
    }

    fn open_palette(&mut self, ticket: SettingsTicket, density: f64, previous: Option<Drawable>) {
        let id = ticket.owner;
        // Only the Activity shows it, and not over the settings window.
        if self.is_app(id) && self.settings_window.is_none() {
            if let Some(host) = previous.filter(|h| h.id == id) {
                self.cancel_touch(host.size);
            }
            self.palette = Some(PaletteSession {
                ticket,
                ui: None,
                touch: ModalTouch::default(),
                density,
                dirty: true,
                layout_dirty: true,
            });
        }
    }

    /// Removes the palette and its card from the tank.
    fn close_palette(&mut self, id: HostId) {
        if self.palette_for(id).is_some() {
            self.palette = None;
            if let Some(tank) = &mut self.tank {
                tank.set_palette(None);
                tank.set_card(None);
            }
        }
    }

    /// Closes the host's open palette and tells Kotlin, so its menu button returns.
    fn dismiss_palette(&mut self, id: HostId) {
        if self.palette_for(id).is_some() {
            self.close_palette(id);
            self.palette_event(id, "closed");
        }
    }

    fn palette_event(&self, id: HostId, event: &str) {
        if let Some(listener) = self.palette_listeners.get(&id) {
            listener.send(event);
        }
    }

    /// Runs `input` on the open palette and applies what it asks for.
    fn palette_input(
        &mut self,
        id: HostId,
        input: impl FnOnce(&mut PaletteUi, &World, &desktank_sim::tools::Tools) -> Action,
    ) {
        let (Some(tank), Some(brush), Some(session)) = (
            self.tank.as_ref(),
            self.brush.as_ref(),
            self.palette.as_mut().filter(|s| s.ticket.owner == id),
        ) else {
            return;
        };
        let Some(ui) = &mut session.ui else { return };
        let action = input(ui, tank.world(), brush.tools());
        session.dirty = true;
        self.palette_action(id, action);
    }

    fn palette_action(&mut self, id: HostId, action: Action) {
        match action {
            Action::None => {}
            Action::Select(item) => {
                let label = if let (Some(brush), Some(tank)) = (&mut self.brush, &mut self.tank) {
                    brush.select(item, tank);
                    let (kind, name) = item.kind_and_name(tank.world());
                    log::info!("palette: selected {name} ({kind})");
                    palette_ui::item_name(item, tank.world())
                } else {
                    String::new()
                };
                self.selected = Some(item);
                self.sync_tool(true);
                // A creature or plant keeps its card visible. Other selections
                // close the palette and show their names in a brief message.
                if Card::of(item).is_none() {
                    self.close_palette(id);
                    self.palette_event(id, &format!("selected\t{label}"));
                }
            }
            Action::Morph(morph) => {
                if let (Some(brush), Some(tank)) = (&mut self.brush, &self.tank)
                    && brush.pick_morph(tank.world(), morph)
                {
                    log::info!("palette: morph {morph:?}");
                    // The badge wears the picked morph.
                    self.sync_tool(false);
                }
            }
            Action::Size(step) => {
                if let Some(brush) = &mut self.brush {
                    brush.step_size(step);
                }
                self.save_radius();
            }
            Action::Settings => {
                self.close_palette(id);
                self.palette_event(id, "settings");
            }
            Action::Close => {
                self.close_palette(id);
                self.palette_event(id, "closed");
            }
        }
    }

    /// Whether `point` is on one of the HUD's touch targets drawn in the
    /// surface: the open palette and its card, or else the inspect card.
    /// (The menu button and the tool badge are the shim's own views.)
    fn on_hud(&mut self, host: Drawable, (x, y): (f64, f64)) -> bool {
        let palette = self.palette_for(host.id).is_some();
        let Some(tank) = &self.tank else { return false };
        if palette {
            tank.palette_layout(host.size)
                .is_some_and(|layout| layout.contains(x, y))
                || tank
                    .card_layout(host.size)
                    .is_some_and(|card| card.contains(x, y))
        } else {
            tank.inspect_layout(host.size)
                .is_some_and(|card| card.contains(x, y))
        }
    }

    /// A tap-only gesture on the inspect card: a tap that lifts on the card
    /// turns its page, as any tap there does. Nothing else acts, so a swipe
    /// the system claims leaves the card as it was.
    fn card_tap(&mut self, host: Drawable, event: TouchEvent) {
        let Some(ModalAction::Tap((x, y))) = self.card_touch.handle(event, false) else {
            return;
        };
        let on_card = self
            .tank
            .as_ref()
            .and_then(|tank| tank.inspect_layout(host.size))
            .is_some_and(|card| card.contains(x, y));
        if on_card {
            self.touch_actions(host.size, |_, emit| {
                emit(TouchAction::Press(Button::Primary, (x, y)));
                emit(TouchAction::Release(Button::Primary));
                emit(TouchAction::Leave);
            });
        }
    }

    /// A tap at `point`: a slot does what it shows, the palette's own
    /// background and the card do nothing, and the tank around them closes
    /// the palette without painting.
    fn palette_tap(&mut self, host: Drawable, point: (f64, f64)) {
        let Some(tank) = &self.tank else { return };
        // Not yet drawn: the tap is for nothing we can see.
        let Some(layout) = tank.palette_layout(host.size) else {
            return;
        };
        let over_card = tank
            .card_layout(host.size)
            .is_some_and(|c| c.contains(point.0, point.1));
        match layout.hit(point.0, point.1) {
            Some(hit) => {
                self.palette_input(host.id, |ui, world, tools| ui.tap(hit, world, tools));
            }
            None if over_card || layout.contains(point.0, point.1) => {}
            None => self.palette_action(host.id, Action::Close),
        }
    }

    /// Shows the open palette (and its card) on the tank, rebuilding its
    /// image only if it changed, and hides them otherwise.
    fn sync_palette(&mut self, active: Drawable) {
        let (Some(tank), Some(brush)) = (&mut self.tank, &self.brush) else {
            return;
        };
        let Some(session) = self
            .palette
            .as_mut()
            .filter(|s| s.ticket.owner == active.id)
        else {
            return;
        };
        let ui = session.ui.get_or_insert_with(|| {
            PaletteUi::new(tank.world(), brush.tools(), self.settings.television)
        });
        if session.dirty {
            let (palette, preview) = ui.view(tank.world(), brush.tools());
            tank.set_palette_scale(palette_ui::preferred_scale(session.density));
            tank.set_palette(Some(palette));
            match preview {
                Some(Preview::Species(card, caption)) => {
                    tank.set_card_content(Some(card), caption.as_deref());
                }
                Some(Preview::Label(label)) => tank.set_card_content(None, Some(&label)),
                None => tank.set_card(None),
            }
            session.dirty = false;
            session.layout_dirty = true;
        }
        if session.layout_dirty {
            session.layout_dirty = false;
            // Tests (and anyone tapping by position) read where the slots are.
            if let Some(l) = tank.palette_layout(active.size) {
                log::info!(
                    "palette: layout origin={},{} scale={} tabs={} subs={} items={} morphs={} size={} settings={} portrait={} slot={} pitch={} density={:.3}",
                    l.origin.0,
                    l.origin.1,
                    l.scale,
                    l.tabs,
                    l.subs,
                    l.items,
                    l.morphs,
                    u8::from(l.size),
                    u8::from(l.settings),
                    u8::from(l.orientation == PaletteOrientation::Vertical),
                    PaletteLayout::SLOT,
                    PaletteLayout::PITCH,
                    session.density,
                );
            }
        }
    }

    /// Tells the shim when the inspect card goes up or away (a tap, Back,
    /// or its creature leaving), so it takes Back only while one is pinned.
    fn report_inspect(&mut self, id: HostId) {
        let pinned = self
            .tank
            .as_ref()
            .is_some_and(|tank| tank.inspected().is_some());
        if pinned != self.inspect_pinned {
            self.inspect_pinned = pinned;
            self.palette_event(id, if pinned { "pinned" } else { "unpinned" });
        }
    }

    /// Keeps the saved OLED flag and UI size (either may arrive before the
    /// tank exists) and applies what changed to the tank.
    fn set_display(&mut self, oled: Option<bool>, ui_size: Option<UiSize>) {
        self.oled = oled.unwrap_or(self.oled);
        self.ui_size = ui_size.unwrap_or(self.ui_size);
        if let Some(tank) = &mut self.tank {
            tank.set_oled(self.oled);
            tank.set_ui_size(self.ui_size);
        }
    }

    fn set_easy_mode(&mut self, enabled: bool) {
        self.easy_mode = Some(enabled);
        if let Some(tank) = &mut self.tank
            && tank.world().easy_mode() != enabled
        {
            tank.world_mut().set_easy_mode(enabled);
            if let Some(persist) = &mut self.persistence {
                persist.mark_edited();
            }
        }
    }

    fn set_debug_overlays(&mut self, overlays: DebugOverlays) {
        self.debug_overlays = overlays;
        // A tank without a prepared host picks up the preferences in prepare_active.
        if let (Some(host), Some(tank)) = (self.drawn, &mut self.tank) {
            overlays.apply(tank, host.kind);
        }
    }

    fn request_new_tank(&mut self, id: HostId, request: Replacement, reply: IntReply) {
        // A newer request supersedes a parked one, whose reply reports 0 as it drops.
        drop(self.pending_tank.clear());
        let size = self.hosts.get(id).and_then(crate::Lifecycle::surface_size);
        if let Some(size) = size.filter(|_| self.surfaces.contains_key(&id)) {
            self.apply_new_tank(size, request, reply);
        } else {
            self.pending_tank.park(id, (request, reply));
        }
    }

    fn apply_new_tank(&mut self, size: (u32, u32), request: Replacement, reply: IntReply) {
        match self.replace_tank(size, &request) {
            Ok(()) => reply.send(1),
            Err(e) => {
                log::warn!("new tank refused: {e}");
                reply.send(0);
            }
        }
    }

    fn replace_tank(&mut self, size: (u32, u32), request: &Replacement) -> Result<(), String> {
        let scale = request.scale.unwrap_or(self.scale);
        let shape = request.shape.unwrap_or(self.shape);
        let grid = self.grid(size, scale, shape);
        let current = self.current_world();
        let easy_mode = self.easy_mode.or_else(|| current.map(World::easy_mode));
        let mut world = if let Some(preset) = request.preset {
            let (width, height) = if request.scale.is_none() && request.shape.is_none() {
                current.map_or((grid.cells.0 as usize, grid.cells.1 as usize), |world| {
                    (world.width(), world.height())
                })
            } else {
                (grid.cells.0 as usize, grid.cells.1 as usize)
            };
            preset_world(preset, (width, height), current, easy_mode).map_err(|e| e.to_string())?
        } else {
            let mut world = start_world(None, grid).map_err(|e| e.to_string())?;
            world.set_easy_mode(easy_mode.unwrap_or_default());
            world
        };
        if let Some(mode) = self
            .ecosystem_mode
            .or_else(|| current.map(World::ecosystem_mode))
        {
            settings::apply_ecosystem_mode(&mut world, mode);
        }
        let backup = if request.shape.is_some() {
            BEFORE_SHAPE_CHANGE
        } else if request.scale.is_some() {
            BEFORE_SCALE_CHANGE
        } else {
            BEFORE_PRESET_CHANGE
        };
        self.backup_current(backup)?;
        self.persistence
            .as_mut()
            .ok_or("the current tank has no save store")?
            .save_replacement(&world, self.settings.now())
            .map_err(|e| format!("could not save the new tank: {e}"))?;
        if let Some(preset) = request.preset {
            log::info!(
                "tank preset: {} ({}x{} cells)",
                preset.id(),
                world.width(),
                world.height()
            );
        }
        let previous_shape = self.shape;
        self.scale = scale;
        self.saved_world = None;
        self.install_world(world);
        if self.shape != previous_shape {
            self.update_rotation_wait();
        }
        Ok(())
    }

    fn grid(&self, size: (u32, u32), scale: CellScale, shape: TankShape) -> Grid {
        if self.settings.television {
            scale.tv_grid(size)
        } else {
            shape.phone_grid(size, scale)
        }
    }

    fn init_tank(&mut self, id: HostId, size: (u32, u32)) {
        if let Some((request, reply)) = self.pending_tank.take_for(id) {
            self.apply_new_tank(size, request, reply);
        }
        if self.tank.is_some() {
            return;
        }
        let grid = self.grid(size, self.scale, self.shape);
        let saved = self.saved_world.take();
        let new_phone_tank = saved.is_none() && !self.settings.television;
        match start_world(saved, grid) {
            Ok(mut world) => {
                if let Some(enabled) = self.easy_mode
                    && world.easy_mode() != enabled
                {
                    world.set_easy_mode(enabled);
                    if let Some(persist) = &mut self.persistence {
                        persist.mark_edited();
                    }
                }
                if let Some(mode) = self.ecosystem_mode
                    && settings::apply_ecosystem_mode(&mut world, mode)
                    && let Some(persist) = &mut self.persistence
                {
                    persist.mark_edited();
                }
                if new_phone_tank && let Some(persist) = &mut self.persistence {
                    // Persist the new grid before drawing it. Two different
                    // worlds can start at the same tick.
                    persist.mark_edited();
                    persist.save(&world, "new tank", self.settings.now());
                }
                self.install_world(world);
            }
            Err(e) => log::error!("no tank: {e}"),
        }
    }

    fn install_world(&mut self, world: World) {
        self.shape = TankShape::from_grid(world.width(), world.height());
        TANK_IS_TALL.store(self.shape == TankShape::Tall, Ordering::Relaxed);
        self.brush = match scene::material(&world, "sand") {
            Ok(sand) => {
                let mut brush = Brush::new(sand);
                if let Some(radius) = self.saved_radius {
                    brush.restore_radius(radius);
                }
                Some(brush)
            }
            Err(e) => {
                log::error!("touch tools unavailable: {e}");
                None
            }
        };
        let mut tank = Tank::new(world, TankConfig::default());
        tank.set_oled(self.oled);
        tank.set_lighting(self.lighting);
        tank.set_ui_size(self.ui_size);
        if let Some(old) = &mut self.tank {
            // Live scale changes keep the device and surface. Reuse the
            // renderer to resize only grid-dependent textures and avoid
            // the static sprite atlas reupload that crashes SwiftShader.
            tank.take_gpu(old);
        }
        self.tank = Some(tank);
        self.last_local_minute = None;
        self.touch = Touch::default();
        self.drawn = None;
        self.selected = self.selected.or_else(|| self.starting_tool());
        if let (Some(item), Some(brush), Some(tank)) =
            (self.selected, &mut self.brush, &mut self.tank)
        {
            brush.select(item, tank);
        }
        self.sync_tool(false);
        // The new tank has no palette over it.
        if let Some(id) = self.palette.as_ref().map(|s| s.ticket.owner) {
            self.close_palette(id);
            self.palette_event(id, "closed");
        }
    }

    /// The tool a tank starts with: the saved one if the world still offers
    /// it, else none on a phone (nothing on screen changes until a tool is
    /// picked) and the pour brush on a TV.
    fn starting_tool(&self) -> Option<PaletteItem> {
        let world = self.tank.as_ref()?.world();
        self.saved_tool
            .as_deref()
            .and_then(|spec| palette_ui::find_item(world, spec))
            .or_else(|| (!self.settings.television).then_some(PaletteItem::Tool(Tool::Hand)))
    }

    /// Selects the tool the shim saved, once there is a tank to resolve it.
    fn restore_tool(&mut self) {
        let (Some(tank), Some(brush)) = (&mut self.tank, &mut self.brush) else {
            return;
        };
        let Some(item) = self
            .saved_tool
            .as_deref()
            .and_then(|spec| palette_ui::find_item(tank.world(), spec))
        else {
            return;
        };
        if brush.selected() != item {
            brush.select(item, tank);
            self.selected = Some(item);
            self.drawn = None;
        }
        self.sync_tool(false);
    }

    /// Tells the shim which tool is active, so it draws the badge. `chosen`:
    /// the player picked it just now, so the shim saves it.
    fn sync_tool(&self, chosen: bool) {
        if let (Some(brush), Some(tank)) = (&self.brush, &self.tank) {
            let event =
                palette_ui::tool_event(tank.world(), brush.tools(), brush.selected(), chosen);
            for listener in self.palette_listeners.values() {
                listener.send(&event);
            }
        }
    }

    fn cancel_touch(&mut self, size: (u32, u32)) {
        self.edge_filter = EdgeFilter::default();
        self.card_touch = ModalTouch::default();
        self.touch_actions(size, |touch, emit| touch.cancel(emit));
    }

    fn touch_actions(
        &mut self,
        size: (u32, u32),
        generate: impl FnOnce(&mut Touch, &mut dyn FnMut(crate::touch::TouchAction)),
    ) {
        if let (Some(brush), Some(tank)) = (&mut self.brush, &mut self.tank) {
            let mut edited = false;
            generate(&mut self.touch, &mut |action| {
                edited |= brush.apply(action, tank, size);
            });
            if edited && let Some(persist) = &mut self.persistence {
                persist.mark_edited();
            }
        }
        // A pinch resizes the brush: tell the shim once it ends.
        self.save_radius();
    }

    /// Tells the shim the brush radius if it has changed, so it saves it.
    fn save_radius(&mut self) {
        let Some(radius) = self.brush.as_mut().and_then(Brush::radius_to_save) else {
            return;
        };
        self.saved_radius = Some(radius);
        log::info!("brush: radius {radius}");
        let event = palette_ui::brush_event(radius);
        for listener in self.palette_listeners.values() {
            listener.send(&event);
        }
    }

    /// Advances and draws the active host's tank. Returns the next wake
    /// time, or `None` to idle until a callback.
    fn frame(&mut self) -> Option<Duration> {
        let now = self.settings.now();
        let rotation_wake = self
            .surfaces
            .values()
            .filter_map(|surface| surface.mismatch_since.map(|start| start + ROTATION_GRACE))
            .filter(|&deadline| deadline > now)
            .min();
        let Some(active) = self.active(now) else {
            self.last_local_minute = None;
            self.first_frame_logged_for = None;
            return rotation_wake;
        };
        self.prepare_active(active);
        let now = self.settings.now();
        let insets = self.hud_area(active.id);
        let settings = if active.kind == HostKind::App {
            if let Some(session) = self.settings_for(active.id) {
                session.window.frame_in(active.size, insets)
            } else {
                self.touch_actions(active.size, |touch, emit| touch.advance(now, emit));
                None
            }
        } else {
            None
        };
        if let Some(tank) = &mut self.tank {
            tank.set_settings_frame(settings);
        }
        if active.kind == HostKind::App {
            self.sync_palette(active);
        }
        let wake_at = self.draw_active(active, now);
        if active.kind == HostKind::App {
            self.report_inspect(active.id);
        }
        if wake_at.is_none() {
            // A draw failed; let another drawable host take over if present.
            self.cancel_touch(active.size);
            if let Some(session) = self.settings_for(active.id) {
                session.touch = ModalTouch::default();
            }
            self.drawn = None;
            if let Some(tank) = &mut self.tank {
                tank.pause();
            }
            return self
                .active(now)
                .filter(|h| h.id != active.id)
                .map(|_| now)
                .or(rotation_wake);
        }
        wake_at
            .into_iter()
            .chain(self.touch.deadline())
            .chain(rotation_wake)
            .min()
    }

    fn prepare_active(&mut self, active: Drawable) {
        if self.drawn == Some(active) {
            return;
        }
        if let Some(old) = self
            .drawn
            .filter(|h| h.id != active.id && h.kind == HostKind::App)
        {
            self.cancel_touch(old.size);
        }
        self.init_tank(active.id, active.size);
        let insets = self.hud_area(active.id);
        let Some(tank) = &mut self.tank else {
            return;
        };
        let dream = active.kind == HostKind::Dream;
        let fallback =
            !self.settings.television && !dream && !self.shape.matches_surface(active.size);
        if fallback {
            let (w, h) = active.size;
            let reason = if active.multi_window {
                "multi-window"
            } else {
                "rotation grace elapsed"
            };
            log::info!(
                "Activity orientation fallback: {:?} tank covers {w}x{h} ({reason})",
                self.shape
            );
        }
        // The Dream has no touches: a card pinned in the Activity isn't its
        // to show (its tour card is its own).
        if dream && self.drawn.is_some_and(|old| old.kind == HostKind::App) {
            tank.set_inspected(None);
        }
        tank.set_saver_mode(dream);
        self.debug_overlays.apply(tank, active.kind);
        tank.set_target_size(active.size);
        tank.set_hud_viewport(
            insets,
            palette_orientation(active, self.settings.television),
        );
        tank.set_cover_on_shape_mismatch(fallback || (dream && !self.settings.television));
        tank.set_tour(self.dream_tour.filter(|_| dream));
        tank.invalidate();
        self.drawn = Some(active);
        if let Some(session) = self.palette_for(active.id) {
            session.layout_dirty = true;
        }
    }

    fn draw_active(&mut self, active: Drawable, now: Duration) -> Option<Duration> {
        let tank = self.tank.as_mut()?;
        let (_, gpu) = self.gpu.as_ref()?;
        let s = self.surfaces.get_mut(&active.id)?;
        if let Some(minute) = local_minute()
            && self.last_local_minute != Some((active.id, minute))
        {
            tank.update_local_time(minute);
            self.last_local_minute = Some((active.id, minute));
        }
        let request = tank.tick(now);
        if active.kind == HostKind::App
            && let Some(brush) = &mut self.brush
            && brush.hold(tank.world_mut(), request.sim_ticks)
            && let Some(persist) = &mut self.persistence
        {
            persist.mark_edited();
        }
        if request.redraw {
            let started = Instant::now();
            let drawn = tank.draw(gpu, &s.surface);
            let took = started.elapsed();
            // Software GPUs can take seconds a frame; say so, since a late
            // frame looks like a missing one.
            if took >= SLOW_FRAME {
                log::info!("draw: slow frame, {} ms", took.as_millis());
            }
            match drawn {
                Ok(true) => {
                    if s.created_at.is_some() || self.first_frame_logged_for != Some(active.id) {
                        self.first_frame_logged_for = Some(active.id);
                        let surface_age = s.created_at.take().map_or_else(String::new, |created| {
                            format!(
                                ", {} ms after surfaceCreated",
                                created.elapsed().as_millis()
                            )
                        });
                        let (w, h) = s.surface.size();
                        let camera = if tank.camera().is_some() { "on" } else { "off" };
                        log::info!(
                            "first frame {w}x{h} {:?} at {}x{surface_age} \
                             (the draw took {} ms, host {:?}, camera {camera}, tank minute {})",
                            s.surface.format(),
                            tank.layout((w, h)).scale,
                            took.as_millis(),
                            active.kind,
                            tank.time_of_day(),
                        );
                    }
                }
                // Outdated, lost or busy: the frame stays wanted and the
                // next tick tries again.
                Ok(false) => {}
                Err(e) => {
                    // A validation error, not a transient: drop the surface
                    // rather than retry it every tick.
                    log::error!("draw failed, dropping the surface: {e}");
                    self.surfaces.remove(&active.id);
                    return None;
                }
            }
        }
        if let Some(persist) = &mut self.persistence {
            persist.autosave(tank.world(), self.settings.now());
        }
        Some(request.wake_at)
    }
}

/// The minimum scale for cards at `density` device pixels per dp: one card
/// pixel per dp, like the palette's slots.
fn card_scale_for(density: f64) -> u32 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 1 to a few dozen
    {
        density.ceil().clamp(1.0, 32.0) as u32
    }
}

fn window_size(window: &NativeWindow) -> (u32, u32) {
    let side = |v: i32| u32::try_from(v).unwrap_or(0);
    (side(window.width()), side(window.height()))
}

fn system_property(name: &str) -> Option<String> {
    android_system_properties::AndroidSystemProperties::new()
        .get(name)
        .filter(|p| !p.is_empty())
}

/// `Native.init(path, television, uptimeMs, backend, scale)`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_init<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    path: JString<'local>,
    television: jboolean,
    uptime_ms: jlong,
    backend: JString<'local>,
    scale: jint,
) {
    let epoch = Instant::now();
    env.with_env(|env| -> jni::errors::Result<()> {
        let settings = Settings {
            files_dir: PathBuf::from(path.try_to_string(env)?),
            television,
            backend: (!backend.is_null())
                .then(|| backend.try_to_string(env))
                .transpose()?,
            scale: CellScale::from_pref(scale).unwrap_or_default(),
            uptime: millis(uptime_ms),
            epoch,
        };
        let _ = SETTINGS.set(settings);
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>();
}

/// `Native.openPalette(id, density)`: shows the tank-tools palette over the
/// tank. `density` is the display's pixels per dp.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_openPalette<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    density: jfloat,
) {
    env.with_env(|_| -> jni::errors::Result<()> {
        let mut active = OPEN_PALETTE.lock().unwrap_or_else(PoisonError::into_inner);
        let open = Arc::new(AtomicBool::new(true));
        *active = Some((id, Arc::clone(&open)));
        let ticket = SettingsTicket { owner: id, open };
        post(Command {
            id,
            callback: Callback::OpenPalette(f64::from(density), ticket),
        });
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>();
}

/// `Native.paletteKey(id, keyCode)`: true if the open palette takes this
/// Android key-down event.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_paletteKey<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    key_code: jint,
) -> jboolean {
    env.with_env(|_| -> jni::errors::Result<jboolean> {
        let Some(key) = palette_ui::key(key_code) else {
            return Ok(false);
        };
        let active = OPEN_PALETTE.lock().unwrap_or_else(PoisonError::into_inner);
        let consumed = active
            .as_ref()
            .is_some_and(|(owner, open)| *owner == id && open.load(Ordering::Relaxed));
        if consumed {
            post(Command {
                id,
                callback: Callback::PaletteKey(key),
            });
        }
        Ok(consumed)
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// `Native.setPaletteListener(id, listener)`; null clears the listener.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_setPaletteListener<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    listener: JObject<'local>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let listener = if listener.is_null() {
            None
        } else {
            Some(SettingsListener {
                vm: env.get_java_vm()?,
                target: env.new_global_ref(listener)?,
            })
        };
        post(Command {
            id,
            callback: Callback::PaletteListener(listener),
        });
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>();
}

/// `Native.dismissInspect(id)`: Back removes the pinned inspect card.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_dismissInspect<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
) {
    forward(&mut env, id, Callback::DismissInspect);
}

/// `Native.tankPresets()`: `id\tname\tdescription` lines for [`TankPreset::ALL`].
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_tankPresets<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
) -> jni::sys::jstring {
    env.with_env(|env| -> jni::errors::Result<jni::sys::jstring> {
        Ok(env.new_string(crate::preset_spec())?.into_raw())
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// `Native.newTank(id, scale, shape, preset, resolved)` waits for a surface if necessary.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_newTank<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    scale: jint,
    shape: jint,
    preset: JString<'local>,
    resolved: JObject<'local>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let reply = int_reply(env, resolved)?;
        let shape = match shape {
            -1 => None,
            0 | 1 if SETTINGS.get().is_some_and(|settings| !settings.television) => {
                Some(if shape == 0 {
                    TankShape::Wide
                } else {
                    TankShape::Tall
                })
            }
            _ => {
                reply.send(0);
                return Ok(());
            }
        };
        let request = Replacement {
            scale: CellScale::from_pref(scale),
            shape,
            preset: if preset.is_null() {
                None
            } else {
                let Some(preset) = TankPreset::from_id(&preset.try_to_string(env)?) else {
                    reply.send(0);
                    return Ok(());
                };
                Some(preset)
            },
        };
        if (scale != -1 && request.scale.is_none())
            || (request.preset.is_none() && (request.scale.is_none() || request.shape.is_some()))
        {
            reply.send(0);
            return Ok(());
        }
        post(Command {
            id,
            callback: Callback::NewTank(request, reply),
        });
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>();
}

/// `Native.tankIsTall(id, requested, resolved)` (the extra is absent on relaunch).
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_tankIsTall<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    requested: JString<'local>,
    resolved: JObject<'local>,
) -> jboolean {
    env.with_env(|env| -> jni::errors::Result<jboolean> {
        if SETTINGS.get().is_some_and(|settings| settings.television) {
            return Ok(false);
        }
        let extra = (!requested.is_null())
            .then(|| requested.try_to_string(env))
            .transpose()?;
        post(Command {
            id,
            callback: Callback::TankShape(extra, int_reply(env, resolved)?),
        });
        Ok(TANK_IS_TALL.load(Ordering::Relaxed))
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// `Native.surfaceCreated(id, Surface)`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_surfaceCreated<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    surface: JObject<'local>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        // SAFETY: `env` is this native call's JNIEnv, valid on this thread for
        // the call, and `surface` is the `android.view.Surface` the shim
        // passed (a live local reference for the call). ndk's `JNIEnv` is
        // jni-sys 0.3's, the same C struct as jni 0.22's, so the cast only
        // changes the Rust type. The returned window holds its own reference
        // (`ANativeWindow_fromSurface` acquires one), so it outlives `surface`
        // and may move to the render thread (`NativeWindow` is `Send`).
        let window =
            unsafe { NativeWindow::from_surface(env.get_raw().cast(), surface.as_raw().cast()) };
        if window.is_none() {
            init_logging();
            log::error!("surfaceCreated: no ANativeWindow for the Surface");
        }
        post(Command {
            id,
            callback: Callback::Created(window),
        });
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>();
}

/// `Native.surfaceChanged(id, width, height)`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_surfaceChanged<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    width: jint,
    height: jint,
) {
    let side = |v: jint| u32::try_from(v).unwrap_or(0);
    forward(
        &mut env,
        id,
        Callback::Lifecycle(Event::SurfaceChanged {
            width: side(width),
            height: side(height),
        }),
    );
}

/// `Native.hudInsets(id, left, top, right, bottom)`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_hudInsets<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    left: jint,
    top: jint,
    right: jint,
    bottom: jint,
) {
    let side = |v: jint| u32::try_from(v).unwrap_or(0);
    forward(
        &mut env,
        id,
        Callback::HudInsets(HudInsets {
            left: side(left),
            top: side(top),
            right: side(right),
            bottom: side(bottom),
        }),
    );
}

/// `Native.gestureInsets(id, left, top, right, bottom, density)`: the
/// margins where the system takes swipes, in surface pixels, at `density`
/// pixels per dp.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_gestureInsets<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    left: jint,
    top: jint,
    right: jint,
    bottom: jint,
    density: jfloat,
) {
    let side = |v: jint| u32::try_from(v).unwrap_or(0);
    let insets = HudInsets {
        left: side(left),
        top: side(top),
        right: side(right),
        bottom: side(bottom),
    };
    forward(
        &mut env,
        id,
        Callback::GestureInsets(crate::touch::gesture_margins(insets, f64::from(density))),
    );
}

/// `Native.forgetGestureInsets(id)`: the Activity is destroyed, so its
/// token's margins are dropped rather than kept for the life of the process.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_forgetGestureInsets<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
) {
    forward(&mut env, id, Callback::ForgetGestureInsets);
}

/// `Native.setTool(id, spec)`: the tool the shim saved (null: none saved).
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_setTool<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    spec: JString<'local>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let spec = (!spec.is_null())
            .then(|| spec.try_to_string(env))
            .transpose()?;
        post(Command {
            id,
            callback: Callback::Tool(spec),
        });
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>();
}

/// `Native.setBrushRadius(id, radius)`: the brush radius the shim saved
/// (negative: none saved).
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_setBrushRadius<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    radius: jint,
) {
    forward(
        &mut env,
        id,
        Callback::BrushRadius(palette_ui::saved_radius(radius)),
    );
}

/// `Native.putToolDown(id)`: the badge was tapped; select no tool.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_putToolDown<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
) {
    forward(&mut env, id, Callback::PutToolDown);
}

/// `Native.surfaceDestroyed(id)`: returns once the render thread has
/// dropped the surface (or after [`DESTROY_WAIT`]).
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_surfaceDestroyed<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
) {
    let (done, dropped) = mpsc::sync_channel(1);
    forward(&mut env, id, Callback::Destroyed(done));
    // A disconnect means the render thread is gone, and its surfaces
    // with it.
    if let Err(RecvTimeoutError::Timeout) = dropped.recv_timeout(DESTROY_WAIT) {
        log::error!("surfaceDestroyed: the render thread didn't release the surface in time");
    }
}

/// `Native.started(id, app, tour, tourCard)`. The Dream passes its tour
/// preferences; the Activity's are ignored.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_started<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    app: jboolean,
    tour: jboolean,
    tour_card: jboolean,
) {
    let kind = if app { HostKind::App } else { HostKind::Dream };
    if !app {
        let prefs = TourPrefs {
            tour,
            card: tour_card,
        };
        forward(&mut env, id, Callback::Tour(prefs));
    }
    forward(&mut env, id, Callback::Lifecycle(Event::Started(kind)));
}

/// `Native.stopped(id)`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_stopped<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
) {
    forward(&mut env, id, Callback::Lifecycle(Event::Stopped));
}

/// `Native.multiWindowMode(id, enabled)`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_multiWindowMode<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    enabled: jboolean,
) {
    forward(
        &mut env,
        id,
        Callback::Lifecycle(Event::MultiWindowMode(enabled)),
    );
}

/// `Native.setOled(id, enabled)`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_setOled<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    enabled: jboolean,
) {
    forward(&mut env, id, Callback::Oled(enabled));
}

/// `Native.setLighting(id, name)`: the saved render-only lighting mode.
// SAFETY: The package-qualified symbol and JNI argument types match Native.kt.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_setLighting<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    name: JString<'local>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let name = name.try_to_string(env)?;
        post(Command {
            id,
            callback: Callback::Lighting(Lighting::from_name(&name).unwrap_or_default()),
        });
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>();
}

/// `Native.setEcosystemMode(id, name)`: the saved mode for the shared world.
// SAFETY: The package-qualified symbol and JNI argument types match Native.kt.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_setEcosystemMode<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    name: JString<'local>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let name = name.try_to_string(env)?;
        post(Command {
            id,
            callback: Callback::EcosystemMode(settings::ecosystem_mode(&name)),
        });
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>();
}

/// `Native.setUiSize(id, size)`: the saved UI size step, 0 (small) to 3.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_setUiSize<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    size: jint,
) {
    forward(&mut env, id, Callback::UiSize(size));
}

/// `Native.uiScale(size, base)`: `base` stepped to UI size `size`, so the
/// shim's menu button grows by the same rule as the HUD.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_uiScale<'local>(
    _env: EnvUnowned<'local>,
    _class: JClass<'local>,
    size: jint,
    base: jint,
) -> jint {
    let scaled = settings::ui_size(size).apply(u32::try_from(base).unwrap_or(0));
    jint::try_from(scaled).unwrap_or(jint::MAX)
}

/// `Native.setEasyMode(id, enabled)`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_setEasyMode<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    enabled: jboolean,
) {
    forward(&mut env, id, Callback::EasyMode(enabled));
}

/// `Native.setDebugOverlays(id, field, ruler)`: the saved Activity overlays.
// SAFETY: The package-qualified symbol and JNI argument types match Native.kt.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_setDebugOverlays<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    field: JString<'local>,
    ruler: jboolean,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let field = field.try_to_string(env)?;
        post(Command {
            id,
            callback: Callback::DebugOverlays(DebugOverlays::from_preferences(&field, ruler)),
        });
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>();
}

/// `Native.setSettingsListener(id, listener)`; null clears the listener.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_setSettingsListener<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    listener: JObject<'local>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let listener = if listener.is_null() {
            None
        } else {
            Some(SettingsListener {
                vm: env.get_java_vm()?,
                target: env.new_global_ref(listener)?,
            })
        };
        post(Command {
            id,
            callback: Callback::SettingsListener(listener),
        });
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>();
}

fn settings_content(
    env: &mut Env<'_>,
    spec: &JString<'_>,
) -> jni::errors::Result<Option<SettingsContent>> {
    match settings::parse(&spec.try_to_string(env)?) {
        Ok(content) => Ok(Some(content)),
        Err(line) => {
            init_logging();
            log::warn!("ignoring invalid settings spec at line {line}");
            Ok(None)
        }
    }
}

/// `Native.openSettings(id, rowsSpec)`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_openSettings<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    spec: JString<'local>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        if let Some(content) = settings_content(env, &spec)? {
            let mut active = OPEN_SETTINGS.lock().unwrap_or_else(PoisonError::into_inner);
            let open = Arc::new(AtomicBool::new(true));
            *active = Some((id, Arc::clone(&open)));
            let ticket = SettingsTicket { owner: id, open };
            post(Command {
                id,
                callback: Callback::OpenSettings(content, ticket),
            });
        }
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>();
}

/// `Native.updateSettings(id, rowsSpec)`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_updateSettings<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    spec: JString<'local>,
) {
    update_settings(&mut env, id, &spec, None);
}

/// `Native.updateSettingsWithUiSize(id, rowsSpec, size)`: the new rows and
/// the UI size they show, applied in one command so one frame draws both.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_updateSettingsWithUiSize<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    spec: JString<'local>,
    size: jint,
) {
    update_settings(&mut env, id, &spec, Some(settings::ui_size(size)));
}

fn update_settings(
    env: &mut EnvUnowned<'_>,
    id: jlong,
    spec: &JString<'_>,
    ui_size: Option<UiSize>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        if let Some(content) = settings_content(env, spec)? {
            post(Command {
                id,
                callback: Callback::UpdateSettings(content, ui_size),
            });
        }
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>();
}

/// `Native.settingsKey(id, keyCode)`; enqueue recognized keys for an open modal.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_settingsKey<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    key_code: jint,
) -> jboolean {
    env.with_env(|_| -> jni::errors::Result<jboolean> {
        let Some(key) = settings::key(key_code) else {
            return Ok(false);
        };
        let active = OPEN_SETTINGS.lock().unwrap_or_else(PoisonError::into_inner);
        let consumed = active
            .as_ref()
            .is_some_and(|(owner, open)| *owner == id && open.load(Ordering::Relaxed));
        if consumed {
            post(Command {
                id,
                callback: Callback::SettingsKey(key),
            });
        }
        Ok(consumed)
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

/// `Native.TOUCH_HOLD_TICK`: the hold after the first finger's down time
/// has passed (see [`TouchEvent::Tick`]).
const TOUCH_HOLD_TICK: jint = 100;

/// `Native.touch(id, action, pointerId, x, y, eventTimeMs, density)`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_robhannan_desktank_Native_touch<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    id: jlong,
    action: jint,
    pointer_id: jint,
    x: jfloat,
    y: jfloat,
    event_time_ms: jlong,
    density: jfloat,
) {
    let point = (f64::from(x), f64::from(y));
    let event = match action {
        // MotionEvent.ACTION_DOWN / UP / MOVE / CANCEL; Kotlin maps pointer
        // down/up to the same codes so each sample describes one pointer.
        0 => TouchEvent::Down {
            id: pointer_id,
            point,
            density: f64::from(density),
        },
        1 => TouchEvent::Up {
            id: pointer_id,
            point,
        },
        2 => TouchEvent::Move {
            id: pointer_id,
            point,
        },
        3 => TouchEvent::Cancel,
        TOUCH_HOLD_TICK => TouchEvent::Tick,
        _ => return,
    };
    forward(&mut env, id, Callback::Touch(event, millis(event_time_ms)));
}

/// Posts the callback inside `with_env`, so a panic becomes a Java exception
/// instead of unwinding into the JVM.
fn forward(env: &mut EnvUnowned<'_>, id: HostId, callback: Callback) {
    env.with_env(|_| -> jni::errors::Result<()> {
        post(Command { id, callback });
        Ok(())
    })
    .resolve::<ThrowRuntimeExAndDefault>();
}

/// Routes `log` records (this crate's and wgpu's) to logcat under [`TAG`].
struct Logcat {
    over: Option<LevelFilter>,
}

impl log::Log for Logcat {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        log_enabled(metadata.target(), metadata.level(), self.over)
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let target = record.target();
        if target.starts_with(env!("CARGO_CRATE_NAME")) {
            write(record.level(), &record.args().to_string());
        } else {
            write(record.level(), &format!("[{target}] {}", record.args()));
        }
    }

    fn flush(&self) {}
}

/// Installs the logcat logger and a panic hook that logs the panic (stderr
/// goes nowhere on Android), once per process.
fn init_logging() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        let over = log_override(system_property(LOG_PROPERTY).as_deref());
        if log::set_boxed_logger(Box::new(Logcat { over })).is_ok() {
            log::set_max_level(over.unwrap_or(LevelFilter::Info));
        }
        let default_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            write(Level::Error, &format!("panic: {info}"));
            default_hook(info);
        }));
    });
}

/// Writes one line to logcat under [`TAG`].
fn write(level: Level, message: &str) {
    use ndk_sys::android_LogPriority as P;
    let prio = match level {
        Level::Error => P::ANDROID_LOG_ERROR,
        Level::Warn => P::ANDROID_LOG_WARN,
        Level::Info => P::ANDROID_LOG_INFO,
        Level::Debug => P::ANDROID_LOG_DEBUG,
        Level::Trace => P::ANDROID_LOG_VERBOSE,
    };
    let Ok(text) = CString::new(message.replace('\0', " ")) else {
        return;
    };
    let tag = CString::new(TAG).unwrap_or_default();
    // SAFETY: `tag` and `text` are NUL-terminated C strings that live until
    // the call returns; `__android_log_write` only reads them.
    unsafe {
        ndk_sys::__android_log_write(prio.0.cast_signed(), tag.as_ptr(), text.as_ptr());
    }
}
