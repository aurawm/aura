//! ext-image-copy-capture. A program opens a session for a screen, and then gets
//! one picture after the other, each as soon as something has changed.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use smithay::backend::allocator::Fourcc;
use smithay::output::Output;
use smithay::reexports::wayland_protocols::ext::image_capture_source::v1::server::{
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

use super::{Captures, Frame, Request, View};
use crate::sandbox::is_trusted;
use crate::state::Aura;

/// A program that watches a screen.
#[derive(Debug)]
pub struct Session {
    object: ExtImageCopyCaptureSessionV1,
    output: Output,
    /// What it was told last.
    size: Size<i32, Physical>,
}

/// What belongs to the object of a session.
pub struct SessionData {
    /// `None` if there is nothing to see.
    output: Option<Output>,
    cursor: bool,
    /// Whether there is a frame, of which there can only be one.
    busy: AtomicBool,
}

impl SessionData {
    fn new(output: Option<Output>, cursor: bool) -> Self {
        Self {
            output,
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
    captured: bool,
}

pub fn announce(display: &DisplayHandle) {
    display.create_global::<Aura, ExtOutputImageCaptureSourceManagerV1, _>(1, ());
    display.create_global::<Aura, ExtImageCopyCaptureManagerV1, _>(1, ());
}

impl Captures {
    /// Has to be called when an output changes.
    pub fn update_sessions(&mut self, output: &Output) {
        let Some(size) = output.current_mode().map(|mode| mode.size) else {
            return;
        };
        let mut outdated = Vec::new();
        for session in &mut self.sessions {
            if session.output == *output && session.size != size {
                session.size = size;
                outdated.push(session.object.clone());
            }
        }
        for session in outdated {
            self.describe_buffers(&session, size);
        }
    }

    pub(super) fn end_sessions(&mut self, output: &Output) {
        for session in (self.sessions).extract_if(.., |session| session.output == *output) {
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
            data_init.init(source, Output::from_resource(&output));
        }
    }
}

impl Dispatch<ExtImageCaptureSourceV1, Option<Output>> for Aura {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _source: &ExtImageCaptureSourceV1,
        _request: ext_image_capture_source_v1::Request,
        _output: &Option<Output>,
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
                let output = source.data::<Option<Output>>().cloned().flatten();
                let output = output.filter(|output| state.outputs.contains(output));
                let (options, valid) = match options {
                    WEnum::Value(options) => (options, true),
                    WEnum::Unknown(_) => (Options::empty(), false),
                };
                let cursor = options.contains(Options::PaintCursors);
                let object = data_init.init(session, SessionData::new(output.clone(), cursor));
                if !valid {
                    return manager.post_error(ManagerError::InvalidOption, "unknown options");
                }
                let Some((output, mode)) =
                    output.and_then(|o| Some((o.clone(), o.current_mode()?)))
                else {
                    return object.stopped();
                };
                state.captures.describe_buffers(&object, mode.size);
                state.captures.sessions.push(Session {
                    object,
                    output,
                    size: mode.size,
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
            // What the buffer holds already does not matter, all of it is drawn.
            Asked::DamageBuffer {
                x,
                y,
                width,
                height,
            } if x < 0 || y < 0 || width <= 0 || height <= 0 => {
                frame.post_error(FrameError::InvalidBufferDamage, "buffers have no such part");
            }
            Asked::Capture => {
                let Some(buffer) = progress.buffer.take() else {
                    return frame.post_error(FrameError::NoBuffer, "there is no buffer");
                };
                progress.captured = true;
                state.capture(frame, &data.session, buffer);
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
    ) {
        let view = session.data::<SessionData>().and_then(|data| {
            let output = data.output.clone();
            let output = output.filter(|output| self.outputs.contains(output))?;
            View::new(session.id(), output, None, data.cursor)
        });
        let Some(view) = view else {
            return frame.failed(FailureReason::Stopped);
        };
        if !view.fits(&buffer) {
            return frame.failed(FailureReason::BufferConstraints);
        }
        self.captures.waiting.push(Request {
            frame: Frame::Ext(frame.clone()),
            view,
            buffer,
            on_change: true,
        });
        self.needs_redraw = true;
    }
}
