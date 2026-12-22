// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

//! Optional TOML configuration (`~/.config/jfp-sensor/config.toml`) and
//! starter profile templates (`observe`, `desk-demo`, `guard`).
//!
//! Zero-config remains the default: when no config file exists, [`load_default`]
//! returns an empty [`Config`] and built-in defaults apply. Any CLI flag passed
//! explicitly overrides the corresponding value from `config.toml`.

use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    Observe,
    DeskDemo,
    Guard,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub sensor: SensorConfig,
    #[serde(default)]
    pub thresholds: BTreeMap<String, f32>,
    #[serde(default)]
    pub actions: Vec<ActionRule>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SensorConfig {
    pub source: Option<String>,
    pub camera_id: Option<String>,
    pub detector: Option<String>,
    pub model: Option<PathBuf>,
    pub fps: Option<f32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub min_confidence: Option<f32>,
    pub gestures: Option<bool>,
    pub hands: Option<bool>,
    pub heartbeat_seconds: Option<u64>,
    pub actions_enabled: Option<bool>,
    pub proof_log: Option<PathBuf>,
    pub key_file: Option<PathBuf>,
    pub socket: Option<PathBuf>,
}

fn default_true() -> bool {
    true
}

fn default_cooldown_seconds() -> f64 {
    3.0
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ActionRule {
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub label: String,
    #[serde(default)]
    pub event: Option<String>,
    #[serde(default)]
    pub min_confidence: Option<f32>,
    #[serde(default = "default_cooldown_seconds")]
    pub cooldown_seconds: f64,
    pub exec: Vec<String>,
}

impl ActionRule {
    pub fn validate(&self, index: usize) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err(format!("config [[actions]][{index}].name cannot be empty"));
        }
        if self.label.trim().is_empty() {
            return Err(format!(
                "config [[actions]] '{}' label cannot be empty",
                self.name
            ));
        }
        if let Some(event) = &self.event {
            if event.trim().is_empty() {
                return Err(format!(
                    "config [[actions]] '{}' event cannot be empty (omit it to match any event)",
                    self.name
                ));
            }
        }
        if let Some(min_confidence) = self.min_confidence {
            if !min_confidence.is_finite() || !(0.0..=1.0).contains(&min_confidence) {
                return Err(format!(
                    "config [[actions]] '{}' min_confidence must be in [0.0, 1.0] (got {min_confidence})",
                    self.name
                ));
            }
        }
        if !self.cooldown_seconds.is_finite() || self.cooldown_seconds < 0.0 {
            return Err(format!(
                "config [[actions]] '{}' cooldown_seconds must be a non-negative finite number (got {})",
                self.name, self.cooldown_seconds
            ));
        }
        if self.exec.is_empty() || self.exec[0].trim().is_empty() {
            return Err(format!(
                "config [[actions]] '{}' exec must be a non-empty argv array",
                self.name
            ));
        }
        if is_shell_command_invocation(&self.exec) {
            return Err(format!(
                "config [[actions]] '{}' must execute a program directly (argv array), not a shell '-c' command",
                self.name
            ));
        }
        Ok(())
    }
}

fn is_shell_command_invocation(exec: &[String]) -> bool {
    let Some(program) = exec.first() else {
        return false;
    };
    let basename = Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(program.as_str());
    let is_shell = matches!(
        basename,
        "sh" | "bash" | "zsh" | "dash" | "fish" | "ksh" | "ash" | "csh" | "tcsh"
    );
    if !is_shell {
        return false;
    }
    exec.iter().skip(1).any(|arg| {
        arg == "-c"
            || arg == "--command"
            || (arg.starts_with('-') && !arg.starts_with("--") && arg[1..].contains('c'))
    })
}

impl Config {
    /// Validate all configured values; returns a human-readable error on the
    /// first out-of-range or invalid field.
    pub fn validate(&self) -> Result<(), String> {
        let sensor = &self.sensor;
        if let Some(camera_id) = &sensor.camera_id {
            if camera_id.trim().is_empty() {
                return Err("config [sensor].camera_id cannot be empty".to_string());
            }
        }
        if let Some(detector) = &sensor.detector {
            if detector != "yolo" && detector != "motion" {
                return Err(format!(
                    "config [sensor].detector must be 'yolo' or 'motion' (got '{detector}')"
                ));
            }
        }
        if let Some(fps) = sensor.fps {
            if !fps.is_finite() || fps <= 0.0 {
                return Err(format!(
                    "config [sensor].fps must be a positive finite number (got {fps})"
                ));
            }
        }
        if let Some(width) = sensor.width {
            if width == 0 {
                return Err("config [sensor].width must be > 0".to_string());
            }
        }
        if let Some(height) = sensor.height {
            if height == 0 {
                return Err("config [sensor].height must be > 0".to_string());
            }
        }
        if let Some(min_confidence) = sensor.min_confidence {
            if !min_confidence.is_finite() || !(0.0..=1.0).contains(&min_confidence) {
                return Err(format!(
                    "config [sensor].min_confidence must be in [0.0, 1.0] (got {min_confidence})"
                ));
            }
        }
        if let Some(heartbeat_seconds) = sensor.heartbeat_seconds {
            if heartbeat_seconds == 0 {
                return Err("config [sensor].heartbeat_seconds must be >= 1".to_string());
            }
        }
        for (label, threshold) in &self.thresholds {
            if label.trim().is_empty() {
                return Err("config [thresholds] label cannot be empty".to_string());
            }
            if !threshold.is_finite() || !(0.0..=1.0).contains(threshold) {
                return Err(format!(
                    "config [thresholds].{label} must be in [0.0, 1.0] (got {threshold})"
                ));
            }
        }
        for (index, rule) in self.actions.iter().enumerate() {
            rule.validate(index)?;
        }
        Ok(())
    }

