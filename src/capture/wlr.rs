//! wlr-screencopy, which is on its way out. A program asks for every single
//! picture, and may ask for only a part of the screen.

use std::sync::atomic::{AtomicBool, Ordering};

use smithay::backend::allocator::Fourcc;
use smithay::output::Output;
use smithay::reexports::wayland_protocols_wlr::screencopy::v1::server::zwlr_screencopy_frame_v1::{
    self, Error, ZwlrScreencopyFrameV1,
};
use smithay::reexports::wayland_protocols_wlr::screencopy::v1::server::zwlr_screencopy_manager_v1::{
    self, ZwlrScreencopyManagerV1,
};
use smithay::reexports::wayland_server::protocol::wl_shm;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};

use super::{Frame, Request, Subject, View};
use crate::sandbox::is_trusted;
use crate::state::Aura;

/// What belongs to a frame a program has asked for.
pub struct FrameData {
    /// `None` if there is nothing to see.
    view: Option<View>,
    used: AtomicBool,
}

pub fn announce(display: &DisplayHandle) {
    display.create_global::<Aura, ZwlrScreencopyManagerV1, _>(3, ());
}

impl GlobalDispatch<ZwlrScreencopyManagerV1, ()> for Aura {
    fn bind(
        _state: &mut Self,
        _display: &DisplayHandle,
        _client: &Client,
        manager: New<ZwlrScreencopyManagerV1>,
        _data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(manager, ());
    }

    fn can_view(client: Client, _data: &()) -> bool {
        is_trusted(&client)
    }
}

impl Dispatch<ZwlrScreencopyManagerV1, ()> for Aura {
    fn request(
        state: &mut Self,
        _client: &Client,
        manager: &ZwlrScreencopyManagerV1,
        request: zwlr_screencopy_manager_v1::Request,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use zwlr_screencopy_manager_v1::Request as Asked;
        let (frame, cursor, output, part) = match request {
            Asked::CaptureOutput {
                frame,
                overlay_cursor,
                output,
            } => (frame, overlay_cursor, output, None),
            Asked::CaptureOutputRegion {
                frame,
                overlay_cursor,
                output,
                x,
                y,
                width,
                height,
            } => (frame, overlay_cursor, output, Some([x, y, width, height])),
            _ => return,
        };
        let view = Output::from_resource(&output).and_then(|output| {
            let subject = Subject::Screen(output);
            let extent = state.extent_of(&subject)?;
            View::new(manager.id(), subject, extent, part, cursor != 0)
        });
        let size = view.as_ref().map(|view| view.buffer_size());
        let used = AtomicBool::new(false);
        let frame = data_init.init(frame, FrameData { view, used });
        let Some(size) = size else {
            return frame.failed();
        };

        let (width, height) = (size.w as u32, size.h as u32);
        frame.buffer(wl_shm::Format::Xrgb8888, width, height, 4 * width);
        if frame.version() >= 3 {
            if state.captures.canvases.is_some() {
                frame.linux_dmabuf(Fourcc::Xrgb8888 as u32, width, height);
            }
            frame.buffer_done();
        }
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, FrameData> for Aura {
    fn request(
        state: &mut Self,
        _client: &Client,
        frame: &ZwlrScreencopyFrameV1,
        request: zwlr_screencopy_frame_v1::Request,
        data: &FrameData,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        use zwlr_screencopy_frame_v1::Request as Asked;
        let (buffer, on_change) = match request {
            Asked::Copy { buffer } => (buffer, false),
            Asked::CopyWithDamage { buffer } => (buffer, true),
            _ => return,
        };
        if data.used.swap(true, Ordering::Relaxed) {
            return frame.post_error(Error::AlreadyUsed, "this frame already has a buffer");
        }
        // Without a view the program knows already that this will not work.
        let Some(view) = &data.view else { return };
        if !view.fits(&buffer) {
            return frame.post_error(Error::InvalidBuffer, "not one of the buffers on offer");
        }
        if state.extent_of(&view.subject).is_none() {
            return frame.failed();
        }
        let request = Request {
            frame: Frame::Wlr(frame.clone()),
            view: view.clone(),
            buffer,
            // It does not say what is in the buffer.
            stale: vec![view.all()],
            on_change,
        };
        let now = state.clock.now().into();
        state.captures.ask(request, now);
        state.needs_redraw = true;
    }
}
