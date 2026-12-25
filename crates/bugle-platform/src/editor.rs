//! Markup editor window (`shim/editor.m`): a toolbar above a canvas showing
//! an image scaled to fit.
//!
//! The window is a view and nothing more. It reports input as
//! [`EditorEvent`]s in image pixel coordinates and draws what it is given:
//! the image ([`editor_set_image`]), an overlay of simple primitives on top
//! ([`editor_set_overlay`]), the toolbar state ([`editor_set_state`]) and
//! the toolbar's menus ([`editor_set_menu`]). What a click means is the
//! caller's business. The one thing the window decides for itself is the
//! zoom (fit, actual size, pinch, ⌘+/⌘−), which it reports as
//! [`EditorEvent::Scale`].
//!
//! The image shown may be larger than the one being edited (a canvas
//! around it) or a part of it (a crop): [`editor_set_image`] says where the
//! edited image's pixel (0, 0) lies in it, and every coordinate in and out
//! of the window stays in the edited image's pixels.
//!
//! Several editors can be open at once: [`editor_open`] returns an
//! [`EditorId`] that every other call takes. A call for an editor that has
//! closed does nothing.
//!
//! Every function here is main-thread only and needs a running AppKit loop.

use super::cstr;
use anyhow::{bail, Result};
use bugle_core::{Point, Rect};
use image::RgbaImage;
use std::cell::RefCell;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_void};

type RawCallback = unsafe extern "C" fn(ctx: *mut c_void, kind: i32, x: f64, y: f64, arg: i32, text: *const c_char);
type RawFree = unsafe extern "C" fn(ctx: *mut c_void);

extern "C" {
    fn bugle_editor_open(
        title: *const c_char,
        img_w: u32,
        img_h: u32,
        tool_labels: *const *const c_char,
        tool_symbols: *const *const c_char,
        n_tools: i32,
        colors: *const u32,
        n_colors: i32,
        width_labels: *const *const c_char,
        n_widths: i32,
        n_menus: i32,
        cb: RawCallback,
        ctx: *mut c_void,
        free_ctx: RawFree,
    ) -> i32;
    fn bugle_editor_set_image(id: i32, rgba: *const u8, w: u32, h: u32, origin_x: f64, origin_y: f64);
    fn bugle_editor_set_menu(id: i32, index: i32, title: *const c_char, tip: *const c_char, items: *const c_char, enabled: i32);
    fn bugle_editor_zoom(id: i32, mode: i32);
    fn bugle_editor_set_overlay(id: i32, values: *const f64, n: usize);
    fn bugle_editor_set_state(id: i32, tool: i32, color: i32, width: i32, can_undo: i32, can_redo: i32, dirty: i32);
    fn bugle_editor_begin_text(id: i32, x: f64, y: f64, font_px: f64, initial: *const c_char, rgba: u32);
    fn bugle_editor_set_busy(id: i32, busy: i32);
    fn bugle_editor_close(id: i32);
    fn bugle_editor_is_open(id: i32) -> i32;
    fn bugle_editor_count() -> i32;
    fn bugle_editor_focus(id: i32);
    fn bugle_editor_inject(id: i32, kind: i32, x: f64, y: f64, arg: i32, text: *const c_char);
}

/// Names one editor window. Ids are never reused within a process, so a
/// stale id only ever reaches nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EditorId(i32);

impl EditorId {
    /// No window: calls with it do nothing.
    pub const NONE: Self = Self(0);
}

/// A toolbar or keyboard command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorCommand {
    Undo,
    Redo,
    Delete,
    Save,
    Copy,
    Escape,
}

/// Input from the editor window. Points are image pixels (top-left origin)
/// and may lie outside the image.
#[derive(Debug, Clone, PartialEq)]
pub enum EditorEvent {
    MouseDown { at: Point, shift: bool, clicks: u32 },
    MouseDrag { at: Point, shift: bool },
    MouseUp { at: Point, shift: bool },
    /// A tool button, by index into the `tools` given to [`editor_open`].
    Tool(usize),
    /// A colour swatch, by index.
    Color(usize),
    /// A stroke size, by index.
    Width(usize),
    Command(EditorCommand),
    /// The label started with [`editor_begin_text`] was finished; empty when
    /// the user cancelled.
    Text(String),
    /// An unmodified printable key, lower-cased.
    Key(char),
    /// The zoom changed: this many image pixels per screen point.
    Scale(f64),
    /// An item of one of the toolbar menus set with [`editor_set_menu`].
    Menu { menu: usize, item: usize },
}

