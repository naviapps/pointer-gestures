use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Ivar, Sel};
use objc2::{ClassType, MainThreadMarker, MainThreadOnly, msg_send, sel};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSBackingStoreType, NSColor, NSGraphicsContext,
    NSScreenSaverWindowLevel, NSView, NSWindow, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGColor, CGContext, CGLineCap, CGLineJoin};
use pointer_gesture_rendering::{Command, Path};
use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::{Arc, OnceLock};

const MITER_LIMIT: f64 = 10.0;

pub(super) struct Window {
    window: Retained<NSWindow>,
    canvas: Retained<NSView>,
    closed: Cell<bool>,
}

impl Window {
    pub(super) fn new(main: MainThreadMarker, frame: CGRect) -> Self {
        // SAFETY: Disable NSWindow's automatic release before it can be closed.
        let window = unsafe {
            let window = NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(main),
                frame,
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                false,
            );
            window.setReleasedWhenClosed(false);
            window
        };
        window.setLevel(NSScreenSaverWindowLevel);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setOpaque(false);
        window.setHasShadow(false);
        window.setIgnoresMouseEvents(true);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );

        let canvas = new_overlay_view(main, CGRect::new(CGPoint::ZERO, frame.size));
        canvas.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        window.setContentView(Some(&canvas));
        window.setFrame_display(frame, false);
        Self {
            window,
            canvas,
            closed: Cell::new(false),
        }
    }

    pub(super) fn show(&self) {
        if !self.closed.get() {
            self.window.orderFrontRegardless();
        }
    }

    pub(super) fn present(
        &self,
        path: Option<Path>,
        rgba: [f64; 4],
        line_width: f64,
        rounded: bool,
    ) {
        if self.closed.get() {
            return;
        }
        let stroke = path
            .and_then(|path| Stroke::new(path, rgba, line_width, rounded, self.canvas.bounds()));
        let dirty = stroke.as_ref().map(|stroke| stroke.dirty_rect);
        let prior_dirty = self.replace_stroke(stroke).map(|stroke| stroke.dirty_rect);
        if let Some(prior_dirty) = prior_dirty {
            self.canvas.setNeedsDisplayInRect(prior_dirty);
        }
        if !self.closed.get()
            && let Some(dirty) = dirty.filter(|dirty| Some(*dirty) != prior_dirty)
        {
            self.canvas.setNeedsDisplayInRect(dirty);
        }
    }

    /// Paint a submitted final stroke before a later timer can erase it.
    pub(super) fn flush_final_frame(&self) {
        if !self.closed.get() {
            self.window.displayIfNeeded();
        }
    }

    pub(super) fn close(&self) {
        if !self.closed.replace(true) {
            self.replace_stroke(None);
            self.window.setContentView(None);
            self.window.close();
        }
    }

    fn replace_stroke(&self, stroke: Option<Stroke>) -> Option<Arc<Stroke>> {
        let stroke = stroke.map_or(ptr::null(), |stroke| Arc::into_raw(Arc::new(stroke)).cast());
        // SAFETY: `canvas` is an instance of the registered overlay class. The slot is only
        // changed on the main thread or when the view is exclusively being deallocated.
        let slot = unsafe { VIEW_CLASS.get().unwrap().stroke_slot(&self.canvas) };
        let previous = slot.replace(stroke);
        // SAFETY: A non-null previous pointer transfers the slot's single Arc reference.
        unsafe { take_stroke(previous) }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.close();
    }
}

struct Stroke {
    path: Path,
    color: Retained<CGColor>,
    width: f64,
    join: CGLineJoin,
    dirty_rect: CGRect,
}

