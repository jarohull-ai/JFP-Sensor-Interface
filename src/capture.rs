// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

//! Frame capture through an `ffmpeg` child process.
//!
//! Works with a V4L2 camera (`/dev/video0`), an RTSP stream, or a local video
//! file. Frames are delivered as raw RGB24 at a fixed size and rate.

use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use std::io::{Read, Stderr};
use std::process::{Child, ChildStdout, Command, Stdio};

#[derive(Clone, Debug)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
    pub seq: u64,
    pub capture_ts: DateTime<Utc>,
}

impl Frame {
    pub fn sha256_hex(&self) -> String {
        hex::encode(Sha256::digest(&self.rgb))
    }
}

#[derive(Clone, Debug)]
pub struct CaptureConfig {
    pub source: String,
    pub fps: f32,
    pub width: u32,
    pub height: u32,
    pub realtime: bool,
    pub loop_file: bool,
}

pub struct Capture {
    child: Child,
    stdout: ChildStdout,
    _stderr: Option<Stderr>,
    width: u32,
    height: u32,
    frame_bytes: usize,
    seq: u64,
}

impl Capture {
    pub fn open(config: &CaptureConfig) -> Result<Self, String> {
        let fps = format!("{:.3}", config.fps);
        let mut command = Command::new("ffmpeg");
        command.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);

        let source = config.source.as_str();
        if source.starts_with("rtsp://") || source.starts_with("rtsps://") {
            command.args(["-rtsp_transport", "tcp"]);
        }
        if source.starts_with("/dev/video") {
            command.args(["-f", "v4l2", "-framerate", &fps, "-i", source]);
        } else {
            if config.loop_file {
                command.args(["-stream_loop", "-1"]);
            }
            if config.realtime {
                command.arg("-re");
            }
            command.args(["-i", source]);
        }

        let video_filter = format!(
            "fps={fps},scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2",
            w = config.width,
            h = config.height
        );
        command.args([
            "-vf",
            &video_filter,
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "pipe:1",
        ]);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());

        let mut child = command.spawn().map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                "cannot start ffmpeg: not found in PATH (install it first, e.g. `sudo apt install ffmpeg`)".to_string()
            } else {
                format!("cannot start ffmpeg: {error}")
            }
        })?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "ffmpeg has no stdout pipe".to_string())?;
        let frame_bytes = (config.width as usize) * (config.height as usize) * 3;

        Ok(Self {
            child,
            stdout,
            _stderr: None,
            width: config.width,
            height: config.height,
            frame_bytes,
            seq: 0,
        })
    }

    pub fn next_frame(&mut self) -> Result<Option<Frame>, String> {
        let mut buffer = vec![0u8; self.frame_bytes];
        match self.stdout.read_exact(&mut buffer) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(error) => return Err(format!("cannot read frame from ffmpeg: {error}")),
        }
        self.seq += 1;
        Ok(Some(Frame {
            width: self.width,
            height: self.height,
            rgb: buffer,
            seq: self.seq,
            capture_ts: Utc::now(),
        }))
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Hide credentials in an RTSP/stream URL before printing it to logs or UI.
pub fn redact_source(source: &str) -> String {
    if let Some(scheme_end) = source.find("://") {
        let rest = &source[scheme_end + 3..];
        let authority_end = rest.find('/').unwrap_or(rest.len());
        let authority = &rest[..authority_end];
        if let Some(at) = authority.rfind('@') {
            return format!("{}://***@{}", &source[..scheme_end], &rest[at + 1..]);
        }
    }
    source.to_string()
}

fn video_device_number(name: &str) -> Option<u32> {
    name.strip_prefix("video")?.parse().ok()
}

fn pick_camera_device(names: impl IntoIterator<Item = String>) -> Option<String> {
    let mut devices: Vec<(u32, String)> = names
        .into_iter()
        .filter_map(|name| {
            video_device_number(&name).map(|number| (number, format!("/dev/{name}")))
        })
        .collect();
    devices.sort_by_key(|(number, _)| *number);
    devices.into_iter().next().map(|(_, device)| device)
}

/// Best-effort auto-detection of a V4L2 camera device on Linux.
/// Returns the lowest-numbered `/dev/videoN` that exists.
pub fn detect_camera() -> Option<String> {
    let names = std::fs::read_dir("/dev")
        .ok()?
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| entry.file_name().into_string().ok());
    pick_camera_device(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn camera_detection_sorts_numerically_and_ignores_non_video_names() {
        let names = vec![
            "video10".to_string(),
            "video2".to_string(),
            "video0".to_string(),
            "video".to_string(),
            "videoX".to_string(),
            "null".to_string(),
        ];
        assert_eq!(pick_camera_device(names).as_deref(), Some("/dev/video0"));
        let only_ten = vec!["video10".to_string(), "video23".to_string()];
        assert_eq!(
            pick_camera_device(only_ten).as_deref(),
            Some("/dev/video10")
        );
    }

    #[test]
    fn redact_source_hides_rtsp_credentials() {
        assert_eq!(
            redact_source("rtsp://user:secret@192.168.1.50/stream1"),
            "rtsp://***@192.168.1.50/stream1"
        );
        assert_eq!(
            redact_source("rtsp://192.168.1.50/stream1"),
            "rtsp://192.168.1.50/stream1"
        );
        assert_eq!(redact_source("/dev/video0"), "/dev/video0");
    }

    #[test]
    fn capture_reads_frames_from_sample_video() {
        let video = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/bus.mp4");
        if !video.exists() || Command::new("ffmpeg").arg("-version").output().is_err() {
            eprintln!("skip: brak testdata/bus.mp4 lub ffmpeg");
            return;
        }
        let mut capture = Capture::open(&CaptureConfig {
            source: video.to_string_lossy().into_owned(),
            fps: 2.0,
            width: 640,
            height: 360,
            realtime: false,
            loop_file: false,
        })
        .expect("capture opens");
        let frame = capture
            .next_frame()
            .expect("read frame")
            .expect("frame present");
        assert_eq!(frame.width, 640);
        assert_eq!(frame.height, 360);
        assert_eq!(frame.rgb.len(), 640 * 360 * 3);
        assert_eq!(frame.seq, 1);
        assert!(
            frame.rgb.iter().any(|byte| *byte != 0),
            "frame is not blank"
        );
    }
}
