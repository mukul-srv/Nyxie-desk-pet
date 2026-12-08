//! Local wake-word voice chat. Audio is processed on-device and is never saved.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::SampleFormat;
use serde_json::{json, Value};
use sherpa_onnx::{
    GenerationConfig, KeywordSpotter, KeywordSpotterConfig, LinearResampler, OfflineRecognizer,
    OfflineRecognizerConfig, OfflineTts, OfflineTtsConfig, OfflineTtsKittenModelConfig,
    OfflineTtsModelConfig, OnlineRecognizer, OnlineRecognizerConfig, VadModelConfig,
    VoiceActivityDetector,
};

use crate::server::{AppEvent, SharedRef};
use crate::sound::{self, Sound};
use crate::store::SpeechLanguage;

const MODEL_KWS: &str = "sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01";
const MODEL_ASR: &str = "sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11";
const MODEL_ASR_ENGLISH: &str = "sherpa-onnx-moonshine-base-en-quantized-2026-02-27";
const MODEL_TTS: &str = "kitten-nano-en-v0_1-fp16";
const TARGET_SAMPLE_RATE: i32 = 16_000;
// Keep a minimum for quiet rooms. The command gate also uses the background
// level already measured by the wake listener.
const MIN_SPEECH_RMS: f32 = 0.0055;
const WAKE_NOISE_MULTIPLIER: f32 = 1.5;
const WAKE_RMS_FLOOR: f32 = 0.003;
const WAKE_RMS_CEILING: f32 = 0.012;
const WAKE_PREROLL_CHUNKS: usize = 18;
const SPEECH_IDLE: Duration = Duration::from_secs(12);
const END_OF_SPEECH: Duration = Duration::from_millis(2500);
const SEGMENT_SILENCE_SAMPLES: usize = TARGET_SAMPLE_RATE as usize * 9 / 10;
const MAX_UTTERANCE: Duration = Duration::from_secs(45);
const MIN_VOICE_ONSET_SAMPLES: usize = (TARGET_SAMPLE_RATE as usize * 30) / 1000;
const ASR_LEFT_CONTEXT: [f32; TARGET_SAMPLE_RATE as usize / 4] = [0.0; TARGET_SAMPLE_RATE as usize / 4];
const ASR_RIGHT_CONTEXT: [f32; TARGET_SAMPLE_RATE as usize / 2] = [0.0; TARGET_SAMPLE_RATE as usize / 2];
const PLAYBACK_GAIN: f32 = 0.35;
const WAKE_KEYWORDS: &str = include_str!("../assets/voice/nyxie.keywords.txt");

struct VoiceModels {
    kws: PathBuf,
    asr: PathBuf,
    english_asr: PathBuf,
    vad: PathBuf,
    tts: PathBuf,
    lexicon: PathBuf,
}

#[derive(Default)]
struct SpeechSession {
    recognizer: Option<(SpeechLanguage, SpeechRecognizer)>,
    vad: Option<VoiceActivityDetector>,
    tts: Option<OfflineTts>,
}

impl SpeechSession {
    fn idle(&mut self) {
        if self.recognizer.take().is_some() {
            self.tts = None;
            self.vad = None;
            crate::log("voice: released speech models after idle");
        }
    }
}

impl VoiceModels {
    fn new() -> Self {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("nyxie")
            .join("voice-models");
        Self {
            kws: base.join(MODEL_KWS),
            asr: base.join(MODEL_ASR),
            english_asr: base.join(MODEL_ASR_ENGLISH),
            vad: base.join("silero_vad.onnx"),
            tts: base.join(MODEL_TTS),
            lexicon: base.join("nyxie-lexicon.txt"),
        }
    }

    fn ready(&self) -> bool {
        [
            self.kws
                .join("encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx"),
            self.kws
                .join("decoder-epoch-12-avg-2-chunk-16-left-64.onnx"),
            self.kws
                .join("joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx"),
            self.kws.join("tokens.txt"),
            self.kws.join("bpe.model"),
        ]
        .iter()
        .all(|path| path.is_file())
            && (Self::asr_ready(&self.asr, &NEMOTRON_FILES) || Self::asr_ready(&self.english_asr, &ENGLISH_FILES))
    }

    fn asr_ready(path: &std::path::Path, files: &[&str]) -> bool {
        files.iter().copied().chain(["tokens.txt"]).all(|file| path.join(file).is_file())
    }

    fn recognizer(&self, language: SpeechLanguage) -> Result<SpeechRecognizer, String> {
        // The larger multilingual model hears accents and names better; the small
        // English one is the fallback when it isn't installed.
        if language == SpeechLanguage::English && !Self::asr_ready(&self.asr, &NEMOTRON_FILES) && Self::asr_ready(&self.english_asr, &ENGLISH_FILES) {
            return create_english_recognizer(&self.english_asr).map(SpeechRecognizer::English);
        }
        if !Self::asr_ready(&self.asr, &NEMOTRON_FILES) {
            return Err("Install the voice models to use this speech language.".into());
        }
        let locale = match language {
            SpeechLanguage::English => "en",
            SpeechLanguage::Hindi => "hi",
            SpeechLanguage::Mixed => "auto",
        };
        create_recognizer(&self.asr).map(|model| SpeechRecognizer::Streaming(model, locale))
    }
}

pub fn spawn(shared: SharedRef, tx: mpsc::Sender<AppEvent>) {
    thread::Builder::new()
        .name("nyxie-voice".into())
        .spawn(move || loop {
            if !voice_enabled(&shared) {
                set_status(&shared, "off");
                thread::sleep(Duration::from_millis(500));
                continue;
            }
            let models = VoiceModels::new();
            if !models.ready() {
                set_status(&shared, "models_missing");
                thread::sleep(Duration::from_secs(3));
                continue;
            }
            crate::log("voice: local models found; starting wake listener");
            if let Err(error) = run_wake_listener(&shared, &tx, &models) {
                crate::log(&format!("voice listener unavailable: {error}"));
                set_status(&shared, "mic_unavailable");
                thread::sleep(Duration::from_secs(3));
            }
        })
        .expect("start Nyxie's local voice worker");
}

fn voice_enabled(shared: &SharedRef) -> bool {
    shared
        .lock()
        .map(|sh| sh.store.prefs.voice_enabled)
        .unwrap_or(false)
}

fn spoken_replies(shared: &SharedRef) -> bool {
    shared.lock().is_ok_and(|sh| sh.store.prefs.spoken_replies)
}

fn cat_sounds(shared: &SharedRef) -> bool {
    shared.lock().is_ok_and(|sh| sh.store.prefs.sounds)
}

fn set_status(shared: &SharedRef, status: &str) {
    if let Ok(mut sh) = shared.lock() {
        sh.live.voice_status = status.to_string();
        if !matches!(status, "listening" | "thinking") {
            sh.live.voice_partial.clear();
        }
    }
}

