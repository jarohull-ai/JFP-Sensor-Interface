// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

//! Object detectors: YOLOv8n via ONNX Runtime and a zero-model motion fallback.

use crate::capture::Frame;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

#[derive(Clone, Debug, PartialEq)]
pub struct Detection {
    pub label: String,
    pub score: f32,
    /// Normalized `[x1, y1, x2, y2]` in `[0, 1]`.
    pub bbox: [f32; 4],
}

pub trait ObjectDetector {
    fn detect(&mut self, frame: &Frame) -> Result<Vec<Detection>, String>;
    fn model_id(&self) -> String;
}

const COCO_LABELS: [&str; 80] = [
    "person",
    "bicycle",
    "car",
    "motorcycle",
    "airplane",
    "bus",
    "train",
    "truck",
    "boat",
    "traffic light",
    "fire hydrant",
    "stop sign",
    "parking meter",
    "bench",
    "bird",
    "cat",
    "dog",
    "horse",
    "sheep",
    "cow",
    "elephant",
    "bear",
    "zebra",
    "giraffe",
    "backpack",
    "umbrella",
    "handbag",
    "tie",
    "suitcase",
    "frisbee",
    "skis",
    "snowboard",
    "sports ball",
    "kite",
    "baseball bat",
    "baseball glove",
    "skateboard",
    "surfboard",
    "tennis racket",
    "bottle",
    "wine glass",
    "cup",
    "fork",
    "knife",
    "spoon",
    "bowl",
    "banana",
    "apple",
    "sandwich",
    "orange",
    "broccoli",
    "carrot",
    "hot dog",
    "pizza",
    "donut",
    "cake",
    "chair",
    "couch",
    "potted plant",
    "bed",
    "dining table",
    "toilet",
    "tv",
    "laptop",
    "mouse",
    "remote",
    "keyboard",
    "cell phone",
    "microwave",
    "oven",
    "toaster",
    "sink",
    "refrigerator",
    "book",
    "clock",
    "vase",
    "scissors",
    "teddy bear",
    "hair drier",
    "toothbrush",
];

const YOLO_INPUT_WIDTH: usize = 640;
const YOLO_INPUT_HEIGHT: usize = 480;

pub struct YoloDetector {
    session: ort::session::Session,
    model_sha256: String,
    confidence_threshold: f32,
    iou_threshold: f32,
}

pub(crate) fn ort_environment() -> Result<&'static ort::environment::Environment, String> {
    static ENVIRONMENT: OnceLock<Result<ort::environment::Environment, String>> = OnceLock::new();
    ENVIRONMENT
        .get_or_init(|| {
            ort::init()
                .with_name("jfp-sensor-interface")
                .build()
                .map_err(|error| format!("cannot init ONNX Runtime: {error}"))
        })
        .as_ref()
        .map_err(Clone::clone)
}

impl YoloDetector {
    pub fn new(model_path: impl AsRef<Path>, confidence_threshold: f32) -> Result<Self, String> {
        let model_path = model_path.as_ref();
        let weights = fs::read(model_path).map_err(|error| {
            format!(
                "cannot read model {} (download it with the command in README): {error}",
                model_path.display()
            )
        })?;
        let model_sha256 = hex::encode(Sha256::digest(&weights));
        let environment = ort_environment()?;
        let session = ort::session::Session::builder(environment)
            .map_err(|error| format!("cannot create ONNX session builder: {error}"))?
            .with_intra_threads(2)
            .map_err(|error| format!("cannot configure YOLO ONNX threads: {error}"))?
            .commit_from_file(model_path)
            .map_err(|error| format!("cannot load model {}: {error}", model_path.display()))?;
        Ok(Self {
            session,
            model_sha256,
            confidence_threshold,
            iou_threshold: 0.45,
        })
    }
}

