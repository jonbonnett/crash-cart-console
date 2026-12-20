//! Keys caught by the Windows keyboard hook, turned into the adapter's key messages straight
//! away, on the hook's own side, without waiting for the window to draw its next frame.
//!
//! This is the part that decides what to send; `winkeys` runs it (Windows only). It's kept
//! apart, with no Windows in it, so the tests can run it anywhere.

use crate::proto;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

/// Openterface: the shortest time between two taps of a held key. A tap holds its key down
/// for about 40 ms; taps closer together than this would run into each other and read as one
/// long hold.
pub const REPEAT_TAP_EVERY: Duration = Duration::from_millis(60);

/// How long after the last key is let go that "all keys up" is said a second time, in case
/// the first one was lost on the way (a server whose key-up never arrives keeps repeating
/// that key).
pub const KEY_UP_AGAIN: Duration = Duration::from_millis(100);

/// What happened to one key.
#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    /// Key messages for the adapter, in order.
    pub send: Vec<Vec<u8>>,
    /// Ctrl+Alt+Shift: the keyboard goes back to this computer.
    pub released: bool,
}

/// The keys the hook has pressed on the server.
pub struct HookedKeys {
    /// The adapter is an Openterface, which taps keys instead of holding them.
    pub openterface: bool,
    held: BTreeSet<u8>,
    last_repeat_tap: Option<Instant>,
    /// When to say "all keys up" again, and for which key.
    confirm: Option<(Instant, u8)>,
}

impl HookedKeys {
    pub fn new(openterface: bool) -> Self {
        HookedKeys { openterface, held: BTreeSet::new(), last_repeat_tap: None, confirm: None }
    }

    /// Whether any key the hook pressed is still down on the server.
    pub fn holding(&self) -> bool {
        !self.held.is_empty()
    }

    /// One key from the hook. `others_down`: the window still holds keys of its own on the
    /// server (the on-screen keyboard's), so letting go of these isn't "everything up".
    pub fn key(&mut self, u: u8, down: bool, others_down: bool, now: Instant) -> Outcome {
        let mut out = Outcome::default();
        if down {
            if self.held.insert(u) {
                out.send.push(proto::key_msg(u, true, false));
                self.confirm = None;
            } else if self.openterface && !proto::is_modifier(u)
                && self.last_repeat_tap.is_none_or(|t| now.duration_since(t) >= REPEAT_TAP_EVERY)
            {
                // Held keys repeat on this PC. The StarTech's server repeats them itself; an
                // Openterface taps keys, so there the repeats carry on tapping.
                self.last_repeat_tap = Some(now);
                out.send.push(proto::key_msg(u, true, false));
            }
        } else if self.held.remove(&u) {
            let all_up = self.held.is_empty() && !others_down;
            out.send.push(proto::key_msg(u, false, all_up));
            if all_up {
                self.confirm = Some((now + KEY_UP_AGAIN, u));
            }
        }
        let ctrl = self.held.contains(&proto::LCTRL) || self.held.contains(&proto::RCTRL);
        let alt = self.held.contains(&proto::LALT) || self.held.contains(&proto::RALT);
        let shift = self.held.contains(&proto::LSHIFT) || self.held.contains(&proto::RSHIFT);
        if ctrl && alt && shift {
            out.send.extend(self.release_all(others_down, now));
            out.released = true;
        }
        out
    }

    /// Lets go of every key the hook pressed.
    pub fn release_all(&mut self, others_down: bool, now: Instant) -> Vec<Vec<u8>> {
        let keys: Vec<u8> = std::mem::take(&mut self.held).into_iter().collect();
        let n = keys.len();
        if n > 0 && !others_down {
            self.confirm = Some((now + KEY_UP_AGAIN, keys[n - 1]));
        }
        keys.iter().enumerate().map(|(i, &u)| proto::key_msg(u, false, i + 1 == n && !others_down)).collect()
    }

    /// When `due` next has something to do.
    pub fn next_due(&self) -> Option<Instant> {
        self.confirm.map(|c| c.0)
    }

