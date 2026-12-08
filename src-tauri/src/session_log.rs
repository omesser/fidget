//! Current-session Chat turns, held because `emit_to` only reaches windows that
//! exist. Permission asks already wait on `PendingAsks`; Dialogue of this
//! Completer session belongs in the same log (ADR-0018) even when Chat was
//! never opened, and so does the thinking that led to it (ADR-0034).

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::SystemTime;

use tauri::{Emitter, Manager};

use fidget_core::director::{dialogue_of, typed_line};

use crate::harness::{LiveCall, PlanStep, Replayed};

/// Whose row a logged turn is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Who {
    You,
    Them,
    Thinking,
}

/// Why a turn failed, as `ChatReply` carries it: `error` for the note,
/// `failure` for the Harness's own words.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Failed {
    pub error: Option<String>,
    pub failure: Option<String>,
}

#[derive(Clone)]
pub struct Turn {
    pub who: Who,
    pub said: Option<String>,
    pub reacting_to: Option<String>,
    /// When the line was said, not when Chat later opened. Replay stamps from this.
    pub at: SystemTime,
    /// A turn that failed: why, as `ChatReply` carries it. Kept so a Chat
    /// opened after the failure still shows it.
    pub error: Option<String>,
    pub failure: Option<String>,
}

/// The thinking of an Instance's turn on the wire, waiting here until that
/// Instance's wake is logged.
struct Thinking {
    text: String,
    at: SystemTime,
    over: bool,
}

/// The plan and tool calls of an Instance's turn on the wire, as Chat was
/// sent them. Every call update is kept, since one names only what changed.
/// ponytail: a long turn holds every update until its wake is filed. Merge
/// by id here, as `hearTool` does, if a turn's updates ever grow large.
#[derive(Default)]
struct Work {
    plan: Vec<PlanStep>,
    calls: Vec<LiveCall>,
}

#[derive(Default)]
pub struct Log {
    turns: BTreeMap<String, Vec<Turn>>,
    thinking: BTreeMap<String, Thinking>,
    work: BTreeMap<String, Work>,
    /// What a loaded session replayed, drawn above `turns`.
    restored: BTreeMap<String, Vec<Replayed>>,
}

impl Log {
    pub fn new() -> Self {
        Self::default()
    }

    /// Thinking and work still waiting here belong to a turn nothing filed:
    /// one that was cancelled, or one this line cuts off mid-thought. Either
    /// way the typed line drops them.
    pub fn log_you(&mut self, instance: &str, text: impl Into<String>, at: SystemTime) {
        self.thinking.remove(instance);
        self.work.remove(instance);
        self.turns
            .entry(instance.to_string())
            .or_default()
            .push(Turn {
                who: Who::You,
                said: Some(text.into()),
                reacting_to: None,
                at,
                error: None,
                failure: None,
            });
    }

    /// The whole thought so far, or an empty one when the turn stops thinking.
    /// A thought after that is the next turn's, so the unkept one is dropped.
    pub fn think(&mut self, instance: &str, text: &str, at: SystemTime) {
        match self.thinking.get_mut(instance) {
            Some(thinking) if text.is_empty() => thinking.over = true,
            _ if text.is_empty() => {}
            Some(thinking) if !thinking.over => thinking.text = text.to_string(),
            _ => {
                self.thinking.insert(
                    instance.to_string(),
                    Thinking {
                        text: text.to_string(),
                        at,
                        over: false,
                    },
                );
            }
        }
    }

    /// Peeled planning joins whatever this turn already thought. Returns the
    /// whole text Chat should draw. Survives an empty settle: peel can land
    /// after `end_turn` closed the strip.
    pub fn think_more(&mut self, instance: &str, addition: &str, at: SystemTime) -> String {
        if addition.is_empty() {
            return self
                .thinking
                .get(instance)
                .map(|thinking| thinking.text.clone())
                .unwrap_or_default();
        }
        let (whole, stamped) = match self.thinking.get(instance) {
            Some(thinking) if !thinking.text.is_empty() => {
                (join_thought(&thinking.text, addition), thinking.at)
            }
            _ => (addition.to_string(), at),
        };
        self.thinking.insert(
            instance.to_string(),
            Thinking {
                text: whole.clone(),
                at: stamped,
                over: false,
            },
        );
        whole
    }

    /// The turn's latest plan. An empty one is `end_turn` clearing it.
    pub fn plan(&mut self, instance: &str, steps: &[PlanStep]) {
        self.work.entry(instance.to_string()).or_default().plan = steps.to_vec();
    }

