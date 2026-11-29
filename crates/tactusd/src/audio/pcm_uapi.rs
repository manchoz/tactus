//! Pure-Rust Linux ALSA PCM & Control UAPI (`ioctl` wrappers, zero `libasound` dependencies).
//!
//! Struct layouts and ioctl numbers are verified against `<sound/asound.h>` for both 64-bit
//! (`aarch64-linux-gnu` / `x86_64`) and 32-bit (`arm-linux-gnueabihf`) ABIs so `cargo zigbuild`
//! cross-compiles cleanly with zero external C headers or sysroot libraries.

#![allow(dead_code)]

use std::mem::size_of;

#[cfg(target_os = "linux")]
use std::fs::{File, OpenOptions};
#[cfg(target_os = "linux")]
use std::io;
#[cfg(target_os = "linux")]
use std::os::fd::{AsRawFd, OwnedFd, RawFd};

#[cfg(target_os = "linux")]
use crate::log::{log_info, log_warn};
use crate::midi::rawmidi_uapi::cstr_bytes_to_string;
#[cfg(target_os = "linux")]
use crate::midi::rawmidi_uapi::{SndCtlCardInfo, SNDRV_CTL_IOCTL_CARD_INFO};

const IOC_NRBITS: u32 = 8;
const IOC_TYPEBITS: u32 = 8;
const IOC_SIZEBITS: u32 = 14;

const IOC_NRSHIFT: u32 = 0;
const IOC_TYPESHIFT: u32 = IOC_NRSHIFT + IOC_NRBITS;
const IOC_SIZESHIFT: u32 = IOC_TYPESHIFT + IOC_TYPEBITS;
const IOC_DIRSHIFT: u32 = IOC_SIZESHIFT + IOC_SIZEBITS;

const IOC_NONE: u32 = 0;
const IOC_WRITE: u32 = 1;
const IOC_READ: u32 = 2;

const fn ioc(dir: u32, ty: u8, nr: u8, size: usize) -> u32 {
    (dir << IOC_DIRSHIFT)
        | ((ty as u32) << IOC_TYPESHIFT)
        | ((nr as u32) << IOC_NRSHIFT)
        | ((size as u32) << IOC_SIZESHIFT)
}

const fn io_none(ty: u8, nr: u8) -> u32 {
    ioc(IOC_NONE, ty, nr, 0)
}

const fn ior<T>(ty: u8, nr: u8) -> u32 {
    ioc(IOC_READ, ty, nr, size_of::<T>())
}

const fn iow<T>(ty: u8, nr: u8) -> u32 {
    ioc(IOC_WRITE, ty, nr, size_of::<T>())
}

const fn iowr<T>(ty: u8, nr: u8) -> u32 {
    ioc(IOC_READ | IOC_WRITE, ty, nr, size_of::<T>())
}

pub const SNDRV_PCM_IOCTL_HW_PARAMS: u32 = iowr::<SndPcmHwParams>(b'A', 0x11);
pub const SNDRV_PCM_IOCTL_SW_PARAMS: u32 = iowr::<SndPcmSwParams>(b'A', 0x13);
pub const SNDRV_PCM_IOCTL_DELAY: u32 = ior::<libc::c_long>(b'A', 0x21);
pub const SNDRV_PCM_IOCTL_PREPARE: u32 = io_none(b'A', 0x40);
pub const SNDRV_PCM_IOCTL_START: u32 = io_none(b'A', 0x42);
pub const SNDRV_PCM_IOCTL_DROP: u32 = io_none(b'A', 0x43);
pub const SNDRV_PCM_IOCTL_WRITEI_FRAMES: u32 = iow::<SndXferi>(b'A', 0x50);

pub const SNDRV_CTL_IOCTL_ELEM_INFO: u32 = iowr::<SndCtlElemInfo>(b'U', 0x11);
pub const SNDRV_CTL_IOCTL_ELEM_WRITE: u32 = iowr::<SndCtlElemValue>(b'U', 0x13);

const SNDRV_PCM_HW_PARAM_ACCESS: usize = 0;
const SNDRV_PCM_HW_PARAM_FORMAT: usize = 1;
const SNDRV_PCM_HW_PARAM_SUBFORMAT: usize = 2;

