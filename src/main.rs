mod capture;
mod executor;
mod geometry;
mod mcp;
mod os;
mod overlay;
mod perception;
mod safety;

use clap::{Parser, Subcommand};
use serde_json::json;
use std::time::Instant;

#[derive(Parser)]
#[command(name = "vantage-mcp", version, about = "Vantage: High-speed Windows-native hybrid GUI & OS MCP server")]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Khởi chạy MCP Server trên giao thức stdio (mặc định)
    Serve {
        /// Bật thanh trạng thái nổi Floating Status Pill (mặc định tắt; cũng hỗ trợ VANTAGE_STATUS_PILL=1)
        #[arg(long, default_value_t = false)]
        status_pill: bool,
    },
    /// Chẩn đoán đầy đủ hệ thống: DPI, đa màn hình, Capture, UIA, WinRT OCR, Clipboard
    Doctor,
    /// Kiểm tra nhanh trả về JSON cho tự động hóa
    SelfCheck,
}

#[tokio::main]
async fn main() {
    // Bắt buộc kích hoạt Per-Monitor V2 DPI trước mọi thao tác Win32
    geometry::enable_per_monitor_dpi();

    // Đẩy toàn bộ log sang stderr để không làm nhiễu kênh JSON-RPC stdout
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();

    let cli = Cli::parse();
    let env_pill = std::env::var("VANTAGE_STATUS_PILL")
        .map(|v| matches!(v.trim().to_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false);

    match cli.command.unwrap_or(Commands::Serve { status_pill: false }) {
        Commands::Serve { status_pill } => {
            if let Err(e) = mcp::run_stdio_server(status_pill || env_pill).await {
                eprintln!("Vantage MCP server dừng do lỗi: {}", e);
                std::process::exit(1);
            }
        }
        Commands::Doctor => run_doctor(),
        Commands::SelfCheck => run_self_check(),
    }
}

fn run_doctor() {
    let t0 = Instant::now();
    let topo = geometry::enumerate_topology();
    let active = os::window::get_active_window();
    let win_count = os::window::list_windows(None).len();

    let cap_t = Instant::now();
    let cap_res = topo
        .primary()
        .map(|m| capture::capture_rect(m.bounds))
        .unwrap_or_else(|| Err(capture::CaptureError::Gdi("Không có màn hình chính")));

    let (cap_ok, cap_ms, ocr_ok, ocr_lines, ocr_ms) = match cap_res {
        Ok(frame) => {
            let c_ms = cap_t.elapsed().as_millis();
            let o_t = Instant::now();
            match perception::ocr::recognize_frame(&frame) {
                Ok(lines) => (true, c_ms, true, lines.len(), o_t.elapsed().as_millis()),
                Err(_) => (true, c_ms, false, 0, o_t.elapsed().as_millis()),
            }
        }
        Err(_) => (false, cap_t.elapsed().as_millis(), false, 0, 0),
    };

    let uia_t = Instant::now();
    let uia = perception::uia::UiaWorker::spawn();
    let (uia_ok, uia_nodes, uia_ms) = match active.as_ref() {
        Some(w) => match uia.snapshot(w.hwnd, 180, 16, 900) {
            Ok((nodes, _)) => (true, nodes.len(), uia_t.elapsed().as_millis()),
            Err(_) => (false, 0, uia_t.elapsed().as_millis()),
        },
        None => (false, 0, 0),
    };

    let clip_ok = os::clipboard::read_text().is_ok();

    println!("=== VANTAGE MCP DOCTOR ===");
    println!("Version        : {}", env!("CARGO_PKG_VERSION"));
    println!("Topology Hash  : {}", topo.topology_hash);
    println!(
        "Virtual Screen : ({}, {}) {}x{}",
        topo.virtual_bounds.x,
        topo.virtual_bounds.y,
        topo.virtual_bounds.width,
        topo.virtual_bounds.height
    );
    for m in &topo.monitors {
        println!(
            "  Monitor [{}]  : {} | {}x{} @ ({},{}) | scale {:.2}x | primary={}",
            m.index,
            m.id,
            m.bounds.width,
            m.bounds.height,
            m.bounds.x,
            m.bounds.y,
            m.scale_factor,
            m.primary
        );
    }
    println!(
        "Active Window  : {}",
        active
            .map(|w| format!("{} [{}] ({})", w.title, w.process_name, w.hwnd_hex))
            .unwrap_or_else(|| "(none)".to_string())
    );
    println!("Open Windows   : {}", win_count);
    println!("GDI Capture    : {} ({} ms)", if cap_ok { "OK" } else { "FAIL" }, cap_ms);
    println!("WinRT OCR      : {} ({} lines, {} ms)", if ocr_ok { "OK" } else { "FAIL" }, ocr_lines, ocr_ms);
    println!("UIA Deep Tree  : {} ({} nodes, {} ms)", if uia_ok { "OK" } else { "FAIL" }, uia_nodes, uia_ms);
    println!("Clipboard I/O  : {}", if clip_ok { "OK" } else { "FAIL" });
    println!("Total Check    : {} ms", t0.elapsed().as_millis());
}

fn run_self_check() {
    let topo = geometry::enumerate_topology();
    let active = os::window::get_active_window();
    let cap_ok = topo
        .primary()
        .and_then(|m| capture::capture_rect(m.bounds).ok())
        .is_some();
    let uia = perception::uia::UiaWorker::spawn();
    let uia_ok = active
        .as_ref()
        .and_then(|w| uia.snapshot(w.hwnd, 60, 5, 700).ok())
        .is_some();

    let report = json!({
        "name": "vantage-mcp",
        "version": env!("CARGO_PKG_VERSION"),
        "monitors": topo.monitors.len(),
        "topology_hash": topo.topology_hash,
        "capture": cap_ok,
        "uia": uia_ok,
        "clipboard": os::clipboard::read_text().is_ok(),
        "ready": cap_ok && uia_ok
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}
