use objc2::MainThreadMarker;
use objc2_core_foundation::{
    CFMachPort, CFRetained, CFRunLoop, CFRunLoopSource, kCFRunLoopCommonModes,
};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventMask, CGEventTapLocation, CGEventTapOptions,
    CGEventTapPlacement, CGEventTapProxy, CGEventType,
};
use pointer_gesture_recognition::Point;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::rc::{Rc, Weak};

pub(super) const REPLAY_MARKER: i64 = 0x5047_4B54;
const ESCAPE_KEY_CODE: i64 = 53;

pub(super) fn is_main_thread() -> bool {
    MainThreadMarker::new().is_some()
}

/// The phase or cancellation signal delivered by the session tap.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InputKind {
    /// A configured mouse button went down.
    Down(u32),
    /// The pointer moved with a configured mouse button held.
    Move(u32),
    /// A configured mouse button was released.
    Up(u32),
    /// Escape was pressed.
    EscapeDown,
    /// The event tap was disabled and the current gesture should be canceled.
    Disabled,
}

/// Input borrowed for the duration of the capture callback.
pub struct InputEvent<'a> {
    /// The phase of the input.
    pub kind: InputKind,
    /// The global pointer location in Quartz screen coordinates.
    pub point: Point,
    /// Modifier bits for Command (1), Option (2), Control (4), and Shift (8).
    pub modifiers: u32,
    pub(super) event: &'a CGEvent,
}

impl<'a> InputEvent<'a> {
    fn new(kind: InputKind, event: &'a CGEvent) -> Self {
        let location = CGEvent::location(Some(event));
        Self {
            kind,
            point: Point {
                x: location.x,
                y: location.y,
            },
            modifiers: gesture_modifiers(CGEvent::flags(Some(event))),
            event,
        }
    }
}

