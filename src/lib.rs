#![forbid(unsafe_code)]
// SPDX-License-Identifier: GPL-3.0-or-later
//! SigmaOS-gpu-performance-monitoring: NVIDIA GPU metrics via nvidia-smi.
//!
//! Real implementation: `nvidia-smi --query-gpu=... --format=csv` for
//! inventory and metrics, bounded child wait (nvidia-smi can block on
//! driver-less systems), CSV parsing, and a `--loop` watch mode.
//!
//! Binary is `SIGMAOS_NVIDIA_SMI` or `nvidia-smi`.

use std::io;
use std::process::{Command, Stdio};
use std::time::Duration;

/// Metrics for one GPU.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuMetrics {
    /// GPU index.
    pub index: u32,
    /// Product name.
    pub name: String,
    /// Utilization percent (gpub/enc/dec fields as reported).
    pub utilization_gpu: Option<f64>,
    /// Memory used MiB.
    pub memory_used_mib: Option<f64>,
    /// Memory total MiB.
    pub memory_total_mib: Option<f64>,
    /// Temperature C.
    pub temperature_c: Option<f64>,
    /// Power draw W.
    pub power_w: Option<f64>,
    /// Fan speed %.
    pub fan_pct: Option<f64>,
}

/// Whitelisted query fields → CSV header → struct field.
const QUERY_FIELDS: &str =
    "index,name,utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw,fan.speed";

fn nvidia_smi_bin() -> String {
    std::env::var("SIGMAOS_NVIDIA_SMI")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "nvidia-smi".to_string())
}

/// Parse `nvidia-smi --query-gpu --format=csv` output.
/// Header line `index, name, utilization.gpu, ...` then one row per GPU.
/// Values may be `N/A` → `None`.
pub fn parse_csv(out: &str) -> Vec<GpuMetrics> {
    let mut lines = out.lines();
    let Some(header) = lines.next() else {
        return Vec::new();
    };
    let cols: Vec<String> = header
        .split(',')
        .map(|c| {
            // "utilization.gpu [%]" → "utilization_gpu"
            let base = c.split('[').next().unwrap_or(c);
            base.trim()
                .to_ascii_lowercase()
                .chars()
                .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
                .collect::<String>()
                .trim_matches('_')
                .to_string()
        })
        .collect();
    let idx = |name: &str| cols.iter().position(|c| c == name);
    let mut gpus = Vec::new();
    for line in lines {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let cells: Vec<&str> = line.split(',').map(|c| c.trim()).collect();
        let get = |i: Option<usize>| -> Option<String> {
            i.and_then(|i| cells.get(i)).map(|s| s.to_string())
        };
        let num = |i: Option<usize>| -> Option<f64> {
            get(i).and_then(|s| {
                let s = s
                    .trim_end_matches(" MiB")
                    .trim_end_matches(" W")
                    .trim_end_matches(" %")
                    .trim_end_matches(" W")
                    .trim();
                s.parse::<f64>().ok()
            })
        };
        gpus.push(GpuMetrics {
            index: num(idx("index")).unwrap_or(0.0) as u32,
            name: get(idx("name")).unwrap_or_default(),
            utilization_gpu: num(idx("utilization_gpu")),
            memory_used_mib: num(idx("memory_used")),
            memory_total_mib: num(idx("memory_total")),
            temperature_c: num(idx("temperature_gpu")),
            power_w: num(idx("power_draw")),
            fan_pct: num(idx("fan_speed")),
        });
    }
    gpus
}