/// Start Windows' package-aware microphone consent flow from a UI thread. CPAL's low-level
/// MMDevice activation cannot show the packaged app's permission prompt on its own.
#[cfg(windows)]
pub fn request_microphone_access_async() -> Result<(), String> {
    use windows::Foundation::{AsyncActionCompletedHandler, AsyncStatus};
    use windows::Media::Capture::{
        MediaCapture, MediaCaptureInitializationSettings, StreamingCaptureMode,
    };
    use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_SINGLETHREADED};

    unsafe { RoInitialize(RO_INIT_SINGLETHREADED) }
        .map_err(|e| format!("Windows microphone consent initialization failed: {e}"))?;
    let result = (|| {
        let capture = MediaCapture::new()
            .map_err(|e| format!("Windows microphone capture activation failed: {e}"))?;
        let settings = MediaCaptureInitializationSettings::new()
            .map_err(|e| format!("Windows microphone settings failed: {e}"))?;
        settings
            .SetStreamingCaptureMode(StreamingCaptureMode::Audio)
            .map_err(|e| format!("Windows microphone mode setup failed: {e}"))?;
        let operation = capture
            .InitializeWithSettingsAsync(&settings)
            .map_err(|e| format!("Windows microphone initialization request failed: {e}"))?;
        let completed = AsyncActionCompletedHandler::new(move |operation, status| {
            if status == AsyncStatus::Completed {
                if let Some(operation) = operation {
                    match operation.GetResults() {
                        Ok(()) => crate::log("Windows microphone permission granted."),
                        Err(e) => crate::log(&format!(
                            "Windows microphone permission or initialization failed: {e}"
                        )),
                    }
                } else {
                    crate::log(
                        "Windows microphone initialization completed without a result handle.",
                    );
                }
            } else {
                crate::log(&format!(
                    "Windows microphone initialization finished with async status {status:?}"
                ));
            }
            Ok(())
        });
        operation
            .SetCompleted(&completed)
            .map_err(|e| format!("Windows microphone permission callback setup failed: {e}"))?;
        drop(capture);
        Ok(())
    })();
    unsafe { RoUninitialize() };
    result
}

#[cfg(not(windows))]
pub fn request_microphone_access_async() -> Result<(), String> {
    Ok(())
}

