//! WASAPI shared-mode capture. Raw audio lives only in the current packet.
//! Ogg pages contain at most 25 complete 20 ms frames, including a proper
//! pre-skip and EOS granule for a final partial packet (RFC 7845 §4).
use super::{devices::Device, Command, Event, Session, Upload};
use crate::media_input::{Info, Kind};
use opus_rs::{Application, OpusEncoder};
use std::time::{Duration, Instant};
use windows::{
    core::HSTRING,
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Media::Audio::*,
        System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, STGM_READ},
    },
};

pub(super) const HZ: usize = 48_000;
const BLOCK: usize = HZ / 50;
const PAGE: usize = 25;
const MIN: usize = HZ * 3 / 10;
const MAX: usize = HZ * super::VOICE_SECONDS as usize;
const MIC:&str="Не удалось открыть микрофон. Проверь устройство и разрешения Windows для классических приложений.";
const LOST: &str = "Микрофон отключён или недоступен. Проверь подключение и повтори запись.";
const CODEC: &str = "Не удалось подготовить голосовое сообщение.";

unsafe fn endpoint_id(device: &IMMDevice) -> Option<String> {
    let id = device.GetId().ok()?;
    let value = id.to_string().ok();
    CoTaskMemFree(Some(id.as_ptr().cast()));
    value
}
unsafe fn endpoints() -> windows::core::Result<IMMDeviceEnumerator> {
    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
}
pub(super) fn microphones() -> Result<Vec<Device>, String> {
    unsafe {
        let devices = endpoints().map_err(|_| MIC)?;
        let all = devices
            .EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)
            .map_err(|_| MIC)?;
        let len = all.GetCount().map_err(|_| MIC)?;
        let mut items = Vec::new();
        for index in 0..len {
            let Ok(device) = all.Item(index) else {
                continue;
            };
            let Some(id) = endpoint_id(&device) else {
                continue;
            };
            let name = device
                .OpenPropertyStore(STGM_READ)
                .and_then(|props| props.GetValue(&PKEY_Device_FriendlyName))
                .map(|v| v.to_string())
                .unwrap_or_default();
            if let Some(item) = Device::new(id, name, "Микрофон", index as usize) {
                items.push(item);
            }
        }
        Ok(items)
    }
}

pub(super) struct Microphone {
    client: IAudioClient,
    capture: IAudioCaptureClient,
}
impl Microphone {
    pub fn open(id: &str) -> Result<Self, String> {
        unsafe { Self::connect(id) }.map_err(|e| {
            if e.code() == windows::Win32::Foundation::E_ACCESSDENIED {
                "Разреши доступ к микрофону в настройках Windows.".into()
            } else if !id.is_empty() {
                format!("Микрофон недоступен. Выбери другой. ({:08X})", e.code().0)
            } else {
                MIC.into()
            }
        })
    }
    unsafe fn connect(id: &str) -> windows::core::Result<Self> {
        let devices = endpoints()?;
        let device = if id.is_empty() {
            devices
                .GetDefaultAudioEndpoint(eCapture, eCommunications)
                .or_else(|_| devices.GetDefaultAudioEndpoint(eCapture, eConsole))?
        } else {
            let device = devices.GetDevice(&HSTRING::from(id))?;
            // Only admit an active capture endpoint, even for persisted IDs.
            let endpoint: IMMEndpoint = windows::core::Interface::cast(&device)?;
            if endpoint.GetDataFlow()? != eCapture || device.GetState()? != DEVICE_STATE_ACTIVE {
                return Err(windows::Win32::Foundation::E_INVALIDARG.into());
            }
            device
        };
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let fmt = WAVEFORMATEX {
            wFormatTag: 1,
            nChannels: 1,
            nSamplesPerSec: HZ as u32,
            nAvgBytesPerSec: HZ as u32 * 2,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            1_000_000,
            0,
            &fmt,
            None,
        )?;
        let capture = client.GetService()?;
        Ok(Self { client, capture })
    }

