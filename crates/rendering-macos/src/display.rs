use std::cell::RefCell;
use std::collections::HashMap;
use std::ptr;
use std::rc::Rc;
use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, ClassBuilder, Sel};
use objc2::{ClassType, MainThreadMarker, msg_send, sel};
use objc2_app_kit::{NSApplicationDidChangeScreenParametersNotification, NSScreen};
use objc2_core_foundation::CGRect;
use objc2_core_graphics::CGRectStandardize;
use objc2_foundation::{NSNotification, NSNotificationCenter, NSObject};
use pointer_gesture_rendering::Bounds;

pub(super) struct Display {
    pub frame: CGRect,
    pub viewport: Bounds,
    pub maximum_frames_per_second: i64,
}

pub(super) fn displays(main: MainThreadMarker) -> Vec<Display> {
    let screens = NSScreen::screens(main);
    let Some(primary) = screens.firstObject() else {
        return Vec::new();
    };
    let primary_frame = CGRectStandardize(primary.frame());
    (0..screens.count())
        .map(|index| {
            let screen = screens.objectAtIndex(index);
            let frame = CGRectStandardize(screen.frame());
            Display {
                frame,
                viewport: recognition_viewport(frame, primary_frame),
                maximum_frames_per_second: screen.maximumFramesPerSecond() as i64,
            }
        })
        .collect()
}

fn recognition_viewport(frame: CGRect, primary: CGRect) -> Bounds {
    // NSScreen.screens lists the primary display first. CGEvent uses its top-left as (0, 0).
    let primary_top = primary.max().y;
    let top_right = frame.max();
    Bounds {
        min_x: frame.origin.x - primary.origin.x,
        min_y: primary_top - top_right.y,
        max_x: top_right.x - primary.origin.x,
        max_y: primary_top - frame.origin.y,
    }
}

type Callbacks = RefCell<HashMap<*const AnyObject, Rc<dyn Fn()>>>;

thread_local! {
    static CALLBACKS: Callbacks = Callbacks::default();
}

extern "C-unwind" fn screen_parameters_changed(
    target: &AnyObject,
    _selector: Sel,
    _notification: &NSNotification,
) {
    // AppKit posts on the main thread. Ignore synthetic posts from other threads.
    if MainThreadMarker::new().is_none() {
        return;
    }
    // Keep the callback alive if it stops observation during delivery.
    let callback =
        CALLBACKS.try_with(|callbacks| callbacks.borrow().get(&ptr::from_ref(target)).cloned());
    if let Ok(Some(callback)) = callback {
        callback();
    }
}

fn observer_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| {
        // Register at runtime so the framework exports no Objective-C class metadata.
        let mut builder =
            ClassBuilder::new(c"NaviPointerGestureScreenChangeTarget", NSObject::class())
                .expect("unique screen change observer class");
        // SAFETY: NSObject allows this new method, using NSNotificationCenter's selector ABI.
        unsafe {
            builder.add_method(
                sel!(screenParametersChanged:),
                screen_parameters_changed as extern "C-unwind" fn(_, _, _),
            );
        }
        builder.register()
    })
}

pub(super) struct ScreenObserver {
    center: Retained<NSNotificationCenter>,
    target: Retained<AnyObject>,
    _main: MainThreadMarker,
}

impl ScreenObserver {
    pub(super) fn new(main: MainThreadMarker, on_change: impl Fn() + 'static) -> Self {
        // SAFETY: The registered subclass inherits NSObject's initializer without changes.
        let target: Retained<AnyObject> = unsafe { msg_send![observer_class(), new] };
        CALLBACKS.with(|callbacks| {
            callbacks
                .borrow_mut()
                .insert(Retained::as_ptr(&target), Rc::new(on_change));
        });
        let center = NSNotificationCenter::defaultCenter();
        // SAFETY: The target implements the selector, and the observer retains it until removal.
        unsafe {
            center.addObserver_selector_name_object(
                &target,
                sel!(screenParametersChanged:),
                Some(NSApplicationDidChangeScreenParametersNotification),
                None,
            );
        }
        Self {
            center,
            target,
            _main: main,
        }
    }
}

impl Drop for ScreenObserver {
    fn drop(&mut self) {
        let callback = CALLBACKS.try_with(|callbacks| {
            callbacks
                .borrow_mut()
                .remove(&Retained::as_ptr(&self.target))
        });
        // SAFETY: This target was registered with this center and is still retained.
        unsafe { self.center.removeObserver(&self.target) };
        drop(callback);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_core_foundation::{CGPoint, CGSize};

    #[test]
    fn recognition_viewports_use_the_primary_display_origin() {
        let primary = CGRect::new(CGPoint::ZERO, CGSize::new(1440.0, 900.0));
        let left = CGRect::new(CGPoint::new(-1024.0, 132.0), CGSize::new(1024.0, 768.0));
        let above = CGRect::new(CGPoint::new(640.0, 900.0), CGSize::new(1280.0, 1024.0));

        assert_eq!(
            recognition_viewport(primary, primary),
            Bounds {
                min_x: 0.0,
                min_y: 0.0,
                max_x: 1440.0,
                max_y: 900.0,
            },
        );
        assert_eq!(
            recognition_viewport(left, primary),
            Bounds {
                min_x: -1024.0,
                min_y: 0.0,
                max_x: 0.0,
                max_y: 768.0,
            },
        );
        assert_eq!(
            recognition_viewport(above, primary),
            Bounds {
                min_x: 640.0,
                min_y: -1024.0,
                max_x: 1920.0,
                max_y: 0.0,
            },
        );
    }
}
