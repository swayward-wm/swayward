#[derive(Debug)]
struct TestInput;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct TestDevice {
    name: &'static str,
    keyboard: bool,
    libinput: bool,
    touchpad: bool,
}

impl TestDevice {
    fn keyboard(name: &'static str) -> Self {
        Self {
            name,
            keyboard: true,
            libinput: false,
            touchpad: false,
        }
    }

    fn pointer(name: &'static str) -> Self {
        Self {
            name,
            keyboard: false,
            libinput: false,
            touchpad: false,
        }
    }

    fn libinput_pointer(name: &'static str) -> Self {
        Self {
            name,
            keyboard: false,
            libinput: true,
            touchpad: false,
        }
    }

    /// A libinput pointer that supports tap-to-click, which sway types as a
    /// touchpad.
    fn touchpad(name: &'static str) -> Self {
        Self {
            name,
            keyboard: false,
            libinput: true,
            touchpad: true,
        }
    }
}

impl crate::input::backend_ext::NiriInputDevice for TestDevice {
    fn is_touchpad(&self) -> bool {
        self.touchpad
    }

    fn sway_libinput(&self) -> Option<Value> {
        self.libinput.then(|| {
            serde_json::json!({
                "send_events": "enabled",
                "accel_speed": 0.0,
                "accel_profile": "adaptive",
                "natural_scroll": "disabled",
                "left_handed": "disabled",
                "middle_emulation": "disabled",
                "scroll_method": "none",
                "scroll_button": 274,
                "scroll_button_lock": "disabled"
            })
        })
    }

    fn output(&self, _state: &crate::swayward::State) -> Option<smithay::output::Output> {
        None
    }
}

impl smithay::backend::input::Device for TestDevice {
    fn id(&self) -> String {
        self.name.into()
    }

    fn name(&self) -> String {
        self.name.into()
    }

    fn has_capability(&self, capability: smithay::backend::input::DeviceCapability) -> bool {
        capability
            == if self.keyboard {
                smithay::backend::input::DeviceCapability::Keyboard
            } else {
                smithay::backend::input::DeviceCapability::Pointer
            }
    }

    fn usb_id(&self) -> Option<(u32, u32)> {
        self.libinput.then_some((16518, 1133))
    }

    fn syspath(&self) -> Option<std::path::PathBuf> {
        None
    }
}

#[derive(Debug)]
struct TestKeyEvent {
    device: TestDevice,
    key: u32,
    count: u32,
    state: smithay::backend::input::KeyState,
}

#[derive(Debug)]
struct TestButtonEvent {
    device: TestDevice,
    button: u32,
    state: smithay::backend::input::ButtonState,
}

#[derive(Debug)]
struct TestSwitchEvent {
    device: TestDevice,
    switch: smithay::backend::input::Switch,
    state: smithay::backend::input::SwitchState,
}

/// Absolute pointer motion, so a test can drive an interactive drag.
///
/// Without this the conformance adapter could only teleport the cursor with
/// `Swayward::move_cursor`, which updates pointer contents but never reaches the
/// pointer grab, so `Layout::interactive_move_update` never ran and a dragged
/// window never moved.
#[derive(Debug)]
struct TestMotionAbsoluteEvent {
    device: TestDevice,
    x: f64,
    y: f64,
    output_size: smithay::utils::Size<f64, smithay::utils::Logical>,
}

#[derive(Debug)]
struct TestAxisEvent {
    device: TestDevice,
    source: smithay::backend::input::AxisSource,
    /// v120 for a wheel, pixels for a finger.
    horizontal: f64,
    vertical: f64,
}

impl smithay::backend::input::Event<TestInput> for TestKeyEvent {
    fn time(&self) -> smithay::backend::input::InputTime {
        smithay::backend::input::InputTime::from_millis(1)
    }

    fn device(&self) -> TestDevice {
        self.device
    }
}

impl smithay::backend::input::Event<TestInput> for TestSwitchEvent {
    fn time(&self) -> smithay::backend::input::InputTime {
        smithay::backend::input::InputTime::from_millis(1)
    }

    fn device(&self) -> TestDevice {
        self.device
    }
}

impl smithay::backend::input::SwitchToggleEvent<TestInput> for TestSwitchEvent {
    fn switch(&self) -> Option<smithay::backend::input::Switch> {
        Some(self.switch)
    }

    fn state(&self) -> smithay::backend::input::SwitchState {
        self.state
    }
}

impl smithay::backend::input::Event<TestInput> for TestButtonEvent {
    fn time(&self) -> smithay::backend::input::InputTime {
        smithay::backend::input::InputTime::from_millis(1)
    }

