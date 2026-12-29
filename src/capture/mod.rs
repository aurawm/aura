//! Pictures of the screen for other programs: screenshots, video calls and
//! whatever else asks for them.
//!
//! A program says what it wants to see, hears which buffers would do, and hands
//! one over. It is filled from the same [`Scene`] as the screen, right after that
//! was drawn. So a picture never shows anything the screen does not, above all
//! not what is behind a lock. Somebody can also ask for a single window. That one is seen
//! wherever it is, but there are no pictures of it while the screen is locked.
//!
//! There are two protocols for this. Some programs only know the old one, [`wlr`],
//! such as hyprlock 0.9.8. Others need the current one, [`ext`]: with the old one,
//! video calls through xdg-desktop-portal-wlr 0.8.4 stop at the first picture.

use std::time::Duration;

use anyhow::{Result, anyhow, ensure};
use smithay::backend::allocator::{Buffer as _, Fourcc};
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::element::RenderElement;
use smithay::backend::renderer::element::utils::{Relocate, RelocateRenderElement};
use smithay::backend::renderer::gles::{GlesRenderer, GlesTexture};
use smithay::backend::renderer::sync::SyncPoint;
use smithay::backend::renderer::{Bind, ExportMem, Offscreen};
use smithay::desktop::PopupManager;
use smithay::output::Output;
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{Interest, Mode, PostAction};
use smithay::reexports::wayland_protocols::ext::image_copy_capture::v1::server::ext_image_copy_capture_frame_v1::{
    ExtImageCopyCaptureFrameV1, FailureReason,
};
use smithay::reexports::wayland_protocols_wlr::screencopy::v1::server::zwlr_screencopy_frame_v1::{
    Flags, ZwlrScreencopyFrameV1,
};
use smithay::reexports::wayland_server::backend::{ClientId, ObjectId};
use smithay::reexports::wayland_server::protocol::wl_buffer::WlBuffer;
use smithay::reexports::wayland_server::protocol::{wl_output, wl_shm};
use smithay::reexports::wayland_server::{DisplayHandle, Resource};
use smithay::utils::{Logical, Physical, Point, Rectangle, Size, Transform};
use smithay::wayland::dmabuf::get_dmabuf;
use smithay::wayland::shm::{with_buffer_contents, with_buffer_contents_mut};
use tracing::warn;

use self::audience::Audience;
use crate::backend::{Backend, Canvases};
use crate::render::{Scene, SceneElement, surface_elements};
use crate::shell::WindowId;
use crate::state::{Aura, pixels};

mod audience;
mod ext;
mod wlr;

/// How many views to remember. More are only in use if somebody makes them up.
const WATCHERS: usize = 16;

/// Everybody who wants pictures.
#[derive(Debug)]
pub struct Captures {
    waiting: Vec<Request>,
    /// Who got one before, the latest first.
    watchers: Vec<Watcher>,
    sessions: Vec<ext::Session>,
    /// What buffers on the GPU have to be like, if there is one.
    canvases: Option<Canvases>,
    pub audience: Audience,
}

/// What a picture can be of.
#[derive(Debug, Clone, PartialEq)]
enum Subject {
    Screen(Output),
    Window(WindowId),
}

/// How large that is.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Extent {
    /// The way round one looks at it.
    size: Size<i32, Physical>,
    scale: f64,
    /// How the screen is turned. Its pictures are as well, and programs know that.
    turned: Transform,
}

impl Extent {
    /// How large a buffer for all of it is.
    fn buffer_size(&self) -> Size<i32, Physical> {
        self.turned.transform_size(self.size)
    }
}

/// What somebody wants to see.
#[derive(Debug, Clone, PartialEq)]
struct View {
    /// Stands for whoever wants to see it.
    owner: ObjectId,
    subject: Subject,
    /// When the program asked.
    extent: Extent,
    /// The part of it, in physical px.
    area: Rectangle<i32, Physical>,
    cursor: bool,
}

#[derive(Debug, Clone)]
struct Request {
    frame: Frame,
    view: View,
    buffer: WlBuffer,
    /// Whether to wait until there is something the program has not seen yet.
    on_change: bool,
}

/// Remembers what a program has seen.
#[derive(Debug)]
struct Watcher {
    view: View,
    seen: OutputDamageTracker,
}

/// Where a program hears about its picture.
#[derive(Debug, Clone)]
enum Frame {
    Ext(ExtImageCopyCaptureFrameV1),
    Wlr(ZwlrScreencopyFrameV1),
}

impl Frame {
    fn is_alive(&self) -> bool {
        match self {
            Self::Ext(frame) => frame.is_alive(),
            Self::Wlr(frame) => frame.is_alive(),
        }
    }