fn input_audio() -> Result<(cpal::Stream, Receiver<Vec<f32>>, u32, String), String> {
    let host = cpal::default_host();
    let device = host
        .default_input_device()
        .ok_or_else(|| "No default microphone is available.".to_string())?;
    let device_name = device
        .name()
        .unwrap_or_else(|_| "unnamed input device".into());
    let supported = device.default_input_config().map_err(|e| e.to_string())?;
    let sample_rate = supported.sample_rate().0;
    let channels = supported.channels() as usize;
    let config = supported.config();
    // Keep enough recent audio to cover local TTS synthesis latency. Playback
    // drains this queue for barge-in before any synthesized audio is emitted.
    let (tx, rx) = mpsc::sync_channel::<Vec<f32>>(1024);
    let report_error = |error| crate::log(&format!("microphone stream error: {error}"));

    let stream = match supported.sample_format() {
        SampleFormat::F32 => {
            let tx = tx.clone();
            device.build_input_stream(
                &config,
                move |data: &[f32], _| {
                    let mono = data
                        .chunks(channels)
                        .map(|frame| frame.iter().copied().sum::<f32>() / channels as f32)
                        .collect();
                    let _ = tx.try_send(mono);
                },
                report_error,
                None,
            )
        }
        SampleFormat::I16 => {
            let tx = tx.clone();
            device.build_input_stream(
                &config,
                move |data: &[i16], _| {
                    let mono = data
                        .chunks(channels)
                        .map(|frame| {
                            frame.iter().map(|s| *s as f32 / 32768.0).sum::<f32>() / channels as f32
                        })
                        .collect();
                    let _ = tx.try_send(mono);
                },
                report_error,
                None,
            )
        }
        SampleFormat::U16 => device.build_input_stream(
            &config,
            move |data: &[u16], _| {
                let mono = data
                    .chunks(channels)
                    .map(|frame| {
                        frame
                            .iter()
                            .map(|s| (*s as f32 - 32768.0) / 32768.0)
                            .sum::<f32>()
                            / channels as f32
                    })
                    .collect();
                let _ = tx.try_send(mono);
            },
            report_error,
            None,
        ),
        other => return Err(format!("Unsupported microphone format: {other:?}")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok((stream, rx, sample_rate, device_name))
}

fn make_resampler(input_rate: u32) -> Result<Option<LinearResampler>, String> {
    if input_rate as i32 == TARGET_SAMPLE_RATE {
        Ok(None)
    } else {
        LinearResampler::create(input_rate as i32, TARGET_SAMPLE_RATE)
            .map(Some)
            .ok_or_else(|| "Could not resample microphone audio.".to_string())
    }
}

fn to_16khz(samples: &[f32], resampler: Option<&LinearResampler>) -> Vec<f32> {
    match resampler {
        Some(resampler) => resampler.resample(samples, false),
        None => samples.to_vec(),
    }
}

fn audio_level(samples: &[f32]) -> f32 {
    let (sum, power) = samples.iter().fold((0.0, 0.0), |(sum, power), &sample| {
        (sum + sample, power + sample * sample)
    });
    let count = samples.len() as f32;
    // Remove a constant microphone offset before measuring audio energy.
    (power / count - (sum / count).powi(2)).max(0.0).sqrt()
}

fn create_keyword_spotter(models: &VoiceModels) -> Result<KeywordSpotter, String> {
    // sherpa-onnx's Python binding and upstream examples load custom keyword
    // lists from a file. Use that same path here instead of the lower-level
    // keywords_buf FFI field, which can terminate the packaged Windows process
    // while sherpa parses dynamically supplied BPE phrases.
    let keyword_file = models.kws.join("nyxie-keywords.txt");
    std::fs::write(&keyword_file, WAKE_KEYWORDS)
        .map_err(|e| format!("Could not write Nyxie's wake-word list: {e}"))?;
    let mut config = KeywordSpotterConfig::default();
    config.model_config.transducer.encoder = Some(
        models
            .kws
            .join("encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx")
            .to_string_lossy()
            .into_owned(),
    );
    config.model_config.transducer.decoder = Some(
        models
            .kws
            .join("decoder-epoch-12-avg-2-chunk-16-left-64.onnx")
            .to_string_lossy()
            .into_owned(),
    );
    config.model_config.transducer.joiner = Some(
        models
            .kws
            .join("joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx")
            .to_string_lossy()
            .into_owned(),
    );
    config.model_config.tokens = Some(models.kws.join("tokens.txt").to_string_lossy().into_owned());
    config.model_config.bpe_vocab =
        Some(models.kws.join("bpe.model").to_string_lossy().into_owned());
    config.model_config.modeling_unit = Some("bpe".into());
    config.model_config.provider = Some("cpu".into());
    config.model_config.num_threads = 1;
    config.keywords_file = Some(keyword_file.to_string_lossy().into_owned());
    config.keywords_score = 1.5;
    config.keywords_threshold = 0.25;
    KeywordSpotter::create(&config).ok_or_else(|| "Could not load Nyxie's wake-word model.".into())
}

const NEMOTRON_FILES: [&str; 3] = ["encoder.int8.onnx", "decoder.int8.onnx", "joiner.int8.onnx"];
const ENGLISH_FILES: [&str; 2] = ["encoder_model.ort", "decoder_model_merged.ort"];

enum SpeechRecognizer {
    English(OfflineRecognizer),
    Streaming(OnlineRecognizer, &'static str),
}

enum SpeechSegment {
    Buffered(Vec<f32>),
    Streaming(sherpa_onnx::OnlineStream),
}

impl SpeechSegment {
    fn accept(&mut self, samples: &[f32]) {
        match self {
            Self::Buffered(audio) => audio.extend_from_slice(samples),
            Self::Streaming(stream) => stream.accept_waveform(TARGET_SAMPLE_RATE, samples),
        }
    }
}

fn create_recognizer(path: &std::path::Path) -> Result<OnlineRecognizer, String> {
    let mut config = OnlineRecognizerConfig::default();
    let [encoder, decoder, joiner] = NEMOTRON_FILES.map(|name| path.join(name).to_string_lossy().into_owned());
    config.model_config.transducer.encoder = Some(encoder);
    config.model_config.transducer.decoder = Some(decoder);
    config.model_config.transducer.joiner = Some(joiner);
    config.model_config.tokens = Some(path.join("tokens.txt").to_string_lossy().into_owned());
    config.model_config.provider = Some("cpu".into());
    config.model_config.num_threads = 1;
    // A decoder segment can finish while the user is still composing a request.
    config.enable_endpoint = false;
    config.decoding_method = Some("greedy_search".into());
    OnlineRecognizer::create(&config)
        .ok_or_else(|| "Could not load Nyxie's speech recognizer.".into())
}

fn create_english_recognizer(path: &std::path::Path) -> Result<OfflineRecognizer, String> {
    let mut config = OfflineRecognizerConfig::default();
    let [encoder, decoder] = ENGLISH_FILES.map(|name| path.join(name).to_string_lossy().into_owned());
    config.model_config.moonshine.encoder = Some(encoder);
    config.model_config.moonshine.merged_decoder = Some(decoder);
    config.model_config.tokens = Some(path.join("tokens.txt").to_string_lossy().into_owned());
    config.model_config.provider = Some("cpu".into());
    config.model_config.num_threads = 1;
    OfflineRecognizer::create(&config).ok_or_else(|| "Could not load Nyxie's English speech recognizer.".into())
}

fn create_speech_detector(path: &std::path::Path) -> Option<VoiceActivityDetector> {
    if !path.is_file() { return None; }
    let mut config = VadModelConfig {
        sample_rate: TARGET_SAMPLE_RATE,
        num_threads: 1,
        provider: Some("cpu".into()),
        ..Default::default()
    };
    config.silero_vad.model = Some(path.to_string_lossy().into_owned());
    config.silero_vad.window_size = 512;
    config.silero_vad.threshold = 0.45;
    config.silero_vad.min_speech_duration = 0.10;
    config.silero_vad.min_silence_duration = 0.12;
    config.silero_vad.max_speech_duration = MAX_UTTERANCE.as_secs_f32();
    VoiceActivityDetector::create(&config, 60.0)
}

fn feed_wake_audio(
    kws: &KeywordSpotter,
    stream: &sherpa_onnx::OnlineStream,
    samples: &[f32],
) -> bool {
    stream.accept_waveform(TARGET_SAMPLE_RATE, samples);
    while kws.is_ready(stream) {
        kws.decode(stream);
        if kws
            .get_result(stream)
            .is_some_and(|result| !result.keyword.is_empty())
        {
            return true;
        }
    }
    false
}

fn run_wake_listener(
    shared: &SharedRef,
    tx: &mpsc::Sender<AppEvent>,
    models: &VoiceModels,
) -> Result<(), String> {
    set_status(shared, "starting");
    set_status(shared, "requesting_mic");
    crate::log("voice: loading local wake-word spotter");
    let kws = create_keyword_spotter(models)?;
    crate::log("voice: wake-word spotter ready");
    let kws_stream = kws.create_stream();
    let mut speech = SpeechSession::default();
    let mut last_conversation = Instant::now();
    let mut offered_notification = None;
    if !crate::teach::learned().is_empty() {
        crate::desktop::cached_app_names(); // warm it before the first request
    }
    let (audio_stream, rx, input_rate, device_name) = input_audio()?;
    crate::log(&format!("voice: microphone stream opened ({device_name})"));
    let resampler = make_resampler(input_rate)?;
    set_status(shared, "wake_listening");
    crate::log(&format!(
        "local wake listener active ({input_rate} Hz microphone input: {device_name})"
    ));
    // A cheap energy gate prevents the wake model from running against steady
    // room noise. Keep a short ring buffer so the first syllable is replayed as
    // soon as voice activity rises above the measured noise floor.
    let mut wake_preroll = VecDeque::<Vec<f32>>::with_capacity(WAKE_PREROLL_CHUNKS);
    let mut wake_noise_floor = 0.0045_f32;
    let mut wake_audio_active = false;
    let mut last_wake_activity = Instant::now();

    while voice_enabled(shared) {
        if last_conversation.elapsed() >= SPEECH_IDLE {
            speech.idle();
        }
        let lesson = shared.lock().ok().and_then(|sh| sh.live.teach.clone());
        if let Some((meant, until)) = lesson {
            if until >= crate::server::unix_now() {
                teach(shared, tx, &kws, &kws_stream, models, &mut speech, &rx, resampler.as_ref(), wake_noise_floor, &meant);
                last_conversation = Instant::now();
                kws.reset(&kws_stream);
                wake_preroll.clear();
                wake_audio_active = false;
                set_status(shared, "wake_listening");
            }
            if let Ok(mut sh) = shared.lock() {
                sh.live.teach = None;
            }
        }
        // A bubble is easy to miss, so say reminders out loud too.
        let reminder = shared.lock().ok().and_then(|mut sh| sh.live.spoken_reminder.take());
        if let Some(text) = reminder.filter(|_| spoken_replies(shared)) {
            if speech.tts.is_none() {
                speech.tts = create_tts(models).ok();
            }
            if let Some(tts) = &speech.tts {
                set_status(shared, "speaking");
                if let Err(error) = speak(&crate::hindi::for_voice(&text), "", tts, &rx, resampler.as_ref(), &kws, &kws_stream) {
                    crate::log(&format!("local speech output failed: {error}"));
                }
                set_status(shared, "wake_listening");
            }
            last_conversation = Instant::now();
            continue;
        }
        if let Some((id, _)) = active_notification_prompt(shared)
            .filter(|(id, _)| Some(*id) != offered_notification)
        {
            offered_notification = Some(id);
            kws.reset(&kws_stream);
            converse(
                shared, tx, &kws, &kws_stream, models, &mut speech, &rx,
                resampler.as_ref(), &mut Vec::new(), &mut VecDeque::new(), wake_noise_floor, true,
            );
            last_conversation = Instant::now();
            wake_preroll.clear();
            wake_audio_active = false;
            set_status(shared, "wake_listening");
            continue;
        }
        let chunk = match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(chunk) => chunk,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err("Microphone audio stream stopped.".into())
            }
        };
        if chunk.is_empty() {
            continue;
        }
        let rms = audio_level(&chunk);
        let mut heard_wake = false;
        let wake_gate =
            (wake_noise_floor * WAKE_NOISE_MULTIPLIER).clamp(WAKE_RMS_FLOOR, WAKE_RMS_CEILING);
        if !wake_audio_active && rms < wake_gate {
            wake_noise_floor = (wake_noise_floor * 0.98 + rms * 0.02).clamp(0.001, 0.03);
            if wake_preroll.len() == WAKE_PREROLL_CHUNKS {
                wake_preroll.pop_front();
            }
            wake_preroll.push_back(chunk);
            continue;
        }
        if !wake_audio_active {
            wake_audio_active = true;
            last_wake_activity = Instant::now();
            while let Some(preroll) = wake_preroll.pop_front() {
                let preroll = to_16khz(&preroll, resampler.as_ref());
                if feed_wake_audio(&kws, &kws_stream, &preroll) {
                    heard_wake = true;
                    break;
                }
            }
            wake_preroll.clear();
        } else if rms >= wake_gate {
            last_wake_activity = Instant::now();
        }
        let samples = to_16khz(&chunk, resampler.as_ref());
        if !heard_wake {
            heard_wake = feed_wake_audio(&kws, &kws_stream, &samples);
        }
        if heard_wake {
            kws.reset(&kws_stream);
            wake_audio_active = false;
            wake_preroll.clear();
        } else if wake_audio_active && last_wake_activity.elapsed() >= Duration::from_millis(650) {
            kws.reset(&kws_stream);
            wake_audio_active = false;
            wake_preroll.clear();
        }
        if heard_wake {
            crate::log("local wake phrase detected");
            if cat_sounds(shared) {
                sound::play(Sound::Trill);
            }
            // Show the listening dots immediately and keep draining the live mic queue.
            // Sleeping here let its small bounded buffer overflow, dropping the user's
            // command when it followed the wake word quickly.
            set_status(shared, "listening");
            let mut history = Vec::<Value>::new();
            let mut initial_audio = VecDeque::from([samples]);
            converse(
                shared,
                tx,
                &kws,
                &kws_stream,
                models,
                &mut speech,
                &rx,
                resampler.as_ref(),
                &mut history,
                &mut initial_audio,
                wake_noise_floor,
                false,
            );
            last_conversation = Instant::now();
            set_status(shared, "wake_listening");
        }
    }
    drop(audio_stream);
    set_status(shared, "off");
    Ok(())
}

fn active_notification_prompt(shared: &SharedRef) -> Option<(u64, u64)> {
    let mut sh = shared.lock().ok()?;
    match sh.live.notification_prompt {
        Some((id, until)) if until >= crate::server::unix_now() => Some((id, until)),
        Some(_) => {
            sh.live.notification_prompt = None;
            None
        }
        None => None,
    }
}

fn load_recognizer(
    shared: &SharedRef,
    tx: &mpsc::Sender<AppEvent>,
    models: &VoiceModels,
    speech: &mut SpeechSession,
    rx: &Receiver<Vec<f32>>,
) -> bool {
    let language = shared.lock().map(|sh| sh.store.prefs.speech_language).unwrap_or_default();
    if speech.recognizer.as_ref().is_none_or(|(loaded, _)| *loaded != language) {
        speech.recognizer = None;
        let started = Instant::now();
        match models.recognizer(language) {
            Ok(recognizer) => {
                crate::log(&format!("voice: {language:?} recognizer ready in {:?}", started.elapsed()));
                speech.recognizer = Some((language, recognizer));
                speech.vad = create_speech_detector(&models.vad);
            }
            Err(error) => {
                crate::log(&format!("voice: {error}"));
                let _ = tx.send(AppEvent::Say(format!("Mukul, my speech recognizer couldn't start. {error}")));
                while rx.try_recv().is_ok() {}
                return false;
            }
        }
    }
    true
}

/// Hear a word three times and save how the recognizer wrote it. Nothing heard
/// here is routed as a command.
fn teach(
    shared: &SharedRef,
    tx: &mpsc::Sender<AppEvent>,
    kws: &KeywordSpotter,
    kws_stream: &sherpa_onnx::OnlineStream,
    models: &VoiceModels,
    speech: &mut SpeechSession,
    rx: &Receiver<Vec<f32>>,
    resampler: Option<&LinearResampler>,
    ambient_rms: f32,
    meant: &str,
) {
    if !load_recognizer(shared, tx, models, speech, rx) {
        return;
    }
    if spoken_replies(shared) && speech.tts.is_none() {
        speech.tts = create_tts(models).ok();
    }
    let say = |bubble: String, spoken: &str, tts: Option<&OfflineTts>| {
        let _ = tx.send(AppEvent::Say(bubble));
        if let Some(tts) = tts.filter(|_| spoken_replies(shared)) {
            set_status(shared, "speaking");
            if let Err(error) = speak(&crate::hindi::for_voice(spoken), "", tts, rx, resampler, kws, kws_stream) {
                crate::log(&format!("local speech output failed: {error}"));
            }
        }
    };
    let mut heard = Vec::new();
    for turn in 1..=3 {
        let spoken = if turn == 1 { format!("Say {meant}, one time now.") } else { "Again.".into() };
        say(format!("Say “{meant}” ({turn} of 3)"), &spoken, speech.tts.as_ref());
        // Her own prompt, and anything said before it, is not the answer.
        while rx.try_recv().is_ok() {}
        set_status(shared, "listening");
        let Some((_, recognizer)) = speech.recognizer.as_ref() else { return };
        let Some(transcript) = recognize_utterance(
            shared, recognizer, speech.vad.as_ref(), rx, resampler, &mut VecDeque::new(),
            Duration::from_secs(12), ambient_rms,
        ) else {
            break;
        };
        heard.push(transcript);
    }
    // Teaching may wait for the app list; later requests only use the cache.
    let targets = crate::teach::Targets::gather(shared, crate::desktop::installed_app_names());
    // The server edits the same file while holding this lock.
    let result = {
        let _guard = shared.lock();
        crate::teach::remember(meant, &heard, &targets)
    };
    let reply = match result {
        _ if heard.is_empty() => "I didn't hear it, so I learned nothing.".into(),
        Ok(lesson) => lesson.note(meant),
        Err(error) => error.to_string(),
    };
    if let Ok(mut sh) = shared.lock() {
        sh.live.teach_note.clone_from(&reply);
    }
    set_status(shared, "wake_listening");
    say(reply.clone(), &reply, speech.tts.as_ref());
}

fn converse(
    shared: &SharedRef,
    tx: &mpsc::Sender<AppEvent>,
    kws: &KeywordSpotter,
    kws_stream: &sherpa_onnx::OnlineStream,
    models: &VoiceModels,
    speech: &mut SpeechSession,
    rx: &Receiver<Vec<f32>>,
    resampler: Option<&LinearResampler>,
    history: &mut Vec<Value>,
    initial_audio: &mut VecDeque<Vec<f32>>,
    ambient_rms: f32,
    mut notification_prompt: bool,
) -> bool {
    set_status(shared, "listening");
    if !load_recognizer(shared, tx, models, speech, rx) {
        return false;
    }
    let (_, recognizer) = speech.recognizer.as_ref().unwrap();
    let mut first_turn = true;
    let mut prompt = true;
    let mut heard_request = false;

    loop {
        if !voice_enabled(shared) {
            set_status(shared, "off");
            return heard_request;
        }
        set_status(shared, if prompt { "listening" } else { "followup" });
        let timeout = if first_turn { 15 } else { 9 };
        let Some(transcript) = recognize_utterance(
            shared,
            recognizer,
            speech.vad.as_ref(),
            rx,
            resampler,
            initial_audio,
            Duration::from_secs(timeout),
            ambient_rms,
        ) else {
            if first_turn {
                crate::log("no speech command recognized in voice window");
                if !notification_prompt {
                    let _ = tx.send(AppEvent::Say(
                        "I didn't catch that, Mukul. Try saying it again, nyah :3".into(),
                    ));
                }
            }
            return heard_request;
        };
        first_turn = false;
        if transcript.is_empty() {
            return heard_request;
        }
        let mut learned = crate::teach::learned();
        if !learned.is_empty() {
            learned = crate::teach::Targets::gather(shared, crate::desktop::cached_app_names()).filter(learned);
        }
        let transcript = crate::teach::apply(&transcript, &learned);
        // Right after the wake word, its tail is often transcribed as words.
        let transcript = if prompt { after_wake_echo(&transcript).to_string() } else { transcript };
        if transcript.is_empty() || is_wake_name(&transcript) {
            // The wake-word meow already acknowledged her; keep the listening
            // indicator visible while waiting for the actual request.
            notification_prompt = false;
            prompt = true;
            if cat_sounds(shared) {
                sound::play(Sound::Mrrp);
            }
            continue;
        }
        let mut words = transcript.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty());
        let first = words.next().unwrap_or("");
        let wake_word = if first.eq_ignore_ascii_case("hey") { words.next().unwrap_or("") } else { first };
        if is_wake_name(wake_word) {
            notification_prompt = false;
        }
        heard_request = true;
        if let Ok(mut sh) = shared.lock() {
            let text = crate::hindi::for_voice(&transcript);
            sh.live.voice_last_input.clone_from(&text);
            sh.live.voice_partial = text;
            sh.live.voice_status = "thinking".into();
        }
        crate::log(&format!(
            "local speech recognized ({} characters)",
            transcript.len()
        ));

        history.push(json!({"role": "user", "content": transcript.clone()}));
        if history.len() > 12 {
            history.drain(..history.len() - 12);
        }

        if crate::intent::command_body_raw(&transcript).trim_matches(|c: char| !c.is_alphanumeric()).eq_ignore_ascii_case("stop listening") {
            if let Ok(mut sh) = shared.lock() {
                sh.store.prefs.voice_enabled = false;
                sh.store.save();
            }
            let reply = "Voice listening is off. You can turn it back on in Settings.";
            let _ = tx.send(AppEvent::Say(reply.into()));
            return heard_request;
        }

        // The answer to "Which profile?" goes to chat even during a notification prompt.
        let choosing = shared.lock().is_ok_and(|sh| {
            sh.live.pending_profile.as_ref().is_some_and(|pending| pending.until >= crate::server::unix_now())
        });
        let result = if notification_prompt && !choosing {
            // A "yes" here answers the notification, not an older guess.
            if let Ok(mut sh) = shared.lock() {
                sh.live.pending_guess = None;
            }
            let (response, asked) = crate::browser::interactive(|| crate::ai::direct_notification_response(shared, &transcript));
            if let Some(pending) = asked {
                Ok(crate::ai::ask_profile(shared, pending))
            } else if let Some(response) = response {
                response
            } else if let Some(reply) = crate::nyxie::quick(shared, tx, &transcript) {
                Ok((reply, vec!["Nyxie quip".into()]))
            } else {
                return heard_request;
            }
        } else {
            crate::guess::with_voice(true, || crate::ai::chat(shared, tx, history))
        };
        let (draft, action_attempted, notification_read) = match result {
            // A requested activity is the reply. Return to wake listening
            // so a spoken acknowledgment cannot cover the scene.
            Ok((_, did)) if did.iter().any(|action| action == "pet activity") => {
                return heard_request;
            }
            Ok((reply, did)) => (reply, !did.is_empty(), did.iter().any(|action| action == crate::ai::READ_NOTIFICATION_ACTION)),
            Err(error) => {
                crate::log(&format!("voice chat failed: {error}"));
                (
                    format!("I heard “{transcript}”. That isn't a command I know, and I couldn't reach Ollama, nyah."),
                    false,
                    false,
                )
            }
        };
        // Speech and the bubble follow the same English-first policy as chat.
        let answer = if notification_read || draft.starts_with("Wikipedia found ") {
            draft
        } else {
            crate::ai::enforce_reply_language(
                &draft,
                crate::ai::explicitly_requests_hinglish(&transcript),
                action_attempted,
            )
        };
        history.push(json!({"role": "assistant", "content": answer.clone()}));
        if history.len() > 12 {
            history.drain(..history.len() - 12);
        }
        let event = if notification_read { AppEvent::ReadNotification(answer.clone()) } else { AppEvent::Say(answer.clone()) };
        let _ = tx.send(event);

        if voice_enabled(shared) && spoken_replies(shared) {
            let category = shared
                .lock()
                .map(|sh| sh.live.category.clone())
                .unwrap_or_default();
            set_status(shared, "speaking");
            let result = if let Some(tts) = &speech.tts {
                Ok(tts)
            } else {
                create_tts(models).map(|tts| &*speech.tts.insert(tts))
            }.and_then(|tts| speak(&crate::hindi::for_voice(&answer), &category, tts, rx, resampler, kws, kws_stream));
            match result {
                Ok(Some(audio)) => {
                    crate::log("wake phrase detected during speech; audio interrupted");
                    notification_prompt = false;
                    if cat_sounds(shared) {
                        sound::play(Sound::Mrrp);
                    }
                    *initial_audio = audio;
                    prompt = true;
                    continue;
                }
                Ok(None) => {}
                Err(error) => {
                    crate::log(&format!("local speech output failed: {error}"));
                    if cat_sounds(shared) {
                        sound::play(Sound::Purr);
                    }
                }
            }
        }
        // Without playback nothing drained the mic: talk during a slow reply is not a command.
        if !spoken_replies(shared) {
            while rx.try_recv().is_ok() {}
        }
        if notification_prompt && active_notification_prompt(shared).is_none() {
            return heard_request;
        }
        if !voice_enabled(shared) {
            set_status(shared, "off");
            return heard_request;
        }
        // Keep the follow-up window open without showing recording dots. A new
        // transcript switches the overlay back to active listening.
        prompt = false;
    }
}

