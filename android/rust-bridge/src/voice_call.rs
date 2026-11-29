pub(crate) const EVENT_START: i32 = 1;
pub(crate) const EVENT_LISTEN: i32 = 2;
pub(crate) const EVENT_THINK: i32 = 3;
pub(crate) const EVENT_SPEAK: i32 = 4;
pub(crate) const EVENT_MUTE: i32 = 5;
pub(crate) const EVENT_UNMUTE: i32 = 6;
pub(crate) const EVENT_END: i32 = 7;
pub(crate) const EVENT_READY: i32 = 8;
pub(crate) const EVENT_RETRY: i32 = 9;

pub(crate) const PHASE_IDLE: i32 = 0;
pub(crate) const PHASE_READY: i32 = 1;
pub(crate) const PHASE_LISTENING: i32 = 2;
pub(crate) const PHASE_THINKING: i32 = 3;
pub(crate) const PHASE_SPEAKING: i32 = 4;
pub(crate) const PHASE_ENDED: i32 = 5;

const NO_MATCH_RETRY_DELAYS_MS: [u64; 3] = [700, 1_400, 2_800];

#[derive(Debug)]
pub(crate) struct VoiceCallController {
    active: bool,
    muted: bool,
    phase: i32,
    no_match_retries: usize,
}

impl Default for VoiceCallController {
    fn default() -> Self {
        Self {
            active: false,
            muted: false,
            phase: PHASE_IDLE,
            no_match_retries: 0,
        }
    }
}

impl VoiceCallController {
    pub(crate) fn transition(&mut self, event: i32) -> i32 {
        match event {
            EVENT_START => {
                self.active = true;
                self.muted = false;
                self.phase = PHASE_READY;
                self.no_match_retries = 0;
            }
            EVENT_LISTEN if self.active && !self.muted => {
                self.phase = PHASE_LISTENING;
            }
            EVENT_THINK if self.active => {
                self.phase = PHASE_THINKING;
                self.no_match_retries = 0;
            }
            EVENT_SPEAK if self.active => {
                self.phase = PHASE_SPEAKING;
            }
            EVENT_MUTE if self.active => {
                self.muted = true;
                self.no_match_retries = 0;
                if self.phase == PHASE_LISTENING || self.phase == PHASE_SPEAKING {
                    self.phase = PHASE_READY;
                }
            }
            EVENT_UNMUTE if self.active => {
                self.muted = false;
                self.no_match_retries = 0;
            }
            EVENT_READY if self.active => {
                self.phase = PHASE_READY;
            }
            EVENT_RETRY if self.active && !self.muted => {
                self.phase = PHASE_READY;
                self.no_match_retries = 0;
            }
            EVENT_END => {
                self.active = false;
                self.muted = false;
                self.phase = PHASE_ENDED;
                self.no_match_retries = 0;
            }
            _ => {}
        }
        self.phase
    }

    /// Returns one of three bounded delays after a no-match recognition result.
    /// Calling this also leaves the controller in READY, so the microphone is off
    /// during the backoff. A successful transcript or explicit retry resets the budget.
    pub(crate) fn next_no_match_retry_delay_ms(&mut self) -> Option<u64> {
        if !self.active || self.muted || self.phase != PHASE_LISTENING {
            return None;
        }
        self.phase = PHASE_READY;
        let delay = NO_MATCH_RETRY_DELAYS_MS
            .get(self.no_match_retries)
            .copied()?;
        self.no_match_retries += 1;
        Some(delay)
    }

    #[cfg(test)]
    pub(crate) fn microphone_active(&self) -> bool {
        self.active && !self.muted && self.phase == PHASE_LISTENING
    }

    #[cfg(test)]
    pub(crate) fn is_muted(&self) -> bool {
        self.muted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn microphone_is_only_active_during_an_explicit_listening_phase() {
        let mut call = VoiceCallController::default();
        assert!(!call.microphone_active());

        assert_eq!(call.transition(EVENT_START), PHASE_READY);
        assert!(!call.microphone_active());

        assert_eq!(call.transition(EVENT_LISTEN), PHASE_LISTENING);
        assert!(call.microphone_active());

        assert_eq!(call.transition(EVENT_THINK), PHASE_THINKING);
        assert!(!call.microphone_active());
        assert_eq!(call.transition(EVENT_SPEAK), PHASE_SPEAKING);
        assert!(!call.microphone_active());
    }

    #[test]
    fn mute_blocks_listening_until_explicitly_unmuted() {
        let mut call = VoiceCallController::default();
        call.transition(EVENT_START);
        call.transition(EVENT_LISTEN);
        assert!(call.microphone_active());

        assert_eq!(call.transition(EVENT_MUTE), PHASE_READY);
        assert!(call.is_muted());
        assert!(!call.microphone_active());
        assert_eq!(call.transition(EVENT_LISTEN), PHASE_READY);
        assert!(!call.microphone_active());

        call.transition(EVENT_UNMUTE);
        assert!(!call.is_muted());
        assert!(!call.microphone_active());
        assert_eq!(call.transition(EVENT_LISTEN), PHASE_LISTENING);
        assert!(call.microphone_active());
    }

    #[test]
    fn ending_call_disables_microphone_and_ignores_later_listen_events() {
        let mut call = VoiceCallController::default();
        call.transition(EVENT_START);
        call.transition(EVENT_LISTEN);
        assert!(call.microphone_active());

        assert_eq!(call.transition(EVENT_END), PHASE_ENDED);
        assert!(!call.microphone_active());
        assert!(!call.is_muted());
        assert_eq!(call.transition(EVENT_LISTEN), PHASE_ENDED);
        assert!(!call.microphone_active());
    }

    #[test]
    fn no_match_retries_back_off_and_stop_after_three_attempts() {
        let mut call = VoiceCallController::default();
        call.transition(EVENT_START);

        let expected = [700, 1_400, 2_800];
        for delay in expected {
            assert_eq!(call.transition(EVENT_LISTEN), PHASE_LISTENING);
            assert!(call.microphone_active());
            assert_eq!(call.next_no_match_retry_delay_ms(), Some(delay));
            assert_eq!(call.phase, PHASE_READY);
            assert!(!call.microphone_active());
        }

        assert_eq!(call.transition(EVENT_LISTEN), PHASE_LISTENING);
        assert_eq!(call.next_no_match_retry_delay_ms(), None);
        assert_eq!(call.phase, PHASE_READY);
        assert!(!call.microphone_active());
    }

    #[test]
    fn successful_speech_manual_retry_mute_and_end_reset_or_gate_recovery() {
        let mut call = VoiceCallController::default();
        call.transition(EVENT_START);
        call.transition(EVENT_LISTEN);
        assert_eq!(call.next_no_match_retry_delay_ms(), Some(700));

        call.transition(EVENT_RETRY);
        call.transition(EVENT_LISTEN);
        assert_eq!(call.next_no_match_retry_delay_ms(), Some(700));

        call.transition(EVENT_THINK);
        call.transition(EVENT_LISTEN);
        assert_eq!(call.next_no_match_retry_delay_ms(), Some(700));

        call.transition(EVENT_MUTE);
        assert_eq!(call.next_no_match_retry_delay_ms(), None);
        call.transition(EVENT_UNMUTE);
        call.transition(EVENT_LISTEN);
        assert_eq!(call.next_no_match_retry_delay_ms(), Some(700));

        call.transition(EVENT_END);
        assert_eq!(call.next_no_match_retry_delay_ms(), None);
    }
}
