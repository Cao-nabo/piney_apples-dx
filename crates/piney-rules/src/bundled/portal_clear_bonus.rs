//! "Portal-clear bonus" (DX addition, not upstream): every portal of an
//! area opened before leaving it (the engine's own `AreaCleared`) turns a
//! percentage of the visit's accumulated kill experience into a one-time
//! lump sum, rewarding a full, thorough clear instead of a quick one.

use crate::action::Action;
use crate::book::State;
use crate::hook::{AreaCleared, Hook, HookKind};
use crate::{Cx, Kind, Manifest, Rule, Setting};

pub const ID: &str = "portal_clear_bonus";

pub static MANIFEST: Manifest = Manifest {
    id: ID,
    name: "Portal-clear bonus",
    about: "Open every portal in an area before leaving it for a lump-sum XP bonus",
    // DX default, not upstream's: dx's own now-retired `Key::PortalClearBonus`
    // setting defaulted to 20%, effectively on, so this keeps that behavior
    // for a returning player instead of silently going quiet.
    on_by_default: true,
    cheat: false,
    carries: false,
    hooks: &[HookKind::AreaCleared],
    settings: &[Setting {
        name: "percent",
        label: "Percentage",
        help: "20 is a fifth of the visit's kill XP, all at once; 0 none",
        kind: Kind::Number { default: 20, from: 0, to: 100, step: 5 },
    }],
};

pub struct PortalClearBonus;

impl Rule for PortalClearBonus {
    fn manifest(&self) -> &'static Manifest {
        &MANIFEST
    }

    fn hook(&self, cx: &Cx<'_>, hook: &Hook, _state: &mut State) -> Vec<Action> {
        match hook {
            Hook::AreaCleared(AreaCleared { total, .. }) if cx.on => {
                let bonus = (i64::from(*total) * cx.number("percent") + 50) / 100;
                if bonus > 0 { vec![Action::Bonus(bonus as i32)] } else { Vec::new() }
            }
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Book, Config, Volume};

    fn cleared(lines: &[&str], total: i32) -> Vec<Action> {
        let (mut book, mut config) = (Book::default(), Config::default());
        for l in lines {
            config.apply_line(&format!("rule portal_clear_bonus {l}")).unwrap();
        }
        book.configure(&config);
        assert_eq!(book.listening(HookKind::AreaCleared), !lines.contains(&"off"), "on by default (dx)");
        let hook = Hook::AreaCleared(AreaCleared { total });
        book.hook(Volume::Inf, &hook, &mut piney_data::save::SaveData::new())
    }

    #[test]
    fn a_percent_of_the_visits_kills_as_a_lump_sum() {
        assert_eq!(cleared(&[], 250), [Action::Bonus(50)], "on and 20% by default (dx)");
        assert_eq!(cleared(&["percent 0"], 250), [], "0%: no action at all, not a zero bonus");
        assert_eq!(cleared(&["percent 100"], 250), [Action::Bonus(250)]);
        assert_eq!(cleared(&["off"], 250), [], "off: exactly the game's own, unaltered pacing");
    }
}
