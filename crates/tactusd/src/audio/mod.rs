//! Optional ALSA PCM Eurorack CV Clock & Reset output (`A2` Headphone Out on UNO Media Carrier).

pub mod pcm_uapi;
pub mod synth;
pub mod worker;

pub use synth::{AudioSyncEvent, AudioSyncEventKind};
pub use worker::AudioSyncController;
