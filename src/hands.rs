// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

//! Local ONNX hand-landmark detector and geometric gesture classifier.
//!
//! Runs MediaPipe Palm Detection (`192x192`, 2016 anchors) followed by
//! MediaPipe HandPose Estimation (`224x224`, 21 landmarks) on CPU through `ort`,
//! then classifies:
//! - 7 static hand poses (held stably for ~0.4–0.5 s + 2.0 s cooldown):
//!   `open_palm`, `closed_fist`, `thumbs_up`, `thumbs_down`, `pointing_up`,
//!   `victory`, `finger_gun`;
//! - 4 directional hand gestures (tracked strictly on the detected palm center
//!   so head/background motion is ignored):
//!   `swipe_left`, `swipe_right`, `move_up`, `move_down`.

use crate::capture::Frame;
use crate::detector::ort_environment;
use crate::gesture::GestureDetection;
use std::collections::VecDeque;
use std::path::Path;

pub const HANDS_MODEL_ID: &str = "mediapipe-hands@v1";

const PALM_INPUT_SIZE: usize = 192;
const HAND_INPUT_SIZE: usize = 224;
const PALM_SCORE_THRESHOLD: f32 = 0.38;
const PALM_NMS_THRESHOLD: f32 = 0.30;
const HAND_CONF_THRESHOLD: f32 = 0.60;

const STATIC_HOLD_SECONDS: f32 = 0.65;
const FINGER_GUN_HOLD_SECONDS: f32 = 0.50;
const STATIC_COOLDOWN_SECONDS: f32 = 2.0;
const STATIC_MAX_STEP: f32 = 0.035;
const CROSS_GUARD_SECONDS: f32 = 0.35;

const DIR_WINDOW_SECONDS: f32 = 0.90;
const DIR_GAP_SECONDS: f32 = 0.45;
const DIR_COOLDOWN_SECONDS: f32 = 1.0;
const DIR_MIN_SAMPLES: usize = 3;
const DIR_MIN_SPAN: f32 = 0.13;
const DIR_AXIS_RATIO: f32 = 1.25;
const DIR_FAST_MIN_SPAN: f32 = 0.14;
const DIR_FAST_AXIS_RATIO: f32 = 1.35;
const DIR_STEP_EPSILON: f32 = 0.015;

/// A single 3D hand landmark in normalized image coordinates (`x, y` in `[0, 1]`,
/// `z` relative depth).
pub type Landmark = [f32; 3];

/// Output of one hand-landmark estimation pass.
#[derive(Clone, Debug)]
pub struct HandPose {
    pub landmarks: [Landmark; 21],
    pub bbox: [f32; 4],
    pub confidence: f32,
}

#[derive(Clone, Debug)]
struct PalmDetection {
    bbox: [f32; 4],
    keypoints: [[f32; 2]; 7],
    score: f32,
}

#[derive(Clone, Copy, Debug)]
struct PalmSample {
    frame: u64,
    x: f32,
    y: f32,
}

/// Stateful gesture recognizer operating on sequences of 21 hand landmarks.
/// Separated from ONNX sessions so all 10 gestures can be deterministically
/// unit-tested on synthetic landmark arrays without model files.
pub struct HandGestureTracker {
    fps: f32,
    frame_index: u64,
    current_pose: Option<&'static str>,
    pose_frames: u64,
    last_static_emit: Option<u64>,
    last_static_pose: Option<&'static str>,
    trail: VecDeque<PalmSample>,
    last_dir_emit: Option<u64>,
}

impl HandGestureTracker {
    pub fn new(fps: f32) -> Self {
        Self {
            fps: fps.max(1.0),
            frame_index: 0,
            current_pose: None,
            pose_frames: 0,
            last_static_emit: None,
            last_static_pose: None,
            trail: VecDeque::new(),
            last_dir_emit: None,
        }
    }

    fn frames(&self, seconds: f32) -> u64 {
        (self.fps * seconds).round().max(1.0) as u64
    }

    /// Feed the best detected hand pose for the current frame (`None` when no
    /// hand is visible). Returns zero or more recognized gesture detections.
    pub fn update(&mut self, hand: Option<&HandPose>) -> Vec<GestureDetection> {
        self.frame_index += 1;
        let Some(hand) = hand else {
            self.current_pose = None;
            self.pose_frames = 0;
            if let Some(last) = self.trail.back() {
                if self.frame_index.saturating_sub(last.frame) > self.frames(DIR_GAP_SECONDS) {
                    self.trail.clear();
                }
            }
            return Vec::new();
        };

        let mut emitted = Vec::new();

        // 1. Directional tracking on the detected palm center (average of wrist
        //    and finger MCP joints: 0, 5, 9, 13, 17).
        let center = palm_center(&hand.landmarks);
        let moving_fast = self.trail.back().is_some_and(|prev| {
            let dx = center[0] - prev.x;
            let dy = center[1] - prev.y;
            (dx * dx + dy * dy).sqrt() > STATIC_MAX_STEP
        });
        let static_guard_active = self.last_static_emit.is_some_and(|last| {
            self.frame_index.saturating_sub(last) < self.frames(CROSS_GUARD_SECONDS)
        });
        if static_guard_active {
            self.trail.clear();
        } else if let Some(dir_gesture) = self.update_directional(center, hand) {
            self.current_pose = None;
            self.pose_frames = 0;
            emitted.push(dir_gesture);
            return emitted;
        }

        // 2. Static pose classification with hold duration + cooldown + directional guard.
        let dir_guard_active = self.last_dir_emit.is_some_and(|last| {
            self.frame_index.saturating_sub(last) < self.frames(CROSS_GUARD_SECONDS)
        });
        if dir_guard_active || moving_fast {
            self.current_pose = None;
            self.pose_frames = 0;
            return emitted;
        }

        if let Some(pose) = classify_static_pose(&hand.landmarks) {
            if self.current_pose == Some(pose) {
                self.pose_frames += 1;
            } else {
                self.current_pose = Some(pose);
                self.pose_frames = 1;
            }
            let hold_seconds = if pose == "finger_gun" {
                FINGER_GUN_HOLD_SECONDS
            } else {
                STATIC_HOLD_SECONDS
            };
            let hold_frames = self.frames(hold_seconds).max(2);
            let cooldown_ok = match (self.last_static_emit, self.last_static_pose) {
                (Some(last_frame), Some(last_pose)) if last_pose == pose => {
                    self.frame_index.saturating_sub(last_frame)
                        >= self.frames(STATIC_COOLDOWN_SECONDS)
                }
                (Some(last_frame), _) => {
                    self.frame_index.saturating_sub(last_frame)
                        >= self.frames(STATIC_COOLDOWN_SECONDS * 0.5)
                }
                _ => true,
            };
            if self.pose_frames >= hold_frames && cooldown_ok {
                self.last_static_emit = Some(self.frame_index);
                self.last_static_pose = Some(pose);
                self.pose_frames = 0;
                self.trail.clear();
                emitted.push(GestureDetection {
                    label: pose,
                    event: pose,
                    bbox: hand.bbox,
                    confidence: hand.confidence.clamp(0.70, 0.98),
                });
            }
        } else {
            self.current_pose = None;
            self.pose_frames = 0;
        }

        emitted
    }

