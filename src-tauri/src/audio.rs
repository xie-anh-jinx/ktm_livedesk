//! Real-time Windows WASAPI Loopback audio capture and lightweight Radix-2 FFT
//! producing 128 normalized frequency bands (`0.0..=1.0`) at ~30 FPS for the
//! frontend `window.livelyAudioListener` hook.

use std::f32::consts::PI;

#[allow(dead_code)]
pub const FFT_SIZE: usize = 1024;
#[allow(dead_code)]
pub const NUM_BANDS: usize = 128;

#[allow(dead_code)]
#[derive(Clone, Copy, Default)]
struct Complex {
    re: f32,
    im: f32,
}

/// In-place iterative Radix-2 Cooley-Tukey FFT on a power-of-two slice.
#[allow(dead_code)]
fn fft_in_place(buf: &mut [Complex]) {
    let n = buf.len();
    debug_assert!(n.is_power_of_two());

    // Bit-reversal permutation
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            buf.swap(i, j);
        }
    }

    // Butterfly stages
    let mut len = 2usize;
    while len <= n {
        let half = len / 2;
        let angle = -2.0 * PI / (len as f32);
        let w_step = Complex {
            re: angle.cos(),
            im: angle.sin(),
        };

        let mut start = 0usize;
        while start < n {
            let mut w = Complex { re: 1.0, im: 0.0 };
            for k in 0..half {
                let even = buf[start + k];
                let odd = buf[start + k + half];
                let t = Complex {
                    re: w.re * odd.re - w.im * odd.im,
                    im: w.re * odd.im + w.im * odd.re,
                };
                buf[start + k] = Complex {
                    re: even.re + t.re,
                    im: even.im + t.im,
                };
                buf[start + k + half] = Complex {
                    re: even.re - t.re,
                    im: even.im - t.im,
                };
                w = Complex {
                    re: w.re * w_step.re - w.im * w_step.im,
                    im: w.re * w_step.im + w.im * w_step.re,
                };
            }
            start += len;
        }
        len <<= 1;
    }
}

/// Computes 128 perceptually spaced normalized frequency bands (`0.0..=1.0`)
/// from `FFT_SIZE` mono PCM samples.
#[allow(dead_code)]
pub fn compute_spectrum_bands(samples: &[f32; FFT_SIZE], sample_rate: u32) -> [f32; NUM_BANDS] {
    let mut buf = [Complex::default(); FFT_SIZE];
    let denom = (FFT_SIZE - 1) as f32;
    for (i, &s) in samples.iter().enumerate() {
        let hann = 0.5 * (1.0 - (2.0 * PI * (i as f32) / denom).cos());
        buf[i].re = s * hann;
    }

    fft_in_place(&mut buf);

    let half_bins = FFT_SIZE / 2;
    let mut mags = [0.0f32; FFT_SIZE / 2];
    let scale = 2.0 / (FFT_SIZE as f32);
    for (i, c) in buf[..half_bins].iter().enumerate() {
        mags[i] = (c.re * c.re + c.im * c.im).sqrt() * scale;
    }

    let sr = sample_rate.max(8000) as f32;
    let nyquist = sr * 0.5;
    let f_min = 35.0f32;
    let f_max = 15000.0f32.min(nyquist * 0.95);
    let ratio = f_max / f_min;

    let mut bands = [0.0f32; NUM_BANDS];
    for (band_idx, band_out) in bands.iter_mut().enumerate() {
        let t0 = (band_idx as f32) / (NUM_BANDS as f32);
        let t1 = ((band_idx + 1) as f32) / (NUM_BANDS as f32);
        let freq0 = f_min * ratio.powf(t0);
        let freq1 = f_min * ratio.powf(t1);

        let bin0 = ((freq0 / sr) * (FFT_SIZE as f32)).floor() as usize;
        let bin1 = ((freq1 / sr) * (FFT_SIZE as f32)).ceil() as usize;
        let lo = bin0.clamp(1, half_bins - 1);
        let hi = bin1.clamp(lo + 1, half_bins);

        let mut peak = 0.0f32;
        for &m in &mags[lo..hi] {
            if m > peak {
                peak = m;
            }
        }

        // Gentle perceptual compression so quiet music and loud bass both look expressive
        let boosted = (peak * 6.5).powf(0.68);
        *band_out = boosted.clamp(0.0, 1.0);
    }

    bands
}