    /// Resolve any leading `~/` in path fields using `HOME`.
    fn expand_paths(&mut self) {
        let home = std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let Some(home) = home else {
            return;
        };
        for slot in [
            &mut self.sensor.model,
            &mut self.sensor.proof_log,
            &mut self.sensor.key_file,
            &mut self.sensor.socket,
        ] {
            if let Some(path) = slot.as_mut() {
                *path = expand_tilde(path, &home);
            }
        }
    }

    /// Effective minimum confidence for `label`, falling back to `default_min`.
    pub fn threshold_for(&self, label: &str, default_min: f32) -> f32 {
        self.thresholds.get(label).copied().unwrap_or(default_min)
    }
}

fn expand_tilde(path: &Path, home: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if text == "~" {
        return home.to_path_buf();
    }
    if let Some(rest) = text.strip_prefix("~/") {
        return home.join(rest);
    }
    path.to_path_buf()
}

/// Default config path: `JFP_SENSOR_CONFIG`, then `$XDG_CONFIG_HOME/jfp-sensor/config.toml`,
/// then `$HOME/.config/jfp-sensor/config.toml`.
pub fn config_path() -> Result<PathBuf, String> {
    let override_path = std::env::var_os("JFP_SENSOR_CONFIG").filter(|v| !v.is_empty());
    let xdg = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty());
    let home = std::env::var_os("HOME").filter(|v| !v.is_empty());
    pick_config_path(
        override_path.as_deref().map(Path::new),
        xdg.as_deref().map(Path::new),
        home.as_deref().map(Path::new),
    )
}

fn pick_config_path(
    override_path: Option<&Path>,
    xdg_config_home: Option<&Path>,
    home: Option<&Path>,
) -> Result<PathBuf, String> {
    if let Some(path) = override_path {
        return Ok(path.to_path_buf());
    }
    if let Some(xdg) = xdg_config_home {
        return Ok(xdg.join("jfp-sensor").join("config.toml"));
    }
    let home = home.ok_or_else(|| {
        "cannot determine a config directory: set HOME, XDG_CONFIG_HOME, or JFP_SENSOR_CONFIG"
            .to_string()
    })?;
    Ok(home.join(".config").join("jfp-sensor").join("config.toml"))
}

/// Load the default config file if it exists; return [`Config::default`] when
/// no config file is present so zero-config invocations keep working.
pub fn load_default() -> Result<Config, String> {
    let Ok(path) = config_path() else {
        return Ok(Config::default());
    };
    if !path.exists() {
        return Ok(Config::default());
    }
    load_from_path(&path)
}

/// Load and validate a TOML config file from an explicit path.
pub fn load_from_path(path: &Path) -> Result<Config, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("cannot read config {}: {error}", path.display()))?;
    let mut config: Config = toml::from_str(&text)
        .map_err(|error| format!("invalid TOML in {}: {error}", path.display()))?;
    config.validate()?;
    config.expand_paths();
    Ok(config)
}

