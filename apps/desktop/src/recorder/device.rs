use cpal::{
    FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    mpsc::{self, Receiver, Sender, SyncSender},
};
use vault::{Playback, Recording, Result};

fn error(e: impl ToString) -> String {
    e.to_string()
}

fn mono<T: Sample>(input: &[T], channels: usize) -> Vec<i16>
where
    f32: FromSample<T>,
{
    input
        .chunks_exact(channels)
        .map(|frame| {
            let sample = frame.iter().map(|&s| s.to_sample::<f32>()).sum::<f32>() / channels as f32;
            (sample.clamp(-1., 1.) * 32767.).round() as i16
        })
        .collect()
}

type ErrorTx = Sender<String>;
fn input<T: SizedSample>(
    device: &cpal::Device,
    config: &StreamConfig,
    tx: SyncSender<Vec<i16>>,
    paused: Arc<AtomicBool>,
    errors: ErrorTx,
) -> Result<Stream>
where
    f32: FromSample<T>,
{
    let channels = config.channels as usize;
    let err = errors.clone();
    let mut failed = false;
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                if !failed
                    && !paused.load(Ordering::Acquire)
                    && tx.try_send(mono(data, channels)).is_err()
                {
                    failed = true;
                    let _ = err.send("Переполнение очереди записи".into());
                }
            },
            move |e| {
                let _ = errors.send(error(e));
            },
            None,
        )
        .map_err(error)
}

pub struct Capture {
    stream: Option<Stream>,
    paused: Arc<AtomicBool>,
    writer: std::thread::JoinHandle<Recording>,
    pub errors: Receiver<String>,
    frames: Arc<AtomicU32>,
    peak: Arc<AtomicU32>,
    rate: u32,
}

impl Capture {
    pub fn take_peak(&self) -> u32 {
        self.peak.swap(0, Ordering::Relaxed)
    }
    pub fn seconds(&self) -> u32 {
        self.frames.load(Ordering::Relaxed) / self.rate
    }
    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    pub fn set_paused(&self, pause: bool) -> Result<()> {
        if self.paused() == pause {
            return Err("Состояние записи изменилось".into());
        }
        // Only change the callback gate after a successful device request.
        // On pause failure the writer must continue to receive every sample.
        if let Some(stream) = &self.stream {
            if pause {
                stream.pause().map_err(error)?;
            } else {
                stream.play().map_err(error)?;
            }
        }
        self.paused.store(pause, Ordering::Release);
        self.take_peak();
        Ok(())
    }

    pub fn finish(self) -> Result<(Recording, Option<String>)> {
        drop(self.stream);
        let recording = self
            .writer
            .join()
            .map_err(|_| "Поток записи завершился с ошибкой".to_owned())?;
        // A final write can fail after the last UI poll, even during stop.
        Ok((recording, self.errors.try_recv().ok()))
    }
    pub fn start(v: &vault::Vault, synthetic: Option<bool>) -> Result<Self> {
        let (tx, rx) = mpsc::sync_channel::<Vec<i16>>(128);
        let paused = Arc::new(AtomicBool::new(false));
        let (err, errors) = mpsc::channel();
        let (stream, rate) = if let Some(allowed) = synthetic {
            if !allowed {
                return Err("Нет доступа к микрофону".into());
            }
            let tone = (0..16000)
                .map(|i| ((i as f32 * std::f32::consts::TAU * 440. / 16000.).sin() * 4000.) as i16)
                .collect();
            tx.send(tone).map_err(error)?;
            drop(tx);
            (None, 16000)
        } else {
            // The test executable never opens a physical input device.
            if cfg!(test) {
                return Err("Нет тестового источника".into());
            }
            let device = cpal::default_host()
                .default_input_device()
                .ok_or("Микрофон недоступен")?;
            let supported = device.default_input_config().map_err(error)?;
            let config = supported.config();
            if config.channels == 0 {
                return Err("Нет канала записи".into());
            }
            let stream = match supported.sample_format() {
                SampleFormat::F64 => {
                    input::<f64>(&device, &config, tx, paused.clone(), err.clone())
                }
                SampleFormat::I8 => input::<i8>(&device, &config, tx, paused.clone(), err.clone()),
                SampleFormat::U8 => input::<u8>(&device, &config, tx, paused.clone(), err.clone()),
                SampleFormat::U32 => {
                    input::<u32>(&device, &config, tx, paused.clone(), err.clone())
                }
                SampleFormat::F32 => {
                    input::<f32>(&device, &config, tx, paused.clone(), err.clone())
                }
                SampleFormat::I16 => {
                    input::<i16>(&device, &config, tx, paused.clone(), err.clone())
                }
                SampleFormat::I32 => {
                    input::<i32>(&device, &config, tx, paused.clone(), err.clone())
                }
                SampleFormat::U16 => {
                    input::<u16>(&device, &config, tx, paused.clone(), err.clone())
                }
                _ => Err("Формат микрофона не поддерживается".into()),
            }?;
            (Some(stream), config.sample_rate.0)
        };
        let mut audio = v.start_recording(rate)?;
        let frames = Arc::new(AtomicU32::new(0));
        let count = frames.clone();
        let peak = Arc::new(AtomicU32::new(0));
        let meter = peak.clone();
        let writer = std::thread::Builder::new()
            .name("wav-writer".into())
            .spawn(move || {
                loop {
                    use std::sync::mpsc::RecvTimeoutError;
                    let chunk = match rx.recv_timeout(std::time::Duration::from_millis(250)) {
                        Ok(data) => data,
                        Err(reason) => {
                            // Persist short fragments on pause, device stall or stop.
                            if let Err(e) = audio.flush_fragment() {
                                let _ = err.send(e);
                                break;
                            }
                            if reason == RecvTimeoutError::Disconnected {
                                break;
                            }
                            continue;
                        }
                    };
                    if let Err(e) = audio.push(&chunk) {
                        let _ = err.send(e);
                        break;
                    }
                    // Measure only samples accepted by the writer, off the device callback.
                    let amplitude = chunk.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
                    meter.fetch_max(u32::from(amplitude), Ordering::Relaxed);
                    count.fetch_add(chunk.len() as u32, Ordering::Relaxed);
                }
                audio
            })
            .map_err(error)?;
        if let Some(stream) = &stream {
            stream.play().map_err(error)?
        }
        Ok(Self {
            stream,
            paused,
            writer,
            peak,
            errors,
            frames,
            rate,
        })
    }
}

