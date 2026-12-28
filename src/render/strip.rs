//! The tabs of windows that share a slot, as a picture.
//!
//! They are a part of the window that is shown there: the sheet has them above
//! its contents, and they bend along with it.

use anyhow::{Context, Result};
use pangocairo::cairo;
use pangocairo::pango;
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::ImportMem;
use smithay::backend::renderer::gles::{GlesRenderer, GlesTexture};
use smithay::utils::{Physical, Size};
use tracing::warn;

use crate::config::{Color, Theme};

/// Space around the marked tab and beside the titles, in px.
const MARGIN: f64 = 3.0;
const PADDING: f64 = 10.0;
const RADIUS: f64 = 5.0;
/// Opacity of the titles of tabs that are not shown.
const HIDDEN: f64 = 0.6;
/// Opacity of the mark where a window would become a tab.
const LANDING: f64 = 0.3;
/// No title is that long, but clients can make them so. In characters.
const MAX_TITLE: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Shown,
    Hidden,
    /// Not shown either, but it wants to be looked at.
    Calling,
    /// The window in the hand would go here.
    Landing,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tab {
    pub title: String,
    pub look: Look,
}

/// Everything the picture depends on.
#[derive(Debug, Clone, PartialEq)]
struct Design {
    tabs: Vec<Tab>,
    size: Size<i32, Physical>,
    scale: f64,
    /// Background, marked tab, text, landing spot and a tab that calls.
    colors: [Color; 5],
    font: String,
}

#[derive(Debug, Default)]
pub struct Strip {
    design: Option<Design>,
    texture: Option<GlesTexture>,
}

impl Strip {
    pub fn texture(&self) -> Option<&GlesTexture> {
        self.texture.as_ref()
    }

    /// Brings the picture up to date and returns whether it changed.
    pub fn update(
        &mut self,
        renderer: &mut GlesRenderer,
        tabs: Vec<Tab>,
        size: Size<i32, Physical>,
        scale: f64,
        theme: &Theme,
    ) -> bool {
        let design = Design::new(tabs, size, scale, theme);
        self.redraw(renderer, design).unwrap_or_else(|err| {
            warn!("cannot draw the tabs of a window: {err:#}");
            false
        })
    }

    fn redraw(&mut self, renderer: &mut GlesRenderer, design: Design) -> Result<bool> {
        if self.design.as_ref() == Some(&design) {
            return Ok(false);
        }
        let pixels = design.paint().context("cannot draw tabs")?;
        let size = Size::from((design.size.w, design.size.h));
        // Should this fail, it is not tried again before something changes.
        self.design = Some(design);
        self.texture = Some(renderer.import_memory(&pixels, Fourcc::Argb8888, size, false)?);
        Ok(true)
    }
}

impl Design {
    fn new(tabs: Vec<Tab>, size: Size<i32, Physical>, scale: f64, theme: &Theme) -> Self {
        Self {
            tabs,
            size,
            scale,
            colors: [
                theme.background,
                theme.tab,
                theme.text,
                theme.border_focused[0],
                theme.alert,
            ],
            font: theme.font.clone(),
        }
    }

    fn paint(&self) -> Result<Vec<u8>> {
        let (width, height) = (f64::from(self.size.w), f64::from(self.size.h));
        let mut image =
            cairo::ImageSurface::create(cairo::Format::ARgb32, self.size.w, self.size.h)?;
        let cr = cairo::Context::new(&image)?;
        let [background, marked, text, landing, alert] = self.colors;
        dip(&cr, background, 1.0);
        cr.paint()?;

        let layout = pangocairo::functions::create_layout(&cr);
        let context = layout.context();
        pangocairo::functions::context_set_resolution(&context, 96.0 * self.scale);
        // Coloured fringes would show as soon as the window tilts.
        let mut options = cairo::FontOptions::new()?;
        options.set_antialias(cairo::Antialias::Gray);
        pangocairo::functions::context_set_font_options(&context, Some(&options));
        layout.set_font_description(Some(&pango::FontDescription::from_string(&self.font)));
        layout.set_single_paragraph_mode(true);
        layout.set_ellipsize(pango::EllipsizeMode::End);
        layout.set_alignment(pango::Alignment::Center);

        let share = width / self.tabs.len().max(1) as f64;
        let (margin, padding) = (MARGIN * self.scale, PADDING * self.scale);
        for (i, tab) in self.tabs.iter().enumerate() {
            let left = (share * i as f64).round();
            let right = (share * (i + 1) as f64).round();
            let mark = match tab.look {
                Look::Shown => Some((marked, 1.0)),
                Look::Landing => Some((landing, LANDING)),
                Look::Hidden | Look::Calling => None,
            };
            if let Some((color, opacity)) = mark {
                dip(&cr, color, opacity);
                let size = (right - left - 2.0 * margin, height - 2.0 * margin);
                rounded(&cr, (left + margin, margin), size, RADIUS * self.scale);
                cr.fill()?;
            }

            let room = right - left - 2.0 * padding;
            if room < 1.0 {
                continue;
            }
            // Pango panics at a NUL.
            let title = tab.title.chars().filter(|c| *c != '\0');
            let title: String = title.take(MAX_TITLE).collect();
            layout.set_text(&title);
            layout.set_width((room * f64::from(pango::SCALE)) as i32);
            let (_, line) = layout.pixel_size();
            let (color, opacity) = match tab.look {
                Look::Shown | Look::Landing => (text, 1.0),
                Look::Hidden => (text, HIDDEN),
                Look::Calling => (alert, 1.0),
            };
            dip(&cr, color, opacity);
            cr.move_to(left + padding, ((height - f64::from(line)) * 0.5).round());
            pangocairo::functions::show_layout(&cr, &layout);
        }
        drop((layout, context, cr));
        image.flush();
        Ok(image.data()?.to_vec())
    }
}

