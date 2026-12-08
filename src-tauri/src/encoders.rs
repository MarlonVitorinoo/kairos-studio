use crate::types::EncoderInfo;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

struct TestCase {
    id: &'static str,
    label: &'static str,
    hardware: bool,
    extra: &'static [&'static str],
}

pub fn probe(ffmpeg: &Path) -> Vec<EncoderInfo> {
    let cases = [
        TestCase {
            id: "h264_nvenc",
            label: "NVIDIA NVENC (GPU)",
            hardware: true,
            extra: &["-preset", "p4"],
        },
        TestCase {
            id: "h264_amf",
            label: "AMD AMF (GPU)",
            hardware: true,
            extra: &["-quality", "balanced"],
        },
        TestCase {
            id: "h264_qsv",
            label: "Intel Quick Sync (GPU)",
            hardware: true,
            extra: &["-preset", "veryfast"],
        },
        TestCase {
            id: "libx264",
            label: "x264 (CPU)",
            hardware: false,
            extra: &["-preset", "ultrafast"],
        },
    ];

    cases
        .iter()
        .map(|case| {
            let mut cmd = Command::new(ffmpeg);
            cmd.arg("-hide_banner")
                .args(["-loglevel", "error"])
                .args(["-f", "lavfi", "-i", "color=c=black:s=320x180:r=30"])
                .args(["-frames:v", "12"])
                .args(["-c:v", case.id])
                .args(case.extra)
                .args(["-f", "null", "-"])
                .creation_flags(CREATE_NO_WINDOW);
            let output = cmd.output();
            let (available, detail) = match output {
                Ok(out) if out.status.success() => (true, String::from("pronto")),
                Ok(out) => {
                    let text = String::from_utf8_lossy(&out.stderr);
                    let line = text
                        .lines()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("encoder recusado")
                        .trim()
                        .to_string();
                    (false, line)
                }
                Err(e) => (false, format!("não foi possível testar: {e}")),
            };
            EncoderInfo {
                id: case.id.to_string(),
                label: case.label.to_string(),
                hardware: case.hardware,
                available,
                detail,
            }
        })
        .collect()
}

pub fn choose(requested: &str, list: &[EncoderInfo]) -> String {
    if requested != "auto" {
        if list.iter().any(|e| e.id == requested && e.available) {
            return requested.to_string();
        }
    }
    list.iter()
        .find(|e| e.available)
        .map(|e| e.id.clone())
        .unwrap_or_else(|| "libx264".to_string())
}