    fn device(&self) -> TestDevice {
        self.device
    }
}

impl smithay::backend::input::Event<TestInput> for TestAxisEvent {
    fn time(&self) -> smithay::backend::input::InputTime {
        smithay::backend::input::InputTime::from_millis(1)
    }

    fn device(&self) -> TestDevice {
        self.device
    }
}

impl TestAxisEvent {
    fn raw_amount(&self, axis: smithay::backend::input::Axis) -> f64 {
        match axis {
            smithay::backend::input::Axis::Horizontal => self.horizontal,
            smithay::backend::input::Axis::Vertical => self.vertical,
        }
    }
}

impl smithay::backend::input::PointerAxisEvent<TestInput> for TestAxisEvent {
    fn amount(&self, axis: smithay::backend::input::Axis) -> Option<f64> {
        (self.source == smithay::backend::input::AxisSource::Finger).then(|| self.raw_amount(axis))
    }

    fn amount_v120(&self, axis: smithay::backend::input::Axis) -> Option<f64> {
        (self.source == smithay::backend::input::AxisSource::Wheel).then(|| self.raw_amount(axis))
    }

    fn source(&self) -> smithay::backend::input::AxisSource {
        self.source
    }

    fn relative_direction(
        &self,
        _axis: smithay::backend::input::Axis,
    ) -> smithay::backend::input::AxisRelativeDirection {
        smithay::backend::input::AxisRelativeDirection::Identical
    }
}

impl smithay::backend::input::PointerButtonEvent<TestInput> for TestButtonEvent {
    fn button_code(&self) -> u32 {
        self.button
    }

    fn state(&self) -> smithay::backend::input::ButtonState {
        self.state
    }
}

impl smithay::backend::input::Event<TestInput> for TestMotionAbsoluteEvent {
    fn time(&self) -> smithay::backend::input::InputTime {
        smithay::backend::input::InputTime::from_millis(1)
    }

    fn device(&self) -> TestDevice {
        self.device
    }
}

impl smithay::backend::input::AbsolutePositionEvent<TestInput> for TestMotionAbsoluteEvent {
    fn x(&self) -> f64 {
        self.x
    }

    fn y(&self) -> f64 {
        self.y
    }

    fn x_transformed(&self, width: i32) -> f64 {
        self.x * f64::from(width) / self.output_size.w
    }

    fn y_transformed(&self, height: i32) -> f64 {
        self.y * f64::from(height) / self.output_size.h
    }
}

impl smithay::backend::input::PointerMotionAbsoluteEvent<TestInput> for TestMotionAbsoluteEvent {}

impl smithay::backend::input::KeyboardKeyEvent<TestInput> for TestKeyEvent {
    fn key_code(&self) -> smithay::backend::input::Keycode {
        self.key.into()
    }

    fn state(&self) -> smithay::backend::input::KeyState {
        self.state
    }

    fn count(&self) -> u32 {
        self.count
    }
}

#[derive(Debug)]
struct TestSwipeBeginEvent {
    device: TestDevice,
    fingers: u32,
}

impl smithay::backend::input::Event<TestInput> for TestSwipeBeginEvent {
    fn time(&self) -> smithay::backend::input::InputTime {
        smithay::backend::input::InputTime::from_millis(1)
    }

    fn device(&self) -> TestDevice {
        self.device
    }
}

impl smithay::backend::input::GestureBeginEvent<TestInput> for TestSwipeBeginEvent {
    fn fingers(&self) -> u32 {
        self.fingers
    }
}

impl smithay::backend::input::GestureSwipeBeginEvent<TestInput> for TestSwipeBeginEvent {}

#[derive(Debug)]
struct TestPinchEvent {
    device: TestDevice,
    scale: f64,
}

impl smithay::backend::input::Event<TestInput> for TestPinchEvent {
    fn time(&self) -> smithay::backend::input::InputTime {
        smithay::backend::input::InputTime::from_millis(1)
    }

    fn device(&self) -> TestDevice {
        self.device
    }
}

impl smithay::backend::input::GestureBeginEvent<TestInput> for TestPinchEvent {
    fn fingers(&self) -> u32 {
        2
    }
}

impl smithay::backend::input::GesturePinchBeginEvent<TestInput> for TestPinchEvent {}

impl smithay::backend::input::GesturePinchUpdateEvent<TestInput> for TestPinchEvent {
    fn delta_x(&self) -> f64 {
        3.
    }

    fn delta_y(&self) -> f64 {
        4.
    }

