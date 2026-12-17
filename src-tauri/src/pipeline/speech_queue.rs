//! One recognizer, independent capture and detection. Keep the latest preview for
//! each speaker. Completed speech always takes precedence over a pending preview.
use super::{AudioSourceKind, TurnAction, TurnPart};
use std::collections::VecDeque;

const MAX_FINALS: usize = 8;
const MAX_SAMPLES: usize = 40 * 16_000;

pub(super) struct Turn {
    pub source: AudioSourceKind,
    pub samples: Vec<f32>,
    pub part: TurnPart,
    pub sequence: u64,
}

#[derive(Default)]
pub(super) struct SpeechQueue {
    finals: VecDeque<Turn>,
    partials: VecDeque<Turn>,
    sequence: [u64; 2],
}

fn index(source: AudioSourceKind) -> usize {
    usize::from(source == AudioSourceKind::Loopback)
}

impl SpeechQueue {
    /// False means a complete turn could not be buffered and the UI must warn.
    pub fn push(&mut self, action: TurnAction, skip_preview: bool) -> bool {
        let (source, samples, part) = match action {
            TurnAction::None => return true,
            TurnAction::EmitPartial { source, samples } => (source, samples, TurnPart::Caption),
            TurnAction::FinalizeTurn { source, samples } => (source, samples, TurnPart::Final),
        };
        self.partials.retain(|p| p.source != source);
        let sequence = &mut self.sequence[index(source)];
        let turn = Turn {
            source,
            samples,
            part,
            sequence: *sequence,
        };
        if part == TurnPart::Caption {
            if !skip_preview {
                self.partials.push_back(turn);
            }
            return true;
        }
        *sequence += 1;
        let mut total = turn.samples.len();
        let mut count = 1;
        for pending in self.finals.iter().filter(|t| t.source == source) {
            total += pending.samples.len();
            count += 1;
        }
        if total > MAX_SAMPLES || count > MAX_FINALS {
            return false;
        }
        self.finals.push_back(turn);
        true
    }

    pub fn next(&mut self) -> Option<Turn> {
        self.finals
            .pop_front()
            .or_else(|| self.partials.pop_front())
    }

    pub fn is_current(&self, source: AudioSourceKind, sequence: u64) -> bool {
        self.sequence[index(source)] == sequence
    }

    pub fn clear_previews(&mut self) {
        self.partials.clear();
    }
}

/// Leave time for final turns even when processing a preview takes over 900 ms.
pub(super) fn next_interval(elapsed: std::time::Duration) -> u32 {
    (elapsed.as_millis().saturating_mul(2)).clamp(900, 5000) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use AudioSourceKind::{Loopback as Speaker, Microphone as Mic};

    #[test]
    fn latest_caption_wins_and_finals_invalidate_running_previews() {
        let mut queue = SpeechQueue::default();
        for n in 1..=3 {
            assert!(queue.push(
                TurnAction::EmitPartial {
                    source: Mic,
                    samples: vec![0.0; n]
                },
                false
            ));
        }
        let first = queue.next().unwrap();
        assert_eq!(first.samples.len(), 3);
        assert!(queue.next().is_none());
        queue.push(
            TurnAction::EmitPartial {
                source: Speaker,
                samples: vec![1.],
            },
            false,
        );
        queue.push(
            TurnAction::FinalizeTurn {
                source: Mic,
                samples: vec![2.],
            },
            false,
        );
        assert!(!queue.is_current(Mic, first.sequence));
        assert!(queue.is_current(Speaker, 0));
        assert_eq!(queue.next().unwrap().part, TurnPart::Final);
        assert_eq!(queue.next().unwrap().source, Speaker);
        assert_eq!(next_interval(std::time::Duration::from_millis(720)), 1440);
    }

    #[test]
    fn twenty_minutes_of_dual_audio_with_a_slow_recognizer_stays_bounded() {
        // 100 ms virtual ticks. Each source speaks for 3 s then pauses for 1 s.
        // Even a 1.3 s recognizer can service both finals before the next pair.
        let mut q = SpeechQueue::default();
        let (mut completed, mut peak, mut max_delay) = (0, 0, 0);
        for tick in 0..12_060 {
            if tick < 12_000 {
                for source in [Mic, Speaker] {
                    let phase = tick % 40;
                    if phase == 39 {
                        assert!(q.push(
                            TurnAction::FinalizeTurn {
                                source,
                                samples: vec![0.; 48_000]
                            },
                            false
                        ));
                    } else if [8, 17, 26].contains(&phase) {
                        q.push(
                            TurnAction::EmitPartial {
                                source,
                                samples: vec![0.; (phase + 1) * 1600],
                            },
                            false,
                        );
                    }
                }
            }
            peak = peak.max(
                q.finals
                    .iter()
                    .chain(&q.partials)
                    .map(|t| t.samples.len())
                    .sum::<usize>(),
            );
            if tick % 13 == 0
                && let Some(turn) = q.next()
                && turn.part == TurnPart::Final
            {
                assert_eq!(turn.samples.len(), 48_000);
                max_delay = max_delay.max(tick + 13 - (turn.sequence as usize * 40 + 39));
                completed += 1;
            }
        }
        eprintln!(
            "1200 s dual simulation, {completed} finals, peak queued PCM {} bytes, maximum final delay {} ms",
            peak * 4,
            max_delay * 100
        );
        assert_eq!(completed, 600);
        assert!(peak <= 4 * 48000);
        assert!(max_delay <= 39);
    }

    #[test]
    fn a_stalled_engine_signals_loss_without_starving_the_other_speaker() {
        let mut queue = SpeechQueue::default();
        for _ in 0..2 {
            assert!(queue.push(
                TurnAction::FinalizeTurn {
                    source: Mic,
                    samples: vec![0.; 320_000]
                },
                false
            ));
        }
        assert!(!queue.push(
            TurnAction::FinalizeTurn {
                source: Mic,
                samples: vec![0.; 1]
            },
            false
        ));
        assert!(queue.push(
            TurnAction::FinalizeTurn {
                source: Speaker,
                samples: vec![0.; 10]
            },
            false
        ));
    }
}
