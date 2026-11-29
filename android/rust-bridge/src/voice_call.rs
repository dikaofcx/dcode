pub(crate) const EVENT_START: i32 = 1;
pub(crate) const EVENT_LISTEN: i32 = 2;
pub(crate) const EVENT_THINK: i32 = 3;
pub(crate) const EVENT_SPEAK: i32 = 4;
pub(crate) const EVENT_MUTE: i32 = 5;
pub(crate) const EVENT_UNMUTE: i32 = 6;
pub(crate) const EVENT_END: i32 = 7;
pub(crate) const EVENT_READY: i32 = 8;

pub(crate) const PHASE_IDLE: i32 = 0;
pub(crate) const PHASE_READY: i32 = 1;
pub(crate) const PHASE_LISTENING: i32 = 2;
pub(crate) const PHASE_THINKING: i32 = 3;
pub(crate) const PHASE_SPEAKING: i32 = 4;
pub(crate) const PHASE_ENDED: i32 = 5;

#[derive(Debug)]
pub(crate) struct VoiceCallController {
    active: bool,
    muted: bool,
    phase: i32,
}

impl Default for VoiceCallController {
    fn default() -> Self {
        Self {
            active: false,
            muted: false,
            phase: PHASE_IDLE,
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
            }
            EVENT_LISTEN if self.active && !self.muted => {
                self.phase = PHASE_LISTENING;
            }
            EVENT_THINK if self.active => {
                self.phase = PHASE_THINKING;
            }
            EVENT_SPEAK if self.active => {
                self.phase = PHASE_SPEAKING;
            }
            EVENT_MUTE if self.active => {
                self.muted = true;
                if self.phase == PHASE_LISTENING {
                    self.phase = PHASE_READY;
                }
            }
            EVENT_UNMUTE if self.active => {
                self.muted = false;
            }
            EVENT_READY if self.active => {
                self.phase = PHASE_READY;
            }
            EVENT_END => {
                self.active = false;
                self.muted = false;
                self.phase = PHASE_ENDED;
            }
            _ => {}
        }
        self.phase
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
}