    /// Whose it is, unless it is gone.
    fn client(&self) -> Option<ClientId> {
        let client = match self {
            Self::Ext(frame) => frame.client(),
            Self::Wlr(frame) => frame.client(),
        };
        client.map(|client| client.id())
    }

    fn fail(&self, reason: FailureReason) {
        match self {
            Self::Ext(frame) => frame.failed(reason),
            Self::Wlr(frame) => frame.failed(),
        }
    }

    /// Says that the picture is there, and what is new in it.
    fn finish(&self, changed: &[Rectangle<i32, Physical>], turned: Transform, time: Duration) {
        let seconds = time.as_secs();
        let (high, low) = ((seconds >> 32) as u32, seconds as u32);
        let rects = changed.iter().map(|rect| (rect.loc, rect.size));
        match self {
            Self::Ext(frame) => {
                frame.transform(wl_output::Transform::from(turned));
                rects.for_each(|(at, size)| frame.damage(at.x, at.y, size.w, size.h));
                frame.presentation_time(high, low, time.subsec_nanos());
                frame.ready();
            }
            Self::Wlr(frame) => {
                frame.flags(Flags::empty());
                rects.for_each(|(at, size)| {
                    frame.damage(at.x as u32, at.y as u32, size.w as u32, size.h as u32);
                });
                frame.ready(high, low, time.subsec_nanos());
            }
        }
    }
}

impl View {
    /// `part` is relative to the subject. `None` is all of it.
    fn new(
        owner: ObjectId,
        subject: Subject,
        extent: Extent,
        part: Option<[i32; 4]>,
        cursor: bool,
    ) -> Option<Self> {
        let Extent { size, scale, .. } = extent;
        let area = match part {
            Some([_, _, w, h]) if w <= 0 || h <= 0 => return None,
            Some([x, y, w, h]) => {
                let part = Rectangle::<i32, Logical>::new((x, y).into(), (w, h).into());
                let whole = Rectangle::from_size(size.to_f64());
                let part = part.to_f64().to_physical(scale).intersection(whole)?;
                part.to_i32_round()
            }
            None => Rectangle::from_size(size),
        };
        (!area.is_empty()).then_some(Self {
            owner,
            subject,
            extent,
            area,
            cursor,
        })
    }

    /// How large a buffer for this is.
    fn buffer_size(&self) -> Size<i32, Physical> {
        self.extent.turned.transform_size(self.area.size)
    }

    /// Where a part of the area is in the buffer.
    fn in_buffer(&self, mut part: Rectangle<i32, Physical>) -> Rectangle<i32, Physical> {
        part = (part.intersection(Rectangle::from_size(self.area.size))).unwrap_or_default();
        (self.extent.turned.invert()).transform_rect_in(part, &self.area.size)
    }

    /// Whether a picture can go there.
    fn fits(&self, buffer: &WlBuffer) -> bool {
        let (w, h) = (self.buffer_size().w, self.buffer_size().h);
        if let Ok(dmabuf) = get_dmabuf(buffer) {
            let size = dmabuf.size();
            return dmabuf.format().code == Fourcc::Xrgb8888 && (size.w, size.h) == (w, h);
        }
        with_buffer_contents(buffer, |_, _, data| {
            (data.format, data.width, data.height) == (wl_shm::Format::Xrgb8888, w, h)
                && data.stride >= 4 * w
        })
        .unwrap_or(false)
    }
}

impl Captures {
    /// Announces to clients that they can have pictures.
    pub fn new(display: &DisplayHandle, backend: &mut Backend) -> Self {
        ext::announce(display);
        wlr::announce(display);
        Self {
            waiting: Vec::new(),
            watchers: Vec::new(),
            sessions: Vec::new(),
            canvases: backend.canvases(),
            audience: Audience::default(),
        }
    }

    fn ask(&mut self, request: Request, now: Duration) {
        self.audience.note(&request, now);
        self.waiting.push(request);
    }

