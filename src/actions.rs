// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

//! Optional, non-blocking local action runner triggered by verified JFP atoms.
//!
//! Actions are strictly opt-in (`[sensor].actions_enabled = true`) and execute
//! explicit `argv` arrays directly (`Command::new(&exec[0]).args(&exec[1..])`)
//! without invoking a shell. Atom metadata is passed exclusively via
//! `JFP_*` environment variables to prevent shell injection.

use crate::config::ActionRule;
use crate::{Atom, AtomPayload};
use chrono::{DateTime, Utc};
use std::process::{Child, Command, Stdio};

pub struct ActionRunner {
    enabled: bool,
    rules: Vec<ActionRule>,
    last_fired: Vec<Option<DateTime<Utc>>>,
    children: Vec<Child>,
}

impl ActionRunner {
    pub fn new(enabled: bool, rules: Vec<ActionRule>) -> Self {
        let count = rules.len();
        Self {
            enabled,
            rules,
            last_fired: vec![None; count],
            children: Vec::new(),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Number of active enabled rules (0 when actions are globally disabled).
    pub fn active_rule_count(&self) -> usize {
        if !self.enabled {
            return 0;
        }
        self.rules.iter().filter(|rule| rule.enabled).count()
    }

    /// Reap any finished child processes without blocking the camera loop.
    pub fn reap_children(&mut self) {
        self.children
            .retain_mut(|child| matches!(child.try_wait(), Ok(None)));
    }

    /// Evaluate all enabled rules against a verified atom and spawn matching
    /// commands asynchronously. Returns the number of spawned actions.
    pub fn handle_atom(&mut self, atom: &Atom) -> usize {
        self.reap_children();
        if !self.enabled || self.rules.is_empty() {
            return 0;
        }

        let (label, event, camera_id) = match &atom.payload {
            AtomPayload::Vision(vision) => (
                vision.label.as_str(),
                vision.event.as_str(),
                vision.camera_id.as_str(),
            ),
            other => (other.label(), "", atom.metadata.source_id.as_str()),
        };

        let mut fired = 0usize;
        for (index, rule) in self.rules.iter().enumerate() {
            if !rule.enabled || rule.exec.is_empty() {
                continue;
            }
            if rule.label != label {
                continue;
            }
            if let Some(expected_event) = rule.event.as_deref() {
                if expected_event != event {
                    continue;
                }
            }
            if let Some(min_confidence) = rule.min_confidence {
                if atom.metadata.confidence < min_confidence {
                    continue;
                }
            }
            if let Some(previous) = self.last_fired[index] {
                let elapsed_ms = atom
                    .timestamp
                    .signed_duration_since(previous)
                    .num_milliseconds();
                let cooldown_ms = (rule.cooldown_seconds * 1000.0).round() as i64;
                if elapsed_ms < cooldown_ms {
                    continue;
                }
            }

            let mut command = Command::new(&rule.exec[0]);
            command
                .args(&rule.exec[1..])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .env("JFP_LABEL", label)
                .env("JFP_EVENT", event)
                .env("JFP_CONFIDENCE", format!("{:.4}", atom.metadata.confidence))
                .env("JFP_CAMERA_ID", camera_id)
                .env("JFP_ATOM_ID", &atom.atom_id);

            match command.spawn() {
                Ok(child) => {
                    self.last_fired[index] = Some(atom.timestamp);
                    self.children.push(child);
                    fired += 1;
                }
                Err(error) => {
                    eprintln!(
                        "jfp-sensor: action '{}' failed to spawn '{}': {error}",
                        rule.name, rule.exec[0]
                    );
                }
            }
        }
        fired
    }
}

impl Drop for ActionRunner {
    fn drop(&mut self) {
        self.reap_children();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signing::SensorKey;
    use crate::{AtomAuth, AtomMetadata, VisionPayload};
    use chrono::Duration;
    use std::fs;

    fn sample_vision_atom(
        key: &SensorKey,
        ts: DateTime<Utc>,
        label: &str,
        event: &str,
        confidence: f32,
    ) -> Atom {
        let mut atom = Atom::from_payload(
            ts,
            AtomPayload::Vision(VisionPayload {
                camera_id: "cam-01".to_string(),
                frame_id: "cam-01:f-000001".to_string(),
                frame_sha256: "ab".repeat(32),
                track_id: 1,
                event: event.to_string(),
                label: label.to_string(),
                bbox: [0.1, 0.2, 0.5, 0.8],
                raw_score: confidence,
                detector_model: "motion-gesture@v1".to_string(),
            }),
            AtomMetadata {
                confidence,
                source_id: "camera:cam-01".to_string(),
                noise: 0.0,
            },
            AtomAuth {
                signature: String::new(),
                key_id: String::new(),
            },
        )
        .expect("atom");
        key.sign_atom(&mut atom).expect("sign");
        atom
    }

    fn wait_all(runner: &mut ActionRunner) {
        for mut child in runner.children.drain(..) {
            let _ = child.wait();
        }
    }

    #[test]
    fn disabled_runner_never_fires_actions() {
        let key = SensorKey::generate_ephemeral();
        let rule = ActionRule {
            name: "test".to_string(),
            enabled: true,
            label: "wave".to_string(),
            event: Some("wave".to_string()),
            min_confidence: None,
            cooldown_seconds: 0.0,
            exec: vec!["true".to_string()],
        };
        let mut runner = ActionRunner::new(false, vec![rule]);
        assert!(!runner.is_enabled());
        assert_eq!(runner.active_rule_count(), 0);
        let atom = sample_vision_atom(&key, Utc::now(), "wave", "wave", 0.95);
        assert_eq!(runner.handle_atom(&atom), 0);
    }

    #[test]
    fn matches_label_event_confidence_and_enforces_cooldown() {
        let key = SensorKey::generate_ephemeral();
        let t0 = Utc::now();
        let rules = vec![
            ActionRule {
                name: "wave-only".to_string(),
                enabled: true,
                label: "wave".to_string(),
                event: Some("wave".to_string()),
                min_confidence: Some(0.80),
                cooldown_seconds: 3.0,
                exec: vec!["true".to_string()],
            },
            ActionRule {
                name: "any-person-event".to_string(),
                enabled: true,
                label: "person".to_string(),
                event: None,
                min_confidence: None,
                cooldown_seconds: 5.0,
                exec: vec!["true".to_string()],
            },
            ActionRule {
                name: "disabled-rule".to_string(),
                enabled: false,
                label: "wave".to_string(),
                event: None,
                min_confidence: None,
                cooldown_seconds: 0.0,
                exec: vec!["true".to_string()],
            },
        ];
        let mut runner = ActionRunner::new(true, rules);
        assert_eq!(runner.active_rule_count(), 2);

        // Below min_confidence: does not fire.
        let low_wave = sample_vision_atom(&key, t0, "wave", "wave", 0.70);
        assert_eq!(runner.handle_atom(&low_wave), 0);

        // Matching wave fires once.
        let wave1 = sample_vision_atom(&key, t0, "wave", "wave", 0.90);
        assert_eq!(runner.handle_atom(&wave1), 1);

        // Within 3s cooldown: suppressed.
        let wave2 = sample_vision_atom(&key, t0 + Duration::seconds(2), "wave", "wave", 0.92);
        assert_eq!(runner.handle_atom(&wave2), 0);

        // At 3s cooldown: fires again.
        let wave3 = sample_vision_atom(&key, t0 + Duration::seconds(3), "wave", "wave", 0.92);
        assert_eq!(runner.handle_atom(&wave3), 1);

        // Wildcard event (None) matches person appear.
        let person = sample_vision_atom(&key, t0, "person", "appear", 0.85);
        assert_eq!(runner.handle_atom(&person), 1);

        wait_all(&mut runner);
        runner.reap_children();
        assert!(runner.children.is_empty());
    }

    #[test]
    fn passes_jfp_env_variables_without_shell() {
        let dir = tempfile::tempdir().expect("tempdir");
        let out_file = dir.path().join("env.txt");
        let script = dir.path().join("dump_env.py");
        fs::write(
            &script,
            "import os, sys\nkeys = ['JFP_LABEL','JFP_EVENT','JFP_CONFIDENCE','JFP_CAMERA_ID','JFP_ATOM_ID']\nwith open(sys.argv[1], 'w') as f:\n    for k in keys:\n        f.write(f'{k}={os.environ.get(k, \"\")}\\n')\n",
        )
        .expect("write helper");

        let key = SensorKey::generate_ephemeral();
        let atom = sample_vision_atom(&key, Utc::now(), "cover_lens", "cover_lens", 0.90);
        let rule = ActionRule {
            name: "dump-env".to_string(),
            enabled: true,
            label: "cover_lens".to_string(),
            event: Some("cover_lens".to_string()),
            min_confidence: None,
            cooldown_seconds: 0.0,
            exec: vec![
                "python3".to_string(),
                script.display().to_string(),
                out_file.display().to_string(),
            ],
        };
        let mut runner = ActionRunner::new(true, vec![rule]);
        assert_eq!(runner.handle_atom(&atom), 1);
        wait_all(&mut runner);

        let content = fs::read_to_string(&out_file).expect("env file written");
        assert!(content.contains("JFP_LABEL=cover_lens\n"), "{content}");
        assert!(content.contains("JFP_EVENT=cover_lens\n"), "{content}");
        assert!(content.contains("JFP_CONFIDENCE=0.9000\n"), "{content}");
        assert!(content.contains("JFP_CAMERA_ID=cam-01\n"), "{content}");
        assert!(
            content.contains(&format!("JFP_ATOM_ID={}\n", atom.atom_id)),
            "{content}"
        );
    }
}
