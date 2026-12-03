use std::f32::consts::PI;
use std::path::Path;
use std::sync::OnceLock;
use windows::core::PCWSTR;
use windows::Win32::Media::Audio::{
    PlaySoundW, SND_ASYNC, SND_FILENAME, SND_MEMORY, SND_NODEFAULT,
};

static TINK_WAV: OnceLock<Vec<u8>> = OnceLock::new();
static POP_WAV: OnceLock<Vec<u8>> = OnceLock::new();
static TRASH_FALLBACK_WAV: OnceLock<Vec<u8>> = OnceLock::new();

fn encode_pcm_wav(samples: &[i16], rate: u32) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36 + data_bytes;
    let byte_rate = rate * 2;

    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    out.extend_from_slice(&1u16.to_le_bytes()); // Mono
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes()); // Block align
    out.extend_from_slice(&16u16.to_le_bytes()); // Bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

fn synth_tink() -> Vec<u8> {
    let rate = 44100u32;
    let duration = 0.28_f32;
    let total = (rate as f32 * duration) as usize;
    let mut samples = Vec::with_capacity(total);
    let f1 = 2349.3_f32;
    let f2 = 3520.0_f32;
    for i in 0..total {
        let t = i as f32 / rate as f32;
        let env = (-15.0 * t).exp();
        let val = 0.55 * (2.0 * PI * f1 * t).sin() + 0.35 * (2.0 * PI * f2 * t).sin();
        let s = (val * env * 0.5 * 32767.0).clamp(-32768.0, 32767.0) as i16;
        samples.push(s);
    }
    encode_pcm_wav(&samples, rate)
}

fn synth_pop() -> Vec<u8> {
    let rate = 44100u32;
    let duration = 0.14_f32;
    let total = (rate as f32 * duration) as usize;
    let mut samples = Vec::with_capacity(total);
    for i in 0..total {
        let t = i as f32 / rate as f32;
        let f = 520.0 * (-32.0 * t).exp() + 110.0;
        let env = (-24.0 * t).exp();
        let val = 0.85 * (2.0 * PI * f * t).sin();
        let s = (val * env * 0.35 * 32767.0).clamp(-32768.0, 32767.0) as i16;
        samples.push(s);
    }
    encode_pcm_wav(&samples, rate)
}

fn synth_trash_fallback() -> Vec<u8> {
    let rate = 44100u32;
    let duration = 0.25_f32;
    let total = (rate as f32 * duration) as usize;
    let mut samples = Vec::with_capacity(total);
    let mut rng: u32 = 0x1234_5678;
    for i in 0..total {
        let t = i as f32 / rate as f32;
        rng ^= rng << 13;
        rng ^= rng >> 17;
        rng ^= rng << 5;
        let noise = ((rng as f32 / u32::MAX as f32) * 2.0 - 1.0) * 0.3;
        let f = 160.0 * (-10.0 * t).exp() + 60.0;
        let env = (-12.0 * t).exp();
        let val = (0.6 * (2.0 * PI * f * t).sin() + noise) * env;
        let s = (val * 0.6 * 32767.0).clamp(-32768.0, 32767.0) as i16;
        samples.push(s);
    }
    encode_pcm_wav(&samples, rate)
}

pub fn play_tink(sound_on: bool) {
    if !sound_on {
        return;
    }
    let wav = TINK_WAV.get_or_init(synth_tink);
    unsafe {
        let _ = PlaySoundW(
            PCWSTR(wav.as_ptr() as *const u16),
            None,
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        );
    }
}

pub fn play_pop(sound_on: bool) {
    if !sound_on {
        return;
    }
    let wav = POP_WAV.get_or_init(synth_pop);
    unsafe {
        let _ = PlaySoundW(
            PCWSTR(wav.as_ptr() as *const u16),
            None,
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        );
    }
}

pub fn play_trash(sound_on: bool) {
    if !sound_on {
        return;
    }
    let sys_wav = Path::new(r"C:\Windows\Media\recycle.wav");
    if sys_wav.exists() {
        let wide: Vec<u16> = sys_wav
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            let ok = PlaySoundW(
                PCWSTR(wide.as_ptr()),
                None,
                SND_FILENAME | SND_ASYNC | SND_NODEFAULT,
            );
            if ok.as_bool() {
                return;
            }
        }
    }
    let wav = TRASH_FALLBACK_WAV.get_or_init(synth_trash_fallback);
    unsafe {
        let _ = PlaySoundW(
            PCWSTR(wav.as_ptr() as *const u16),
            None,
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_synthesis_valid_headers() {
        let tink = synth_tink();
        assert_eq!(&tink[0..4], b"RIFF");
        assert_eq!(&tink[8..12], b"WAVE");
        assert!(tink.len() > 20000);

        let pop = synth_pop();
        assert_eq!(&pop[0..4], b"RIFF");
        assert!(pop.len() > 10000);
    }
}