/// Drop leading words that are really "Nyxie" as the recognizer writes it.
fn after_wake_echo(text: &str) -> &str {
    const ECHOES: &[&[&str]] = &[
        &["next", "thing"], &["next", "see"], &["next", "we"], &["nick", "see"], &["hey"], &["nyx"], &["nyxie"],
        &["nixie"], &["nixi"], &["nicky"], &["mixy"], &["mix", "in", "hot"], &["mix", "in"], &["mixing"],
        &["next", "c"], &["next", "here"], &["see"], &["sea"], &["c"],
    ];
    let mut rest = text;
    'words: loop {
        rest = rest.trim_start_matches(|c: char| !c.is_alphanumeric());
        // "Next, open ..." but not "next song".
        if rest.get(..5).is_some_and(|head| head.eq_ignore_ascii_case("next,")) {
            rest = &rest[5..];
            continue;
        }
        for echo in ECHOES {
            let mut tail = rest;
            let matched = echo.iter().all(|word| {
                tail = tail.trim_start_matches(|c: char| !c.is_alphanumeric());
                let end = tail.find(|c: char| !c.is_alphanumeric()).unwrap_or(tail.len());
                let same = tail[..end].eq_ignore_ascii_case(word);
                tail = &tail[end..];
                same
            });
            if matched {
                rest = tail;
                continue 'words;
            }
        }
        return rest;
    }
}