    fn update_directional(
        &mut self,
        center: [f32; 2],
        hand: &HandPose,
    ) -> Option<GestureDetection> {
        let gap = self.frames(DIR_GAP_SECONDS);
        if let Some(last) = self.trail.back() {
            if self.frame_index.saturating_sub(last.frame) > gap {
                self.trail.clear();
            }
        }

        self.trail.push_back(PalmSample {
            frame: self.frame_index,
            x: center[0],
            y: center[1],
        });
        let window = self.frames(DIR_WINDOW_SECONDS);
        while let Some(front) = self.trail.front() {
            if self.frame_index.saturating_sub(front.frame) > window {
                self.trail.pop_front();
            } else {
                break;
            }
        }

        if let Some(last) = self.last_dir_emit {
            if self.frame_index.saturating_sub(last) < self.frames(DIR_COOLDOWN_SECONDS) {
                return None;
            }
        }
        if self.trail.len() < 2 {
            return None;
        }

        let first = self.trail.front()?;
        let last = self.trail.back()?;
        let net_dx = last.x - first.x;
        let net_dy = last.y - first.y;

        let (min_span, axis_ratio) = if self.trail.len() >= DIR_MIN_SAMPLES {
            (DIR_MIN_SPAN, DIR_AXIS_RATIO)
        } else {
            (DIR_FAST_MIN_SPAN, DIR_FAST_AXIS_RATIO)
        };

        let horizontal = net_dx.abs() >= min_span && net_dx.abs() >= net_dy.abs() * axis_ratio;
        let vertical = net_dy.abs() >= min_span && net_dy.abs() >= net_dx.abs() * axis_ratio;
        if !horizontal && !vertical {
            return None;
        }

        // Verify monotonic travel on the dominant axis (no oscillation/reversals).
        let mut last_sign = 0i8;
        for pair in self.trail.iter().zip(self.trail.iter().skip(1)) {
            let delta = if horizontal {
                pair.1.x - pair.0.x
            } else {
                pair.1.y - pair.0.y
            };
            if delta.abs() < DIR_STEP_EPSILON {
                continue;
            }
            let sign = if delta > 0.0 { 1 } else { -1 };
            if last_sign != 0 && sign != last_sign {
                return None;
            }
            last_sign = sign;
        }
        if last_sign == 0 {
            return None;
        }

        let label = if horizontal {
            if net_dx < 0.0 {
                "swipe_left"
            } else {
                "swipe_right"
            }
        } else if net_dy < 0.0 {
            "move_up"
        } else {
            "move_down"
        };

        self.last_dir_emit = Some(self.frame_index);
        self.trail.clear();
        let span = net_dx.abs().max(net_dy.abs());
        let confidence = (hand.confidence * 0.8 + span.min(0.4) * 0.45).clamp(0.72, 0.96);
        Some(GestureDetection {
            label,
            event: label,
            bbox: hand.bbox,
            confidence,
        })
    }
}

/// Pure geometric classifier for the 7 static hand poses from 21 normalized
/// MediaPipe landmarks.
pub fn classify_static_pose(lm: &[Landmark; 21]) -> Option<&'static str> {
    let wrist = lm[0];
    let palm_size = dist2d(wrist, lm[9]);
    if palm_size < 1e-4 {
        return None;
    }

    let index_ext = finger_extended(lm, 5, 6, 8);
    let middle_ext = finger_extended(lm, 9, 10, 12);
    let ring_ext = finger_extended(lm, 13, 14, 16);
    let pinky_ext = finger_extended(lm, 17, 18, 20);

    let index_curled = finger_curled(lm, 5, 6, 8);
    let middle_curled = finger_curled(lm, 9, 10, 12);
    let ring_curled = finger_curled(lm, 13, 14, 16);
    let pinky_curled = finger_curled(lm, 17, 18, 20);

    // 1. Open palm: all four main fingers extended.
    if index_ext && middle_ext && ring_ext && pinky_ext {
        return Some("open_palm");
    }

    // 2. Index + middle extended, ring + pinky curled:
    //    - `finger_gun` (two-finger barrel + extended thumb hammer),
    //    - `victory` (upright V-sign with tucked thumb and separated fingertips).
    if index_ext && middle_ext && ring_curled && pinky_curled {
        let thumb_ext = thumb_extended(lm, palm_size);
        let tip_gap = dist2d(lm[8], lm[12]);
        let idx_dy = lm[5][1] - lm[8][1];
        let idx_dx = (lm[8][0] - lm[5][0]).abs();
        let pointing_upward = idx_dy > palm_size * 0.25 && idx_dy > idx_dx * 0.7;
        if thumb_ext
            && dist2d(lm[4], lm[8]) > palm_size * 0.40
            && (tip_gap < palm_size * 0.55 || !pointing_upward)
        {
            return Some("finger_gun");
        }
        if !thumb_ext && pointing_upward && tip_gap >= palm_size * 0.16 {
            return Some("victory");
        }
    }

    // 3. Only index extended (middle/ring/pinky curled) -> distinguish
    //    `finger_gun` (thumb extended up/sideways) vs `pointing_up` (thumb tucked).
    if index_ext && middle_curled && ring_curled && pinky_curled {
        let thumb_ext = thumb_extended(lm, palm_size);
        let thumb_dy = lm[4][1] - lm[2][1]; // negative = up, ~0 = sideways
        if thumb_ext && thumb_dy <= palm_size * 0.35 && dist2d(lm[4], lm[8]) > palm_size * 0.50 {
            return Some("finger_gun");
        }
        let idx_dy = lm[5][1] - lm[8][1]; // positive when tip is above MCP
        let idx_dx = (lm[8][0] - lm[5][0]).abs();
        if !thumb_ext && idx_dy > palm_size * 0.25 && idx_dy > idx_dx * 0.8 {
            return Some("pointing_up");
        }
    }

    // 4. All four fingers curled -> distinguish thumbs_up, thumbs_down, closed_fist.
    if index_curled && middle_curled && ring_curled && pinky_curled {
        let thumb_ext = thumb_extended(lm, palm_size);
        let thumb_dy = lm[4][1] - lm[2][1]; // negative = up, positive = down
        let thumb_dx = (lm[4][0] - lm[2][0]).abs();

        if thumb_ext
            && thumb_dy < -palm_size * 0.35
            && thumb_dy.abs() > thumb_dx * 1.05
            && lm[4][1] < lm[3][1]
            && lm[4][1] < lm[5][1]
        {
            return Some("thumbs_up");
        }
        if thumb_ext
            && thumb_dy > palm_size * 0.35
            && thumb_dy.abs() > thumb_dx * 1.05
            && lm[4][1] > lm[3][1]
            && lm[4][1] > lm[5][1]
        {
            return Some("thumbs_down");
        }
        if !thumb_ext || thumb_dy.abs() <= palm_size * 0.45 {
            return Some("closed_fist");
        }
    }

    None
}

