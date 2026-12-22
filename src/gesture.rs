// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

//! Lightweight motion & luminance heuristics for human attention and privacy
//! gestures (`wave` and `cover_lens`).
//!
//! No extra ML model is required: consecutive frames are reduced to a small
//! 32×18 luminance grid:
//! - `cover_lens` triggers when the frame stays dark and flat (hand/finger over
//!   the camera lens: low mean luminance and very low spatial variance) for
//!   ~0.5 s.
//! - `wave` triggers when the centroid of a moving region oscillates left-right
//!   several times within a short window.
//!
//! Whole-frame changes (camera shake, lights switching), tiny micro-motion,
//! vertical stand/sit motion, and linear pans are ignored. Directional gestures
//! (`swipe_left`/`swipe_right`, etc.) are intentionally deferred to a future
//! ONNX hand-landmark detector (see `docs/ROADMAP.md` and
//! `docs/TECHNICAL-ASSESSMENT.md` APP-11).

use crate::capture::Frame;
use std::collections::VecDeque;

const GRID_W: usize = 32;
const GRID_H: usize = 18;
const DIFF_THRESHOLD: i16 = 22;
const MIN_MOTION_CELLS: usize = 6;
const MAX_MOTION_FRACTION: f32 = 0.40;
const MIN_WAVE_SPAN: f32 = 0.12;
const MIN_REVERSALS: usize = 3;
const MIN_SAMPLES: usize = 6;
const WINDOW_SECONDS: f32 = 1.6;
const GAP_SECONDS: f32 = 0.45;
const COOLDOWN_SECONDS: f32 = 2.0;

// Calibrated against real laptop webcam measurements (open room: mean ~117-207,
// var ~1970-4390; palm/finger over lens: mean ~2.6-3.2, var ~4.0-5.3).
const COVER_MAX_MEAN_LUMA: f32 = 28.0;
const COVER_MAX_VARIANCE: f32 = 120.0;
const COVER_HOLD_SECONDS: f32 = 0.5;
const COVER_COOLDOWN_SECONDS: f32 = 3.0;
const COVER_CONFIDENCE: f32 = 0.90;

#[derive(Clone, Debug, PartialEq)]
pub struct GestureDetection {
    pub label: &'static str,
    pub event: &'static str,
    pub bbox: [f32; 4],
    pub confidence: f32,
}

#[derive(Clone, Debug)]
struct Sample {
    frame: u64,
    x: f32,
    y: f32,
    motion_fraction: f32,
}

pub struct WaveDetector {
    fps: f32,
    prev_grid: Option<Vec<u8>>,
    samples: VecDeque<Sample>,
    frame_index: u64,
    last_emit: Option<u64>,
    dark_frames: u64,
    last_cover_emit: Option<u64>,
}

impl WaveDetector {
    pub fn new(fps: f32) -> Self {
        Self {
            fps: fps.max(1.0),
            prev_grid: None,
            samples: VecDeque::new(),
            frame_index: 0,
            last_emit: None,
            dark_frames: 0,
            last_cover_emit: None,
        }
    }

    fn frames(&self, seconds: f32) -> u64 {
        (self.fps * seconds).round().max(1.0) as u64
    }