impl Stroke {
    fn new(
        path: Path,
        rgba: [f64; 4],
        width: f64,
        rounded: bool,
        viewport: CGRect,
    ) -> Option<Self> {
        if !width.is_finite() || width <= 0.0 {
            return None;
        }
        let bounds = path.bounds()?;
        // Include cap and join ink plus an antialiasing margin, in AppKit points.
        let padding = width / 2.0 * if rounded { 1.0 } else { MITER_LIMIT } + 1.0;
        let viewport_max = viewport.max();
        let x = (bounds.min_x - padding).max(viewport.origin.x);
        let y = (bounds.min_y - padding).max(viewport.origin.y);
        let dirty_rect = CGRect::new(
            CGPoint::new(x, y),
            CGSize::new(
                (bounds.max_x + padding).min(viewport_max.x) - x,
                (bounds.max_y + padding).min(viewport_max.y) - y,
            ),
        );
        if dirty_rect.is_empty() {
            return None;
        }
        let [red, green, blue, alpha] = rgba;
        Some(Self {
            path,
            color: NSColor::colorWithSRGBRed_green_blue_alpha(red, green, blue, alpha).CGColor(),
            width,
            join: if rounded {
                CGLineJoin::Round
            } else {
                CGLineJoin::Miter
            },
            dirty_rect,
        })
    }
}

struct ViewClass {
    class: &'static AnyClass,
    stroke: &'static Ivar,
}

static VIEW_CLASS: OnceLock<ViewClass> = OnceLock::new();

impl ViewClass {
    fn register() -> Self {
        let mut class = ClassBuilder::new(c"NaviPointerGestureOverlayView", NSView::class())
            .expect("unique overlay view class");
        // Objective-C zero-initializes the slot. Once set, it owns a single Arc reference.
        class.add_ivar::<Cell<*const c_void>>(c"_stroke");
        // SAFETY: The callbacks use the NSView method signatures and C ABI.
        unsafe {
            class.add_method(sel!(isFlipped), is_flipped as extern "C" fn(_, _) -> _);
            class.add_method(sel!(drawRect:), draw_rect as extern "C" fn(_, _, _));
            class.add_method(sel!(dealloc), dealloc as extern "C" fn(_, _));
        }
        let class = class.register();
        Self {
            class,
            stroke: class.instance_variable(c"_stroke").expect("stroke ivar"),
        }
    }

    unsafe fn stroke_slot<'a>(&self, view: &'a AnyObject) -> &'a Cell<*const c_void> {
        // SAFETY: Only instances of this class use the ivar, with its declared storage type.
        unsafe { self.stroke.load(view) }
    }
}

fn new_overlay_view(_main: MainThreadMarker, frame: CGRect) -> Retained<NSView> {
    let class = VIEW_CLASS.get_or_init(ViewClass::register).class;
    // SAFETY: The registered class is an NSView subclass and this runs on the main thread.
    let view: Allocated<NSView> = unsafe { msg_send![class, alloc] };
    NSView::initWithFrame(view, frame)
}

extern "C" fn is_flipped(_view: &AnyObject, _cmd: Sel) -> Bool {
    Bool::YES
}

extern "C" fn draw_rect(view: &AnyObject, _cmd: Sel, dirty_rect: CGRect) {
    let (Some(_main), Some(class)) = (MainThreadMarker::new(), VIEW_CLASS.get()) else {
        return;
    };
    // SAFETY: The callback receives an instance of the registered overlay class.
    let stroke = unsafe { class.stroke_slot(view) }.get();
    if !stroke.is_null() {
        // SAFETY: The slot owns a live Arc on the main thread. Retain a separate reference
        // before any drawing calls can reenter and replace or clear the slot.
        unsafe { Arc::increment_strong_count(stroke.cast::<Stroke>()) };
    }
    // SAFETY: A non-null pointer has the reference just retained above.
    let stroke = unsafe { take_stroke(stroke) };
    if let Some(graphics) = NSGraphicsContext::currentContext() {
        paint(&graphics.CGContext(), dirty_rect, stroke.as_deref());
    }
}

extern "C" fn dealloc(view: NonNull<AnyObject>, _cmd: Sel) {
    if let Some(class) = VIEW_CLASS.get() {
        // SAFETY: This is the final release of an instance of the registered class.
        let slot = unsafe { class.stroke_slot(view.as_ref()) };
        // SAFETY: Removing the slot's pointer transfers its Arc reference before superclass cleanup.
        drop(unsafe { take_stroke(slot.replace(ptr::null())) });
    }
    // SAFETY: Deallocation must call NSView's implementation exactly once after clearing the slot.
    let _: () = unsafe { msg_send![super(view, NSView::class()), dealloc] };
}

unsafe fn take_stroke(stroke: *const c_void) -> Option<Arc<Stroke>> {
    // SAFETY: The caller transfers one live Arc reference if the pointer is non-null.
    (!stroke.is_null()).then(|| unsafe { Arc::from_raw(stroke.cast()) })
}