/// Render a readable, commented starter `config.toml` for the requested profile.
pub fn render_template(profile: Profile) -> String {
    match profile {
        Profile::Observe => r#"# JFP-Sensor-Interface configuration (profile: observe)
# CLI flags always override values set in this file.
# Remove or comment out any key to use built-in defaults.

[sensor]
# source = "/dev/video0"          # camera device, RTSP URL, or video file (auto-detected if omitted)
camera_id = "cam-01"
detector = "yolo"                 # "yolo" (YOLOv8n ONNX) or "motion"
# model = "~/.local/share/jfp-sensor/models/yolov8n.onnx"
fps = 2.0
width = 640
height = 360
min_confidence = 0.7
gestures = true                   # enable hand-wave and cover_lens detector
hands = false                     # enable MediaPipe 21-landmark ONNX hand gesture detector
heartbeat_seconds = 10            # stationary track_update interval in seconds
actions_enabled = false           # opt-in: set true to run [[actions]] rules
# proof_log = "~/.local/share/jfp-sensor/jfp-sensor-proof.jsonl"
# key_file = "~/.local/share/jfp-sensor/sensor.key"
# socket = "/run/user/1000/jfp-sensor.sock"

[thresholds]
# Optional per-label confidence overrides (0.0..=1.0):
# person = 0.70
# wave = 0.75

# Optional action rules (executed directly via argv without a shell;
# atom metadata is passed in JFP_LABEL, JFP_EVENT, JFP_CONFIDENCE, JFP_CAMERA_ID, JFP_ATOM_ID).
# [[actions]]
# name = "notify-wave"
# label = "wave"
# event = "wave"
# cooldown_seconds = 3.0
# exec = ["omarchy-notification-send", "JFP Sensor", "Wave detected"]
"#
        .to_string(),
        Profile::DeskDemo => r#"# JFP-Sensor-Interface configuration (profile: desk-demo)
# Responsive desktop / agent interaction preset with safe opt-in actions.
# CLI flags always override values set in this file (pass --no-actions to disable actions).

[sensor]
# source = "/dev/video0"
camera_id = "cam-01"
detector = "yolo"
fps = 2.0
width = 640
height = 360
min_confidence = 0.65
gestures = true
hands = true
heartbeat_seconds = 5
actions_enabled = true

[thresholds]
person = 0.65
wave = 0.70

[[actions]]
name = "notify-wave"
enabled = true
label = "wave"
event = "wave"
min_confidence = 0.70
cooldown_seconds = 3.0
exec = ["omarchy-notification-send", "JFP Sensor", "Wave detected"]

# Ready-to-enable Omarchy gesture examples (uncomment to activate):
#
# [[actions]]
# name = "workspace-next"
# label = "swipe_left"
# event = "swipe_left"
# cooldown_seconds = 1.5
# exec = ["hyprctl", "dispatch", "workspace", "e+1"]
#
# [[actions]]
# name = "workspace-prev"
# label = "swipe_right"
# event = "swipe_right"
# cooldown_seconds = 1.5
# exec = ["hyprctl", "dispatch", "workspace", "e-1"]
#
# [[actions]]
# name = "volume-up"
# label = "move_up"
# event = "move_up"
# cooldown_seconds = 1.2
# exec = ["wpctl", "set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", "5%+"]
#
# [[actions]]
# name = "volume-down"
# label = "move_down"
# event = "move_down"
# cooldown_seconds = 1.2
# exec = ["wpctl", "set-volume", "@DEFAULT_AUDIO_SINK@", "5%-"]
#
# [[actions]]
# name = "media-play-pause"
# label = "open_palm"
# event = "open_palm"
# cooldown_seconds = 2.0
# exec = ["playerctl", "play-pause"]
#
# [[actions]]
# name = "cover-lens-lock"
# label = "cover_lens"
# event = "cover_lens"
# cooldown_seconds = 5.0
# exec = ["omarchy-lock-screen"]
# # or toggle mic mute: exec = ["wpctl", "set-mute", "@DEFAULT_AUDIO_SOURCE@", "toggle"]
#
# [[actions]]
# name = "finger-gun-close-window"
# label = "finger_gun"
# event = "finger_gun"
# cooldown_seconds = 3.0
# exec = ["hyprctl", "dispatch", "killactive"]
# # or lock screen: exec = ["omarchy-lock-screen"]
#
# [[actions]]
# name = "away-pause-or-notify"
# label = "person"
# event = "disappear"
# cooldown_seconds = 10.0
# exec = ["omarchy-notification-send", "JFP Sensor", "Person left the desk"]
# # or pause media: exec = ["playerctl", "pause"]
"#
        .to_string(),
        Profile::Guard => r#"# JFP-Sensor-Interface configuration (profile: guard)
# Higher-confidence presence monitoring (gestures and actions disabled by default).
# CLI flags always override values set in this file.

[sensor]
# source = "/dev/video0"
camera_id = "cam-01"
detector = "yolo"
fps = 2.0
width = 640
height = 360
min_confidence = 0.8
gestures = false
hands = false
heartbeat_seconds = 30
actions_enabled = false

[thresholds]
person = 0.75
car = 0.80

# [[actions]]
# name = "person-alert"
# label = "person"
# event = "appear"
# min_confidence = 0.80
# cooldown_seconds = 10.0
# exec = ["omarchy-notification-send", "JFP Guard", "Person detected"]
"#
        .to_string(),
    }
}