fn feed(mut wav: Playback, rate: u32, tx: SyncSender<Vec<[f32; 2]>>) -> Result<()> {
    let mut phase = 0u64;
    let mut a = wav.next_stereo()?;
    let mut b = wav.next_stereo()?;
    let mut samples = Vec::with_capacity(4096);
    while let Some(left) = a {
        let right = b.unwrap_or(left);
        let fraction = phase as f32 / rate as f32;
        samples.push(std::array::from_fn(|i| {
            left[i] + (right[i] - left[i]) * fraction
        }));
        phase += wav.rate as u64;
        while phase >= rate as u64 {
            phase -= rate as u64;
            a = b;
            b = wav.next_stereo()?;
        }
        if samples.len() == 4096 {
            if tx.send(samples).is_err() {
                return Ok(());
            }
            samples = Vec::with_capacity(4096);
        }
    }
    if !samples.is_empty() {
        let _ = tx.send(samples);
    }
    Ok(())
}
fn renderer<T: SizedSample + FromSample<f32>>(
    channels: usize,
    rx: Receiver<Vec<[f32; 2]>>,
    clock: Arc<Clock>,
    done: Sender<Result<()>>,
) -> impl FnMut(&mut [T]) {
    let mut samples = Vec::new().into_iter();
    let mut ended = false;
    move |data: &mut [T]| {
        data.fill(T::EQUILIBRIUM);
        if clock.paused.load(Ordering::Relaxed) {
            return;
        }
        let gain = clock
            .volume
            .as_ref()
            .map_or(1.0, |v| v.load(Ordering::Relaxed) as f32 / 100.);
        let mut consumed = 0;
        for frame in data.chunks_exact_mut(channels) {
            if samples.len() == 0 {
                match rx.try_recv() {
                    Ok(buf) => samples = buf.into_iter(),
                    Err(mpsc::TryRecvError::Disconnected) if !ended => {
                        ended = true;
                        let _ = done.send(Ok(()));
                        break;
                    }
                    Err(_) => break,
                }
            }
            if let Some(value) = samples.next() {
                write_frame(frame, [value[0] * gain, value[1] * gain]);
                consumed += 1;
            }
        }
        clock.played.fetch_add(consumed, Ordering::Relaxed);
    }
}
fn output<T: SizedSample + FromSample<f32> + 'static>(
    device: &cpal::Device,
    config: &StreamConfig,
    rx: Receiver<Vec<[f32; 2]>>,
    clock: Arc<Clock>,
    done: Sender<Result<()>>,
) -> Result<Stream> {
    let channels = config.channels as usize;
    let errors = done.clone();
    let mut render = renderer::<T>(channels, rx, clock, done);
    device
        .build_output_stream(
            config,
            move |data, _| render(data),
            move |e| {
                let _ = errors.send(Err(error(e)));
            },
            None,
        )
        .map_err(error)
}

