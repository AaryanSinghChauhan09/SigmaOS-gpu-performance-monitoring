#![forbid(unsafe_code)]
//! SigmaOS-gpu-performance-monitoring — nvidia-smi metrics CLI.
//!
//! Commands:
//!   list              — GPU product list (nvidia-smi -L)
//!   metrics           — one-shot metrics table
//!   watch [secs]      — poll metrics every N seconds (default 2)

use std::process::ExitCode;
use std::time::Duration;

use gpu_performance_monitoring::{list_gpus, metrics, GpuMetrics};

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("sigmaos-gpu-monitor: {msg}");
    ExitCode::FAILURE
}

const USAGE: &str = "usage: sigmaos-gpu-monitor <command>\n\
         \n\
         commands:\n\
         \x20 list\n\
         \x20 metrics\n\
         \x20 watch [interval-seconds]";

fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2);
}

fn help() -> ! {
    println!("{USAGE}");
    std::process::exit(0);
}

fn fmt_opt(v: Option<f64>, unit: &str) -> String {
    v.map(|x| format!("{x:.0}{unit}"))
        .unwrap_or_else(|| "N/A".into())
}

fn print_metrics(gpus: &[GpuMetrics]) {
    println!(
        "{:<3} {:<28} {:>6} {:>12} {:>12} {:>6} {:>8} {:>6}",
        "idx", "name", "gpu%", "mem used", "mem total", "temp", "power", "fan"
    );
    for g in gpus {
        println!(
            "{:<3} {:<28} {:>6} {:>12} {:>12} {:>6} {:>8} {:>6}",
            g.index,
            g.name,
            fmt_opt(g.utilization_gpu, "%"),
            fmt_opt(g.memory_used_mib, "MiB"),
            fmt_opt(g.memory_total_mib, "MiB"),
            fmt_opt(g.temperature_c, "C"),
            fmt_opt(g.power_w, "W"),
            fmt_opt(g.fan_pct, "%"),
        );
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        help();
    }
    let Some((cmd, rest)) = args.split_first() else {
        usage();
    };
    let timeout = Duration::from_secs(10);
    match cmd.as_str() {
        "list" => match list_gpus(timeout) {
            Ok(g) => {
                for l in &g {
                    println!("{l}");
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(e),
        },
        "metrics" => match metrics(timeout) {
            Ok(g) => {
                if g.is_empty() {
                    println!("no GPUs reported");
                } else {
                    print_metrics(&g);
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(e),
        },
        "watch" => {
            let secs: u64 = rest.first().and_then(|s| s.parse().ok()).unwrap_or(2);
            loop {
                match metrics(timeout) {
                    Ok(g) => {
                        print!("\x1b[2J\x1b[H"); // clear screen
                        println!("sigmaos-gpu-monitor watch ({}s interval)", secs);
                        print_metrics(&g);
                    }
                    Err(e) => eprintln!("metrics failed: {e}"),
                }
                std::thread::sleep(Duration::from_secs(secs.max(1)));
            }
        }
        _ => usage(),
    }
}