/// Write a starter `config.toml` to `path`. Refuses to overwrite an existing
/// file unless `force` is `true`.
pub fn write_init_config(path: &Path, profile: Profile, force: bool) -> Result<(), String> {
    if path.exists() && !force {
        return Err(format!(
            "config already exists at {} (pass --force to overwrite)",
            path.display()
        ));
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|error| {
                format!(
                    "cannot create config directory {}: {error}",
                    parent.display()
                )
            })?;
        }
    }
    let content = render_template(profile);
    std::fs::write(path, content)
        .map_err(|error| format!("cannot write config {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_path_prefers_override_then_xdg_then_home() {
        let home = Path::new("/home/tester");
        let xdg = Path::new("/home/tester/.xdg-cfg");
        assert_eq!(
            pick_config_path(Some(Path::new("/etc/jfp.toml")), Some(xdg), Some(home)).unwrap(),
            PathBuf::from("/etc/jfp.toml")
        );
        assert_eq!(
            pick_config_path(None, Some(xdg), Some(home)).unwrap(),
            PathBuf::from("/home/tester/.xdg-cfg/jfp-sensor/config.toml")
        );
        assert_eq!(
            pick_config_path(None, None, Some(home)).unwrap(),
            PathBuf::from("/home/tester/.config/jfp-sensor/config.toml")
        );
        assert!(pick_config_path(None, None, None).is_err());
    }

    #[test]
    fn all_profile_templates_parse_and_validate() {
        for profile in [Profile::Observe, Profile::DeskDemo, Profile::Guard] {
            let text = render_template(profile);
            let parsed: Config = toml::from_str(&text).expect("template must parse");
            parsed.validate().expect("template must validate");
        }
    }

    #[test]
    fn init_config_respects_force_flag_and_roundtrips() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("jfp-sensor").join("config.toml");

        write_init_config(&path, Profile::DeskDemo, false).expect("first write");
        let loaded = load_from_path(&path).expect("load desk-demo");
        assert_eq!(loaded.sensor.heartbeat_seconds, Some(5));
        assert_eq!(loaded.threshold_for("person", 0.9), 0.65);
        assert_eq!(loaded.threshold_for("unknown", 0.9), 0.9);

        let err = write_init_config(&path, Profile::Guard, false).unwrap_err();
        assert!(err.contains("--force"), "err: {err}");

        write_init_config(&path, Profile::Guard, true).expect("overwrite with force");
        let loaded = load_from_path(&path).expect("load guard");
        assert_eq!(loaded.sensor.gestures, Some(false));
        assert_eq!(loaded.sensor.heartbeat_seconds, Some(30));
    }

    #[test]
    fn validation_rejects_unknown_fields_and_bad_values() {
        let bad_key = "[sensor]\nunknown_setting = true\n";
        assert!(toml::from_str::<Config>(bad_key).is_err());

        let bad_threshold = "[thresholds]\nperson = 1.5\n";
        let parsed: Config = toml::from_str(bad_threshold).expect("parses");
        assert!(parsed.validate().is_err());

        let bad_detector = "[sensor]\ndetector = \"invalid\"\n";
        let parsed: Config = toml::from_str(bad_detector).expect("parses");
        assert!(parsed.validate().is_err());

        let bad_heartbeat = "[sensor]\nheartbeat_seconds = 0\n";
        let parsed: Config = toml::from_str(bad_heartbeat).expect("parses");
        assert!(parsed.validate().is_err());

        let empty_exec = r#"
[[actions]]
name = "empty"
label = "wave"
exec = []
"#;
        let parsed: Config = toml::from_str(empty_exec).expect("parses");
        assert!(parsed.validate().is_err());

        let neg_cooldown = r#"
[[actions]]
name = "neg"
label = "wave"
cooldown_seconds = -1.0
exec = ["notify-send", "hi"]
"#;
        let parsed: Config = toml::from_str(neg_cooldown).expect("parses");
        assert!(parsed.validate().is_err());

        let shell_c = r#"
[[actions]]
name = "shell"
label = "wave"
exec = ["/bin/sh", "-c", "echo hi"]
"#;
        let parsed: Config = toml::from_str(shell_c).expect("parses");
        assert!(parsed.validate().is_err());

        let desk = toml::from_str::<Config>(&render_template(Profile::DeskDemo)).expect("desk");
        assert_eq!(desk.sensor.actions_enabled, Some(true));
        assert_eq!(desk.sensor.hands, Some(true));
        assert_eq!(desk.actions.len(), 1);
        assert_eq!(desk.actions[0].label, "wave");

        let observe =
            toml::from_str::<Config>(&render_template(Profile::Observe)).expect("observe");
        assert_eq!(observe.sensor.actions_enabled, Some(false));
        assert_eq!(observe.sensor.hands, Some(false));
        assert!(observe.actions.is_empty());
    }
}
