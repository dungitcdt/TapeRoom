//! Developer checks against real hardware and plugins. Debug builds only.

use crate::*;

pub fn run(args: &[String]) -> bool {
    match args.get(1).map(String::as_str) {
        Some("--audio-test") => audio_test(args.get(2)),
        Some("--plugin-test") => plugin_test(&args[2], &args[3], args.get(4).and_then(|s| s.parse().ok()).unwrap_or(3)),
        Some("--link-test") => link_test(&args[2..]),
        _ => return false,
    }
    true
}

/// Diagnostic: opens a device (ASIO driver name, or WASAPI) and reports what it does.
fn audio_test(name: Option<&String>) {
    use windows::Win32::System::Com::*;
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    println!("ASIO: {:?}", asio::drivers().iter().map(|d| &d.name).collect::<Vec<_>>());
    println!("WASAPI: {:?}", audio::wasapi_devices());
    let mut cfg = audio::AudioConfig::default();
    if let Some(n) = name { cfg.backend = audio::Backend::Asio; cfg.asio_driver = n.clone(); }
    let shared = std::sync::Arc::new(engine::Shared::default());
    match audio::AudioIo::open(&cfg, std::ptr::null_mut(), shared.clone()) {
        Err(e) => println!("FAILED: {e:#}"),
        Ok(io) => {
            io.engine.cmd.send(engine::Cmd::Play { count_in: 0 }).unwrap();
            std::thread::sleep(std::time::Duration::from_secs(2));
            println!("rate {} buffer {} latency {:?} inputs {:?} outputs {:?} rates {:?} warning {:?}", io.rate, io.buffer, io.latency(), io.input_names, io.output_names, io.rates, io.warning);
            println!("samples in 2 s: {}", shared.pos.load(std::sync::atomic::Ordering::Relaxed));
        }
    }
}

/// Diagnostic: loads every effect whose name contains `filter` and runs audio through it.
fn plugin_test(file: &str, filter: &str, secs: u64) {
    use engine::Fx;
    use windows::Win32::System::Com::*;
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    for path in vst3_host::find_plugins().into_iter().filter(|p| p.to_string_lossy().contains(file)) {
        let t = std::time::Instant::now();
        let list = vst3_host::scan(&path);
        println!("{} : {:?} in {:?}", path.display(), list.as_ref().map(Vec::len), t.elapsed());
        for p in list.unwrap_or_default().iter().filter(|p| p.name.contains(filter)) {
            println!("  loading {} [{}] {}", p.name, p.category, p.vendor);
            match vst3_host::Vst3::load(&p.path, &p.cid, 48000.0) {
                Err(e) => println!("    FAILED {e:#}"),
                Ok(v) => {
                    let v = std::sync::Arc::new(v);
                    let mut peak = 0f32;
                    for b in 0..200 {
                        let mut l: Vec<f32> = (0..512).map(|i| ((b * 512 + i) as f32 * 220.0 * 6.2831853 / 48000.0).sin() * 0.3).collect();
                        let mut r = l.clone();
                        v.process(&mut l, &mut r, &engine::FxContext { playing: true, recording: false, pos: b as i64 * 512, rate: 48000.0, bpm: 120.0, beats_per_bar: 4 });
                        if b > 50 { peak = l.iter().chain(&r).fold(peak, |m, s| m.max(s.abs())); }
                    }
                    let s = v.state();
                    v.set_state(&s.0, &s.1);
                    println!("    ok latency {} peak {peak} state {}+{} bytes view {:?}", v.latency(), s.0.len() / 2, s.1.len() / 2, v.create_view().map(|_| ()).map_err(|e| e.to_string()));
                    let t = std::time::Instant::now();
                    match plugin_window::PluginWindow::open(v.clone(), &p.name, std::ptr::null_mut(), false) {
                        Err(e) => println!("    window FAILED {e:#}"),
                        Ok(w) => {
                            while t.elapsed().as_secs() < secs {
                                pump_messages();
                                std::thread::sleep(std::time::Duration::from_millis(5));
                            }
                            println!("    window stayed open: {}, {}", !w.closed(), w.describe());
                            drop(w);
                            println!("    window closed");
                        }
                    }
                    drop(v);
                    pump_messages();
                    println!("    plugin removed");
                }
            }
        }
    }
}

/// Without arguments lists programs. `tone` plays a faint tone for 6 seconds on
/// the output whose name contains the second argument. With a program name,
/// links to it and reports the level received.
fn link_test(args: &[String]) {
    use cpal::traits::*;
    let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
    match args {
        [] => println!("{:#?}", applink::apps()),
        [t, device] if t == "tone" => {
            let out = cpal::default_host().output_devices().unwrap().find(|d| d.to_string().contains(device.as_str())).unwrap();
            let c = out.default_output_config().unwrap().config();
            let (ch, rate, mut n) = (c.channels as usize, c.sample_rate as f32, 0f32);
            let s = out
                .build_output_stream(
                    c,
                    move |d: &mut [f32], _: &cpal::OutputCallbackInfo| {
                        for f in d.chunks_mut(ch) {
                            n += 1.0;
                            f.fill((n * 440.0 * std::f32::consts::TAU / rate).sin() * 0.01);
                        }
                    },
                    |e| eprintln!("{e}"),
                    None,
                )
                .unwrap();
            s.play().unwrap();
            std::thread::sleep(std::time::Duration::from_secs(6));
        }
        [exe, ..] => {
            let (link, input) = applink::AppLink::new(exe, 48000);
            let (mut p, h) = engine::Processor::new(48000.0, Default::default());
            let mut t = engine::GTrack { clips: vec![], input: model::Input::App, monitor: true, gain: 1.0, pan: 0.0, fx: vec![], out: engine::Out::Master, sends: vec![], state: engine::StripState::new() };
            t.gain = 1.0;
            let g = engine::Graph { tracks: vec![t], buses: vec![], dry: engine::StripState::new(), master_fx: vec![], master_gain: 1.0, master: engine::StripState::new(), metronome: false, bpm: 120.0, beats_per_bar: 4, loop_range: None };
            h.cmd.send(engine::Cmd::Graph(Box::new(g))).unwrap();
            h.cmd.send(engine::Cmd::Link(Some(input))).unwrap();
            let (mut l, mut r) = (vec![0.0; 480], vec![0.0; 480]);
            let mut next = std::time::Instant::now();
            for second in 0..4 {
                let (mut peak, mut gaps) = (0f32, 0);
                for _ in 0..100 {
                    next += std::time::Duration::from_millis(10);
                    std::thread::sleep(next.saturating_duration_since(std::time::Instant::now()));
                    p.process(&[], 480, &mut l, &mut r);
                    let m = l.iter().fold(0f32, |m, s| m.max(s.abs()));
                    peak = peak.max(m);
                    gaps += (m == 0.0) as i32;
                }
                println!("second {second}: {:?} peak {peak:.4} silent blocks {gaps}/100 {}", link.state(), link.error());
            }
        }
    }
}

fn pump_messages() {
    use windows::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        let mut m = MSG::default();
        while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}