    /// One tool-call update of the turn, kept in the order Chat was sent it.
    pub fn tool(&mut self, instance: &str, call: LiveCall) {
        self.work
            .entry(instance.to_string())
            .or_default()
            .calls
            .push(call);
    }

    /// The plan and tool calls of a turn still on the wire.
    pub fn in_flight(&self, instance: &str) -> (&[PlanStep], &[LiveCall]) {
        self.work
            .get(instance)
            .map_or((&[], &[]), |work| (&work.plan, &work.calls))
    }

    /// A new call starts, which cancels the turn on the wire (ADR-0016).
    /// That turn is never filed, so its plan and tool calls end here.
    pub fn begin_turn(&mut self, instance: &str) {
        self.work.remove(instance);
    }

    /// File this Instance's waiting thinking under the wake that just
    /// arrived, spoken or not. The turn's plan and tool calls end with it.
    pub fn log_thinking(&mut self, instance: &str) {
        self.work.remove(instance);
        if let Some(thinking) = self.thinking.remove(instance) {
            self.turns
                .entry(instance.to_string())
                .or_default()
                .push(Turn {
                    who: Who::Thinking,
                    said: Some(thinking.text),
                    reacting_to: None,
                    at: thinking.at,
                    error: None,
                    failure: None,
                });
        }
    }

    /// The turn's thinking goes in above it. A wake with no words holds
    /// nothing else (ADR-0018).
    pub fn log_them(
        &mut self,
        instance: &str,
        said: Option<String>,
        reacting_to: Option<String>,
        at: SystemTime,
    ) {
        self.log_thinking(instance);
        let Some(said) = said else {
            return;
        };
        self.turns
            .entry(instance.to_string())
            .or_default()
            .push(Turn {
                who: Who::Them,
                said: Some(said),
                reacting_to,
                at,
                error: None,
                failure: None,
            });
    }

    /// One turn's answer, filed once. A turn with no line that failed is
    /// kept as its error, so a Chat opened later does not wait on it forever.
    pub fn log_reply(
        &mut self,
        instance: &str,
        said: Option<String>,
        reacting_to: Option<String>,
        failed: Failed,
        at: SystemTime,
    ) {
        match said {
            None if failed.error.is_some() || failed.failure.is_some() => {
                self.log_failed(instance, failed, at)
            }
            said => self.log_them(instance, said, reacting_to, at),
        }
    }

    /// A turn that ended in an error instead of a line. Its thinking goes
    /// in above it, as a line's does.
    fn log_failed(&mut self, instance: &str, failed: Failed, at: SystemTime) {
        let Failed { error, failure } = failed;
        self.log_thinking(instance);
        self.turns
            .entry(instance.to_string())
            .or_default()
            .push(Turn {
                who: Who::Them,
                said: None,
                reacting_to: None,
                at,
                error,
                failure,
            });
    }

    /// A loaded session's replay, in place of any this Instance held.
    pub fn restore(&mut self, instance: &str, history: Vec<Replayed>) {
        self.restored.insert(instance.to_string(), history);
    }

    pub fn restored(&self, instance: &str) -> Vec<Replayed> {
        self.restored.get(instance).cloned().unwrap_or_default()
    }

    pub fn replay(&self, instance: &str) -> Vec<Turn> {
        self.turns.get(instance).cloned().unwrap_or_default()
    }

    /// The thought of a turn still on the wire, and whether it stopped.
    pub fn thinking(&self, instance: &str) -> Option<(&str, bool)> {
        self.thinking
            .get(instance)
            .map(|thinking| (thinking.text.as_str(), thinking.over))
    }

    /// Drop what one Instance's replaced session said.
    ///
    /// One Instance, not all of them: wiping the others would empty windows still standing.
    pub fn forget(&mut self, instance: &str) {
        self.turns.remove(instance);
        self.thinking.remove(instance);
        self.work.remove(instance);
        self.restored.remove(instance);
    }
}

/// A loaded session's replay as Chat draws it: a prompt's typed line as its own
/// row ahead of the frame, and a reply as its dialogue. A reply that names only
/// a Behavior said nothing and draws no row.
pub fn drawn(history: Vec<Replayed>, behaviors: &[String]) -> Vec<Replayed> {
    history
        .into_iter()
        .flat_map(|entry| match entry {
            Replayed::Prompt { text } => {
                let typed = typed_line(&text)
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .map(|line| Replayed::Typed {
                        text: line.to_string(),
                    });
                typed
                    .into_iter()
                    .chain([Replayed::Prompt { text }])
                    .collect()
            }
            Replayed::Reply { text } => dialogue_of(&text, behaviors)
                .map(|text| Replayed::Reply { text })
                .into_iter()
                .collect(),
            other => vec![other],
        })
        .collect()
}