    /// Whether somebody is waiting for the next frame.
    pub fn are_wanted(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// Whether somebody wants to see this window by itself.
    pub fn are_of(&self, id: WindowId) -> bool {
        let is_of = |session: &ext::Session| session.subject == Subject::Window(id);
        self.sessions.iter().any(is_of)
    }

    pub fn remove_output(&mut self, output: &Output) {
        self.give_up(&Subject::Screen(output.clone()));
    }

    /// Lets everybody down who is waiting for a picture of something that is gone.
    fn give_up(&mut self, subject: &Subject) {
        let waiting = &mut self.waiting;
        for request in waiting.extract_if(.., |request| request.view.subject == *subject) {
            request.frame.fail(FailureReason::Stopped);
        }
        self.watchers.retain(|w| w.view.subject != *subject);
        self.end_sessions(subject);
        self.audience.forget(subject);
    }

    /// The tracker that knows what the program has seen.
    fn seen(&mut self, view: &View) -> &mut OutputDamageTracker {
        let known = self.watchers.iter().position(|w| w.view == *view);
        let watcher = match known {
            Some(index) => self.watchers.remove(index),
            None => Watcher {
                view: view.clone(),
                seen: OutputDamageTracker::new(
                    view.area.size,
                    view.extent.scale,
                    Transform::Normal,
                ),
            },
        };
        self.watchers.truncate(WATCHERS - 1);
        self.watchers.insert(0, watcher);
        &mut self.watchers[0].seen
    }
}

impl Aura {
    fn extent_of(&self, subject: &Subject) -> Option<Extent> {
        let output = match subject {
            Subject::Screen(output) => (self.outputs.contains(output)).then_some(output)?,
            Subject::Window(id) => self.output_of(*id)?,
        };
        let scale = output.current_scale().fractional_scale();
        let (size, turned) = match subject {
            Subject::Screen(_) => (pixels(output)?, output.current_transform()),
            Subject::Window(id) => {
                let window = self.apps.get(id)?.window.as_ref()?;
                let size = window.geometry().size.to_physical_precise_round(scale);
                (size, Transform::Normal)
            }
        };
        (!size.is_empty()).then_some(Extent {
            size,
            scale,
            turned,
        })
    }

    /// Tells those who want to see a window by itself when it has another size or is gone.
    /// Runs after every batch of events.
    pub fn update_shared_windows(&mut self) {
        let windows: Vec<_> = (self.captures.sessions.iter())
            .map(|session| session.subject.clone())
            .filter(|subject| matches!(subject, Subject::Window(_)))
            .collect();
        for window in windows {
            match self.extent_of(&window) {
                Some(extent) => self.captures.update_sessions(&window, extent.buffer_size()),
                None => self.captures.give_up(&window),
            }
        }
    }

    /// Hands out pictures of what an output shows, and of the windows that are on it or would
    /// be. Has to be called whenever it was drawn.
    pub fn take_pictures(&mut self, output: &Output, scene: &Scene) {
        let waiting = std::mem::take(&mut self.captures.waiting);
        let (requests, waiting): (Vec<_>, Vec<_>) = (waiting.into_iter())
            .filter(|request| request.frame.is_alive())
            .partition(|request| match &request.view.subject {
                Subject::Screen(screen) => screen == output,
                Subject::Window(id) => self.lock.is_none() && self.output_of(*id) == Some(output),
            });
        self.captures.waiting = waiting;
        for request in requests {
            let taken = match request.view.subject {
                Subject::Screen(_) => {
                    self.take_picture(&request, &scene.for_programs(request.view.cursor))
                }
                Subject::Window(id) => {
                    let elements = self.portrait(id, request.view.cursor);
                    self.take_picture(&request, &elements.iter().collect::<Vec<_>>())
                }
            };
            if let Err(err) = taken {
                warn!("cannot take a picture for a program: {err:#}");
                request.frame.fail(FailureReason::Unknown);
            }
        }
    }

    /// A window by itself, together with its menus as far as they are in front of it.
    fn portrait(&mut self, id: WindowId, cursor: bool) -> Vec<SceneElement> {
        let app = self.apps.get(&id);
        let window = app.and_then(|app| app.window.as_ref().zip(app.surface()));
        let Some(((window, root), output)) = window.zip(self.output_of(id)) else {
            return Vec::new();
        };
        if app.is_some_and(|app| app.is_private) {
            let extent = self.extent_of(&Subject::Window(id));
            let blank = extent.map(|extent| self.stage.blank(extent.size));
            return blank.into_iter().collect();
        }
        let corner = window.geometry().loc;
        let scale = output.current_scale().fractional_scale();
        let mut parts: Vec<_> = PopupManager::popups_for_surface(&root)
            .map(|(menu, at)| (menu.wl_surface().clone(), at - menu.geometry().loc))
            .collect();
        parts.push((root.into_owned(), Point::default() - corner));

        let pointer = self.pointer.current_location();
        let is_over_it = cursor && self.under(pointer).window == Some(id);
        let at = (self.shell.contents_in_view(id).filter(|_| is_over_it))
            .map(|contents| pointer - Point::from(contents.min()));
        let renderer = self.backend.renderer();
        let mut elements = match at {
            Some(at) => (self.cursor).elements(renderer, at.to_physical(scale), scale),
            None => Vec::new(),
        };
        for (surface, at) in parts {
            let at = at.to_physical_precise_round(scale);
            elements.extend(surface_elements(renderer, &surface, at, scale));
        }
        elements
    }

