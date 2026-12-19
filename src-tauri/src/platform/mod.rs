pub mod audio_queue;
pub mod traits;
pub mod windows;

use traits::{StealthOverlay, StealthStatus};

pub fn current_stealth_status() -> StealthStatus {
    windows::stealth::WindowsStealth.capabilities()
}
