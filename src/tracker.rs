// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

//! Minimal multi-object tracker: greedy IoU matching with stable track IDs.

use crate::detector::Detection;

#[derive(Clone, Debug)]
struct Track {
    id: u64,
    label: String,
    bbox: [f32; 4],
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
    tracks: Vec<Track>,
}

impl Default for Tracker {
    fn default() -> Self {
        Self::new()
    }
}

impl Tracker {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            max_age: 5,
            min_iou: 0.3,
            tracks: Vec::new(),
        }
    }

    pub fn update(&mut self, detections: Vec<Detection>) -> Vec<TrackedDetection> {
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

            let (track_id, event) = if let Some((index, _)) = best {
                matched_tracks[index] = true;
                let track = &mut self.tracks[index];
                track.bbox = detection.bbox;
                track.missed = 0;
                (track.id, "track_update")
            } else {
                let id = self.next_id;
                self.next_id += 1;
                self.tracks.push(Track {
                    id,
                    label: detection.label.clone(),
                    bbox: detection.bbox,
                    missed: 0,
                });
                matched_tracks.push(true);
                (id, "appear")
            };

            results.push(TrackedDetection {
                detection,
                track_id,
                event,
            });
        }

        for (index, track) in self.tracks.iter_mut().enumerate() {
            if !matched_tracks[index] {
                track.missed += 1;
            }
        }
        self.tracks.retain(|track| track.missed <= self.max_age);
        results
    }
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
}