fn dist2d(a: Landmark, b: Landmark) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    (dx * dx + dy * dy).sqrt()
}

fn finger_extended(lm: &[Landmark; 21], mcp: usize, pip: usize, tip: usize) -> bool {
    let wrist = lm[0];
    let tip_wrist = dist2d(lm[tip], wrist);
    let pip_wrist = dist2d(lm[pip], wrist);
    let tip_mcp = dist2d(lm[tip], lm[mcp]);
    let pip_mcp = dist2d(lm[pip], lm[mcp]);
    if tip_wrist <= pip_wrist * 1.12 || tip_mcp <= pip_mcp * 1.15 {
        return false;
    }
    // Check that the finger is relatively straight at the PIP joint.
    let v1 = [lm[mcp][0] - lm[pip][0], lm[mcp][1] - lm[pip][1]];
    let v2 = [lm[tip][0] - lm[pip][0], lm[tip][1] - lm[pip][1]];
    let l1 = (v1[0] * v1[0] + v1[1] * v1[1]).sqrt();
    let l2 = (v2[0] * v2[0] + v2[1] * v2[1]).sqrt();
    if l1 < 1e-5 || l2 < 1e-5 {
        return false;
    }
    let cos_angle = (v1[0] * v2[0] + v1[1] * v2[1]) / (l1 * l2);
    cos_angle < -0.35
}

fn finger_curled(lm: &[Landmark; 21], mcp: usize, pip: usize, tip: usize) -> bool {
    if finger_extended(lm, mcp, pip, tip) {
        return false;
    }
    let wrist = lm[0];
    let tip_wrist = dist2d(lm[tip], wrist);
    let pip_wrist = dist2d(lm[pip], wrist);
    let tip_mcp = dist2d(lm[tip], lm[mcp]);
    let pip_mcp = dist2d(lm[pip], lm[mcp]);
    tip_wrist < pip_wrist * 1.15 || tip_mcp < pip_mcp * 1.20
}

fn thumb_extended(lm: &[Landmark; 21], palm_size: f32) -> bool {
    let tip_to_index_mcp = dist2d(lm[4], lm[5]);
    let tip_to_mid_mcp = dist2d(lm[4], lm[9]);
    let ip_to_mid_mcp = dist2d(lm[3], lm[9]);
    let tip_to_mcp = dist2d(lm[4], lm[2]);
    let ip_to_mcp = dist2d(lm[3], lm[2]);
    tip_to_index_mcp > palm_size * 0.44
        && tip_to_mid_mcp > ip_to_mid_mcp * 1.02
        && tip_to_mcp > ip_to_mcp * 1.02
}

fn palm_center(lm: &[Landmark; 21]) -> [f32; 2] {
    let indices = [0usize, 5, 9, 13, 17];
    let mut sx = 0.0f32;
    let mut sy = 0.0f32;
    for idx in indices {
        sx += lm[idx][0];
        sy += lm[idx][1];
    }
    [sx / indices.len() as f32, sy / indices.len() as f32]
}

/// Full ONNX MediaPipe hand detector + gesture recognizer.
pub struct HandGestureDetector {
    palm_session: ort::session::Session,
    hand_session: ort::session::Session,
    anchors: Vec<[f32; 2]>,
    tracker: HandGestureTracker,
    last_frame_had_hand: bool,
}

impl HandGestureDetector {
    pub fn new(
        palm_model: impl AsRef<Path>,
        hand_model: impl AsRef<Path>,
        fps: f32,
    ) -> Result<Self, String> {
        let environment = ort_environment()?;
        let palm_session = ort::session::Session::builder(environment)
            .map_err(|error| format!("cannot create palm ONNX session builder: {error}"))?
            .with_intra_threads(2)
            .map_err(|error| format!("cannot configure palm ONNX threads: {error}"))?
            .commit_from_file(palm_model.as_ref())
            .map_err(|error| {
                format!(
                    "cannot load palm model {}: {error}",
                    palm_model.as_ref().display()
                )
            })?;
        let hand_session = ort::session::Session::builder(environment)
            .map_err(|error| format!("cannot create handpose ONNX session builder: {error}"))?
            .with_intra_threads(2)
            .map_err(|error| format!("cannot configure handpose ONNX threads: {error}"))?
            .commit_from_file(hand_model.as_ref())
            .map_err(|error| {
                format!(
                    "cannot load handpose model {}: {error}",
                    hand_model.as_ref().display()
                )
            })?;
        Ok(Self {
            palm_session,
            hand_session,
            anchors: generate_palm_anchors(),
            tracker: HandGestureTracker::new(fps),
            last_frame_had_hand: false,
        })
    }