#[cfg(test)]
#[test]
fn drops_the_echo_of_the_wake_word() {
    for only_echo in ["C.", "See", "Next thing", "Mixing", "Next, see. Next, see."] {
        assert_eq!(after_wake_echo(only_echo), "", "{only_echo}");
    }
    assert_eq!(after_wake_echo("See Remind me to drink water"), "Remind me to drink water");
    assert_eq!(after_wake_echo("Next song please"), "Next song please");
    assert_eq!(after_wake_echo("Next, open the Calculator."), "open the Calculator.");
    assert_eq!(after_wake_echo("Mixy Open Calculator"), "Open Calculator");
    assert_eq!(after_wake_echo("What time is it?"), "What time is it?");
}

fn is_wake_name(text: &str) -> bool {
    let name = text
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect::<String>();
    matches!(
        name.as_str(),
        "nyx" | "nyxie" | "nixie" | "heynyx" | "heynyxie" | "heynixie"
    )
}

fn recognize_utterance(
    shared: &SharedRef,
    recognizer: &SpeechRecognizer,
    vad: Option<&VoiceActivityDetector>,
    rx: &Receiver<Vec<f32>>,
    resampler: Option<&LinearResampler>,
    initial_audio: &mut VecDeque<Vec<f32>>,
    timeout: Duration,
    ambient_rms: f32,
) -> Option<String> {
    if let Ok(mut sh) = shared.lock() { sh.live.voice_partial.clear(); }
    if let Some(vad) = vad { vad.reset(); }
    let mut active = None::<SpeechSegment>;
    let onset_deadline = Instant::now() + timeout;
    let mut speech_deadline = None;
    let mut completed = String::new();
    let mut partial = String::new();
    let mut next_partial = Instant::now();
    let mut loud_samples = 0;
    let mut quiet_samples = 0_usize;
    let turn_silence = (END_OF_SPEECH.as_millis() as usize * TARGET_SAMPLE_RATE as usize) / 1000;
    let speech_rms = (ambient_rms * 1.45).clamp(MIN_SPEECH_RMS, WAKE_RMS_CEILING);
    let mut last_audio = Instant::now();
    let mut pre_roll = VecDeque::<Vec<f32>>::with_capacity(24);
    while Instant::now() < speech_deadline.unwrap_or(onset_deadline) && voice_enabled(shared) {
        let samples = if let Some(initial) = initial_audio.pop_front() {
            initial
        } else {
            let chunk = match rx.recv_timeout(Duration::from_millis(250)) {
                Ok(chunk) => chunk,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if speech_deadline.is_some() && last_audio.elapsed() >= END_OF_SPEECH { break; }
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return None,
            };
            to_16khz(&chunk, resampler)
        };
        if samples.is_empty() {
            continue;
        }
        last_audio = Instant::now();
        let level = audio_level(&samples);
        let voiced = if let Some(vad) = vad {
            vad.accept_waveform(&samples);
            while !vad.is_empty() { vad.pop(); }
            vad.detected() && level >= MIN_SPEECH_RMS * 0.5
        } else {
            level >= speech_rms
        };
        if voiced {
            loud_samples += samples.len();
            // Ignore isolated clicks during a pause.
            if loud_samples >= MIN_VOICE_ONSET_SAMPLES { quiet_samples = 0; }
            else { quiet_samples = quiet_samples.saturating_add(samples.len()); }
        } else {
            loud_samples = 0;
            quiet_samples = quiet_samples.saturating_add(samples.len());
        }
        if let Some(segment) = active.as_mut() {
            segment.accept(&samples);
        } else {
            if pre_roll.len() == 24 {
                pre_roll.pop_front();
            }
            pre_roll.push_back(samples);
            if loud_samples >= MIN_VOICE_ONSET_SAMPLES {
                let mut segment = match recognizer {
                    SpeechRecognizer::English(_) => SpeechSegment::Buffered(Vec::new()),
                    SpeechRecognizer::Streaming(recognizer, language) => {
                        let stream = recognizer.create_stream();
                        stream.set_option("language", language);
                        // Give the encoder context when speech follows the wake word immediately.
                        stream.accept_waveform(TARGET_SAMPLE_RATE, &ASR_LEFT_CONTEXT);
                        SpeechSegment::Streaming(stream)
                    }
                };
                speech_deadline.get_or_insert_with(|| Instant::now() + MAX_UTTERANCE);
                while let Some(onset) = pre_roll.pop_front() {
                    segment.accept(&onset);
                }
                active = Some(segment);
            }
        }

        if quiet_samples >= SEGMENT_SILENCE_SAMPLES {
            if let Some(stream) = active.take() {
                finish_segment(recognizer, stream, quiet_samples, &mut completed, &mut partial);
                publish_transcript(shared, &completed, "");
            }
        }
        if quiet_samples >= turn_silence && speech_deadline.is_some() {
            if !completed.is_empty() { break; }
            speech_deadline = None; // Noise without a transcript is not a turn.
        }
        if let (SpeechRecognizer::Streaming(recognizer, _), Some(SpeechSegment::Streaming(stream))) =
            (recognizer, active.as_ref())
        {
            let decoded = recognizer.is_ready(stream);
            while recognizer.is_ready(stream) { recognizer.decode(stream); }
            if decoded && Instant::now() >= next_partial {
                next_partial = Instant::now() + Duration::from_millis(175);
                if let Some(result) = recognizer.get_result(stream) {
                    let text = recognized_text(&result.text);
                    if !text.is_empty() && text != partial {
                        partial = text.to_owned();
                        publish_transcript(shared, &completed, &partial);
                    }
                }
            }
        }
    }
    if !voice_enabled(shared) { return None; }
    if let Some(stream) = active { finish_segment(recognizer, stream, quiet_samples, &mut completed, &mut partial); }
    (!completed.is_empty()).then_some(completed)
}

