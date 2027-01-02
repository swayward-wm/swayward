use std::cell::{Cell, LazyCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{env, mem, thread};

use _server_decoration::server::org_kde_kwin_server_decoration_manager::Mode as KdeDecorationsMode;
use anyhow::{bail, ensure, Context};
use calloop::futures::Scheduler;
use smithay::backend::allocator::Fourcc;
use smithay::backend::input::{InputTime, Keycode, Switch, SwitchState};
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::element::memory::MemoryRenderBufferRenderElement;
use smithay::backend::renderer::element::surface::WaylandSurfaceRenderElement;
use smithay::backend::renderer::element::utils::{
    select_dmabuf_feedback, CropRenderElement, Relocate, RelocateRenderElement,
    RescaleRenderElement,
};
use smithay::backend::renderer::element::{
    default_primary_scanout_output_compare, Element, Id, Kind, PrimaryScanoutOutput,
    RenderElementStates,
};
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::renderer::Color32F;
use smithay::desktop::utils::{
    bbox_from_surface_tree, output_update, send_dmabuf_feedback_surface_tree,
    send_frames_surface_tree, surface_presentation_feedback_flags_from_states,
    surface_primary_scanout_output, take_presentation_feedback_surface_tree,
    under_from_surface_tree, update_surface_primary_scanout_output, with_surfaces_surface_tree,
    OutputPresentationFeedback,
};
use smithay::desktop::{
    find_popup_root_surface, layer_map_for_output, LayerMap, LayerSurface, PopupGrab, PopupManager,
    PopupUngrabStrategy, Space, Window, WindowSurfaceType,
};
use smithay::input::keyboard::repeat::KeyRepeat;
use smithay::input::keyboard::{KeymapFile, Layout as KeyboardLayout, LedState, XkbConfig};
use smithay::input::pointer::{
    CursorIcon, CursorImageStatus, CursorImageSurfaceData, Focus,
    GrabStartData as PointerGrabStartData, MotionEvent,
};
use smithay::input::tablet::TabletSeatTrait;
use smithay::input::{Seat, SeatState};
use smithay::output::{self, Output, OutputModeSource, PhysicalProperties, Subpixel, WeakOutput};
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{
    Interest, LoopHandle, LoopSignal, Mode, PostAction, RegistrationToken,
};
use smithay::reexports::wayland_protocols::ext::session_lock::v1::server::ext_session_lock_v1::ExtSessionLockV1;
use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::WmCapabilities;
use smithay::reexports::wayland_protocols_misc::server_decoration as _server_decoration;
use smithay::reexports::wayland_protocols_wlr::screencopy::v1::server::zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1;
use smithay::reexports::wayland_server::backend::{
    ClientData, ClientId, DisconnectReason, GlobalId,
};
use smithay::reexports::wayland_server::protocol::wl_shm;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{Client, Display, DisplayHandle, Resource};
use smithay::utils::{
    ClockSource, IsAlive as _, Logical, Monotonic, Physical, Point, Rectangle, Scale, Size,
    Transform, SERIAL_COUNTER,
};
use smithay::wayland::background_effect::BackgroundEffectState;
use smithay::wayland::compositor::{
    with_states, with_surface_tree_downward, CompositorClientState, CompositorHandler,
    CompositorState, HookId, SurfaceData, TraversalAction,
};
use smithay::wayland::cursor_shape::CursorShapeManagerState;
use smithay::wayland::dmabuf::DmabufState;
use smithay::wayland::fractional_scale::FractionalScaleManagerState;
use smithay::wayland::idle_inhibit::IdleInhibitManagerState;
use smithay::wayland::idle_notify::IdleNotifierState;
use smithay::wayland::input_method::{InputMethodManagerState, InputMethodSeat};
use smithay::wayland::keyboard_shortcuts_inhibit::{
    KeyboardShortcutsInhibitState, KeyboardShortcutsInhibitor,
};
use smithay::wayland::output::OutputManagerState;
use smithay::wayland::pointer_constraints::{with_pointer_constraint, PointerConstraintsState};
use smithay::wayland::pointer_gestures::PointerGesturesState;
use smithay::wayland::pointer_warp::PointerWarpManager;
use smithay::wayland::presentation::PresentationState;
use smithay::wayland::relative_pointer::RelativePointerManagerState;
use smithay::wayland::security_context::SecurityContextState;
use smithay::wayland::selection::data_device::{set_data_device_selection, DataDeviceState};
use smithay::wayland::selection::ext_data_control::DataControlState as ExtDataControlState;
use smithay::wayland::selection::primary_selection::PrimarySelectionState;
use smithay::wayland::selection::wlr_data_control::DataControlState as WlrDataControlState;
use smithay::wayland::session_lock::{LockSurface, SessionLockManagerState, SessionLocker};
use smithay::wayland::shell::kde::decoration::KdeDecorationState;
use smithay::wayland::shell::wlr_layer::{self, Layer, WlrLayerShellState};
use smithay::wayland::shell::xdg::decoration::XdgDecorationState;
use smithay::wayland::shell::xdg::{ToplevelSurface, XdgShellState};
use smithay::wayland::shm::ShmState;
mod capture;
mod capture_requests;
mod config_reload;
mod cursor;
mod focus;
mod keyboard_focus;
mod lock;
mod marks;
mod mru;
mod outputs;
mod render;
mod urgency;

use smithay::wayland::image_capture_source::{ImageCaptureSourceState, OutputCaptureSourceState};
use smithay::wayland::image_copy_capture::ImageCopyCaptureState;
#[cfg(test)]
use smithay::wayland::single_pixel_buffer::SinglePixelBufferState;
use smithay::wayland::socket::ListeningSocketSource;
use smithay::wayland::tablet_manager::TabletManagerState;
use smithay::wayland::text_input::TextInputManagerState;
use smithay::wayland::viewporter::ViewporterState;
use smithay::wayland::virtual_keyboard::VirtualKeyboardManagerState;
use smithay::wayland::virtual_pointer::VirtualPointerManagerState;
use smithay::wayland::xdg_activation::XdgActivationState;
use smithay::wayland::xdg_foreign::XdgForeignState;
use smithay::wayland::xdg_toplevel_tag::XdgToplevelTagManager;
use swayward_config::debug::PreviewRender;
use swayward_config::input::XkbFile;
use swayward_config::output::MaxBpc;
use swayward_config::window_rule::VrrRule;
use swayward_config::{
    Bind, Config, OutputName, PositiveFloatOrInt, TrackLayout, WarpMouseToFocusMode,
    WorkspaceReference, Xkb,
};
use wayland_server::protocol::wl_output::WlOutput;

#[cfg(feature = "dbus")]
use crate::a11y::A11y;
use crate::animation::Clock;
use crate::backend::headless::HeadlessStartupOutput;
use crate::backend::tty::SurfaceDmabufFeedback;
use crate::backend::{Backend, Headless, RenderResult, Tty, Winit};
use crate::cursor::{CursorManager, CursorTextureCache, RenderCursor, XCursor};
#[cfg(feature = "dbus")]
use crate::dbus::freedesktop_locale1::Locale1ToNiri;
#[cfg(feature = "dbus")]
use crate::dbus::freedesktop_login1::Login1ToNiri;
#[cfg(feature = "dbus")]
use crate::dbus::gnome_shell::{GlobalShortcutsPortalBinds, ShellToNiri};
#[cfg(feature = "dbus")]
use crate::dbus::gnome_shell_introspect::{self, IntrospectToNiri, NiriToIntrospect};
#[cfg(feature = "dbus")]
use crate::dbus::gnome_shell_screenshot::{NiriToScreenshot, ScreenshotToNiri};
use crate::frame_clock::FrameClock;
use crate::handlers::image_copy_capture::{
    self as image_copy_capture_impl, CursorCaptureGeometry, ImageCopyCursorSession,
    ImageCopySession,
};
use crate::handlers::virtual_keyboard::VirtualKeyboardKeymap;
use crate::handlers::{configure_lock_surface, XDG_ACTIVATION_TOKEN_TIMEOUT};
use crate::input::pick_color_grab::PickColorGrab;
use crate::input::scroll_swipe_gesture::ScrollSwipeGesture;
use crate::input::scroll_tracker::ScrollTracker;
use crate::input::{
    apply_libinput_settings, has_bind_shadowing_xx_hotkey, PointerBindModifiers, TabletData,
};
use crate::ipc::server::IpcServer;
use crate::layer::mapped::LayerSurfaceRenderElement;
use crate::layer::MappedLayer;
use crate::layout::tile::TileRenderElement;
use crate::layout::workspace::{Workspace, WorkspaceId};
use crate::layout::{
    HitType, Layout, LayoutElement as _, LayoutElementRenderElement, MonitorRenderElement,
};
use crate::protocols::ext_workspace::{self, ExtWorkspaceManagerState};
use crate::protocols::foreign_toplevel::{self, ForeignToplevelManagerState};
use crate::protocols::gamma_control::GammaControlManagerState;
use crate::protocols::mutter_x11_interop::MutterX11InteropManagerState;
use crate::protocols::output_management::OutputManagementManagerState;
use crate::protocols::screencopy::{Screencopy, ScreencopyManagerState};
use crate::protocols::xx_hotkey::XxHotkeyManagerState;
use crate::render_helpers::blur::BlurOptions;
use crate::render_helpers::debug::push_opaque_regions;
use crate::render_helpers::primary_gpu_texture::PrimaryGpuTextureRenderElement;
use crate::render_helpers::renderer::NiriRenderer;
use crate::render_helpers::solid_color::{SolidColorBuffer, SolidColorRenderElement};
use crate::render_helpers::surface::push_elements_from_surface_tree;
use crate::render_helpers::texture::TextureBuffer;
use crate::render_helpers::xray::{Xray, XrayPos};
use crate::render_helpers::{
    encompassing_geo, render_to_encompassing_texture, render_to_texture, render_to_vec, shaders,
    RenderCtx, RenderTarget,
};
#[cfg(feature = "xdp-gnome-screencast")]
use crate::screencasting::Screencasting;
use crate::swayward_render_elements;
use crate::ui::config_error_notification::ConfigErrorNotification;
use crate::ui::exit_confirm_dialog::{ExitConfirmDialog, ExitConfirmDialogRenderElement};
use crate::ui::hotkey_overlay::HotkeyOverlay;
use crate::ui::mru::{MruCloseRequest, WindowMruUi, WindowMruUiRenderElement};
use crate::ui::screen_transition::{self, ScreenTransition};
use crate::ui::screenshot_ui::{OutputScreenshot, ScreenshotUi, ScreenshotUiRenderElement};
use crate::utils::scale::{closest_representable_scale, guess_monitor_scale};
use crate::utils::spawning::CHILD_ENV;
use crate::utils::vblank_throttle::VBlankThrottle;
use crate::utils::watcher::Watcher;
use crate::utils::xwayland::satellite::Satellite;
use crate::utils::{
    center, center_f64, get_monotonic_time, ipc_transform_to_smithay, is_mapped, logical_output,
    make_screenshot_path, output_matches_name, output_size, panel_orientation,
    send_scale_transform, winit_scale, write_png_rgba8, xwayland,
};
use crate::window::mapped::MappedId;
use crate::window::{InitialConfigureState, Mapped, ResolvedWindowRules, Unmapped, WindowRef};

const CLEAR_COLOR_LOCKED: [f32; 4] = [0.3, 0.1, 0.1, 1.];

pub enum RuntimeWindowRule {
    Assign(
        crate::criteria::Criteria,
        swayward_ipc::command::AssignmentTarget,
    ),
    NoFocus(crate::criteria::Criteria),
}

pub struct UnmappedIdentity {
    pub title: Option<String>,
    pub app_id: Option<String>,
    pub pid: Option<u32>,
}

impl UnmappedIdentity {
    pub fn from_toplevel(toplevel: &ToplevelSurface) -> Self {
        let (title, app_id) = crate::utils::with_toplevel_role(toplevel, |role| {
            (role.title.clone(), role.app_id.clone())
        });
        let pid = crate::utils::get_credentials_for_surface(toplevel.wl_surface())
            .and_then(|credentials| u32::try_from(credentials.pid).ok());
        Self { title, app_id, pid }
    }

    pub fn matches(&self, criteria: &crate::criteria::Criteria) -> bool {
        criteria.matches_unmapped(self.title.as_deref(), self.app_id.as_deref(), self.pid)
    }
}

struct LayerRenderRequest<'a> {
    ns: Option<usize>,
    layer_map: &'a LayerMap,
    layer: Layer,
    xray_pos: XrayPos,
    for_backdrop: bool,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SavedKeyboardState {
    pub layout: Option<KeyboardLayout>,
    pub caps_lock: Option<bool>,
    pub num_lock: Option<bool>,
}

pub struct Swayward {
    pub config: Rc<RefCell<Config>>,

    /// Output config from the config file.
    ///
    /// This does not include transient output config changes done via IPC. It is only used when
    /// reloading the config from disk to determine if the output configuration should be reloaded
    /// (and transient changes dropped).
    pub config_file_output_config: swayward_config::Outputs,

    pub config_file_watcher: Option<Watcher>,

    pub event_loop: LoopHandle<'static, State>,
    pub scheduler: Scheduler<()>,
    pub stop_signal: LoopSignal,
    pub shutdown_requested: bool,
    #[cfg(test)]
    lock_deadline: Duration,
    /// How long an out-of-sight window waits before it is suspended.
    ///
    /// Shipped builds always use [`crate::window::mapped::SUSPEND_DELAY`]; only
    /// tests shorten it so the real timer still fires, just sooner.
    #[cfg(test)]
    suspend_delay: Duration,
    pub display_handle: DisplayHandle,

    /// Whether swayward was run with `--session`
    pub is_session_instance: bool,

    /// Name of the Wayland socket.
    ///
    /// This is `None` when creating `Swayward` without a Wayland socket.
    pub socket_name: Option<OsString>,

    pub start_time: Instant,

    /// Whether the at-startup=true window rules are active.
    pub is_at_startup: bool,

    /// Clock for driving animations.
    pub clock: Clock,

    // Each workspace corresponds to a Space. Each workspace generally has one Output mapped to it,
    // however it may have none (when there are no outputs connected) or multiple (when mirroring).
    pub layout: Layout<Mapped>,

    pub marks: HashMap<String, MappedId>,
    pub marks_by_window: WindowMarks,
    pub marks_by_container: ContainerMarks,
    /// Node-ID remaps during an active command list, in mutation order.
    pub(crate) command_node_remaps: Option<Vec<crate::layout::NodeRemap>>,
    /// Whether the running `move <direction>` moved its container.
    ///
    /// `cmd_move` arranges only when the move moved something
    /// (sway/commands/move.c:715-718). The move itself knows, so it reports
    /// here and [`crate::command::arrange`] reads it; the alternative is
    /// fingerprinting every workspace's tree before and after the handler to
    /// rediscover what the move already returned.
    pub(crate) command_moved_container: bool,
    pub runtime_window_rules: Vec<RuntimeWindowRule>,
    pub for_window: Vec<(crate::criteria::Criteria, String)>,
    /// Runtime `for_window` criteria added since the last successful reload.
    pub runtime_for_window: HashSet<(String, String)>,
    /// Runtime `for_window` criteria already executed for each mapped window.
    ///
    /// Sway stores criterion pointers on the view and clears them on unmap
    /// (`sway/tree/view.c`, `view_execute_criteria` and `view_unmap`). Strings
    /// give the split swayward parser the same stable identity.
    pub executed_for_window: HashMap<MappedId, HashSet<(String, String)>>,
    pub binding_mode: String,
    /// Runtime-only sway switch bindings. KDL `switch-events` remains its
    /// narrower spawn-only model; this overlay carries arbitrary sway commands
    /// and mode/lock identity exactly for `bindswitch`.
    pub runtime_switch_bindings: Vec<RuntimeSwitchBinding>,
    /// Runtime sway variables set by `set $name value`.
    ///
    /// Sway keeps these in `config->symbols` and substitutes them when a
    /// command is dispatched, not only when the config is read
    /// (`sway/sway/commands.c:283-285`), so a variable set over IPC affects
    /// every command sent afterwards. Sorted longest name first, as sway sorts
    /// on insert, so `$mod2` wins over `$mod` (`sway/sway/commands/set.c:13-15`).
    pub sway_variables: Rc<Vec<(String, String)>>,
    pub seat_name: String,

    // This space does not actually contain any windows, but all outputs are mapped into it
    // according to their global position.
    pub global_space: Space<Window>,

    /// Mapped outputs, sorted by their name and position.
    pub sorted_outputs: Vec<Output>,

    // Windows which don't have a buffer attached yet.
    pub unmapped_windows: HashMap<WlSurface, Unmapped>,

    /// Layer surfaces which don't have a buffer attached yet.
    pub unmapped_layer_surfaces: HashSet<WlSurface>,

    /// Extra data for mapped layer surfaces.
    pub mapped_layer_surfaces: HashMap<LayerSurface, MappedLayer>,

    // Cached root surface for every surface, so that we can access it in destroyed() where the
    // normal get_parent() is cleared out.
    pub root_surface: HashMap<WlSurface, WlSurface>,

    // Dmabuf readiness pre-commit hook for a surface.
    pub dmabuf_pre_commit_hook: HashMap<WlSurface, HookId>,

    /// Clients to notify about their blockers being cleared.
    pub blocker_cleared_tx: Sender<Client>,
    pub blocker_cleared_rx: Receiver<Client>,

    pub output_state: HashMap<Output, OutputState>,
    /// Runtime power state keyed by connector name.
    pub output_power: HashMap<String, bool>,

    // When false, we're idling with monitors powered off.
    pub monitors_active: bool,

    // Whether to clean up the renderer cache at the end of this event loop iteration.
    pub cleanup_renderer_cache: bool,

    /// Whether the laptop lid is closed.
    ///
    /// Libinput guarantees that the lid switch starts in open state, and if it was closed during
    /// startup, libinput will immediately send a closed event.
    pub is_lid_closed: bool,
    /// Power key presses before this time get ignored. Set while asleep, and for a bit after
    /// waking up since the press that woke the system up may arrive after logind says it's awake.
    pub ignore_power_key_until: Option<Duration>,

    pub devices: HashSet<input::Device>,
    /// Whether the `toggle-touchpad` action turned touchpads off.
    pub touchpad_disabled_by_toggle: bool,
    pub ipc_input_devices: HashMap<String, crate::input::IpcInputDevice>,
    pub tablets: HashMap<input::Device, TabletData>,
    pub touch: HashSet<input::Device>,

    // Smithay state.
    pub compositor_state: CompositorState,
    pub xdg_shell_state: XdgShellState,
    pub xdg_toplevel_tag_manager: XdgToplevelTagManager,
    pub xdg_decoration_state: XdgDecorationState,
    pub kde_decoration_state: KdeDecorationState,
    pub layer_shell_state: WlrLayerShellState,
    pub session_lock_state: SessionLockManagerState,
    pub foreign_toplevel_state: ForeignToplevelManagerState,
    pub ext_workspace_state: ExtWorkspaceManagerState,
    pub screencopy_state: ScreencopyManagerState,
    pub image_capture_source_state: ImageCaptureSourceState,
    pub output_capture_source_state: OutputCaptureSourceState,
    pub image_copy_capture_state: ImageCopyCaptureState,
    pub image_copy_sessions: Vec<ImageCopySession>,
    pub image_copy_cursor_sessions: Vec<ImageCopyCursorSession>,
    pub outputs_overlapping_pointer: HashSet<Output>,
    pub output_management_state: OutputManagementManagerState,
    pub viewporter_state: ViewporterState,
    pub background_effect_state: BackgroundEffectState,
    pub xdg_foreign_state: XdgForeignState,
    pub shm_state: ShmState,
    pub output_manager_state: OutputManagerState,
    pub dmabuf_state: DmabufState,
    pub fractional_scale_manager_state: FractionalScaleManagerState,
    pub seat_state: SeatState<State>,
    pub tablet_state: TabletManagerState,
    pub text_input_state: TextInputManagerState,
    pub input_method_state: InputMethodManagerState,
    pub keyboard_shortcuts_inhibit_state: KeyboardShortcutsInhibitState,
    pub virtual_keyboard_state: VirtualKeyboardManagerState,
    pub virtual_pointer_state: VirtualPointerManagerState,
    pub pointer_gestures_state: PointerGesturesState,
    pub relative_pointer_state: RelativePointerManagerState,
    pub pointer_constraints_state: PointerConstraintsState,
    pub pointer_warp_manager: PointerWarpManager,
    pub idle_notifier_state: IdleNotifierState<State>,
    pub idle_inhibit_manager_state: IdleInhibitManagerState,
    pub data_device_state: DataDeviceState,
    pub primary_selection_state: PrimarySelectionState,
    pub wlr_data_control_state: WlrDataControlState,
    pub ext_data_control_state: ExtDataControlState,
    pub popups: PopupManager,
    pub popup_grab: Option<PopupGrabState>,
    pub presentation_state: PresentationState,
    pub security_context_state: SecurityContextState,
    pub gamma_control_manager_state: GammaControlManagerState,
    pub activation_state: XdgActivationState,
    pub mutter_x11_interop_state: MutterX11InteropManagerState,
    pub xx_hotkey_state: XxHotkeyManagerState,
    pub virtual_keyboard_keymap: Option<VirtualKeyboardKeymap>,
    pub configured_keymap: Option<KeymapFile>,
    #[cfg(feature = "dbus")]
    pub global_shortcuts_portal_binds: GlobalShortcutsPortalBinds,
    #[cfg(feature = "dbus")]
    pub gnome_shell: Option<crate::dbus::gnome_shell::Shell>,

    // This will not work as is outside of tests, so it is gated with #[cfg(test)] for now. In
    // particular, shaders will need to learn about the single pixel buffer. Also, it must be
    // verified that a black single-pixel-buffer background lets the foreground surface to be
    // unredirected.
    //
    // https://github.com/niri-wm/niri/issues/619
    #[cfg(test)]
    pub single_pixel_buffer_state: SinglePixelBufferState,

    pub seat: Seat<State>,
    /// Scancodes of the keys to suppress.
    pub suppressed_keys: HashSet<Keycode>,
    pub held_release_bind: Option<Bind>,
    /// Per-keycode release binds for protocol-driven hotkeys (xx-hotkey-v1, GlobalShortcuts),
    /// which must not be cancelled when another key is pressed, unless it's a modifier tap.
    pub pending_protocol_release_binds: HashMap<Keycode, Bind>,
    /// Button codes of the mouse buttons to suppress.
    pub suppressed_buttons: HashSet<u32>,
    pub held_release_buttons: HashMap<(String, u32), Bind>,
    pub bind_cooldown_timers: HashMap<swayward_config::BindIdentity, RegistrationToken>,
    pub bind_repeat_timer: Option<RegistrationToken>,
    pub key_repeat: KeyRepeat<State>,
    pub keyboard_focus: KeyboardFocus,
    /// The keyboard focus surface took focus while its workspace itself held the seat focus,
    /// so its view has not been raised on the seat stack yet.
    pub keyboard_focus_unraised: bool,
    pub layer_shell_on_demand_focus: Option<LayerSurface>,
    pub idle_inhibiting_surfaces: HashSet<WlSurface>,
    pub is_fdo_idle_inhibited: Arc<AtomicBool>,
    pub keyboard_shortcuts_inhibiting_surfaces: HashMap<WlSurface, KeyboardShortcutsInhibitor>,

    /// Most recent XKB settings from org.freedesktop.locale1.
    pub xkb_from_locale1: Option<Xkb>,

    pub cursor_manager: CursorManager,
    pub cursor_texture_cache: CursorTextureCache,
    pub cursor_shape_manager_state: CursorShapeManagerState,
    pub dnd_icon: Option<DndIcon>,
    /// Contents under pointer.
    ///
    /// Periodically updated: on motion and other events and in the loop callback. If you require
    /// the real up-to-date contents somewhere, it's better to recompute on the spot.
    ///
    /// This is not pointer focus. I.e. during a click grab, the pointer focus remains on the
    /// client with the grab, but this field will keep updating to the latest contents as if no
    /// grab was active.
    ///
    /// This is primarily useful for emitting pointer motion events for surfaces that move
    /// underneath the cursor on their own (i.e. when the tiling layout moves). In this case, not
    /// taking grabs into account is expected, because we pass the information to pointer.motion()
    /// which passes it down through grabs, which decide what to do with it as they see fit.
    pub pointer_contents: PointContents,
    pub pointer_visibility: PointerVisibility,
    pub pointer_inactivity_timer: Option<RegistrationToken>,
    /// Whether the pointer inactivity timer got reset this event loop iteration.
    ///
    /// Used for limiting the reset to once per iteration, so that it's not spammed with high
    /// resolution mice.
    pub pointer_inactivity_timer_got_reset: bool,
    /// Whether the (idle notifier) activity was notified this event loop iteration.
    ///
    /// Used for limiting the notify to once per iteration, so that it's not spammed with high
    /// resolution mice.
    pub notified_activity_this_iteration: bool,
    pub pointer_inside_hot_corner: bool,
    /// The cursor currently shows a border-resize icon set by the compositor.
    pub border_resize_cursor: bool,
    pub pointer_constraint_position_hint: Option<Point<f64, Logical>>,
    pub tablet_cursor_location: Option<Point<f64, Logical>>,
    pub gesture_swipe_3f_cumulative: Option<(f64, f64)>,
    pub overview_scroll_swipe_gesture: ScrollSwipeGesture,
    pub vertical_wheel_tracker: ScrollTracker,
    pub horizontal_wheel_tracker: ScrollTracker,
    pub vertical_finger_scroll_tracker: ScrollTracker,
    pub horizontal_finger_scroll_tracker: ScrollTracker,
    pub(crate) pointer_bind_modifiers: PointerBindModifiers,

    pub lock_state: LockState,
    lock_generation: u64,

    // State that we last sent to the logind LockedHint.
    pub locked_hint: Option<bool>,

    pub screenshot_ui: ScreenshotUi,
    pub config_error_notification: ConfigErrorNotification,
    pub hotkey_overlay: HotkeyOverlay,
    pub exit_confirm_dialog: ExitConfirmDialog,

    pub window_mru_ui: WindowMruUi,
    pub pending_mru_commit: Option<PendingMruCommit>,
    pub urgency_timers: HashMap<MappedId, RegistrationToken>,
    /// Each output's active workspace at the last keyboard focus update.
    pub urgency_active_workspaces: HashSet<WorkspaceId>,

    pub pick_window: Option<async_channel::Sender<Option<MappedId>>>,
    pub pick_color: Option<async_channel::Sender<Option<swayward_ipc::PickedColor>>>,

    pub debug_draw_opaque_regions: bool,
    pub debug_draw_damage: bool,

    #[cfg(feature = "dbus")]
    pub dbus: Option<crate::dbus::DBusServers>,
    #[cfg(feature = "dbus")]
    pub a11y_manager: Option<crate::dbus::freedesktop_a11y::Manager>,
    #[cfg(feature = "dbus")]
    pub a11y: A11y,
    #[cfg(feature = "dbus")]
    pub inhibit_power_key_fd: Option<zbus::zvariant::OwnedFd>,

    pub ipc_server: Option<IpcServer>,
    pub ipc_outputs_changed: bool,

    pub satellite: Option<Satellite>,
    /// Event source for the result of the latest satellite probe, if one is running.
    pub satellite_probe: Option<RegistrationToken>,

    #[cfg(feature = "xdp-gnome-screencast")]
    pub casting: Screencasting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PointerVisibility {
    /// The pointer is visible.
    Visible,
    /// The pointer is invisible, but retains its focus.
    ///
    /// This state is set temporarily after auto-hiding the pointer to keep tooltips open and grabs
    /// ongoing.
    Hidden,
    /// The pointer is invisible and cannot focus.
    ///
    /// Corresponds to a fully disabled pointer, for example after a touchscreen input, or after
    /// the pointer contents changed in a Hidden state.
    Disabled,
}

impl PointerVisibility {
    pub fn is_visible(&self) -> bool {
        matches!(self, Self::Visible)
    }
}

#[derive(Debug)]
pub struct DndIcon {
    pub surface: WlSurface,
    pub offset: Point<i32, Logical>,
}

pub struct OutputState {
    pub global: GlobalId,
    pub frame_clock: FrameClock,
    pub redraw_state: RedrawState,
    pub on_demand_vrr_enabled: bool,
    // After the last redraw, some ongoing animations still remain.
    pub unfinished_animations_remain: bool,
    /// Last sequence received in a vblank event.
    pub last_drm_sequence: Option<u32>,
    pub vblank_throttle: VBlankThrottle,
    /// Sequence for frame callback throttling.
    ///
    /// We want to send frame callbacks for each surface at most once per monitor refresh cycle.
    ///
    /// Even if a surface commit resulted in empty damage to the monitor, we want to delay the next
    /// frame callback until roughly when a VBlank would occur, had the monitor been damaged. This
    /// is necessary to prevent clients busy-looping with frame callbacks that result in empty
    /// damage.
    ///
    /// This counter wrapping-increments by 1 every time we move into the next refresh cycle, as
    /// far as frame callback throttling is concerned. Specifically, it happens:
    ///
    /// 1. Upon a successful DRM frame submission. Notably, we don't wait for the VBlank here,
    ///    because the client buffers are already "latched" at the point of submission. Even if a
    ///    client submits a new buffer right away, we will wait for a VBlank to draw it, which
    ///    means that busy looping is avoided.
    /// 2. If a frame resulted in empty damage, a timer is queued to fire roughly when a VBlank
    ///    would occur, based on the last presentation time and output refresh interval. Sequence
    ///    is incremented in that timer, before attempting a redraw or sending frame callbacks.
    pub frame_callback_sequence: u32,
    /// Solid color buffer for the backdrop that we use instead of clearing to avoid damage
    /// tracking issues and make screenshots easier.
    pub backdrop_buffer: SolidColorBuffer,
    pub xray: Xray,
    pub presented_lock_generation: Option<u64>,
    lock_scanout_epoch: u64,
    scanout_blanked: bool,
    pub lock_surface: Option<LockSurface>,
    pub lock_color_buffer: SolidColorBuffer,
    screen_transition: Option<ScreenTransition>,
    /// Damage tracker used for the debug damage visualization.
    pub debug_damage_tracker: OutputDamageTracker,
}

#[derive(Debug, Default)]
pub enum RedrawState {
    /// The compositor is idle.
    #[default]
    Idle,
    /// A redraw is queued.
    Queued,
    /// We submitted a frame to the KMS and waiting for it to be presented.
    WaitingForVBlank { redraw_needed: bool },
    /// We did not submit anything to KMS and made a timer to fire at the estimated VBlank.
    WaitingForEstimatedVBlank(RegistrationToken),
    /// A redraw is queued on top of the above.
    WaitingForEstimatedVBlankAndQueued(RegistrationToken),
}

pub struct PopupGrabState {
    pub root: WlSurface,
    pub grab: PopupGrab<State>,
    pub has_keyboard_grab: bool,
}

// The surfaces here are always toplevel surfaces focused as far as niri's logic is concerned, even
// when popup grabs are active (which means the real keyboard focus is on a popup descending from
// that toplevel surface).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyboardFocus {
    // Layout is focused by default if there's nothing else to focus.
    Layout { surface: Option<WlSurface> },
    LayerShell { surface: WlSurface },
    LockScreen { surface: Option<WlSurface> },
    ScreenshotUi,
    ExitConfirmDialog,
    Overview,
    Mru,
}

#[derive(Default, Clone, PartialEq)]
pub struct PointContents {
    // Output under point.
    pub output: Option<Output>,
    // Surface under point and its location in the global coordinate space.
    //
    // Can be `None` even when `window` is set, for example when the pointer is over the niri
    // border around the window.
    pub surface: Option<(WlSurface, Point<f64, Logical>)>,
    // If surface belongs to a window, this is that window.
    pub window: Option<(Window, HitType)>,
    // If surface belongs to a layer surface, this is that layer surface.
    pub layer: Option<LayerSurface>,
    // Pointer is over a hot corner.
    pub hot_corner: bool,
    // Point is over the overview.
    pub overview: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeSwitchBinding {
    pub mode: String,
    pub switch: Switch,
    /// `None` is sway's `toggle` trigger; otherwise match this exact state.
    pub state: Option<SwitchState>,
    pub locked: bool,
    pub command: String,
}

#[derive(Debug, Default)]
pub enum LockState {
    #[default]
    Unlocked,
    WaitingForSurfaces {
        confirmation: SessionLocker,
        deadline_token: RegistrationToken,
    },
    Locking(SessionLocker),
    Locked(ExtSessionLockV1),
    /// The owner died without unlocking. Keep the desktop hidden until a new owner unlocks.
    Abandoned,
}

/// Metadata carried by a rendered lock frame until the backend reports its presentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LockFrame {
    generation: u64,
    scanout_epoch: u64,
}

// Not related to the one in Smithay.
//
// This state keeps track of when a surface last received a frame callback.
struct SurfaceFrameThrottlingState {
    /// Output and sequence that the frame callback was last sent at.
    last_sent_at: RefCell<Option<(Output, u32)>>,
}

pub enum CenterCoords {
    Separately,
    Both,
    // Force centering even if the cursor is already in the rectangle.
    BothAlways,
}

/// Marks on each window, in the order they were added.
pub type WindowMarks = HashMap<MappedId, Vec<String>>;
/// Marks on each split container, in the order they were added.
pub type ContainerMarks = HashMap<crate::layout::tiling_tree::NodeId, Vec<String>>;

#[derive(Clone, PartialEq, Eq)]
pub enum CastTarget {
    // Dynamic cast before selecting anything.
    Nothing,
    Output {
        output: WeakOutput,
        /// Cached name of the output.
        name: String,
    },
    Window {
        id: u64,
    },
}

impl CastTarget {
    pub fn output(output: &Output) -> Self {
        Self::Output {
            output: output.downgrade(),
            name: output.name(),
        }
    }

    pub fn matches_output(&self, weak: &WeakOutput) -> bool {
        matches!(self, CastTarget::Output { output, .. } if output == weak)
    }
}

/// Pending update to a window's focus timestamp.
#[derive(Debug)]
pub struct PendingMruCommit {
    id: MappedId,
    token: RegistrationToken,
    stamp: Duration,
}

impl RedrawState {
    fn queue_redraw(self) -> Self {
        match self {
            RedrawState::Idle => RedrawState::Queued,
            RedrawState::WaitingForEstimatedVBlank(token) => {
                RedrawState::WaitingForEstimatedVBlankAndQueued(token)
            }

            // A redraw is already queued.
            value @ (RedrawState::Queued | RedrawState::WaitingForEstimatedVBlankAndQueued(_)) => {
                value
            }

            // We're waiting for VBlank, request a redraw afterwards.
            RedrawState::WaitingForVBlank { .. } => RedrawState::WaitingForVBlank {
                redraw_needed: true,
            },
        }
    }
}

impl Default for SurfaceFrameThrottlingState {
    fn default() -> Self {
        Self {
            last_sent_at: RefCell::new(None),
        }
    }
}

impl KeyboardFocus {
    pub fn surface(&self) -> Option<&WlSurface> {
        match self {
            KeyboardFocus::Layout { surface } => surface.as_ref(),
            KeyboardFocus::LayerShell { surface } => Some(surface),
            KeyboardFocus::LockScreen { surface } => surface.as_ref(),
            KeyboardFocus::ScreenshotUi => None,
            KeyboardFocus::ExitConfirmDialog => None,
            KeyboardFocus::Overview => None,
            KeyboardFocus::Mru => None,
        }
    }

    pub fn into_surface(self) -> Option<WlSurface> {
        match self {
            KeyboardFocus::Layout { surface } => surface,
            KeyboardFocus::LayerShell { surface } => Some(surface),
            KeyboardFocus::LockScreen { surface } => surface,
            KeyboardFocus::ScreenshotUi => None,
            KeyboardFocus::ExitConfirmDialog => None,
            KeyboardFocus::Overview => None,
            KeyboardFocus::Mru => None,
        }
    }

    pub fn is_layout(&self) -> bool {
        matches!(self, KeyboardFocus::Layout { .. })
    }

    pub fn is_overview(&self) -> bool {
        matches!(self, KeyboardFocus::Overview)
    }
}

#[cfg(test)]
pub(crate) static LIVE_STATE_COUNT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

pub enum IpcMode {
    Ambient,
    At(PathBuf),
    Off,
}

pub struct StartupOptions {
    pub headless: bool,
    pub create_wayland_socket: bool,
    pub ipc_mode: IpcMode,
    pub is_session_instance: bool,
}

pub struct State {
    pub backend: Backend,
    pub swayward: Swayward,
}

#[cfg(test)]
impl Drop for State {
    fn drop(&mut self) {
        LIVE_STATE_COUNT.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

impl State {
    pub fn new(
        config: Config,
        event_loop: LoopHandle<'static, State>,
        stop_signal: LoopSignal,
        display: Display<State>,
        options: StartupOptions,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let _span = tracy_client::span!("State::new");

        let config = Rc::new(RefCell::new(config));

        let has_display = env::var_os("WAYLAND_DISPLAY").is_some()
            || env::var_os("WAYLAND_SOCKET").is_some()
            || env::var_os("DISPLAY").is_some();

        let mut backend = if options.headless {
            let headless = Headless::new();
            Backend::Headless(headless)
        } else if has_display {
            let winit = Winit::new(config.clone(), event_loop.clone())?;
            Backend::Winit(winit)
        } else {
            let tty = Tty::new(config.clone(), event_loop.clone())
                .context("error initializing the TTY backend")?;
            Backend::Tty(tty)
        };

        let mut swayward = Swayward::new(
            config.clone(),
            event_loop,
            stop_signal,
            display,
            &backend,
            &options,
        )?;
        backend.init(&mut swayward);

        let mut state = Self { backend, swayward };
        #[cfg(test)]
        LIVE_STATE_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);

        // Load the xkb_file config option if set by the user.
        state.load_xkb_file();
        // Initialize some IPC server state.
        state.ipc_keyboard_layouts_changed();
        // Focus the default monitor if set by the user.
        state.focus_default_monitor();

        Ok(state)
    }

    pub fn request_stop(&mut self, reason: &str) {
        if self.swayward.shutdown_requested {
            return;
        }
        self.swayward.shutdown_requested = true;
        let stop_signal = self.swayward.stop_signal.clone();
        if let Some(server) = &self.swayward.ipc_server {
            server.send_event(swayward_ipc::legacy::Event::Shutdown {
                reason: reason.into(),
            });
        }
        self.swayward
            .event_loop
            .insert_source(
                Timer::from_duration(Duration::from_millis(10)),
                move |_, _, _| {
                    stop_signal.stop();
                    TimeoutAction::Drop
                },
            )
            .unwrap();
    }

    pub fn refresh_and_flush_clients(&mut self) {
        let _span = tracy_client::span!("State::refresh_and_flush_clients");

        self.refresh();

        // Advance animations to the current time (not target render time) before rendering outputs
        // in order to clear completed animations and render elements. Even if we're not rendering,
        // it's good to advance every now and then so the workspace clean-up and animations don't
        // build up (the 1 second frame callback timer will call this line).
        self.swayward.advance_animations();

        self.swayward.redraw_queued_outputs(&mut self.backend);

        {
            let _span = tracy_client::span!("flush_clients");
            self.swayward.display_handle.flush_clients().unwrap();
        }

        #[cfg(feature = "dbus")]
        self.swayward.update_locked_hint();

        // Clean up the renderer cache after everything else.
        if self.swayward.cleanup_renderer_cache {
            self.swayward.cleanup_renderer_cache = false;
            self.backend.cleanup_texture_cache();
        }

        // Clear the time so it's fetched afresh next iteration.
        self.swayward.clock.clear();
        self.swayward.pointer_inactivity_timer_got_reset = false;
        self.swayward.notified_activity_this_iteration = false;
    }

    // We monitor both libinput and logind: libinput is always there (including without DBus), but
    // it misses some switch events (e.g. after unsuspend) on some systems.
    pub fn set_lid_closed(&mut self, is_closed: bool) {
        if self.swayward.is_lid_closed == is_closed {
            return;
        }

        debug!("laptop lid {}", if is_closed { "closed" } else { "opened" });
        self.swayward.is_lid_closed = is_closed;
        self.backend.on_output_config_changed(&mut self.swayward);
    }

    fn refresh(&mut self) {
        let _span = tracy_client::span!("State::refresh");

        self.swayward.observe_lock_owner();

        // Handle commits for surfaces whose blockers cleared this cycle. This should happen before
        // layout.refresh() since this is where these surfaces handle commits.
        self.notify_blocker_cleared();

        // These should be called periodically, before flushing the clients.
        self.swayward.popups.cleanup();
        self.refresh_popup_grab();
        self.update_keyboard_focus();

        // Should be called before refresh_layout() because that one will refresh other window
        // states and then send a pending configure.
        self.swayward.refresh_window_states(&self.backend);

        // Needs to be called after updating the keyboard focus.
        self.swayward.refresh_layout();

        self.swayward
            .cursor_manager
            .check_cursor_image_surface_alive();
        self.swayward.refresh_pointer_outputs();
        self.swayward.global_space.refresh();
        self.swayward.refresh_idle_inhibit();
        self.refresh_pointer_contents();
        self.refresh_image_copy_capture();
        self.swayward.refresh_image_copy_cursor_sessions();
        foreign_toplevel::refresh(self);
        ext_workspace::refresh(self);

        #[cfg(feature = "xdp-gnome-screencast")]
        self.swayward.refresh_mapped_cast_outputs();
        // Should happen before refresh_window_rules(), but after anything that can start or stop
        // screencasts.
        self.swayward.refresh_mapped_cast_window_rules();
        // Clear expired screencopy casts. Ideally we'd have a deadline timer, but our 1 second
        // frame callback timer calls refresh regularly, so that's fine as is.
        self.swayward.screencopy_state.clear_expired_casts();

        self.swayward.refresh_window_rules();
        self.refresh_ipc_outputs();
        self.ipc_refresh_layout();
        self.ipc_refresh_keyboard_layout_index();

        // Needs to be called after updating the keyboard focus.
        #[cfg(feature = "dbus")]
        self.swayward.refresh_a11y();
    }

    fn notify_blocker_cleared(&mut self) {
        let dh = self.swayward.display_handle.clone();
        while let Ok(client) = self.swayward.blocker_cleared_rx.try_recv() {
            trace!("calling blocker_cleared");
            self.client_compositor_state(&client)
                .blocker_cleared(self, &dh);
        }
    }
}

impl Swayward {
    pub fn new(
        config: Rc<RefCell<Config>>,
        event_loop: LoopHandle<'static, State>,
        stop_signal: LoopSignal,
        display: Display<State>,
        backend: &Backend,
        options: &StartupOptions,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let _span = tracy_client::span!("Swayward::new");

        let (executor, scheduler) =
            calloop::futures::executor().context("error creating the async executor")?;
        event_loop
            .insert_source(executor, |_, _, _| ())
            .map_err(|error| anyhow::anyhow!(error.error))
            .context("error registering the async executor")?;

        let display_handle = display.handle();
        let config_ = config.borrow();
        let config_file_output_config = config_.outputs.clone();

        let mut animation_clock = Clock::default();

        let rate = 1.0 / config_.animations.slowdown.max(0.001);
        animation_clock.set_rate(rate);
        animation_clock.set_complete_instantly(config_.animations.off);

        let layout = Layout::new(animation_clock.clone(), &config_);

        let (blocker_cleared_tx, blocker_cleared_rx) = mpsc::channel();

        fn client_is_unrestricted(client: &Client) -> bool {
            !client.get_data::<ClientState>().unwrap().restricted
        }

        let compositor_state = CompositorState::new_v6::<State>(&display_handle);
        let xdg_shell_state = XdgShellState::new_with_capabilities::<State>(
            &display_handle,
            [WmCapabilities::Fullscreen, WmCapabilities::Maximize],
        );
        let xdg_toplevel_tag_manager = XdgToplevelTagManager::new::<State>(&display_handle);
        let xdg_decoration_state = XdgDecorationState::new::<State>(&display_handle);
        let kde_decoration_state = KdeDecorationState::new_with_filter::<State, _>(
            &display_handle,
            // If we want CSD we will hide the global.
            KdeDecorationsMode::Server,
            |client| {
                client
                    .get_data::<ClientState>()
                    .unwrap()
                    .can_view_decoration_globals
            },
        );
        let layer_shell_state = WlrLayerShellState::new_with_filter::<State, _>(
            &display_handle,
            client_is_unrestricted,
        );
        let session_lock_state =
            SessionLockManagerState::new::<State, _>(&display_handle, client_is_unrestricted);
        let shm_state = ShmState::new::<State>(
            &display_handle,
            vec![wl_shm::Format::Xbgr8888, wl_shm::Format::Abgr8888],
        );
        let output_manager_state =
            OutputManagerState::new_with_xdg_output::<State>(&display_handle);
        let dmabuf_state = DmabufState::new();
        let fractional_scale_manager_state =
            FractionalScaleManagerState::new::<State>(&display_handle);
        let mut seat_state = SeatState::new();
        let tablet_state = TabletManagerState::new::<State>(&display_handle);
        let pointer_gestures_state = PointerGesturesState::new::<State>(&display_handle);
        let relative_pointer_state = RelativePointerManagerState::new::<State>(&display_handle);
        let pointer_constraints_state = PointerConstraintsState::new::<State>(&display_handle);
        let pointer_warp_manager = PointerWarpManager::new::<State>(&display_handle);
        let idle_notifier_state = IdleNotifierState::new(&display_handle, event_loop.clone());
        let idle_inhibit_manager_state = IdleInhibitManagerState::new::<State>(&display_handle);
        let data_device_state = DataDeviceState::new::<State>(&display_handle);
        let primary_selection_state =
            PrimarySelectionState::new_with_filter::<State, _>(&display_handle, |client| {
                !client
                    .get_data::<ClientState>()
                    .unwrap()
                    .primary_selection_disabled
            });
        let wlr_data_control_state = WlrDataControlState::new::<State, _>(
            &display_handle,
            Some(&primary_selection_state),
            client_is_unrestricted,
        );
        let ext_data_control_state = ExtDataControlState::new::<State, _>(
            &display_handle,
            Some(&primary_selection_state),
            client_is_unrestricted,
        );
        let presentation_state =
            PresentationState::new::<State>(&display_handle, Monotonic::ID as u32);
        let security_context_state =
            SecurityContextState::new::<State, _>(&display_handle, client_is_unrestricted);

        let text_input_state = TextInputManagerState::new::<State>(&display_handle);
        let input_method_state =
            InputMethodManagerState::new::<State, _>(&display_handle, client_is_unrestricted);
        let keyboard_shortcuts_inhibit_state =
            KeyboardShortcutsInhibitState::new::<State>(&display_handle);
        let virtual_keyboard_state =
            VirtualKeyboardManagerState::new::<State, _>(&display_handle, client_is_unrestricted);
        let virtual_pointer_state =
            VirtualPointerManagerState::new::<State, _>(&display_handle, client_is_unrestricted);
        let foreign_toplevel_state =
            ForeignToplevelManagerState::new::<State, _>(&display_handle, client_is_unrestricted);
        let ext_workspace_state =
            ExtWorkspaceManagerState::new::<State, _>(&display_handle, client_is_unrestricted);
        let mut output_management_state =
            OutputManagementManagerState::new::<State, _>(&display_handle, client_is_unrestricted);
        output_management_state.on_config_changed(config_.outputs.clone());
        let screencopy_state =
            ScreencopyManagerState::new::<State, _>(&display_handle, client_is_unrestricted);
        let image_capture_source_state = ImageCaptureSourceState::new();
        let output_capture_source_state = OutputCaptureSourceState::new_with_filter::<State, _>(
            &display_handle,
            client_is_unrestricted,
        );
        let image_copy_capture_state = ImageCopyCaptureState::new_with_filter::<State, _>(
            &display_handle,
            client_is_unrestricted,
        );
        let viewporter_state = ViewporterState::new::<State>(&display_handle);
        let background_effect_state = BackgroundEffectState::new::<State>(&display_handle);
        let xdg_foreign_state = XdgForeignState::new::<State>(&display_handle);

        let supports_gamma = backend.supports_gamma();
        let gamma_control_manager_state =
            GammaControlManagerState::new::<State, _>(&display_handle, move |client| {
                supports_gamma && !client.get_data::<ClientState>().unwrap().restricted
            });
        let activation_state = XdgActivationState::new::<State>(&display_handle);
        event_loop
            .insert_source(
                Timer::from_duration(XDG_ACTIVATION_TOKEN_TIMEOUT),
                |_, _, state| {
                    state
                        .swayward
                        .activation_state
                        .retain_tokens(|_, token_data| {
                            token_data.timestamp.elapsed() < XDG_ACTIVATION_TOKEN_TIMEOUT
                        });
                    TimeoutAction::ToDuration(XDG_ACTIVATION_TOKEN_TIMEOUT)
                },
            )
            .map_err(|error| anyhow::anyhow!(error.error))
            .context("error registering the activation token timer")?;

        let mutter_x11_interop_state =
            MutterX11InteropManagerState::new::<State, _>(&display_handle, move |_| true);
        let xx_hotkey_state =
            XxHotkeyManagerState::new::<State, _>(&display_handle, client_is_unrestricted);

        #[cfg(test)]
        let single_pixel_buffer_state = SinglePixelBufferState::new::<State>(&display_handle);

        let seat_name = backend.seat_name();
        let mut seat: Seat<State> = seat_state.new_wl_seat(&display_handle, seat_name.clone());
        let keyboard = match seat.add_keyboard(
            config_.input.keyboard.xkb.to_xkb_config(),
            config_.input.keyboard.repeat_delay.into(),
            config_.input.keyboard.repeat_rate.into(),
        ) {
            Err(err) => {
                if let smithay::input::keyboard::Error::BadKeymap = err {
                    warn!("error loading the configured xkb keymap, trying default");
                } else {
                    warn!("error adding keyboard: {err:?}");
                }
                match seat.add_keyboard(
                    Default::default(),
                    config_.input.keyboard.repeat_delay.into(),
                    config_.input.keyboard.repeat_rate.into(),
                ) {
                    Ok(keyboard) => Some(keyboard),
                    Err(err) => {
                        error!("error adding keyboard with the default keymap: {err:?}");
                        None
                    }
                }
            }
            Ok(keyboard) => Some(keyboard),
        };
        if let Some(keyboard) = &keyboard {
            keyboard.set_compositor_side_repeat(true);
        }
        let key_repeat = KeyRepeat::new(event_loop.clone());
        if config_.input.keyboard.numlock {
            if let Some(keyboard) = keyboard {
                let mut modifier_state = keyboard.modifier_state();
                modifier_state.num_lock = true;
                keyboard.set_modifier_state(modifier_state);
            }
        }
        seat.add_pointer();

        let cursor_shape_manager_state = CursorShapeManagerState::new::<State>(&display_handle);
        let cursor_manager =
            CursorManager::new(&config_.cursor.xcursor_theme, config_.cursor.xcursor_size);

        let mod_key = backend.mod_key(&config.borrow());
        let binding_mode = String::from("default");
        let pointer_bind_modifiers = PointerBindModifiers::new(&config_, &binding_mode, mod_key);

        let screenshot_ui = ScreenshotUi::new(animation_clock.clone(), config.clone());
        let window_mru_ui = WindowMruUi::new(config.clone());
        let config_error_notification =
            ConfigErrorNotification::new(animation_clock.clone(), config.clone());

        let mut hotkey_overlay = HotkeyOverlay::new(config.clone(), mod_key);
        if !config_.hotkey_overlay.skip_at_startup {
            hotkey_overlay.show();
        }

        let exit_confirm_dialog = ExitConfirmDialog::new(animation_clock.clone(), config.clone());

        #[cfg(feature = "dbus")]
        let a11y = A11y::new(event_loop.clone());

        event_loop
            .insert_source(
                Timer::from_duration(Duration::from_secs(1)),
                |_, _, state| {
                    let throttle_fps = state.swayward.send_throttle_frame_callbacks();
                    if !state.backend.tracks_visibility() {
                        state.swayward.send_untracked_frame_callbacks();
                    }

                    // Let's also clean up the texture cache here so DMA-BUFs don't build up
                    // when some client keeps making new ones. Normally the cleanup runs during
                    // rendering, but if there's no rendering for a while (for example, the monitors
                    // are powered off), then buffers start building up.
                    state.swayward.cleanup_renderer_cache = true;

                    // Keep this timer running at least once a second.
                    let secs = 1. / f64::max(throttle_fps, 1.);
                    TimeoutAction::ToDuration(Duration::from_secs_f64(secs))
                },
            )
            .unwrap();

        let socket_name = if options.create_wayland_socket {
            let socket_source =
                ListeningSocketSource::new_auto().context("unable to open Wayland socket")?;
            let socket_name = socket_source.socket_name().to_os_string();
            event_loop
                .insert_source(socket_source, move |client, _, state| {
                    state.swayward.insert_client(NewClient {
                        client,
                        restricted: false,
                        credentials_unknown: false,
                        security_context: None,
                    });
                })
                .context("unable to register Wayland socket")?;

            // Also create a restricted Wayland socket for easy binding into sandboxes and such.
            let mut restricted_name = socket_name.clone();
            restricted_name.push("-restricted");
            match ListeningSocketSource::with_name(restricted_name) {
                Ok(restricted) => {
                    event_loop
                        .insert_source(restricted, move |client, _, state| {
                            state.swayward.insert_client(NewClient {
                                client,
                                restricted: true,
                                credentials_unknown: false,
                                security_context: None,
                            });
                        })
                        .unwrap();
                }
                Err(err) => warn!("error creating a restricted socket: {err:?}"),
            }

            Some(socket_name)
        } else {
            None
        };

        let ipc_server = match &options.ipc_mode {
            IpcMode::Ambient if socket_name.is_some() => {
                Some(IpcServer::start(&event_loop, socket_name.as_deref())?)
            }
            IpcMode::At(path) => Some(IpcServer::start_at(&event_loop, Some(path.clone()))?),
            IpcMode::Ambient | IpcMode::Off => None,
        };

        #[cfg(feature = "xdp-gnome-screencast")]
        let screencasting = Screencasting::new(&event_loop);

        let display_source = Generic::new(display, Interest::READ, Mode::Level);
        event_loop
            .insert_source(display_source, |_, display, state| {
                // SAFETY: we don't drop the display.
                unsafe {
                    display.get_mut().dispatch_clients(state).unwrap();
                }
                Ok(PostAction::Continue)
            })
            .map_err(|error| anyhow::anyhow!(error.error))
            .context("error registering the Wayland display")?;

        event_loop
            .insert_source(
                Timer::from_duration(Duration::from_secs(60)),
                |_, _, state| {
                    let _span = tracy_client::span!("startup timeout");
                    state.swayward.is_at_startup = false;
                    state.swayward.recompute_window_rules();
                    state.swayward.recompute_layer_rules();
                    TimeoutAction::Drop
                },
            )
            .map_err(|error| anyhow::anyhow!(error.error))
            .context("error registering the startup timer")?;

        drop(config_);
        let mut swayward = Self {
            config,
            config_file_output_config,
            config_file_watcher: None,

            event_loop,
            scheduler,
            stop_signal,
            shutdown_requested: false,
            #[cfg(test)]
            lock_deadline: Duration::from_millis(1000),
            #[cfg(test)]
            suspend_delay: crate::window::mapped::SUSPEND_DELAY,
            socket_name,
            display_handle,
            is_session_instance: options.is_session_instance,
            start_time: Instant::now(),
            is_at_startup: true,
            clock: animation_clock,

            layout,
            marks: HashMap::new(),
            marks_by_window: HashMap::new(),
            marks_by_container: HashMap::new(),
            command_node_remaps: None,
            command_moved_container: false,
            runtime_window_rules: Vec::new(),
            for_window: Vec::new(),
            runtime_for_window: HashSet::new(),
            executed_for_window: HashMap::new(),
            binding_mode,
            runtime_switch_bindings: Vec::new(),
            sway_variables: Rc::default(),
            seat_name,
            global_space: Space::default(),
            sorted_outputs: Vec::default(),
            output_state: HashMap::new(),
            output_power: HashMap::new(),
            unmapped_windows: HashMap::new(),
            unmapped_layer_surfaces: HashSet::new(),
            mapped_layer_surfaces: HashMap::new(),
            root_surface: HashMap::new(),
            dmabuf_pre_commit_hook: HashMap::new(),
            blocker_cleared_tx,
            blocker_cleared_rx,
            monitors_active: true,
            cleanup_renderer_cache: false,
            is_lid_closed: false,
            ignore_power_key_until: None,

            devices: HashSet::new(),
            touchpad_disabled_by_toggle: false,
            ipc_input_devices: HashMap::new(),
            tablets: HashMap::new(),
            touch: HashSet::new(),

            compositor_state,
            xdg_shell_state,
            xdg_toplevel_tag_manager,
            xdg_decoration_state,
            kde_decoration_state,
            layer_shell_state,
            session_lock_state,
            foreign_toplevel_state,
            ext_workspace_state,
            output_management_state,
            screencopy_state,
            viewporter_state,
            background_effect_state,
            xdg_foreign_state,
            text_input_state,
            input_method_state,
            keyboard_shortcuts_inhibit_state,
            virtual_keyboard_state,
            virtual_pointer_state,
            shm_state,
            output_manager_state,
            dmabuf_state,
            fractional_scale_manager_state,
            seat_state,
            tablet_state,
            pointer_gestures_state,
            relative_pointer_state,
            pointer_constraints_state,
            pointer_warp_manager,
            idle_notifier_state,
            idle_inhibit_manager_state,
            data_device_state,
            primary_selection_state,
            wlr_data_control_state,
            ext_data_control_state,
            popups: PopupManager::default(),
            popup_grab: None,
            suppressed_keys: HashSet::new(),
            held_release_bind: None,
            pending_protocol_release_binds: HashMap::new(),
            suppressed_buttons: HashSet::new(),
            held_release_buttons: HashMap::new(),
            bind_cooldown_timers: HashMap::new(),
            bind_repeat_timer: Option::default(),
            key_repeat,
            presentation_state,
            security_context_state,
            gamma_control_manager_state,
            activation_state,
            mutter_x11_interop_state,
            xx_hotkey_state,
            virtual_keyboard_keymap: None,
            configured_keymap: None,
            #[cfg(feature = "dbus")]
            global_shortcuts_portal_binds: GlobalShortcutsPortalBinds::new(),
            #[cfg(feature = "dbus")]
            gnome_shell: None,
            image_capture_source_state,
            output_capture_source_state,
            image_copy_capture_state,
            image_copy_sessions: Vec::new(),
            image_copy_cursor_sessions: Vec::new(),
            outputs_overlapping_pointer: HashSet::new(),
            #[cfg(test)]
            single_pixel_buffer_state,

            seat,
            keyboard_focus: KeyboardFocus::Layout { surface: None },
            layer_shell_on_demand_focus: None,
            idle_inhibiting_surfaces: HashSet::new(),
            is_fdo_idle_inhibited: Arc::new(AtomicBool::new(false)),
            keyboard_shortcuts_inhibiting_surfaces: HashMap::new(),
            xkb_from_locale1: None,
            cursor_manager,
            cursor_texture_cache: Default::default(),
            cursor_shape_manager_state,
            dnd_icon: None,
            pointer_contents: PointContents::default(),
            pointer_visibility: PointerVisibility::Visible,
            pointer_inactivity_timer: None,
            pointer_inactivity_timer_got_reset: false,
            notified_activity_this_iteration: false,
            pointer_inside_hot_corner: false,
            border_resize_cursor: false,
            pointer_constraint_position_hint: None,
            tablet_cursor_location: None,
            gesture_swipe_3f_cumulative: None,
            overview_scroll_swipe_gesture: ScrollSwipeGesture::new(),
            vertical_wheel_tracker: ScrollTracker::new(120),
            horizontal_wheel_tracker: ScrollTracker::new(120),

            // 10 is copied from Clutter: DISCRETE_SCROLL_STEP.
            vertical_finger_scroll_tracker: ScrollTracker::new(10),
            horizontal_finger_scroll_tracker: ScrollTracker::new(10),
            pointer_bind_modifiers,

            lock_state: LockState::Unlocked,
            lock_generation: 0,
            locked_hint: None,

            screenshot_ui,
            config_error_notification,
            hotkey_overlay,
            exit_confirm_dialog,

            window_mru_ui,
            pending_mru_commit: None,
            keyboard_focus_unraised: false,
            urgency_timers: HashMap::new(),
            urgency_active_workspaces: HashSet::new(),

            pick_window: None,
            pick_color: None,

            debug_draw_opaque_regions: false,
            debug_draw_damage: false,

            #[cfg(feature = "dbus")]
            dbus: None,
            #[cfg(feature = "dbus")]
            a11y_manager: None,
            #[cfg(feature = "dbus")]
            a11y,
            #[cfg(feature = "dbus")]
            inhibit_power_key_fd: None,

            ipc_server,
            ipc_outputs_changed: false,

            satellite: None,
            satellite_probe: None,

            #[cfg(feature = "xdp-gnome-screencast")]
            casting: screencasting,
        };

        swayward.reset_pointer_inactivity_timer();

        Ok(swayward)
    }

    pub fn insert_client(&mut self, client: NewClient) {
        let NewClient {
            client,
            restricted,
            credentials_unknown,
            security_context,
        } = client;

        let config = self.config.borrow();
        let data = Arc::new(ClientState {
            compositor_state: Default::default(),
            can_view_decoration_globals: config.prefer_no_csd,
            primary_selection_disabled: config.clipboard.disable_primary,
            restricted,
            credentials_unknown,
            xx_hotkey_serial: Default::default(),
            security_context,
        });

        if let Err(err) = self.display_handle.insert_client(client, data) {
            warn!("error inserting client: {err}");
        }
    }

    #[cfg(feature = "dbus")]
    pub fn inhibit_power_key(&mut self) -> anyhow::Result<()> {
        use smithay::reexports::rustix::io::{fcntl_setfd, FdFlags};

        let conn = zbus::blocking::Connection::system()?;

        let message = conn.call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            "Inhibit",
            &(
                "handle-power-key",
                "swayward",
                "Power key handling",
                "block",
            ),
        )?;

        let fd: zbus::zvariant::OwnedFd = message.body().deserialize()?;

        // Don't leak the fd to child processes.
        if let Err(err) = fcntl_setfd(&fd, FdFlags::CLOEXEC) {
            warn!("error setting CLOEXEC on inhibit fd: {err:?}");
        };

        self.inhibit_power_key_fd = Some(fd);

        Ok(())
    }

    /// Activates the pointer constraint if necessary according to the current pointer contents.
    ///
    /// Make sure the pointer location and contents are up to date before calling this.
    pub fn maybe_activate_pointer_constraint(&self) {
        if self.is_locked() {
            return;
        }

        let Some((surface, surface_loc)) = &self.pointer_contents.surface else {
            return;
        };

        let pointer = self.seat.get_pointer().unwrap();
        if Some(surface) != pointer.current_focus().as_ref() {
            return;
        }

        with_pointer_constraint(surface, &pointer, |constraint| {
            let Some(constraint) = constraint else { return };

            if constraint.is_active() {
                return;
            }

            // Constraint does not apply if not within region.
            if let Some(region) = constraint.region() {
                let pointer_pos = pointer.current_location();
                let pos_within_surface = pointer_pos - *surface_loc;
                if !region.contains(pos_within_surface.to_i32_round()) {
                    return;
                }
            }

            constraint.activate();
        });
    }

    pub fn focus_layer_surface_if_on_demand(&mut self, surface: Option<LayerSurface>) {
        if let Some(surface) = surface {
            if surface.cached_state().keyboard_interactivity
                == wlr_layer::KeyboardInteractivity::OnDemand
            {
                if self.layer_shell_on_demand_focus.as_ref() != Some(&surface) {
                    self.layer_shell_on_demand_focus = Some(surface);

                    // FIXME: granular.
                    self.queue_redraw_all();
                }

                return;
            }
        }

        // Something else got clicked, clear on-demand layer-shell focus.
        if self.layer_shell_on_demand_focus.is_some() {
            self.layer_shell_on_demand_focus = None;

            // FIXME: granular.
            self.queue_redraw_all();
        }
    }

    pub fn focus_panel(&mut self, forward: bool) {
        let Some(output) = self.layout.active_output().cloned() else {
            return;
        };
        let layers = layer_map_for_output(&output);

        // The order matches how update_keyboard_focus() generally works.
        #[allow(clippy::mutable_key_type)]
        let mapped = &self.mapped_layer_surfaces;
        let layers = |layer| layers.layers_on(layer).rev();
        let sequence = || {
            let above = layers(Layer::Overlay).chain(layers(Layer::Top));
            let below = layers(Layer::Bottom).chain(layers(Layer::Background));
            above.chain(below).filter(|surface| {
                let mapped = mapped.get(surface);
                mapped.is_some_and(|m| !m.place_within_backdrop())
                    && surface.cached_state().keyboard_interactivity
                        == wlr_layer::KeyboardInteractivity::OnDemand
            })
        };

        // Some value massaging to iterate either forward or back without boxing.
        let mut f = sequence();
        let mut b;
        let seq: &mut dyn Iterator<Item = _> = if forward {
            &mut f
        } else {
            b = f.rev();
            &mut b
        };

        // If we have an on-demand focus, find it in the sequence and focus the next one.
        let mut found = self.layer_shell_on_demand_focus.is_none();
        for surface in seq {
            if found {
                self.layer_shell_on_demand_focus = Some(surface.clone());
                self.queue_redraw(&output);
                return;
            }

            if self.layer_shell_on_demand_focus.as_ref() == Some(surface) {
                found = true;
            }
        }

        if found {
            // The focused surface was last; go back to layout.
            self.layer_shell_on_demand_focus = None;
        } else {
            // Went through all layers and didn't find ours; focus the first one if any.
            let mut seq = sequence();
            let next = if forward { seq.next() } else { seq.next_back() };
            self.layer_shell_on_demand_focus = next.cloned();
        }

        self.queue_redraw(&output);
    }

    /// Tries to find and return the root shell surface for a given surface.
    ///
    /// I.e. for popups, this function will try to find the parent toplevel or layer surface. For
    /// regular subsurfaces, it will find the root surface.
    pub fn find_root_shell_surface(&self, surface: &WlSurface) -> WlSurface {
        let Some(root) = self.root_surface.get(surface) else {
            return surface.clone();
        };

        if let Some(popup) = self.popups.find_popup(root) {
            return find_popup_root_surface(&popup).unwrap_or_else(|_| root.clone());
        }

        root.clone()
    }

    #[cfg(feature = "dbus")]
    pub fn on_ipc_outputs_changed(&self) {
        let _span = tracy_client::span!("Swayward::on_ipc_outputs_changed");

        let Some(dbus) = &self.dbus else { return };
        let Some(conn_display_config) = dbus.conn_display_config.clone() else {
            return;
        };

        let res = thread::Builder::new()
            .name("DisplayConfig MonitorsChanged Emitter".to_owned())
            .spawn(move || {
                use crate::dbus::mutter_display_config::DisplayConfig;
                let _span = tracy_client::span!("MonitorsChanged");
                let iface = match conn_display_config
                    .object_server()
                    .interface::<_, DisplayConfig>("/org/gnome/Mutter/DisplayConfig")
                {
                    Ok(iface) => iface,
                    Err(err) => {
                        warn!("error getting DisplayConfig interface: {err:?}");
                        return;
                    }
                };

                async_io::block_on(async move {
                    if let Err(err) = DisplayConfig::monitors_changed(iface.signal_emitter()).await
                    {
                        warn!("error emitting MonitorsChanged: {err:?}");
                    }
                });
            });

        if let Err(err) = res {
            warn!("error spawning a thread to send MonitorsChanged: {err:?}");
        }
    }

    pub fn do_screen_transition(&mut self, renderer: &mut GlesRenderer, delay_ms: Option<u16>) {
        let _span = tracy_client::span!("Swayward::do_screen_transition");

        if self.is_locked() {
            return;
        }

        self.update_render_elements(None);

        let textures: Vec<_> = self
            .output_state
            .keys()
            .cloned()
            .filter_map(|output| {
                let size = output.current_mode().unwrap().size;
                let transform = output.current_transform();

                let scale = Scale::from(output.current_scale().fractional_scale());
                let targets = [
                    RenderTarget::Output,
                    RenderTarget::Screencast,
                    RenderTarget::ScreenCapture,
                ];
                let textures = targets.map(|target| {
                    let ctx = RenderCtx {
                        renderer,
                        target,
                        xray: None,
                    };
                    let elements = self.render_to_vec(ctx, &output, false);
                    let elements = elements.iter().rev();

                    let res = render_to_texture(
                        renderer,
                        size,
                        scale,
                        transform,
                        Fourcc::Abgr8888,
                        elements,
                    );

                    if let Err(err) = &res {
                        warn!("error rendering output {}: {err:?}", output.name());
                    }

                    res
                });

                if textures.iter().any(|res| res.is_err()) {
                    return None;
                }

                let textures = textures.map(|res| {
                    let texture = res.unwrap().0;
                    TextureBuffer::from_texture(
                        renderer,
                        texture,
                        scale,
                        transform,
                        Vec::new(), // We want windows below to get frame callbacks.
                    )
                });

                Some((output, textures))
            })
            .collect();

        let delay = delay_ms.map_or(screen_transition::DELAY, |d| {
            Duration::from_millis(u64::from(d))
        });

        for (output, from_texture) in textures {
            let state = self.output_state.get_mut(&output).unwrap();
            state.screen_transition = Some(ScreenTransition::new(
                from_texture,
                delay,
                self.clock.clone(),
            ));
        }

        // We don't actually need to queue a redraw because the point is to freeze the screen for a
        // bit, and even if the delay was zero, we're drawing the same contents anyway.
    }

    pub fn recompute_window_rules(&mut self) {
        let _span = tracy_client::span!("Swayward::recompute_window_rules");

        let changed = {
            let window_rules = &self.config.borrow().window_rules;

            for unmapped in self.unmapped_windows.values_mut() {
                let new_rules = ResolvedWindowRules::compute(
                    window_rules,
                    WindowRef::Unmapped(unmapped),
                    self.is_at_startup,
                );
                if let InitialConfigureState::Configured { rules, .. } = &mut unmapped.state {
                    *rules = new_rules;
                }
            }

            let mut windows = vec![];
            self.layout.with_windows_mut(|mapped, _| {
                if mapped.recompute_window_rules(window_rules, self.is_at_startup) {
                    windows.push(mapped.window.clone());
                }
            });
            let changed = !windows.is_empty();
            for win in windows {
                self.layout.update_window(&win, None);
            }
            changed
        };

        if changed {
            // FIXME: granular.
            self.queue_redraw_all();
        }
    }

    pub fn recompute_layer_rules(&mut self) {
        let _span = tracy_client::span!("Swayward::recompute_layer_rules");

        let mut changed = false;
        {
            let config = self.config.borrow();
            let rules = &config.layer_rules;

            for mapped in self.mapped_layer_surfaces.values_mut() {
                if mapped.recompute_layer_rules(rules, self.is_at_startup) {
                    changed = true;
                    mapped.update_config(&config);
                }
            }
        }

        if changed {
            // FIXME: granular.
            self.queue_redraw_all();
        }
    }

    pub fn reset_pointer_inactivity_timer(&mut self) {
        if self.pointer_inactivity_timer_got_reset {
            return;
        }

        let _span = tracy_client::span!("Swayward::reset_pointer_inactivity_timer");

        if let Some(token) = self.pointer_inactivity_timer.take() {
            self.event_loop.remove(token);
        }

        let Some(timeout_ms) = self.config.borrow().cursor.hide_after_inactive_ms else {
            return;
        };

        let duration = Duration::from_millis(timeout_ms as u64);
        let timer = Timer::from_duration(duration);
        let token = self
            .event_loop
            .insert_source(timer, move |_, _, state| {
                state.swayward.pointer_inactivity_timer = None;

                // If the pointer is already invisible, don't reset it back to Hidden causing one
                // frame of hover.
                if state.swayward.pointer_visibility.is_visible() {
                    state.swayward.pointer_visibility = PointerVisibility::Hidden;
                    state.swayward.queue_redraw_all();
                }

                TimeoutAction::Drop
            })
            .unwrap();
        self.pointer_inactivity_timer = Some(token);

        self.pointer_inactivity_timer_got_reset = true;
    }

    pub fn notify_activity(&mut self) {
        if self.notified_activity_this_iteration {
            return;
        }

        let _span = tracy_client::span!("Swayward::notify_activity");

        self.idle_notifier_state.notify_activity(&self.seat);

        self.notified_activity_this_iteration = true;
    }
}

pub struct NewClient {
    pub client: UnixStream,
    pub restricted: bool,
    pub credentials_unknown: bool,
    pub security_context: Option<SecurityContextMetadata>,
}

impl State {
    pub(crate) fn set_binding_mode(&mut self, mode: String) {
        self.swayward.binding_mode = mode;
        self.refresh_binding_modifiers();
    }

    pub(crate) fn refresh_binding_modifiers(&mut self) {
        let config = self.swayward.config.borrow();
        let mod_key = self.backend.mod_key(&config);
        self.swayward.pointer_bind_modifiers =
            PointerBindModifiers::new(&config, &self.swayward.binding_mode, mod_key);
    }

    pub fn release_held_inputs(&mut self, _time: InputTime) {
        if let Some(bind) = self.swayward.held_release_bind.take() {
            self.handle_bind(bind);
        }
        let protocol_releases = std::mem::take(&mut self.swayward.pending_protocol_release_binds);
        for (_, bind) in protocol_releases {
            self.handle_bind(bind);
        }
        let release_buttons = std::mem::take(&mut self.swayward.held_release_buttons);
        for (_, bind) in release_buttons {
            self.handle_bind(bind);
        }
        self.swayward.suppressed_keys.clear();
        self.swayward.suppressed_buttons.clear();
        self.stop_key_repeat();
    }

    /// Stops the ongoing repeat of a bind and of a key held for a client.
    pub(crate) fn stop_key_repeat(&mut self) {
        if let Some(token) = self.swayward.bind_repeat_timer.take() {
            self.swayward.event_loop.remove(token);
        }
        self.swayward.key_repeat.stop();
    }

    pub fn update_keyboard_leds(&mut self, led_state: LedState) {
        let keyboards = self
            .swayward
            .devices
            .iter()
            .filter(|device| device.has_capability(input::DeviceCapability::Keyboard))
            .cloned();

        for mut keyboard in keyboards {
            keyboard.led_update(led_state.into());
        }
    }

    pub fn current_keyboard_state(&mut self) -> SavedKeyboardState {
        let keyboard = self.swayward.seat.get_keyboard().unwrap();
        let mods = keyboard.modifier_state();
        let layout = keyboard.with_xkb_state(self, |context| {
            context.xkb().lock().unwrap().active_layout()
        });
        SavedKeyboardState {
            layout: Some(layout),
            caps_lock: Some(mods.caps_lock),
            num_lock: Some(mods.num_lock),
        }
    }

    pub fn keyboard_state_to_restore(&mut self) -> SavedKeyboardState {
        if let Some(vk) = &self.swayward.virtual_keyboard_keymap {
            vk.saved
        } else {
            self.current_keyboard_state()
        }
    }

    pub fn restore_keyboard_state(&mut self, state: SavedKeyboardState) {
        let keyboard = self.swayward.seat.get_keyboard().unwrap();

        let mut mods = keyboard.modifier_state();
        let mut mods_changed = false;
        if let Some(caps_lock) = state.caps_lock {
            if mods.caps_lock != caps_lock {
                mods.caps_lock = caps_lock;
                mods_changed = true;
            }
        }
        if let Some(num_lock) = state.num_lock {
            if mods.num_lock != num_lock {
                mods.num_lock = num_lock;
                mods_changed = true;
            }
        }
        if mods_changed {
            keyboard.set_modifier_state(mods);
            self.update_keyboard_leds(keyboard.led_state());
            keyboard.advertise_modifier_state(self);
        }

        if let Some(layout) = state.layout {
            keyboard.with_xkb_state(self, |mut context| {
                let (exists, current) = {
                    let xkb = context.xkb().lock().unwrap();
                    (xkb.layouts().any(|l| l == layout), xkb.active_layout())
                };
                if exists && current != layout {
                    context.set_layout(layout);
                }
            });
        }
    }

    pub fn load_configured_keymap(&mut self) {
        let mut xkb = self.swayward.config.borrow().input.keyboard.xkb.clone();
        let mut set_xkb_config = true;

        if let Some(XkbFile(Some(keymap))) = xkb.file.take() {
            if let Err(err) = self.set_xkb_file_content(keymap) {
                warn!("error loading xkb_file: {err:?}");
            } else {
                set_xkb_config = false;
            }
        }

        if set_xkb_config {
            if xkb == swayward_config::Xkb::default() {
                trace!("using xkb from locale1");
                xkb = self.swayward.xkb_from_locale1.clone().unwrap_or_default();
            }

            self.set_xkb_config(xkb.to_xkb_config());
        }

        self.ipc_keyboard_layouts_changed();
    }

    #[cfg(feature = "dbus")]
    pub fn on_gnome_shell_msg(&mut self, msg: ShellToNiri) {
        match msg {
            ShellToNiri::GrabAccelerators {
                accelerators,
                results: tx,
            } => {
                let results = self
                    .swayward
                    .global_shortcuts_portal_binds
                    .grab_accelerators(&accelerators);

                if let Err(err) = tx.send_blocking(results) {
                    warn!("error sending grab accelerators result to gnome shell: {err:?}");
                }

                let config = self.swayward.config.borrow();
                let global_shortcuts = &self.swayward.global_shortcuts_portal_binds;
                let mod_key = self.backend.mod_key(&config);
                self.swayward
                    .xx_hotkey_state
                    .revoke_bound_by_compositor(|key| {
                        has_bind_shadowing_xx_hotkey(&config, global_shortcuts, mod_key, key)
                    });
            }
            ShellToNiri::UngrabAccelerators {
                actions,
                result: tx,
            } => {
                let result = self
                    .swayward
                    .global_shortcuts_portal_binds
                    .ungrab_accelerators(&actions);

                if let Err(err) = tx.send_blocking(result) {
                    warn!("error sending ungrab accelerators result to gnome shell: {err:?}");
                }
            }
        }
    }

    pub fn refresh_image_copy_capture(&mut self) {
        if self.swayward.image_copy_sessions.is_empty()
            && self.swayward.image_copy_cursor_sessions.is_empty()
        {
            return;
        }

        let _span = tracy_client::span!("State::refresh_image_copy_capture");

        fn live_output(
            swayward: &Swayward,
            source: &smithay::wayland::image_capture_source::ImageCaptureSource,
        ) -> Option<Output> {
            image_copy_capture_impl::source_output(source)
                .filter(|output| swayward.output_state.contains_key(output))
        }

        let mut sessions = mem::take(&mut self.swayward.image_copy_sessions);
        sessions.retain_mut(|s| {
            use image_copy_capture_impl::{output_capture_constraints, window_capture_constraints};
            use smithay::utils::Buffer as BufferCoords;
            use smithay::wayland::image_copy_capture::CaptureFailureReason;

            let source = s.session.source();

            let constraints = if let Some(id) = image_copy_capture_impl::source_mapped_id(&source) {
                let Some((mapped, o)) = self.swayward.find_mapped_output_by_id(id) else {
                    return false;
                };
                let Some(output) = o else {
                    return true;
                };
                if !self.swayward.output_state.contains_key(output) {
                    return false;
                }
                let scale = Scale::from(output.current_scale().fractional_scale());
                let size = mapped.capture_bbox(scale).size;
                let size = Size::<i32, BufferCoords>::from((size.w, size.h));
                if s.session
                    .current_constraints()
                    .is_some_and(|c| c.size == size)
                {
                    return true;
                }

                let render_node = self.backend.primary_render_node();
                self.backend.with_primary_renderer(|renderer| {
                    window_capture_constraints(renderer, render_node, mapped, output)
                })
            } else if let Some(output) = live_output(&self.swayward, &source) {
                let Some(mode) = output.current_mode() else {
                    return false;
                };
                let size = Size::<i32, BufferCoords>::from((mode.size.w, mode.size.h));
                if s.session.current_constraints().map(|c| c.size) == Some(size) {
                    return true;
                }

                let render_node = self.backend.primary_render_node();
                self.backend
                    .with_primary_renderer(|renderer| {
                        output_capture_constraints(renderer, render_node, &output)
                    })
                    .flatten()
            } else {
                return false;
            };
            let Some(constraints) = constraints else {
                return false;
            };

            if let Some(frame) = s.pending_frame.take() {
                frame.fail(CaptureFailureReason::BufferConstraints);
            }
            s.session.update_constraints(constraints);

            true
        });
        if !self.swayward.image_copy_sessions.is_empty() {
            error!("session added while refreshing image-copy-capture sessions");
            sessions.append(&mut self.swayward.image_copy_sessions);
        }
        self.swayward.image_copy_sessions = sessions;

        let mut cursor_sessions = mem::take(&mut self.swayward.image_copy_cursor_sessions);
        cursor_sessions.retain(|s| {
            let source = s.session.source();

            if let Some(id) = image_copy_capture_impl::source_mapped_id(&source) {
                self.swayward.find_mapped_output_by_id(id).is_some()
            } else {
                live_output(&self.swayward, &source).is_some()
            }
        });
        if !self.swayward.image_copy_cursor_sessions.is_empty() {
            error!("cursor session added while refreshing image-copy-capture sessions");
            cursor_sessions.append(&mut self.swayward.image_copy_cursor_sessions);
        }
        self.swayward.image_copy_cursor_sessions = cursor_sessions;
        // Don't leak dead sessions (they take memory and smithay scans them every time).
        self.swayward.image_copy_capture_state.cleanup();
    }
}

impl Swayward {
    pub fn should_ignore_power_key(&self) -> bool {
        self.ignore_power_key_until
            .is_some_and(|until| get_monotonic_time() < until)
    }

    pub fn find_mapped_output_by_id(&self, id: MappedId) -> Option<(&Mapped, Option<&Output>)> {
        let (mon, mapped) = self.layout.windows().find(|(_, m)| m.id() == id)?;
        Some((mapped, mon.map(|mon| mon.output())))
    }

    fn capture_image_copy_frame(
        &self,
        renderer: &mut GlesRenderer,
        s: &mut ImageCopySession,
        damage: Vec<Rectangle<i32, smithay::utils::Buffer>>,
        transform: Transform,
        buffer_size: Size<i32, smithay::utils::Buffer>,
        elements: &[impl smithay::backend::renderer::element::RenderElement<GlesRenderer>],
        states: RenderElementStates,
        target_presentation_time: Duration,
    ) -> bool {
        use smithay::wayland::image_copy_capture::CaptureFailureReason;

        let frame = s.pending_frame.take().unwrap();
        let buffer = frame.buffer();
        let Some(capture_buffer) = image_copy_capture_impl::capture_buffer(&buffer, buffer_size)
        else {
            frame.fail(CaptureFailureReason::BufferConstraints);
            return false;
        };

        let res = capture_buffer.render(renderer, &mut s.damage_tracker, elements, states);
        match res {
            Ok(sync) => {
                image_copy_capture_impl::frame_success_after_sync(
                    frame,
                    transform,
                    damage,
                    target_presentation_time,
                    sync,
                    &self.event_loop,
                );
                true
            }
            Err(err) => {
                warn!("error rendering for image copy capture: {err:?}");
                frame.fail(CaptureFailureReason::Unknown);
                false
            }
        }
    }

    pub fn render_for_image_copy_capture(
        &mut self,
        renderer: &mut GlesRenderer,
        output: &Output,
        target_presentation_time: Duration,
    ) {
        use smithay::utils::Buffer as BufferCoords;

        let Some(mode) = output.current_mode() else {
            return;
        };

        let _span = tracy_client::span!("Swayward::render_for_image_copy_capture");

        let size = mode.size;
        let scale: Scale<f64> = output.current_scale().fractional_scale().into();
        let transform = output.current_transform();

        let mut cached_elements: [Option<Vec<_>>; 2] = [None, None];

        let mut sessions = mem::take(&mut self.image_copy_sessions);
        for s in &mut sessions {
            if s.pending_frame.is_none() {
                continue;
            }

            let Some(s_output) = image_copy_capture_impl::source_output(&s.session.source()) else {
                continue;
            };
            if s_output != *output {
                continue;
            }

            reset_damage_tracker_if_changed(&mut s.damage_tracker, size, scale, transform);

            let draw_cursor = s.session.draw_cursor();
            let cached = &mut cached_elements[usize::from(draw_cursor)];
            let elements = cached.get_or_insert_with(|| {
                let ctx = RenderCtx {
                    renderer: &mut *renderer,
                    target: RenderTarget::ScreenCapture,
                    xray: None,
                };
                let mut elements = Vec::new();
                self.render(ctx, output, draw_cursor, &mut |elem| {
                    elements.push(elem);
                });
                elements
            });

            let (damage, states) = s.damage_tracker.damage_output(1, elements).unwrap();
            let Some(damage) = damage else {
                continue;
            };

            let physical_size = transform.transform_size(size);
            let damage: Vec<Rectangle<i32, BufferCoords>> = damage
                .iter()
                .map(|dmg| {
                    dmg.to_logical(1)
                        .to_buffer(1, transform.invert(), &physical_size.to_logical(1))
                })
                .collect();

            let buffer_size = Size::<i32, BufferCoords>::from((size.w, size.h));
            if !self.capture_image_copy_frame(
                renderer,
                s,
                damage,
                transform,
                buffer_size,
                elements,
                states,
                target_presentation_time,
            ) {
                s.damage_tracker = OutputDamageTracker::new(size, scale, transform);
            }
        }

        if !self.image_copy_sessions.is_empty() {
            error!("session added while rendering image-copy-capture frame");
            sessions.append(&mut self.image_copy_sessions);
        }
        self.image_copy_sessions = sessions;
    }

    pub fn render_windows_for_image_copy_capture(
        &mut self,
        renderer: &mut GlesRenderer,
        output: &Output,
        target_presentation_time: Duration,
    ) {
        use smithay::utils::Buffer as BufferCoords;

        let _span = tracy_client::span!("Swayward::render_windows_for_image_copy_capture");
        if self.is_locked() {
            return;
        }

        let scale: Scale<f64> = output.current_scale().fractional_scale().into();

        let mut sessions = mem::take(&mut self.image_copy_sessions);
        for s in &mut sessions {
            if s.pending_frame.is_none() {
                continue;
            }

            let source = s.session.source();
            let Some(id) = image_copy_capture_impl::source_mapped_id(&source) else {
                continue;
            };
            let Some((mapped, Some(win_output))) = self.find_mapped_output_by_id(id) else {
                continue;
            };
            if *win_output != *output {
                continue;
            }

            let bbox = mapped.capture_bbox(scale);
            let size = bbox.size;
            let buffer_size = Size::<_, BufferCoords>::from((size.w, size.h));

            reset_damage_tracker_if_changed(&mut s.damage_tracker, size, scale, Transform::Normal);

            let mut elements = Vec::new();
            if s.session.draw_cursor() && self.pointer_visibility.is_visible() {
                if let Some((_, win_pos)) = self.pointer_pos_for_window_cast(mapped) {
                    let buf_pos = win_pos + bbox.loc.to_f64().to_logical(scale);
                    let pos = buf_pos.to_physical_precise_round(scale).upscale(-1);
                    self.render_pointer(renderer, output, &mut |elem| {
                        elements.push(WindowCaptureRenderElement::Pointer(
                            RelocateRenderElement::from_element(elem, pos, Relocate::Relative),
                        ));
                    });
                }
            }

            mapped.render_for_screen_cast(renderer, scale, &mut |elem| {
                elements.push(WindowCaptureRenderElement::Window(elem));
            });

            let (damage, states) = s.damage_tracker.damage_output(1, &elements).unwrap();
            let Some(damage) = damage else {
                continue;
            };

            let damage: Vec<Rectangle<i32, BufferCoords>> = damage
                .iter()
                .map(|dmg| {
                    Rectangle::new(
                        (dmg.loc.x, dmg.loc.y).into(),
                        (dmg.size.w, dmg.size.h).into(),
                    )
                })
                .collect();

            if !self.capture_image_copy_frame(
                renderer,
                s,
                damage,
                Transform::Normal,
                buffer_size,
                &elements,
                states,
                target_presentation_time,
            ) {
                s.damage_tracker = OutputDamageTracker::new(size, scale, Transform::Normal);
            }
        }

        if !self.image_copy_sessions.is_empty() {
            error!("session added while rendering image-copy-capture frame");
            sessions.append(&mut self.image_copy_sessions);
        }
        self.image_copy_sessions = sessions;
    }

    pub fn render_for_image_copy_cursor_capture(
        &mut self,
        renderer: &mut GlesRenderer,
        output: &Output,
        target_presentation_time: Duration,
    ) {
        use smithay::wayland::image_copy_capture::CaptureFailureReason;

        let _span = tracy_client::span!("Swayward::render_for_image_copy_cursor_capture");

        let scale: Scale<f64> = output.current_scale().fractional_scale().into();
        let mut cached_cursor = None;

        let mut sessions = mem::take(&mut self.image_copy_cursor_sessions);
        for s in &mut sessions {
            if s.pending_frame.is_none() {
                continue;
            }

            let Some(s_output) =
                image_copy_capture_impl::source_session_output(self, &s.session.source())
            else {
                continue;
            };
            if s_output != *output {
                continue;
            }

            let (elements, geometry) = cached_cursor
                .get_or_insert_with(|| self.render_cursor_for_capture(renderer, output));

            let size_changed = s
                .session
                .current_constraints()
                .is_none_or(|c| (c.size.w, c.size.h) != (geometry.size.w, geometry.size.h));
            if size_changed {
                if let Some(frame) = s.pending_frame.take() {
                    frame.fail(CaptureFailureReason::BufferConstraints);
                }
                let constraints =
                    image_copy_capture_impl::cursor_capture_constraints(geometry.size);
                s.session.update_constraints(constraints);
                continue;
            }
            let size = Size::<i32, Physical>::new(geometry.size.w, geometry.size.h);

            reset_damage_tracker_if_changed(&mut s.damage_tracker, size, scale, Transform::Normal);

            let (damage, states) = s.damage_tracker.damage_output(1, elements).unwrap();
            if damage.is_none() {
                continue;
            }

            let frame = s.pending_frame.take().unwrap();
            let buffer = frame.buffer();
            let capture_buffer = image_copy_capture_impl::capture_buffer(&buffer, geometry.size);
            if !matches!(
                capture_buffer,
                Some(crate::render_helpers::CaptureBuffer::Shm(_))
            ) {
                frame.fail(CaptureFailureReason::BufferConstraints);
                s.damage_tracker = OutputDamageTracker::new(size, scale, Transform::Normal);
                continue;
            }

            let res = crate::render_helpers::render_to_shm(
                renderer,
                &mut s.damage_tracker,
                &buffer,
                elements,
                states,
            );
            match res {
                Ok(()) => {
                    s.session
                        .set_cursor_hotspot((geometry.hotspot.x, geometry.hotspot.y));

                    let full_damage = vec![Rectangle::from_size(geometry.size)];
                    frame.success(Transform::Normal, full_damage, target_presentation_time);
                }
                Err(err) => {
                    warn!("error rendering for cursor capture: {err:?}");
                    frame.fail(CaptureFailureReason::Unknown);
                    s.damage_tracker = OutputDamageTracker::new(size, scale, Transform::Normal);
                }
            }
        }

        if !self.image_copy_cursor_sessions.is_empty() {
            error!("session added while rendering image-copy-capture frame");
            sessions.append(&mut self.image_copy_cursor_sessions);
        }
        self.image_copy_cursor_sessions = sessions;
    }

    pub fn render_cursor_for_capture(
        &self,
        renderer: &mut GlesRenderer,
        output: &Output,
    ) -> (
        Vec<RelocateRenderElement<PointerRenderElements<GlesRenderer>>>,
        CursorCaptureGeometry,
    ) {
        let output_scale = output.current_scale();
        let scale = Scale::from(output_scale.fractional_scale());

        let mut elements = Vec::new();
        self.render_pointer(renderer, output, &mut |elem| elements.push(elem));

        let geo = encompassing_geo(scale, elements.iter());
        let off = geo.loc.upscale(-1);

        let elements = elements
            .into_iter()
            .map(|elem| RelocateRenderElement::from_element(elem, off, Relocate::Relative))
            .collect();

        let output_loc = self.global_space.output_geometry(output).unwrap().loc;
        let pointer_loc = self
            .tablet_cursor_location
            .unwrap_or_else(|| self.seat.get_pointer().unwrap().current_location());
        let hotspot =
            (pointer_loc - output_loc.to_f64()).to_physical_precise_round(scale) - geo.loc;

        let mut size = Size::new(geo.size.w, geo.size.h);
        let hotspot = Point::new(hotspot.x, hotspot.y);

        if size.is_empty() {
            let int_scale = output_scale.integer_scale();
            let fallback = i32::from(self.config.borrow().cursor.xcursor_size) * int_scale;
            size = Size::from((fallback, fallback));
        }

        let geometry = CursorCaptureGeometry { size, hotspot };
        (elements, geometry)
    }

    pub fn refresh_image_copy_cursor_sessions(&mut self) {
        if self.image_copy_cursor_sessions.is_empty() {
            return;
        }

        let pointer_pos = self
            .tablet_cursor_location
            .unwrap_or_else(|| self.seat.get_pointer().unwrap().current_location());

        let mut sessions = mem::take(&mut self.image_copy_cursor_sessions);
        for s in &mut sessions {
            let source = s.session.source();

            let (mapped, output) =
                if let Some(id) = image_copy_capture_impl::source_mapped_id(&source) {
                    let Some((mapped, Some(output))) = self.find_mapped_output_by_id(id) else {
                        s.session.set_cursor_pos(None);
                        continue;
                    };
                    (Some(mapped), output.clone())
                } else {
                    let Some(output) = image_copy_capture_impl::source_output(&source) else {
                        s.session.set_cursor_pos(None);
                        continue;
                    };
                    (None, output)
                };

            let Some(output_geo) = self.global_space.output_geometry(&output) else {
                s.session.set_cursor_pos(None);
                continue;
            };

            let scale = Scale::from(output.current_scale().fractional_scale());

            let pos = if !self.pointer_visibility.is_visible() {
                None
            } else if let Some(mapped) = mapped {
                self.pointer_pos_for_window_cast(mapped)
                    .map(|(pointer_pos, win_pos)| {
                        let bbox = mapped.capture_bbox(scale);
                        let buf_pos = win_pos + bbox.loc.to_f64().to_logical(scale);
                        let ipos = (pointer_pos - output_geo.loc.to_f64() - buf_pos)
                            .to_physical_precise_round(scale);
                        Point::from((ipos.x, ipos.y))
                    })
            } else {
                self.outputs_overlapping_pointer.contains(&output).then(|| {
                    let pos: Point<i32, Physical> =
                        (pointer_pos - output_geo.loc.to_f64()).to_physical_precise_round(scale);
                    Point::from((pos.x, pos.y))
                })
            };
            s.session.set_cursor_pos(pos);
        }
        if !self.image_copy_cursor_sessions.is_empty() {
            error!("session added while rendering image-copy-capture frame");
            sessions.append(&mut self.image_copy_cursor_sessions);
        }
        self.image_copy_cursor_sessions = sessions;
    }
}

#[derive(Clone, Debug, Default)]
pub struct SecurityContextMetadata {
    pub sandbox_engine: Option<String>,
    pub app_id: Option<String>,
    pub instance_id: Option<String>,
}

pub struct ClientState {
    pub compositor_state: CompositorClientState,
    pub can_view_decoration_globals: bool,
    pub primary_selection_disabled: bool,
    /// Whether this client is denied from the restricted protocols such as security-context.
    pub restricted: bool,
    /// We cannot retrieve this client's socket credentials.
    pub credentials_unknown: bool,
    /// Serial and deadline for xdg-activation tokens minting from xx-hotkey.
    pub xx_hotkey_serial: Mutex<Option<(smithay::utils::Serial, Instant)>>,
    pub security_context: Option<SecurityContextMetadata>,
}

impl ClientState {
    pub fn can_create_xx_hotkey_activation_token(&self, serial: smithay::utils::Serial) -> bool {
        let mut guard = self.xx_hotkey_serial.lock().unwrap();
        if let Some((first_serial, deadline)) = *guard {
            if deadline <= Instant::now() {
                *guard = None;
                return false;
            }

            serial.is_no_older_than(&first_serial)
        } else {
            false
        }
    }

    pub fn store_xx_hotkey_serial(&self, serial: smithay::utils::Serial) {
        let now = Instant::now();
        let mut guard = self.xx_hotkey_serial.lock().unwrap();
        let first_serial = match *guard {
            Some((first_serial, deadline)) if now < deadline => first_serial,
            _ => serial,
        };
        *guard = Some((first_serial, now + XDG_ACTIVATION_TOKEN_TIMEOUT));
    }
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {}
    fn disconnected(&self, _client_id: ClientId, _reason: DisconnectReason) {}
}

fn scale_relocate_crop<E: Element>(
    elem: E,
    output_scale: Scale<f64>,
    zoom: f64,
    ws_geo: Rectangle<f64, Logical>,
) -> Option<CropRenderElement<RelocateRenderElement<RescaleRenderElement<E>>>> {
    let ws_geo = ws_geo.to_physical_precise_round(output_scale);
    let elem = RescaleRenderElement::from_element(elem, Point::from((0, 0)), zoom);
    let elem = RelocateRenderElement::from_element(elem, ws_geo.loc, Relocate::Relative);
    CropRenderElement::from_element(elem, output_scale, ws_geo)
}

fn reset_damage_tracker_if_changed(
    tracker: &mut OutputDamageTracker,
    size: Size<i32, Physical>,
    scale: Scale<f64>,
    transform: Transform,
) {
    let OutputModeSource::Static {
        size: last_size,
        scale: last_scale,
        transform: last_transform,
    } = tracker.mode().clone()
    else {
        unreachable!("damage tracker must have static mode");
    };

    if size != last_size || scale != last_scale || transform != last_transform {
        *tracker = OutputDamageTracker::new(size, scale, transform);
    }
}

swayward_render_elements! {
    WindowCaptureRenderElement<R> => {
        Window = crate::window::mapped::WindowCastRenderElements<R>,
        Pointer = RelocateRenderElement<PointerRenderElements<R>>,
    }
}

swayward_render_elements! {
    PointerRenderElements<R> => {
        Wayland = WaylandSurfaceRenderElement<R>,
        NamedPointer = MemoryRenderBufferRenderElement<R>,
    }
}

swayward_render_elements! {
    WindowScreenshotRenderElement<R> => {
        Layout = LayoutElementRenderElement<R>,
        Pointer = RelocateRenderElement<PointerRenderElements<R>>,
    }
}

swayward_render_elements! {
    OutputRenderElements<R> => {
        Monitor = MonitorRenderElement<R>,
        RescaledTile = RescaleRenderElement<TileRenderElement<R>>,
        LayerSurface = LayerSurfaceRenderElement<R>,
        RelocatedLayerSurface = CropRenderElement<RelocateRenderElement<RescaleRenderElement<
            LayerSurfaceRenderElement<R>
        >>>,
        RelocatedColor = CropRenderElement<RelocateRenderElement<RescaleRenderElement<
            SolidColorRenderElement
        >>>,
        Pointer = PointerRenderElements<R>,
        Wayland = WaylandSurfaceRenderElement<R>,
        SolidColor = SolidColorRenderElement,
        ScreenshotUi = ScreenshotUiRenderElement,
        WindowMruUi = WindowMruUiRenderElement<R>,
        ExitConfirmDialog = ExitConfirmDialogRenderElement,
        Texture = PrimaryGpuTextureRenderElement,
        // Used for the CPU-rendered panels.
        RelocatedMemoryBuffer = RelocateRenderElement<MemoryRenderBufferRenderElement<R>>,
    }
}