/// Selects a colour, which is premultiplied here but not in cairo.
pub fn dip(cr: &cairo::Context, color: Color, opacity: f64) {
    let [r, g, b, a] = color.0.map(f64::from);
    let k = 1.0 / a.max(1e-6);
    cr.set_source_rgba(r * k, g * k, b * k, a * opacity);
}

pub fn rounded(cr: &cairo::Context, at: (f64, f64), size: (f64, f64), radius: f64) {
    use std::f64::consts::FRAC_PI_2;
    let (x, y) = at;
    let (w, h) = (size.0.max(0.0), size.1.max(0.0));
    let r = radius.min(w * 0.5).min(h * 0.5);
    cr.new_path();
    for (i, center) in [
        (x + w - r, y + r),
        (x + w - r, y + h - r),
        (x + r, y + h - r),
        (x + r, y + r),
    ]
    .into_iter()
    .enumerate()
    {
        let start = (i as f64 - 1.0) * FRAC_PI_2;
        cr.arc(center.0, center.1, r, start, start + FRAC_PI_2);
    }
    cr.close_path();
}

/// Finds the fonts, which takes a moment, so that nobody has to wait for it when
/// the first tabs appear.
pub fn prepare(theme: &Theme) {
    let tab = Tab {
        title: "aura".into(),
        look: Look::Shown,
    };
    let design = Design::new(vec![tab], (100, 20).into(), 1.0, theme);
    std::thread::spawn(move || drop(design.paint()));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paint(titles: &[&str], look: Look, width: i32) -> Vec<u8> {
        let theme = Theme::default();
        let tab = |title: &&str| Tab {
            title: (*title).into(),
            look,
        };
        let tabs = titles.iter().map(tab).collect();
        Design::new(tabs, (width, 26).into(), 1.0, &theme)
            .paint()
            .unwrap()
    }

    #[test]
    fn tabs_can_be_drawn_whatever_clients_call_themselves() {
        let long = "x".repeat(100_000);
        let titles = ["", "a\nb\0c", "端末 🦀 שלום", &long];
        for width in [1, 7, 60, 1900] {
            let pixels = paint(&titles, Look::Shown, width);
            assert_eq!(pixels.len(), width as usize * 26 * 4);
        }
    }

    #[test]
    fn a_tab_looks_like_what_it_is() {
        let looks = [Look::Shown, Look::Hidden, Look::Landing, Look::Calling];
        let [shown, hidden, landing, calling] = looks.map(|look| paint(&["one"], look, 200));
        assert!(shown != hidden && hidden != landing && landing != shown);
        assert!(calling != hidden && calling != shown);
        let theme = Theme::default();
        let color = |c: Color| [2, 1, 0, 3].map(|i| (c.0[i] * 255.0).round() as u8);
        let at = |pixels: &[u8], x: usize, y: usize| {
            <[u8; 4]>::try_from(&pixels[(y * 200 + x) * 4..][..4]).unwrap()
        };
        assert_eq!(at(&shown, 0, 0), color(theme.background));
        assert_eq!(at(&shown, 20, 13), color(theme.tab));
        assert_eq!(at(&hidden, 20, 13), color(theme.background));
    }
}
