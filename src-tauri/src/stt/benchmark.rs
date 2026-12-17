//! A repeatable offline probe. Never reads microphone input, changes settings,
//! selects a provider, or opens a network connection.
use super::nemotron::{NemotronEngine, TurnPart};
use super::whisper::WhisperEngine;
use crate::config::settings::WhisperModelId;
use crate::work::Job;
use serde::Serialize;
use std::path::Path;
use std::time::Instant;

// LibriSpeech dev-clean, CC BY 4.0. Attribution and conversion in samples/LibriSpeech-NOTICE.txt.
const SAMPLE: &[u8] = include_bytes!("../../samples/1272-128104-0000.pcm");
const REFERENCE: &str =
    "Mister Quilter is the apostle of the middle classes and we are glad to welcome his gospel";
const UPDATE: usize = 14_400;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Measurement {
    model_id: WhisperModelId,
    sample: &'static str,
    reference: &'static str,
    transcript: String,
    cpu: String,
    language: &'static str,
    live_captions: bool,
    duration_ms: u64,
    warm_up_ms: f64,
    caption_ms: Option<f64>,
    updates: usize,
    final_ms: f64,
    word_error_rate: f64,
}

fn cpu() -> String {
    let processors = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::__cpuid;
        // CPUID is available on x86-64. Read the processor brand only when the
        // extended leaves for that string are supported.
        #[allow(unused_unsafe)]
        unsafe {
            if __cpuid(0x8000_0000).eax >= 0x8000_0004 {
                let mut name = Vec::new();
                for leaf in 0x8000_0002..=0x8000_0004 {
                    let r = __cpuid(leaf);
                    for n in [r.eax, r.ebx, r.ecx, r.edx] {
                        name.extend(n.to_le_bytes());
                    }
                }
                let brand = String::from_utf8_lossy(&name);
                return format!(
                    "{} · {processors} logical CPUs",
                    brand.trim_matches('\0').trim()
                );
            }
        }
    }
    format!("{} · {processors} logical CPUs", std::env::consts::ARCH)
}

fn normalize(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split_whitespace()
        .map(|word| {
            word.chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
        })
        .filter(|word| !word.is_empty())
        .collect()
}

/// Word-level Levenshtein distance divided by reference length. Insertions
/// can legitimately make the result greater than 100 percent.
fn wer(reference: &str, hypothesis: &str) -> Option<f64> {
    let reference = normalize(reference);
    if reference.is_empty() {
        return None;
    }
    let mut row: Vec<usize> = (0..=reference.len()).collect();
    for (i, word) in normalize(hypothesis).iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, expected) in reference.iter().enumerate() {
            let cost = if word == expected {
                diagonal
            } else {
                1 + diagonal.min(row[j]).min(row[j + 1])
            };
            diagonal = row[j + 1];
            row[j + 1] = cost;
        }
    }
    Some(100.0 * row[reference.len()] as f64 / reference.len() as f64)
}

pub fn measure(
    dir: &Path,
    model: WhisperModelId,
    live: bool,
    job: &Job,
) -> Result<Measurement, String> {
    job.check()?;
    let whisper = WhisperEngine::new(dir.to_owned());
    let nemotron = NemotronEngine::new(dir);
    if !whisper.is_installed(model) {
        return Err("Download or repair this model before trying the sample.".into());
    }
    let samples: Vec<_> = SAMPLE
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
        .collect();
    let decode = |pcm: &[f32], part: TurnPart| {
        job.check()?;
        if model.is_nemotron() {
            nemotron.transcribe(pcm, part)
        } else {
            whisper.transcribe_pcm(model, "en", pcm)
        }
    };
    let start = Instant::now();
    if model.is_nemotron() {
        nemotron.check_ready("en")?;
    }
    // Both engines load lazily. This first one-second pass includes model load.
    decode(&samples[..16_000], TurnPart::Final)?;
    let warm_up_ms = start.elapsed().as_secs_f64() * 1000.0;
    let mut updates = 0;
    let mut total = 0.0;
    if live {
        for end in (UPDATE..samples.len()).step_by(UPDATE) {
            let start = Instant::now();
            decode(&samples[..end], TurnPart::Caption)?;
            total += start.elapsed().as_secs_f64() * 1000.0;
            updates += 1;
        }
    }
    let start = Instant::now();
    let transcript = decode(&samples, TurnPart::Final)?;
    let final_ms = start.elapsed().as_secs_f64() * 1000.0;
    job.check()?;
    Ok(Measurement {
        model_id: model,
        sample: "LibriSpeech 1272-128104-0000",
        language: "en",
        cpu: cpu(),
        word_error_rate: wer(REFERENCE, &transcript).ok_or("Missing reference")?,
        transcript,
        reference: REFERENCE,
        duration_ms: samples.len() as u64 / 16,
        live_captions: live,
        warm_up_ms,
        caption_ms: (updates > 0).then(|| total / updates as f64),
        updates,
        final_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work::Work;
    #[test]
    fn scoring_ignores_case_and_punctuation_and_counts_all_edits() {
        assert_eq!(wer("A test!", "a TEST."), Some(0.0));
        assert_eq!(wer("a b", "b"), Some(50.0));
        assert_eq!(wer("a b", "a b c"), Some(50.0));
        assert_eq!(wer("a b", "a c"), Some(50.0));
        assert_eq!(wer("a", "a b c"), Some(200.0));
        assert_eq!(wer("", "no reference"), None);
        assert_eq!(SAMPLE.len(), 187_360);
        use sha2::{Digest, Sha256};
        assert_eq!(
            format!("{:x}", Sha256::digest(SAMPLE)),
            "156e1e1821700d4c4ad31a63e6d901a5088d5ee155fafd02a9d0d2de37f771e6"
        );
    }

    #[test]
    #[ignore = "Requires RUSTCLUELY_BENCHMARK_DIR with verified Whisper Base and Nemotron models"]
    fn bundled_sample_on_installed_engines() {
        let dir = std::path::PathBuf::from(std::env::var_os("RUSTCLUELY_BENCHMARK_DIR").unwrap());
        let job = Work::default().background().unwrap();
        for model in [
            WhisperModelId::NemotronStreamingEn,
            WhisperModelId::BaseEnQ5,
        ] {
            for live in [true, false] {
                let result = measure(&dir, model, live, &job).unwrap();
                println!("LOCAL_SAMPLE {}", serde_json::to_string(&result).unwrap());
                assert!(!result.transcript.is_empty());
                assert_eq!(result.caption_ms.is_some(), live);
                assert!(result.word_error_rate < 60.0);
            }
        }
    }
}
