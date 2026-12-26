//! A plain Win32 window that holds a plugin's own interface.

use crate::vst3_host::{Frame, Vst3};
use crate::i18n::tr;
use anyhow::Result;
use std::cell::Cell;
use std::ffi::c_void;
use std::sync::{Arc, Once};
use vst3::Steinberg::{
    IPlugFrame, IPlugView, IPlugViewContentScaleSupport, IPlugViewContentScaleSupportTrait, IPlugViewTrait, ViewRect,
    kPlatformTypeHWND, kResultOk, kResultTrue,
};
use vst3::{ComPtr, ComWrapper};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

struct Inner {
    view: ComPtr<IPlugView>,
    closed: Cell<bool>,
}

pub struct PluginWindow {
    hwnd: HWND,
    inner: Box<Inner>,
    _frame: ComPtr<IPlugFrame>,
    /// Keeps the plugin alive for as long as its window exists.
    _plugin: Arc<Vst3>,
}

impl PluginWindow {
    /// `original_size` leaves the plugin at 100%. Some plugins only stretch their
    /// pictures when asked to grow, which looks blurry.
    pub fn open(plugin: Arc<Vst3>, title: &str, owner: *mut c_void, original_size: bool) -> Result<PluginWindow> {
        static REGISTER: Once = Once::new();
        let class = w!("TapeRoomPlugin");
        let view = plugin.create_view()?;
        unsafe {
            let instance = GetModuleHandleW(None)?;
            REGISTER.call_once(|| {
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(window_proc),
                    hInstance: instance.into(),
                    lpszClassName: class,
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
                    ..Default::default()
                });
            });
            let mut style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
            if view.canResize() == kResultTrue {
                style |= WS_THICKFRAME | WS_MAXIMIZEBOX;
            }
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                &HSTRING::from(title),
                style,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                640,
                480,
                Some(HWND(owner)),
                None,
                Some(instance.into()),
                None,
            )?;
            let frame = ComWrapper::new(Frame(Box::new(move |w, h| set_client_size(hwnd, w, h))))
                .to_com_ptr::<IPlugFrame>()
                .unwrap();
            view.setFrame(frame.as_ptr());
            if let Some(scale) = view.cast::<IPlugViewContentScaleSupport>() {
                let dpi = if original_size { 96 } else { GetDpiForWindow(hwnd) };
                scale.setContentScaleFactor(dpi as f32 / 96.0);
            }
            if view.attached(hwnd.0, kPlatformTypeHWND) != kResultOk {
                view.setFrame(std::ptr::null_mut());
                let _ = DestroyWindow(hwnd);
                anyhow::bail!("{}", tr("The plugin could not open its window"));
            }
            let mut size = ViewRect { left: 0, top: 0, right: 0, bottom: 0 };
            if view.getSize(&mut size) == kResultOk && size.right > size.left {
                set_client_size(hwnd, size.right - size.left, size.bottom - size.top);
            }
            let inner = Box::new(Inner { view, closed: Cell::new(false) });
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, &*inner as *const Inner as isize);
            let _ = ShowWindow(hwnd, SW_SHOW);
            Ok(PluginWindow { hwnd, inner, _frame: frame, _plugin: plugin })
        }
    }

    /// For diagnostics: dots per inch, client size, and whether the plugin
    /// says it can scale itself.
    #[cfg(debug_assertions)]
    pub fn describe(&self) -> String {
        unsafe {
            let mut r = RECT::default();
            let _ = GetClientRect(self.hwnd, &mut r);
            let scales = self.inner.view.cast::<IPlugViewContentScaleSupport>().is_some();
            format!("{} dpi, {}x{}, scales itself: {scales}", GetDpiForWindow(self.hwnd), r.right, r.bottom)
        }
    }

    pub fn closed(&self) -> bool {
        self.inner.closed.get()
    }

    pub fn focus(&self) {
        unsafe {
            let _ = SetForegroundWindow(self.hwnd);
        }
    }
}

impl Drop for PluginWindow {
    fn drop(&mut self) {
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            self.inner.view.removed();
            self.inner.view.setFrame(std::ptr::null_mut());
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn set_client_size(hwnd: HWND, w: i32, h: i32) {
    unsafe {
        let style = WINDOW_STYLE(GetWindowLongPtrW(hwnd, GWL_STYLE) as u32);
        let mut r = RECT { left: 0, top: 0, right: w, bottom: h };
        let _ = AdjustWindowRectExForDpi(&mut r, style, false, WINDOW_EX_STYLE(0), GetDpiForWindow(hwnd));
        let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
        let _ = SetWindowPos(hwnd, None, 0, 0, r.right - r.left, r.bottom - r.top, flags);
    }
}

extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let inner = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Inner).as_ref();
        match (msg, inner) {
            (WM_CLOSE, Some(inner)) => {
                // The app drops the window on its next frame.
                inner.closed.set(true);
                let _ = ShowWindow(hwnd, SW_HIDE);
                LRESULT(0)
            }
            (WM_SIZE, Some(inner)) if wp.0 as u32 != SIZE_MINIMIZED => {
                let (w, h) = ((lp.0 & 0xffff) as i32, (lp.0 >> 16 & 0xffff) as i32);
                inner.view.onSize(&mut ViewRect { left: 0, top: 0, right: w, bottom: h });
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