    pub fn start(&self) -> Result<(), String> {
        unsafe { self.client.Start() }.map_err(|_| MIC.into())
    }
    pub fn pause(&self) -> Result<(), String> {
        unsafe { self.client.Stop().and_then(|_| self.client.Reset()) }.map_err(|_| LOST.into())
    }
    /// Copy and release each packet before doing any encoding work. A silent
    /// packet is valid even if the driver returns a null data pointer.
    pub fn read(&self, out: &mut Vec<i16>) -> Result<bool, String> {
        unsafe {
            let count = self.capture.GetNextPacketSize().map_err(|_| LOST)?;
            if count == 0 {
                return Ok(false);
            }
            let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
            self.capture
                .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                .map_err(|_| LOST)?;
            let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
            let valid = frames <= HZ as u32 && (silent || !data.is_null());
            if valid {
                out.clear();
                out.resize(frames as usize, 0);
                if !silent && frames != 0 {
                    std::ptr::copy_nonoverlapping(
                        data,
                        out.as_mut_ptr().cast(),
                        frames as usize * 2,
                    );
                }
            }
            self.capture.ReleaseBuffer(frames).map_err(|_| LOST)?;
            if !valid {
                return Err(LOST.into());
            }
            Ok(frames > 0)
        }
    }
}
impl Drop for Microphone {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

#[derive(Default)]
struct Stream {
    output: Vec<u8>,
    sequence: u32,
    serial: u32,
    lacing: Vec<u8>,
    data: Vec<u8>,
}
impl Stream {
    fn push(&mut self, packet: &[u8]) {
        for _ in 0..packet.len() / 255 {
            self.lacing.push(255)
        }
        self.lacing.push((packet.len() % 255) as u8);
        self.data.extend_from_slice(packet);
    }
    fn flush(&mut self, flags: u8, granule: u64) {
        // The largest permitted packet has 6 laces, so 25 fit in one page.
        debug_assert!(self.lacing.len() <= 255);
        let b = &mut self.output;
        let start = b.len();
        b.extend_from_slice(b"OggS\0");
        b.push(flags);
        b.extend_from_slice(&granule.to_le_bytes());
        b.extend_from_slice(&self.serial.to_le_bytes());
        b.extend_from_slice(&self.sequence.to_le_bytes());
        b.extend_from_slice(&[0; 4]);
        b.push(self.lacing.len() as u8);
        b.append(&mut self.lacing);
        b.append(&mut self.data);
        let mut crc = 0u32;
        for &v in &b[start..] {
            crc ^= u32::from(v) << 24;
            for _ in 0..8 {
                crc = if crc >> 31 == 0 {
                    crc << 1
                } else {
                    (crc << 1) ^ 0x04c11db7
                }
            }
        }
        b[start + 22..start + 26].copy_from_slice(&crc.to_le_bytes());
        self.sequence += 1;
    }
    fn new(skip: u16, serial: u32) -> Self {
        let mut s = Self {
            serial,
            ..Default::default()
        };
        let mut header = *b"OpusHead\x01\x01\0\0\x80\xbb\0\0\0\0\0";
        header[10..12].copy_from_slice(&skip.to_le_bytes());
        s.push(&header);
        s.flush(2, 0);
        s.push(b"OpusTags\x05\0\0\0Hadal\0\0\0\0");
        s.flush(0, 0);
        s
    }
}

struct Voice {
    encoder: OpusEncoder,
    stream: Stream,
    skip: usize,
    samples: usize,
    packets: usize,
    used: usize,
    block: [i16; BLOCK],
    peaks: Vec<u16>,
}
impl Voice {
    fn new(serial: u32) -> Result<Self, String> {
        let mut encoder = OpusEncoder::new(HZ as i32, 1, Application::Voip).map_err(|_| CODEC)?;
        encoder.bitrate_bps = 32_000;
        encoder.complexity = 6;
        let skip = encoder.lookahead();
        Ok(Self {
            encoder,
            stream: Stream::new(skip as u16, serial),
            skip,
            samples: 0,
            packets: 0,
            used: 0,
            block: [0; BLOCK],
            peaks: Vec::new(),
        })
    }
    fn emit(&mut self) -> Result<(), String> {
        if self.packets > 0 && self.packets % PAGE == 0 {
            self.stream.flush(0, (self.packets * BLOCK) as u64);
        }
        let mut packet = [0u8; 1275];
        let n = self
            .encoder
            .encode_i16(&self.block, BLOCK, &mut packet)
            .map_err(|_| CODEC)?;
        if !(1..=packet.len()).contains(&n) {
            return Err(CODEC.into());
        }
        self.stream.push(&packet[..n]);
        self.packets += 1;
        self.used = 0;
        Ok(())
    }
    fn push(&mut self, input: &[i16]) -> Result<(), String> {
        let mut input = &input[..input.len().min(MAX - self.samples)];
        while !input.is_empty() {
            let n = input.len().min(BLOCK - self.used);
            self.block[self.used..self.used + n].copy_from_slice(&input[..n]);
            self.samples += n;
            self.used += n;
            input = &input[n..];
            if self.used == BLOCK {
                self.peaks.push(peak(&self.block));
                self.emit()?;
            }
        }
        Ok(())
    }
    fn finish(mut self) -> Result<(Vec<u8>, Info), String> {
        if self.samples < MIN {
            return Err("Слишком короткая запись. Удерживай микрофон чуть дольше.".into());
        }
        if self.used != 0 {
            self.peaks.push(peak(&self.block[..self.used]))
        }
        let granule = self.samples + self.skip;
        while self.packets * BLOCK < granule {
            self.block[self.used..].fill(0);
            self.emit()?;
        }
        self.stream.flush(4, granule as u64);
        let wave = waveform(&self.peaks);
        let info = Info {
            duration: self.samples.div_ceil(HZ) as i32,
            waveform: Some(crate::media::pack_waveform(&wave)),
            ..Default::default()
        };
        Ok((self.stream.output, info))
    }
}
fn peak(buf: &[i16]) -> u16 {
    buf.iter().map(|v| v.unsigned_abs()).max().unwrap_or(0)
}
fn level(peak: u16, max: u16) -> u8 {
    if peak <= 16 {
        return 0;
    }
    ((peak as f32 / max.max(1) as f32).sqrt() * 31.0)
        .round()
        .clamp(0.0, 31.0) as u8
}
fn waveform(peaks: &[u16]) -> [u8; 100] {
    if peaks.is_empty() {
        return [0; 100];
    }
    let max = peaks.iter().copied().max().unwrap_or_default().max(512);
    std::array::from_fn(|i| {
        let first = i * peaks.len() / 100;
        let end = ((i + 1) * peaks.len() / 100).max(first + 1);
        level(peaks[first..end].iter().copied().max().unwrap_or(0), max)
    })
}
pub(super) fn meter(s: &Session, id: &str) -> Result<Option<Upload>, String> {
    let mic = Microphone::open(id)?;
    if s.cancelled() {
        return Ok(None);
    }
    mic.start()?;
    s.notify(Event::Started)?;
    let start = Instant::now();
    let mut last = start;
    let mut packet_at = start;
    let mut data = Vec::with_capacity(BLOCK);
    let mut high = 0;
    while !s.cancelled() && start.elapsed() < Duration::from_secs(30) {
        if s.next(Duration::from_millis(12)).is_some() {
            break;
        }
        for _ in 0..16 {
            if !mic.read(&mut data)? {
                break;
            }
            packet_at = Instant::now();
            high = high.max(peak(&data));
        }
        if packet_at.elapsed() > Duration::from_secs(3) {
            return Err(LOST.into());
        }
        if last.elapsed() >= Duration::from_millis(40) {
            s.level(level(high, 18000), start.elapsed().as_secs_f64());
            last = Instant::now();
            high = 0;
        }
    }
    Ok(None)
}
pub(super) fn record(s: &Session, id: &str) -> Result<Option<Upload>, String> {
    let mut writer = Voice::new(s.serial as u32)?;
    if s.cancelled() {
        return Ok(None);
    }
    let mic = Microphone::open(id)?;
    if s.cancelled() {
        return Ok(None);
    }
    mic.start()?;
    s.notify(Event::Started)?;
    let mut buf = Vec::with_capacity(BLOCK);
    let mut paused = false;
    let mut packet_at = Instant::now();
    let mut meter = 0;
    'capture: loop {
        if s.cancelled() {
            return Ok(None);
        }
        let delay = if paused {
            Duration::from_secs(1)
        } else {
            Duration::from_millis(12)
        };
        match s.next(delay) {
            Some(Command::Cancel) => return Ok(None),
            Some(Command::Stop) => break,
            Some(Command::Pause) if !paused => {
                mic.pause()?;
                paused = true;
                s.notify(Event::Paused(true))?;
            }
            Some(Command::Resume) if paused => {
                unsafe { mic.client.Start() }.map_err(|_| LOST)?;
                packet_at = Instant::now();
                paused = false;
                s.notify(Event::Paused(false))?;
            }
            _ => {}
        }
        if paused {
            continue;
        }
        for _ in 0..16 {
            if !mic.read(&mut buf)? {
                break;
            }
            packet_at = Instant::now();
            writer.push(&buf)?;
            let n = writer.peaks.len();
            if n >= meter + 3 {
                let p = writer.peaks[meter..].iter().copied().max().unwrap_or(0);
                s.level(level(p, 18_000), writer.samples as f64 / HZ as f64);
                meter = n;
            }
            if writer.samples == MAX {
                break 'capture;
            }
        }
        if packet_at.elapsed() > Duration::from_secs(3) {
            return Err(LOST.into());
        }
    }
    drop(mic);
    if s.cancelled() {
        return Ok(None);
    }
    s.notify(Event::Processing)?;
    let (ogg, info) = writer.finish()?;
    if s.cancelled() {
        return Ok(None);
    }
    let temp = super::make_temp(Kind::Voice)?;
    std::fs::write(&temp.0, &ogg).map_err(|_| "Не удалось сохранить голосовое сообщение.")?;
    super::upload(Kind::Voice, temp, info).map(Some)
}
#[cfg(test)]
pub(super) fn silent(seconds: usize) -> Upload {
    let mut enc = Voice::new(31).unwrap();
    enc.push(&vec![0; HZ * seconds]).unwrap();
    let (ogg, info) = enc.finish().unwrap();
    let temp = super::make_temp(Kind::Voice).unwrap();
    std::fs::write(&temp.0, ogg).unwrap();
    super::upload(Kind::Voice, temp, info).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn encode(data: &[i16]) -> (Vec<u8>, Info) {
        let mut enc = Voice::new(42).unwrap();
        for packet in data.chunks(479) {
            enc.push(packet).unwrap()
        }
        enc.finish().unwrap()
    }
    #[test]
    fn exact_granule_lacing_and_silence() {
        for n in [HZ - 1, HZ, HZ + 1, 2 * HZ + 337] {
            let (bytes, info) = encode(&vec![0; n]);
            let len = bytes.len() as u64;
            let skip = u16::from_le_bytes([bytes[38], bytes[39]]) as usize;
            assert_eq!(
                crate::secret_data::opus_duration(&mut std::io::Cursor::new(&bytes), len),
                Some(n.div_ceil(HZ) as i32)
            );
            assert_eq!(info.duration, n.div_ceil(HZ) as i32);
            assert_eq!(info.waveform, Some([0; 63]));
            let last = bytes.windows(4).rposition(|v| v == b"OggS").unwrap();
            assert_eq!(bytes[last + 5], 4);
            assert_eq!(
                u64::from_le_bytes(bytes[last + 6..last + 14].try_into().unwrap()),
                (n + skip) as u64
            );
        }
        let mut stream = Stream::new(312, 52);
        stream.push(&[1; 255]);
        stream.push(&[2; 1275]);
        assert_eq!(stream.lacing, [255, 0, 255, 255, 255, 255, 255, 0]);
        assert!(Voice::new(5).unwrap().finish().is_err());
    }
    #[test]
    fn waveform_follows_actual_non_silent_packets() {
        let mut pcm = vec![0; HZ];
        for (i, p) in pcm[HZ / 2..].iter_mut().enumerate() {
            *p = ((i as f32 * 0.047).sin() * 12_345.0) as i16;
        }
        let (bytes, info) = encode(&pcm);
        let data =
            crate::media::decode_waveform(&crate::calls_data::b64_encode(&info.waveform.unwrap()));
        assert!(data[..50].iter().all(|v| *v == 0));
        assert!(data[50..].iter().all(|v| *v >= 28));
        if let Some(dir) = std::env::var_os("HADAL_TEST_FRAMES") {
            std::fs::write(std::path::Path::new(&dir).join("hadal-voice.ogg"), bytes).unwrap();
        }
    }
}