    /// Feed the next frame; returns a gesture detection (`cover_lens` or
    /// `wave`) when recognised.
    pub fn update(&mut self, frame: &Frame) -> Option<GestureDetection> {
        self.frame_index += 1;
        let valid_rgb = frame.width > 0
            && frame.height > 0
            && frame.rgb.len() >= (frame.width as usize) * (frame.height as usize) * 3;
        let grid = grid_luma(frame);

        if valid_rgb {
            let (mean_luma, variance) = grid_luma_stats(&grid);
            if mean_luma <= COVER_MAX_MEAN_LUMA && variance <= COVER_MAX_VARIANCE {
                self.dark_frames += 1;
                self.samples.clear();
                self.prev_grid = Some(grid);
                let hold_met = self.dark_frames >= self.frames(COVER_HOLD_SECONDS);
                let cooldown_ok = self.last_cover_emit.is_none_or(|last| {
                    self.frame_index.saturating_sub(last) >= self.frames(COVER_COOLDOWN_SECONDS)
                });
                if hold_met && cooldown_ok {
                    self.last_cover_emit = Some(self.frame_index);
                    self.dark_frames = 0;
                    return Some(GestureDetection {
                        label: "cover_lens",
                        event: "cover_lens",
                        bbox: [0.0, 0.0, 1.0, 1.0],
                        confidence: COVER_CONFIDENCE,
                    });
                }
                return None;
            }
            self.dark_frames = 0;
        }

        let previous = match &self.prev_grid {
            Some(previous) => previous.clone(),
            None => {
                self.prev_grid = Some(grid);
                return None;
            }
        };
        self.prev_grid = Some(grid.clone());

        if grid.len() != previous.len() {
            self.samples.clear();
            return None;
        }

        let total_cells = (GRID_W * GRID_H) as f32;
        let mut motion_cells = 0usize;
        let mut min_x = GRID_W;
        let mut max_x = 0usize;
        let mut min_y = GRID_H;
        let mut max_y = 0usize;
        let mut sum_x = 0.0f32;
        let mut sum_y = 0.0f32;
        for (index, (current, old)) in grid.iter().zip(previous.iter()).enumerate() {
            if (*current as i16 - *old as i16).abs() <= DIFF_THRESHOLD {
                continue;
            }
            let gx = index % GRID_W;
            let gy = index / GRID_W;
            motion_cells += 1;
            min_x = min_x.min(gx);
            max_x = max_x.max(gx);
            min_y = min_y.min(gy);
            max_y = max_y.max(gy);
            sum_x += (gx as f32 + 0.5) / GRID_W as f32;
            sum_y += (gy as f32 + 0.5) / GRID_H as f32;
        }

        let fraction = motion_cells as f32 / total_cells;
        if motion_cells < MIN_MOTION_CELLS {
            if let Some(last) = self.samples.back() {
                if self.frame_index.saturating_sub(last.frame) > self.frames(GAP_SECONDS) {
                    self.samples.clear();
                }
            }
            return None;
        }
        if fraction > MAX_MOTION_FRACTION {
            // Camera shake or lighting change: not a hand gesture.
            self.samples.clear();
            return None;
        }

        let cx = sum_x / motion_cells as f32;
        let cy = sum_y / motion_cells as f32;
        self.samples.push_back(Sample {
            frame: self.frame_index,
            x: cx,
            y: cy,
            motion_fraction: fraction,
        });
        let window = self.frames(WINDOW_SECONDS);
        while let Some(front) = self.samples.front() {
            if self.frame_index.saturating_sub(front.frame) > window {
                self.samples.pop_front();
            } else {
                break;
            }
        }

        if let Some(last_emit) = self.last_emit {
            if self.frame_index.saturating_sub(last_emit) < self.frames(COOLDOWN_SECONDS) {
                return None;
            }
        }
        if self.samples.len() < MIN_SAMPLES {
            return None;
        }

        let (min_cx, max_cx, min_cy, max_cy) = self.samples.iter().fold(
            (f32::MAX, f32::MIN, f32::MAX, f32::MIN),
            |(min_x, max_x, min_y, max_y), sample| {
                (
                    min_x.min(sample.x),
                    max_x.max(sample.x),
                    min_y.min(sample.y),
                    max_y.max(sample.y),
                )
            },
        );
        let span_x = max_cx - min_cx;
        let span_y = max_cy - min_cy;
        if span_x < MIN_WAVE_SPAN || span_y > 0.6 || span_x <= span_y * 1.2 {
            return None;
        }

        let mut reversals = 0usize;
        let mut last_sign = 0i8;
        for pair in self.samples.iter().zip(self.samples.iter().skip(1)) {
            let dx = pair.1.x - pair.0.x;
            if dx.abs() < 0.004 {
                continue;
            }
            let sign = if dx > 0.0 { 1 } else { -1 };
            if last_sign != 0 && sign != last_sign {
                reversals += 1;
            }
            last_sign = sign;
        }
        if reversals < MIN_REVERSALS {
            return None;
        }

        let avg_motion_fraction = self
            .samples
            .iter()
            .map(|sample| sample.motion_fraction)
            .sum::<f32>()
            / self.samples.len() as f32;
        let bbox = expanded_bbox(min_x, max_x, min_y, max_y);
        let bbox_area = (bbox[2] - bbox[0]) * (bbox[3] - bbox[1]);
        let area_score = ((avg_motion_fraction / 0.08).min(1.0) * 0.6
            + (bbox_area / 0.18).min(1.0) * 0.4)
            .clamp(0.0, 1.0);
        let confidence =
            (0.48 + 0.28 * area_score + 0.03 * (reversals.min(6) as f32) + 0.25 * span_x.min(0.4))
                .clamp(0.50, 0.95);
        self.last_emit = Some(self.frame_index);
        self.samples.clear();
        Some(GestureDetection {
            label: "wave",
            event: "wave",
            bbox,
            confidence,
        })
    }
}