impl EditorEvent {
    fn from_raw(kind: i32, x: f64, y: f64, arg: i32, text: Option<String>) -> Option<Self> {
        let at = Point { x, y };
        let shift = arg & 1 == 1;
        let index = usize::try_from(arg).ok();
        Some(match kind {
            0 => Self::MouseDown { at, shift, clicks: ((arg >> 8) & 0xFF).max(1) as u32 },
            1 => Self::MouseDrag { at, shift },
            2 => Self::MouseUp { at, shift },
            3 => Self::Tool(index?),
            4 => Self::Color(index?),
            5 => Self::Width(index?),
            6 => Self::Command(match arg {
                0 => EditorCommand::Undo,
                1 => EditorCommand::Redo,
                2 => EditorCommand::Delete,
                3 => EditorCommand::Save,
                4 => EditorCommand::Copy,
                5 => EditorCommand::Escape,
                _ => return None,
            }),
            7 => Self::Text(text.unwrap_or_default()),
            8 => Self::Key(char::from_u32(u32::try_from(arg).ok()?)?),
            9 if x.is_finite() && x > 0.0 => Self::Scale(x),
            10 if arg >= 0 => Self::Menu { menu: (arg >> 16) as usize, item: (arg & 0xFFFF) as usize },
            _ => return None,
        })
    }

    fn to_raw(&self) -> (i32, f64, f64, i32, Option<&str>) {
        match self {
            Self::MouseDown { at, shift, clicks } => (0, at.x, at.y, *shift as i32 | ((*clicks as i32) << 8), None),
            Self::MouseDrag { at, shift } => (1, at.x, at.y, *shift as i32, None),
            Self::MouseUp { at, shift } => (2, at.x, at.y, *shift as i32, None),
            Self::Tool(i) => (3, 0.0, 0.0, *i as i32, None),
            Self::Color(i) => (4, 0.0, 0.0, *i as i32, None),
            Self::Width(i) => (5, 0.0, 0.0, *i as i32, None),
            Self::Command(c) => (6, 0.0, 0.0, *c as i32, None),
            Self::Text(t) => (7, 0.0, 0.0, 0, Some(t)),
            Self::Key(c) => (8, 0.0, 0.0, *c as i32, None),
            Self::Scale(s) => (9, *s, 0.0, 0, None),
            Self::Menu { menu, item } => (10, 0.0, 0.0, ((*menu as i32 & 0x7FFF) << 16) | (*item as i32 & 0xFFFF), None),
        }
    }
}

/// Something drawn above the image, in image pixels. Used for the shape
/// being dragged out and for selection marks; finished shapes are part of
/// the image itself.
#[derive(Debug, Clone, PartialEq)]
pub enum EditorPrim {
    /// A stroked path through the points (two points: a straight line).
    Polyline { points: Vec<Point>, color: [u8; 4], width: f64 },
    /// A line with a head at `to`, and at `from` too when `double`.
    Arrow { from: Point, to: Point, color: [u8; 4], width: f64, double: bool },
    Rect { rect: Rect, color: [u8; 4], width: f64 },
    Ellipse { rect: Rect, color: [u8; 4], width: f64 },
    Fill { rect: Rect, color: [u8; 4] },
    /// Dashed selection outline around `rect`, a fixed size on screen.
    Selection { rect: Rect },
    /// Round drag handle, a fixed size on screen.
    Handle { at: Point },
}

impl EditorPrim {
    /// Append the wire form: `kind, r, g, b, a, width, point_count`, then
    /// the points (rect-like kinds: origin, then size).
    fn encode(&self, out: &mut Vec<f64>) {
        let mut head = |kind: f64, c: [u8; 4], width: f64, n: usize| {
            out.push(kind);
            out.extend(c.iter().map(|v| *v as f64 / 255.0));
            out.push(width);
            out.push(n as f64);
        };
        const NONE: [u8; 4] = [0; 4];
        match self {
            Self::Polyline { points, color, width } => {
                head(0.0, *color, *width, points.len());
                out.extend(points.iter().flat_map(|p| [p.x, p.y]));
            }
            Self::Arrow { from, to, color, width, double } => {
                head(if *double { 7.0 } else { 1.0 }, *color, *width, 2);
                out.extend([from.x, from.y, to.x, to.y]);
            }
            Self::Rect { rect, color, width } => {
                head(2.0, *color, *width, 2);
                out.extend([rect.x, rect.y, rect.w, rect.h]);
            }
            Self::Ellipse { rect, color, width } => {
                head(3.0, *color, *width, 2);
                out.extend([rect.x, rect.y, rect.w, rect.h]);
            }
            Self::Fill { rect, color } => {
                head(4.0, *color, 0.0, 2);
                out.extend([rect.x, rect.y, rect.w, rect.h]);
            }
            Self::Selection { rect } => {
                head(5.0, NONE, 0.0, 2);
                out.extend([rect.x, rect.y, rect.w, rect.h]);
            }
            Self::Handle { at } => {
                head(6.0, NONE, 0.0, 1);
                out.extend([at.x, at.y]);
            }
        }
    }
}

