//! Zoom level management across predefined steps.

use crate::config::ZOOM_STEPS;

#[derive(Debug, Clone)]
pub struct ZoomManager {
    index: usize,
}

impl ZoomManager {
    pub fn new() -> Self {
        let index = ZOOM_STEPS
            .iter()
            .position(|&s| (s - 1.0).abs() < f64::EPSILON)
            .unwrap_or(6);
        Self { index }
    }

    pub fn current(&self) -> f64 {
        ZOOM_STEPS[self.index]
    }

    pub fn zoom_in(&mut self) -> f64 {
        if self.index + 1 < ZOOM_STEPS.len() {
            self.index += 1;
        }
        self.current()
    }

    pub fn zoom_out(&mut self) -> f64 {
        if self.index > 0 {
            self.index -= 1;
        }
        self.current()
    }

    pub fn reset(&mut self) -> f64 {
        *self = Self::new();
        self.current()
    }

    pub fn set_zoom(&mut self, factor: f64) -> f64 {
        let closest = ZOOM_STEPS
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                ((*a - factor).abs())
                    .partial_cmp(&((*b - factor).abs()))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|(i, _)| i)
            .unwrap_or(self.index);
        self.index = closest;
        self.current()
    }
}

impl Default for ZoomManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_zoom_manager() {
        let mut zm = ZoomManager::new();
        assert_eq!(zm.current(), 1.00);

        assert_eq!(zm.zoom_in(), 1.10);
        assert_eq!(zm.zoom_out(), 1.00);
        assert_eq!(zm.zoom_out(), 0.90);

        zm.reset();
        assert_eq!(zm.current(), 1.00);

        assert_eq!(zm.set_zoom(2.4), 2.50);
    }
}