    /// Run palm detection -> handpose landmarks -> gesture recognition on one
    /// RGB frame.
    pub fn update(&mut self, frame: &Frame) -> Result<Vec<GestureDetection>, String> {
        let pose = self.detect_primary_hand(frame)?;
        self.last_frame_had_hand = pose.is_some();
        Ok(self.tracker.update(pose.as_ref()))
    }

    /// Returns `true` when the most recent [`Self::update`] call located a hand.
    pub fn last_frame_had_hand(&self) -> bool {
        self.last_frame_had_hand
    }

    /// Detect the highest-confidence hand and its 21 landmarks in `frame`.
    pub fn detect_primary_hand(&mut self, frame: &Frame) -> Result<Option<HandPose>, String> {
        let palms = self.detect_palms(frame)?;
        let Some(best_palm) = palms.first() else {
            return Ok(None);
        };
        self.estimate_hand_pose(frame, best_palm)
    }

    fn detect_palms(&mut self, frame: &Frame) -> Result<Vec<PalmDetection>, String> {
        let (width, height) = (frame.width as usize, frame.height as usize);
        if width == 0 || height == 0 || frame.rgb.len() != width * height * 3 {
            return Err("frame buffer size does not match its dimensions".to_string());
        }
        let (input_data, pad_x, pad_y, scale) = preprocess_palm(frame);
        let input = ort::value::Tensor::from_array((
            [1usize, PALM_INPUT_SIZE, PALM_INPUT_SIZE, 3],
            input_data,
        ))
        .map_err(|error| format!("cannot build palm input tensor: {error}"))?;

        let outputs = self
            .palm_session
            .run(ort::inputs!["input_1" => input])
            .map_err(|error| format!("palm inference failed: {error}"))?;

        let (_, regressors) = outputs
            .get("Identity")
            .ok_or_else(|| "palm model missing Identity output".to_string())?
            .try_extract_tensor::<f32>()
            .map_err(|error| format!("cannot extract palm Identity output: {error}"))?;
        let (_, scores) = outputs
            .get("Identity_1")
            .ok_or_else(|| "palm model missing Identity_1 output".to_string())?
            .try_extract_tensor::<f32>()
            .map_err(|error| format!("cannot extract palm Identity_1 output: {error}"))?;

        let num_anchors = self
            .anchors
            .len()
            .min(scores.len())
            .min(regressors.len() / 18);
        let mut candidates = Vec::new();
        let inv_input = 1.0 / PALM_INPUT_SIZE as f32;

        for idx in 0..num_anchors {
            let logit = scores[idx].clamp(-80.0, 80.0);
            let score = 1.0 / (1.0 + (-logit).exp());
            if score < PALM_SCORE_THRESHOLD {
                continue;
            }
            let base = idx * 18;
            let anchor = self.anchors[idx];
            let cx = anchor[0] + regressors[base] * inv_input;
            let cy = anchor[1] + regressors[base + 1] * inv_input;
            let w = regressors[base + 2] * inv_input;
            let h = regressors[base + 3] * inv_input;

            let x1 = (cx - w * 0.5) * scale - pad_x;
            let y1 = (cy - h * 0.5) * scale - pad_y;
            let x2 = (cx + w * 0.5) * scale - pad_x;
            let y2 = (cy + h * 0.5) * scale - pad_y;
            if x2 <= x1 || y2 <= y1 {
                continue;
            }

            let mut keypoints = [[0.0f32; 2]; 7];
            for (k, kp) in keypoints.iter_mut().enumerate() {
                let kx = (anchor[0] + regressors[base + 4 + k * 2] * inv_input) * scale - pad_x;
                let ky = (anchor[1] + regressors[base + 4 + k * 2 + 1] * inv_input) * scale - pad_y;
                *kp = [kx, ky];
            }

            candidates.push(PalmDetection {
                bbox: [x1, y1, x2, y2],
                keypoints,
                score,
            });
        }

        candidates.sort_by(|a, b| b.score.total_cmp(&a.score));
        let mut kept: Vec<PalmDetection> = Vec::new();
        for candidate in candidates {
            if kept
                .iter()
                .all(|existing| bbox_iou(existing.bbox, candidate.bbox) < PALM_NMS_THRESHOLD)
            {
                kept.push(candidate);
            }
        }
        Ok(kept)
    }