    fn scale(&self) -> f64 {
        self.scale
    }

    fn rotation(&self) -> f64 {
        5.
    }
}

/// One finger on a touchscreen, positioned as a fraction of the output.
#[derive(Debug, Clone, Copy)]
struct TestTouchEvent {
    x: f64,
    y: f64,
}

impl smithay::backend::input::Event<TestInput> for TestTouchEvent {
    fn time(&self) -> smithay::backend::input::InputTime {
        smithay::backend::input::InputTime::from_millis(1)
    }

    fn device(&self) -> TestDevice {
        TestDevice::pointer("test touchscreen")
    }
}

impl smithay::backend::input::AbsolutePositionEvent<TestInput> for TestTouchEvent {
    fn x(&self) -> f64 {
        self.x
    }

    fn y(&self) -> f64 {
        self.y
    }

    fn x_transformed(&self, width: i32) -> f64 {
        self.x * f64::from(width)
    }

    fn y_transformed(&self, height: i32) -> f64 {
        self.y * f64::from(height)
    }
}

impl smithay::backend::input::TouchEvent<TestInput> for TestTouchEvent {
    fn slot(&self) -> smithay::backend::input::TouchSlot {
        Some(0).into()
    }
}

impl smithay::backend::input::TouchDownEvent<TestInput> for TestTouchEvent {}
impl smithay::backend::input::TouchMotionEvent<TestInput> for TestTouchEvent {}
impl smithay::backend::input::TouchUpEvent<TestInput> for TestTouchEvent {}
impl smithay::backend::input::TouchFrameEvent<TestInput> for TestTouchEvent {}

/// A button on a stylus held over the tablet. Its axes never move.
#[derive(Debug)]
struct TestStylusButtonEvent(TestButtonEvent);

impl TestStylusButtonEvent {
    const TOOL: smithay::backend::input::TabletToolDescriptor =
        smithay::backend::input::TabletToolDescriptor {
            tool_type: smithay::backend::input::TabletToolType::Pen,
            hardware_serial: 1,
            hardware_id_wacom: 1,
            capabilities: smithay::backend::input::TabletToolCapabilities::empty(),
        };
}

impl smithay::backend::input::Event<TestInput> for TestStylusButtonEvent {
    fn time(&self) -> smithay::backend::input::InputTime {
        smithay::backend::input::InputTime::from_millis(1)
    }

    fn device(&self) -> TestDevice {
        self.0.device
    }
}

impl smithay::backend::input::AbsolutePositionEvent<TestInput> for TestStylusButtonEvent {
    fn x(&self) -> f64 {
        0.
    }

    fn y(&self) -> f64 {
        0.
    }

    fn x_transformed(&self, _width: i32) -> f64 {
        0.
    }

    fn y_transformed(&self, _height: i32) -> f64 {
        0.
    }
}

impl smithay::backend::input::TabletToolEvent<TestInput> for TestStylusButtonEvent {
    fn tool(&self) -> smithay::backend::input::TabletToolDescriptor {
        Self::TOOL
    }

    fn delta_x(&self) -> f64 {
        0.
    }

    fn delta_y(&self) -> f64 {
        0.
    }

    fn distance(&self) -> f64 {
        0.
    }

    fn distance_has_changed(&self) -> bool {
        false
    }

    fn pressure(&self) -> f64 {
        0.
    }

    fn pressure_has_changed(&self) -> bool {
        false
    }

    fn slider_position(&self) -> f64 {
        0.
    }

    fn slider_has_changed(&self) -> bool {
        false
    }

    fn tilt_x(&self) -> f64 {
        0.
    }

    fn tilt_x_has_changed(&self) -> bool {
        false
    }

    fn tilt_y(&self) -> f64 {
        0.
    }

    fn tilt_y_has_changed(&self) -> bool {
        false
    }

    fn rotation(&self) -> f64 {
        0.
    }

    fn rotation_has_changed(&self) -> bool {
        false
    }

    fn wheel_delta(&self) -> f64 {
        0.
    }

    fn wheel_delta_discrete(&self) -> i32 {
        0
    }

    fn wheel_has_changed(&self) -> bool {
        false
    }
}

impl smithay::backend::input::TabletToolButtonEvent<TestInput> for TestStylusButtonEvent {
    fn button(&self) -> u32 {
        self.0.button
    }

    fn seat_button_count(&self) -> u32 {
        1
    }

    fn button_state(&self) -> smithay::backend::input::ButtonState {
        self.0.state
    }
}