impl ObjectDetector for YoloDetector {
    fn detect(&mut self, frame: &Frame) -> Result<Vec<Detection>, String> {
        if frame.rgb.len() != (frame.width as usize) * (frame.height as usize) * 3 {
            return Err("frame buffer size does not match its dimensions".to_string());
        }
        let (tensor_data, scale, pad_x, pad_y) = preprocess_yolo(frame);
        let input = ort::value::Tensor::from_array((
            [1usize, 3, YOLO_INPUT_HEIGHT, YOLO_INPUT_WIDTH],
            tensor_data,
        ))
        .map_err(|error| format!("cannot build input tensor: {error}"))?;

        let outputs = self
            .session
            .run(ort::inputs!["images" => input])
            .map_err(|error| format!("YOLO inference failed: {error}"))?;
        let (shape, data) = outputs
            .get("output0")
            .ok_or_else(|| "model has no output0 tensor".to_string())?
            .try_extract_tensor::<f32>()
            .map_err(|error| format!("cannot extract output0: {error}"))?;

        let dimensions: Vec<usize> = shape.iter().map(|dimension| *dimension as usize).collect();
        if dimensions.len() != 3 || dimensions[0] != 1 {
            return Err(format!("unexpected output0 shape: {dimensions:?}"));
        }
        let rows = dimensions[1];
        let columns = dimensions[2];
        if rows < 5 || data.len() < rows * columns {
            return Err(format!("unexpected output0 layout: {dimensions:?}"));
        }
        let class_count = rows - 4;
        if class_count > COCO_LABELS.len() {
            return Err(format!(
                "model declares {class_count} classes, expected <= 80"
            ));
        }

        let mut candidates: Vec<(usize, Detection)> = Vec::new();
        for anchor in 0..columns {
            let mut best_class = 0usize;
            let mut best_score = f32::MIN;
            for class_index in 0..class_count {
                let score = data[(4 + class_index) * columns + anchor];
                if score > best_score {
                    best_score = score;
                    best_class = class_index;
                }
            }
            if best_score < self.confidence_threshold {
                continue;
            }

            let center_x = data[anchor];
            let center_y = data[columns + anchor];
            let width = data[2 * columns + anchor];
            let height = data[3 * columns + anchor];

            let x1 = ((center_x - width / 2.0) - pad_x) / scale / frame.width as f32;
            let y1 = ((center_y - height / 2.0) - pad_y) / scale / frame.height as f32;
            let x2 = ((center_x + width / 2.0) - pad_x) / scale / frame.width as f32;
            let y2 = ((center_y + height / 2.0) - pad_y) / scale / frame.height as f32;

            let bbox = [x1.min(x2), y1.min(y2), x1.max(x2), y1.max(y2)];
            // Drop boxes that lie entirely outside the source image.
            if bbox[2] <= 0.0 || bbox[3] <= 0.0 || bbox[0] >= 1.0 || bbox[1] >= 1.0 {
                continue;
            }
            let bbox = [
                bbox[0].clamp(0.0, 1.0),
                bbox[1].clamp(0.0, 1.0),
                bbox[2].clamp(0.0, 1.0),
                bbox[3].clamp(0.0, 1.0),
            ];
            if (bbox[2] - bbox[0]) < 0.002 || (bbox[3] - bbox[1]) < 0.002 {
                continue;
            }
            candidates.push((
                best_class,
                Detection {
                    label: COCO_LABELS[best_class].to_string(),
                    score: best_score,
                    bbox,
                },
            ));
        }

        candidates.sort_by(|left, right| {
            right
                .1
                .score
                .partial_cmp(&left.1.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut kept: Vec<(usize, Detection)> = Vec::new();
        for (class_index, candidate) in candidates {
            let overlaps = kept.iter().any(|(kept_class, kept_detection)| {
                *kept_class == class_index
                    && iou(kept_detection.bbox, candidate.bbox) > self.iou_threshold
            });
            if !overlaps {
                kept.push((class_index, candidate));
            }
        }
        Ok(kept.into_iter().map(|(_, detection)| detection).collect())
    }

    fn model_id(&self) -> String {
        format!("yolov8n@sha256:{}", self.model_sha256)
    }
}

fn preprocess_yolo(frame: &Frame) -> (Vec<f32>, f32, f32, f32) {
    let source_width = frame.width as usize;
    let source_height = frame.height as usize;
    let scale = (YOLO_INPUT_WIDTH as f32 / frame.width as f32)
        .min(YOLO_INPUT_HEIGHT as f32 / frame.height as f32);
    let new_width = ((source_width as f32 * scale).round() as usize).clamp(1, YOLO_INPUT_WIDTH);
    let new_height = ((source_height as f32 * scale).round() as usize).clamp(1, YOLO_INPUT_HEIGHT);
    let pad_x = (YOLO_INPUT_WIDTH - new_width) / 2;
    let pad_y = (YOLO_INPUT_HEIGHT - new_height) / 2;

    let fill = 114.0f32 / 255.0;
    let mut tensor = vec![fill; 3 * YOLO_INPUT_WIDTH * YOLO_INPUT_HEIGHT];
    let plane = YOLO_INPUT_WIDTH * YOLO_INPUT_HEIGHT;

    for y in 0..new_height {
        let source_y = (y as f32 + 0.5) * source_height as f32 / new_height as f32 - 0.5;
        let y0 = source_y.floor().max(0.0) as usize;
        let y1 = (y0 + 1).min(source_height - 1);
        let wy = (source_y - y0 as f32).clamp(0.0, 1.0);
        for x in 0..new_width {
            let source_x = (x as f32 + 0.5) * source_width as f32 / new_width as f32 - 0.5;
            let x0 = source_x.floor().max(0.0) as usize;
            let x1 = (x0 + 1).min(source_width - 1);
            let wx = (source_x - x0 as f32).clamp(0.0, 1.0);

            let mut channels = [0.0f32; 3];
            for (channel, value) in channels.iter_mut().enumerate() {
                let pixel = |px: usize, py: usize| -> f32 {
                    frame.rgb[(py * source_width + px) * 3 + channel] as f32 / 255.0
                };
                let top = pixel(x0, y0) * (1.0 - wx) + pixel(x1, y0) * wx;
                let bottom = pixel(x0, y1) * (1.0 - wx) + pixel(x1, y1) * wx;
                *value = top * (1.0 - wy) + bottom * wy;
            }

            let target = (y + pad_y) * YOLO_INPUT_WIDTH + (x + pad_x);
            tensor[target] = channels[0];
            tensor[plane + target] = channels[1];
            tensor[2 * plane + target] = channels[2];
        }
    }
    (tensor, scale, pad_x as f32, pad_y as f32)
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

/// Frame-difference motion detector. Needs no model; labels every region
/// `motion`. Useful as a fallback when no ONNX model is available.
pub struct MotionDetector {
    width: usize,
    height: usize,
    block: usize,
    threshold: f32,
    previous: Option<Vec<f32>>,
}

impl Default for MotionDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl MotionDetector {
    pub fn new() -> Self {
        Self {
            width: 160,
            height: 90,
            block: 8,
            threshold: 24.0,
            previous: None,
        }
    }

    fn downsample(&self, frame: &Frame) -> Vec<f32> {
        let mut gray = vec![0.0f32; self.width * self.height];
        let source_width = frame.width as usize;
        let source_height = frame.height as usize;
        for y in 0..self.height {
            let y0 = y * source_height / self.height;
            let y1 = ((y + 1) * source_height / self.height).max(y0 + 1);
            for x in 0..self.width {
                let x0 = x * source_width / self.width;
                let x1 = ((x + 1) * source_width / self.width).max(x0 + 1);
                let mut sum = 0.0f32;
                let mut count = 0.0f32;
                for sy in y0..y1.min(source_height) {
                    for sx in x0..x1.min(source_width) {
                        let offset = (sy * source_width + sx) * 3;
                        sum += 0.299 * frame.rgb[offset] as f32
                            + 0.587 * frame.rgb[offset + 1] as f32
                            + 0.114 * frame.rgb[offset + 2] as f32;
                        count += 1.0;
                    }
                }
                gray[y * self.width + x] = sum / count.max(1.0);
            }
        }
        gray
    }
}

impl ObjectDetector for MotionDetector {
    fn detect(&mut self, frame: &Frame) -> Result<Vec<Detection>, String> {
        let gray = self.downsample(frame);
        let Some(previous) = self.previous.replace(gray.clone()) else {
            return Ok(Vec::new());
        };

        let columns = self.width / self.block;
        let rows = self.height / self.block;
        let mut active = vec![vec![false; columns]; rows];
        let mut diffs = vec![vec![0.0f32; columns]; rows];
        for row in 0..rows {
            for column in 0..columns {
                let mut sum = 0.0f32;
                let mut count = 0.0f32;
                for y in row * self.block..(row + 1) * self.block {
                    for x in column * self.block..(column + 1) * self.block {
                        let index = y * self.width + x;
                        sum += (gray[index] - previous[index]).abs();
                        count += 1.0;
                    }
                }
                diffs[row][column] = sum / count.max(1.0);
                active[row][column] = diffs[row][column] >= self.threshold;
            }
        }

        let mut visited = vec![vec![false; columns]; rows];
        let mut detections = Vec::new();
        for start_row in 0..rows {
            for start_column in 0..columns {
                if !active[start_row][start_column] || visited[start_row][start_column] {
                    continue;
                }
                let mut queue = VecDeque::from([(start_row, start_column)]);
                visited[start_row][start_column] = true;
                let (mut min_row, mut max_row, mut min_column, mut max_column) =
                    (start_row, start_row, start_column, start_column);
                let mut diff_sum = 0.0f32;
                let mut cells = 0.0f32;

                while let Some((row, column)) = queue.pop_front() {
                    diff_sum += diffs[row][column];
                    cells += 1.0;
                    min_row = min_row.min(row);
                    max_row = max_row.max(row);
                    min_column = min_column.min(column);
                    max_column = max_column.max(column);
                    let neighbours = [
                        (row.wrapping_sub(1), column),
                        (row + 1, column),
                        (row, column.wrapping_sub(1)),
                        (row, column + 1),
                    ];
                    for (next_row, next_column) in neighbours {
                        if next_row < rows
                            && next_column < columns
                            && active[next_row][next_column]
                            && !visited[next_row][next_column]
                        {
                            visited[next_row][next_column] = true;
                            queue.push_back((next_row, next_column));
                        }
                    }
                }

                let mean_diff = diff_sum / cells.max(1.0);
                let score = (mean_diff / (self.threshold * 3.0)).clamp(0.0, 1.0);
                detections.push(Detection {
                    label: "motion".to_string(),
                    score,
                    bbox: [
                        (min_column * self.block) as f32 / self.width as f32,
                        (min_row * self.block) as f32 / self.height as f32,
                        ((max_column + 1) * self.block) as f32 / self.width as f32,
                        ((max_row + 1) * self.block) as f32 / self.height as f32,
                    ],
                });
            }
        }
        Ok(detections)
    }

    fn model_id(&self) -> String {
        "motion-frame-diff-v1".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::Frame;
    use chrono::Utc;

    fn blank_frame(width: u32, height: u32) -> Frame {
        Frame {
            width,
            height,
            rgb: vec![0u8; (width * height * 3) as usize],
            seq: 1,
            capture_ts: Utc::now(),
        }
    }

    #[test]
    fn motion_detector_finds_new_region() {
        let mut detector = MotionDetector::new();
        let mut frame = blank_frame(160, 90);
        assert!(
            detector.detect(&frame).unwrap().is_empty(),
            "first frame is baseline"
        );

        for y in 40..70 {
            for x in 80..120 {
                let offset = ((y * 160 + x) * 3) as usize;
                frame.rgb[offset..offset + 3].fill(255);
            }
        }
        let detections = detector.detect(&frame).unwrap();
        assert_eq!(detections.len(), 1);
        assert_eq!(detections[0].label, "motion");
        assert!((detections[0].bbox[0] - 0.5).abs() < 0.06);
        assert!(detections[0].score > 0.9);
    }

    #[test]
    fn yolo_detects_bus_and_people_in_sample_image() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let model = root.join("models/yolov8n.onnx");
        let image_path = root.join("testdata/bus.jpg");
        if !model.exists() || !image_path.exists() {
            eprintln!("skip: brak models/yolov8n.onnx lub testdata/bus.jpg");
            return;
        }
        let image = image::open(&image_path).expect("bus.jpg opens").to_rgb8();
        let frame = Frame {
            width: image.width(),
            height: image.height(),
            rgb: image.into_raw(),
            seq: 1,
            capture_ts: Utc::now(),
        };
        let mut detector = YoloDetector::new(&model, 0.25).expect("model loads");
        let detections = detector.detect(&frame).expect("inference works");
        assert!(
            detections.iter().any(|detection| detection.label == "bus"),
            "expected a bus detection, got: {detections:?}"
        );
        assert!(
            detections
                .iter()
                .any(|detection| detection.label == "person"),
            "expected a person detection, got: {detections:?}"
        );
        for detection in &detections {
            assert!(detection.bbox[0] >= 0.0 && detection.bbox[2] <= 1.0);
            assert!(detection.bbox[1] >= 0.0 && detection.bbox[3] <= 1.0);
            assert!(detection.bbox[2] > detection.bbox[0]);
            assert!(detection.bbox[3] > detection.bbox[1]);
        }
    }
}
