// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

//! Minimal multi-object tracker: greedy IoU matching with stable track IDs,
//! `appear` / throttled `track_update` / `disappear` lifecycle events.

use crate::detector::Detection;
use chrono::{DateTime, Duration, Utc};

const DEFAULT_UPDATE_INTERVAL_SECS: i64 = 10;
const STATIONARY_IOU_THRESHOLD: f32 = 0.85;
const STATIONARY_DELTA_THRESHOLD: f32 = 0.05;

#[derive(Clone, Debug)]
struct Track {
    id: u64,
    label: String,
    bbox: [f32; 4],
    last_score: f32,
    last_emitted_bbox: [f32; 4],
    last_emitted_at: DateTime<Utc>,
    missed: u32,
}

#[derive(Clone, Debug)]
pub struct TrackedDetection {
    pub detection: Detection,
    pub track_id: u64,
    pub event: &'static str,
}

pub struct Tracker {
    next_id: u64,
    max_age: u32,
    min_iou: f32,
    update_interval: Duration,
    tracks: Vec<Track>,
}

impl Default for Tracker {
    fn default() -> Self {
        Self::new()
    }
}

impl Tracker {
    pub fn new() -> Self {
        Self::with_update_interval_secs(DEFAULT_UPDATE_INTERVAL_SECS as u64)
    }

    pub fn with_update_interval_secs(seconds: u64) -> Self {
        Self {
            next_id: 1,
            max_age: 5,
            min_iou: 0.3,
            update_interval: Duration::seconds(seconds.max(1) as i64),
            tracks: Vec::new(),
        }
    }

    pub fn update(&mut self, detections: Vec<Detection>) -> Vec<TrackedDetection> {
        self.update_at(detections, Utc::now())
    }

    pub fn update_at(
        &mut self,
        detections: Vec<Detection>,
        now: DateTime<Utc>,
    ) -> Vec<TrackedDetection> {
        let mut results = Vec::with_capacity(detections.len());
        let mut matched_tracks = vec![false; self.tracks.len()];

        for detection in detections {
            let best = self
                .tracks
                .iter()
                .enumerate()
                .filter(|(index, track)| !matched_tracks[*index] && track.label == detection.label)
                .map(|(index, track)| (index, iou(track.bbox, detection.bbox)))
                .filter(|(_, overlap)| *overlap >= self.min_iou)
                .max_by(|(_, left), (_, right)| {
                    left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal)
                });

            if let Some((index, _)) = best {
                matched_tracks[index] = true;
                let track = &mut self.tracks[index];
                track.bbox = detection.bbox;
                track.last_score = detection.score;
                track.missed = 0;

                let moved = bbox_moved_significantly(track.last_emitted_bbox, detection.bbox);
                let interval_elapsed =
                    now.signed_duration_since(track.last_emitted_at) >= self.update_interval;
                if moved || interval_elapsed {
                    track.last_emitted_bbox = detection.bbox;
                    track.last_emitted_at = now;
                    results.push(TrackedDetection {
                        detection,
                        track_id: track.id,
                        event: "track_update",
                    });
                }
            } else {
                let id = self.next_id;
                self.next_id += 1;
                self.tracks.push(Track {
                    id,
                    label: detection.label.clone(),
                    bbox: detection.bbox,
                    last_score: detection.score,
                    last_emitted_bbox: detection.bbox,
                    last_emitted_at: now,
                    missed: 0,
                });
                matched_tracks.push(true);
                results.push(TrackedDetection {
                    detection,
                    track_id: id,
                    event: "appear",
                });
            }
        }

        let mut kept = Vec::with_capacity(self.tracks.len());
        for (index, mut track) in self.tracks.drain(..).enumerate() {
            if !matched_tracks[index] {
                track.missed += 1;
            }
            if track.missed > self.max_age {
                results.push(TrackedDetection {
                    detection: Detection {
                        label: track.label,
                        score: track.last_score,
                        bbox: track.bbox,
                    },
                    track_id: track.id,
                    event: "disappear",
                });
            } else {
                kept.push(track);
            }
        }
        self.tracks = kept;
        results
    }
}

fn bbox_moved_significantly(previous: [f32; 4], current: [f32; 4]) -> bool {
    if iou(previous, current) < STATIONARY_IOU_THRESHOLD {
        return true;
    }
    previous
        .iter()
        .zip(current.iter())
        .any(|(left, right)| (left - right).abs() >= STATIONARY_DELTA_THRESHOLD)
}