const SNDRV_PCM_HW_PARAM_SAMPLE_BITS: usize = 8;
const SNDRV_PCM_HW_PARAM_CHANNELS: usize = 10;
const SNDRV_PCM_HW_PARAM_RATE: usize = 11;
const SNDRV_PCM_HW_PARAM_PERIOD_SIZE: usize = 13;
const SNDRV_PCM_HW_PARAM_PERIODS: usize = 15;
const SNDRV_PCM_HW_PARAM_BUFFER_SIZE: usize = 17;
const SNDRV_PCM_HW_PARAM_FIRST_INTERVAL: usize = SNDRV_PCM_HW_PARAM_SAMPLE_BITS;

const SNDRV_PCM_ACCESS_RW_INTERLEAVED: u32 = 3;
const SNDRV_PCM_FORMAT_S16_LE: u32 = 2;
const SNDRV_PCM_SUBFORMAT_STD: u32 = 0;

const SNDRV_CTL_ELEM_IFACE_MIXER: i32 = 2;
const SNDRV_CTL_ELEM_TYPE_BOOLEAN: i32 = 1;
const SNDRV_CTL_ELEM_TYPE_INTEGER: i32 = 2;
const SNDRV_CTL_ELEM_TYPE_ENUMERATED: i32 = 3;

const INTERVAL_FLAG_INTEGER: u32 = 1 << 2;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct SndMask {
    pub bits: [u32; 8],
}

impl SndMask {
    const fn all() -> Self {
        Self { bits: [!0u32; 8] }
    }

