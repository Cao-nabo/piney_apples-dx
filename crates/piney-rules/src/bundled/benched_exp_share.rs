//! "Benched member's XP share" (DX addition, not upstream): a member out of
//! the party who still shares experience gets the game's own 60% of a kill
//! (`piney_battle::rules::exp::exp_for_kill`) unless this is on, raising it
//! up to full parity with the party.

use crate::action::Action;
use crate::book::State;
use crate::hook::{ExperienceGained, Hook, HookKind};
use crate::{Cx, Kind, Manifest, Rule, Setting};

pub const ID: &str = "benched_exp_share";

pub static MANIFEST: Manifest = Manifest {
    id: ID,
    name: "Benched member's XP share",
    about: "Raise how much XP a member sitting out still earns",
    on_by_default: false,
    cheat: false,
    carries: false,
    hooks: &[HookKind::ExperienceGained],
    settings: &[Setting {
        name: "percent",
        label: "Percentage",
        help: "The game's own is 60; 100 is full parity with the party",
        kind: Kind::Number { default: 60, from: 60, to: 100, step: 5 },
    }],
};

pub struct BenchedExpShare;

impl Rule for BenchedExpShare {
    fn manifest(&self) -> &'static Manifest {
        &MANIFEST
    }

    fn hook(&self, cx: &Cx<'_>, hook: &Hook, _state: &mut State) -> Vec<Action> {
        match hook {
            Hook::ExperienceGained(ExperienceGained { in_party: false, full, .. }) if cx.on => {
                vec![Action::Experience(share(*full, cx.number("percent") as i32))]
            }
            _ => Vec::new(),
        }
    }
}

/// `percent` of `full`, to the nearest; what is left of something is 1 at
/// least, same as [`super::experience`]'s.
fn share(full: i32, percent: i32) -> i32 {
    let least = i32::from(full > 0 && percent > 0);
    ((full * percent + 50) / 100).max(least)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hook::EarnedBy;
    use crate::{Book, Config, Volume};

    fn gained(lines: &[&str], in_party: bool, full: i32) -> Vec<Action> {
        let (mut book, mut config) = (Book::default(), Config::default());
        for l in lines {
            config.apply_line(&format!("rule benched_exp_share {l}")).unwrap();
        }
        book.configure(&config);
        let by = EarnedBy::Felled { level: 20 };
        let gain = ExperienceGained { member: 0, in_party, level: 12, experience: 300, gained: full, full, by };
        book.hook(Volume::Inf, &Hook::ExperienceGained(gain), &mut piney_data::save::SaveData::new())
    }

    #[test]
    fn raises_a_benched_members_share() {
        assert_eq!(gained(&["on"], false, 100), [Action::Experience(60)], "the game's own 60, unchanged");
        assert_eq!(gained(&["on", "percent 100"], false, 100), [Action::Experience(100)], "full parity");
        assert_eq!(gained(&["on", "percent 80"], false, 13), [Action::Experience(10)]);
        assert_eq!(gained(&[], false, 100), [], "off: the game's own cut stands, untouched by this rule");
    }

    #[test]
    fn leaves_an_in_party_members_share_alone() {
        assert_eq!(gained(&["on", "percent 100"], true, 100), []);
    }
}