    fn estimate_hand_pose(
        &mut self,
        frame: &Frame,
        palm: &PalmDetection,
    ) -> Result<Option<HandPose>, String> {
        let p1 = palm.keypoints[0]; // palm base / wrist
        let p2 = palm.keypoints[2]; // middle finger MCP
        let mut radians = std::f32::consts::FRAC_PI_2 - (-(p2[1] - p1[1])).atan2(p2[0] - p1[0]);
        radians -= 2.0
            * std::f32::consts::PI
            * ((radians + std::f32::consts::PI) / (2.0 * std::f32::consts::PI)).floor();

        let alpha = radians.cos();
        let beta = radians.sin();
        let center_x = (palm.bbox[0] + palm.bbox[2]) * 0.5;
        let center_y = (palm.bbox[1] + palm.bbox[3]) * 0.5;

        // Rotate palm keypoints to compute the upright shifted/enlarged hand ROI
        // (exact match to OpenCV Zoo MPHandPose).
        let (mut r_min_x, mut r_min_y) = (f32::MAX, f32::MAX);
        let (mut r_max_x, mut r_max_y) = (f32::MIN, f32::MIN);
        for kp in &palm.keypoints {
            let dx = kp[0] - center_x;
            let dy = kp[1] - center_y;
            let rx = alpha * dx + beta * dy + center_x;
            let ry = -beta * dx + alpha * dy + center_y;
            r_min_x = r_min_x.min(rx);
            r_min_y = r_min_y.min(ry);
            r_max_x = r_max_x.max(rx);
            r_max_y = r_max_y.max(ry);
        }
        let rw = (r_max_x - r_min_x).max(1.0);
        let rh = (r_max_y - r_min_y).max(1.0);
        let rcx = (r_min_x + r_max_x) * 0.5;
        let rcy = (r_min_y + r_max_y) * 0.5 - 0.4 * rh;
        let crop_side = (rw * 3.0).max(rh * 3.0).max(16.0);

        // Sample 224x224 upright RGB crop directly via inverse affine bilinear mapping.
        let mut input_data = vec![0.0f32; HAND_INPUT_SIZE * HAND_INPUT_SIZE * 3];
        let inv_size = 1.0 / HAND_INPUT_SIZE as f32;
        for oy in 0..HAND_INPUT_SIZE {
            let ry = rcy + ((oy as f32 + 0.5) * inv_size - 0.5) * crop_side;
            let vy = ry - center_y;
            for ox in 0..HAND_INPUT_SIZE {
                let rx = rcx + ((ox as f32 + 0.5) * inv_size - 0.5) * crop_side;
                let vx = rx - center_x;
                let fx = alpha * vx - beta * vy + center_x;
                let fy = beta * vx + alpha * vy + center_y;
                let rgb = sample_bilinear_rgb(frame, fx, fy);
                let out_idx = (oy * HAND_INPUT_SIZE + ox) * 3;
                input_data[out_idx] = rgb[0];
                input_data[out_idx + 1] = rgb[1];
                input_data[out_idx + 2] = rgb[2];
            }
        }

        let input = ort::value::Tensor::from_array((
            [1usize, HAND_INPUT_SIZE, HAND_INPUT_SIZE, 3],
            input_data,
        ))
        .map_err(|error| format!("cannot build handpose input tensor: {error}"))?;
        let outputs = self
            .hand_session
            .run(ort::inputs!["input_1" => input])
            .map_err(|error| format!("handpose inference failed: {error}"))?;

        let (_, lm_raw) = outputs
            .get("Identity")
            .ok_or_else(|| "handpose model missing Identity output".to_string())?
            .try_extract_tensor::<f32>()
            .map_err(|error| format!("cannot extract handpose Identity: {error}"))?;
        let (_, conf_raw) = outputs
            .get("Identity_1")
            .ok_or_else(|| "handpose model missing Identity_1 output".to_string())?
            .try_extract_tensor::<f32>()
            .map_err(|error| format!("cannot extract handpose Identity_1: {error}"))?;

        let confidence = conf_raw.first().copied().unwrap_or(0.0);
        if !confidence.is_finite() || confidence < HAND_CONF_THRESHOLD || lm_raw.len() < 63 {
            return Ok(None);
        }

        let fw = frame.width as f32;
        let fh = frame.height as f32;
        let mut landmarks = [[0.0f32; 3]; 21];
        let (mut min_x, mut min_y) = (1.0f32, 1.0f32);
        let (mut max_x, mut max_y) = (0.0f32, 0.0f32);

        for (i, slot) in landmarks.iter_mut().enumerate() {
            let lx = lm_raw[i * 3];
            let ly = lm_raw[i * 3 + 1];
            let lz = lm_raw[i * 3 + 2];
            let rx = rcx + (lx * inv_size - 0.5) * crop_side;
            let ry = rcy + (ly * inv_size - 0.5) * crop_side;
            let vx = rx - center_x;
            let vy = ry - center_y;
            let nx = ((alpha * vx - beta * vy + center_x) / fw).clamp(0.0, 1.0);
            let ny = ((beta * vx + alpha * vy + center_y) / fh).clamp(0.0, 1.0);
            let nz = lz * (crop_side * inv_size) / fw;
            *slot = [nx, ny, nz];
            min_x = min_x.min(nx);
            min_y = min_y.min(ny);
            max_x = max_x.max(nx);
            max_y = max_y.max(ny);
        }

        // Pad landmark bbox slightly for clean downstream visualization.
        let pad_x = (max_x - min_x) * 0.15;
        let pad_y = (max_y - min_y) * 0.15;
        let bbox = [
            (min_x - pad_x).clamp(0.0, 1.0),
            (min_y - pad_y).clamp(0.0, 1.0),
            (max_x + pad_x).clamp(0.0, 1.0),
            (max_y + pad_y).clamp(0.0, 1.0),
        ];

        Ok(Some(HandPose {
            landmarks,
            bbox,
            confidence,
        }))
    }
}

/// Generate the exact 2016 MediaPipe Palm Detection SSD anchor centers
/// (`24x24` grid with 2 anchors/cell + `12x12` grid with 6 anchors/cell).
fn generate_palm_anchors() -> Vec<[f32; 2]> {
    let mut anchors = Vec::with_capacity(2016);
    for (grid, repeats) in [(24usize, 2usize), (12usize, 6usize)] {
        for gy in 0..grid {
            let y = (gy as f32 + 0.5) / grid as f32;
            for gx in 0..grid {
                let x = (gx as f32 + 0.5) / grid as f32;
                for _ in 0..repeats {
                    anchors.push([x, y]);
                }
            }
        }
    }
    anchors
}

/// Aspect-ratio letterbox `frame` into `[192, 192, 3]` RGB float `[0, 1]` with
/// black `(0, 0, 0)` padding, returning `(nhwc_data, pad_bias_x_px, pad_bias_y_px, scale_px)`.
fn preprocess_palm(frame: &Frame) -> (Vec<f32>, f32, f32, f32) {
    let fw = frame.width as f32;
    let fh = frame.height as f32;
    let ratio = (PALM_INPUT_SIZE as f32 / fw).min(PALM_INPUT_SIZE as f32 / fh);
    let resized_w = (fw * ratio).floor().max(1.0) as usize;
    let resized_h = (fh * ratio).floor().max(1.0) as usize;
    let pad_left = (PALM_INPUT_SIZE.saturating_sub(resized_w)) / 2;
    let pad_top = (PALM_INPUT_SIZE.saturating_sub(resized_h)) / 2;

    let mut data = vec![0.0f32; PALM_INPUT_SIZE * PALM_INPUT_SIZE * 3];
    for dy in 0..resized_h {
        let sy = ((dy as f32 + 0.5) / ratio) - 0.5;
        for dx in 0..resized_w {
            let sx = ((dx as f32 + 0.5) / ratio) - 0.5;
            let rgb = sample_bilinear_rgb(frame, sx, sy);
            let out_idx = ((dy + pad_top) * PALM_INPUT_SIZE + (dx + pad_left)) * 3;
            data[out_idx] = rgb[0];
            data[out_idx + 1] = rgb[1];
            data[out_idx + 2] = rgb[2];
        }
    }

    let pad_bias_x = (pad_left as f32 / ratio).floor();
    let pad_bias_y = (pad_top as f32 / ratio).floor();
    let scale = fw.max(fh);
    (data, pad_bias_x, pad_bias_y, scale)
}

