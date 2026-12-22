// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

//! First-run bootstrap helpers for the simplest default experience.
//!
//! The default `jfp-sensor` invocation must work on a fresh machine: it
//! locates the standard YOLO model (in `./models/` or the user data
//! directory), downloads it once with SHA-256 verification when missing, and
//! reports a clean fallback when no model can be obtained.

use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const DEFAULT_MODEL_FILE: &str = "yolov8n.onnx";
pub const DEFAULT_MODEL_URL: &str =
    "https://huggingface.co/unileon-robotics/YOLO8-ONNX/resolve/main/yolov8n.onnx";
pub const DEFAULT_MODEL_SHA256: &str =
    "fa2c856b0effedce4f49fffd121f438247a64c8f633bf0e6d5e5960e869ccc5a";

pub const PALM_MODEL_FILE: &str = "palm_detection_mediapipe_2023feb.onnx";
pub const PALM_MODEL_URL: &str =
    "https://github.com/opencv/opencv_zoo/raw/main/models/palm_detection_mediapipe/palm_detection_mediapipe_2023feb.onnx";
pub const PALM_MODEL_SHA256: &str =
    "78ff51c38496b7fc8b8ebdb6cc8c1abb02fa6c38427c6848254cdaba57fcce7c";

pub const HANDPOSE_MODEL_FILE: &str = "handpose_estimation_mediapipe_2023feb.onnx";
pub const HANDPOSE_MODEL_URL: &str =
    "https://github.com/opencv/opencv_zoo/raw/main/models/handpose_estimation_mediapipe/handpose_estimation_mediapipe_2023feb.onnx";
pub const HANDPOSE_MODEL_SHA256: &str =
    "db0898ae717b76b075d9bf563af315b29562e11f8df5027a1ef07b02bef6d81c";

/// Where the sensor keeps user data (models, default working dir for the
/// service). Uses `JFP_SENSOR_DATA_DIR`, then `$XDG_DATA_HOME/jfp-sensor`,
/// then `$HOME/.local/share/jfp-sensor`.
pub fn data_dir() -> Result<PathBuf, String> {
    let override_dir = std::env::var_os("JFP_SENSOR_DATA_DIR").filter(|value| !value.is_empty());
    let xdg = std::env::var_os("XDG_DATA_HOME").filter(|value| !value.is_empty());
    let home = std::env::var_os("HOME").filter(|value| !value.is_empty());
    pick_data_dir(
        override_dir.as_deref().map(Path::new),
        xdg.as_deref().map(Path::new),
        home.as_deref().map(Path::new),
    )
}

fn pick_data_dir(
    override_dir: Option<&Path>,
    xdg_data_home: Option<&Path>,
    home: Option<&Path>,
) -> Result<PathBuf, String> {
    if let Some(dir) = override_dir {
        return Ok(dir.to_path_buf());
    }
    if let Some(xdg) = xdg_data_home {
        return Ok(xdg.join("jfp-sensor"));
    }
    let home = home.ok_or_else(|| {
        "cannot determine a data directory: set HOME or JFP_SENSOR_DATA_DIR".to_string()
    })?;
    Ok(home.join(".local/share/jfp-sensor"))
}

/// Hex SHA-256 of a file, streamed so multi-megabyte models do not need to be
/// buffered in memory.
pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path)
        .map_err(|error| format!("cannot open {} for checksum: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 65_536];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("cannot read {} for checksum: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Verify a file against an expected lower-case SHA-256 hex digest.
pub fn verify_sha256(path: &Path, expected: &str) -> Result<(), String> {
    let actual = sha256_file(path)?;
    if actual.eq_ignore_ascii_case(expected) {
        Ok(())
    } else {
        Err(format!(
            "checksum mismatch for {}: expected {expected}, got {actual}",
            path.display()
        ))
    }
}

fn download_with_tool(tool: &str, url: &str, destination: &Path) -> Result<(), String> {
    let status = if tool == "curl" {
        Command::new(tool)
            .args(["-fsSL", "--retry", "2", "-o"])
            .arg(destination)
            .arg(url)
            .status()
    } else {
        Command::new(tool)
            .args(["-q", "-O"])
            .arg(destination)
            .arg(url)
            .status()
    }
    .map_err(|error| format!("cannot run {tool}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{tool} exited with {status}"))
    }
}

/// Download a verified model atomically (temporary file + SHA-256 check + rename).
pub fn download_verified_model(
    url: &str,
    expected_sha256: &str,
    destination: &Path,
) -> Result<(), String> {
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            format!(
                "cannot create model directory {}: {error}",
                parent.display()
            )
        })?;
    }
    let temporary = destination.with_extension(format!("part.{}", std::process::id()));
    let _ = std::fs::remove_file(&temporary);
    let result = match download_with_tool("curl", url, &temporary) {
        Ok(()) => Ok(()),
        Err(curl_error) => match download_with_tool("wget", url, &temporary) {
            Ok(()) => Ok(()),
            Err(wget_error) => Err(format!(
                "neither curl ({curl_error}) nor wget ({wget_error}) could download the model"
            )),
        },
    };
    if let Err(error) = result {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }
    if let Err(error) = verify_sha256(&temporary, expected_sha256) {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }
    std::fs::rename(&temporary, destination).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        format!(
            "cannot move downloaded model to {}: {error}",
            destination.display()
        )
    })?;
    Ok(())
}