    /// "All keys up" again, once it's due, if nothing has been pressed since.
    pub fn due(&mut self, others_down: bool, now: Instant) -> Option<Vec<u8>> {
        let (at, u) = self.confirm?;
        if at > now {
            return None;
        }
        self.confirm = None;
        (self.held.is_empty() && !others_down).then(|| proto::key_msg(u, false, true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOWN_ARROW: u8 = 0x51;
    const A: u8 = 0x04;

    /// The key messages as (USB key code, pressed, all keys up).
    fn keys(msgs: &[Vec<u8>]) -> Vec<(u8, bool, bool)> {
        msgs.iter().map(|m| (m[1], m[3] != 0, m[4] != 0)).collect()
    }

    #[test]
    fn a_press_and_release_reach_the_server() {
        let t = Instant::now();
        let mut k = HookedKeys::new(false);
        assert_eq!(keys(&k.key(DOWN_ARROW, true, false, t).send), vec![(DOWN_ARROW, true, false)]);
        assert!(k.holding());
        assert_eq!(keys(&k.key(DOWN_ARROW, false, false, t).send), vec![(DOWN_ARROW, false, true)]);
        assert!(!k.holding());
    }

    #[test]
    fn the_startech_server_repeats_held_keys_itself() {
        let t = Instant::now();
        let mut k = HookedKeys::new(false);
        k.key(DOWN_ARROW, true, false, t);
        assert!(k.key(DOWN_ARROW, true, false, t + Duration::from_secs(1)).send.is_empty());
    }

    #[test]
    fn kvm_go_repeats_are_tapped_no_faster_than_the_taps_go_out() {
        let t = Instant::now();
        let ms = Duration::from_millis;
        let mut k = HookedKeys::new(true);
        k.key(DOWN_ARROW, true, false, t);
        // This PC repeats about every 33 ms; only one tap per REPEAT_TAP_EVERY goes on.
        let sent: usize = (1..=6).map(|i| k.key(DOWN_ARROW, true, false, t + ms(33 * i)).send.len()).sum();
        assert_eq!(sent, 3); // at 33, 99 and 165 ms
        assert_eq!(keys(&k.key(DOWN_ARROW, false, false, t + ms(200)).send), vec![(DOWN_ARROW, false, true)]);
    }

    #[test]
    fn held_modifiers_are_never_tapped() {
        let t = Instant::now();
        let mut k = HookedKeys::new(true);
        let mut sent = Vec::new();
        for (u, d) in [(proto::LSHIFT, true), (proto::LSHIFT, true), (A, true), (A, false), (proto::LSHIFT, false)] {
            sent.extend(k.key(u, d, false, t + Duration::from_secs(1)).send);
        }
        assert_eq!(keys(&sent), vec![(proto::LSHIFT, true, false), (A, true, false), (A, false, false), (proto::LSHIFT, false, true)]);
    }

    #[test]
    fn a_release_without_its_press_sends_nothing() {
        let mut k = HookedKeys::new(false);
        assert!(k.key(A, false, false, Instant::now()).send.is_empty());
    }

    #[test]
    fn keys_the_window_holds_keep_everything_from_being_up() {
        let t = Instant::now();
        let mut k = HookedKeys::new(false);
        k.key(A, true, true, t);
        assert_eq!(keys(&k.key(A, false, true, t).send), vec![(A, false, false)]);
        assert!(k.due(true, t + KEY_UP_AGAIN).is_none());
    }

    #[test]
    fn ctrl_alt_shift_gives_the_keyboard_back() {
        let t = Instant::now();
        let mut k = HookedKeys::new(false);
        k.key(proto::LCTRL, true, false, t);
        k.key(proto::LALT, true, false, t);
        let out = k.key(proto::LSHIFT, true, false, t);
        assert!(out.released);
        assert!(!k.holding());
        let sent = keys(&out.send);
        // Shift goes down, then all three are let go, the last saying everything is up.
        assert_eq!(sent.len(), 4);
        assert!(sent[1..].iter().all(|k| !k.1));
        assert!(sent[3].2);
    }

    #[test]
    fn right_ctrl_alt_shift_also_gives_the_keyboard_back() {
        let t = Instant::now();
        let mut k = HookedKeys::new(false);
        k.key(proto::RCTRL, true, false, t);
        k.key(proto::RALT, true, false, t);
        let out = k.key(proto::RSHIFT, true, false, t);
        assert!(out.released);
        assert!(!k.holding());
    }

    #[test]
    fn everything_up_is_said_again_shortly_after() {
        let t = Instant::now();
        let mut k = HookedKeys::new(true);
        k.key(DOWN_ARROW, true, false, t);
        k.key(DOWN_ARROW, false, false, t);
        assert_eq!(k.next_due(), Some(t + KEY_UP_AGAIN));
        assert!(k.due(false, t).is_none());
        assert_eq!(k.due(false, t + KEY_UP_AGAIN), Some(proto::key_msg(DOWN_ARROW, false, true)));
        assert!(k.next_due().is_none());
        // A new press before it's due calls it off.
        k.key(A, true, false, t);
        k.key(A, false, false, t);
        k.key(DOWN_ARROW, true, false, t + Duration::from_millis(50));
        assert!(k.due(false, t + KEY_UP_AGAIN).is_none());
    }

    #[test]
    fn letting_go_of_everything() {
        let t = Instant::now();
        let mut k = HookedKeys::new(false);
        k.key(proto::LSHIFT, true, false, t);
        k.key(A, true, false, t);
        let sent = keys(&k.release_all(false, t));
        assert_eq!(sent.len(), 2);
        assert_eq!(sent.iter().filter(|k| k.2).count(), 1);
        assert!(sent[1].2);
        assert!(k.release_all(false, t).is_empty());
    }
}