fn finish_segment(recognizer: &SpeechRecognizer, segment: SpeechSegment, quiet_samples: usize, completed: &mut String, partial: &mut String) {
    let result = match (recognizer, segment) {
        (SpeechRecognizer::English(recognizer), SpeechSegment::Buffered(mut samples)) => {
            // Retain a little trailing context while avoiding decoding the whole pause.
            let trim = quiet_samples.saturating_sub(TARGET_SAMPLE_RATE as usize / 4);
            samples.truncate(samples.len().saturating_sub(trim));
            let stream = recognizer.create_stream();
            stream.accept_waveform(TARGET_SAMPLE_RATE, &samples);
            recognizer.decode(&stream);
            stream.get_result().map(|result| result.text)
        }
        (SpeechRecognizer::Streaming(recognizer, _), SpeechSegment::Streaming(stream)) => {
            // The last streaming block may still need audio before it can decode.
            stream.accept_waveform(TARGET_SAMPLE_RATE, &ASR_RIGHT_CONTEXT);
            stream.input_finished();
            while recognizer.is_ready(&stream) { recognizer.decode(&stream); }
            recognizer.get_result(&stream).map(|result| result.text)
        }
        _ => unreachable!("speech segment must match its recognizer"),
    };
    if let Some(text) = result.as_deref().map(recognized_text).filter(|text| !text.is_empty()) {
        *partial = text.to_owned();
    }
    if !partial.is_empty() {
        if !completed.is_empty() { completed.push(' '); }
        completed.push_str(partial);
        partial.clear();
    }
}

fn recognized_text(text: &str) -> &str {
    let mut text = text.trim();
    while let Some(rest) = ["<en-US>", "<en-GB>", "<hi-IN>"].iter().find_map(|tag| text.strip_prefix(tag)) {
        text = rest.trim_start();
    }
    text
}

fn publish_transcript(shared: &SharedRef, completed: &str, partial: &str) {
    let text = match (completed.is_empty(), partial.is_empty()) {
        (true, _) => partial.to_owned(),
        (_, true) => completed.to_owned(),
        _ => format!("{completed} {partial}"),
    };
    if !text.is_empty() && !is_wake_name(&text) {
        if let Ok(mut sh) = shared.lock() {
            sh.live.voice_partial = crate::hindi::for_voice(&text);
            sh.live.voice_status = "listening".into();
        }
    }
}

#[derive(Clone, Copy)]
struct VoiceStyle {
    speaker: i32,
    speed: f32,
}