/// Run `nvidia-smi --query-gpu=FIELDS --format=csv,noheader,nounits`.
/// `nounits` gives bare numbers (MiB/W/% stripped), simplifying parse.
pub fn query(fields: &str, timeout: Duration) -> io::Result<Vec<GpuMetrics>> {
    let mut child = Command::new(nvidia_smi_bin())
        .args([
            format!("--query-gpu={fields}"),
            "--format=csv,noheader,nounits".to_string(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait()? {
            Some(status) => {
                if !status.success() {
                    return Err(io::Error::other("nvidia-smi query failed"));
                }
                let out = child.wait_with_output()?;
                // With noheader there is no header row — parse rows directly.
                return Ok(parse_rows(&String::from_utf8_lossy(&out.stdout)));
            }
            None => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "nvidia-smi timed out (no NVIDIA driver?)",
                    ));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

/// Parse headerless CSV rows: index,name,util,mem_used,mem_total,temp,power,fan.
fn parse_rows(out: &str) -> Vec<GpuMetrics> {
    let mut gpus = Vec::new();
    for line in out.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let cells: Vec<&str> = line.split(',').map(str::trim).collect();
        if cells.len() < 8 {
            continue;
        }
        let num = |i: usize| cells.get(i).and_then(|s| s.parse::<f64>().ok());
        gpus.push(GpuMetrics {
            index: num(0).unwrap_or(0.0) as u32,
            name: cells[1].to_string(),
            utilization_gpu: num(2),
            memory_used_mib: num(3),
            memory_total_mib: num(4),
            temperature_c: num(5),
            power_w: num(6),
            fan_pct: num(7),
        });
    }
    gpus
}

/// Query the standard metric set with a sane timeout.
pub fn metrics(timeout: Duration) -> io::Result<Vec<GpuMetrics>> {
    query(QUERY_FIELDS, timeout)
}

/// `nvidia-smi -L` product list.
pub fn list_gpus(timeout: Duration) -> io::Result<Vec<String>> {
    let mut child = Command::new(nvidia_smi_bin())
        .arg("-L")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait()? {
            Some(status) => {
                if !status.success() {
                    return Err(io::Error::other("nvidia-smi -L failed"));
                }
                let out = child.wait_with_output()?;
                return Ok(String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(str::to_string)
                    .collect());
            }
            None => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "nvidia-smi -L timed out",
                    ));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_csv_with_header() {
        let out = "index, name, utilization.gpu [%], memory.used [MiB], memory.total [MiB], temperature.gpu, power.draw [W], fan.speed [%]\n\
                   0, NVIDIA GeForce RTX 4060, 45 %, 2048 MiB, 8188 MiB, 52, 35.50 W, 30 %\n\
                   1, NVIDIA A100, N/A, N/A, 40960 MiB, 41, N/A, N/A\n";
        let gpus = parse_csv(out);
        assert_eq!(gpus.len(), 2);
        assert_eq!(gpus[0].name, "NVIDIA GeForce RTX 4060");
        assert_eq!(gpus[0].utilization_gpu, Some(45.0));
        assert_eq!(gpus[0].memory_used_mib, Some(2048.0));
        assert_eq!(gpus[0].temperature_c, Some(52.0));
        assert_eq!(gpus[1].utilization_gpu, None);
        assert_eq!(gpus[1].memory_total_mib, Some(40960.0));
    }

    #[test]
    fn parse_rows_noheader() {
        let out = "0, NVIDIA GeForce RTX 4060, 45, 2048, 8188, 52, 35.5, 30\n";
        let gpus = parse_rows(out);
        assert_eq!(gpus.len(), 1);
        assert_eq!(gpus[0].utilization_gpu, Some(45.0));
        assert_eq!(gpus[0].power_w, Some(35.5));
    }

    #[test]
    fn metrics_with_stub() {
        let dir = std::env::temp_dir().join(format!("siggpu-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let stub = dir.join("nvidia-smi");
        std::fs::write(
            &stub,
            "#!/bin/sh\nif [ \"$1\" = \"-L\" ]; then echo 'GPU 0: Test GPU (UUID: x)'; else echo '0, Test GPU, 10, 100, 200, 40, 20.5, 0'; fi\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::env::set_var("SIGMAOS_NVIDIA_SMI", &stub);
        let gpus = metrics(Duration::from_secs(5)).unwrap();
        assert_eq!(gpus.len(), 1);
        assert_eq!(gpus[0].name, "Test GPU");
        assert_eq!(gpus[0].memory_total_mib, Some(200.0));
        let list = list_gpus(Duration::from_secs(5)).unwrap();
        assert_eq!(list.len(), 1);
        std::env::remove_var("SIGMAOS_NVIDIA_SMI");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