fn sample_bilinear_rgb(frame: &Frame, x: f32, y: f32) -> [f32; 3] {
    let w = frame.width as i32;
    let h = frame.height as i32;
    if x < 0.0 || y < 0.0 || x >= w as f32 || y >= h as f32 {
        return [0.0, 0.0, 0.0];
    }
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;

    let pixel = |px: i32, py: i32| -> [f32; 3] {
        let off = ((py as usize) * (w as usize) + (px as usize)) * 3;
        [
            frame.rgb[off] as f32 / 255.0,
            frame.rgb[off + 1] as f32 / 255.0,
            frame.rgb[off + 2] as f32 / 255.0,
        ]
    };
    let p00 = pixel(x0, y0);
    let p10 = pixel(x1, y0);
    let p01 = pixel(x0, y1);
    let p11 = pixel(x1, y1);
    let w00 = (1.0 - fx) * (1.0 - fy);
    let w10 = fx * (1.0 - fy);
    let w01 = (1.0 - fx) * fy;
    let w11 = fx * fy;
    [
        p00[0] * w00 + p10[0] * w10 + p01[0] * w01 + p11[0] * w11,
        p00[1] * w00 + p10[1] * w10 + p01[1] * w01 + p11[1] * w11,
        p00[2] * w00 + p10[2] * w10 + p01[2] * w01 + p11[2] * w11,
    ]
}

