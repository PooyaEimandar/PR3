//! The rules an action must pass, on plain numbers and yes-or-no facts so that Verus can
//! prove them (docs Sec. 12): `script/verus.sh` checks this very file, for every input.
//! The policy and the gate gather the facts and run these functions.
//!
//! What follows `ensures` is the rule, and changing one needs the owner's approval
//! (RFC-004, Sec. 14). Without Verus the attributes are left out of the build.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DAY_MS: u64 = 24 * 60 * 60 * 1000;

/// An envelope older than this is stale.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_AGE_MS: u64 = 30_000;
/// An envelope this far ahead of the clock is refused.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_SKEW_MS: u64 = 2_000;

/// How an envelope's time compares with the clock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Age {
    Fresh,
    Stale,
    FromTheFuture,
}

/// What the policy looks at when an action is proposed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Facts {
    /// The kill switch: false refuses every action.
    pub enabled: bool,
    /// One question at a time, so the user is never asked to approve in a hurry.
    pub awaiting_approval: bool,
    pub actions_last_day: usize,
    pub max_per_day: usize,
    pub recipients: usize,
    pub max_recipients: usize,
}

/// There is no way to allow an action without asking the user.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Ruling {
    SwitchedOff,
    AnotherWaits,
    DayIsFull,
    TooManyRecipients,
    Ask { high_risk: bool },
}

/// Why a signed receipt does not earn a capability.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Fault {
    NotApproved,
    Mismatch,
    BadSignature,
}

/// Only a fresh envelope is looked at any further.
#[cfg_attr(verus_keep_ghost, verus_spec(age =>
    ensures
        age is Fresh <==> is_fresh(received_at, now),
))]
pub fn age_of(received_at: u64, now: u64) -> Age {
    if received_at > now.saturating_add(MAX_SKEW_MS) {
        Age::FromTheFuture
    } else if now.saturating_sub(received_at) > MAX_AGE_MS {
        Age::Stale
    } else {
        Age::Fresh
    }
}

/// Whether the nonce of an accepted envelope need not be remembered any longer. Until
/// then the nonce refuses a second use, and from then on the envelope is stale, so the
/// same request is never accepted twice while the clock does not go back.
#[cfg_attr(verus_keep_ghost, verus_spec(forget =>
    ensures
        forget ==> forall|later: u64| later >= now ==> !is_fresh(received_at, later),
))]
pub fn may_forget(received_at: u64, now: u64) -> bool {
    now.saturating_sub(received_at) > MAX_AGE_MS
}

#[cfg_attr(verus_keep_ghost, verus_spec(ruling =>
    ensures
        ruling is Ask <==> may_ask(facts),
        !facts.enabled ==> ruling is SwitchedOff,
        ruling matches Ruling::Ask { high_risk } ==> high_risk == (facts.recipients > 1),
))]
pub fn rule_on(facts: Facts) -> Ruling {
    if !facts.enabled {
        Ruling::SwitchedOff
    } else if facts.awaiting_approval {
        Ruling::AnotherWaits
    } else if facts.actions_last_day >= facts.max_per_day {
        Ruling::DayIsFull
    } else if facts.recipients > facts.max_recipients {
        Ruling::TooManyRecipients
    } else {
        Ruling::Ask {
            high_risk: facts.recipients > 1,
        }
    }
}

/// A capability needs the user's approval, exactly the receipt that was approved, and a
/// valid signature on it.
#[cfg_attr(verus_keep_ghost, verus_spec(fault =>
    ensures
        fault is None <==> approved && exact && signed,
))]
pub fn receipt_fault(approved: bool, exact: bool, signed: bool) -> Option<Fault> {
    if !approved {
        Some(Fault::NotApproved)
    } else if !exact {
        Some(Fault::Mismatch)
    } else if !signed {
        Some(Fault::BadSignature)
    } else {
        None
    }
}

/// When something allowed for `allowed_ms` from `now` ends.
#[cfg_attr(verus_keep_ghost, verus_spec(end =>
    ensures
        end == end_of(now, allowed_ms),
))]
pub fn ends_at(now: u64, allowed_ms: u64) -> u64 {
    now.saturating_add(allowed_ms)
}

#[cfg_attr(verus_keep_ghost, verus_spec(over =>
    ensures
        over <==> now > end,
))]
pub fn is_over(now: u64, end: u64) -> bool {
    now > end
}

/// Whether an action from `at` still counts towards the daily limit. One from the
/// future, after the clock was set back, does.
#[cfg_attr(verus_keep_ghost, verus_spec(counts =>
    ensures
        counts <==> now < at + DAY_MS,
))]
pub fn counts_today(now: u64, at: u64) -> bool {
    now.saturating_sub(at) < DAY_MS
}

#[cfg(verus_keep_ghost)]
verus! {

/// At most [`MAX_AGE_MS`] old, and at most [`MAX_SKEW_MS`] ahead of the clock.
pub open spec fn is_fresh(received_at: u64, now: u64) -> bool {
    now <= received_at + MAX_AGE_MS && received_at <= now + MAX_SKEW_MS
}

/// The only case in which the user is asked. Every other action is refused.
pub open spec fn may_ask(facts: Facts) -> bool {
    &&& facts.enabled
    &&& !facts.awaiting_approval
    &&& facts.actions_last_day < facts.max_per_day
    &&& facts.recipients <= facts.max_recipients
}

pub open spec fn end_of(now: u64, allowed_ms: u64) -> int {
    if now + allowed_ms <= u64::MAX { now + allowed_ms } else { u64::MAX as int }
}

/// An approval or capability is over once its time has passed, never earlier and never
/// later, however large the numbers are.
proof fn ends_exactly_when_its_time_has_passed(start: u64, allowed_ms: u64, later: u64)
    ensures
        later > end_of(start, allowed_ms) <==> later > start + allowed_ms,
{
}

/// Turning PR3 off or lowering a limit never lets an action through that was refused.
proof fn stricter_limits_never_allow_more(facts: Facts, stricter: Facts)
    requires
        stricter.enabled ==> facts.enabled,
        stricter.max_per_day <= facts.max_per_day,
        stricter.max_recipients <= facts.max_recipients,
        stricter.awaiting_approval == facts.awaiting_approval,
        stricter.actions_last_day == facts.actions_last_day,
        stricter.recipients == facts.recipients,
    ensures
        may_ask(stricter) ==> may_ask(facts),
{
}

} // verus!
