mod display;
mod presentation;
mod window;

use crate::drawing::{CornerStyle, OverlayStyle, OverlayTrace, non_negative};
use crate::macos::timer::{Timer, elapsed_ns};
use display::{Display, ScreenObserver, displays};
use objc2::MainThreadMarker;
use presentation::{Input, Paint, Presentation};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Instant;
use window::Window;

const REFRESH_DELAY_NS: u64 = 20_000_000;

fn normalized(style: OverlayStyle) -> OverlayStyle {
    OverlayStyle {
        color: style.color.map(|value| non_negative(value).min(1.0)),
        line_width: non_negative(style.line_width),
        corners: CornerStyle {
            radius_scale: non_negative(style.corners.radius_scale),
        },
        timing: style.timing.normalized(),
    }
}

/// Transparent windows on every display that show a live trace.
///
/// The windows let every click through. Points are measured from the top left of the main
/// display, like the points of a macOS recognizer. Clones share the same windows.
#[derive(Clone)]
pub struct Overlay(Rc<Desktop>);

impl Overlay {
    /// Creates an inactive overlay. `provide_style` returns the style for a display with
    /// the given refresh rate.
    pub fn new(
        main: MainThreadMarker,
        provide_style: impl Fn(i64) -> OverlayStyle + 'static,
    ) -> Self {
        let origin = Instant::now();
        Self(Rc::new_cyclic(|owner| Desktop {
            owner: owner.clone(),
            main,
            state: RefCell::default(),
            provide_style: Box::new(provide_style),
            closing: Cell::new(false),
            origin,
            refresh_timer: Timer::new(main, move || elapsed_ns(origin)),
            refresh_pending: Cell::new(false),
            frame_timer: Timer::new(main, move || elapsed_ns(origin)),
            frame_deadline: Cell::new(None),
        }))
    }

    /// Opens the windows and follows display changes. Returns false if already active.
    pub fn activate(&self) -> bool {
        !self.0.closing.get() && self.0.activate()
    }

    /// Closes the windows. The overlay can be activated again.
    pub fn deactivate(&self) -> bool {
        self.0.deactivate()
    }

    /// Asks `provide_style` again soon, after its result has changed.
    pub fn request_refresh(&self) -> bool {
        self.0.request_refresh()
    }

    /// Whether the windows are open.
    pub fn is_active(&self) -> bool {
        self.0.state.borrow().active
    }

    /// Shows a trace, or hides it after its last frame was visible. `discard` hides it at
    /// once.
    pub fn update(&self, trace: Option<OverlayTrace>, discard: bool) -> bool {
        self.0.update(Input {
            trace: if discard { None } else { trace },
            discard,
        })
    }

    /// Closes the windows for good, also for every clone.
    pub fn close(&self) {
        self.0.closing.set(true);
        self.0.deactivate();
    }
}

struct Surface {
    display: Display,
    window: Rc<Window>,
    presentation: Presentation,
    needs_order: bool,
    pending: Option<Paint>,
}

#[derive(Default)]
struct State {
    observer: Option<ScreenObserver>,
    surfaces: Vec<Surface>,
    input: Input,
    generation: u64,
    refresh_revision: u64,
    active: bool,
}

impl State {
    fn change_surfaces(&mut self, mut update: impl FnMut(&mut Surface) -> Option<Paint>) {
        for surface in &mut self.surfaces {
            if let Some(paint) = update(surface) {
                surface.pending = Some(paint);
            }
        }
    }

    fn take_paint(&mut self) -> Option<(Rc<Window>, bool, Paint)> {
        self.surfaces.iter_mut().find_map(|surface| {
            let paint = surface.pending.take()?;
            Some((
                surface.window.clone(),
                std::mem::take(&mut surface.needs_order),
                paint,
            ))
        })
    }
}

struct Desktop {
    owner: Weak<Self>,
    main: MainThreadMarker,
    state: RefCell<State>,
    provide_style: Box<dyn Fn(i64) -> OverlayStyle>,
    closing: Cell<bool>,
    origin: Instant,
    refresh_timer: Timer,
    refresh_pending: Cell<bool>,
    frame_timer: Timer,
    frame_deadline: Cell<Option<u64>>,
}

impl Desktop {
    fn activate(&self) -> bool {
        let generation = {
            let mut state = self.state.borrow_mut();
            if state.active {
                return false;
            }
            state.active = true;
            state.generation = state.generation.wrapping_add(1);
            state.generation
        };
        let owner = self.owner.clone();
        let observer = ScreenObserver::new(self.main, move || {
            if let Some(desktop) = owner.upgrade() {
                desktop.request_refresh();
            }
        });
        if self.is_active(generation) {
            self.state.borrow_mut().observer = Some(observer);
            self.refresh(generation);
        }
        true
    }

    fn deactivate(&self) -> bool {
        let (observer, surfaces) = {
            let mut state = self.state.borrow_mut();
            if !state.active {
                return false;
            }
            state.active = false;
            state.generation = state.generation.wrapping_add(1);
            state.input = Input::default();
            (state.observer.take(), std::mem::take(&mut state.surfaces))
        };
        self.refresh_timer.cancel();
        self.frame_timer.cancel();
        self.refresh_pending.set(false);
        self.frame_deadline.set(None);
        drop(observer);
        close_surfaces(surfaces);
        true
    }