fn bbox_iou(a: [f32; 4], b: [f32; 4]) -> f32 {
    let x1 = a[0].max(b[0]);
    let y1 = a[1].max(b[1]);
    let x2 = a[2].min(b[2]);
    let y2 = a[3].min(b[3]);
    let inter = (x2 - x1).max(0.0) * (y2 - y1).max(0.0);
    if inter <= 0.0 {
        return 0.0;
    }
    let area_a = (a[2] - a[0]).max(0.0) * (a[3] - a[1]).max(0.0);
    let area_b = (b[2] - b[0]).max(0.0) * (b[3] - b[1]).max(0.0);
    inter / (area_a + area_b - inter)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a synthetic upright hand centered at `(cx, cy)` with configurable
    /// finger states and thumb orientation.
    fn synthetic_hand(
        cx: f32,
        cy: f32,
        index_up: bool,
        middle_up: bool,
        ring_up: bool,
        pinky_up: bool,
        thumb_mode: &str,
    ) -> HandPose {
        let mut lm = [[0.0f32; 3]; 21];
        let s = 0.14f32; // palm scale
        lm[0] = [cx, cy + s, 0.0]; // wrist

        // Helper for fingers 1..4 (index=5..8, middle=9..12, ring=13..16, pinky=17..20)
        let set_finger =
            |lm: &mut [Landmark; 21], mcp: usize, x_off: f32, tip_spread: f32, extended: bool| {
                let mx = cx + x_off * s;
                let my = cy;
                lm[mcp] = [mx, my, 0.0];
                if extended {
                    lm[mcp + 1] = [mx + tip_spread * 0.3 * s, my - 0.45 * s, 0.0];
                    lm[mcp + 2] = [mx + tip_spread * 0.65 * s, my - 0.80 * s, 0.0];
                    lm[mcp + 3] = [mx + tip_spread * s, my - 1.15 * s, 0.0];
                } else {
                    // Curled back toward palm/wrist.
                    lm[mcp + 1] = [mx, my - 0.25 * s, 0.0];
                    lm[mcp + 2] = [mx, my + 0.10 * s, 0.0];
                    lm[mcp + 3] = [mx, my + 0.35 * s, 0.0];
                }
            };

        set_finger(&mut lm, 5, -0.35, -0.20, index_up);
        set_finger(&mut lm, 9, -0.10, 0.15, middle_up);
        set_finger(&mut lm, 13, 0.15, 0.10, ring_up);
        set_finger(&mut lm, 17, 0.38, 0.15, pinky_up);

        match thumb_mode {
            "up" => {
                // Hand rotated sideways-ish with thumb pointing straight up above index MCP.
                lm[1] = [cx - 0.35 * s, cy + 0.55 * s, 0.0];
                lm[2] = [cx - 0.50 * s, cy + 0.15 * s, 0.0];
                lm[3] = [cx - 0.55 * s, cy - 0.35 * s, 0.0];
                lm[4] = [cx - 0.55 * s, cy - 0.85 * s, 0.0];
            }
            "down" => {
                // Fist rotated so thumb points clearly downward below index MCP.
                lm[0] = [cx + 0.6 * s, cy, 0.0];
                lm[5] = [cx - 0.2 * s, cy - 0.1 * s, 0.0];
                lm[6] = [cx - 0.45 * s, cy - 0.1 * s, 0.0];
                lm[7] = [cx - 0.25 * s, cy - 0.05 * s, 0.0];
                lm[8] = [cx - 0.05 * s, cy - 0.05 * s, 0.0];
                lm[9] = [cx - 0.2 * s, cy + 0.1 * s, 0.0];
                lm[10] = [cx - 0.45 * s, cy + 0.1 * s, 0.0];
                lm[11] = [cx - 0.25 * s, cy + 0.15 * s, 0.0];
                lm[12] = [cx - 0.05 * s, cy + 0.15 * s, 0.0];
                lm[13] = [cx - 0.2 * s, cy + 0.28 * s, 0.0];
                lm[14] = [cx - 0.42 * s, cy + 0.28 * s, 0.0];
                lm[15] = [cx - 0.22 * s, cy + 0.30 * s, 0.0];
                lm[16] = [cx - 0.05 * s, cy + 0.30 * s, 0.0];
                lm[17] = [cx - 0.2 * s, cy + 0.44 * s, 0.0];
                lm[18] = [cx - 0.40 * s, cy + 0.44 * s, 0.0];
                lm[19] = [cx - 0.20 * s, cy + 0.46 * s, 0.0];
                lm[20] = [cx - 0.05 * s, cy + 0.46 * s, 0.0];

                lm[1] = [cx + 0.25 * s, cy + 0.25 * s, 0.0];
                lm[2] = [cx + 0.10 * s, cy + 0.45 * s, 0.0];
                lm[3] = [cx + 0.05 * s, cy + 0.85 * s, 0.0];
                lm[4] = [cx + 0.05 * s, cy + 1.35 * s, 0.0];
            }
            "open" => {
                lm[1] = [cx - 0.40 * s, cy + 0.65 * s, 0.0];
                lm[2] = [cx - 0.65 * s, cy + 0.30 * s, 0.0];
                lm[3] = [cx - 0.85 * s, cy - 0.05 * s, 0.0];
                lm[4] = [cx - 1.05 * s, cy - 0.35 * s, 0.0];
            }
            _ => {
                // Tucked thumb across fist.
                lm[1] = [cx - 0.30 * s, cy + 0.65 * s, 0.0];
                lm[2] = [cx - 0.35 * s, cy + 0.35 * s, 0.0];
                lm[3] = [cx - 0.20 * s, cy + 0.20 * s, 0.0];
                lm[4] = [cx - 0.05 * s, cy + 0.20 * s, 0.0];
            }
        }

        HandPose {
            landmarks: lm,
            bbox: [
                (cx - 0.15).clamp(0.0, 1.0),
                (cy - 0.20).clamp(0.0, 1.0),
                (cx + 0.15).clamp(0.0, 1.0),
                (cy + 0.20).clamp(0.0, 1.0),
            ],
            confidence: 0.92,
        }
    }

    #[test]
    fn palm_anchor_generator_produces_exact_2016_anchors() {
        let anchors = generate_palm_anchors();
        assert_eq!(anchors.len(), 2016);
        assert!((anchors[0][0] - (0.5 / 24.0)).abs() < 1e-6);
        assert!((anchors[2015][0] - (11.5 / 12.0)).abs() < 1e-6);
        assert!((anchors[2015][1] - (11.5 / 12.0)).abs() < 1e-6);
    }

    #[test]
    fn classifies_all_six_static_hand_poses_with_hold_and_cooldown() {
        let cases: &[(&str, HandPose)] = &[
            (
                "open_palm",
                synthetic_hand(0.5, 0.5, true, true, true, true, "open"),
            ),
            (
                "closed_fist",
                synthetic_hand(0.5, 0.5, false, false, false, false, "tucked"),
            ),
            (
                "thumbs_up",
                synthetic_hand(0.5, 0.5, false, false, false, false, "up"),
            ),
            (
                "thumbs_down",
                synthetic_hand(0.5, 0.5, false, false, false, false, "down"),
            ),
            (
                "pointing_up",
                synthetic_hand(0.5, 0.5, true, false, false, false, "tucked"),
            ),
            (
                "victory",
                synthetic_hand(0.5, 0.5, true, true, false, false, "tucked"),
            ),
            (
                "finger_gun",
                synthetic_hand(0.5, 0.5, true, false, false, false, "open"),
            ),
        ];

        for (expected, pose) in cases {
            assert_eq!(
                classify_static_pose(&pose.landmarks),
                Some(*expected),
                "direct classification failed for {expected}"
            );

            let mut tracker = HandGestureTracker::new(8.0);
            let mut hits = Vec::new();
            // Hold for 1.0s (8 frames at 8fps): should fire once around 0.4–0.5s (3–4 frames),
            // then cooldown (2.0s) suppresses further emissions within this window.
            for _ in 0..8 {
                hits.extend(tracker.update(Some(pose)));
            }
            assert_eq!(
                hits.len(),
                1,
                "expected exactly one held detection for {expected}, got {hits:?}"
            );
            assert_eq!(hits[0].label, *expected);
            assert_eq!(hits[0].event, *expected);
            assert!(hits[0].confidence >= 0.70);
        }
    }

    #[test]
    fn finger_gun_recognizes_sideways_pistol_and_requires_half_second_hold() {
        let cx = 0.5f32;
        let cy = 0.5f32;
        let s = 0.14f32;
        let mut lm = [[0.0f32; 3]; 21];
        // Sideways hand: wrist on the right, index pointing left, thumb pointing up,
        // middle/ring/pinky curled toward the palm.
        lm[0] = [cx + 0.6 * s, cy + 0.1 * s, 0.0];
        lm[1] = [cx + 0.25 * s, cy - 0.15 * s, 0.0];
        lm[2] = [cx + 0.10 * s, cy - 0.30 * s, 0.0];
        lm[3] = [cx + 0.05 * s, cy - 0.65 * s, 0.0];
        lm[4] = [cx + 0.05 * s, cy - 1.05 * s, 0.0];

        // Index extended straight left.
        lm[5] = [cx - 0.20 * s, cy - 0.10 * s, 0.0];
        lm[6] = [cx - 0.65 * s, cy - 0.10 * s, 0.0];
        lm[7] = [cx - 0.95 * s, cy - 0.10 * s, 0.0];
        lm[8] = [cx - 1.25 * s, cy - 0.10 * s, 0.0];

        // Middle, ring, pinky curled back toward wrist.
        for (mcp, y_off) in [(9usize, 0.10f32), (13, 0.28), (17, 0.44)] {
            lm[mcp] = [cx - 0.20 * s, cy + y_off * s, 0.0];
            lm[mcp + 1] = [cx - 0.45 * s, cy + y_off * s, 0.0];
            lm[mcp + 2] = [cx - 0.22 * s, cy + (y_off + 0.04) * s, 0.0];
            lm[mcp + 3] = [cx - 0.02 * s, cy + (y_off + 0.04) * s, 0.0];
        }

        let pistol = HandPose {
            landmarks: lm,
            bbox: [0.3, 0.3, 0.7, 0.7],
            confidence: 0.94,
        };
        assert_eq!(classify_static_pose(&pistol.landmarks), Some("finger_gun"));

        // At 8 fps, 0.5s hold = 4 frames: frames 1..=3 must not fire, frame 4 fires.
        let mut tracker = HandGestureTracker::new(8.0);
        for frame in 1..=3 {
            assert!(
                tracker.update(Some(&pistol)).is_empty(),
                "finger_gun fired too early on frame {frame}"
            );
        }
        let hits = tracker.update(Some(&pistol));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].label, "finger_gun");
        assert_eq!(hits[0].event, "finger_gun");

        // Distinct from pointing_up (tucked thumb).
        let pointing = synthetic_hand(0.5, 0.5, true, false, false, false, "tucked");
        assert_eq!(
            classify_static_pose(&pointing.landmarks),
            Some("pointing_up")
        );

        // Two-finger pistol (index + middle held together as barrel + extended thumb).
        let mut two_finger = synthetic_hand(0.5, 0.5, true, true, false, false, "open");
        // Bring index & middle fingertips close together like a two-finger gun barrel.
        two_finger.landmarks[8][0] = two_finger.landmarks[5][0];
        two_finger.landmarks[12][0] = two_finger.landmarks[9][0];
        assert_eq!(
            classify_static_pose(&two_finger.landmarks),
            Some("finger_gun")
        );
    }

    #[test]
    fn recognizes_all_four_directional_hand_gestures() {
        let run_sweep = |coords: &[(f32, f32)]| -> Vec<GestureDetection> {
            let mut tracker = HandGestureTracker::new(8.0);
            let mut hits = Vec::new();
            for &(x, y) in coords {
                let pose = synthetic_hand(x, y, true, true, true, true, "open");
                hits.extend(tracker.update(Some(&pose)));
            }
            hits
        };

        let left = run_sweep(&[(0.70, 0.50), (0.60, 0.50), (0.50, 0.50), (0.40, 0.50)]);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].label, "swipe_left");

        let right = run_sweep(&[(0.30, 0.50), (0.40, 0.50), (0.50, 0.50), (0.60, 0.50)]);
        assert_eq!(right.len(), 1);
        assert_eq!(right[0].label, "swipe_right");

        let up = run_sweep(&[(0.50, 0.70), (0.50, 0.60), (0.50, 0.50), (0.50, 0.40)]);
        assert_eq!(up.len(), 1);
        assert_eq!(up[0].label, "move_up");

        let down = run_sweep(&[(0.50, 0.30), (0.50, 0.40), (0.50, 0.50), (0.50, 0.60)]);
        assert_eq!(down.len(), 1);
        assert_eq!(down[0].label, "move_down");
    }

    #[test]
    fn rejects_short_holds_and_random_jitter() {
        let mut tracker = HandGestureTracker::new(8.0);
        let open = synthetic_hand(0.5, 0.5, true, true, true, true, "open");
        let fist = synthetic_hand(0.5, 0.5, false, false, false, false, "tucked");

        // Alternating every 2 frames (< 0.4s hold = 3 frames at 8fps): never emits.
        for cycle in 0..6 {
            let pose = if cycle % 2 == 0 { &open } else { &fist };
            assert!(tracker.update(Some(pose)).is_empty());
            assert!(tracker.update(Some(pose)).is_empty());
        }

        // Random back-and-forth jitter with no clear monotonic swipe: never emits.
        let mut jitter_tracker = HandGestureTracker::new(8.0);
        let jitter = [
            (0.50, 0.50),
            (0.58, 0.52),
            (0.46, 0.48),
            (0.60, 0.54),
            (0.45, 0.49),
            (0.56, 0.51),
        ];
        for (i, &(x, y)) in jitter.iter().enumerate() {
            // Unrecognized partial hand (only ring finger extended) so static poses stay None.
            let pose = synthetic_hand(x, y, false, false, true, false, "tucked");
            let hits = jitter_tracker.update(Some(&pose));
            assert!(hits.is_empty(), "jitter step {i} emitted {hits:?}");
        }
    }

    #[test]
    fn cross_guard_prevents_back_to_back_static_and_directional_fire() {
        // At 4 fps: hold_frames = 3 (0.65s), cross_guard = 1-2 frames (0.35s).
        let mut tracker = HandGestureTracker::new(4.0);
        let thumbs_down = synthetic_hand(0.5, 0.5, false, false, false, false, "down");
        assert!(tracker.update(Some(&thumbs_down)).is_empty());
        assert!(tracker.update(Some(&thumbs_down)).is_empty());
        let first = tracker.update(Some(&thumbs_down));
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].label, "thumbs_down");

        // Immediately dropping the hand downward within 0.35s guard must NOT fire move_down.
        let drop1 = synthetic_hand(0.5, 0.72, false, false, false, false, "down");
        assert!(tracker.update(Some(&drop1)).is_empty());

        // Directional swipe at 4 fps still works cleanly when not guarded.
        let mut swipe_tracker = HandGestureTracker::new(4.0);
        let mut hits = Vec::new();
        for x in [0.25f32, 0.40, 0.55] {
            let pose = synthetic_hand(x, 0.5, true, true, true, true, "open");
            hits.extend(swipe_tracker.update(Some(&pose)));
        }
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].label, "swipe_right");
        // Holding open_palm immediately after swipe within guard must NOT emit open_palm yet.
        let steady = synthetic_hand(0.55, 0.5, true, true, true, true, "open");
        assert!(swipe_tracker.update(Some(&steady)).is_empty());
    }

    #[test]
    fn recognizes_fast_two_sample_swipe_at_4fps_without_triggering_on_small_twitch() {
        let mut tracker = HandGestureTracker::new(4.0);
        // Small 2-frame horizontal shift (0.10 < 0.18) must NOT trigger.
        let p0 = synthetic_hand(0.50, 0.50, true, true, true, true, "open");
        let p1 = synthetic_hand(0.40, 0.50, true, true, true, true, "open");
        assert!(tracker.update(Some(&p0)).is_empty());
        assert!(tracker.update(Some(&p1)).is_empty());

        // Crisp 2-frame swipe across frame (0.23 >= 0.18) fires immediately.
        let mut left_tracker = HandGestureTracker::new(4.0);
        let l0 = synthetic_hand(0.65, 0.50, true, true, true, true, "open");
        let l1 = synthetic_hand(0.42, 0.50, true, true, true, true, "open");
        assert!(left_tracker.update(Some(&l0)).is_empty());
        let left_hits = left_tracker.update(Some(&l1));
        assert_eq!(left_hits.len(), 1);
        assert_eq!(left_hits[0].label, "swipe_left");

        let mut right_tracker = HandGestureTracker::new(4.0);
        let r0 = synthetic_hand(0.35, 0.50, true, true, true, true, "open");
        let r1 = synthetic_hand(0.58, 0.50, true, true, true, true, "open");
        assert!(right_tracker.update(Some(&r0)).is_empty());
        let right_hits = right_tracker.update(Some(&r1));
        assert_eq!(right_hits.len(), 1);
        assert_eq!(right_hits[0].label, "swipe_right");
    }
}
