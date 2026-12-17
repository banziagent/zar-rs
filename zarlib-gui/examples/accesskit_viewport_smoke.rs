//! Run on a desktop session with `cargo run -p zarlib-gui --example accesskit_viewport_smoke -- wgpu`
//! and again with `glow`.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

struct App {
    started: Instant,
    child_shown: Arc<AtomicBool>,
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut eframe::egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx();
        let child_shown = self.child_shown.clone();
        ctx.show_viewport_deferred(
            eframe::egui::ViewportId::from_hash_of("accesskit-smoke-child"),
            eframe::egui::ViewportBuilder::default().with_title("AccessKit viewport smoke test"),
            move |child_ui, _| {
                if child_ui.input(|input| input.viewport().visible()) == Some(true) {
                    child_shown.store(true, Ordering::SeqCst);
                }
            },
        );
        if self.child_shown.load(Ordering::SeqCst)
            || self.started.elapsed() > Duration::from_secs(10)
        {
            ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Close);
        } else {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }
}

fn main() -> eframe::Result {
    let renderer = match std::env::args().nth(1).as_deref() {
        Some("glow") => eframe::Renderer::Glow,
        Some("wgpu") => eframe::Renderer::Wgpu,
        _ => panic!("expected renderer: glow or wgpu"),
    };
    let child_shown = Arc::new(AtomicBool::new(false));
    let app_child_shown = child_shown.clone();
    eframe::run_native(
        "AccessKit viewport smoke test",
        eframe::NativeOptions {
            renderer,
            ..Default::default()
        },
        Box::new(move |_| {
            Ok(Box::new(App {
                started: Instant::now(),
                child_shown: app_child_shown,
            }))
        }),
    )?;
    assert!(
        child_shown.load(Ordering::SeqCst),
        "child window was not shown"
    );
    Ok(())
}