/// A toolbar pull-down menu, replaced as a whole by [`editor_set_menu`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EditorMenu {
    /// What the button shows (usually the current choice).
    pub title: String,
    pub tip: String,
    pub items: Vec<EditorMenuItem>,
    /// A disabled menu shows its title greyed out and does not open.
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EditorMenuItem {
    /// A choice, with a check mark when `checked`.
    Choice { title: String, checked: bool },
    /// A greyed-out heading above a group of choices, or a note below them.
    Heading(String),
    Separator,
}

impl EditorMenuItem {
    pub fn choice(title: impl Into<String>, checked: bool) -> Self {
        Self::Choice { title: title.into(), checked }
    }
}

impl EditorMenu {
    /// The wire form of the items: one line per item, a flag character
    /// (`x` checked, `o` unchecked, `h` heading, `-` separator) followed by
    /// the title. Item indices in [`EditorEvent::Menu`] count every line.
    fn encode_items(&self) -> String {
        let clean = |t: &str| t.replace(['\n', '\r', '\0'], " ");
        let lines: Vec<String> = self
            .items
            .iter()
            .map(|i| match i {
                EditorMenuItem::Choice { title, checked } => format!("{}{}", if *checked { 'x' } else { 'o' }, clean(title)),
                EditorMenuItem::Heading(t) => format!("h{}", clean(t)),
                EditorMenuItem::Separator => "-".into(),
            })
            .collect();
        lines.join("\n")
    }
}

/// A zoom step for [`editor_zoom`]; the window also takes these from the
/// keyboard (⌘+, ⌘−, ⌘1, ⌘0), its zoom menu and trackpad pinches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorZoom {
    In = 0,
    Out = 1,
    /// One image pixel per screen pixel.
    Actual = 2,
    /// The whole image in the window (the default).
    Fit = 3,
}

/// A tool button: its tooltip and SF Symbol name.
#[derive(Debug, Clone, Copy)]
pub struct EditorTool {
    pub label: &'static str,
    pub symbol: &'static str,
}

/// What [`editor_set_state`] shows in the toolbar and title bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EditorState {
    pub tool: usize,
    pub color: usize,
    pub width: usize,
    pub can_undo: bool,
    pub can_redo: bool,
    /// Unsaved changes: closing the window asks first.
    pub dirty: bool,
}

type Handler = RefCell<Box<dyn FnMut(EditorEvent)>>;

unsafe extern "C" fn call(ctx: *mut c_void, kind: i32, x: f64, y: f64, arg: i32, text: *const c_char) {
    // SAFETY: ctx is the Box<Handler> leaked in `editor_open`; the shim frees
    // it through `free` only after the window is gone, on a later turn.
    let handler = unsafe { &*(ctx as *const Handler) };
    let text = (!text.is_null()).then(|| unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned());
    let Some(event) = EditorEvent::from_raw(kind, x, y, arg, text) else { return };
    // The window never reports while a report is being handled; if it ever
    // did, dropping the event is better than re-entering the handler.
    match handler.try_borrow_mut() {
        Ok(mut h) => h(event),
        Err(_) => tracing::warn!("editor: dropped re-entrant event {event:?}"),
    };
}

unsafe extern "C" fn free(ctx: *mut c_void) {
    drop(unsafe { Box::from_raw(ctx as *mut Handler) });
}