fn write_frame<T: SizedSample + FromSample<f32>>(frame: &mut [T], value: [f32; 2]) {
    if frame.len() == 1 {
        frame[0] = T::from_sample((value[0] + value[1]) * 0.5)
    } else {
        frame[0] = T::from_sample(value[0]);
        frame[1] = T::from_sample(value[1]);
    }
}
struct Clock {
    volume: Option<Arc<AtomicU32>>,
    paused: AtomicBool,
    played: AtomicU64,
    rate: u32,
    start: u32,
    source_rate: u32,
    frames: u32,
}
impl Clock {
    fn position(&self) -> u32 {
        let advance =
            self.played.load(Ordering::Relaxed) * self.source_rate as u64 / self.rate as u64;
        (advance + self.start as u64).min(self.frames as u64) as u32
    }
}
pub struct Player {
    pub version: vault::AudioVersion,
    clock: Arc<Clock>,
    pub path: String,
    _stream: Option<Stream>,
    pub done: Receiver<Result<()>>,
}
impl Player {
    pub fn paused(&self) -> bool {
        self.clock.paused.load(Ordering::Relaxed)
    }
    pub fn toggle(&self) {
        self.clock.paused.fetch_xor(true, Ordering::Relaxed);
    }
    pub fn position(&self) -> u32 {
        self.clock.position()
    }
    pub fn frames(&self) -> u32 {
        self.clock.frames
    }
    pub fn source_rate(&self) -> u32 {
        self.clock.source_rate
    }
    pub fn start(
        path: String,
        wav: Playback,
        start: u32,
        paused: bool,
        volume: Arc<AtomicU32>,
    ) -> Result<Self> {
        let version = wav.version.clone();
        let frames = wav.frames;
        let source_rate = wav.rate;
        let clock = |rate| {
            Arc::new(Clock {
                volume: Some(volume.clone()),
                paused: AtomicBool::new(paused),
                played: AtomicU64::new(0),
                start,
                source_rate,
                rate,
                frames,
            })
        };
        let (tx, rx) = mpsc::sync_channel(12);
        let (signal, done) = mpsc::channel();
        if cfg!(test) {
            // Exercise the same callback on a silent virtual stereo device.
            let clock = clock(48000);
            let mut render = renderer(2, rx, clock.clone(), signal.clone());
            let weak = Arc::downgrade(&clock);
            std::thread::spawn(move || {
                if let Err(e) = feed(wav, 48000, tx) {
                    let _ = signal.send(Err(e));
                }
            });
            std::thread::spawn(move || {
                let mut buf = [0f32; 960];
                while weak.strong_count() > 1 {
                    render(&mut buf);
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            });
            return Ok(Self {
                path,
                clock,
                version,
                _stream: None,
                done,
            });
        }
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("Нет устройства воспроизведения")?;
        let supported = device.default_output_config().map_err(error)?;
        let config = supported.config();
        let rate = config.sample_rate.0;
        if rate == 0 || config.channels == 0 {
            return Err("Неверные параметры воспроизведения".into());
        }
        let clock = clock(rate);
        let stream = match supported.sample_format() {
            SampleFormat::F32 => output::<f32>(&device, &config, rx, clock.clone(), signal.clone()),
            SampleFormat::I16 => output::<i16>(&device, &config, rx, clock.clone(), signal.clone()),
            SampleFormat::I32 => output::<i32>(&device, &config, rx, clock.clone(), signal.clone()),
            SampleFormat::U16 => output::<u16>(&device, &config, rx, clock.clone(), signal.clone()),
            _ => Err("Формат воспроизведения не поддерживается".into()),
        }?;
        std::thread::Builder::new()
            .name("wav-player".into())
            .spawn(move || {
                if let Err(e) = feed(wav, rate, tx) {
                    let _ = signal.send(Err(e));
                }
            })
            .map_err(error)?;
        stream.play().map_err(error)?;
        Ok(Self {
            path,
            clock,
            version,
            _stream: Some(stream),
            done,
        })
    }
}
/// Audio clock for a local video. The callback never waits for the decoder.
pub(crate) struct VideoSound {
    clock: Arc<Clock>,
    _stream: Stream,
    done: Receiver<Result<()>>,
}
impl VideoSound {
    pub(crate) fn prepare(volume: Arc<AtomicU32>) -> Result<(Self, SyncSender<Vec<[f32; 2]>>)> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("Нет устройства воспроизведения")?;
        let supported = device.default_output_config().map_err(error)?;
        let config = supported.config();
        let rate = config.sample_rate.0;
        if !(8000..=192000).contains(&rate) || config.channels == 0 {
            return Err("Неподдерживаемая частота устройства".into());
        }
        let clock = Arc::new(Clock {
            volume: Some(volume),
            paused: AtomicBool::new(true),
            played: AtomicU64::new(0),
            start: 0,
            source_rate: rate,
            rate,
            frames: u32::MAX,
        });
        let (tx, rx) = mpsc::sync_channel(8);
        let (signal, done) = mpsc::channel();
        let stream = match supported.sample_format() {
            SampleFormat::F32 => output::<f32>(&device, &config, rx, clock.clone(), signal),
            SampleFormat::I16 => output::<i16>(&device, &config, rx, clock.clone(), signal),
            SampleFormat::I32 => output::<i32>(&device, &config, rx, clock.clone(), signal),
            SampleFormat::U16 => output::<u16>(&device, &config, rx, clock.clone(), signal),
            _ => Err("Формат устройства недоступен".into()),
        }?;
        stream.play().map_err(error)?;
        Ok((
            Self {
                clock,
                _stream: stream,
                done,
            },
            tx,
        ))
    }
    pub(crate) fn rate(&self) -> u32 {
        self.clock.rate
    }
    pub(crate) fn pause(&self, value: bool) {
        self.clock.paused.store(value, Ordering::Relaxed)
    }
    pub(crate) fn elapsed_ms(&self) -> u64 {
        self.clock.played.load(Ordering::Relaxed) * 1000 / u64::from(self.rate())
    }
    pub(crate) fn finished(&self) -> bool {
        !matches!(self.done.try_recv(), Err(mpsc::TryRecvError::Empty))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pause_does_not_consume() {
        let clock = Arc::new(Clock {
            volume: None,
            paused: AtomicBool::new(true),
            played: AtomicU64::new(0),
            start: 0,
            source_rate: 48000,
            rate: 48000,
            frames: 2,
        });
        let (tx, rx) = mpsc::channel();
        let (signal, done) = mpsc::channel();
        let mut render = renderer(2, rx, clock.clone(), signal);
        tx.send(vec![[0.25, -0.5], [1., 0.5]]).unwrap();
        drop(tx);
        let mut data = [1f32; 2];
        render(&mut data);
        assert_eq!(data, [0., 0.]);
        assert_eq!(clock.position(), 0);
        clock.paused.store(false, Ordering::Relaxed);
        render(&mut data);
        assert_eq!(data, [0.25, -0.5]);
        assert_eq!(clock.position(), 1);
        clock.paused.store(true, Ordering::Relaxed);
        render(&mut data);
        assert_eq!(data, [0., 0.]);
        clock.paused.store(false, Ordering::Relaxed);
        render(&mut data);
        assert_eq!(data, [1., 0.5]);
        assert_eq!(clock.position(), 2);
        render(&mut data);
        done.try_recv().unwrap().unwrap();
    }
    #[test]
    fn stereo_output_and_clock() {
        let mut stereo = [0f32; 2];
        write_frame(&mut stereo, [0.25, -0.5]);
        assert_eq!(stereo, [0.25, -0.5]);
        let mut mono = [0f32; 1];
        write_frame(&mut mono, [0.25, -0.5]);
        assert_eq!(mono, [-0.125]);
        let clock = Clock {
            volume: None,
            paused: AtomicBool::new(false),
            played: AtomicU64::new(24000),
            start: 22050,
            source_rate: 44100,
            rate: 48000,
            frames: 50000,
        };
        assert_eq!(clock.position(), 44100);
        clock.played.store(96000, Ordering::Relaxed);
        assert_eq!(clock.position(), 50000);
    }
    #[test]
    fn mix_resample_and_finish() {
        assert_eq!(mono(&[1., -1., 0.5f32, 0.5], 2), [0, 16384]);
        let d = tempfile::tempdir().unwrap();
        let mut v = vault::Vault::open(d.path()).unwrap();
        assert!(Capture::start(&v, Some(false)).is_err());
        let (mut recording, warning) = Capture::start(&v, Some(true)).unwrap().finish().unwrap();
        assert_eq!(warning, None);
        assert_eq!(recording.seconds(), 1);
        let path = v.publish_recording(&mut recording).unwrap();
        let (tx, rx) = mpsc::sync_channel(20);
        feed(v.playback(&path).unwrap(), 48000, tx).unwrap();
        let samples: Vec<_> = rx.into_iter().flatten().collect();
        assert_eq!(samples.len(), 48000);
        assert!(samples.iter().any(|v| v[0] > 0.1) && samples.iter().all(|v| v[0] == v[1]));
    }
}
