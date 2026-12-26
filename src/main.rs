// A window only, without a console next to it.
#![windows_subsystem = "windows"]

use std::sync::Arc;

use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
use egui::{IconData, ViewportBuilder};
use pc_tune_up::services::Services;
use pc_tune_up::ui::App;
use pc_tune_up::{care, network, remove, system, win};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    // The app starts itself with administrator rights for one change at a time, then exits.
    match arguments.first().map(String::as_str) {
        Some(network::SET_DNS) => std::process::exit(network::set_dns_from_arguments(&arguments[1..])),
        Some(remove::REMOVE) => std::process::exit(remove::run_from_arguments(&arguments[1..])),
        Some(care::CARE) => std::process::exit(care::run_from_arguments(&arguments[1..])),
        _ => {}
    }
    std::panic::set_hook(Box::new(|problem| {
        win::message_box(&format!("Something went wrong, so PC Tune-Up has to close.\n\n{problem}"));
        std::process::exit(1);
    }));

    // With administrator rights, it is more than what is open already.
    if !win::is_elevated() && system::show_open_window() {
        return;
    }

    // Follows Windows unless started with --light or --dark. A theme that the user chose goes first.
    let has = |name: &str| arguments.iter().any(|a| a == name);
    let dark = if has("--dark") { Some(true) } else if has("--light") { Some(false) } else { None };
    if let Err(why) = open_window(dark) {
        win::message_box(&format!("The window could not be opened.\n\n{why}"));
        std::process::exit(1);
    }
}

fn open_window(dark: Option<bool>) -> eframe::Result {
    let mut graphics = WgpuSetupCreateNew::without_display_handle();
    graphics.instance_descriptor.backends = wgpu::Backends::DX12;
    // A tune-up app has no business waking a gaming graphics card.
    graphics.power_preference = wgpu::PowerPreference::LowPower;
    let device = graphics.device_descriptor.clone();
    graphics.device_descriptor = Arc::new(move |adapter| wgpu::DeviceDescriptor { memory_hints: wgpu::MemoryHints::MemoryUsage, ..device(adapter) });

    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("PC Tune-Up")
            .with_inner_size([1100.0, 780.0])
            .with_min_inner_size([880.0, 580.0])
            .with_icon(IconData::default()), // the window gets the program's own icon below
        centered: true,
        wgpu_options: WgpuConfiguration { wgpu_setup: WgpuSetup::CreateNew(graphics), ..Default::default() },
        ..Default::default()
    };
    eframe::run_native("PC Tune-Up", options, Box::new(move |cc| {
        let mut app = App::new(&cc.egui_ctx, dark, Services::real()).ok_or("Windows has no usable fonts.")?;
        if let Ok(handle) = cc.window_handle()
            && let RawWindowHandle::Win32(window) = handle.as_raw()
        {
            app.adopt_window(window.hwnd.get());
        }
        Ok(Box::new(app))
    }))
}
