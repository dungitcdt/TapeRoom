//! The title bar of the main window, drawn by the app: menus, project name,
//! language, light or dark, and the window buttons.
//!
//! The window keeps its Windows frame. Only the space of the usual title bar is
//! taken over, so shadow, round corners, snapping and the system menu stay.

use super::timeline::child;
use super::*;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering::Relaxed};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Height of the bar, lower in the compact look.
pub fn height(theme: &Theme) -> f32 {
    if theme.compact { 24.0 } else { 30.0 }
}
const BUTTON: f32 = 44.0;

/// Where the parts are, in pixels of the window, for the questions of Windows.
static BAR: AtomicI32 = AtomicI32::new(0);
static DRAG_FROM: AtomicI32 = AtomicI32::new(0);
static DRAG_TO: AtomicI32 = AtomicI32::new(0);
static BUTTONS: AtomicI32 = AtomicI32::new(0);
static BUTTON_WIDTH: AtomicI32 = AtomicI32::new(1);
/// The window button (a hit test code) under the mouse, and the one held down.
static HOT: AtomicU32 = AtomicU32::new(0);
static HELD: AtomicU32 = AtomicU32::new(0);
/// The bar was pressed, so open menus have to close: egui does not see that press.
static PRESSED: AtomicBool = AtomicBool::new(false);
static WAKE: OnceLock<Context> = OnceLock::new();

