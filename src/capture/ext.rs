//! ext-image-copy-capture. A program opens a session for a screen or a window, and then
//! gets one picture after the other, each as soon as something has changed.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use smithay::backend::allocator::Fourcc;
use smithay::output::Output;
use smithay::reexports::wayland_protocols::ext::image_capture_source::v1::server::{
    ext_foreign_toplevel_image_capture_source_manager_v1::{
        self, ExtForeignToplevelImageCaptureSourceManagerV1,
    },
    ext_image_capture_source_v1::{self, ExtImageCaptureSourceV1},
    ext_output_image_capture_source_manager_v1::{self, ExtOutputImageCaptureSourceManagerV1},
};
use smithay::reexports::wayland_protocols::ext::image_copy_capture::v1::server::{
    ext_image_copy_capture_cursor_session_v1::{
        self, Error as CursorError, ExtImageCopyCaptureCursorSessionV1,
    },
    ext_image_copy_capture_frame_v1::{
        self, Error as FrameError, ExtImageCopyCaptureFrameV1, FailureReason,
    },
    ext_image_copy_capture_manager_v1::{
        self, Error as ManagerError, ExtImageCopyCaptureManagerV1, Options,
    },
    ext_image_copy_capture_session_v1::{
        self, Error as SessionError, ExtImageCopyCaptureSessionV1,
    },
};
use smithay::reexports::wayland_server::backend::ClientId;
use smithay::reexports::wayland_server::protocol::wl_buffer::WlBuffer;
use smithay::reexports::wayland_server::protocol::wl_shm;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};
use smithay::utils::{Physical, Size};

use super::{Captures, Frame, Request, Subject, View};
use crate::listing::window_behind;
use crate::sandbox::is_trusted;
use crate::state::Aura;

/// A program that watches a screen or a window.
#[derive(Debug)]
pub struct Session {
    object: ExtImageCopyCaptureSessionV1,
    pub(super) subject: Subject,
    /// What it was told last.
    size: Size<i32, Physical>,
}

/// What belongs to the object of a session.
pub struct SessionData {
    /// `None` if there is nothing to see.
    subject: Option<Subject>,
    cursor: bool,
    /// Whether there is a frame, of which there can only be one.
    busy: AtomicBool,
}

impl SessionData {
    fn new(subject: Option<Subject>, cursor: bool) -> Self {
        Self {
            subject,
            cursor,
            busy: AtomicBool::new(false),
        }
    }
}

pub struct FrameData {
    session: ExtImageCopyCaptureSessionV1,
    progress: Mutex<Progress>,
}

/// How far a program got with a frame.
#[derive(Default)]
struct Progress {
    buffer: Option<WlBuffer>,
    /// Which parts of it do not hold what they did in the last picture.
    stale: Vec<[i32; 4]>,
    captured: bool,
}

pub fn announce(display: &DisplayHandle) {
    display.create_global::<Aura, ExtOutputImageCaptureSourceManagerV1, _>(1, ());
    display.create_global::<Aura, ExtForeignToplevelImageCaptureSourceManagerV1, _>(1, ());
    display.create_global::<Aura, ExtImageCopyCaptureManagerV1, _>(1, ());
}

impl Captures {
    /// Has to be called when an output changes.
    pub fn update_output(&mut self, output: &Output) {
        if let Some(mode) = output.current_mode() {
            self.update_sessions(&Subject::Screen(output.clone()), mode.size);
        }
    }

    /// Tells everybody who watches this if they need other buffers.
    pub(super) fn update_sessions(&mut self, subject: &Subject, size: Size<i32, Physical>) {
        let mut outdated = Vec::new();
        for session in &mut self.sessions {
            if session.subject == *subject && session.size != size {
                session.size = size;
                outdated.push(session.object.clone());
            }
        }
        for session in outdated {
            self.describe_buffers(&session, size);
        }
        // Programs count on hearing at once that the buffer on its way does not fit any more.
        // xdg-desktop-portal-wlr 0.8.4 would ask for a second picture before that.
        let is_outdated =
            |view: &View| view.subject == *subject && view.extent.buffer_size() != size;
        for request in (self.waiting).extract_if(.., |request| is_outdated(&request.view)) {
            request.frame.fail(FailureReason::BufferConstraints);
        }
    }

    pub(super) fn end_sessions(&mut self, subject: &Subject) {
        for session in (self.sessions).extract_if(.., |session| session.subject == *subject) {
            session.object.stopped();
        }
    }