impl smithay::backend::input::InputBackend for TestInput {
    type Device = TestDevice;
    type KeyboardKeyEvent = TestKeyEvent;
    type PointerAxisEvent = TestAxisEvent;
    type PointerButtonEvent = TestButtonEvent;
    type PointerMotionEvent = smithay::backend::input::UnusedEvent;
    type PointerMotionAbsoluteEvent = TestMotionAbsoluteEvent;
    type GestureSwipeBeginEvent = TestSwipeBeginEvent;
    type GestureSwipeUpdateEvent = smithay::backend::input::UnusedEvent;
    type GestureSwipeEndEvent = smithay::backend::input::UnusedEvent;
    type GesturePinchBeginEvent = TestPinchEvent;
    type GesturePinchUpdateEvent = TestPinchEvent;
    type GesturePinchEndEvent = smithay::backend::input::UnusedEvent;
    type GestureHoldBeginEvent = smithay::backend::input::UnusedEvent;
    type GestureHoldEndEvent = smithay::backend::input::UnusedEvent;
    type TouchDownEvent = TestTouchEvent;
    type TouchUpEvent = TestTouchEvent;
    type TouchMotionEvent = TestTouchEvent;
    type TouchCancelEvent = smithay::backend::input::UnusedEvent;
    type TouchFrameEvent = TestTouchEvent;
    type TabletToolAxisEvent = smithay::backend::input::UnusedEvent;
    type TabletToolProximityEvent = smithay::backend::input::UnusedEvent;
    type TabletToolTipEvent = smithay::backend::input::UnusedEvent;
    type TabletToolButtonEvent = TestStylusButtonEvent;
    type TabletPadButtonEvent = smithay::backend::input::UnusedEvent;
    type TabletPadRingEvent = smithay::backend::input::UnusedEvent;
    type TabletPadStripEvent = smithay::backend::input::UnusedEvent;
    type SwitchToggleEvent = TestSwitchEvent;
    type SpecialEvent = ();
}

pub(super) fn swipe_begin(fixture: &mut Fixture, fingers: u32) {
    fixture.niri_state().process_input_event::<TestInput>(
        smithay::backend::input::InputEvent::GestureSwipeBegin {
            event: TestSwipeBeginEvent {
                device: TestDevice::pointer("test touchpad"),
                fingers,
            },
        },
    );
}

/// Starts a pinch and updates it to `scale`, moving by (3, 4) and rotating by 5 degrees.
pub(super) fn pinch(fixture: &mut Fixture, scale: f64) {
    use smithay::backend::input::InputEvent;

    let event = |scale| TestPinchEvent {
        device: TestDevice::pointer("test touchpad"),
        scale,
    };
    let state = fixture.niri_state();
    state.process_input_event::<TestInput>(InputEvent::GesturePinchBegin { event: event(1.) });
    let event = event(scale);
    state.process_input_event::<TestInput>(InputEvent::GesturePinchUpdate { event });
}

/// Touches the screen, moves by each of `moves` in turn, and lifts the finger. All positions are
/// fractions of the output.
pub(super) fn touch_swipe(fixture: &mut Fixture, start: (f64, f64), moves: &[(f64, f64)]) {
    use smithay::backend::input::InputEvent;

    let state = fixture.niri_state();
    if state.swayward.seat.get_touch().is_none() {
        state.swayward.seat.add_touch();
    }
    let (x, y) = start;
    let mut event = TestTouchEvent { x, y };
    state.process_input_event::<TestInput>(InputEvent::TouchDown { event });
    state.process_input_event::<TestInput>(InputEvent::TouchFrame { event });
    for (dx, dy) in moves {
        event.x += dx;
        event.y += dy;
        state.process_input_event::<TestInput>(InputEvent::TouchMotion { event });
        state.process_input_event::<TestInput>(InputEvent::TouchFrame { event });
    }
    state.process_input_event::<TestInput>(InputEvent::TouchUp { event });
    state.process_input_event::<TestInput>(InputEvent::TouchFrame { event });
}

pub(super) fn stylus_button(fixture: &mut Fixture, button: u32, pressed: bool) {
    use smithay::input::tablet::TabletSeatTrait as _;

    let state = fixture.niri_state();
    let tablet_seat = state.swayward.seat.tablet_seat();
    if tablet_seat.get_tool(&TestStylusButtonEvent::TOOL).is_none() {
        let display = state.swayward.display_handle.clone();
        tablet_seat.add_wp_tool(state, &display, &TestStylusButtonEvent::TOOL);
    }
    state.process_input_event::<TestInput>(smithay::backend::input::InputEvent::TabletToolButton {
        event: TestStylusButtonEvent(TestButtonEvent {
            device: TestDevice::pointer("test tablet"),
            button,
            state: if pressed {
                smithay::backend::input::ButtonState::Pressed
            } else {
                smithay::backend::input::ButtonState::Released
            },
        }),
    });
}