/// Download the default YOLO model atomically (temporary file + checksum + rename).
pub fn download_default_model(destination: &Path) -> Result<(), String> {
    download_verified_model(DEFAULT_MODEL_URL, DEFAULT_MODEL_SHA256, destination)
}

fn resolve_named_model(
    filename: &str,
    url: &str,
    expected_sha256: &str,
    size_hint: &str,
    allow_download: bool,
) -> Result<Option<PathBuf>, String> {
    let local = PathBuf::from("models").join(filename);
    if local.is_file() {
        verify_sha256(&local, expected_sha256)?;
        return Ok(Some(local));
    }

    let cached = data_dir().map(|dir| dir.join("models").join(filename));
    if let Ok(cached) = &cached {
        if cached.is_file() {
            match verify_sha256(cached, expected_sha256) {
                Ok(()) => return Ok(Some(cached.clone())),
                Err(error) => {
                    if !allow_download {
                        return Err(error);
                    }
                    eprintln!(
                        "jfp-sensor: cached model {} failed verification ({error}); downloading a clean copy",
                        cached.display()
                    );
                }
            }
        }
        if allow_download {
            eprintln!(
                "jfp-sensor: hand model {filename} not found; downloading it once ({size_hint}) to {}",
                cached.display()
            );
            match download_verified_model(url, expected_sha256, cached) {
                Ok(()) => return Ok(Some(cached.clone())),
                Err(error) => {
                    eprintln!(
                        "jfp-sensor: could not download {filename} ({error}); continuing without hand gestures"
                    );
                    return Ok(None);
                }
            }
        }
    } else if allow_download {
        eprintln!(
            "jfp-sensor: no data directory available; continuing without hand model {filename}"
        );
        return Ok(None);
    }

    Ok(None)
}

/// Resolve the MediaPipe palm detection and hand-pose ONNX models.
/// Returns `Ok(None)` cleanly if either model is unavailable (e.g. `--no-download`
/// or offline) so the pipeline falls back without crashing.
pub fn resolve_hand_models(allow_download: bool) -> Result<Option<(PathBuf, PathBuf)>, String> {
    let Some(palm) = resolve_named_model(
        PALM_MODEL_FILE,
        PALM_MODEL_URL,
        PALM_MODEL_SHA256,
        "3.8 MB",
        allow_download,
    )?
    else {
        return Ok(None);
    };
    let Some(handpose) = resolve_named_model(
        HANDPOSE_MODEL_FILE,
        HANDPOSE_MODEL_URL,
        HANDPOSE_MODEL_SHA256,
        "4.0 MB",
        allow_download,
    )?
    else {
        return Ok(None);
    };
    Ok(Some((palm, handpose)))
}

/// Resolve the model for a default `yolo` run.
///
/// * explicit `--model` path is returned as-is (the loader reports a missing
///   or invalid file);
/// * `./models/yolov8n.onnx` and `$DATA_DIR/models/yolov8n.onnx` are used if
///   present (the cached copy is checksum-verified);
/// * otherwise, when downloads are allowed, the model is fetched once into
///   the data directory and verified;
/// * `Ok(None)` means "no model available" — the caller falls back to the
///   built-in motion detector instead of failing to start.
pub fn resolve_model(
    explicit: Option<&Path>,
    allow_download: bool,
) -> Result<Option<PathBuf>, String> {
    if let Some(path) = explicit {
        return Ok(Some(path.to_path_buf()));
    }
    let local = PathBuf::from("models").join(DEFAULT_MODEL_FILE);
    if local.is_file() {
        return Ok(Some(local));
    }

    let cached = data_dir().map(|dir| dir.join("models").join(DEFAULT_MODEL_FILE));
    if let Ok(cached) = &cached {
        if cached.is_file() {
            match verify_sha256(cached, DEFAULT_MODEL_SHA256) {
                Ok(()) => return Ok(Some(cached.clone())),
                Err(error) => {
                    if !allow_download {
                        return Err(error);
                    }
                    eprintln!(
                        "jfp-sensor: cached model {} failed verification ({error}); downloading a clean copy",
                        cached.display()
                    );
                }
            }
        }
        if allow_download {
            eprintln!(
                "jfp-sensor: detection model not found; downloading it once (12.8 MB) to {}",
                cached.display()
            );
            match download_default_model(cached) {
                Ok(()) => return Ok(Some(cached.clone())),
                Err(error) => {
                    eprintln!(
                        "jfp-sensor: could not download the model ({error}); using motion detection instead"
                    );
                    return Ok(None);
                }
            }
        }
    } else if allow_download {
        eprintln!("jfp-sensor: no data directory available; using motion detection instead");
        return Ok(None);
    }

    eprintln!("jfp-sensor: detection model not found; using motion detection instead");
    Ok(None)
}

