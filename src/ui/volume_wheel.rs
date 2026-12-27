//! How far Volume up / down, and the mouse wheel over a volume slider, move the volume. Over the
//! picture the wheel and two fingers leave it alone.

use super::App;
use super::wheel::NOTCH_PX;

/// How far one step can move the volume, in percent, for Settings › Sound.
pub(super) const STEPS: [u32; 5] = [1, 2, 3, 5, 10];
pub(super) const DEFAULT_STEP: u32 = 5;

/// How much a point of scroll moves the volume at `step` percent a notch.
const fn per_px(step: u32) -> f32 {
    step as f32 / 100.0 / NOTCH_PX
}

impl App {
    /// How much a point of scroll moves the volume, at the step chosen in Settings › Sound.
    pub(super) fn volume_per_px(&self) -> f32 {
        per_px(self.volume_step)
    }
}