fn voice_style(text: &str, activity: &str) -> VoiceStyle {
    let line = text.to_lowercase();
    if [
        "couldn't",
        "could not",
        "can't",
        "cannot",
        "unable",
        "failed",
        "error",
        "warning",
        "careful",
        "urgent",
        "deadline",
        "security",
        "wrong language",
    ]
    .iter()
    .any(|word| line.contains(word))
    {
        VoiceStyle {
            speaker: 3,
            speed: 0.96,
        }
    } else if [
        "great",
        "done",
        "finished",
        "nice work",
        "yay",
        "success",
        "opened",
        "added",
        "saved",
        "started",
        "created",
        "found",
        "typed your text",
        "set the reminder",
    ]
    .iter()
    .any(|word| line.contains(word))
    {
        VoiceStyle {
            // The four feminine Kitten IDs keep Nyxie's identity while
            // changing timbre as well as pace with the reply's emotional job.
            speaker: 5,
            speed: 1.14,
        }
    } else if activity == "code" && line.contains("one step") {
        VoiceStyle {
            speaker: 1,
            speed: 0.92,
        }
    } else if [
        "sorry",
        "stuck",
        "rough day",
        "take a break",
        "no rush",
        "it's okay",
        "i understand",
        "one step at a time",
    ]
    .iter()
    .any(|word| line.contains(word))
    {
        VoiceStyle {
            speaker: 7,
            speed: 0.90,
        }
    } else if line.contains('?')
        || ["wonder", "curious", "explore", "let's see"]
            .iter()
            .any(|word| line.contains(word))
    {
        VoiceStyle {
            speaker: 1,
            speed: 1.12,
        }
    } else if line.contains("focus") || line.contains("one step") {
        VoiceStyle {
            speaker: 1,
            speed: 0.92,
        }
    } else if activity == "code" {
        VoiceStyle {
            speaker: 3,
            speed: 0.98,
        }
    } else if activity == "browse" || activity == "video" {
        VoiceStyle {
            speaker: 1,
            speed: 1.06,
        }
    } else if activity == "game" || activity == "music" {
        VoiceStyle {
            speaker: 5,
            speed: 1.12,
        }
    } else if activity == "chat" || activity == "social" {
        VoiceStyle {
            speaker: 7,
            speed: 1.0,
        }
    } else {
        VoiceStyle {
            speaker: 1,
            speed: 1.0,
        }
    }
}

fn speech_text(text: &str) -> String {
    let value = text
        .replace(":3", "")
        .replace(">w<", "")
        .replace(":c", "")
        .replace("<3", "")
        .replace("♡", "");
    let value = value
        .lines()
        .filter(|line| !line.trim_start().starts_with("\x60\x60\x60"))
        .collect::<Vec<_>>()
        .join(" ")
        .replace('#', "")
        .replace('*', "");
    let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if value.len() > 420 {
        let mut end = 420;
        while !value.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}…", value[..end].trim_end())
    } else {
        value
    }
}

fn create_tts(models: &VoiceModels) -> Result<OfflineTts, String> {
    let config = OfflineTtsConfig {
        model: OfflineTtsModelConfig {
            kitten: OfflineTtsKittenModelConfig {
                model: Some(
                    models
                        .tts
                        .join("model.fp16.onnx")
                        .to_string_lossy()
                        .into_owned(),
                ),
                voices: Some(models.tts.join("voices.bin").to_string_lossy().into_owned()),
                tokens: Some(models.tts.join("tokens.txt").to_string_lossy().into_owned()),
                lexicon: Some(models.lexicon.to_string_lossy().into_owned()),
                ..Default::default()
            },
            num_threads: 2,
            ..Default::default()
        },
        ..Default::default()
    };
    OfflineTts::create(&config).ok_or_else(|| "Could not load Nyxie's local voice.".into())
}

fn speak(
    text: &str,
    activity: &str,
    tts: &OfflineTts,
    rx: &Receiver<Vec<f32>>,
    resampler: Option<&LinearResampler>,
    kws: &KeywordSpotter,
    kws_stream: &sherpa_onnx::OnlineStream,
) -> Result<Option<VecDeque<Vec<f32>>>, String> {
    let text = speech_text(text);
    if text.is_empty() {
        return Ok(None);
    }
    let style = voice_style(&text, activity);
    let audio = tts
        .generate_with_config(
            &text,
            &GenerationConfig {
                sid: style.speaker.min(tts.num_speakers().saturating_sub(1)),
                speed: style.speed,
                ..Default::default()
            },
            None::<fn(&[f32], f32) -> bool>,
        )
        .ok_or("Nyxie's local voice could not make audio.")?;
    play_audio(
        audio.samples(),
        audio.sample_rate(),
        rx,
        resampler,
        kws,
        kws_stream,
    )
}

fn play_audio(
    samples: &[f32],
    sample_rate: i32,
    rx: &Receiver<Vec<f32>>,
    resampler: Option<&LinearResampler>,
    kws: &KeywordSpotter,
    kws_stream: &sherpa_onnx::OnlineStream,
) -> Result<Option<VecDeque<Vec<f32>>>, String> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| "No default speaker is available.".to_string())?;
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let output_rate = supported.sample_rate().0;
    let channels = supported.channels() as usize;
    let samples = if output_rate as i32 == sample_rate {
        samples.to_vec()
    } else {
        LinearResampler::create(sample_rate, output_rate as i32)
            .ok_or("Could not resample Nyxie's voice.")?
            .resample(samples, true)
    };
    let samples: Arc<[f32]> = samples.into();
    let cursor = Arc::new(AtomicUsize::new(0));
    let report_error = |error| crate::log(&format!("speaker stream error: {error}"));

    let stream = match supported.sample_format() {
        SampleFormat::F32 => {
            let samples = samples.clone();
            let cursor = cursor.clone();
            device.build_output_stream(
                &supported.config(),
                move |out: &mut [f32], _| {
                    for frame in out.chunks_mut(channels) {
                        let index = cursor.fetch_add(1, Ordering::Relaxed);
                        frame.fill(samples.get(index).copied().unwrap_or(0.0) * PLAYBACK_GAIN);
                    }
                },
                report_error,
                None,
            )
        }
        SampleFormat::I16 => {
            let samples = samples.clone();
            let cursor = cursor.clone();
            device.build_output_stream(
                &supported.config(),
                move |out: &mut [i16], _| {
                    for frame in out.chunks_mut(channels) {
                        let index = cursor.fetch_add(1, Ordering::Relaxed);
                        let value = (samples.get(index).copied().unwrap_or(0.0) * PLAYBACK_GAIN)
                            .clamp(-1.0, 1.0);
                        frame.fill((value * i16::MAX as f32) as i16);
                    }
                },
                report_error,
                None,
            )
        }
        SampleFormat::U16 => {
            let samples = samples.clone();
            let cursor = cursor.clone();
            device.build_output_stream(
                &supported.config(),
                move |out: &mut [u16], _| {
                    for frame in out.chunks_mut(channels) {
                        let index = cursor.fetch_add(1, Ordering::Relaxed);
                        let value =
                            (samples.get(index).copied().unwrap_or(0.0) * PLAYBACK_GAIN * 0.5
                                + 0.5)
                                .clamp(0.0, 1.0);
                        frame.fill((value * u16::MAX as f32) as u16);
                    }
                },
                report_error,
                None,
            )
        }
        other => return Err(format!("Unsupported speaker format: {other:?}")),
    }
    .map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(90);
    let mut pre_roll = VecDeque::<Vec<f32>>::with_capacity(150);

    // TTS synthesis is local but can take a moment. Check anything spoken
    // during synthesis before starting playback, so the wake word can cancel
    // a reply before it becomes audible.
    while let Ok(chunk) = rx.try_recv() {
        if barge_wake(kws, kws_stream, resampler, &mut pre_roll, &chunk) {
            drop(stream);
            return Ok(Some(pre_roll));
        }
    }

    stream.play().map_err(|e| e.to_string())?;
    while cursor.load(Ordering::Relaxed) < samples.len() && Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(chunk) => {
                if barge_wake(kws, kws_stream, resampler, &mut pre_roll, &chunk) {
                    drop(stream);
                    return Ok(Some(pre_roll));
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                drop(stream);
                return Err("Microphone audio stream stopped during speech.".into());
            }
        }
    }
    drop(stream);
    kws.reset(kws_stream);
    Ok(None)
}

