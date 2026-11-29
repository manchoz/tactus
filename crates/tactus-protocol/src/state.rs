//! Async control-plane application state (`AppState`) and discovered MIDI port metadata.

use serde::{Deserialize, Serialize};

use crate::TelemetrySnapshot;

/// Metadata for an ALSA MIDI port discovered on the async control plane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MidiPortInfo {
    /// Stable backend port identifier (e.g. `"hw:1,0,0"` for RawMIDI, `"20:0"` for `snd_seq`).
    pub id: String,
    /// Human-readable hardware/card/client name (e.g. `"WIDI Uhost"`).
    pub card_name: String,
    /// Human-readable device/subdevice port name (e.g. `"WIDI Uhost MIDI 1"`).
    pub port_name: String,
    /// Whether the port supports MIDI input.
    pub can_read: bool,
    /// Whether the port supports MIDI output.
    pub can_write: bool,
}

/// Live status and active parameters for the optional ALSA audio CV clock/reset output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSyncStatus {
    /// Whether audio CV sync is enabled in configuration.
    pub enabled: bool,
    /// Whether the ALSA PCM stream is currently open and streaming.
    pub active: bool,
    /// Configured ALSA card match rule.
    pub card_match: String,
    /// Currently attached ALSA card name/ID when `active == true`.
    pub attached_card: Option<String>,
    /// Active clock resolution in pulses per quarter note (`1`, `2`, `4`, or `24`).
    pub ppqn: u8,
    /// Active pulse width in milliseconds (`1..=20`).
    pub pulse_width_ms: u8,
    /// Active pulse polarity (`false` = unipolar `0..+FS`, `true` = bipolar `-FS..+FS`).
    pub bipolar: bool,
    /// Whether Reset pulses are also emitted on transport stop.
    pub reset_on_stop: bool,
    /// Signed CV latency compensation in milliseconds (`-50.0..=50.0`).
    pub offset_ms: f32,
    /// Non-fatal status/error detail when `enabled == true` and `active == false`.
    pub error: Option<String>,
}

impl Default for AudioSyncStatus {
    fn default() -> Self {
        Self {
            enabled: false,
            active: false,
            card_match: "ArduinoImolaHPH".to_string(),
            attached_card: None,
            ppqn: 4,
            pulse_width_ms: 10,
            bipolar: false,
            reset_on_stop: false,
            offset_ms: 0.0,
            error: None,
        }
    }
}

/// Complete application state maintained on the `tokio` async control plane (`watch::Sender<AppState>`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AppState {
    /// Latest RT engine telemetry snapshot.
    pub telemetry: TelemetrySnapshot,
    /// Available ALSA MIDI ports enumerated outside the RT hot path.
    pub available_midi_ports: Vec<MidiPortInfo>,
    /// Currently selected MIDI input port identifier (when attached).
    pub selected_midi_input: Option<String>,
    /// Currently attached MIDI output port identifiers.
    #[serde(default)]
    pub selected_midi_outputs: Vec<String>,
    /// Configured MIDI input match rule persisted in `config.toml` (e.g. `"WIDI"` or port name).
    #[serde(default)]
    pub midi_input_match: String,
    /// Configured MIDI output match rules persisted in `config.toml` (e.g. `["WIDI", "OP-XY"]`).
    #[serde(default)]
    pub midi_output_matches: Vec<String>,
    /// Live status and settings of the optional ALSA audio CV clock/reset output.
    #[serde(default)]
    pub audio_sync: AudioSyncStatus,
}