    /// Tells a program which buffers would do.
    fn describe_buffers(&self, session: &ExtImageCopyCaptureSessionV1, size: Size<i32, Physical>) {
        session.buffer_size(size.w as u32, size.h as u32);
        session.shm_format(wl_shm::Format::Xrgb8888);
        if let Some(canvases) = &self.canvases {
            let modifiers = (canvases.modifiers.iter())
                .flat_map(|modifier| u64::from(*modifier).to_ne_bytes())
                .collect();
            session.dmabuf_device(canvases.device.to_ne_bytes().to_vec());
            session.dmabuf_format(Fourcc::Xrgb8888 as u32, modifiers);
        }
        session.done();
    }
}

// --- what to look at -------------------------------------------------------

impl GlobalDispatch<ExtOutputImageCaptureSourceManagerV1, ()> for Aura {
    fn bind(
        _state: &mut Self,
        _display: &DisplayHandle,
        _client: &Client,
        manager: New<ExtOutputImageCaptureSourceManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(manager, ());
    }

    fn can_view(client: Client, _data: &()) -> bool {
        is_trusted(&client)
    }
}

impl Dispatch<ExtOutputImageCaptureSourceManagerV1, ()> for Aura {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _manager: &ExtOutputImageCaptureSourceManagerV1,
        request: ext_output_image_capture_source_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use ext_output_image_capture_source_manager_v1::Request as Asked;
        if let Asked::CreateSource { source, output } = request {
            data_init.init(source, Output::from_resource(&output).map(Subject::Screen));
        }
    }
}

impl GlobalDispatch<ExtForeignToplevelImageCaptureSourceManagerV1, ()> for Aura {
    fn bind(
        _state: &mut Self,
        _display: &DisplayHandle,
        _client: &Client,
        manager: New<ExtForeignToplevelImageCaptureSourceManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(manager, ());
    }

    fn can_view(client: Client, _data: &()) -> bool {
        is_trusted(&client)
    }
}

impl Dispatch<ExtForeignToplevelImageCaptureSourceManagerV1, ()> for Aura {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _manager: &ExtForeignToplevelImageCaptureSourceManagerV1,
        request: ext_foreign_toplevel_image_capture_source_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use ext_foreign_toplevel_image_capture_source_manager_v1::Request as Asked;
        if let Asked::CreateSource {
            source,
            toplevel_handle,
        } = request
        {
            data_init.init(source, window_behind(&toplevel_handle).map(Subject::Window));
        }
    }
}

impl Dispatch<ExtImageCaptureSourceV1, Option<Subject>> for Aura {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _source: &ExtImageCaptureSourceV1,
        _request: ext_image_capture_source_v1::Request,
        _subject: &Option<Subject>,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }
}

// --- sessions --------------------------------------------------------------

impl GlobalDispatch<ExtImageCopyCaptureManagerV1, ()> for Aura {
    fn bind(
        _state: &mut Self,
        _display: &DisplayHandle,
        _client: &Client,
        manager: New<ExtImageCopyCaptureManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(manager, ());
    }

    fn can_view(client: Client, _data: &()) -> bool {
        is_trusted(&client)
    }
}

impl Dispatch<ExtImageCopyCaptureManagerV1, ()> for Aura {
    fn request(
        state: &mut Self,
        _client: &Client,
        manager: &ExtImageCopyCaptureManagerV1,
        request: ext_image_copy_capture_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use ext_image_copy_capture_manager_v1::Request as Asked;
        match request {
            Asked::CreateSession {
                session,
                source,
                options,
            } => {
                let subject = source.data::<Option<Subject>>().cloned().flatten();
                let (options, valid) = match options {
                    WEnum::Value(options) => (options, true),
                    WEnum::Unknown(_) => (Options::empty(), false),
                };
                let cursor = options.contains(Options::PaintCursors);
                let object = data_init.init(session, SessionData::new(subject.clone(), cursor));
                if !valid {
                    return manager.post_error(ManagerError::InvalidOption, "unknown options");
                }
                let extent = subject.as_ref().and_then(|it| state.extent_of(it));
                let Some((subject, extent)) = subject.zip(extent) else {
                    return object.stopped();
                };
                let size = extent.buffer_size();
                state.captures.describe_buffers(&object, size);
                state.captures.sessions.push(Session {
                    object,
                    subject,
                    size,
                });
            }
            Asked::CreatePointerCursorSession { session, .. } => {
                data_init.init(session, AtomicBool::new(false));
            }
            _ => {}
        }
    }
}