fn barge_wake(
    kws: &KeywordSpotter,
    kws_stream: &sherpa_onnx::OnlineStream,
    resampler: Option<&LinearResampler>,
    pre_roll: &mut VecDeque<Vec<f32>>,
    chunk: &[f32],
) -> bool {
    let mic = to_16khz(chunk, resampler);
    if mic.is_empty() {
        return false;
    }
    if pre_roll.len() == 150 {
        pre_roll.pop_front();
    }
    pre_roll.push_back(mic.clone());
    kws_stream.accept_waveform(TARGET_SAMPLE_RATE, &mic);
    while kws.is_ready(kws_stream) {
        kws.decode(kws_stream);
        if kws
            .get_result(kws_stream)
            .is_some_and(|result| !result.keyword.is_empty())
        {
            kws.reset(kws_stream);
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthesize(tts: &OfflineTts, text: &str) -> Vec<f32> {
        let voice = GenerationConfig { sid: 5, speed: 0.95, ..Default::default() };
        let wave = tts.generate_with_config(text, &voice, None::<fn(&[f32], f32) -> bool>).unwrap();
        let convert = make_resampler(wave.sample_rate() as u32).unwrap();
        let samples = to_16khz(wave.samples(), convert.as_ref());
        let start = samples.iter().position(|sample| sample.abs() > 0.008).unwrap();
        let end = samples.iter().rposition(|sample| sample.abs() > 0.008).unwrap();
        samples[start.saturating_sub(800)..(end + 800).min(samples.len())].to_vec()
    }

    #[test]
    #[ignore = "set NYXIE_ASR_TEST_WAVS to a folder of mono WAV fixtures"]
    fn compare_short_english_requests() {
        let models = VoiceModels::new();
        let fixtures = PathBuf::from(std::env::var_os("NYXIE_ASR_TEST_WAVS").unwrap());
        let phrases = ["How are you?", "Open Notepad.", "Open File Explorer.", "What time is it?", "Play some music.", "Open Notepad and type hello world."];
        let shared = Arc::new(std::sync::Mutex::new(crate::server::Shared {
            store: crate::store::Store::default(), live: crate::server::Live::default(),
        }));
        let vad = create_speech_detector(&models.vad).unwrap();
        let mut correct = 0;
        let mut english_checks = 0;
        for language in [SpeechLanguage::Mixed, SpeechLanguage::English] {
            let started = Instant::now();
            let recognizer = models.recognizer(language).unwrap();
            eprintln!("{language:?} loaded in {:.2?}", started.elapsed());
            for voice in 0..3 {
                if !fixtures.join(format!("voice-{voice}-0.wav")).is_file() { break; }
                for (index, phrase) in phrases.iter().enumerate() {
                    let file = fixtures.join(format!("voice-{voice}-{index}.wav"));
                    let wave = sherpa_onnx::Wave::read(&file.to_string_lossy()).unwrap();
                    let resampler = make_resampler(wave.sample_rate() as u32).unwrap();
                    let frame = wave.sample_rate() as usize / 50;
                    let (tx, rx) = mpsc::channel();
                    for chunk in wave.samples().chunks(frame) { tx.send(chunk.to_vec()).unwrap(); }
                    for _ in 0..151 { tx.send(vec![0.0; frame]).unwrap(); }
                    drop(tx);
                    let started = Instant::now();
                    let decoded = recognize_utterance(&shared, &recognizer, Some(&vad), &rx, resampler.as_ref(), &mut VecDeque::new(), Duration::from_secs(3), 0.007);
                    eprintln!("{language:?} voice {voice}, {phrase} -> {decoded:?} in {:.2?}", started.elapsed());
                    if language == SpeechLanguage::English {
                        english_checks += 1;
                        if decoded.is_some_and(|text| {
                            text.trim_end_matches(['.', '!', '?']).eq_ignore_ascii_case(phrase.trim_end_matches(['.', '?']))
                        }) {
                            correct += 1;
                        }
                    }
                }
            }
        }
        assert!(english_checks > 0 && correct * 3 >= english_checks * 2, "{correct} of {english_checks} English phrases recognized");
    }

    #[test]
    #[ignore = "uses Nyxie's installed local speech models"]
    fn paused_request_is_transcribed_as_one_turn() {
        let models = VoiceModels::new();
        let recognizer = models.recognizer(SpeechLanguage::English).unwrap();
        let tts = create_tts(&models).unwrap();
        let mut audio = synthesize(&tts, "Please open the calculator application.");
        let room_tone = |count| (0..count).map(|sample| if sample % 8 < 4 { 0.007 } else { -0.007 });
        audio.extend(room_tone(28_800)); // 1.8 seconds between clauses
        audio.extend(synthesize(&tts, "And show me the time in New York."));
        audio.extend(room_tone(48_000));
        // Use the last sustained burst of speech as the reference. Isolated
        // peaks at the end of the synthesized clip are intentionally ignored.
        let mut sustained = 0;
        let mut last_voiced_frame = 0;
        for (index, frame) in audio.chunks(320).enumerate() {
            if audio_level(frame) >= 0.007 * 1.45 {
                sustained += frame.len();
                if sustained >= MIN_VOICE_ONSET_SAMPLES { last_voiced_frame = index * 320 + frame.len(); }
            } else {
                sustained = 0;
            }
        }

        let shared = Arc::new(std::sync::Mutex::new(crate::server::Shared {
            store: crate::store::Store::default(), live: crate::server::Live::default(),
        }));
        shared.lock().unwrap().store.prefs.voice_enabled = true;
        let (tx, rx) = mpsc::channel();
        for chunk in audio.chunks(320) { tx.send(chunk.to_vec()).unwrap(); }
        drop(tx);

        let decoded = recognize_utterance(&shared, &recognizer, None, &rx, None, &mut VecDeque::new(), Duration::from_secs(15), 0.007).unwrap();
        let text = decoded.to_ascii_lowercase();
        assert!(text.contains("calculator") && text.contains("new york"), "{decoded}");
        let remaining: usize = rx.try_iter().map(|chunk| chunk.len()).sum();
        let tail = (audio.len() - remaining).saturating_sub(last_voiced_frame);
        assert!((40_000..=40_320).contains(&tail), "ended after {tail} samples after the last voiced frame");
    }

    #[test]
    fn voice_changes_with_mood_and_activity() {
        assert_eq!(voice_style("Great, task done!", "code").speaker, 5);
        assert_eq!(
            voice_style("Careful, this is a security warning.", "other").speaker,
            3
        );
        assert_eq!(voice_style("I am sorry you are stuck.", "other").speaker, 7);
        assert_eq!(
            voice_style("What would you like to try?", "other").speaker,
            1
        );
        assert_eq!(voice_style("One step at a time.", "code").speaker, 1);
        assert_eq!(voice_style("Here is your update.", "music").speaker, 5);
        assert_eq!(voice_style("Here is your update.", "chat").speaker, 7);
    }

    #[test]
    fn speech_drops_text_emoticons() {
        assert_eq!(speech_text("Nyah, Mukul :3"), "Nyah, Mukul");
    }
}
