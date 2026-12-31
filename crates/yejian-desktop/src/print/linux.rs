//! Linux CUPS printing backend via `lpstat`, `lp`, and `lpr` stdin piping.
//! Never writes temporary PDF files to disk.

use std::io::Write;
use std::process::{Command, Stdio};

use super::{NativePrintOutcome, sanitize_job_title};

/// List available CUPS printer queues and the system default destination (if any).
pub fn list_cups_printers() -> (Vec<String>, Option<String>) {
    let mut printers = Vec::new();
    if let Ok(out) = Command::new("lpstat").arg("-e").output()
        && out.status.success()
    {
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let name = line.trim();
            if !name.is_empty() && !printers.iter().any(|p| p == name) {
                printers.push(name.to_string());
            }
        }
    }

    let default_printer = Command::new("lpstat")
        .arg("-d")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| {
            let text = String::from_utf8_lossy(&o.stdout);
            text.split(':').nth(1).map(|s| s.trim().to_string())
        })
        .filter(|s| !s.is_empty());

    (printers, default_printer)
}

/// Pipe `pdf_bytes` to CUPS (`lp`, falling back to `lpr`) without creating temporary files.
pub fn print_pdf_bytes(
    pdf_bytes: &[u8],
    page_count: usize,
    job_title: &str,
    printer: Option<&str>,
    copies: u16,
) -> NativePrintOutcome {
    let title = sanitize_job_title(job_title);
    let copies_str = copies.clamp(1, 99).to_string();

    let mut lp = Command::new("lp");
    lp.arg("-t").arg(&title).arg("-n").arg(&copies_str);
    if let Some(p) = printer.map(str::trim).filter(|p| !p.is_empty()) {
        lp.arg("-d").arg(p);
    }
    lp.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    match submit_via_child(lp, pdf_bytes) {
        Ok(()) => NativePrintOutcome::Completed { pages: page_count },
        Err(LpError::NotFound) => {
            let mut lpr = Command::new("lpr");
            lpr.arg("-T").arg(&title).arg("-#").arg(&copies_str);
            if let Some(p) = printer.map(str::trim).filter(|p| !p.is_empty()) {
                lpr.arg("-P").arg(p);
            }
            lpr.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            match submit_via_child(lpr, pdf_bytes) {
                Ok(()) => NativePrintOutcome::Completed { pages: page_count },
                Err(LpError::NotFound) => NativePrintOutcome::Error(
                    crate::i18n::tr(
                        "未找到 lp 或 lpr 打印命令，请安装 CUPS 或改用“另存为打印 PDF”。",
                        "Neither lp nor lpr was found. Install CUPS or use Save as PDF.",
                    )
                    .to_string(),
                ),
                Err(LpError::Failed(msg)) => NativePrintOutcome::Error(msg),
            }
        }
        Err(LpError::Failed(msg)) => NativePrintOutcome::Error(msg),
    }
}

enum LpError {
    NotFound,
    Failed(String),
}

fn submit_via_child(mut cmd: Command, pdf_bytes: &[u8]) -> Result<(), LpError> {
    let mut child = cmd.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            LpError::NotFound
        } else {
            LpError::Failed(e.to_string())
        }
    })?;

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(pdf_bytes);
    }

    let output = child.wait_with_output().map_err(|e| LpError::Failed(e.to_string()))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let msg = if stderr.is_empty() {
            format!("Print command exited with status {}", output.status)
        } else {
            stderr
        };
        Err(LpError::Failed(msg))
    }
}