fn with_log(app: &tauri::AppHandle, f: impl FnOnce(&mut Log)) {
    if let Some(held) = app.try_state::<Mutex<Log>>() {
        if let Ok(mut log) = held.lock() {
            f(&mut log);
        }
    }
}

pub fn log_you(app: &tauri::AppHandle, instance: &str, text: impl Into<String>, at: SystemTime) {
    with_log(app, |log| log.log_you(instance, text, at));
}

/// `keep` and `show` under one lock, so a Chat that opens mid-turn replays
/// this state or a later one, never an earlier one. `show` alone when no log
/// is managed.
fn keep_and_show(app: &tauri::AppHandle, keep: impl FnOnce(&mut Log), show: impl FnOnce()) {
    let mut show = Some(show);
    with_log(app, |log| {
        keep(log);
        if let Some(show) = show.take() {
            show();
        }
    });
    if let Some(show) = show {
        show();
    }
}

/// Keep the thought and `show` it, as `keep_and_show` does.
pub fn think(
    app: &tauri::AppHandle,
    instance: &str,
    text: &str,
    at: SystemTime,
    show: impl FnOnce(),
) {
    keep_and_show(app, |log| log.think(instance, text, at), show);
}

/// Keep the plan and `show` it, as `keep_and_show` does.
pub fn plan(app: &tauri::AppHandle, instance: &str, steps: &[PlanStep], show: impl FnOnce()) {
    keep_and_show(app, |log| log.plan(instance, steps), show);
}

/// Keep the tool-call update and `show` it, as `keep_and_show` does.
pub fn tool(app: &tauri::AppHandle, instance: &str, call: LiveCall, show: impl FnOnce()) {
    keep_and_show(app, |log| log.tool(instance, call), show);
}

/// Peeled planning joined to the turn's thought so far. The addition alone
/// when no session log is managed (probe / tests with no Chat surface).
pub fn think_more(
    app: &tauri::AppHandle,
    instance: &str,
    addition: &str,
    at: SystemTime,
) -> String {
    let mut whole = None;
    with_log(app, |log| {
        whole = Some(log.think_more(instance, addition, at));
    });
    whole.unwrap_or_else(|| addition.to_string())
}

pub fn log_thinking(app: &tauri::AppHandle, instance: &str) {
    with_log(app, |log| log.log_thinking(instance));
}

/// Join peeled planning onto a thought already on the wire.
fn join_thought(prior: &str, addition: &str) -> String {
    if prior.ends_with("\n\n") {
        format!("{prior}{addition}")
    } else if prior.ends_with('\n') {
        format!("{prior}\n{addition}")
    } else {
        format!("{prior}\n\n{addition}")
    }
}

/// The answer to a Chat turn: its line, or the error that came instead.
pub fn log_reply(
    app: &tauri::AppHandle,
    instance: &str,
    said: Option<String>,
    reacting_to: Option<String>,
    failed: Failed,
    at: SystemTime,
) {
    with_log(app, |log| {
        log.log_reply(instance, said, reacting_to, failed, at)
    });
}

pub fn restore(app: &tauri::AppHandle, instance: &str, history: Vec<Replayed>) {
    with_log(app, |log| log.restore(instance, history));
}

pub fn restored(app: &tauri::AppHandle, instance: &str) -> Vec<Replayed> {
    app.try_state::<Mutex<Log>>()
        .and_then(|held| held.lock().ok().map(|log| log.restored(instance)))
        .unwrap_or_default()
}

pub fn replay(app: &tauri::AppHandle, instance: &str) -> Vec<Turn> {
    app.try_state::<Mutex<Log>>()
        .and_then(|held| held.lock().ok().map(|log| log.replay(instance)))
        .unwrap_or_default()
}

/// Replay the thought, plan and tool calls of a turn still on the wire, under
/// the lock `think`, `plan` and `tool` show under.
pub fn replay_turn(
    app: &tauri::AppHandle,
    instance: &str,
    replay: impl FnOnce(Option<(&str, bool)>, &[PlanStep], &[LiveCall]),
) {
    with_log(app, |log| {
        let (plan, calls) = log.in_flight(instance);
        replay(log.thinking(instance), plan, calls);
    });
}

/// A new call on `instance` started; see `Log::begin_turn`.
pub fn begin_turn(app: &tauri::AppHandle, instance: &str) {
    with_log(app, |log| log.begin_turn(instance));
}