/// Takes over the title bar of this window.
pub fn install(window: *mut std::ffi::c_void, ctx: &Context) {
    if window.is_null() {
        return;
    }
    let _ = WAKE.set(ctx.clone());
    unsafe {
        let hwnd = HWND(window);
        if SetWindowSubclass(hwnd, Some(messages), 1, 0).as_bool() {
            let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
}

fn hot(code: u32) {
    if HOT.swap(code, Relaxed) != code
        && let Some(ctx) = WAKE.get()
    {
        ctx.request_repaint();
    }
}

fn is_button(code: u32) -> bool {
    [HTMINBUTTON, HTMAXBUTTON, HTCLOSE].contains(&code)
}

unsafe fn frame_height(hwnd: HWND) -> i32 {
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
    }
}

/// Which part of the window is at this place of the screen?
unsafe fn hit(hwnd: HWND, w: WPARAM, l: LPARAM) -> u32 {
    unsafe {
        let mut p = POINT { x: l.0 as i16 as i32, y: (l.0 >> 16) as i16 as i32 };
        let _ = ScreenToClient(hwnd, &mut p);
        let mut client = Default::default();
        let _ = GetClientRect(hwnd, &mut client);
        if p.x < 0 || p.x >= client.right || p.y < 0 || p.y >= client.bottom {
            return DefSubclassProc(hwnd, WM_NCHITTEST, w, l).0 as u32;
        }
        if p.y >= BAR.load(Relaxed) {
            return HTCLIENT;
        }
        let edge = frame_height(hwnd);
        let buttons = BUTTONS.load(Relaxed);
        if !IsZoomed(hwnd).as_bool() && p.y < edge / 2 {
            return if p.x < edge { HTTOPLEFT } else if p.x >= client.right - edge { HTTOPRIGHT } else { HTTOP };
        }
        if p.x >= buttons {
            return [HTMINBUTTON, HTMAXBUTTON, HTCLOSE][((p.x - buttons) / BUTTON_WIDTH.load(Relaxed)).clamp(0, 2) as usize];
        }
        if (DRAG_FROM.load(Relaxed)..DRAG_TO.load(Relaxed)).contains(&p.x) { HTCAPTION } else { HTCLIENT }
    }
}

unsafe extern "system" fn messages(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
    unsafe {
        let code = w.0 as u32;
        match msg {
            WM_NCCALCSIZE if w.0 != 0 => {
                let sizes = l.0 as *mut NCCALCSIZE_PARAMS;
                let top = (*sizes).rgrc[0].top;
                let result = DefSubclassProc(hwnd, msg, w, l);
                // A maximized window reaches past the screen by its frame.
                (*sizes).rgrc[0].top = top + if IsZoomed(hwnd).as_bool() { frame_height(hwnd) } else { 0 };
                return result;
            }
            WM_NCHITTEST => return LRESULT(hit(hwnd, w, l) as isize),
            WM_NCMOUSEMOVE => {
                hot(if is_button(code) { code } else { 0 });
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE | TME_NONCLIENT,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut track);
            }
            WM_NCMOUSELEAVE | WM_MOUSEMOVE => {
                hot(0);
                HELD.store(0, Relaxed);
            }
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK | WM_NCRBUTTONDOWN => {
                PRESSED.store(true, Relaxed);
                if is_button(code) {
                    if msg != WM_NCRBUTTONDOWN {
                        HELD.store(code, Relaxed);
                    }
                    return LRESULT(0);
                }
            }
            WM_NCLBUTTONUP if is_button(code) => {
                if HELD.swap(0, Relaxed) == code {
                    let command = match code {
                        HTMINBUTTON => SC_MINIMIZE,
                        HTCLOSE => SC_CLOSE,
                        _ if IsZoomed(hwnd).as_bool() => SC_RESTORE,
                        _ => SC_MAXIMIZE,
                    };
                    let _ = PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(command as usize), LPARAM(0));
                }
                return LRESULT(0);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

impl App {
    pub(super) fn title_bar(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        let ctx = ui.ctx().clone();
        let height = height(&theme);
        if PRESSED.swap(false, Relaxed) {
            Popup::close_all(&ctx);
        }
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let inset = vec2(0.0, if theme.compact { 2.0 } else { 4.0 });
        let (focused, maximized) = ctx.input(|i| (i.viewport().focused != Some(false), i.viewport().maximized == Some(true)));

        // The mark of the app: two reels.
        let mark = Rect::from_center_size(rect.left_center() + vec2(19.0, 0.0), vec2(18.0, 13.0));
        let p = ui.painter().clone();
        p.rect_filled(mark, 3, *theme.accent);
        for x in [-4.0, 4.0] {
            p.circle_filled(mark.center() + vec2(x, 0.0), 2.4, *theme.toolbar);
        }

        let area = rect.with_min_x(mark.right() + 6.0);
        let mut left = child(ui, "menus", area.shrink2(inset).translate(vec2(0.0, -0.7)), area);
        // Capitals stand a little low in their line. The row of menus is as high as its place, so that the words are in the middle.
        left.spacing_mut().interact_size.y = left.available_height();
        let menus_end = if self.start { area.left() } else { self.menus(&mut left) + 6.0 };

        let buttons = rect.right() - 3.0 * BUTTON;
        let area = Rect::from_min_max(pos2(buttons - 96.0, rect.top()), pos2(buttons - 6.0, rect.bottom()));
        let mut right = child(ui, "looks", area.shrink2(inset), area);
        right.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            self.look_switch(ui, &theme);
            self.language_menu(ui, &theme);
        });

        // In the middle of the window, or of the free space when that is too narrow.
        let free = Rangef::new(menus_end + 8.0, area.left() - 8.0);
        let star = if self.session.unsaved() { "* " } else { "" };
        let ink = if focused { *theme.text } else { *theme.text_dim };
        let title = if self.start { "TapeRoom".to_string() } else { format!("{star}{}", self.project_name()) };
        let name = p.layout_no_wrap(title, FontId::proportional(12.0), ink);
        let half = name.size().x / 2.0;
        let x = if free.min + half <= free.max - half { rect.center().x.clamp(free.min + half, free.max - half) } else { free.min + half };
        let clip = Rect::from_x_y_ranges(free, rect.y_range());
        level_job(&p.with_clip_rect(clip), pos2(x - half, rect.center().y), (*name.job).clone());

        // The mouse reaches these through Windows; keyboard and screen readers through egui.
        let hot = HOT.load(Relaxed);
        for (i, (code, sign, tip)) in [
            (HTMINBUTTON, icon::MINIMIZE, tr("Minimize")),
            (HTMAXBUTTON, if maximized { icon::RESTORE } else { icon::MAXIMIZE }, if maximized { tr("Restore") } else { tr("Maximize") }),
            (HTCLOSE, icon::CLOSE_WINDOW, tr("Close")),
        ]
        .into_iter()
        .enumerate()
        {
            let area = Rect::from_min_size(pos2(buttons + i as f32 * BUTTON, rect.top()), vec2(BUTTON, height));
            let r = ui.interact(area, ui.scope_id().with(("window button", i)), Sense::click());
            r.widget_info(|| WidgetInfo::labeled(Role::Button, true, tip));
            let mut sign_ink = ink;
            if hot == code || r.hovered() {
                let close = code == HTCLOSE;
                p.rect_filled(area, 0, if close { Color32::from_rgb(0xc4, 0x2b, 0x1c) } else { *theme.control_hover });
                sign_ink = if close { Color32::WHITE } else { *theme.text };
            }
            p.text(area.center(), Align2::CENTER_CENTER, sign, theme::icons(9.0), sign_ink);
            focus_ring(&p, &r, &theme);
            if r.clicked() {
                ctx.send_viewport_cmd(match code {
                    HTMINBUTTON => ViewportCommand::Minimized(true),
                    HTMAXBUTTON => ViewportCommand::Maximized(!maximized),
                    _ => ViewportCommand::Close,
                });
            }
        }

        let px = ctx.pixels_per_point();
        for (part, at) in [(&BAR, height), (&DRAG_FROM, menus_end), (&DRAG_TO, area.left()), (&BUTTONS, buttons), (&BUTTON_WIDTH, BUTTON)] {
            part.store((at * px).round() as i32, Relaxed);
        }
    }

    /// Changes between the dark and the light theme used last.
    fn look_switch(&mut self, ui: &mut Ui, theme: &Theme) {
        let (sign, tip) = if theme.dark { (icon::SUN, tr("Light theme")) } else { (icon::MOON, tr("Dark theme")) };
        if tool_button(ui, theme, Glyph::Font(sign), None, vec2(28.0, ui.available_height()), tip).clicked() {
            let other = |t: &&Theme| t.dark != theme.dark;
            let last = self.themes.iter().filter(other).find(|t| t.name == self.session.config.other_theme);
            if let Some(t) = last.or_else(|| self.themes.iter().find(other)).cloned() {
                self.set_theme(ui.ctx(), t);
            }
        }
    }

    pub(super) fn set_theme(&mut self, ctx: &Context, theme: Theme) {
        if theme.dark != self.theme.dark {
            self.session.config.other_theme = std::mem::replace(&mut self.session.config.theme, theme.name.clone());
        }
        self.session.config.theme = theme.name.clone();
        theme.apply(ctx);
        self.theme = theme;
    }

    fn language_menu(&mut self, ui: &mut Ui, theme: &Theme) {
        let current = self.session.config.language.clone();
        let code = current.to_uppercase();
        let (rect, r) = ui.allocate_exact_size(vec2(46.0, ui.available_height()), Sense::click());
        r.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{}: {code}", tr("Language"))));
        let p = ui.painter();
        if r.hovered() {
            p.rect_filled(rect, theme.corner(), *theme.control_hover);
        }
        p.text(rect.left_center() + vec2(13.0, 0.0), Align2::CENTER_CENTER, icon::GLOBE, theme::icons(12.0), *theme.text);
        level(p, rect.left_center() + vec2(23.0, 0.0), code, theme::strong(10.5), *theme.text);
        focus_ring(p, &r, theme);
        menu(&r).show(|ui| {
            for (code, name) in crate::i18n::languages() {
                if ui.radio(code == current, name).clicked() {
                    self.set_language(ui.ctx(), code);
                    ui.close();
                }
            }
        });
        r.on_hover_text(tr("Language"));
    }

    pub(super) fn set_language(&mut self, ctx: &Context, code: String) {
        crate::i18n::set_language(&code);
        self.session.config.language = code;
        self.install_font(ctx);
    }
}