pub(super) fn active_workspace_name(fixture: &mut Fixture) -> Option<String> {
    fixture
        .swayward()
        .layout
        .active_workspace()
        .and_then(|workspace| workspace.name().cloned())
}

pub(super) fn pointer_button(fixture: &mut Fixture, button: u32, pressed: bool) {
    pointer_button_from(
        fixture,
        TestDevice::pointer("test pointer"),
        button,
        pressed,
    );
}

fn pointer_button_from(fixture: &mut Fixture, device: TestDevice, button: u32, pressed: bool) {
    fixture.niri_state().process_input_event::<TestInput>(
        smithay::backend::input::InputEvent::PointerButton {
            event: TestButtonEvent {
                device,
                button,
                state: if pressed {
                    smithay::backend::input::ButtonState::Pressed
                } else {
                    smithay::backend::input::ButtonState::Released
                },
            },
        },
    );
}

/// Absolute pointer motion through the real input path, so a pointer grab sees
/// it and an interactive drag actually tracks the cursor.
pub(super) fn pointer_motion_absolute(fixture: &mut Fixture, x: f64, y: f64) {
    let output = fixture.swayward().global_space.outputs().next().cloned();
    let output_size = output
        .and_then(|output| {
            fixture
                .swayward()
                .global_space
                .output_geometry(&output)
                .map(|geo| geo.size.to_f64())
        })
        .unwrap_or_else(|| smithay::utils::Size::from((1920., 1080.)));
    fixture.niri_state().process_input_event::<TestInput>(
        smithay::backend::input::InputEvent::PointerMotionAbsolute {
            event: TestMotionAbsoluteEvent {
                device: TestDevice::pointer("test pointer"),
                x,
                y,
                output_size,
            },
        },
    );
}

pub(super) fn pointer_axis(fixture: &mut Fixture, horizontal_v120: f64, vertical_v120: f64) {
    let source = smithay::backend::input::AxisSource::Wheel;
    axis_from(fixture, source, horizontal_v120, vertical_v120);
}

pub(super) fn finger_scroll(fixture: &mut Fixture, horizontal: f64, vertical: f64) {
    let source = smithay::backend::input::AxisSource::Finger;
    axis_from(fixture, source, horizontal, vertical);
}

fn axis_from(
    fixture: &mut Fixture,
    source: smithay::backend::input::AxisSource,
    horizontal: f64,
    vertical: f64,
) {
    fixture.niri_state().process_input_event::<TestInput>(
        smithay::backend::input::InputEvent::PointerAxis {
            event: TestAxisEvent {
                device: TestDevice::pointer("test pointer"),
                source,
                horizontal,
                vertical,
            },
        },
    );
}

pub(super) fn key_event(fixture: &mut Fixture, key: u32, pressed: bool) {
    key_event_from(fixture, TestDevice::keyboard("test keyboard"), key, pressed);
}

/// Press and release `Mod4+a` as a real key sequence.
fn press_mod_a(fixture: &mut Fixture) {
    key_event(fixture, 133, true);
    key_event(fixture, 38, true);
    key_event(fixture, 38, false);
    key_event(fixture, 133, false);
}

fn switch_event(
    fixture: &mut Fixture,
    switch: smithay::backend::input::Switch,
    state: smithay::backend::input::SwitchState,
) {
    fixture.niri_state().process_input_event::<TestInput>(
        smithay::backend::input::InputEvent::SwitchToggle {
            event: TestSwitchEvent {
                device: TestDevice::keyboard("test switch"),
                switch,
                state,
            },
        },
    );
}

fn key_event_from(fixture: &mut Fixture, device: TestDevice, key: u32, pressed: bool) {
    fixture.niri_state().process_input_event::<TestInput>(
        smithay::backend::input::InputEvent::Keyboard {
            event: TestKeyEvent {
                device,
                key,
                count: u32::from(pressed),
                state: if pressed {
                    smithay::backend::input::KeyState::Pressed
                } else {
                    smithay::backend::input::KeyState::Released
                },
            },
        },
    );
}

pub(super) fn type_key_chords(fixture: &mut Fixture, chords: &[&[u32]]) {
    for chord in chords {
        for &key in *chord {
            key_event(fixture, key, true);
        }
        for &key in chord.iter().rev() {
            key_event(fixture, key, false);
        }
    }
}
