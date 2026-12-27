#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod applink;
mod asio;
mod audio;
#[cfg(debug_assertions)]
mod diag;
mod encode;
mod engine;
mod fonts;
mod fx;
mod harmony;
mod i18n;
mod install;
mod loudness;
mod lyrics;
mod master;
mod media;
mod model;
mod notes;
mod plugin_window;
mod presets;
mod recovery;
mod session;
mod silence;
mod spectrum;
mod stems;
mod store;
mod stretch;
mod subtitles;
mod tempo;
mod templates;
mod tuner;
mod ui;
mod update;
mod vst3_host;

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    // Without this Windows stretches plugin windows, which blurs them. It has to
    // come before the first window of any kind.
    unsafe {
        use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    // ASIO drivers and plugin windows need a single-threaded apartment.
    unsafe {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    if let [_, flag, path, ..] = args.as_slice()
        && flag == "--scan-plugin"
    {
        let result = vst3_host::list_classes(path.as_ref()).map_err(|e| format!("{e:#}"));
        println!("{}{}", vst3_host::SCAN_MARK, serde_json::to_string(&result).unwrap_or_default());
        quit_now();
    }
    #[cfg(debug_assertions)]
    if diag::run(&args) {
        quit_now();
    }
    if let Some(job) = install::job(&args) {
        return set_up(job);
    }
    let open = args.get(1).map(std::path::PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("TapeRoom")
            .with_icon(ui::window_icon())
            .with_inner_size([1360.0, 820.0])
            .with_min_inner_size([900.0, 560.0]),
        // Windows would otherwise cascade it down behind the taskbar.
        centered: true,
        ..Default::default()
    };
    ui::theme::follow_windows_text_smoothing();
    eframe::run_native("TapeRoom", options, Box::new(|cc| Ok(Box::new(ui::App::new(cc, open)))))
}

fn set_up(job: install::Job) -> eframe::Result {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
    let place = match install::Place::real() {
        Ok(p) => p,
        Err(e) => {
            unsafe { MessageBoxW(None, &windows::core::HSTRING::from(format!("{e:#}")), windows::core::w!("TapeRoom"), MB_ICONERROR) };
            return Ok(());
        }
    };
    let failed = match &job {
        install::Job::Update(open) => match install::update(&place, open.as_deref()) {
            Ok(()) => return Ok(()),
            Err(e) => Some(format!("{e:#}")),
        },
        _ => None,
    };
    ui::setup::run(job, place, failed)
}

/// Ends the process without running DLL clean-up code, where some plugins crash.
pub fn quit_now() -> ! {
    use std::io::Write;
    use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
    let _ = std::io::stdout().flush();
    unsafe {
        let _ = TerminateProcess(GetCurrentProcess(), 0);
    }
    std::process::abort()
}
