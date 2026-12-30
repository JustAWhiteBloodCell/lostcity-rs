//! What can set off a script. The numbers are those in the compiled scripts, where options 1 to 5 follow
//! each other.

pub const DEBUGPROC: i32 = 2;
pub const APNPC1: i32 = 3;
pub const APNPCU: i32 = 8;
pub const APNPCT: i32 = 9;
pub const AI_APNPC1: i32 = 17;
pub const AI_OPNPC1: i32 = 24;
pub const APOBJ1: i32 = 31;
pub const APOBJU: i32 = 36;
pub const APOBJT: i32 = 37;
pub const AI_APOBJ1: i32 = 45;
pub const AI_OPOBJ1: i32 = 52;
pub const APLOC1: i32 = 59;
pub const APLOCU: i32 = 64;
pub const APLOCT: i32 = 65;
pub const AI_APLOC1: i32 = 73;
pub const AI_OPLOC1: i32 = 80;
pub const APPLAYER1: i32 = 87;
pub const APPLAYER3: i32 = 89;
pub const APPLAYERU: i32 = 92;
pub const APPLAYERT: i32 = 93;
pub const OPPLAYER3: i32 = 96;
pub const AI_APPLAYER1: i32 = 101;
pub const AI_OPPLAYER1: i32 = 108;
pub const AI_QUEUE1: i32 = 117;
pub const AI_TIMER: i32 = 139;
pub const OPHELD1: i32 = 140;
pub const OPHELDU: i32 = 145;
pub const OPHELDT: i32 = 146;
pub const IF_BUTTON: i32 = 147;
pub const IF_CLOSE: i32 = 148;
pub const INV_BUTTON1: i32 = 149;
pub const INV_BUTTON5: i32 = 153;
pub const INV_BUTTOND: i32 = 154;
pub const LOGIN: i32 = 157;
pub const LOGOUT: i32 = 158;
pub const TUTORIAL: i32 = 159;
pub const ADVANCESTAT: i32 = 160;
pub const CHANGESTAT: i32 = 165;
pub const AI_SPAWN: i32 = 166;
pub const AI_DESPAWN: i32 = 167;
/// From an approach ("ap") to the operation ("op") that it leads to.
pub const TO_OP: i32 = 7;

/// What scripts call it, for the options of things.
pub fn name(trigger: i32) -> String {
    let (first, word) = match trigger {
        10..=16 => (10, "opnpc"),
        38..=44 => (38, "opobj"),
        66..=72 => (66, "oploc"),
        94..=100 => (94, "opplayer"),
        140..=146 => (140, "opheld"),
        149..=153 => (149, "inv_button"),
        _ => return trigger.to_string(),
    };
    match trigger - first {
        5 => format!("{word}u"),
        6 => format!("{word}t"),
        n => format!("{word}{}", n + 1),
    }
}