/// A dismissed Instance's turns go with it.
///
/// Own call so one Instance's new session does not empty another's window.
pub fn forget(app: &tauri::AppHandle, instance: &str) {
    with_log(app, |log| log.forget(instance));
}

/// Who holds an Instance's turns and can tell its Chat the session ended.
pub(crate) trait SessionSurface {
    fn forget_turns(&self, instance: &str);
    fn announce_session(&self, instance: &str, why: &str);
}

impl SessionSurface for tauri::AppHandle {
    fn forget_turns(&self, instance: &str) {
        forget(self, instance);
    }

    fn announce_session(&self, instance: &str, why: &str) {
        let _ = self.emit_to(
            crate::chat_label(instance),
            crate::chat_surface::CHAT_SESSION_EVENT,
            why,
        );
    }
}

#[cfg(test)]
thread_local! {
    static SESSION_DIR: std::cell::RefCell<Option<std::path::PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// Point this thread's session lines at `dir` for `body`. The user's data
/// folder is the default, and a test must not write a line there.
#[cfg(test)]
pub(crate) fn with_session_dir<T>(dir: std::path::PathBuf, body: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            SESSION_DIR.with(|slot| *slot.borrow_mut() = None);
        }
    }
    SESSION_DIR.with(|slot| *slot.borrow_mut() = Some(dir));
    let _reset = Reset;
    body()
}

fn session_dir() -> std::path::PathBuf {
    #[cfg(test)]
    {
        if let Some(dir) = SESSION_DIR.with(|slot| slot.borrow().clone()) {
            return dir;
        }
    }
    fidget_core::paths::data_dir()
}