fn iou(left: [f32; 4], right: [f32; 4]) -> f32 {
    let x1 = left[0].max(right[0]);
    let y1 = left[1].max(right[1]);
    let x2 = left[2].min(right[2]);
    let y2 = left[3].min(right[3]);
    let intersection = (x2 - x1).max(0.0) * (y2 - y1).max(0.0);
    if intersection <= 0.0 {
        return 0.0;
    }
    let left_area = (left[2] - left[0]).max(0.0) * (left[3] - left[1]).max(0.0);
    let right_area = (right[2] - right[0]).max(0.0) * (right[3] - right[1]).max(0.0);
    intersection / (left_area + right_area - intersection)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detection(label: &str, bbox: [f32; 4]) -> Detection {
        Detection {
            label: label.to_string(),
            score: 0.9,
            bbox,
        }
    }

    #[test]
    fn same_object_keeps_track_id() {
        let mut tracker = Tracker::new();
        let first = tracker.update(vec![detection("person", [0.1, 0.1, 0.3, 0.5])]);
        let second = tracker.update(vec![detection("person", [0.12, 0.1, 0.32, 0.5])]);
        assert_eq!(first[0].event, "appear");
        assert_eq!(second[0].event, "track_update");
        assert_eq!(first[0].track_id, second[0].track_id);
    }

    #[test]
    fn new_object_gets_new_track_id() {
        let mut tracker = Tracker::new();
        let first = tracker.update(vec![detection("person", [0.1, 0.1, 0.3, 0.5])]);
        let second = tracker.update(vec![
            detection("person", [0.12, 0.1, 0.32, 0.5]),
            detection("car", [0.6, 0.5, 0.9, 0.8]),
        ]);
        assert_eq!(second.len(), 2);
        assert_ne!(first[0].track_id, second[1].track_id);
    }

    #[test]
    fn stationary_track_updates_are_throttled_until_interval_or_motion() {
        let mut tracker = Tracker::new();
        let t0 = Utc::now();
        let first = tracker.update_at(vec![detection("person", [0.2, 0.2, 0.8, 0.9])], t0);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].event, "appear");

        // Almost identical bbox 1s later: suppressed by throttle.
        let jitter = tracker.update_at(
            vec![detection("person", [0.202, 0.201, 0.799, 0.901])],
            t0 + Duration::seconds(1),
        );
        assert!(jitter.is_empty(), "stationary jitter should be throttled");

        // After 10s heartbeat interval: stationary update is emitted.
        let heartbeat = tracker.update_at(
            vec![detection("person", [0.201, 0.200, 0.800, 0.900])],
            t0 + Duration::seconds(10),
        );
        assert_eq!(heartbeat.len(), 1);
        assert_eq!(heartbeat[0].event, "track_update");
        assert_eq!(heartbeat[0].track_id, first[0].track_id);

        // Significant motion 1s later: emitted immediately.
        let moved = tracker.update_at(
            vec![detection("person", [0.30, 0.20, 0.90, 0.90])],
            t0 + Duration::seconds(11),
        );
        assert_eq!(moved.len(), 1);
        assert_eq!(moved[0].event, "track_update");
        assert_eq!(moved[0].track_id, first[0].track_id);
    }

    #[test]
    fn missing_track_emits_disappear_after_max_age_and_new_id_on_return() {
        let mut tracker = Tracker::new();
        let t0 = Utc::now();
        let appear = tracker.update_at(vec![detection("person", [0.2, 0.2, 0.8, 0.9])], t0);
        assert_eq!(appear.len(), 1);
        let original_id = appear[0].track_id;

        // First `max_age` (5) missed frames keep the track alive without emitting disappear.
        for step in 1..=5 {
            let empty = tracker.update_at(Vec::new(), t0 + Duration::seconds(step));
            assert!(
                empty.is_empty(),
                "should not disappear on missed frame {step}"
            );
        }

        // Frame 6 exceeds max_age -> emits disappear with original track_id.
        let gone = tracker.update_at(Vec::new(), t0 + Duration::seconds(6));
        assert_eq!(gone.len(), 1);
        assert_eq!(gone[0].event, "disappear");
        assert_eq!(gone[0].track_id, original_id);
        assert_eq!(gone[0].detection.label, "person");

        // Returning later creates a new track_id with appear.
        let returned = tracker.update_at(
            vec![detection("person", [0.2, 0.2, 0.8, 0.9])],
            t0 + Duration::seconds(7),
        );
        assert_eq!(returned.len(), 1);
        assert_eq!(returned[0].event, "appear");
        assert_ne!(returned[0].track_id, original_id);
    }
}