/// Open the editor window for an image of `size` pixels and bring it to the
/// front. `colors` are RGBA swatches, `widths` the labels of the stroke
/// sizes, `menus` the number of toolbar menus (filled in with
/// [`editor_set_menu`]). `handler` runs on the main thread for every event
/// and is dropped
/// when the window closes, however it closes. Other open editors stay open;
/// the new window opens offset from the newest of them.
pub fn editor_open(
    title: &str,
    size: (u32, u32),
    tools: &[EditorTool],
    colors: &[[u8; 4]],
    widths: &[&str],
    menus: usize,
    handler: impl FnMut(EditorEvent) + 'static,
) -> Result<EditorId> {
    let title = cstr(title)?;
    let strings = |v: Vec<&str>| v.into_iter().map(cstr).collect::<Result<Vec<CString>>>();
    let labels = strings(tools.iter().map(|t| t.label).collect())?;
    let symbols = strings(tools.iter().map(|t| t.symbol).collect())?;
    let width_labels = strings(widths.to_vec())?;
    let ptrs = |v: &[CString]| v.iter().map(|c| c.as_ptr()).collect::<Vec<*const c_char>>();
    let (label_ptrs, symbol_ptrs, width_ptrs) = (ptrs(&labels), ptrs(&symbols), ptrs(&width_labels));
    let packed: Vec<u32> = colors.iter().map(|c| u32::from_be_bytes(*c)).collect();
    let boxed: Box<Handler> = Box::new(RefCell::new(Box::new(handler)));
    let ctx = Box::into_raw(boxed) as *mut c_void;
    let id = unsafe {
        bugle_editor_open(
            title.as_ptr(),
            size.0,
            size.1,
            label_ptrs.as_ptr(),
            symbol_ptrs.as_ptr(),
            label_ptrs.len() as i32,
            packed.as_ptr(),
            packed.len() as i32,
            width_ptrs.as_ptr(),
            width_ptrs.len() as i32,
            menus.min(8) as i32,
            call,
            ctx,
            free,
        )
    };
    if id <= 0 {
        // The shim did not take the context.
        drop(unsafe { Box::from_raw(ctx as *mut Handler) });
        bail!("could not open the editor window");
    }
    Ok(EditorId(id))
}

/// Show `img` on the canvas, with pixel (0, 0) of the edited image at
/// `origin` in it (zero when `img` is the edited image itself). Pointer
/// input, the overlay and the text field stay in edited-image pixels.
pub fn editor_set_image(id: EditorId, img: &RgbaImage, origin: Point) {
    let (x, y) = if origin.x.is_finite() && origin.y.is_finite() { (origin.x, origin.y) } else { (0.0, 0.0) };
    unsafe { bugle_editor_set_image(id.0, img.as_raw().as_ptr(), img.width(), img.height(), x, y) }
}

/// Replace toolbar menu `index` (of the `menus` given to [`editor_open`]).
pub fn editor_set_menu(id: EditorId, index: usize, menu: &EditorMenu) {
    let c = |s: &str| CString::new(s.replace('\0', "")).unwrap_or_default();
    let (title, tip, items) = (c(&menu.title), c(&menu.tip), c(&menu.encode_items()));
    let index = i32::try_from(index).unwrap_or(-1);
    unsafe { bugle_editor_set_menu(id.0, index, title.as_ptr(), tip.as_ptr(), items.as_ptr(), menu.enabled as i32) }
}

/// Change the zoom as the keyboard shortcuts do.
pub fn editor_zoom(id: EditorId, zoom: EditorZoom) {
    unsafe { bugle_editor_zoom(id.0, zoom as i32) }
}

/// Replace what is drawn above the image; an empty slice clears it.
pub fn editor_set_overlay(id: EditorId, prims: &[EditorPrim]) {
    let mut values = Vec::new();
    for p in prims {
        p.encode(&mut values);
    }
    unsafe { bugle_editor_set_overlay(id.0, values.as_ptr(), values.len()) }
}

pub fn editor_set_state(id: EditorId, s: EditorState) {
    let i = |v: usize| i32::try_from(v).unwrap_or(-1);
    unsafe { bugle_editor_set_state(id.0, i(s.tool), i(s.color), i(s.width), s.can_undo as i32, s.can_redo as i32, s.dirty as i32) }
}

/// Put a text field on the canvas at `at` for a label `font_px` image pixels
/// tall, pre-filled with `initial`. The handler gets one
/// [`EditorEvent::Text`] when the user is done. May be called from inside
/// the handler.
pub fn editor_begin_text(id: EditorId, at: Point, font_px: f64, initial: &str, color: [u8; 4]) {
    let initial = CString::new(initial.replace('\0', "")).unwrap_or_default();
    unsafe { bugle_editor_begin_text(id.0, at.x, at.y, font_px, initial.as_ptr(), u32::from_be_bytes(color)) }
}

/// While busy (a save is running) the window refuses to close; the caller
/// is expected to ignore input meanwhile.
pub fn editor_set_busy(id: EditorId, busy: bool) {
    unsafe { bugle_editor_set_busy(id.0, busy as i32) }
}

/// Close the editor without asking about unsaved changes. May be called
/// from inside the handler, which is dropped on a later main-loop turn.
pub fn editor_close(id: EditorId) {
    unsafe { bugle_editor_close(id.0) }
}

/// Whether editor `id` is still open.
pub fn editor_is_open(id: EditorId) -> bool {
    unsafe { bugle_editor_is_open(id.0) == 1 }
}

