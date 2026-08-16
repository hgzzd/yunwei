pub use crate::model::{
    BubbleAnchor, BubbleCategory as SpeechCategory, BubbleDirective, BubbleReplacePolicy,
};
use crate::model::{SpeechFrequency, PROTOCOL_VERSION};
const GLOBAL_COOLDOWN_MS: u64 = 12_000;
const FIRST_AMBIENT_MIN_INTERVAL_MS: u64 = 2 * 60 * 1_000;
const FIRST_AMBIENT_INTERVAL_SPAN_MS: u64 = 2 * 60 * 1_000;
const AMBIENT_MIN_INTERVAL_MS: u64 = 8 * 60 * 1_000;
const AMBIENT_INTERVAL_SPAN_MS: u64 = 7 * 60 * 1_000;
const AMBIENT_RETRY_MS: u64 = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityState {
    Idle,
    Moving,
    Jumping,
    Dragged,
    Hidden,
    EnvironmentSuppressed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpeechContext {
    pub activity: ActivityState,
    pub tutorial_visible: bool,
}

impl SpeechContext {
    pub fn available(activity: ActivityState) -> Self {
        Self {
            activity,
            tutorial_visible: false,
        }
    }

    pub fn hidden(_activity: ActivityState) -> Self {
        Self::available(ActivityState::Hidden)
    }

    pub fn environment_suppressed(_activity: ActivityState) -> Self {
        Self::available(ActivityState::EnvironmentSuppressed)
    }

    pub fn tutorial(activity: ActivityState) -> Self {
        Self {
            activity,
            tutorial_visible: true,
        }
    }

    fn permits(self, stimulus: SpeechStimulus) -> bool {
        if matches!(
            self.activity,
            ActivityState::Hidden | ActivityState::EnvironmentSuppressed
        ) {
            return false;
        }
        match stimulus {
            SpeechStimulus::SingleClick => {
                matches!(self.activity, ActivityState::Idle | ActivityState::Moving)
            }
            SpeechStimulus::RepeatedClick | SpeechStimulus::Hover | SpeechStimulus::Petting => {
                self.activity == ActivityState::Idle
            }
            SpeechStimulus::DragStarted => self.activity == ActivityState::Dragged,
            SpeechStimulus::DragEnded { cancelled } => {
                !cancelled && self.activity == ActivityState::Moving
            }
            SpeechStimulus::AmbientTick => self.activity == ActivityState::Idle,
            SpeechStimulus::BubbleExpired { .. } | SpeechStimulus::ContextChanged => true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeechStimulus {
    SingleClick,
    RepeatedClick,
    Hover,
    Petting,
    DragStarted,
    DragEnded { cancelled: bool },
    AmbientTick,
    BubbleExpired { sequence: u64, id: u64 },
    ContextChanged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpeechEffect {
    None,
    Show(BubbleDirective),
    Hide { sequence: u64, id: u64 },
}

pub trait SpeechRng {
    fn next_u64(&mut self) -> u64;
}

pub struct SpeechLcg {
    state: u64,
}

impl SpeechLcg {
    pub fn from_seed(seed: u64) -> Self {
        Self { state: seed.max(1) }
    }
}

impl SpeechRng for SpeechLcg {
    fn next_u64(&mut self) -> u64 {
        self.state = self
            .state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.state
    }
}

#[derive(Clone, Copy)]
struct Line {
    id: &'static str,
    text: &'static str,
    weight: u64,
    duration_ms: u64,
    cooldown_ms: u64,
}

#[derive(Clone)]
struct PendingOffer {
    directive: BubbleDirective,
    line_id: &'static str,
}

pub struct SpeechEngine<R> {
    rng: R,
    next_id: u64,
    next_sequence: u64,
    pending_offer: Option<PendingOffer>,
    active: Option<BubbleDirective>,
    active_presented_at_ms: Option<u64>,
    last_global_ms: Option<u64>,
    next_ambient_ms: u64,
    tutorial_release_pending: bool,
    frequency: SpeechFrequency,
    // Kept bounded because this is a long-running desktop process.
    recent_lines: Vec<&'static str>,
    line_last_used: Vec<(&'static str, u64)>,
    category_last_ms: [Option<u64>; 5],
}

impl<R: SpeechRng> SpeechEngine<R> {
    pub fn new(rng: R, now_ms: u64) -> Self {
        Self::with_frequency(rng, now_ms, SpeechFrequency::Default)
    }

    pub fn with_frequency(mut rng: R, now_ms: u64, frequency: SpeechFrequency) -> Self {
        let next_ambient_ms = next_ambient_at(&mut rng, now_ms, frequency);
        Self {
            rng,
            next_id: 1,
            next_sequence: 1,
            pending_offer: None,
            active: None,
            active_presented_at_ms: None,
            last_global_ms: None,
            next_ambient_ms,
            tutorial_release_pending: false,
            frequency,
            recent_lines: Vec::new(),
            line_last_used: Vec::new(),
            category_last_ms: [None; 5],
        }
    }

    pub fn react(
        &mut self,
        now_ms: u64,
        context: SpeechContext,
        stimulus: SpeechStimulus,
    ) -> SpeechEffect {
        let ambient_due = matches!(stimulus, SpeechStimulus::AmbientTick)
            && self.frequency != SpeechFrequency::Quiet
            && now_ms >= self.next_ambient_ms;
        if matches!(stimulus, SpeechStimulus::AmbientTick) && !ambient_due {
            return SpeechEffect::None;
        }
        if ambient_due {
            self.next_ambient_ms = if matches!(
                context.activity,
                ActivityState::Hidden | ActivityState::EnvironmentSuppressed
            ) {
                next_ambient_at(&mut self.rng, now_ms, self.frequency)
            } else {
                now_ms.saturating_add(AMBIENT_RETRY_MS)
            };
        }
        if matches!(
            context.activity,
            ActivityState::Hidden | ActivityState::EnvironmentSuppressed
        ) {
            self.pending_offer = None;
            if let Some(active) = self.active.take() {
                self.active_presented_at_ms = None;
                return SpeechEffect::Hide {
                    sequence: active.sequence,
                    id: active.id,
                };
            }
        }
        if !context.permits(stimulus) {
            return SpeechEffect::None;
        }

        if let SpeechStimulus::BubbleExpired { sequence, id } = stimulus {
            if self
                .active
                .as_ref()
                .is_some_and(|active| active.sequence == sequence && active.id == id)
            {
                self.active = None;
                self.active_presented_at_ms = None;
            }
            return SpeechEffect::None;
        }

        let Some((primary_category, lines, replace_policy, category_cooldown_ms)) =
            corpus(stimulus)
        else {
            return SpeechEffect::None;
        };
        if self
            .last_global_ms
            .is_some_and(|last| now_ms.saturating_sub(last) < GLOBAL_COOLDOWN_MS)
            || self.category_last_ms[category_index(primary_category)]
                .is_some_and(|last| now_ms.saturating_sub(last) < category_cooldown_ms)
            || (replace_policy == BubbleReplacePolicy::OnlyIfVacant
                && self.current(now_ms).is_some())
        {
            return SpeechEffect::None;
        }

        let primary_candidates = available_lines(lines, &self.line_last_used, now_ms);
        let (category, line) =
            if let Some(line) = choose_weighted(&mut self.rng, &primary_candidates) {
                (primary_category, line)
            } else if primary_category != SpeechCategory::Greeting
                && primary_category != SpeechCategory::Ambient
                && self.category_last_ms[category_index(SpeechCategory::Greeting)]
                    .is_none_or(|last| now_ms.saturating_sub(last) >= 60_000)
            {
                let fallback = available_lines(GREETING, &self.line_last_used, now_ms);
                let Some(line) = choose_weighted(&mut self.rng, &fallback) else {
                    return SpeechEffect::None;
                };
                (SpeechCategory::Greeting, line)
            } else {
                return SpeechEffect::None;
            };

        let directive = BubbleDirective {
            protocol_version: PROTOCOL_VERSION,
            sequence: self.next_sequence,
            id: self.next_id,
            category,
            text: line.text.to_owned(),
            anchor: BubbleAnchor::AbovePet,
            issued_at_ms: now_ms,
            duration_ms: line.duration_ms,
            replace_policy,
        };
        self.next_sequence = self.next_sequence.saturating_add(1);
        self.next_id = self.next_id.saturating_add(1);
        self.pending_offer = Some(PendingOffer {
            directive: directive.clone(),
            line_id: line.id,
        });
        if directive.category == SpeechCategory::Ambient {
            self.next_ambient_ms = u64::MAX;
        }
        SpeechEffect::Show(directive)
    }

    /// Commits policy state only after the bubble renderer has actually
    /// presented the offered directive. Unknown or aborted IDs are harmless.
    pub fn commit_presented(&mut self, id: u64, now_ms: u64) -> bool {
        if self
            .pending_offer
            .as_ref()
            .is_none_or(|offer| offer.directive.id != id)
        {
            return false;
        }
        let offer = self.pending_offer.take().expect("matching offer exists");

        if offer.directive.category == SpeechCategory::Ambient {
            self.next_ambient_ms = next_ambient_at(&mut self.rng, now_ms, self.frequency);
        }

        self.last_global_ms = Some(now_ms);
        self.category_last_ms[category_index(offer.directive.category)] = Some(now_ms);
        self.recent_lines.push(offer.line_id);
        if self.recent_lines.len() > 32 {
            self.recent_lines.remove(0);
        }
        if let Some((_, used_at)) = self
            .line_last_used
            .iter_mut()
            .find(|(line_id, _)| *line_id == offer.line_id)
        {
            *used_at = now_ms;
        } else {
            self.line_last_used.push((offer.line_id, now_ms));
        }
        self.active = Some(offer.directive);
        self.active_presented_at_ms = Some(now_ms);
        true
    }

    /// Releases an offer that never reached the screen without consuming any
    /// global, category, or per-line policy budget.
    pub fn abort_delivery(&mut self, id: u64, now_ms: u64) {
        if self
            .pending_offer
            .as_ref()
            .is_some_and(|offer| offer.directive.id == id)
        {
            let offer = self.pending_offer.take().expect("matching offer exists");
            if offer.directive.category == SpeechCategory::Ambient {
                self.next_ambient_ms = if self.frequency == SpeechFrequency::Quiet {
                    u64::MAX
                } else {
                    now_ms.saturating_add(AMBIENT_RETRY_MS)
                };
            }
        }
    }

    pub fn current(&mut self, now_ms: u64) -> Option<&BubbleDirective> {
        if self.active.as_ref().is_some_and(|directive| {
            self.active_presented_at_ms.is_some_and(|presented_at| {
                now_ms >= presented_at.saturating_add(directive.duration_ms)
            })
        }) {
            self.active = None;
            self.active_presented_at_ms = None;
        }
        self.active.as_ref()
    }

    pub fn next_ambient_ms(&self) -> u64 {
        self.next_ambient_ms
    }

    /// Starts a fresh visible lifetime. The runtime owns visibility and tells
    /// the policy whether a tutorial opportunity must release first.
    pub fn begin_visible_session(&mut self, now_ms: u64, tutorial_pending: bool) {
        self.tutorial_release_pending = tutorial_pending;
        self.next_ambient_ms = if tutorial_pending {
            u64::MAX
        } else {
            first_ambient_at(&mut self.rng, now_ms, self.frequency)
        };
    }

    /// Releases the one tutorial opportunity associated with the current
    /// visible lifetime. Duplicate close/failure observations are idempotent.
    pub fn release_tutorial_opportunity(&mut self, now_ms: u64) {
        if !self.tutorial_release_pending {
            return;
        }
        self.tutorial_release_pending = false;
        self.next_ambient_ms = first_ambient_at(&mut self.rng, now_ms, self.frequency);
    }

    /// Rearms from the resumed clock origin so an overdue pre-sleep deadline
    /// can never be delivered as a catch-up burst.
    pub fn recover_from_clock_discontinuity(&mut self, now_ms: u64) {
        self.next_ambient_ms = if self.tutorial_release_pending {
            u64::MAX
        } else {
            first_ambient_at(&mut self.rng, now_ms, self.frequency)
        };
    }

    pub fn has_active(&self) -> bool {
        self.active.is_some()
    }

    pub fn set_frequency(&mut self, frequency: SpeechFrequency, now_ms: u64) {
        if self.frequency != frequency {
            self.frequency = frequency;
            self.next_ambient_ms = if self
                .pending_offer
                .as_ref()
                .is_some_and(|offer| offer.directive.category == SpeechCategory::Ambient)
                || self.tutorial_release_pending
            {
                u64::MAX
            } else {
                next_ambient_at(&mut self.rng, now_ms, frequency)
            };
        }
    }
}

fn next_ambient_at(rng: &mut impl SpeechRng, now_ms: u64, frequency: SpeechFrequency) -> u64 {
    let (minimum, span) = match frequency {
        SpeechFrequency::Quiet => return u64::MAX,
        SpeechFrequency::Reduced => (16 * 60 * 1_000, 14 * 60 * 1_000),
        SpeechFrequency::Default => (AMBIENT_MIN_INTERVAL_MS, AMBIENT_INTERVAL_SPAN_MS),
    };
    now_ms
        .saturating_add(minimum)
        .saturating_add(rng.next_u64() % (span + 1))
}

fn first_ambient_at(rng: &mut impl SpeechRng, now_ms: u64, frequency: SpeechFrequency) -> u64 {
    match frequency {
        SpeechFrequency::Quiet => u64::MAX,
        SpeechFrequency::Reduced => next_ambient_at(rng, now_ms, frequency),
        SpeechFrequency::Default => now_ms
            .saturating_add(FIRST_AMBIENT_MIN_INTERVAL_MS)
            .saturating_add(rng.next_u64() % (FIRST_AMBIENT_INTERVAL_SPAN_MS + 1)),
    }
}

fn choose_weighted(rng: &mut impl SpeechRng, candidates: &[Line]) -> Option<Line> {
    let total: u64 = candidates.iter().map(|line| line.weight).sum();
    if total == 0 {
        return None;
    }
    let mut ticket = rng.next_u64() % total;
    for line in candidates {
        if ticket < line.weight {
            return Some(*line);
        }
        ticket -= line.weight;
    }
    None
}

fn available_lines(
    lines: &[Line],
    line_last_used: &[(&'static str, u64)],
    now_ms: u64,
) -> Vec<Line> {
    lines
        .iter()
        .copied()
        .filter(|line| {
            line_last_used
                .iter()
                .rev()
                .find(|(id, _)| *id == line.id)
                .is_none_or(|(_, used_at)| now_ms.saturating_sub(*used_at) >= line.cooldown_ms)
        })
        .collect()
}

fn category_index(category: SpeechCategory) -> usize {
    match category {
        SpeechCategory::Greeting => 0,
        SpeechCategory::Click => 1,
        SpeechCategory::Petting => 2,
        SpeechCategory::Drag => 3,
        SpeechCategory::Ambient => 4,
    }
}

fn corpus(
    stimulus: SpeechStimulus,
) -> Option<(SpeechCategory, &'static [Line], BubbleReplacePolicy, u64)> {
    let entry = match stimulus {
        SpeechStimulus::SingleClick => (SpeechCategory::Click, SINGLE_CLICK, 20_000),
        SpeechStimulus::RepeatedClick => (SpeechCategory::Click, REPEATED_CLICK, 20_000),
        SpeechStimulus::Hover => (SpeechCategory::Greeting, GREETING, 60_000),
        SpeechStimulus::Petting => (SpeechCategory::Petting, PETTING, 45_000),
        SpeechStimulus::DragStarted => (SpeechCategory::Drag, DRAG_START, 30_000),
        SpeechStimulus::DragEnded { cancelled: false } => (SpeechCategory::Drag, DRAG_END, 30_000),
        SpeechStimulus::DragEnded { cancelled: true } => return None,
        SpeechStimulus::AmbientTick => (SpeechCategory::Ambient, AMBIENT, 8 * 60 * 1_000),
        SpeechStimulus::BubbleExpired { .. } | SpeechStimulus::ContextChanged => return None,
    };
    let replace_policy = if entry.0 == SpeechCategory::Ambient {
        BubbleReplacePolicy::OnlyIfVacant
    } else {
        BubbleReplacePolicy::ReplaceCurrent
    };
    Some((entry.0, entry.1, replace_policy, entry.2))
}

const GREETING: &[Line] = &[
    Line {
        id: "greeting-review",
        text: "盯这么久，准备给我写年终评语？",
        weight: 4,
        duration_ms: 3_000,
        cooldown_ms: 10 * 60 * 1_000,
    },
    Line {
        id: "greeting-caught",
        text: "哟，被你逮到了。",
        weight: 2,
        duration_ms: 2_600,
        cooldown_ms: 10 * 60 * 1_000,
    },
];
const SINGLE_CLICK: &[Line] = &[
    Line {
        id: "click-refresh",
        text: "轻点，我又不是刷新按钮。",
        weight: 5,
        duration_ms: 3_000,
        cooldown_ms: 5 * 60 * 1_000,
    },
    Line {
        id: "click-loot",
        text: "收到。再点也不会掉装备。",
        weight: 3,
        duration_ms: 3_200,
        cooldown_ms: 5 * 60 * 1_000,
    },
];
const REPEATED_CLICK: &[Line] = &[
    Line {
        id: "repeated-cpr",
        text: "你这是点我，还是给鼠标做心肺复苏？",
        weight: 5,
        duration_ms: 3_400,
        cooldown_ms: 5 * 60 * 1_000,
    },
    Line {
        id: "repeated-barrage",
        text: "别敲了，我脑内弹幕已经刷屏了。",
        weight: 3,
        duration_ms: 3_200,
        cooldown_ms: 5 * 60 * 1_000,
    },
];
const PETTING: &[Line] = &[
    Line {
        id: "petting-attitude",
        text: "手法一般，态度可嘉。",
        weight: 5,
        duration_ms: 2_800,
        cooldown_ms: 10 * 60 * 1_000,
    },
    Line {
        id: "petting-review",
        text: "嗯……勉强给你个五星好评。",
        weight: 3,
        duration_ms: 3_000,
        cooldown_ms: 10 * 60 * 1_000,
    },
];
const DRAG_START: &[Line] = &[
    Line {
        id: "drag-rent",
        text: "又搬家？房租你出。",
        weight: 5,
        duration_ms: 2_800,
        cooldown_ms: 10 * 60 * 1_000,
    },
    Line {
        id: "drag-value",
        text: "轻点，我的身价经不起自由落体。",
        weight: 3,
        duration_ms: 3_100,
        cooldown_ms: 10 * 60 * 1_000,
    },
];
const DRAG_END: &[Line] = &[
    Line {
        id: "drop-worthy",
        text: "行吧，这块地勉强配得上我。",
        weight: 5,
        duration_ms: 3_000,
        cooldown_ms: 10 * 60 * 1_000,
    },
    Line {
        id: "drop-aesthetic",
        text: "放这儿？你审美今天很有冒险精神。",
        weight: 3,
        duration_ms: 3_300,
        cooldown_ms: 10 * 60 * 1_000,
    },
];
const AMBIENT: &[Line] = &[
    Line {
        id: "ambient-air",
        text: "你忙你的，我负责把空气坐热。",
        weight: 5,
        duration_ms: 3_200,
        cooldown_ms: 30 * 60 * 1_000,
    },
    Line {
        id: "ambient-progress",
        text: "今天的进度：活着，而且挺嚣张。",
        weight: 4,
        duration_ms: 3_300,
        cooldown_ms: 30 * 60 * 1_000,
    },
    Line {
        id: "ambient-universe",
        text: "别慌，宇宙也没按时交付。",
        weight: 3,
        duration_ms: 3_200,
        cooldown_ms: 30 * 60 * 1_000,
    },
    Line {
        id: "ambient-daze",
        text: "我刚替你发了会儿呆，记得报销。",
        weight: 3,
        duration_ms: 3_400,
        cooldown_ms: 30 * 60 * 1_000,
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SpeechFrequency;

    #[test]
    fn m4_speech_frequency_controls_only_rust_ambient_scheduling() {
        let quiet =
            SpeechEngine::with_frequency(SequenceRng::new([0]), 10_000, SpeechFrequency::Quiet);
        assert_eq!(quiet.next_ambient_ms(), u64::MAX);

        let reduced_earliest =
            SpeechEngine::with_frequency(SequenceRng::new([0]), 10_000, SpeechFrequency::Reduced);
        let reduced_latest = SpeechEngine::with_frequency(
            SequenceRng::new([840_000]),
            10_000,
            SpeechFrequency::Reduced,
        );
        assert_eq!(reduced_earliest.next_ambient_ms(), 970_000);
        assert_eq!(reduced_latest.next_ambient_ms(), 1_810_000);
    }

    #[test]
    fn same_input_is_allowed_only_in_matching_activity_and_not_while_suppressed() {
        let mut engine = SpeechEngine::new(SequenceRng::new([0]), 0);

        let shown = engine.react(
            1_000,
            SpeechContext::available(ActivityState::Idle),
            SpeechStimulus::SingleClick,
        );
        assert!(matches!(shown, SpeechEffect::Show(_)));

        let mut moving_engine = SpeechEngine::new(SequenceRng::new([0]), 0);
        assert_eq!(
            moving_engine.react(
                1_000,
                SpeechContext::available(ActivityState::Jumping),
                SpeechStimulus::SingleClick,
            ),
            SpeechEffect::None
        );

        for context in [
            SpeechContext::hidden(ActivityState::Idle),
            SpeechContext::environment_suppressed(ActivityState::Idle),
        ] {
            let mut suppressed_engine = SpeechEngine::new(SequenceRng::new([0]), 0);
            assert_eq!(
                suppressed_engine.react(1_000, context, SpeechStimulus::SingleClick),
                SpeechEffect::None
            );
        }
    }

    #[test]
    fn tutorial_is_display_priority_not_a_speech_offer_gate() {
        let mut engine = SpeechEngine::new(SequenceRng::new([0, 0]), 0);

        assert!(matches!(
            engine.react(
                1_000,
                SpeechContext::tutorial(ActivityState::Idle),
                SpeechStimulus::SingleClick,
            ),
            SpeechEffect::Show(_)
        ));
        assert!(!engine.has_active(), "an offer is not yet presented");
    }

    #[test]
    fn offer_does_not_consume_cooldowns_or_dedup_until_presented() {
        let context = SpeechContext::available(ActivityState::Idle);
        let mut engine = SpeechEngine::new(SequenceRng::new([0, 0, 0]), 0);

        let SpeechEffect::Show(first) = engine.react(1_000, context, SpeechStimulus::SingleClick)
        else {
            panic!("first offer expected");
        };
        assert!(!engine.has_active());

        engine.abort_delivery(first.id, 1_001);
        let SpeechEffect::Show(retry) = engine.react(1_001, context, SpeechStimulus::SingleClick)
        else {
            panic!("aborted offer must not consume global/category/line cooldowns");
        };
        assert_ne!(retry.id, first.id);

        assert!(engine.commit_presented(retry.id, 2_000));
        assert!(engine.has_active());
        assert_eq!(
            engine.react(13_999, context, SpeechStimulus::Petting),
            SpeechEffect::None,
            "the global cooldown begins at actual presentation time"
        );
    }

    #[test]
    fn abort_and_unknown_commit_never_change_presented_state() {
        let context = SpeechContext::available(ActivityState::Idle);
        let mut engine = SpeechEngine::new(SequenceRng::new([0, 0]), 0);
        let SpeechEffect::Show(offer) = engine.react(1_000, context, SpeechStimulus::SingleClick)
        else {
            panic!("offer expected");
        };

        assert!(!engine.commit_presented(offer.id + 100, 1_100));
        engine.abort_delivery(offer.id, 1_100);
        assert!(!engine.commit_presented(offer.id, 1_200));
        assert!(!engine.has_active());
    }

    #[test]
    fn active_lifetime_begins_at_presentation_not_offer_time() {
        let context = SpeechContext::available(ActivityState::Idle);
        let mut engine = SpeechEngine::new(SequenceRng::new([0, 0]), 0);
        let SpeechEffect::Show(offer) = engine.react(1_000, context, SpeechStimulus::SingleClick)
        else {
            panic!("offer expected");
        };

        assert!(engine.commit_presented(offer.id, 10_000));
        assert_eq!(engine.current(11_000), Some(&offer));
        assert_eq!(engine.current(13_000), None);
    }

    #[test]
    fn environment_suppression_invalidates_an_unpresented_offer() {
        let mut engine = SpeechEngine::new(SequenceRng::new([0, 0]), 0);
        let SpeechEffect::Show(offer) = engine.react(
            1_000,
            SpeechContext::available(ActivityState::Idle),
            SpeechStimulus::SingleClick,
        ) else {
            panic!("offer expected");
        };

        assert_eq!(
            engine.react(
                1_001,
                SpeechContext::hidden(ActivityState::Idle),
                SpeechStimulus::ContextChanged,
            ),
            SpeechEffect::None
        );
        assert!(!engine.commit_presented(offer.id, 1_002));
    }

    #[test]
    fn fixed_rng_selects_by_weight_and_directive_is_versioned() {
        let mut engine = SpeechEngine::new(SequenceRng::new([0, 5]), 0);
        let SpeechEffect::Show(directive) = engine.react(
            1_000,
            SpeechContext::available(ActivityState::Idle),
            SpeechStimulus::SingleClick,
        ) else {
            panic!("click should produce a directive");
        };

        assert_eq!(directive.protocol_version, 2);
        assert_eq!(directive.sequence, 1);
        assert_eq!(directive.id, 1);
        assert_eq!(directive.category, SpeechCategory::Click);
        assert_eq!(directive.text, "收到。再点也不会掉装备。");
        assert_eq!(directive.anchor, BubbleAnchor::AbovePet);
        assert_eq!(
            directive.replace_policy,
            BubbleReplacePolicy::ReplaceCurrent
        );
    }

    #[test]
    fn category_cooldown_cannot_be_bypassed_and_empty_primary_falls_back_to_greeting() {
        let context = SpeechContext::available(ActivityState::Idle);
        let mut engine = SpeechEngine::new(SequenceRng::new([0, 0, 0, 0]), 0);

        let SpeechEffect::Show(first) = engine.react(1_000, context, SpeechStimulus::SingleClick)
        else {
            panic!("first click offer expected");
        };
        assert!(engine.commit_presented(first.id, 1_000));
        assert_eq!(
            engine.react(13_000, context, SpeechStimulus::RepeatedClick),
            SpeechEffect::None,
            "the shared click category cooldown cannot be bypassed"
        );
        let SpeechEffect::Show(second) = engine.react(21_001, context, SpeechStimulus::SingleClick)
        else {
            panic!("second click offer expected");
        };
        assert!(engine.commit_presented(second.id, 21_001));
        let SpeechEffect::Show(fallback) =
            engine.react(41_002, context, SpeechStimulus::SingleClick)
        else {
            panic!("an exhausted primary category should use the intentional fallback");
        };
        assert_eq!(fallback.category, SpeechCategory::Greeting);
    }

    #[test]
    fn empty_weighted_candidate_set_is_safe() {
        let mut rng = SequenceRng::new([0]);
        assert!(choose_weighted(&mut rng, &[]).is_none());
    }

    #[test]
    fn bounded_recent_history_never_shortens_per_line_cooldowns() {
        let mut engine = SpeechEngine::new(SequenceRng::new([0, 0]), 0);
        engine.recent_lines = vec!["other"; 32];
        engine.line_last_used = vec![
            ("click-refresh", 1_000),
            ("click-loot", 1_000),
            ("greeting-review", 1_000),
            ("greeting-caught", 1_000),
        ];

        assert_eq!(
            engine.react(
                100_000,
                SpeechContext::available(ActivityState::Idle),
                SpeechStimulus::SingleClick,
            ),
            SpeechEffect::None
        );
    }

    #[test]
    fn shared_policy_fixture_drives_feedback_cooldown_dedup_and_ambient() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/protocol/m3-personality-interaction.json"
        ))
        .expect("M3 fixture parses");
        let cases = fixture["policyCases"].as_array().expect("policy cases");
        for case in cases {
            let name = case["name"].as_str().expect("case name");
            let now_ms = case["nowMs"].as_u64().expect("case time");
            match name {
                "single-click-feedback"
                | "repeated-click-feedback"
                | "hover-feedback"
                | "petting-feedback"
                | "drag-feedback" => {
                    let stimulus = match case["stimulus"].as_str().expect("stimulus") {
                        "singleClick" => SpeechStimulus::SingleClick,
                        "repeatedClick" => SpeechStimulus::RepeatedClick,
                        "hover" => SpeechStimulus::Hover,
                        "petting" => SpeechStimulus::Petting,
                        "dragStarted" => SpeechStimulus::DragStarted,
                        _ => panic!("unknown feedback stimulus"),
                    };
                    let activity = if case["activity"] == "dragged" {
                        ActivityState::Dragged
                    } else {
                        ActivityState::Idle
                    };
                    let mut engine = SpeechEngine::new(SequenceRng::new([0, 0]), 0);
                    assert!(matches!(
                        engine.react(now_ms, SpeechContext::available(activity), stimulus),
                        SpeechEffect::Show(_)
                    ));
                }
                "hidden-interaction" => {
                    let mut engine = SpeechEngine::new(SequenceRng::new([0]), 0);
                    assert_eq!(
                        engine.react(
                            now_ms,
                            SpeechContext::hidden(ActivityState::Idle),
                            SpeechStimulus::SingleClick,
                        ),
                        SpeechEffect::None
                    );
                }
                "global-cooldown-rejected" => {
                    let mut engine = SpeechEngine::new(SequenceRng::new([0, 0]), 0);
                    let SpeechEffect::Show(first) = engine.react(
                        1_000,
                        SpeechContext::available(ActivityState::Idle),
                        SpeechStimulus::SingleClick,
                    ) else {
                        panic!("first offer expected");
                    };
                    assert!(engine.commit_presented(first.id, 1_000));
                    assert_eq!(
                        engine.react(
                            now_ms,
                            SpeechContext::available(ActivityState::Idle),
                            SpeechStimulus::RepeatedClick,
                        ),
                        SpeechEffect::None
                    );
                }
                "dedup-rejected" => {
                    let mut engine = SpeechEngine::new(SequenceRng::new([0]), 0);
                    engine.line_last_used = vec![
                        ("click-refresh", 1_000),
                        ("click-loot", 1_000),
                        ("greeting-review", 1_000),
                        ("greeting-caught", 1_000),
                    ];
                    assert_eq!(
                        engine.react(
                            now_ms,
                            SpeechContext::available(ActivityState::Idle),
                            SpeechStimulus::SingleClick,
                        ),
                        SpeechEffect::None
                    );
                }
                "ambient" => {
                    let mut engine = SpeechEngine::new(SequenceRng::new([0, 0]), 0);
                    assert!(matches!(
                        engine.react(
                            now_ms,
                            SpeechContext::available(ActivityState::Idle),
                            SpeechStimulus::AmbientTick,
                        ),
                        SpeechEffect::Show(BubbleDirective {
                            replace_policy: BubbleReplacePolicy::OnlyIfVacant,
                            ..
                        })
                    ));
                }
                _ => panic!("unhandled shared policy case: {name}"),
            }
        }
    }

    #[test]
    fn repeated_drag_and_ambient_share_the_low_disturbance_global_limit() {
        let mut engine = SpeechEngine::new(SequenceRng::new([0, 0, 0, 0]), 0);
        let SpeechEffect::Show(first) = engine.react(
            475_000,
            SpeechContext::available(ActivityState::Idle),
            SpeechStimulus::RepeatedClick,
        ) else {
            panic!("repeated-click offer expected");
        };
        assert!(engine.commit_presented(first.id, 475_000));
        assert_eq!(
            engine.react(
                480_000,
                SpeechContext::available(ActivityState::Idle),
                SpeechStimulus::AmbientTick,
            ),
            SpeechEffect::None
        );
        assert_eq!(
            engine.react(
                486_999,
                SpeechContext::available(ActivityState::Dragged),
                SpeechStimulus::DragStarted,
            ),
            SpeechEffect::None
        );
        assert!(matches!(
            engine.react(
                487_000,
                SpeechContext::available(ActivityState::Dragged),
                SpeechStimulus::DragStarted,
            ),
            SpeechEffect::Show(_)
        ));
    }

    #[test]
    fn suppressed_ambient_is_rearmed_instead_of_firing_on_recovery() {
        let mut engine = SpeechEngine::new(SequenceRng::new([0, 0]), 0);
        assert_eq!(
            engine.react(
                480_000,
                SpeechContext::hidden(ActivityState::Idle),
                SpeechStimulus::AmbientTick,
            ),
            SpeechEffect::None
        );
        assert_eq!(
            engine.react(
                480_001,
                SpeechContext::available(ActivityState::Idle),
                SpeechStimulus::AmbientTick,
            ),
            SpeechEffect::None
        );
        let SpeechEffect::Show(directive) = engine.react(
            960_000,
            SpeechContext::available(ActivityState::Idle),
            SpeechStimulus::AmbientTick,
        ) else {
            panic!("ambient should fire only at the newly scheduled deadline");
        };
        assert_eq!(directive.category, SpeechCategory::Ambient);
        assert_eq!(directive.replace_policy, BubbleReplacePolicy::OnlyIfVacant);
    }

    #[test]
    fn ambient_deadline_is_deterministically_bounded_to_eight_through_fifteen_minutes() {
        let earliest = SpeechEngine::new(SequenceRng::new([0]), 10_000);
        let latest = SpeechEngine::new(SequenceRng::new([420_000]), 10_000);
        assert_eq!(earliest.next_ambient_ms(), 490_000);
        assert_eq!(latest.next_ambient_ms(), 910_000);
    }

    #[test]
    fn a_visible_session_without_tutorial_schedules_its_first_ambient_in_two_to_four_minutes() {
        let mut earliest = SpeechEngine::new(SequenceRng::new([0, 0]), 10_000);
        earliest.begin_visible_session(20_000, false);
        assert_eq!(earliest.next_ambient_ms(), 140_000);

        let mut latest = SpeechEngine::new(SequenceRng::new([0, 120_000]), 10_000);
        latest.begin_visible_session(20_000, false);
        assert_eq!(latest.next_ambient_ms(), 260_000);
    }

    #[test]
    fn first_ambient_due_during_a_walk_retries_until_presented_before_using_regular_cadence() {
        let mut engine = SpeechEngine::new(SequenceRng::new([0, 0, 0, 0]), 0);
        engine.begin_visible_session(10_000, false);
        assert_eq!(engine.next_ambient_ms(), 130_000);

        assert_eq!(
            engine.react(
                130_000,
                SpeechContext::available(ActivityState::Moving),
                SpeechStimulus::AmbientTick,
            ),
            SpeechEffect::None
        );
        assert_eq!(
            engine.next_ambient_ms(),
            131_000,
            "a transient walk must not discard the first ambient for 8-15 minutes"
        );

        let SpeechEffect::Show(offer) = engine.react(
            131_000,
            SpeechContext::available(ActivityState::Idle),
            SpeechStimulus::AmbientTick,
        ) else {
            panic!("the due ambient should retry as soon as the pet is idle");
        };
        assert_eq!(
            engine.next_ambient_ms(),
            u64::MAX,
            "an offered ambient must not start the next cadence before presentation"
        );
        assert!(engine.commit_presented(offer.id, 131_100));
        assert_eq!(engine.next_ambient_ms(), 611_100);
    }

    #[test]
    fn tutorial_release_starts_the_first_ambient_clock_once() {
        let mut engine = SpeechEngine::new(SequenceRng::new([0, 0, 120_000]), 10_000);
        engine.begin_visible_session(20_000, true);
        assert_eq!(engine.next_ambient_ms(), u64::MAX);

        engine.release_tutorial_opportunity(30_000);
        assert_eq!(engine.next_ambient_ms(), 150_000);

        engine.release_tutorial_opportunity(60_000);
        assert_eq!(
            engine.next_ambient_ms(),
            150_000,
            "a duplicate close/failure notification cannot postpone the first line"
        );
    }

    #[test]
    fn frequency_change_cannot_bypass_a_pending_tutorial_release() {
        let mut engine = SpeechEngine::new(SequenceRng::new([0, 0]), 0);
        engine.begin_visible_session(10_000, true);

        engine.set_frequency(SpeechFrequency::Reduced, 20_000);
        assert_eq!(engine.next_ambient_ms(), u64::MAX);

        engine.release_tutorial_opportunity(30_000);
        assert_eq!(engine.next_ambient_ms(), 990_000);
    }

    #[test]
    fn clock_discontinuity_drops_the_old_deadline_instead_of_catching_up() {
        let mut engine = SpeechEngine::new(SequenceRng::new([0, 0, 0]), 0);
        engine.begin_visible_session(10_000, false);
        assert_eq!(engine.next_ambient_ms(), 130_000);

        engine.recover_from_clock_discontinuity(600_000);
        assert_eq!(engine.next_ambient_ms(), 720_000);
        assert_eq!(
            engine.react(
                600_000,
                SpeechContext::available(ActivityState::Idle),
                SpeechStimulus::AmbientTick,
            ),
            SpeechEffect::None,
            "resume must not burst the ambient that became overdue during sleep"
        );
    }

    #[test]
    fn clock_discontinuity_does_not_release_a_pending_tutorial_opportunity() {
        let mut engine = SpeechEngine::new(SequenceRng::new([0, 0]), 0);
        engine.begin_visible_session(10_000, true);

        engine.recover_from_clock_discontinuity(600_000);
        assert_eq!(engine.next_ambient_ms(), u64::MAX);

        engine.release_tutorial_opportunity(610_000);
        assert_eq!(engine.next_ambient_ms(), 730_000);
    }

    #[test]
    fn after_the_first_visible_session_ambient_the_regular_clock_is_eight_to_fifteen_minutes() {
        let mut engine = SpeechEngine::new(SequenceRng::new([0, 0, 0, 420_000]), 0);
        engine.begin_visible_session(10_000, false);

        let SpeechEffect::Show(offer) = engine.react(
            130_000,
            SpeechContext::available(ActivityState::Idle),
            SpeechStimulus::AmbientTick,
        ) else {
            panic!("first ambient offer expected");
        };
        assert_eq!(engine.next_ambient_ms(), u64::MAX);
        assert!(engine.commit_presented(offer.id, 130_100));
        assert_eq!(engine.next_ambient_ms(), 1_030_100);
    }

    #[test]
    fn stale_expiry_cannot_hide_replacement_and_hidden_context_clears_active() {
        let mut engine = SpeechEngine::new(SequenceRng::new([0, 0, 0]), 0);
        let SpeechEffect::Show(first) = engine.react(
            1_000,
            SpeechContext::available(ActivityState::Idle),
            SpeechStimulus::SingleClick,
        ) else {
            panic!("first directive expected");
        };
        assert!(engine.commit_presented(first.id, 1_000));
        let SpeechEffect::Show(second) = engine.react(
            13_000,
            SpeechContext::available(ActivityState::Idle),
            SpeechStimulus::Petting,
        ) else {
            panic!("replacement directive expected");
        };
        assert!(engine.commit_presented(second.id, 13_000));

        assert_eq!(
            engine.react(
                13_001,
                SpeechContext::available(ActivityState::Idle),
                SpeechStimulus::BubbleExpired {
                    sequence: first.sequence,
                    id: first.id,
                },
            ),
            SpeechEffect::None
        );
        assert_eq!(engine.current(13_001), Some(&second));

        assert_eq!(
            engine.react(
                13_002,
                SpeechContext::hidden(ActivityState::Idle),
                SpeechStimulus::ContextChanged,
            ),
            SpeechEffect::Hide {
                sequence: second.sequence,
                id: second.id,
            }
        );
        assert_eq!(engine.current(13_002), None);
    }

    #[test]
    fn matching_expiry_closes_only_the_current_directive() {
        let mut engine = SpeechEngine::new(SequenceRng::new([0, 0]), 0);
        let SpeechEffect::Show(current) = engine.react(
            1_000,
            SpeechContext::available(ActivityState::Idle),
            SpeechStimulus::SingleClick,
        ) else {
            panic!("directive expected");
        };
        assert!(engine.commit_presented(current.id, 1_000));
        assert_eq!(
            engine.react(
                2_000,
                SpeechContext::available(ActivityState::Idle),
                SpeechStimulus::BubbleExpired {
                    sequence: current.sequence,
                    id: current.id,
                },
            ),
            SpeechEffect::None
        );
        assert_eq!(engine.current(2_000), None);
    }

    #[test]
    fn cancelled_drag_end_never_speaks() {
        let mut engine = SpeechEngine::new(SequenceRng::new([0, 0]), 0);
        assert_eq!(
            engine.react(
                1_000,
                SpeechContext::available(ActivityState::Moving),
                SpeechStimulus::DragEnded { cancelled: true },
            ),
            SpeechEffect::None
        );
    }

    struct SequenceRng {
        values: Vec<u64>,
        index: usize,
    }

    impl SequenceRng {
        fn new<const N: usize>(values: [u64; N]) -> Self {
            Self {
                values: values.into(),
                index: 0,
            }
        }
    }

    impl SpeechRng for SequenceRng {
        fn next_u64(&mut self) -> u64 {
            let value = self.values.get(self.index).copied().unwrap_or(0);
            self.index += 1;
            value
        }
    }
}