fn grid_luma_stats(grid: &[u8]) -> (f32, f32) {
    if grid.is_empty() {
        return (0.0, 0.0);
    }
    let count = grid.len() as f32;
    let mean = grid.iter().map(|&v| v as f32).sum::<f32>() / count;
    let variance = grid
        .iter()
        .map(|&v| {
            let diff = v as f32 - mean;
            diff * diff
        })
        .sum::<f32>()
        / count;
    (mean, variance)
}

fn expanded_bbox(min_x: usize, max_x: usize, min_y: usize, max_y: usize) -> [f32; 4] {
    let mut x1 = min_x as f32 / GRID_W as f32;
    let mut y1 = min_y as f32 / GRID_H as f32;
    let mut x2 = (max_x + 1) as f32 / GRID_W as f32;
    let mut y2 = (max_y + 1) as f32 / GRID_H as f32;
    let min_width = 0.08;
    let min_height = 0.10;
    if x2 - x1 < min_width {
        let center = (x1 + x2) / 2.0;
        x1 = (center - min_width / 2.0).max(0.0);
        x2 = (center + min_width / 2.0).min(1.0);
    }
    if y2 - y1 < min_height {
        let center = (y1 + y2) / 2.0;
        y1 = (center - min_height / 2.0).max(0.0);
        y2 = (center + min_height / 2.0).min(1.0);
    }
    [x1, y1, x2, y2]
}