/// How many editor windows are open.
pub fn editor_count() -> usize {
    usize::try_from(unsafe { bugle_editor_count() }).unwrap_or(0)
}

/// Bring editor `id` to the front.
pub fn editor_focus(id: EditorId) {
    unsafe { bugle_editor_focus(id.0) }
}

/// Deliver `event` to the handler as if the window had reported it. For
/// smoke tests, which cannot click. Not from inside the handler.
pub fn editor_inject(id: EditorId, event: &EditorEvent) {
    let (kind, x, y, arg, text) = event.to_raw();
    let text = text.map(|t| CString::new(t.replace('\0', "")).unwrap_or_default());
    unsafe { bugle_editor_inject(id.0, kind, x, y, arg, text.as_ref().map_or(std::ptr::null(), |t| t.as_ptr())) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_round_trip() {
        let at = Point { x: 12.5, y: -3.0 };
        let all = [
            EditorEvent::MouseDown { at, shift: true, clicks: 2 },
            EditorEvent::MouseDown { at, shift: false, clicks: 1 },
            EditorEvent::MouseDrag { at, shift: true },
            EditorEvent::MouseUp { at, shift: false },
            EditorEvent::Tool(10),
            EditorEvent::Color(0),
            EditorEvent::Width(2),
            EditorEvent::Command(EditorCommand::Undo),
            EditorEvent::Command(EditorCommand::Escape),
            EditorEvent::Text("héllo".into()),
            EditorEvent::Key('v'),
            EditorEvent::Scale(2.0),
            EditorEvent::Menu { menu: 0, item: 3 },
            EditorEvent::Menu { menu: 1, item: 17 },
        ];
        for e in all {
            let (kind, x, y, arg, text) = e.to_raw();
            assert_eq!(EditorEvent::from_raw(kind, x, y, arg, text.map(str::to_string)), Some(e.clone()), "{e:?}");
        }
    }

    #[test]
    fn bad_events_are_dropped() {
        assert_eq!(EditorEvent::from_raw(3, 0.0, 0.0, -1, None), None);
        assert_eq!(EditorEvent::from_raw(6, 0.0, 0.0, 9, None), None);
        assert_eq!(EditorEvent::from_raw(9, 0.0, 0.0, 0, None), None);
        assert_eq!(EditorEvent::from_raw(9, f64::NAN, 0.0, 0, None), None);
        assert_eq!(EditorEvent::from_raw(42, 0.0, 0.0, 0, None), None);
        assert_eq!(EditorEvent::from_raw(10, 0.0, 0.0, -1, None), None);
        assert_eq!(EditorEvent::from_raw(7, 0.0, 0.0, 0, None), Some(EditorEvent::Text(String::new())));
    }

    #[test]
    fn prims_encode_with_point_counts() {
        let mut v = Vec::new();
        EditorPrim::Polyline {
            points: vec![Point { x: 1.0, y: 2.0 }, Point { x: 3.0, y: 4.0 }, Point { x: 5.0, y: 6.0 }],
            color: [255, 0, 0, 255],
            width: 4.0,
        }
        .encode(&mut v);
        assert_eq!(v, vec![0.0, 1.0, 0.0, 0.0, 1.0, 4.0, 3.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        v.clear();
        EditorPrim::Selection { rect: Rect::new(1.0, 2.0, 3.0, 4.0) }.encode(&mut v);
        assert_eq!(v, vec![5.0, 0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 1.0, 2.0, 3.0, 4.0]);
        v.clear();
        EditorPrim::Handle { at: Point { x: 7.0, y: 8.0 } }.encode(&mut v);
        assert_eq!(v, vec![6.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 7.0, 8.0]);
        v.clear();
        let (from, to) = (Point { x: 1.0, y: 2.0 }, Point { x: 3.0, y: 4.0 });
        EditorPrim::Arrow { from, to, color: [0; 4], width: 2.0, double: true }.encode(&mut v);
        assert_eq!(v[0], 7.0);
        v.clear();
        EditorPrim::Arrow { from, to, color: [0; 4], width: 2.0, double: false }.encode(&mut v);
        assert_eq!(v[0], 1.0);
    }

    #[test]
    fn menus_encode_one_line_per_item() {
        let m = EditorMenu {
            title: "Style".into(),
            tip: String::new(),
            items: vec![
                EditorMenuItem::Heading("Padding".into()),
                EditorMenuItem::choice("None", false),
                EditorMenuItem::choice("Small\nstep", true),
                EditorMenuItem::Separator,
            ],
            enabled: true,
        };
        assert_eq!(m.encode_items(), "hPadding\noNone\nxSmall step\n-");
    }
}