    fn set_only(&mut self, bit: u32) {
        self.bits = [0; 8];
        let idx = (bit as usize) / 32;
        let rem = bit % 32;
        if idx < self.bits.len() {
            self.bits[idx] = 1u32 << rem;
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct SndInterval {
    pub min: u32,
    pub max: u32,
    pub flags: u32,
}

impl SndInterval {
    const fn any() -> Self {
        Self {
            min: 0,
            max: u32::MAX,
            flags: 0,
        }
    }

    const fn integer_range(min: u32, max: u32) -> Self {
        Self {
            min,
            max,
            flags: INTERVAL_FLAG_INTEGER,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct SndPcmHwParams {
    pub flags: u32,
    pub masks: [SndMask; 3],
    pub mres: [SndMask; 5],
    pub intervals: [SndInterval; 12],
    pub ires: [SndInterval; 9],
    pub rmask: u32,
    pub cmask: u32,
    pub info: u32,
    pub msbits: u32,
    pub rate_num: u32,
    pub rate_den: u32,
    pub fifo_size: libc::c_ulong,
    pub sync: [u8; 16],
    pub reserved: [u8; 48],
}

impl Default for SndPcmHwParams {
    fn default() -> Self {
        Self {
            flags: 0,
            masks: [SndMask::all(); 3],
            mres: [SndMask::all(); 5],
            intervals: [SndInterval::any(); 12],
            ires: [SndInterval::any(); 9],
            rmask: !0u32,
            cmask: 0,
            info: 0,
            msbits: 0,
            rate_num: 0,
            rate_den: 0,
            fifo_size: 0,
            sync: [0; 16],
            reserved: [0; 48],
        }
    }
}

impl SndPcmHwParams {
    fn set_mask(&mut self, param: usize, val: u32) {
        self.masks[param].set_only(val);
    }

    fn set_interval(&mut self, param: usize, min: u32, max: u32) {
        self.intervals[param - SNDRV_PCM_HW_PARAM_FIRST_INTERVAL] =
            SndInterval::integer_range(min, max);
    }

    fn interval(&self, param: usize) -> SndInterval {
        self.intervals[param - SNDRV_PCM_HW_PARAM_FIRST_INTERVAL]
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct SndPcmSwParams {
    pub tstamp_mode: i32,
    pub period_step: u32,
    pub sleep_min: u32,
    pub avail_min: libc::c_ulong,
    pub xfer_align: libc::c_ulong,
    pub start_threshold: libc::c_ulong,
    pub stop_threshold: libc::c_ulong,
    pub silence_threshold: libc::c_ulong,
    pub silence_size: libc::c_ulong,
    pub boundary: libc::c_ulong,
    pub proto: u32,
    pub tstamp_type: u32,
    pub reserved: [u8; 56],
}

impl Default for SndPcmSwParams {
    fn default() -> Self {
        Self {
            tstamp_mode: 0,
            period_step: 1,
            sleep_min: 0,
            avail_min: 1,
            xfer_align: 1,
            start_threshold: 1,
            stop_threshold: 1,
            silence_threshold: 0,
            silence_size: 0,
            boundary: 0,
            proto: 0,
            tstamp_type: 0,
            reserved: [0; 56],
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct SndXferi {
    pub result: libc::c_long,
    pub buf: *mut libc::c_void,
    pub frames: libc::c_ulong,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct SndCtlElemId {
    pub numid: u32,
    pub iface: i32,
    pub device: u32,
    pub subdevice: u32,
    pub name: [u8; 44],
    pub index: u32,
}

impl Default for SndCtlElemId {
    fn default() -> Self {
        Self {
            numid: 0,
            iface: SNDRV_CTL_ELEM_IFACE_MIXER,
            device: 0,
            subdevice: 0,
            name: [0; 44],
            index: 0,
        }
    }
}

impl SndCtlElemId {
    fn mixer_named(name: &str) -> Self {
        let mut id = Self::default();
        let bytes = name.as_bytes();
        let len = bytes.len().min(id.name.len() - 1);
        id.name[..len].copy_from_slice(&bytes[..len]);
        id
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct SndCtlElemInfo {
    pub id: SndCtlElemId,
    pub elem_type: i32,
    pub access: u32,
    pub count: u32,
    pub owner: i32,
    pub value: [u64; 16],
    pub reserved: [u8; 64],
}

impl Default for SndCtlElemInfo {
    fn default() -> Self {
        Self {
            id: SndCtlElemId::default(),
            elem_type: 0,
            access: 0,
            count: 0,
            owner: 0,
            value: [0; 16],
            reserved: [0; 64],
        }
    }
}

impl SndCtlElemInfo {
    fn enum_items(&self) -> u32 {
        // `value.enumerated.items` sits at offset 0 of `value` (`u32`).
        let bytes = self.value[0].to_ne_bytes();
        u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
    }

    fn set_enum_item(&mut self, item: u32) {
        // `value.enumerated.item` sits at offset 4 of `value` (`u32`).
        let mut bytes = self.value[0].to_ne_bytes();
        bytes[4..8].copy_from_slice(&item.to_ne_bytes());
        self.value[0] = u64::from_ne_bytes(bytes);
    }

    fn enum_name(&self) -> String {
        // `value.enumerated.name` sits at offset 8..72 of `value` (`[u8; 64]`).
        let mut raw = [0u8; 64];
        for (idx, word) in self.value[1..9].iter().enumerate() {
            raw[idx * 8..(idx + 1) * 8].copy_from_slice(&word.to_ne_bytes());
        }
        cstr_bytes_to_string(&raw)
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union SndCtlElemValueUnion {
    pub integer: [libc::c_long; 128],
    pub integer64: [i64; 64],
    pub enumerated: [u32; 128],
    pub bytes: [u8; 512],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SndCtlElemValue {
    pub id: SndCtlElemId,
    pub indirect: u32,
    pub _pad: u32,
    pub value: SndCtlElemValueUnion,
    pub reserved: [u8; 128],
}

impl Default for SndCtlElemValue {
    fn default() -> Self {
        Self {
            id: SndCtlElemId::default(),
            indirect: 0,
            _pad: 0,
            value: SndCtlElemValueUnion { bytes: [0; 512] },
            reserved: [0; 128],
        }
    }
}

/// Discovered ALSA playback card matching `card_match`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioCardMatch {
    /// ALSA card index (`0..=31`).
    pub card_index: u32,
    /// ALSA card ID string (e.g. `"ArduinoImolaHPH"`).
    pub card_id: String,
    /// ALSA card name string.
    pub card_name: String,
}

#[cfg(target_os = "linux")]
fn ioctl_ret(fd: RawFd, req: u32, arg: *mut libc::c_void) -> io::Result<()> {
    // SAFETY: Caller passes an open ALSA fd and valid kernel UAPI struct pointer for `req`.
    let rc = unsafe { libc::ioctl(fd, req as libc::c_ulong, arg) };
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Scan `/dev/snd/controlC0..31` for a playback-capable ALSA card matching `card_match`.
#[cfg(target_os = "linux")]
pub fn find_pcm_card(card_match: &str) -> io::Result<Option<AudioCardMatch>> {
    let needle = card_match.trim().to_ascii_lowercase();
    for card_index in 0..32u32 {
        let ctl_path = format!("/dev/snd/controlC{card_index}");
        let Ok(ctl_file) = File::open(&ctl_path) else {
            continue;
        };
        let pcm_path = format!("/dev/snd/pcmC{card_index}D0p");
        if !std::path::Path::new(&pcm_path).exists() {
            continue;
        }
        let mut info = SndCtlCardInfo::default();
        if ioctl_ret(
            ctl_file.as_raw_fd(),
            SNDRV_CTL_IOCTL_CARD_INFO,
            (&raw mut info).cast(),
        )
        .is_err()
        {
            continue;
        }
        let card_id = cstr_bytes_to_string(&info.id);
        let card_name = cstr_bytes_to_string(&info.name);
        let longname = cstr_bytes_to_string(&info.longname);
        let matches = needle.is_empty()
            || card_id.eq_ignore_ascii_case(card_match.trim())
            || card_id.to_ascii_lowercase().contains(&needle)
            || card_name.to_ascii_lowercase().contains(&needle)
            || longname.to_ascii_lowercase().contains(&needle);
        if matches {
            return Ok(Some(AudioCardMatch {
                card_index,
                card_id,
                card_name,
            }));
        }
    }
    Ok(None)
}

#[cfg(target_os = "linux")]
fn set_mixer_control_int(ctl_fd: RawFd, name: &str, val: i64) -> io::Result<()> {
    let mut info = SndCtlElemInfo {
        id: SndCtlElemId::mixer_named(name),
        ..SndCtlElemInfo::default()
    };
    ioctl_ret(ctl_fd, SNDRV_CTL_IOCTL_ELEM_INFO, (&raw mut info).cast())?;
    let mut elem = SndCtlElemValue {
        id: info.id,
        ..SndCtlElemValue::default()
    };
    match info.elem_type {
        SNDRV_CTL_ELEM_TYPE_BOOLEAN | SNDRV_CTL_ELEM_TYPE_INTEGER => {
            // SAFETY: `elem.value` was zero-initialized via `Default` and `integer` is a valid C union variant.
            unsafe {
                elem.value.integer[0] = val as libc::c_long;
            }
        }
        SNDRV_CTL_ELEM_TYPE_ENUMERATED => {
            // SAFETY: `elem.value` was zero-initialized via `Default` and `enumerated` is a valid C union variant.
            unsafe {
                elem.value.enumerated[0] = val as u32;
            }
        }
        other => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unsupported ALSA control `{name}` type {other}"),
            ));
        }
    }
    ioctl_ret(ctl_fd, SNDRV_CTL_IOCTL_ELEM_WRITE, (&raw mut elem).cast())
}

#[cfg(target_os = "linux")]
fn set_mixer_control_enum(ctl_fd: RawFd, name: &str, item_name: &str) -> io::Result<()> {
    let mut info = SndCtlElemInfo {
        id: SndCtlElemId::mixer_named(name),
        ..SndCtlElemInfo::default()
    };
    ioctl_ret(ctl_fd, SNDRV_CTL_IOCTL_ELEM_INFO, (&raw mut info).cast())?;
    if info.elem_type != SNDRV_CTL_ELEM_TYPE_ENUMERATED {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("ALSA control `{name}` is not enumerated"),
        ));
    }
    let count = info.enum_items();
    for idx in 0..count {
        info.set_enum_item(idx);
        ioctl_ret(ctl_fd, SNDRV_CTL_IOCTL_ELEM_INFO, (&raw mut info).cast())?;
        if info.enum_name() == item_name {
            let mut elem = SndCtlElemValue {
                id: info.id,
                ..SndCtlElemValue::default()
            };
            // SAFETY: `elem.value` was zero-initialized via `Default` and `enumerated` is a valid C union variant.
            unsafe {
                elem.value.enumerated[0] = idx;
            }
            return ioctl_ret(ctl_fd, SNDRV_CTL_IOCTL_ELEM_WRITE, (&raw mut elem).cast());
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!("enum item `{item_name}` not found on `{name}`"),
    ))
}

/// Program the Arduino UNO Q `ArduinoImolaHPH` (`PM4125-CDC`) A2 Headphone Out mixer path.
///
/// Explicitly sets `LOHIFI`, disables companders and `ADC2` mic bias/input, and applies equal
/// `RX_RX0` & `RX_RX1` digital gain (`84 + gain_db.min(6)`) to avoid the stock L/R imbalance.
#[cfg(target_os = "linux")]
pub fn configure_unoq_hph_mixer(card_index: u32, gain_db: u8) -> io::Result<()> {
    let ctl_path = format!("/dev/snd/controlC{card_index}");
    let ctl_file = OpenOptions::new().read(true).write(true).open(&ctl_path)?;
    let fd = ctl_file.as_raw_fd();
    let digital_vol = i64::from(84 + gain_db.min(6));

    let bool_or_int_controls: &[(&str, i64)] = &[
        ("RX_CODEC_DMA_RX_0 Audio Mixer MultiMedia1", 1),
        ("RX_COMP1 Switch", 0),
        ("RX_COMP2 Switch", 0),
        ("HPHL_COMP Switch", 0),
        ("HPHR_COMP Switch", 0),
        ("HPHL_RDAC Switch", 1),
        ("HPHR_RDAC Switch", 1),
        ("HPHL Switch", 1),
        ("HPHR Switch", 1),
        ("HPHL Volume", 20),
        ("HPHR Volume", 20),
        ("RX_RX0 Digital Volume", digital_vol),
        ("RX_RX1 Digital Volume", digital_vol),
        ("ADC2_MIXER Switch", 0),
        ("ADC2 Switch", 0),
    ];
    let enum_controls: &[(&str, &str)] = &[
        ("RX_MACRO RX0 MUX", "AIF1_PB"),
        ("RX_MACRO RX1 MUX", "AIF1_PB"),
        ("RX INT0_1 MIX1 INP0", "RX0"),
        ("RX INT1_1 MIX1 INP0", "RX1"),
        ("RX INT0 DEM MUX", "CLSH_DSM_OUT"),
        ("RX INT1 DEM MUX", "CLSH_DSM_OUT"),
        ("RX_HPH PWR Mode", "LOHIFI"),
    ];

    for &(name, val) in bool_or_int_controls {
        if let Err(err) = set_mixer_control_int(fd, name, val) {
            log_warn!("audio mixer `{name}`={val} failed: {err}");
        }
    }
    for &(name, item) in enum_controls {
        if let Err(err) = set_mixer_control_enum(fd, name, item) {
            log_warn!("audio mixer `{name}`='{item}' failed: {err}");
        }
    }

    log_info!(
        "configured ArduinoImolaHPH A2 headphone mixer (LOHIFI, digital_vol={digital_vol}, compander=off)"
    );
    Ok(())
}

/// Blocking ALSA PCM stereo `S16_LE` playback handle opened via `/dev/snd/pcmC{card}D{dev}p`.
#[cfg(target_os = "linux")]
pub struct AlsaPcmOut {
    fd: OwnedFd,
    pub sample_rate: u32,
    pub period_frames: u32,
    pub buffer_frames: u32,
}

#[cfg(target_os = "linux")]
fn try_set_hw_params(
    raw_fd: RawFd,
    min_periods: u32,
    max_periods: u32,
) -> io::Result<SndPcmHwParams> {
    let mut hw = SndPcmHwParams::default();
    hw.set_mask(SNDRV_PCM_HW_PARAM_ACCESS, SNDRV_PCM_ACCESS_RW_INTERLEAVED);
    hw.set_mask(SNDRV_PCM_HW_PARAM_FORMAT, SNDRV_PCM_FORMAT_S16_LE);
    hw.set_mask(SNDRV_PCM_HW_PARAM_SUBFORMAT, SNDRV_PCM_SUBFORMAT_STD);
    hw.set_interval(SNDRV_PCM_HW_PARAM_SAMPLE_BITS, 16, 16);
    hw.set_interval(SNDRV_PCM_HW_PARAM_CHANNELS, 2, 2);
    hw.set_interval(SNDRV_PCM_HW_PARAM_RATE, 48_000, 48_000);
    hw.set_interval(SNDRV_PCM_HW_PARAM_PERIOD_SIZE, 120, 1024);
    hw.set_interval(SNDRV_PCM_HW_PARAM_PERIODS, min_periods, max_periods);
    ioctl_ret(raw_fd, SNDRV_PCM_IOCTL_HW_PARAMS, (&raw mut hw).cast())?;
    Ok(hw)
}

#[cfg(target_os = "linux")]
impl AlsaPcmOut {
    /// Open and configure `/dev/snd/pcmC{card}D{device}p` for 48 kHz stereo `S16_LE` playback.
    pub fn open(card: u32, device: u32) -> io::Result<Self> {
        let path = format!("/dev/snd/pcmC{card}D{device}p");
        let file = OpenOptions::new().read(true).write(true).open(&path)?;
        let fd: OwnedFd = file.into();
        let raw_fd = fd.as_raw_fd();

        let hw = try_set_hw_params(raw_fd, 2, 2).or_else(|_| try_set_hw_params(raw_fd, 2, 4))?;

        let sample_rate = hw.interval(SNDRV_PCM_HW_PARAM_RATE).min.max(1);
        let period_frames = hw.interval(SNDRV_PCM_HW_PARAM_PERIOD_SIZE).min.max(1);
        let buffer_frames = hw
            .interval(SNDRV_PCM_HW_PARAM_BUFFER_SIZE)
            .min
            .max(period_frames * 2);

        let sw = SndPcmSwParams {
            tstamp_mode: 0,
            period_step: 1,
            sleep_min: 0,
            avail_min: libc::c_ulong::from(period_frames),
            xfer_align: 1,
            start_threshold: libc::c_ulong::from(period_frames),
            stop_threshold: libc::c_ulong::from(buffer_frames),
            silence_threshold: 0,
            silence_size: 0,
            boundary: 0,
            proto: 0,
            tstamp_type: 0,
            reserved: [0; 56],
        };
        let mut sw_mut = sw;
        ioctl_ret(raw_fd, SNDRV_PCM_IOCTL_SW_PARAMS, (&raw mut sw_mut).cast())?;
        ioctl_ret(raw_fd, SNDRV_PCM_IOCTL_PREPARE, std::ptr::null_mut())?;

        Ok(Self {
            fd,
            sample_rate,
            period_frames,
            buffer_frames,
        })
    }

    /// Query current ALSA hardware delay in frames (`SNDRV_PCM_IOCTL_DELAY`).
    pub fn delay_frames(&self) -> io::Result<i64> {
        let mut delay: libc::c_long = 0;
        ioctl_ret(
            self.fd.as_raw_fd(),
            SNDRV_PCM_IOCTL_DELAY,
            (&raw mut delay).cast(),
        )?;
        Ok(i64::from(delay))
    }

    /// Re-prepare the PCM stream after an underrun (`EPIPE`).
    pub fn prepare(&self) -> io::Result<()> {
        ioctl_ret(
            self.fd.as_raw_fd(),
            SNDRV_PCM_IOCTL_PREPARE,
            std::ptr::null_mut(),
        )
    }

    /// Write `frames` interleaved stereo `S16_LE` samples (`interleaved.len() == frames * 2`).
    pub fn write_interleaved(&self, interleaved: &[i16]) -> io::Result<usize> {
        let frames = interleaved.len() / 2;
        if frames == 0 {
            return Ok(0);
        }
        let mut xfer = SndXferi {
            result: 0,
            buf: interleaved.as_ptr().cast_mut().cast(),
            frames: frames as libc::c_ulong,
        };
        ioctl_ret(
            self.fd.as_raw_fd(),
            SNDRV_PCM_IOCTL_WRITEI_FRAMES,
            (&raw mut xfer).cast(),
        )?;
        Ok(xfer.result.max(0) as usize)
    }
}

#[cfg(target_os = "linux")]
impl Drop for AlsaPcmOut {
    fn drop(&mut self) {
        let _ = ioctl_ret(
            self.fd.as_raw_fd(),
            SNDRV_PCM_IOCTL_DROP,
            std::ptr::null_mut(),
        );
    }
}

#[cfg(test)]
mod tests {
    use std::mem::{offset_of, size_of};

    use super::*;

    #[test]
    fn alsa_pcm_and_ctl_uapi_layouts_match_linux_headers() {
        assert_eq!(size_of::<SndCtlElemId>(), 64);
        assert_eq!(size_of::<SndCtlElemInfo>(), 272);
        assert_eq!(offset_of!(SndCtlElemInfo, value), 80);
        assert_eq!(offset_of!(SndPcmHwParams, masks), 4);
        assert_eq!(offset_of!(SndPcmHwParams, intervals), 260);
        assert_eq!(offset_of!(SndPcmHwParams, rmask), 512);
        assert_eq!(offset_of!(SndPcmHwParams, fifo_size), 536);
        assert_eq!(offset_of!(SndCtlElemValue, value), 72);
        assert_eq!(SNDRV_CTL_IOCTL_ELEM_INFO, 0xc110_5511);
        assert_eq!(SNDRV_PCM_IOCTL_PREPARE, 0x4140);
        assert_eq!(SNDRV_PCM_IOCTL_START, 0x4142);
        assert_eq!(SNDRV_PCM_IOCTL_DROP, 0x4143);

        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(size_of::<SndPcmHwParams>(), 608);
            assert_eq!(offset_of!(SndPcmHwParams, sync), 544);
            assert_eq!(size_of::<SndPcmSwParams>(), 136);
            assert_eq!(offset_of!(SndPcmSwParams, avail_min), 16);
            assert_eq!(offset_of!(SndPcmSwParams, start_threshold), 32);
            assert_eq!(offset_of!(SndPcmSwParams, proto), 72);
            assert_eq!(size_of::<SndXferi>(), 24);
            assert_eq!(size_of::<SndCtlElemValue>(), 1224);
            assert_eq!(SNDRV_PCM_IOCTL_HW_PARAMS, 0xc260_4111);
            assert_eq!(SNDRV_PCM_IOCTL_SW_PARAMS, 0xc088_4113);
            assert_eq!(SNDRV_PCM_IOCTL_DELAY, 0x8008_4121);
            assert_eq!(SNDRV_PCM_IOCTL_WRITEI_FRAMES, 0x4018_4150);
            assert_eq!(SNDRV_CTL_IOCTL_ELEM_WRITE, 0xc4c8_5513);
        }

        #[cfg(target_pointer_width = "32")]
        {
            assert_eq!(size_of::<SndPcmHwParams>(), 604);
            assert_eq!(offset_of!(SndPcmHwParams, sync), 540);
            assert_eq!(size_of::<SndPcmSwParams>(), 104);
            assert_eq!(offset_of!(SndPcmSwParams, avail_min), 12);
            assert_eq!(offset_of!(SndPcmSwParams, start_threshold), 20);
            assert_eq!(offset_of!(SndPcmSwParams, proto), 40);
            assert_eq!(size_of::<SndXferi>(), 12);
            assert_eq!(size_of::<SndCtlElemValue>(), 712);
            assert_eq!(SNDRV_PCM_IOCTL_HW_PARAMS, 0xc25c_4111);
            assert_eq!(SNDRV_PCM_IOCTL_SW_PARAMS, 0xc068_4113);
            assert_eq!(SNDRV_PCM_IOCTL_DELAY, 0x8004_4121);
            assert_eq!(SNDRV_PCM_IOCTL_WRITEI_FRAMES, 0x400c_4150);
            assert_eq!(SNDRV_CTL_IOCTL_ELEM_WRITE, 0xc2c8_5513);
        }
    }
}
