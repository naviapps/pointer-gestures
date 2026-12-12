//! Opt-in native composition and click-through check for an isolated Windows desktop.

fn main() {
    assert!(
        std::env::args().skip(1).eq(["--owned-desktop"]),
        "run this probe only in an isolated Windows desktop with --owned-desktop"
    );
    #[cfg(windows)]
    probe::run();
    #[cfg(not(windows))]
    panic!("desktop_overlay_probe requires Windows");
}

#[cfg(windows)]
mod probe {
    use pointer_gesture_rendering::{CornerStyle, Direction, OverlayTiming, OverlayTrace, Point};
    use pointer_gesture_rendering_windows::{Configuration, Error, Overlay};
    use std::{
        ptr::{null, null_mut},
        sync::atomic::{AtomicU32, Ordering},
        thread,
        time::{Duration, Instant},
    };
    use windows_sys::Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{
            LibraryLoader::GetModuleHandleW,
            Threading::{
                GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources,
                GetProcessHandleCount,
            },
        },
        UI::{HiDpi::*, WindowsAndMessaging::*},
    };

    const INPUT_TAG: usize = 0x5047_4f56;
    const CLICK_THROUGH_STYLES: u32 = WS_EX_LAYERED | WS_EX_TRANSPARENT;
    static BUTTON_EVENTS: AtomicU32 = AtomicU32::new(0);

    unsafe extern "system" fn window_proc(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if matches!(message, WM_LBUTTONDOWN | WM_LBUTTONUP)
            && unsafe { GetMessageExtraInfo() } as usize == INPUT_TAG
        {
            BUTTON_EVENTS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    struct Receiver {
        window: HWND,
        instance: HINSTANCE,
        class: Vec<u16>,
    }

    impl Receiver {
        fn new() -> Self {
            let mut work_area = RECT::default();
            assert_ne!(
                unsafe {
                    SystemParametersInfoW(
                        SPI_GETWORKAREA,
                        0,
                        (&mut work_area as *mut RECT).cast(),
                        0,
                    )
                },
                0,
                "read the primary monitor work area"
            );
            assert!(
                work_area.right - work_area.left >= 360 && work_area.bottom - work_area.top >= 300
            );

            let class: Vec<u16> = "PointerGestureOverlayProbe\0".encode_utf16().collect();
            let instance = unsafe { GetModuleHandleW(null()) };
            assert!(!instance.is_null());
            let definition = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                hbrBackground: unsafe { GetStockObject(WHITE_BRUSH) },
                ..Default::default()
            };
            assert_ne!(unsafe { RegisterClassW(&definition) }, 0);
            let mut receiver = Self {
                window: null_mut(),
                instance,
                class,
            };
            receiver.window = unsafe {
                CreateWindowExW(
                    0,
                    receiver.class.as_ptr(),
                    receiver.class.as_ptr(),
                    WS_POPUP,
                    work_area.left + 20,
                    work_area.top + 20,
                    320,
                    260,
                    null_mut(),
                    null_mut(),
                    instance,
                    null(),
                )
            };
            assert!(
                !receiver.window.is_null(),
                "create the owned input receiver"
            );
            unsafe {
                ShowWindow(receiver.window, SW_SHOWNORMAL);
                UpdateWindow(receiver.window);
                SetForegroundWindow(receiver.window);
            }
            wait_for("owned receiver foreground", || receiver.is_foreground());
            receiver
        }

        fn screen_point(&self, x: i32, y: i32) -> POINT {
            let mut point = POINT { x, y };
            assert_ne!(unsafe { ClientToScreen(self.window, &mut point) }, 0);
            point
        }

        fn is_foreground(&self) -> bool {
            unsafe { GetForegroundWindow() == self.window }
        }

        fn assert_click_target(&self, overlay: HWND, point: POINT) {
            assert!(
                self.is_foreground(),
                "the owned receiver must be foreground"
            );
            let hit = unsafe { WindowFromPoint(point) };
            if hit == overlay {
                // WindowFromPoint can treat the dedicated overlay thread as opaque.
                // Verify its own styles and the underlying desktop hit separately.
                let mut process = 0;
                assert_ne!(
                    unsafe { GetWindowThreadProcessId(overlay, &mut process) },
                    0
                );
                assert_eq!(process, std::process::id());
                let styles = unsafe { GetWindowLongW(overlay, GWL_EXSTYLE) } as u32;
                assert_eq!(styles & CLICK_THROUGH_STYLES, CLICK_THROUGH_STYLES);
                let desktop = unsafe { GetDesktopWindow() };
                let mut desktop_point = point;
                assert_ne!(unsafe { ScreenToClient(desktop, &mut desktop_point) }, 0);
                let flags = CWP_SKIPINVISIBLE | CWP_SKIPDISABLED | CWP_SKIPTRANSPARENT;
                assert_eq!(
                    unsafe { ChildWindowFromPointEx(desktop, desktop_point, flags) },
                    self.window,
                    "the owned receiver must be under the transparent overlay"
                );
            } else {
                assert_eq!(
                    hit, self.window,
                    "the input point must target the owned receiver"
                );
            }
            let mut gui = GUITHREADINFO {
                cbSize: size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            assert_ne!(unsafe { GetGUIThreadInfo(0, &mut gui) }, 0);
            assert!(
                gui.hwndCapture.is_null(),
                "mouse capture could redirect fixture input"
            );
        }
    }

    impl Drop for Receiver {
        fn drop(&mut self) {
            unsafe {
                if !self.window.is_null() {
                    DestroyWindow(self.window);
                }
                UnregisterClassW(self.class.as_ptr(), self.instance);
            }
        }
    }

    struct Pixels {
        screen: HDC,
        memory: HDC,
        bitmap: HBITMAP,
        previous: HGDIOBJ,
    }

    impl Pixels {
        fn new() -> Self {
            let mut pixels = Self {
                screen: unsafe { GetDC(null_mut()) },
                memory: null_mut(),
                bitmap: null_mut(),
                previous: null_mut(),
            };
            assert!(!pixels.screen.is_null());
            pixels.memory = unsafe { CreateCompatibleDC(pixels.screen) };
            assert!(!pixels.memory.is_null());
            pixels.bitmap = unsafe { CreateCompatibleBitmap(pixels.screen, 1, 1) };
            assert!(!pixels.bitmap.is_null());
            pixels.previous = unsafe { SelectObject(pixels.memory, pixels.bitmap) };
            assert!(!pixels.previous.is_null());
            pixels
        }

        fn sample(&self, POINT { x, y }: POINT) -> [u8; 4] {
            unsafe {
                assert_ne!(
                    BitBlt(
                        self.memory,
                        0,
                        0,
                        1,
                        1,
                        self.screen,
                        x,
                        y,
                        SRCCOPY | CAPTUREBLT
                    ),
                    0,
                    "sample pixels composited onto the owned receiver"
                );
                let color = GetPixel(self.memory, 0, 0);
                assert_ne!(color, CLR_INVALID);
                color.to_le_bytes()
            }
        }
    }

    impl Drop for Pixels {
        fn drop(&mut self) {
            unsafe {
                if !self.previous.is_null() {
                    SelectObject(self.memory, self.previous);
                }
                if !self.bitmap.is_null() {
                    DeleteObject(self.bitmap);
                }
                if !self.memory.is_null() {
                    DeleteDC(self.memory);
                }
                ReleaseDC(null_mut(), self.screen);
            }
        }
    }

    // MOUSEINPUT is the largest member of the Win32 INPUT union. This probe sends
    // only mouse events and uses the same layout without adding a Cargo feature.
    #[repr(C)]
    struct MouseInput {
        dx: i32,
        dy: i32,
        data: u32,
        flags: u32,
        time: u32,
        extra_info: usize,
    }

    #[repr(C)]
    struct Input {
        kind: u32,
        mouse: MouseInput,
    }

    const _: () = assert!(
        size_of::<Input>()
            == if cfg!(target_pointer_width = "64") {
                40
            } else {
                28
            }
    );
    const LEFT_DOWN: u32 = 0x0002;
    const LEFT_UP: u32 = 0x0004;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn SendInput(count: u32, input: *const Input, size: i32) -> u32;
    }

    fn mouse_input(flags: u32) -> Input {
        Input {
            kind: 0, // INPUT_MOUSE
            mouse: MouseInput {
                dx: 0,
                dy: 0,
                data: 0,
                flags,
                time: 0,
                extra_info: INPUT_TAG,
            },
        }
    }

    struct Cursor(POINT);

    impl Drop for Cursor {
        fn drop(&mut self) {
            unsafe { SetCursorPos(self.0.x, self.0.y) };
        }
    }

    fn check_click_through(receiver: &Receiver, overlay: HWND, point: POINT) {
        receiver.assert_click_target(overlay, point);
        let mut original = POINT::default();
        assert_ne!(unsafe { GetCursorPos(&mut original) }, 0);
        let _cursor = Cursor(original);
        assert_ne!(unsafe { SetCursorPos(point.x, point.y) }, 0);
        let mut current = POINT::default();
        assert_ne!(unsafe { GetCursorPos(&mut current) }, 0);
        assert_eq!((current.x, current.y), (point.x, point.y));
        receiver.assert_click_target(overlay, point);
        let pair = [mouse_input(LEFT_DOWN), mouse_input(LEFT_UP)];
        let size = size_of::<Input>() as i32;
        let inserted = unsafe { SendInput(2, pair.as_ptr(), size) };
        if inserted == 1 {
            unsafe { SendInput(1, &pair[1], size) };
        }
        assert_eq!(
            inserted, 2,
            "inject a tagged mouse click into the owned receiver"
        );
        wait_for(
            "tagged click passes through the visible native overlay",
            || BUTTON_EVENTS.load(Ordering::Relaxed) == 2,
        );
        assert!(receiver.is_foreground());
    }

    fn wait_for(description: &str, mut ready: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let mut message = MSG::default();
            unsafe {
                while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            if ready() {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {description}"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn resources() -> [u32; 3] {
        let process = unsafe { GetCurrentProcess() };
        let mut handles = 0;
        assert_ne!(unsafe { GetProcessHandleCount(process, &mut handles) }, 0);
        unsafe {
            [
                handles,
                GetGuiResources(process, GR_GDIOBJECTS),
                GetGuiResources(process, GR_USEROBJECTS),
            ]
        }
    }

    fn red([r, g, b, _]: [u8; 4]) -> bool {
        r > 180 && g < 90 && b < 100
    }
    fn blue([r, g, b, _]: [u8; 4]) -> bool {
        b > 180 && r < 90 && g < 130
    }
    fn white([r, g, b, _]: [u8; 4]) -> bool {
        r > 220 && g > 220 && b > 220
    }

    pub(super) fn run() {
        assert!(
            !unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }
                .is_null()
        );
        let receiver = Receiver::new();
        let pixels = Pixels::new();
        let at = |x, y| receiver.screen_point(x, y);
        let point = |x, y| {
            let POINT { x, y } = at(x, y);
            Point {
                x: f64::from(x),
                y: f64::from(y),
            }
        };
        let start = point(60, 100);
        let turn = point(180, 100);
        let end = point(180, 180);
        let line = OverlayTrace::new(&[Direction::Right], &[start, turn], None).unwrap();
        let corner = OverlayTrace::new(
            &[Direction::Right, Direction::Down],
            &[start, turn, end],
            None,
        )
        .unwrap();
        let config = Configuration {
            color: [240, 30, 50, 255],
            line_width: 4.,
            corners: CornerStyle::default(),
            timing: OverlayTiming::new(0.25, 24.),
        };

        wait_for("unobscured receiver background", || {
            white(pixels.sample(at(120, 100)))
        });
        let mut overlay = Overlay::new(config).unwrap();
        assert!(matches!(overlay.state(), Err(Error::Inactive)));
        overlay.activate().unwrap();
        let hidden = overlay.state().unwrap();
        let window = hidden.window as HWND;
        assert!(!hidden.visible && hidden.bounds.is_none());
        assert!(unsafe { IsWindow(window) != 0 && IsWindowVisible(window) == 0 });
        overlay.activate().unwrap();
        assert_eq!(overlay.state().unwrap().window, hidden.window);

        let styles = CLICK_THROUGH_STYLES | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        assert_eq!(
            unsafe { GetWindowLongW(window, GWL_EXSTYLE) } as u32 & styles,
            styles
        );
        let mut owner = 0;
        let receiver_thread = unsafe { GetWindowThreadProcessId(receiver.window, &mut owner) };
        assert_eq!(owner, std::process::id());
        let overlay_thread = unsafe { GetWindowThreadProcessId(window, &mut owner) };
        assert_eq!(owner, std::process::id());
        assert_ne!(overlay_thread, 0);
        assert_ne!(overlay_thread, receiver_thread);

        let click = at(120, 100);
        assert_eq!(unsafe { WindowFromPoint(click) }, receiver.window);
        assert!(overlay.update(Some(line.clone())).unwrap().visible);
        wait_for("thin red stroke in the desktop compositor", || {
            red(pixels.sample(at(75, 100)))
                && red(pixels.sample(at(155, 100)))
                && white(pixels.sample(at(120, 104)))
        });
        assert!(receiver.is_foreground());
        let wide = Configuration {
            color: [20, 80, 230, 255],
            line_width: 12.,
            ..config
        };
        overlay.set_configuration(wide).unwrap();
        assert_eq!(
            overlay.set_configuration(Configuration {
                line_width: f64::NAN,
                ..config
            }),
            Err(Error::InvalidConfiguration)
        );
        assert_eq!(overlay.state().unwrap().window, hidden.window);
        wait_for("wider blue stroke after live configuration", || {
            blue(pixels.sample(at(120, 100)))
                && blue(pixels.sample(at(120, 104)))
                && white(pixels.sample(at(120, 110)))
        });

        assert_ne!(
            unsafe {
                SendMessageTimeoutW(
                    window,
                    WM_DISPLAYCHANGE,
                    0,
                    0,
                    SMTO_ABORTIFHUNG,
                    1000,
                    null_mut(),
                )
            },
            0,
            "notify only the owned overlay of a display change"
        );
        assert!(overlay.state().unwrap().visible && receiver.is_foreground());
        assert!(blue(pixels.sample(at(120, 100))));
        check_click_through(&receiver, window, click);

        let cleared = overlay.clear().unwrap();
        assert_eq!(cleared.window, hidden.window);
        assert!(!cleared.visible && unsafe { IsWindowVisible(window) } == 0);
        wait_for("desktop compositor clearing the stroke", || {
            white(pixels.sample(at(120, 100)))
        });
        overlay.set_configuration(config).unwrap();
        assert!(overlay.update(Some(corner.clone())).unwrap().visible);
        wait_for("both axes of the curved stroke", || {
            red(pixels.sample(at(120, 100)))
                && red(pixels.sample(at(180, 155)))
                && white(pixels.sample(at(170, 155)))
        });

        overlay.clear().unwrap();
        overlay.update(Some(line.clone())).unwrap();
        let final_frame = overlay.update(None).unwrap();
        assert!(final_frame.visible);
        overlay.set_configuration(wide).unwrap();
        assert_eq!(overlay.state().unwrap().window, hidden.window);
        wait_for("autonomous native final-frame hide", || {
            !overlay.state().unwrap().visible && unsafe { IsWindowVisible(window) } == 0
        });
        wait_for("desktop compositor hiding the final stroke", || {
            white(pixels.sample(at(120, 100)))
        });
        assert!(receiver.is_foreground());
        overlay.deactivate().unwrap();
        overlay.deactivate().unwrap();
        assert_eq!(unsafe { IsWindow(window) }, 0);

        let before = resources();
        for _ in 0..8 {
            overlay.activate().unwrap();
            let state = overlay.update(Some(line.clone())).unwrap();
            assert!(state.visible);
            overlay.deactivate().unwrap();
            assert_eq!(unsafe { IsWindow(state.window as HWND) }, 0);
        }
        let after = resources();
        for ((before, after), tolerance) in before.into_iter().zip(after).zip([2, 1, 1]) {
            assert!(
                after <= before + tolerance,
                "owned native resources accumulated: {before} -> {after}"
            );
        }
        println!("Windows overlay desktop probe passed");
    }
}