type InputHandler = dyn Fn(InputEvent<'_>) -> bool;

pub(super) struct Tap {
    port: CFRetained<CFMachPort>,
    run_loop: CFRetained<CFRunLoop>,
    source: CFRetained<CFRunLoopSource>,
    context: Rc<TapContext>,
}

impl Tap {
    pub(super) fn start(
        dispatcher: Rc<EventDispatcher>,
        handler: impl Fn(InputEvent<'_>) -> bool + 'static,
    ) -> Option<Self> {
        if !is_main_thread() {
            return None;
        }
        let mask = event_mask(&dispatcher.buttons);
        if mask == 0 {
            return None;
        }
        let run_loop = CFRunLoop::main()?;
        let context = Rc::new_cyclic(|weak_self| TapContext {
            weak_self: weak_self.clone(),
            dispatcher,
            handler: Box::new(handler),
        });
        // SAFETY: The context stays alive until the port is invalidated on this run loop.
        let port = unsafe {
            CGEvent::tap_create(
                CGEventTapLocation::SessionEventTap,
                CGEventTapPlacement::HeadInsertEventTap,
                CGEventTapOptions::Default,
                mask,
                Some(tap_callback),
                Rc::as_ptr(&context).cast_mut().cast(),
            )?
        };
        let Some(source) = CFMachPort::new_run_loop_source(None, Some(&port), 0) else {
            port.invalidate();
            return None;
        };
        // SAFETY: Core Foundation initializes the constant for its process lifetime.
        run_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
        let tap = Self {
            port,
            run_loop,
            source,
            context,
        };
        tap.enable();
        Some(tap)
    }

    pub(super) fn enable(&self) {
        CGEvent::tap_enable(&self.port, true);
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        CGEvent::tap_enable(&self.port, false);
        self.port.invalidate();
        // SAFETY: Core Foundation initializes the constant for its process lifetime.
        self.run_loop
            .remove_source(Some(&self.source), unsafe { kCFRunLoopCommonModes });
        self.context.dispatcher.reset();
    }
}

type EscapeSource = (i64, i64);

struct TapContext {
    weak_self: Weak<Self>,
    dispatcher: Rc<EventDispatcher>,
    handler: Box<InputHandler>,
}

pub(super) struct EventDispatcher {
    buttons: Vec<u32>,
    consumed_escape: RefCell<HashMap<EscapeSource, u64>>,
    escape_generation: Cell<u64>,
}

impl EventDispatcher {
    pub(super) fn new(buttons: impl IntoIterator<Item = u32>) -> Self {
        Self {
            buttons: buttons.into_iter().collect(),
            consumed_escape: RefCell::default(),
            escape_generation: Cell::default(),
        }
    }

    pub(super) fn reset(&self) {
        self.consumed_escape.borrow_mut().clear();
        self.escape_generation
            .set(self.escape_generation.get().wrapping_add(1));
    }

    pub(super) fn dispatch(
        &self,
        event_type: CGEventType,
        event: &CGEvent,
        handler: impl FnOnce(InputEvent<'_>) -> bool,
    ) -> bool {
        if matches!(
            event_type,
            CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput
        ) {
            self.reset();
            handler(InputEvent::new(InputKind::Disabled, event));
            return false;
        }

        if self.buttons.is_empty()
            || CGEvent::integer_value_field(Some(event), CGEventField::EventSourceUserData)
                == REPLAY_MARKER
        {
            return false;
        }
        match event_type {
            CGEventType::KeyDown | CGEventType::KeyUp => {
                self.handle_escape(event_type, event, handler)
            }
            _ => mouse_input_kind(event_type, event, &self.buttons)
                .is_some_and(|kind| handler(InputEvent::new(kind, event))),
        }
    }

    fn handle_escape(
        &self,
        event_type: CGEventType,
        event: &CGEvent,
        handler: impl FnOnce(InputEvent<'_>) -> bool,
    ) -> bool {
        let value = |field| CGEvent::integer_value_field(Some(event), field);
        if value(CGEventField::KeyboardEventKeycode) != ESCAPE_KEY_CODE {
            return false;
        }
        let source = (
            value(CGEventField::EventSourceUnixProcessID),
            value(CGEventField::KeyboardEventKeyboardType),
        );
        let timestamp = CGEvent::timestamp(Some(event));
        {
            let mut consumed = self.consumed_escape.borrow_mut();
            if consumed.get(&source).is_some_and(|&down| timestamp < down) {
                return false;
            }
            if event_type == CGEventType::KeyUp {
                return consumed.remove(&source).is_some();
            }
            if value(CGEventField::KeyboardEventAutorepeat) != 0 {
                return consumed.contains_key(&source);
            }
            // A fresh down supersedes a press whose release never arrived.
            consumed.remove(&source);
        }
        let generation = self.escape_generation.get();
        let consume = handler(InputEvent::new(InputKind::EscapeDown, event));
        if consume && self.escape_generation.get() == generation {
            self.consumed_escape.borrow_mut().insert(source, timestamp);
        }
        consume
    }
}

unsafe extern "C-unwind" fn tap_callback(
    _: CGEventTapProxy,
    event_type: CGEventType,
    event: NonNull<CGEvent>,
    context: *mut c_void,
) -> *mut CGEvent {
    if !is_main_thread() {
        return event.as_ptr();
    }
    // SAFETY: Only the main run loop reaches this pointer. The active tap owns it.
    let Some(context) = (unsafe { context.cast::<TapContext>().as_ref() }) else {
        return event.as_ptr();
    };
    // Keep the context alive throughout callbacks that synchronously stop the tap.
    let Some(context) = context.weak_self.upgrade() else {
        return event.as_ptr();
    };
    // SAFETY: Quartz supplies a borrowed event for the duration of this callback.
    if context
        .dispatcher
        .dispatch(event_type, unsafe { event.as_ref() }, &context.handler)
    {
        ptr::null_mut()
    } else {
        event.as_ptr()
    }
}

fn event_mask(buttons: &[u32]) -> CGEventMask {
    if buttons.is_empty() {
        return 0;
    }
    buttons
        .iter()
        .flat_map(|button| match button {
            0 => [
                CGEventType::LeftMouseDown,
                CGEventType::LeftMouseDragged,
                CGEventType::LeftMouseUp,
            ],
            1 => [
                CGEventType::RightMouseDown,
                CGEventType::RightMouseDragged,
                CGEventType::RightMouseUp,
            ],
            _ => [
                CGEventType::OtherMouseDown,
                CGEventType::OtherMouseDragged,
                CGEventType::OtherMouseUp,
            ],
        })
        .chain([CGEventType::KeyDown, CGEventType::KeyUp])
        .fold(0, |mask, event_type| mask | (1 << event_type.0))
}

fn mouse_input_kind(
    event_type: CGEventType,
    event: &CGEvent,
    buttons: &[u32],
) -> Option<InputKind> {
    let other_button = || {
        let button =
            CGEvent::integer_value_field(Some(event), CGEventField::MouseEventButtonNumber);
        u32::try_from(button).ok().filter(|&button| button >= 2)
    };
    let (kind, button): (fn(u32) -> InputKind, _) = match event_type {
        CGEventType::LeftMouseDown => (InputKind::Down, 0),
        CGEventType::LeftMouseDragged => (InputKind::Move, 0),
        CGEventType::LeftMouseUp => (InputKind::Up, 0),
        CGEventType::RightMouseDown => (InputKind::Down, 1),
        CGEventType::RightMouseDragged => (InputKind::Move, 1),
        CGEventType::RightMouseUp => (InputKind::Up, 1),
        CGEventType::OtherMouseDown => (InputKind::Down, other_button()?),
        CGEventType::OtherMouseDragged => (InputKind::Move, other_button()?),
        CGEventType::OtherMouseUp => (InputKind::Up, other_button()?),
        _ => return None,
    };
    buttons.contains(&button).then(|| kind(button))
}

fn gesture_modifiers(flags: CGEventFlags) -> u32 {
    [
        (CGEventFlags::MaskCommand, 1 << 0),
        (CGEventFlags::MaskAlternate, 1 << 1),
        (CGEventFlags::MaskControl, 1 << 2),
        (CGEventFlags::MaskShift, 1 << 3),
    ]
    .into_iter()
    .filter(|&(flag, _)| flags.contains(flag))
    .fold(0, |modifiers, (_, bit)| modifiers | bit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_core_foundation::CGPoint;
    use objc2_core_graphics::CGMouseButton;

    #[test]
    fn only_configured_mouse_types_and_escape_phases_are_registered() {
        assert_eq!(event_mask(&[]), 0);
        let expected: CGEventMask = [
            CGEventType::RightMouseDown,
            CGEventType::RightMouseDragged,
            CGEventType::RightMouseUp,
            CGEventType::OtherMouseDown,
            CGEventType::OtherMouseDragged,
            CGEventType::OtherMouseUp,
            CGEventType::KeyDown,
            CGEventType::KeyUp,
        ]
        .into_iter()
        .map(|event_type| 1 << event_type.0)
        .sum();
        assert_eq!(event_mask(&[1, 2, 4]), expected);
    }

    #[test]
    fn dispatch_maps_mouse_phases_flags_and_auxiliary_identity() {
        let events = EventDispatcher::new([0, 1, 4]);
        let location = CGPoint::new(12.0, 34.0);
        let cases = [
            (CGEventType::LeftMouseDown, InputKind::Down(0), 0),
            (CGEventType::RightMouseDragged, InputKind::Move(1), 1),
            (CGEventType::OtherMouseUp, InputKind::Up(4), 4),
        ];
        for (event_type, kind, button) in cases {
            let event = CGEvent::new_mouse_event(None, event_type, location, CGMouseButton(button))
                .unwrap();
            CGEvent::set_flags(
                Some(&event),
                CGEventFlags::MaskCommand
                    | CGEventFlags::MaskControl
                    | CGEventFlags::MaskSecondaryFn,
            );
            assert!(events.dispatch(event_type, &event, |input| {
                assert_eq!(input.kind, kind);
                assert_eq!(input.point, Point { x: 12.0, y: 34.0 });
                assert_eq!(input.modifiers, 0b0101);
                assert!(ptr::eq(input.event, &*event));
                true
            }));
        }

        let event = CGEvent::new_mouse_event(
            None,
            CGEventType::OtherMouseDown,
            location,
            CGMouseButton(4),
        )
        .unwrap();
        for button in [0, 1, 3] {
            CGEvent::set_integer_value_field(
                Some(&event),
                CGEventField::MouseEventButtonNumber,
                button,
            );
            assert!(!events.dispatch(CGEventType::OtherMouseDown, &event, |_| {
                panic!("unconfigured or invalid other button dispatch")
            }));
        }
        CGEvent::set_integer_value_field(Some(&event), CGEventField::MouseEventButtonNumber, 4);
        CGEvent::set_integer_value_field(
            Some(&event),
            CGEventField::EventSourceUserData,
            REPLAY_MARKER,
        );
        assert!(!events.dispatch(CGEventType::OtherMouseDown, &event, |_| {
            panic!("replayed event dispatch")
        }));
    }

    fn escape(timestamp: u64, keyboard: i64, repeated: bool) -> CFRetained<CGEvent> {
        let event = CGEvent::new(None).unwrap();
        CGEvent::set_type(Some(&event), CGEventType::KeyDown);
        CGEvent::set_integer_value_field(
            Some(&event),
            CGEventField::KeyboardEventKeycode,
            ESCAPE_KEY_CODE,
        );
        CGEvent::set_timestamp(Some(&event), timestamp);
        CGEvent::set_integer_value_field(
            Some(&event),
            CGEventField::KeyboardEventKeyboardType,
            keyboard,
        );
        CGEvent::set_integer_value_field(
            Some(&event),
            CGEventField::KeyboardEventAutorepeat,
            i64::from(repeated),
        );
        event
    }

    #[test]
    fn consumed_escape_balances_only_its_own_current_physical_press() {
        let events = EventDispatcher::new([1]);
        let down = escape(10, 42, false);
        let repeated = escape(11, 42, true);
        let other = escape(12, 43, false);
        let stale = escape(9, 42, false);
        let release = escape(13, 42, false);
        assert!(events.dispatch(CGEventType::KeyDown, &down, |input| {
            assert_eq!(input.kind, InputKind::EscapeDown);
            true
        }));
        let unreachable = |_: InputEvent<'_>| panic!("Escape tail dispatch");
        assert!(events.dispatch(CGEventType::KeyDown, &repeated, unreachable));
        assert!(!events.dispatch(CGEventType::KeyUp, &other, unreachable));
        assert!(!events.dispatch(CGEventType::KeyUp, &stale, unreachable));

        let replayed = CGEvent::new_copy(Some(&release)).unwrap();
        CGEvent::set_integer_value_field(
            Some(&replayed),
            CGEventField::EventSourceUserData,
            REPLAY_MARKER,
        );
        assert!(!events.dispatch(CGEventType::KeyUp, &replayed, unreachable));
        assert!(events.dispatch(CGEventType::KeyUp, &release, unreachable));

        assert!(!events.dispatch(CGEventType::KeyDown, &down, |_| false));
        assert!(!events.dispatch(CGEventType::KeyDown, &repeated, unreachable));
        assert!(!events.dispatch(CGEventType::KeyUp, &release, unreachable));
    }

    #[test]
    fn other_keys_and_unconfigured_escape_pass_through() {
        let event = escape(10, 42, false);
        let unexpected = |_: InputEvent<'_>| panic!("unconfigured key dispatch");
        let no_buttons = EventDispatcher::new([]);
        assert!(!no_buttons.dispatch(CGEventType::KeyDown, &event, unexpected));

        let events = EventDispatcher::new([1]);
        CGEvent::set_integer_value_field(Some(&event), CGEventField::KeyboardEventKeycode, 0);
        assert!(!events.dispatch(CGEventType::KeyDown, &event, unexpected));
    }

    #[test]
    fn reentrant_disable_delivers_cancel_and_discards_escape_ownership() {
        let events = EventDispatcher::new([1]);
        let down = escape(10, 42, false);
        let release = escape(11, 42, false);
        assert!(events.dispatch(CGEventType::KeyDown, &down, |input| {
            assert_eq!(input.kind, InputKind::EscapeDown);
            assert!(
                !events.dispatch(CGEventType::TapDisabledByTimeout, &down, |disabled| {
                    assert_eq!(disabled.kind, InputKind::Disabled);
                    assert_eq!(disabled.point, input.point);
                    true
                })
            );
            true
        }));
        assert!(!events.dispatch(CGEventType::KeyUp, &release, |_| panic!(
            "Escape tail dispatch"
        )));
    }

    #[test]
    fn callback_on_foreign_thread_leaves_input_and_context_untouched() {
        std::thread::spawn(|| {
            let event = escape(10, 42, false);
            let pointer = NonNull::from(&*event);
            let context = Rc::new_cyclic(|weak_self| TapContext {
                weak_self: weak_self.clone(),
                dispatcher: Rc::new(EventDispatcher::new([1])),
                handler: Box::new(|_| panic!("foreign-thread dispatch")),
            });
            // SAFETY: The test retains both the event and its context for the entire call.
            let passed = unsafe {
                tap_callback(
                    ptr::null_mut(),
                    CGEventType::TapDisabledByUserInput,
                    pointer,
                    Rc::as_ptr(&context).cast_mut().cast(),
                )
            };
            assert_eq!(passed, pointer.as_ptr());
        })
        .join()
        .unwrap();
    }
}