fn paint(context: &CGContext, dirty_rect: CGRect, stroke: Option<&Stroke>) {
    let context = Some(context);
    CGContext::clear_rect(context, dirty_rect);
    let Some(stroke) = stroke else { return };

    CGContext::save_g_state(context);
    CGContext::set_stroke_color_with_color(context, Some(&stroke.color));
    CGContext::set_line_width(context, stroke.width);
    CGContext::set_line_cap(context, CGLineCap::Round);
    CGContext::set_line_join(context, stroke.join);
    CGContext::set_miter_limit(context, MITER_LIMIT);
    CGContext::begin_path(context);
    for command in &stroke.path.commands {
        match command {
            Command::Move(point) => CGContext::move_to_point(context, point.x, point.y),
            Command::Line(point) => CGContext::add_line_to_point(context, point.x, point.y),
            Command::Cubic {
                control1,
                control2,
                to,
            } => CGContext::add_curve_to_point(
                context, control1.x, control1.y, control2.x, control2.y, to.x, to.y,
            ),
            Command::Close => CGContext::close_path(context),
        }
    }
    CGContext::stroke_path(context);
    CGContext::restore_g_state(context);
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::rc::autoreleasepool;
    use objc2_core_graphics::{
        CGBitmapContextCreate, CGBitmapContextGetData, CGColorSpace, CGImageAlphaInfo,
        CGImageByteOrderInfo, kCGColorSpaceSRGB,
    };
    use pointer_gesture_rendering::Point;
    use std::{ptr, slice};

    #[test]
    fn paints_stroke_in_points_and_clears_to_transparent() {
        autoreleasepool(|_| {
            for scale in [1, 2] {
                let size = 32 * scale;
                let stride = size * 4;
                // SAFETY: Core Graphics initializes the constant for its process lifetime.
                let color_space =
                    CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })).unwrap();
                // SAFETY: Core Graphics owns the pixel buffer when given null storage.
                let context = unsafe {
                    CGBitmapContextCreate(
                        ptr::null_mut(),
                        size,
                        size,
                        8,
                        stride,
                        Some(&color_space),
                        CGImageByteOrderInfo::Order32Big.0 | CGImageAlphaInfo::PremultipliedLast.0,
                    )
                }
                .unwrap();
                // Match the flipped, point-based context AppKit supplies to the view.
                CGContext::translate_ctm(Some(&context), 0.0, size as f64);
                CGContext::scale_ctm(Some(&context), scale as f64, -(scale as f64));

                let viewport = CGRect::new(CGPoint::ZERO, CGSize::new(32.0, 32.0));
                let path = Path {
                    commands: vec![
                        Command::Move(Point { x: 5.0, y: 8.0 }),
                        Command::Line(Point { x: 24.0, y: 8.0 }),
                    ],
                };
                let stroke = Stroke::new(path, [1.0, 0.0, 0.0, 0.5], 4.0, true, viewport)
                    .expect("stroke in viewport");
                paint(&context, stroke.dirty_rect, Some(&stroke));

                let data = ptr::NonNull::new(CGBitmapContextGetData(Some(&context)).cast::<u8>())
                    .unwrap()
                    .as_ptr();
                let center = 8 * scale * stride + 12 * scale * 4;
                {
                    // SAFETY: The context owns this buffer and does not draw during the read.
                    let pixels = unsafe { slice::from_raw_parts(data, stride * size) };
                    let [red, green, blue, alpha] = pixels[center..center + 4] else {
                        unreachable!();
                    };
                    assert!((127..=128).contains(&alpha));
                    assert_eq!([red, green, blue], [alpha, 0, 0]);
                    assert_eq!(
                        pixels
                            .chunks_exact(stride)
                            .filter(|row| row[12 * scale * 4 + 3] != 0)
                            .count(),
                        4 * scale
                    );
                }

                paint(&context, stroke.dirty_rect, None);
                // SAFETY: The context still owns the buffer and no drawing follows this read.
                assert!(
                    unsafe { slice::from_raw_parts(data, stride * size) }
                        .iter()
                        .all(|&byte| byte == 0)
                );
            }
        });
    }
}