    fn take_picture(&mut self, request: &Request, shown: &[&SceneElement]) -> Result<()> {
        let (view, buffer) = (&request.view, &request.buffer);
        if self.extent_of(&view.subject) != Some(view.extent) || !buffer.is_alive() {
            // Nothing to complain about. The program has to ask again.
            request.frame.fail(FailureReason::BufferConstraints);
            return Ok(());
        }
        let offset = (-view.area.loc.x, -view.area.loc.y);
        let elements: Vec<_> = (shown.iter())
            .map(|element| {
                RelocateRenderElement::from_element(*element, offset, Relocate::Relative)
            })
            .collect();

        let (changed, _) = self.captures.seen(view).damage_output(1, &elements)?;
        let changed = changed.cloned().unwrap_or_default();
        if changed.is_empty() && request.on_change {
            self.captures.waiting.push(request.clone());
            return Ok(());
        }
        let now = self.clock.now().into();
        self.captures.audience.note(request, now);
        let background = self.config.theme.background.0;
        let drawn = fill(self.backend.renderer(), buffer, view, &elements, background)?;
        let changed = if request.on_change {
            changed
                .into_iter()
                .map(|part| view.in_buffer(part))
                .collect()
        } else {
            Vec::new()
        };
        self.announce_picture(&request.frame, changed, view.extent.turned, &drawn);
        Ok(())
    }

    /// Tells the program about its picture as soon as the GPU is done with it.
    fn announce_picture(
        &self,
        frame: &Frame,
        changed: Vec<Rectangle<i32, Physical>>,
        turned: Transform,
        drawn: &SyncPoint,
    ) {
        let time = Duration::from(self.clock.now());
        if let Some(fence) = drawn.export().filter(|_| !drawn.is_reached()) {
            let (frame, changed) = (frame.clone(), changed.clone());
            let fence = Generic::new(fence, Interest::READ, Mode::OneShot);
            let source = self.event_loop.insert_source(fence, move |_, _, _| {
                frame.finish(&changed, turned, time);
                Ok(PostAction::Remove)
            });
            match source {
                Ok(_) => return,
                Err(err) => warn!("cannot wait for the GPU in the background: {err}"),
            }
        }
        // Being interrupted only means that the picture may be a little early.
        let _ = drawn.wait();
        frame.finish(&changed, turned, time);
    }
}

/// Draws into a buffer of a client.
fn fill<E: RenderElement<GlesRenderer>>(
    renderer: &mut GlesRenderer,
    buffer: &WlBuffer,
    view: &View,
    elements: &[E],
    background: [f32; 4],
) -> Result<SyncPoint> {
    let size = view.buffer_size();
    let mut tracker = OutputDamageTracker::new(size, view.extent.scale, view.extent.turned);
    if let Ok(dmabuf) = get_dmabuf(buffer) {
        let mut dmabuf = dmabuf.clone();
        let mut target = renderer.bind(&mut dmabuf)?;
        let drawn = tracker
            .render_output(renderer, &mut target, 0, elements, background)
            .map_err(|err| anyhow!("{err}"))?;
        return Ok(drawn.sync);
    }

    let size = Size::from((size.w, size.h));
    let mut picture: GlesTexture = renderer.create_buffer(Fourcc::Abgr8888, size)?;
    let mut target = renderer.bind(&mut picture)?;
    tracker
        .render_output(renderer, &mut target, 0, elements, background)
        .map_err(|err| anyhow!("{err}"))?;
    // The same bytes as Xrgb8888, where the last one does not matter.
    let area = Rectangle::from_size(size);
    let pixels = renderer.copy_framebuffer(&target, area, Fourcc::Argb8888)?;
    drop(target);
    let pixels = renderer.map_texture(&pixels)?;
    let row = 4 * size.w as usize;
    with_buffer_contents_mut(buffer, |start, len, data| {
        let (offset, stride) = (data.offset as usize, data.stride as usize);
        let end = offset + stride * (size.h as usize - 1) + row;
        ensure!(stride >= row && end <= len, "the buffer is too small");
        for (y, pixels) in pixels.chunks_exact(row).enumerate() {
            // SAFETY: even the last row fits, and `pixels` is not client memory.
            unsafe {
                let to = start.add(offset + stride * y);
                to.copy_from_nonoverlapping(pixels.as_ptr(), row);
            }
        }
        Ok(())
    })??;
    Ok(SyncPoint::signaled())
}