/// Pictures of only the cursor are not available. For programs that ask for them
/// it never enters the screen.
impl Dispatch<ExtImageCopyCaptureCursorSessionV1, AtomicBool> for Aura {
    fn request(
        _state: &mut Self,
        _client: &Client,
        cursor: &ExtImageCopyCaptureCursorSessionV1,
        request: ext_image_copy_capture_cursor_session_v1::Request,
        used: &AtomicBool,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use ext_image_copy_capture_cursor_session_v1::Request as Asked;
        if let Asked::GetCaptureSession { session } = request {
            let session = data_init.init(session, SessionData::new(None, false));
            if used.swap(true, Ordering::Relaxed) {
                return cursor.post_error(CursorError::DuplicateSession, "there is a session");
            }
            session.stopped();
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, SessionData> for Aura {
    fn request(
        _state: &mut Self,
        _client: &Client,
        session: &ExtImageCopyCaptureSessionV1,
        request: ext_image_copy_capture_session_v1::Request,
        data: &SessionData,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use ext_image_copy_capture_session_v1::Request as Asked;
        if let Asked::CreateFrame { frame } = request {
            let frame_data = FrameData {
                session: session.clone(),
                progress: Mutex::default(),
            };
            data_init.init(frame, frame_data);
            if data.busy.swap(true, Ordering::Relaxed) {
                session.post_error(SessionError::DuplicateFrame, "there is a frame already");
            }
        }
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        session: &ExtImageCopyCaptureSessionV1,
        _data: &SessionData,
    ) {
        (state.captures.sessions).retain(|other| other.object != *session);
    }
}

// --- frames ----------------------------------------------------------------

impl Dispatch<ExtImageCopyCaptureFrameV1, FrameData> for Aura {
    fn request(
        state: &mut Self,
        _client: &Client,
        frame: &ExtImageCopyCaptureFrameV1,
        request: ext_image_copy_capture_frame_v1::Request,
        data: &FrameData,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        use ext_image_copy_capture_frame_v1::Request as Asked;
        if matches!(request, Asked::Destroy) {
            return;
        }
        let mut progress = data.progress.lock().unwrap();
        if progress.captured {
            return frame.post_error(FrameError::AlreadyCaptured, "this frame is in use");
        }
        match request {
            Asked::AttachBuffer { buffer } => progress.buffer = Some(buffer),
            Asked::DamageBuffer {
                x,
                y,
                width,
                height,
            } if x < 0 || y < 0 || width <= 0 || height <= 0 => {
                frame.post_error(FrameError::InvalidBufferDamage, "buffers have no such part");
            }
            Asked::DamageBuffer {
                x,
                y,
                width,
                height,
            } => progress.stale.push([x, y, width, height]),
            Asked::Capture => {
                let Some(buffer) = progress.buffer.take() else {
                    return frame.post_error(FrameError::NoBuffer, "there is no buffer");
                };
                progress.captured = true;
                let stale = std::mem::take(&mut progress.stale);
                state.capture(frame, &data.session, buffer, &stale);
            }
            _ => {}
        }
    }

    fn destroyed(
        _state: &mut Self,
        _client: ClientId,
        _frame: &ExtImageCopyCaptureFrameV1,
        data: &FrameData,
    ) {
        if let Some(session) = data.session.data::<SessionData>() {
            session.busy.store(false, Ordering::Relaxed);
        }
    }
}

impl Aura {
    fn capture(
        &mut self,
        frame: &ExtImageCopyCaptureFrameV1,
        session: &ExtImageCopyCaptureSessionV1,
        buffer: WlBuffer,
        stale: &[[i32; 4]],
    ) {
        let view = session.data::<SessionData>().and_then(|data| {
            let subject = data.subject.clone()?;
            let extent = self.extent_of(&subject)?;
            View::new(session.id(), subject, extent, None, data.cursor)
        });
        let Some(view) = view else {
            return frame.failed(FailureReason::Stopped);
        };
        if !view.fits(&buffer) {
            return frame.failed(FailureReason::BufferConstraints);
        }
        let request = Request {
            frame: Frame::Ext(frame.clone()),
            stale: stale.iter().map(|part| view.out_of_buffer(*part)).collect(),
            view,
            buffer,
            on_change: true,
        };
        let now = self.clock.now().into();
        self.captures.ask(request, now);
        self.needs_redraw = true;
    }
}