#[cfg(target_os = "windows")]
mod imp {
    use super::{compute_spectrum_bands, FFT_SIZE, NUM_BANDS};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use tauri::{AppHandle, Emitter};
    use windows::core::{Interface, GUID};
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator,
        MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_LOOPBACK, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED,
    };

    const WAVE_FORMAT_PCM: u16 = 1;
    const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
    const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
    const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID =
        GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
    const KSDATAFORMAT_SUBTYPE_PCM: GUID =
        GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);

    enum SampleFormat {
        Float32,
        Pcm16,
    }

    unsafe fn detect_sample_format(wfx: *const WAVEFORMATEX) -> Option<(SampleFormat, usize, u32)> {
        let wf = &*wfx;
        let channels = wf.nChannels.max(1) as usize;
        let sample_rate = wf.nSamplesPerSec;
        let tag = wf.wFormatTag;

        if tag == WAVE_FORMAT_IEEE_FLOAT && wf.wBitsPerSample == 32 {
            return Some((SampleFormat::Float32, channels, sample_rate));
        }
        if tag == WAVE_FORMAT_PCM && wf.wBitsPerSample == 16 {
            return Some((SampleFormat::Pcm16, channels, sample_rate));
        }
        if tag == WAVE_FORMAT_EXTENSIBLE {
            let ext = &*(wfx as *const WAVEFORMATEXTENSIBLE);
            let sub = ext.SubFormat;
            if sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT && wf.wBitsPerSample == 32 {
                return Some((SampleFormat::Float32, channels, sample_rate));
            }
            if sub == KSDATAFORMAT_SUBTYPE_PCM && wf.wBitsPerSample == 16 {
                return Some((SampleFormat::Pcm16, channels, sample_rate));
            }
        }
        None
    }

    fn run_loopback_session(app: &AppHandle, stop_flag: &AtomicBool) -> Result<(), String> {
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .map_err(|e| format!("CoCreateInstance(MMDeviceEnumerator): {e}"))?;

            let device = enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .map_err(|e| format!("GetDefaultAudioEndpoint: {e}"))?;

            let mut raw_client: *mut core::ffi::c_void = std::ptr::null_mut();
            device
                .Activate(CLSCTX_ALL.0, &IAudioClient::IID, Some(&mut raw_client))
                .map_err(|e| format!("IMMDevice::Activate(IAudioClient): {e}"))?;
            let audio_client = IAudioClient::from_raw(raw_client);

            let fmt_ptr = audio_client
                .GetMixFormat()
                .map_err(|e| format!("GetMixFormat: {e}"))?;

            let parsed = detect_sample_format(fmt_ptr);
            let buffer_duration_hns: i64 = 1_000_000; // 100ms
            let init_res = audio_client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK,
                buffer_duration_hns,
                0,
                fmt_ptr,
                None,
            );
            CoTaskMemFree(Some(fmt_ptr.cast()));
            init_res.map_err(|e| format!("IAudioClient::Initialize(LOOPBACK): {e}"))?;

            let (sample_fmt, channels, sample_rate) =
                parsed.ok_or_else(|| "Unsupported WASAPI mix format".to_string())?;

            let capture_client: IAudioCaptureClient = audio_client
                .GetService()
                .map_err(|e| format!("IAudioClient::GetService(IAudioCaptureClient): {e}"))?;

            audio_client
                .Start()
                .map_err(|e| format!("IAudioClient::Start: {e}"))?;

            let mut ring = [0.0f32; FFT_SIZE];
            let mut ring_pos = 0usize;
            let mut smoothed = [0.0f32; NUM_BANDS];
            let mut silent_frames: u32 = 0;
            let mut was_emitting = false;
            let mut last_emit = Instant::now();

            while !stop_flag.load(Ordering::Relaxed) {
                loop {
                    let packet_frames = match capture_client.GetNextPacketSize() {
                        Ok(sz) => sz,
                        Err(_) => return Err("Audio endpoint invalidated".into()),
                    };
                    if packet_frames == 0 {
                        break;
                    }

                    let mut data_ptr: *mut u8 = std::ptr::null_mut();
                    let mut frames_read: u32 = 0;
                    let mut flags: u32 = 0;
                    if capture_client
                        .GetBuffer(&mut data_ptr, &mut frames_read, &mut flags, None, None)
                        .is_err()
                    {
                        return Err("IAudioCaptureClient::GetBuffer failed".into());
                    }

                    let is_silent = (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0;
                    let frames = frames_read as usize;

                    if is_silent || data_ptr.is_null() {
                        for _ in 0..frames {
                            ring[ring_pos] = 0.0;
                            ring_pos = (ring_pos + 1) % FFT_SIZE;
                        }
                    } else {
                        match sample_fmt {
                            SampleFormat::Float32 => {
                                let slice = std::slice::from_raw_parts(
                                    data_ptr as *const f32,
                                    frames * channels,
                                );
                                for frame in slice.chunks_exact(channels) {
                                    let mono = frame.iter().sum::<f32>() / (channels as f32);
                                    ring[ring_pos] = mono;
                                    ring_pos = (ring_pos + 1) % FFT_SIZE;
                                }
                            }
                            SampleFormat::Pcm16 => {
                                let slice = std::slice::from_raw_parts(
                                    data_ptr as *const i16,
                                    frames * channels,
                                );
                                for frame in slice.chunks_exact(channels) {
                                    let mono = frame
                                        .iter()
                                        .map(|&s| (s as f32) / 32768.0)
                                        .sum::<f32>()
                                        / (channels as f32);
                                    ring[ring_pos] = mono;
                                    ring_pos = (ring_pos + 1) % FFT_SIZE;
                                }
                            }
                        }
                    }

                    let _ = capture_client.ReleaseBuffer(frames_read);
                }

                // Emit at ~30 FPS (every 33ms)
                if last_emit.elapsed() >= Duration::from_millis(33) {
                    last_emit = Instant::now();

                    let mut ordered = [0.0f32; FFT_SIZE];
                    let tail = FFT_SIZE - ring_pos;
                    ordered[..tail].copy_from_slice(&ring[ring_pos..]);
                    ordered[tail..].copy_from_slice(&ring[..ring_pos]);

                    let raw_bands = compute_spectrum_bands(&ordered, sample_rate);
                    let mut peak = 0.0f32;
                    for (s, &r) in smoothed.iter_mut().zip(raw_bands.iter()) {
                        // Fast attack, smooth decay
                        *s = if r > *s {
                            *s * 0.35 + r * 0.65
                        } else {
                            *s * 0.72 + r * 0.28
                        };
                        if *s > peak {
                            peak = *s;
                        }
                    }

                    if peak > 0.004 {
                        silent_frames = 0;
                        was_emitting = true;
                        let _ = app.emit("audio-spectrum", smoothed.to_vec());
                    } else {
                        silent_frames = silent_frames.saturating_add(1);
                        if was_emitting && silent_frames == 1 {
                            // Send one explicit zeroed frame so frontend drops to idle immediately.
                            let _ = app.emit("audio-spectrum", vec![0.0f32; NUM_BANDS]);
                        }
                        if silent_frames > 15 {
                            was_emitting = false;
                        }
                    }
                }

                std::thread::sleep(Duration::from_millis(12));
            }

            let _ = audio_client.Stop();
            Ok(())
        }
    }

    pub fn start(app: AppHandle, stop_flag: Arc<AtomicBool>) {
        std::thread::Builder::new()
            .name("livedesk-wasapi-loopback".into())
            .spawn(move || unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                while !stop_flag.load(Ordering::Relaxed) {
                    let _ = run_loopback_session(&app, &stop_flag);
                    if stop_flag.load(Ordering::Relaxed) {
                        break;
                    }
                    // Wait briefly before retrying if default audio device changed.
                    std::thread::sleep(Duration::from_secs(2));
                }
                CoUninitialize();
            })
            .ok();
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;
    use tauri::AppHandle;

    pub fn start(_app: AppHandle, _stop_flag: Arc<AtomicBool>) {}
}

pub use imp::start;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fft_detects_sine_peak_and_silence() {
        let silence = [0.0f32; FFT_SIZE];
        let silent_bands = compute_spectrum_bands(&silence, 48_000);
        assert!(silent_bands.iter().all(|&b| b == 0.0));

        let mut sine = [0.0f32; FFT_SIZE];
        let sr = 48_000.0f32;
        let freq = 440.0f32;
        for (i, sample) in sine.iter_mut().enumerate() {
            *sample = 0.5 * (2.0 * PI * freq * (i as f32) / sr).sin();
        }
        let bands = compute_spectrum_bands(&sine, 48_000);
        let peak = bands.iter().copied().fold(0.0f32, f32::max);
        assert!(peak > 0.3, "expected audible peak for 440Hz tone, got {peak}");
    }
}