    fn request_refresh(&self) -> bool {
        let generation = {
            let state = self.state.borrow();
            if !state.active {
                return false;
            }
            state.generation
        };
        if self.refresh_pending.replace(true) {
            return true;
        }
        let owner = self.owner.clone();
        let armed = self.refresh_timer.arm(
            elapsed_ns(self.origin).saturating_add(REFRESH_DELAY_NS),
            move |_| {
                if let Some(desktop) = owner.upgrade() {
                    desktop.refresh_pending.set(false);
                    desktop.refresh(generation);
                }
            },
        );
        self.refresh_pending.set(armed);
        armed
    }

    fn is_active(&self, generation: u64) -> bool {
        let state = self.state.borrow();
        state.active && generation == state.generation
    }

    fn refresh(&self, generation: u64) {
        let revision = {
            let mut state = self.state.borrow_mut();
            if !state.active || state.generation != generation {
                return;
            }
            state.refresh_revision = state.refresh_revision.wrapping_add(1);
            state.refresh_revision
        };
        let displays = displays(self.main);
        if !self.is_current_refresh(generation, revision) {
            return;
        }
        let mut styles = Vec::with_capacity(displays.len());
        for display in &displays {
            styles.push(normalized((self.provide_style)(
                display.maximum_frames_per_second,
            )));
            if !self.is_current_refresh(generation, revision) {
                return;
            }
        }
        let same_frames = self
            .state
            .borrow()
            .surfaces
            .iter()
            .map(|surface| surface.display.frame)
            .eq(displays.iter().map(|display| display.frame));
        let mut configuration = displays.into_iter().zip(styles);
        let obsolete = {
            let mut state = self.state.borrow_mut();
            if same_frames {
                let input = state.input.clone();
                let now = elapsed_ns(self.origin);
                state.change_surfaces(|surface| {
                    let (display, style) = configuration.next().expect("matching displays");
                    surface.display = display;
                    surface.presentation.configure(style, &input, now)
                });
                drop(state);
                self.present();
                return;
            }
            std::mem::take(&mut state.surfaces)
        };
        close_surfaces(obsolete);

        let mut windows = Vec::new();
        for (display, style) in configuration {
            if !self.is_current_refresh(generation, revision) {
                return;
            }
            let window = Rc::new(Window::new(self.main, display.frame));
            windows.push((display, style, window));
        }
        if !self.is_current_refresh(generation, revision) {
            return;
        }

        {
            let mut state = self.state.borrow_mut();
            let now = elapsed_ns(self.origin);
            for (display, style, window) in windows {
                let (presentation, value) =
                    Presentation::new(display.viewport, style, &state.input, now);
                state.surfaces.push(Surface {
                    display,
                    window,
                    presentation,
                    needs_order: true,
                    pending: Some(value),
                });
            }
        }
        self.present();
    }

    fn is_current_refresh(&self, generation: u64, revision: u64) -> bool {
        let state = self.state.borrow();
        state.active && state.generation == generation && state.refresh_revision == revision
    }

    fn update(&self, input: Input) -> bool {
        {
            let mut state = self.state.borrow_mut();
            if !state.active {
                return false;
            }
            if state.input == input {
                return true;
            }
            state.input = input.clone();
            let now = elapsed_ns(self.origin);
            state.change_surfaces(|surface| surface.presentation.update(&input, now));
        }
        self.present();
        true
    }

    fn tick(&self, now: u64) {
        self.state
            .borrow_mut()
            .change_surfaces(|surface| surface.presentation.tick(now));
        self.present();
    }

    fn present(&self) {
        loop {
            // AppKit can reenter during ordering or display. Leave other windows'
            // pending paints in state so a newer call can deliver or replace them.
            let next = self.state.borrow_mut().take_paint();
            let Some((window, needs_order, paint)) = next else {
                break;
            };
            let style = paint.style;
            window.present(
                paint.path,
                style.color,
                style.line_width,
                style.corners.radius_scale > 0.0,
            );
            if needs_order {
                window.show();
            }
            if paint.flush {
                window.flush_final_frame();
            }
        }
        self.schedule_frame();
    }

    fn schedule_frame(&self) {
        let deadline = self
            .state
            .borrow()
            .surfaces
            .iter()
            .filter_map(|surface| surface.presentation.deadline)
            .min();
        if self.frame_deadline.replace(deadline) == deadline {
            return;
        }
        let Some(deadline) = deadline else {
            self.frame_timer.cancel();
            return;
        };
        let owner = self.owner.clone();
        if !self.frame_timer.arm(deadline, move |result| {
            if let Some(desktop) = owner.upgrade() {
                desktop.frame_deadline.set(None);
                match result {
                    Ok(now) => desktop.tick(now),
                    Err(_) => desktop.discard_failed_frame(),
                }
            }
        }) {
            self.discard_failed_frame();
        }
    }

    fn discard_failed_frame(&self) {
        self.frame_deadline.set(None);
        self.update(Input {
            trace: None,
            discard: true,
        });
    }
}

fn close_surfaces(surfaces: Vec<Surface>) {
    for surface in surfaces {
        surface.window.close();
    }
}