fn grid_luma(frame: &Frame) -> Vec<u8> {
    let width = frame.width as usize;
    let height = frame.height as usize;
    let mut grid = vec![0u8; GRID_W * GRID_H];
    if width == 0 || height == 0 || frame.rgb.len() < width * height * 3 {
        return grid;
    }
    let luma_at = |x: usize, y: usize| -> u8 {
        let offset = (y * width + x) * 3;
        let r = frame.rgb[offset] as u32;
        let g = frame.rgb[offset + 1] as u32;
        let b = frame.rgb[offset + 2] as u32;
        ((77 * r + 150 * g + 29 * b) >> 8) as u8
    };
    for gy in 0..GRID_H {
        let y0 = gy * height / GRID_H;
        let y1 = ((gy + 1) * height / GRID_H).max(y0 + 1).min(height);
        for gx in 0..GRID_W {
            let x0 = gx * width / GRID_W;
            let x1 = ((gx + 1) * width / GRID_W).max(x0 + 1).min(width);
            let mid_x = (x0 + x1) / 2;
            let mid_y = (y0 + y1) / 2;
            let sum = luma_at(x0, y0) as u32
                + luma_at(mid_x, y0) as u32
                + luma_at(x1 - 1, y0) as u32
                + luma_at(x0, mid_y) as u32
                + luma_at(mid_x, mid_y) as u32
                + luma_at(x1 - 1, mid_y) as u32
                + luma_at(x0, y1 - 1) as u32
                + luma_at(mid_x, y1 - 1) as u32
                + luma_at(x1 - 1, y1 - 1) as u32;
            grid[gy * GRID_W + gx] = (sum / 9) as u8;
        }
    }
    grid
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn frame_with_sized_block(seq: u64, cx: f32, cy: f32, block_w: usize, block_h: usize) -> Frame {
        let (width, height) = (160usize, 90usize);
        let mut rgb = vec![40u8; width * height * 3];
        let x0 = ((cx * width as f32) as isize - block_w as isize / 2).max(0) as usize;
        let y0 = ((cy * height as f32) as isize - block_h as isize / 2).max(0) as usize;
        let x0 = x0.min(width - block_w);
        let y0 = y0.min(height - block_h);
        for y in y0..y0 + block_h {
            for x in x0..x0 + block_w {
                let offset = (y * width + x) * 3;
                rgb[offset] = 230;
                rgb[offset + 1] = 230;
                rgb[offset + 2] = 230;
            }
        }
        Frame {
            width: width as u32,
            height: height as u32,
            rgb,
            seq,
            capture_ts: Utc::now(),
        }
    }

    fn frame_with_block(seq: u64, cx: f32, cy: f32) -> Frame {
        frame_with_sized_block(seq, cx, cy, 24, 24)
    }

    fn frame_solid(seq: u64, value: u8) -> Frame {
        let (width, height) = (160usize, 90usize);
        Frame {
            width: width as u32,
            height: height as u32,
            rgb: vec![value; width * height * 3],
            seq,
            capture_ts: Utc::now(),
        }
    }

    #[test]
    fn periodic_left_right_wave_is_detected() {
        let mut detector = WaveDetector::new(8.0);
        let mut detected = Vec::new();
        for index in 0..33u32 {
            let t = index as f32 / 8.0;
            let cx = 0.5 + 0.22 * (2.0 * std::f32::consts::PI * 2.0 * t).sin();
            if let Some(hit) = detector.update(&frame_with_block(index as u64 + 1, cx, 0.45)) {
                detected.push(hit);
            }
        }
        assert!(!detected.is_empty(), "wave should be detected");
        for hit in &detected {
            assert_eq!(hit.label, "wave");
            assert_eq!(hit.event, "wave");
            assert!(hit.confidence >= 0.7, "confidence {}", hit.confidence);
            assert!(hit.bbox[0] >= 0.0 && hit.bbox[2] <= 1.0);
            assert!(hit.bbox[0] < hit.bbox[2] && hit.bbox[1] < hit.bbox[3]);
        }
    }

    #[test]
    fn static_scene_and_linear_pan_are_not_waves() {
        let mut detector = WaveDetector::new(8.0);
        for index in 0..24u64 {
            assert!(detector
                .update(&frame_with_block(index + 1, 0.5, 0.5))
                .is_none());
        }
        for index in 0..25u64 {
            let cx = 0.15 + 0.7 * (index as f32 / 24.0);
            assert!(detector
                .update(&frame_with_block(index + 25, cx, 0.5))
                .is_none());
        }
    }

    #[test]
    fn whole_frame_flicker_is_ignored() {
        let mut detector = WaveDetector::new(8.0);
        for index in 0..24u64 {
            let value = if index % 2 == 0 { 40 } else { 230 };
            assert!(detector.update(&frame_solid(index + 1, value)).is_none());
        }
    }

    #[test]
    fn tiny_micro_motion_is_rejected() {
        // A 5x5 pixel block lights up only ~1-2 grid cells per move (< MIN_MOTION_CELLS),
        // simulating keyboard finger motion or sensor noise.
        let mut detector = WaveDetector::new(8.0);
        for index in 0..33u32 {
            let t = index as f32 / 8.0;
            let cx = 0.5 + 0.22 * (2.0 * std::f32::consts::PI * 2.0 * t).sin();
            assert!(
                detector
                    .update(&frame_with_sized_block(index as u64 + 1, cx, 0.75, 5, 5))
                    .is_none(),
                "micro-motion below MIN_MOTION_CELLS should not emit a wave"
            );
        }
    }

    #[test]
    fn confidence_scales_with_motion_area() {
        let run_for_size = |w: usize, h: usize| -> GestureDetection {
            let mut detector = WaveDetector::new(8.0);
            for index in 0..33u32 {
                let t = index as f32 / 8.0;
                let cx = 0.5 + 0.20 * (2.0 * std::f32::consts::PI * 2.0 * t).sin();
                if let Some(hit) =
                    detector.update(&frame_with_sized_block(index as u64 + 1, cx, 0.5, w, h))
                {
                    return hit;
                }
            }
            panic!("expected wave detection for block {w}x{h}");
        };

        let small = run_for_size(12, 12);
        let large = run_for_size(40, 40);
        assert!(
            large.confidence > small.confidence,
            "expected larger motion area ({:.3}) to score higher than smaller ({:.3})",
            large.confidence,
            small.confidence
        );
        assert!(
            small.confidence < 0.85,
            "small motion should not saturate near 0.95 (got {:.3})",
            small.confidence
        );
        assert!(
            large.confidence >= 0.80,
            "large hand-sized wave should score high (got {:.3})",
            large.confidence
        );
    }

    #[test]
    fn vertical_stand_sit_motion_is_not_a_wave() {
        // Large vertical movement (standing up / sitting down) with smaller
        // horizontal wobble must be rejected by the horizontal-dominance guard.
        let mut detector = WaveDetector::new(8.0);
        for index in 0..33u32 {
            let t = index as f32 / 8.0;
            let cx = 0.5 + 0.08 * (2.0 * std::f32::consts::PI * 2.0 * t).sin();
            let cy = 0.5 + 0.20 * (2.0 * std::f32::consts::PI * 1.5 * t).sin();
            assert!(
                detector
                    .update(&frame_with_sized_block(index as u64 + 1, cx, cy, 32, 32))
                    .is_none(),
                "vertical-dominant motion should not be classified as a wave"
            );
        }
    }

    #[test]
    fn cover_lens_triggers_on_sustained_dark_flat_frames_and_respects_cooldown() {
        let mut detector = WaveDetector::new(8.0);
        let mut hits = Vec::new();
        // Normal room (luma=120) must never trigger cover_lens.
        for seq in 1..=16u64 {
            assert!(detector.update(&frame_solid(seq, 120)).is_none());
        }
        // Dark flat lens cover (luma=6) held for 2.0s (16 frames at 8fps):
        // triggers once at 0.5s (4 frames), then cooldown (3.0s) suppresses repeat.
        for seq in 17..=32u64 {
            if let Some(hit) = detector.update(&frame_solid(seq, 6)) {
                hits.push(hit);
            }
        }
        assert_eq!(hits.len(), 1, "expected exactly one cover_lens hit");
        assert_eq!(hits[0].label, "cover_lens");
        assert_eq!(hits[0].event, "cover_lens");
        assert!((hits[0].confidence - 0.90).abs() < 1e-6);
        assert_eq!(hits[0].bbox, [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn cover_lens_does_not_trigger_in_normal_room_or_brief_dark_flash() {
        let mut detector = WaveDetector::new(8.0);
        // Textured room with a bright block on dark background (high variance): no cover_lens.
        for seq in 1..=20u64 {
            assert!(detector.update(&frame_with_block(seq, 0.5, 0.5)).is_none());
        }
        // Brief 2-frame (~0.25s) dark flash followed by normal lighting: below 0.5s hold.
        for seq in 21..=22u64 {
            assert!(detector.update(&frame_solid(seq, 5)).is_none());
        }
        for seq in 23..=32u64 {
            assert!(detector.update(&frame_solid(seq, 120)).is_none());
        }
    }
}