/// Is `ffmpeg` available in `PATH`?
pub fn ffmpeg_available() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

/// Skill installed by `jfp-sensor setup` so any local agent harness can find
/// the sensor commands without manual copying.
pub const SKILL_NAME: &str = "jfp-sensor-sense";
pub const SKILL_CONTENT: &str = include_str!("../.agents/skills/jfp-sensor-sense/SKILL.md");

/// Install the agent skill into `$HOME/.agents/skills/jfp-sensor-sense/` and
/// link it into every harness skills directory that already exists
/// (`~/.claude/skills`, `~/.codex/skills`, `~/.hermes/skills`). Existing files
/// and links are left untouched. Returns human-readable lines describing what
/// is present after the call.
pub fn install_skill(home: &Path) -> Result<Vec<String>, String> {
    let skills_root = home.join(".agents").join("skills");
    let canonical_dir = skills_root.join(SKILL_NAME);
    let canonical_file = canonical_dir.join("SKILL.md");
    let mut messages = Vec::new();

    if canonical_file.exists() {
        messages.push(format!(
            "agent skill already installed: {}",
            canonical_file.display()
        ));
    } else {
        std::fs::create_dir_all(&canonical_dir).map_err(|error| {
            format!(
                "cannot create skill directory {}: {error}",
                canonical_dir.display()
            )
        })?;
        std::fs::write(&canonical_file, SKILL_CONTENT).map_err(|error| {
            format!(
                "cannot write skill file {}: {error}",
                canonical_file.display()
            )
        })?;
        messages.push(format!(
            "agent skill installed: {}",
            canonical_file.display()
        ));
    }

    for harness in ["claude", "codex", "hermes"] {
        let harness_dir = home.join(format!(".{harness}"));
        if !harness_dir.is_dir() {
            continue;
        }
        let harness_skills = harness_dir.join("skills");
        if let Err(error) = std::fs::create_dir_all(&harness_skills) {
            messages.push(format!(
                "could not prepare {}: {error}",
                harness_skills.display()
            ));
            continue;
        }
        let link = harness_skills.join(SKILL_NAME);
        if std::fs::symlink_metadata(&link).is_ok() {
            continue;
        }
        #[cfg(unix)]
        match std::os::unix::fs::symlink(&canonical_dir, &link) {
            Ok(()) => messages.push(format!("linked into {}: {}", harness, link.display())),
            Err(error) => messages.push(format!(
                "could not link {} into {}: {error}",
                harness,
                link.display()
            )),
        }
    }
    Ok(messages)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_skill_writes_canonical_and_links_existing_harnesses() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::create_dir_all(home.join(".hermes/skills")).unwrap();

        let first = install_skill(home).unwrap();
        let canonical = home.join(".agents/skills/jfp-sensor-sense/SKILL.md");
        assert!(canonical.is_file());
        assert_eq!(std::fs::read_to_string(&canonical).unwrap(), SKILL_CONTENT);
        assert!(home
            .join(".claude/skills/jfp-sensor-sense/SKILL.md")
            .is_file());
        assert!(home
            .join(".hermes/skills/jfp-sensor-sense/SKILL.md")
            .is_file());
        assert!(!home.join(".codex").exists());
        assert!(first.iter().any(|line| line.contains("installed")));

        // Re-running is idempotent and does not overwrite existing links.
        let second = install_skill(home).unwrap();
        assert!(second.iter().any(|line| line.contains("already installed")));
    }

    #[test]
    fn data_dir_prefers_override_then_xdg_then_home() {
        let home = Path::new("/home/tester");
        let xdg = Path::new("/home/tester/.xdg");
        assert_eq!(
            pick_data_dir(Some(Path::new("/custom")), Some(xdg), Some(home)).unwrap(),
            PathBuf::from("/custom")
        );
        assert_eq!(
            pick_data_dir(None, Some(xdg), Some(home)).unwrap(),
            PathBuf::from("/home/tester/.xdg/jfp-sensor")
        );
        assert_eq!(
            pick_data_dir(None, None, Some(home)).unwrap(),
            PathBuf::from("/home/tester/.local/share/jfp-sensor")
        );
        assert!(pick_data_dir(None, None, None).is_err());
    }

    #[test]
    fn sha256_file_matches_known_digest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.bin");
        std::fs::write(&path, b"abc").unwrap();
        assert_eq!(
            sha256_file(&path).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(verify_sha256(
            &path,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        )
        .is_ok());
        assert!(verify_sha256(&path, "00".repeat(32).as_str()).is_err());
    }

    #[test]
    fn explicit_model_path_is_returned_even_if_missing() {
        let path = Path::new("/definitely/not/here/model.onnx");
        let resolved = resolve_model(Some(path), false).unwrap();
        assert_eq!(resolved.as_deref(), Some(path));
    }
}
