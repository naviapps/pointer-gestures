use super::window::{REFRESH_LAYOUT, Resources};
use super::{OverlayError, validate};
use crate::MAX_DIRECTIONS;
use crate::drawing::{Bounds, OverlayState, OverlayStyle, OverlayTrace, OverlayUpdate};
use std::{
    ptr::{null, null_mut},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
    time::Instant,
};
use windows_sys::Win32::{Foundation::*, System::Threading::*, UI::WindowsAndMessaging::*};

/// What the overlay last asked Windows to show.
#[derive(Debug, Clone, Copy)]
pub struct WindowState {
    /// The window handle, valid until the overlay is deactivated or fails. Use it
    /// only to identify the window, for example to leave it out of a screen capture.
    pub window: usize,
    /// Whether a trace is shown.
    pub visible: bool,
    /// The window's rectangle in physical desktop pixels while it is visible.
    pub bounds: Option<Bounds>,
}

enum CommandRequest {
    Update(Option<OverlayTrace>),
    Configure(OverlayStyle),
    Clear,
    State,
    Shutdown,
}
struct Request {
    command: CommandRequest,
    reply: SyncSender<Result<WindowState, OverlayError>>,
}
struct Wake(HANDLE);
// A kernel event can be signalled from any thread; Arc keeps it alive through join.
unsafe impl Send for Wake {}
unsafe impl Sync for Wake {}
impl Drop for Wake {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
struct Worker {
    sender: SyncSender<Request>,
    wake: Arc<Wake>,
    thread: JoinHandle<()>,
    failure: Arc<Mutex<Option<OverlayError>>>,
}
impl Worker {
    fn error(&self) -> OverlayError {
        self.failure
            .lock()
            .ok()
            .and_then(|value| *value)
            .unwrap_or(OverlayError::WorkerStopped)
    }
}

/// A transparent window above the desktop that shows a live trace.
///
/// The window lets every click through and never takes the focus. Its thread draws
/// and clips by itself, and each call waits for that thread, so do not call it from
/// an input hook.
pub struct Overlay {
    style: OverlayStyle,
    worker: Option<Worker>,
}
impl Overlay {
    /// Checks the style. Nothing native is created yet.
    pub fn new(style: OverlayStyle) -> Result<Self, OverlayError> {
        Ok(Self {
            style: validate(style)?,
            worker: None,
        })
    }
    /// Creates the hidden window and its thread. Does nothing if already active.
    pub fn activate(&mut self) -> Result<(), OverlayError> {
        if let Some(worker) = &self.worker {
            return if worker.thread.is_finished() {
                Err(worker.error())
            } else {
                Ok(())
            };
        }
        let wake = unsafe { CreateEventW(null(), 0, 0, null()) };
        if wake.is_null() {
            return Err(system());
        }
        let wake = Arc::new(Wake(wake));
        let (sender, receiver) = mpsc::sync_channel(1);
        let (ready, started) = mpsc::sync_channel(1);
        let signal = Arc::clone(&wake);
        let style = self.style;
        let failure = Arc::new(Mutex::new(None));
        let failed = Arc::clone(&failure);
        let thread = thread::Builder::new()
            .name("pointer-gesture-overlay".into())
            .spawn(move || {
                let resources = Resources::new();
                match resources {
                    Ok(resources) => {
                        let _ = ready.send(Ok(()));
                        if let Err(error) = run(resources, style, &receiver, signal)
                            && let Ok(mut value) = failed.lock()
                        {
                            *value = Some(error);
                        }
                    }
                    Err(error) => {
                        let _ = ready.send(Err(error));
                    }
                }
            })
            .map_err(|_| OverlayError::WorkerStopped)?;
        match started.recv().unwrap_or(Err(OverlayError::WorkerStopped)) {
            Ok(()) => {
                self.worker = Some(Worker {
                    sender,
                    wake,
                    thread,
                    failure,
                });
                Ok(())
            }
            Err(error) => {
                let _ = thread.join();
                Err(error)
            }
        }
    }
    /// Shows a trace in physical desktop pixels. `None` hides the overlay after the
    /// last frame was visible.
    pub fn update(&mut self, trace: Option<OverlayTrace>) -> Result<WindowState, OverlayError> {
        if trace
            .as_ref()
            .is_some_and(|t| t.directions().len() > MAX_DIRECTIONS)
        {
            return Err(OverlayError::InvalidTrace);
        }
        self.request(CommandRequest::Update(trace))
    }
    /// Replaces the style and redraws. An invalid style changes nothing.
    pub fn set_style(&mut self, style: OverlayStyle) -> Result<(), OverlayError> {
        let style = validate(style)?;
        if self.worker.is_some() {
            self.request(CommandRequest::Configure(style))?;
        }
        self.style = style;
        Ok(())
    }
    /// Hides the overlay at once.
    pub fn clear(&mut self) -> Result<WindowState, OverlayError> {
        self.request(CommandRequest::Clear)
    }
    /// What the overlay shows now.
    pub fn state(&mut self) -> Result<WindowState, OverlayError> {
        self.request(CommandRequest::State)
    }
    /// Destroys the window and waits for its thread. The overlay can be activated
    /// again.
    pub fn deactivate(&mut self) -> Result<(), OverlayError> {
        if self.worker.is_none() {
            return Ok(());
        }
        let result = self.request(CommandRequest::Shutdown).map(|_| ());
        let worker = self.worker.take().unwrap();
        let joined = worker
            .thread
            .join()
            .map_err(|_| OverlayError::WorkerStopped);
        result.and(joined)
    }
    fn request(&mut self, command: CommandRequest) -> Result<WindowState, OverlayError> {
        let worker = self.worker.as_ref().ok_or(OverlayError::Inactive)?;
        let (reply, response) = mpsc::sync_channel(1);
        worker
            .sender
            .send(Request { command, reply })
            .map_err(|_| worker.error())?;
        if unsafe { SetEvent(worker.wake.0) } == 0 {
            return Err(system());
        }
        response.recv().unwrap_or_else(|_| Err(worker.error()))
    }
}
impl Drop for Overlay {
    fn drop(&mut self) {
        let _ = self.deactivate();
    }
}

pub(super) fn system() -> OverlayError {
    OverlayError::System(unsafe { GetLastError() })
}
fn now(origin: Instant) -> u64 {
    origin.elapsed().as_nanos().min(u64::MAX as u128) as u64
}

fn run(
    mut resources: Resources,
    mut style: OverlayStyle,
    receiver: &Receiver<Request>,
    wake: Arc<Wake>,
) -> Result<(), OverlayError> {
    let origin = Instant::now();
    let mut state = OverlayState::new(style.timing, None, 0);
    let mut deadline = None;
    loop {
        let elapsed = now(origin);
        let timeout = deadline.map_or(INFINITE, |d: u64| {
            d.saturating_sub(elapsed)
                .div_ceil(1_000_000)
                .min(u32::MAX as u64 - 1) as u32
        });
        let wait = unsafe {
            MsgWaitForMultipleObjectsEx(1, &wake.0, timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
        };
        if wait == WAIT_FAILED {
            return Err(system());
        }
        let mut message = MSG::default();
        while unsafe { PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) } != 0 {
            if message.message == REFRESH_LAYOUT
                && message.hwnd as usize == resources.state().window
            {
                let mut update = state.tick(now(origin));
                update.changed = true;
                apply(&mut resources, update, style, &mut deadline)?;
                continue;
            }
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        while let Ok(request) = receiver.try_recv() {
            let mut shutdown = false;
            let result = match request.command {
                CommandRequest::Update(trace) => apply(
                    &mut resources,
                    state.update(trace, now(origin)),
                    style,
                    &mut deadline,
                ),
                CommandRequest::Configure(next) => {
                    style = next;
                    let mut update = state.reconfigure(style.timing, now(origin));
                    update.changed = true;
                    apply(&mut resources, update, style, &mut deadline)
                }
                CommandRequest::Clear => {
                    let update = state.clear(now(origin));
                    deadline = update.deadline_ns;
                    resources.hide();
                    Ok(resources.state())
                }
                CommandRequest::State => Ok(resources.state()),
                CommandRequest::Shutdown => {
                    shutdown = true;
                    resources.hide();
                    Ok(resources.state())
                }
            };
            let error = result.as_ref().err().copied();
            let _ = request.reply.send(result);
            if shutdown {
                return Ok(());
            }
            if let Some(error) = error {
                return Err(error);
            }
        }
        if deadline.is_some_and(|d| d <= now(origin)) {
            apply(
                &mut resources,
                state.tick(now(origin)),
                style,
                &mut deadline,
            )?;
        }
    }
}
fn apply(
    resources: &mut Resources,
    update: OverlayUpdate,
    style: OverlayStyle,
    deadline: &mut Option<u64>,
) -> Result<WindowState, OverlayError> {
    *deadline = update.deadline_ns;
    if update.changed {
        if let Some(trace) = update.trace {
            if let Err(error) = resources.present(&trace, style) {
                resources.hide();
                return Err(error);
            }
        } else {
            resources.hide();
        }
    }
    Ok(resources.state())
}