/// The Completer session behind `instance` was replaced, for the reason `why`.
pub fn new_session(host: &impl SessionSurface, instance: &str, why: &str) {
    host.forget_turns(instance);
    crate::action_log::append(
        &session_dir(),
        "session",
        serde_json::json!({ "instance": instance, "why": why }),
    );
    host.announce_session(instance, why);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    /// Production change that would fail this: dropping a spoken line because
    /// no Chat surface was listening. ADR-0018 puts every Dialogue in that log.
    #[test]
    fn a_spoken_line_is_still_there_when_chat_opens_later() {
        let mut log = Log::new();
        log.log_them(
            "buddy-1",
            Some("hello from the bubble".into()),
            Some("when poked".into()),
            UNIX_EPOCH,
        );

        let turns = log.replay("buddy-1");
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].who, Who::Them);
        assert_eq!(turns[0].said.as_deref(), Some("hello from the bubble"));
        assert_eq!(turns[0].reacting_to.as_deref(), Some("when poked"));
    }

    /// Production change that would fail this: filing a reply's error over
    /// the line it did say.
    #[test]
    fn a_reply_with_a_line_keeps_the_line_not_the_error() {
        let mut log = Log::new();
        log.log_reply(
            "buddy-1",
            Some("partial".into()),
            None,
            Failed {
                error: Some("usage".into()),
                failure: None,
            },
            UNIX_EPOCH,
        );

        let turns = log.replay("buddy-1");
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].said.as_deref(), Some("partial"));
        assert_eq!(turns[0].error, None);
    }

    /// Production change that would fail this: a failed turn leaving no row,
    /// so a Chat opened afterwards shows the typed line waiting forever.
    #[test]
    fn a_failed_turn_is_still_there_when_chat_opens_later() {
        let mut log = Log::new();
        log.log_you("buddy-1", "hi", UNIX_EPOCH);
        log.log_reply(
            "buddy-1",
            None,
            None,
            Failed {
                error: Some("usage".into()),
                failure: Some(
                    "API error (status 402 Payment Required): Grok Build usage balance exhausted"
                        .into(),
                ),
            },
            UNIX_EPOCH,
        );

        let turns = log.replay("buddy-1");
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[1].who, Who::Them);
        assert_eq!(turns[1].said, None);
        assert_eq!(turns[1].error.as_deref(), Some("usage"));
        assert_eq!(
            turns[1].failure.as_deref(),
            Some("API error (status 402 Payment Required): Grok Build usage balance exhausted")
        );
    }

    /// Production change that would fail this: replaying Instance A's Dialogue
    /// into Instance B's window.
    #[test]
    fn replay_is_the_instance_that_said_it() {
        let mut log = Log::new();
        log.log_them(
            "a",
            Some("from A".into()),
            Some("unprompted".into()),
            UNIX_EPOCH,
        );
        log.log_them(
            "b",
            Some("from B".into()),
            Some("when summoned".into()),
            UNIX_EPOCH,
        );

        let a = log.replay("a");
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].said.as_deref(), Some("from A"));
        assert!(log.replay("missing").is_empty());
    }

    /// Production change that would fail this: holding a Behavior-only wake
    /// that has no words (ADR-0018: nothing is held for that).
    #[test]
    fn a_wake_with_no_dialogue_is_not_held() {
        let mut log = Log::new();
        log.log_them("buddy-1", None, None, UNIX_EPOCH);
        assert!(log.replay("buddy-1").is_empty());
    }

    /// Production change that would fail this: Chat showing only the fidget's
    /// lines after a close and reopen, dropping the typed request.
    #[test]
    fn typed_and_spoken_stay_in_order() {
        let mut log = Log::new();
        log.log_them(
            "buddy-1",
            Some("unprompted hi".into()),
            Some("unprompted".into()),
            UNIX_EPOCH,
        );
        log.log_you("buddy-1", "what are you standing on?", UNIX_EPOCH);
        log.log_them(
            "buddy-1",
            Some("the desktop floor".into()),
            None,
            UNIX_EPOCH,
        );

        let turns = log.replay("buddy-1");
        assert_eq!(turns.len(), 3);
        assert!(turns[0].reacting_to.is_some());
        assert_eq!(turns[1].who, Who::You);
        assert_eq!(turns[1].said.as_deref(), Some("what are you standing on?"));
        assert_eq!(turns[2].who, Who::Them);
        assert_eq!(turns[2].said.as_deref(), Some("the desktop floor"));
    }

    /// Production change that would fail this: splicing a loaded session's
    /// history into this run's turns, stacking a second restore on the first,
    /// or keeping it after the session is replaced.
    #[test]
    fn restored_history_stands_apart_once_until_the_session_goes() {
        let mut log = Log::new();
        log.log_you("buddy-1", "are you back?", UNIX_EPOCH);
        let reply = |text: &str| Replayed::Reply {
            text: text.to_string(),
        };

        log.restore("buddy-1", vec![reply("Hello from before")]);
        log.restore("buddy-1", vec![reply("Hello from before"), reply("Done.")]);
        log.restore("buddy-2", vec![reply("Other window")]);

        assert_eq!(
            log.restored("buddy-1"),
            [reply("Hello from before"), reply("Done.")]
        );
        let turns: Vec<_> = log
            .replay("buddy-1")
            .iter()
            .map(|turn| (turn.who, turn.said.clone()))
            .collect();
        assert_eq!(turns, [(Who::You, Some("are you back?".to_string()))]);
        log.forget("buddy-1");
        assert_eq!(log.restored("buddy-1"), []);
        assert_eq!(log.restored("buddy-2"), [reply("Other window")]);
    }

    /// Production change that would fail this: forgetting every Instance's
    /// turns when one Instance's session is replaced. A Retarget, a Character
    /// switch or a saved Instance Prompt replaces one; the rest are mid-conversation.
    #[test]
    fn forgetting_one_instance_leaves_the_others_conversation() {
        let mut log = Log::new();
        log.log_you("saved", "before the edit", UNIX_EPOCH);
        log.log_you("other", "still talking", UNIX_EPOCH);

        log.forget("saved");

        assert!(log.replay("saved").is_empty());
        assert_eq!(log.replay("other").len(), 1);
    }

    /// Production change that would fail this: stamping a replayed line with
    /// Chat-open time instead of the instant it was said (ADR-0018: one conversation).
    #[test]
    fn replay_keeps_the_moment_the_line_was_said() {
        let mut log = Log::new();
        let first = UNIX_EPOCH + Duration::from_secs(1_000);
        let second = first + Duration::from_secs(20 * 60);
        log.log_you("buddy-1", "typed twenty minutes ago", first);
        log.log_them("buddy-1", Some("answered later".into()), None, second);

        let turns = log.replay("buddy-1");
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0].at, first);
        assert_eq!(turns[1].at, second);
        assert_ne!(turns[0].at, turns[1].at);
        assert_ne!(turns[0].at, SystemTime::now());
        assert_ne!(turns[1].at, SystemTime::now());
    }

    /// Production change that would fail this: a reopened Chat showing the
    /// answer without the thinking that led to it (ADR-0034), or a thought
    /// kept as each partial text the wire sent rather than the whole one.
    #[test]
    fn thinking_is_kept_above_the_reply_it_led_to() {
        let mut log = Log::new();
        let first = UNIX_EPOCH + Duration::from_secs(1_000);
        log.log_you("buddy-1", "what are you standing on?", first);
        log.think("buddy-1", "Reading", first);
        log.think(
            "buddy-1",
            "Reading the roster",
            first + Duration::from_secs(2),
        );
        log.think("buddy-1", "", first + Duration::from_secs(3));
        log.log_them(
            "buddy-1",
            Some("the desktop floor".into()),
            None,
            first + Duration::from_secs(4),
        );

        let turns = log.replay("buddy-1");
        let kept: Vec<_> = turns
            .iter()
            .map(|t| (t.who, t.said.as_deref(), t.at))
            .collect();
        assert_eq!(
            kept,
            [
                (Who::You, Some("what are you standing on?"), first),
                (Who::Thinking, Some("Reading the roster"), first),
                (
                    Who::Them,
                    Some("the desktop floor"),
                    first + Duration::from_secs(4)
                ),
            ]
        );
    }

    /// Production change that would fail this: a cancelled turn's thinking,
    /// which nothing filed, surfacing above the next turn's reply instead.
    #[test]
    fn a_cancelled_turns_thinking_gives_way_to_the_next_turns() {
        let mut log = Log::new();
        let later = UNIX_EPOCH + Duration::from_secs(60);
        log.think("buddy-1", "Should I nap?", UNIX_EPOCH);
        log.think("buddy-1", "", UNIX_EPOCH);
        log.think("buddy-1", "Checking the desk", later);
        log.log_them("buddy-1", Some("on it".into()), None, later);

        let turns = log.replay("buddy-1");
        assert_eq!(turns[0].who, Who::Thinking);
        assert_eq!(turns[0].said.as_deref(), Some("Checking the desk"));
        assert_eq!(turns[0].at, later);
        assert_eq!(turns.len(), 2);
    }

    /// Production change that would fail this: a turn with thinking and no
    /// line losing the thinking too, which is the only trace that turn left.
    #[test]
    fn thinking_is_kept_when_the_turn_said_nothing() {
        let mut log = Log::new();
        log.think("buddy-1", "Weighing a nap", UNIX_EPOCH);
        log.log_them("buddy-1", None, None, UNIX_EPOCH);

        let turns = log.replay("buddy-1");
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].who, Who::Thinking);
    }

    /// Production change that would fail this: a wake that moved the sprite and
    /// said nothing dropping the thinking the live window showed, or leaving it
    /// to land above the next, unrelated reply.
    #[test]
    fn a_wake_that_says_nothing_keeps_its_thinking_and_no_more() {
        let mut log = Log::new();
        log.think("buddy-1", "Should I nap?", UNIX_EPOCH);
        log.think("buddy-1", "", UNIX_EPOCH);
        log.log_thinking("buddy-1");
        log.log_them("buddy-1", Some("hi".into()), None, UNIX_EPOCH);

        let who: Vec<_> = log.replay("buddy-1").iter().map(|t| t.who).collect();
        assert_eq!(who, [Who::Thinking, Who::Them]);
    }

    /// Production change that would fail this: a typed question's reply, which
    /// thought nothing, filed under the thinking of a turn that was cancelled.
    #[test]
    fn a_typed_line_drops_thinking_nothing_filed() {
        let mut log = Log::new();
        log.think("buddy-1", "Half a thought", UNIX_EPOCH);
        log.think("buddy-1", "", UNIX_EPOCH);
        log.log_you("buddy-1", "next question", UNIX_EPOCH);
        log.log_them("buddy-1", Some("answer".into()), None, UNIX_EPOCH);

        let who: Vec<_> = log.replay("buddy-1").iter().map(|t| t.who).collect();
        assert_eq!(who, [Who::You, Who::Them]);
    }

    /// Production change that would fail this: a turn the typed line cut off
    /// mid-thought, whose thinking never got its empty settle, filing that
    /// thinking above the typed question's reply.
    #[test]
    fn a_typed_line_drops_thinking_cut_off_mid_stream() {
        let mut log = Log::new();
        log.think("buddy-1", "Half a thought", UNIX_EPOCH);
        log.log_you("buddy-1", "next question", UNIX_EPOCH);
        log.log_them("buddy-1", Some("answer".into()), None, UNIX_EPOCH);

        let who: Vec<_> = log.replay("buddy-1").iter().map(|t| t.who).collect();
        assert_eq!(who, [Who::You, Who::Them]);
    }

    /// Production change that would fail this: a Chat that opens mid-turn,
    /// after the thought was emitted to no listener, never drawing it.
    #[test]
    fn a_chat_opened_mid_turn_reads_the_thought_on_the_wire() {
        let mut log = Log::new();
        assert_eq!(log.thinking("buddy-1"), None);
        log.think("buddy-1", "Thought 1 of four.", UNIX_EPOCH);
        assert_eq!(log.thinking("buddy-1"), Some(("Thought 1 of four.", false)));
        log.think("buddy-1", "", UNIX_EPOCH);
        assert_eq!(log.thinking("buddy-1"), Some(("Thought 1 of four.", true)));
        log.log_them("buddy-1", Some("ok".into()), None, UNIX_EPOCH);
        assert_eq!(log.thinking("buddy-1"), None);
    }

    /// Production change that would fail this: a Chat that an ask opens
    /// mid-turn missing the plan and tool rows sent before it listened, or
    /// drawing a finished turn's as if still running.
    #[test]
    fn a_chat_opened_mid_turn_reads_the_plan_and_tool_calls_on_the_wire() {
        let step = PlanStep {
            content: "read the roster".into(),
            priority: "high".into(),
            status: "in_progress".into(),
        };
        let call = |status: &str| LiveCall {
            id: "call-1".into(),
            title: Some("Read roster".into()),
            name: None,
            kind: None,
            status: Some(status.into()),
            raw_input: None,
            raw_output: None,
            locations: None,
            content: None,
        };
        let mut log = Log::new();
        log.plan("buddy-1", std::slice::from_ref(&step));
        log.tool("buddy-1", call("pending"));
        log.tool("buddy-1", call("completed"));

        let (plan, calls) = log.in_flight("buddy-1");
        assert_eq!(plan, [step]);
        let statuses: Vec<_> = calls.iter().map(|c| c.status.as_deref()).collect();
        assert_eq!(statuses, [Some("pending"), Some("completed")]);

        log.log_them("buddy-1", Some("done".into()), None, UNIX_EPOCH);
        let (plan, calls) = log.in_flight("buddy-1");
        assert!(plan.is_empty() && calls.is_empty());
    }

    /// A newer call cancels the turn on the wire (ADR-0016), and that turn
    /// is never filed. Its rows must not replay as still running beside the
    /// new turn's.
    #[test]
    fn a_new_turn_drops_the_cancelled_turns_plan_and_tool_calls() {
        let mut log = Log::new();
        log.plan(
            "buddy-1",
            &[PlanStep {
                content: "old plan".into(),
                priority: "high".into(),
                status: "in_progress".into(),
            }],
        );
        log.tool(
            "buddy-1",
            LiveCall {
                id: "old-call".into(),
                title: None,
                name: None,
                kind: None,
                status: Some("in_progress".into()),
                raw_input: None,
                raw_output: None,
                locations: None,
                content: None,
            },
        );

        log.begin_turn("buddy-1");

        let (plan, calls) = log.in_flight("buddy-1");
        assert!(plan.is_empty() && calls.is_empty(), "{plan:?} {calls:?}");
    }

    /// Production change that would fail this: the old session's thinking
    /// landing above the new session's first reply.
    #[test]
    fn a_replaced_session_forgets_thinking_still_on_the_wire() {
        let mut log = Log::new();
        log.think("buddy-1", "From the old session", UNIX_EPOCH);
        log.forget("buddy-1");
        log.log_them("buddy-1", Some("fresh".into()), None, UNIX_EPOCH);

        let who: Vec<_> = log.replay("buddy-1").iter().map(|t| t.who).collect();
        assert_eq!(who, [Who::Them]);
    }

    /// Production change that would fail this: peeled planning replacing a
    /// Harness thought already on the wire, so Chat keeps only the peel.
    #[test]
    fn peeled_planning_adds_to_a_thought_already_streamed() {
        let mut log = Log::new();
        log.think("buddy-1", "Weighing a nap", UNIX_EPOCH);
        let whole = log.think_more("buddy-1", "Planning first.", UNIX_EPOCH);

        assert_eq!(whole, "Weighing a nap\n\nPlanning first.");
        log.log_them("buddy-1", Some("ok".into()), None, UNIX_EPOCH);
        assert_eq!(
            log.replay("buddy-1")[0].said.as_deref(),
            Some("Weighing a nap\n\nPlanning first.")
        );
    }

    /// Production change that would fail this: an empty settle before the peel
    /// drops the streamed thought, so only the peel is filed.
    #[test]
    fn peeled_planning_adds_after_the_turn_stopped_thinking() {
        let mut log = Log::new();
        log.think("buddy-1", "Weighing a nap", UNIX_EPOCH);
        log.think("buddy-1", "", UNIX_EPOCH);
        let whole = log.think_more("buddy-1", "Planning first.", UNIX_EPOCH);

        assert_eq!(whole, "Weighing a nap\n\nPlanning first.");
        log.log_thinking("buddy-1");
        assert_eq!(
            log.replay("buddy-1")[0].said.as_deref(),
            Some("Weighing a nap\n\nPlanning first.")
        );
    }

    /// Production change that would fail this: thinking waiting in one slot
    /// for whichever Instance wakes next, so two Instances thinking at once on
    /// the HTTP lane file each other's thinking above their replies.
    #[test]
    fn two_instances_thinking_at_once_file_to_their_own_replies() {
        let mut log = Log::new();
        log.think("buddy-a", "A reads the roster", UNIX_EPOCH);
        log.think("buddy-b", "B checks the desk", UNIX_EPOCH);
        log.think("buddy-a", "A reads the roster twice", UNIX_EPOCH);
        log.think("buddy-b", "", UNIX_EPOCH);
        log.log_them("buddy-b", Some("B answers".into()), None, UNIX_EPOCH);
        log.think("buddy-a", "", UNIX_EPOCH);
        log.log_them("buddy-a", Some("A answers".into()), None, UNIX_EPOCH);

        let kept = |instance| {
            log.replay(instance)
                .into_iter()
                .map(|t| (t.who, t.said))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            kept("buddy-a"),
            [
                (Who::Thinking, Some("A reads the roster twice".into())),
                (Who::Them, Some("A answers".into())),
            ]
        );
        assert_eq!(
            kept("buddy-b"),
            [
                (Who::Thinking, Some("B checks the desk".into())),
                (Who::Them, Some("B answers".into())),
            ]
        );
    }

    /// Production change that would fail this: a line typed to one fidget, or
    /// one fidget's replaced session, dropping another fidget's thinking.
    #[test]
    fn one_instances_typed_line_or_new_session_keeps_anothers_thinking() {
        let mut log = Log::new();
        log.think("buddy-b", "B checks the desk", UNIX_EPOCH);
        log.log_you("buddy-a", "hello A", UNIX_EPOCH);
        log.forget("buddy-a");
        log.log_them("buddy-b", Some("B answers".into()), None, UNIX_EPOCH);

        let who: Vec<_> = log.replay("buddy-b").iter().map(|t| t.who).collect();
        assert_eq!(who, [Who::Thinking, Who::Them]);
    }

    fn declares(names: &[&str]) -> Vec<String> {
        names.iter().map(ToString::to_string).collect()
    }

    fn reply(text: &str) -> Replayed {
        Replayed::Reply {
            text: text.to_string(),
        }
    }

    /// Production change that would fail this: Chat drawing a restored reply
    /// with its Behavior line, where the live row draws only the dialogue.
    #[test]
    fn a_restored_reply_is_its_dialogue_and_not_its_behavior_line() {
        let history = vec![
            reply("nod | Still here"),
            reply("wave\nHello from before"),
            reply("wave"),
            reply("Done."),
        ];
        assert_eq!(
            drawn(history, &declares(&["wave", "nod"])),
            vec![
                reply("Still here"),
                reply("Hello from before"),
                reply("Done.")
            ]
        );
    }

    /// Production change that would fail this: a restored prompt drawn as the
    /// whole frame and nothing the user typed.
    #[test]
    fn a_restored_prompt_gains_the_line_the_user_typed() {
        use fidget_core::director::{Context, Happened};
        let frame = |happened| {
            fidget_core::director::ModelDirector::new(
                NoCompleter,
                ["wave"],
                "buddy-1",
                "bmo",
                false,
            )
            .prompt(
                &Context {
                    happened,
                    ..Context::quiet()
                },
                None,
            )
        };
        let typed = frame(Happened::Chat("what are you standing on?".to_string()));
        let ambient = frame(Happened::Proactive);
        let prompt = |text: &str| Replayed::Prompt {
            text: text.to_string(),
        };
        assert_eq!(
            drawn(vec![prompt(&typed), prompt(&ambient)], &[]),
            vec![
                Replayed::Typed {
                    text: "what are you standing on?".to_string()
                },
                prompt(&typed),
                prompt(&ambient),
            ]
        );
    }

    struct NoCompleter;

    impl fidget_core::director::Completer for NoCompleter {
        fn complete(
            &self,
            _: &fidget_core::director::WakeRequest,
            _: &dyn Fn(&str),
        ) -> Result<fidget_core::director::Reply, String> {
            Err("no model".to_string())
        }
    }
}
