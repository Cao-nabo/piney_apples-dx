//! Rewards: experience per kill (`ccExpDistributor`, gcmn 0x00571290),
//! the infection a Data Drain adds (`ccSaveData::AddLvErosion`, main
//! 0x001787a0), the item a Data Drain gives (`ccMenuCtrl::DataDrainMenu`,
//! gcmn 0x00533100) and the item a box, trap or idol holds
//! (`ccMenuCtrl::AreaItem`, gcmn 0x00544c00).

use piney_data::field::ee;
use piney_data::save::SaveData;

use crate::chara::cdiv;
use crate::param::{SpcParam, cond};
use crate::rand::Rng;
use crate::rules::damage::fptosi;
use crate::scene::Scene;
use crate::tables::Tables;

/// `saveData.erosion` (+0x676e), Kite's infection, 0-100.
pub const SAVE_EROSION: usize = 0x676e;
/// `saveData.partyMemberFlag` (+0x2220) and `partyMemberExp` (+0x222c):
/// a bit per character; members out of the party with both set share the
/// experience at 60%.
pub const SAVE_PARTY_MEMBER_FLAG: usize = 0x2220;
pub const SAVE_PARTY_MEMBER_EXP: usize = 0x222c;

/// `ccPartyManager` (gcmn 0x00730310): the party's characters (up to
/// three), their ids, and how many there are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Party {
    /// Scene indices of the members (`ccChar *member[3]`).
    pub members: [Option<usize>; 3],
    /// Their character ids, -1 for an empty slot.
    pub ids: [i32; 3],
    pub num: i32,
}

impl Default for Party {
    fn default() -> Self {
        Party { members: [None; 3], ids: [-1; 3], num: 0 }
    }
}

impl Party {
    /// `checkPartyMenberNum(id)` (gcmn 0x0059d100): the slot of a
    /// character id, or -1.
    pub fn slot_of(&self, id: i32) -> i32 {
        (0..3).find(|&n| self.ids[n] == (id & 0xffff)).map_or(-1, |n| n as i32)
    }

    /// `checkPartyAnnihilation()` (gcmn 0x0059d080): every member down
    /// (`dead` set and not 5).
    pub fn annihilated(&self, scene: &Scene) -> bool {
        let down = self
            .members
            .iter()
            .flatten()
            .filter(|&&i| {
                let d = scene.chars[i].cond[cond::DEAD];
                d != 0 && d != 5
            })
            .count() as i32;
        down == self.num
    }
}

/// The port's two XP adjustments for one kill, bundled into one argument
/// (not in the original game): [`Self::chain_bonus_pct`] (0 for none; see
/// [`ChainKill`]) and [`Self::room_scale_pct`] (100 for none; see
/// [`ClearedRooms`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Adjustments {
    pub chain_bonus_pct: i32,
    pub room_scale_pct: i32,
}

impl Default for Adjustments {
    fn default() -> Adjustments {
        Adjustments { chain_bonus_pct: 0, room_scale_pct: 100 }
    }
}

/// Experience one kill gives a member: `expCalcTbl[clamp(enemy level -
/// member level, -10, 10) + 10]`, raised by `adj.chain_bonus_pct` percent,
/// then scaled to `adj.room_scale_pct` percent, then 60% for a member out
/// of the party.
pub fn exp_for_kill(t: &Tables, enemy_level: i16, level: i16, in_party: bool, adj: Adjustments) -> i32 {
    let d = (i32::from(enemy_level) - i32::from(level)).clamp(-10, 10);
    let e = i32::from(t.exp_calc[(d + 10) as usize]);
    let e = e + cdiv(e * adj.chain_bonus_pct, 100);
    let e = cdiv(e * adj.room_scale_pct, 100);
    if in_party { e } else { cdiv(e * 60, 100) }
}

/// Rooms already fully cleared once this visit (port addition, not in the
/// original game, tracked per [`crate::combat::Combat`] so it resets with
/// a new visit): a kill in a room already marked here gets
/// [`ClearedRooms::REPEAT_PCT`] percent XP instead of the usual 100%, so
/// leaving a room and coming back to a respawned wave within the same
/// visit is no longer as efficient as fresh content. A room is marked the
/// moment its last enemy dies (checked by the caller, e.g. via
/// `piney_world::world::room_clear`), so the kill that finishes a room's
/// first clear is never itself reduced.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ClearedRooms {
    rooms: std::collections::HashSet<(i32, i32)>,
}

impl ClearedRooms {
    /// The percent of normal XP a kill gets in a room already marked
    /// cleared: half — still worth finishing a respawned wave, not worth
    /// grinding on purpose.
    pub const REPEAT_PCT: i32 = 50;

    /// Was (floor, block) marked cleared before now?
    pub fn was_cleared(&self, floor: i32, block: i32) -> bool {
        self.rooms.contains(&(floor, block))
    }

    /// The scale to give a kill in (floor, block) right now: 100 if it is
    /// not yet marked cleared, [`Self::REPEAT_PCT`] if it is.
    pub fn scale_pct(&self, floor: i32, block: i32) -> i32 {
        if self.was_cleared(floor, block) { Self::REPEAT_PCT } else { 100 }
    }

    /// Mark (floor, block) cleared, once the caller confirms its last
    /// enemy is dead.
    pub fn mark_cleared(&mut self, floor: i32, block: i32) {
        self.rooms.insert((floor, block));
    }
}

/// Back-to-back kills within [`ChainKill::WINDOW_TICKS`] of each other
/// escalate XP (port addition, not in the original game): the 2nd kill of
/// a chain +10%, the 3rd +20%, the 4th and on +30%. Tracked per area
/// (reset when [`crate::combat::Combat`] is rebuilt on an area change).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ChainKill {
    /// `ccSys.count` (session frame count) of the last kill that extended
    /// the chain, if any.
    pub last_tick: Option<u32>,
    /// How many kills have chained so far; 1 is the first kill of a chain.
    pub len: u32,
}

impl ChainKill {
    /// Kills this many ticks apart or closer chain together: 900 (about 15
    /// seconds at the game's 60 ticks a second) — enough to walk to the
    /// next enemy at Kite's own pace without the chain resetting; the
    /// original 480 (8s) was found too tight in actual play.
    pub const WINDOW_TICKS: u32 = 900;

    /// The escalating bonus for a chain of this length: 0% at 1, +10% at
    /// 2, +20% at 3, +30% at 4 and on.
    pub fn bonus_pct(len: u32) -> i32 {
        match len {
            0 | 1 => 0,
            2 => 10,
            3 => 20,
            _ => 30,
        }
    }

    /// Call once a kill (not once a member's share of it): advances the
    /// chain if `tick` is within the window of the last kill, else starts
    /// a new chain at 1. Returns the bonus percent for this kill.
    pub fn register_kill(&mut self, tick: u32) -> i32 {
        let continues = self.last_tick.is_some_and(|t| tick.wrapping_sub(t) <= Self::WINDOW_TICKS);
        self.len = if continues { self.len + 1 } else { 1 };
        self.last_tick = Some(tick);
        Self::bonus_pct(self.len)
    }
}

/// One member's share of a kill.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ExpGain {
    pub id: i32,
    pub exp: i32,
    /// In the party: the game shows the amount over the member
    /// (`ccEntryFlyFontNewExp(19, exp, pos, ch)`).
    pub in_party: bool,
}

/// `ccExpDistributor(level)` (gcmn 0x00571290), once per kill: the
/// infection falls by `count % 3 + 2` (1 less in Japan's Vol. 1, gcmn
/// 0x0051f450; not below 0), then each of the 18
/// characters (21 from Mutation on) gains [`exp_for_kill`]: a party member (from its `ccChar`'s
/// record) unless dead or level 99, one out of the party (from the save)
/// only when flagged in both `partyMemberFlag` and `partyMemberExp`. The
/// enemy table's own `exp` is never read; levels are checked later
/// (`ccSpcCheckLevelUp`). `count` is `ccSystem.count`. `adj`'s two port
/// adjustments are applied before the party is distributed, so a benched
/// member's 60% share is 60% of the already-adjusted amount.
pub fn exp_distributor(
    t: &Tables,
    scene: &mut Scene,
    party: &Party,
    save: &mut SaveData,
    level: i16,
    count: u32,
    adj: Adjustments,
) -> Vec<ExpGain> {
    let least = if t.volume.first() { 1 } else { 2 };
    let e = save.i16(SAVE_EROSION).wrapping_sub((count % 3 + least) as i16);
    save.set_i16(SAVE_EROSION, if e < 0 { 0 } else { e });
    let mut out = Vec::new();
    for i in 0..t.chars.len() as i32 {
        let n = party.slot_of(i);
        if n != -1 {
            let Some(ci) = party.members[n as usize] else { continue };
            let ch = &mut scene.chars[ci];
            if ch.dead() {
                continue;
            }
            let Some(p) = ch.spc_mut() else { continue };
            if p.base.level >= 99 {
                continue;
            }
            let g = exp_for_kill(t, level, p.base.level, true, adj);
            p.base.exp = p.base.exp.wrapping_add(g as i16);
            out.push(ExpGain { id: i, exp: g, in_party: true });
        } else {
            let bit = 1u32 << i;
            if save.i32(SAVE_PARTY_MEMBER_FLAG) as u32 & bit == 0 || save.i32(SAVE_PARTY_MEMBER_EXP) as u32 & bit == 0 {
                continue;
            }
            let mut p = SpcParam::from_save(save, i as usize);
            if p.base.level >= 99 {
                continue;
            }
            let g = exp_for_kill(t, level, p.base.level, false, adj);
            p.base.exp = p.base.exp.wrapping_add(g as i16);
            let at = piney_data::save::by_id::spc_param(i as usize) + 0x10;
            save.set_i16(at, p.base.exp);
            out.push(ExpGain { id: i, exp: g, in_party: false });
        }
    }
    out
}

/// `ccSaveData::AddLvErosion(n, factor)` (main 0x001787a0): the infection
/// a Data Drain adds, `erosionTbl[clamp(n, -5, 10) + 5] * factor`
/// (`fptosi` of the EE product), capped at 100; `n` is the target's level
/// less Kite's. Returns the new infection.
pub fn add_lv_erosion(t: &Tables, erosion: i16, n: i32, factor: u32) -> i16 {
    let n = n.clamp(-5, 10);
    let add = fptosi(ee::mul(factor, ee::from_int(t.erosion[(n + 5) as usize]))) as i16;
    let e = erosion.wrapping_add(add);
    if e >= 101 { 100 } else { e }
}

/// The Data Drain skills' infection factor (`DataDrainMenu`): Data Drain
/// (2) 1.0, Drain Arc (3) and 2128 Drain (4) 1.5, Drain Heart (5) 3.0.
pub fn drain_factor(sid: i32) -> Option<u32> {
    match sid {
        2 => Some(0x3f80_0000),
        3 | 4 => Some(0x3fc0_0000),
        5 => Some(0x4040_0000),
        _ => None,
    }
}

/// The item a Data Drain gives (`DataDrainMenu`, read from the code): a
/// boss always gives `item[0]`; for an enemy the roll is `rand() % 100 +
/// 60` for 2128 Drain and Drain Heart (sid 4 up), else `rand() % 100 +
/// erosion / 2` (the infection already raised by this drain): 96 and up
/// `item[2]`, 50 and up `item[1]`, else `item[0]`. Returns the item code
/// and the roll.
pub fn drain_drop(item: &[i32; 3], erosion: i16, sid: i32, boss: bool, rng: &mut dyn Rng) -> (i32, Option<i32>) {
    if boss {
        return (item[0], None);
    }
    let roll = if sid >= 4 { rng.rand() % 100 + 60 } else { rng.rand() % 100 + i32::from(erosion) / 2 };
    let k = if roll >= 96 {
        2
    } else if roll >= 50 {
        1
    } else {
        0
    };
    (item[k], Some(roll))
}

/// Which list `ccMenuCtrl::AreaItem` picks from, by its `kind` argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AreaList {
    /// 0: an item box (`ItemBoxList[server * 6 + field attribute]`).
    Box,
    /// 1: a danger box (`DangerItemBoxList`).
    DangerBox,
    /// 2: `SukaItemBoxList[server]`.
    SukaBox,
    /// 3 and anything else: a trap's (`areaItemList`).
    Area,
    /// 4: an idol (`idolItemList`).
    Idol,
    /// 5: `idolSubItemList[server]`.
    IdolSub,
}

impl AreaList {
    pub fn from_kind(kind: i32) -> AreaList {
        match kind {
            0 => AreaList::Box,
            1 => AreaList::DangerBox,
            2 => AreaList::SukaBox,
            4 => AreaList::Idol,
            5 => AreaList::IdolSub,
            _ => AreaList::Area,
        }
    }
}

/// Where the area's item level comes from (`AreaItem`'s inputs besides
/// the RNG): `ccGame.server`, `WORLD_MAN::GetFieldAttrb()`, `ccGame.floor`
/// and either the event area's level (`GetEventAreaInfo()->+0x1c`, when
/// `ccGame.field` is set) or the field's (`(level - 1) * 25 + 10 +
/// offset`, the world manager's field info +0x20 and +0x28).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AreaInfo {
    pub server: i32,
    pub field_attr: i32,
    pub floor: i32,
    /// The base index: the event area's level, or `(level - 1) * 25 + 10
    /// + offset`.
    pub base: i32,
}

/// `ccMenuCtrl::AreaItem(item, kind)` (gcmn 0x00544c00): a fixed item
/// (`item >= 0`) as it is; otherwise the list's entry at `base + floor +
/// 1 + rand() % 5`, at most 129 ([`area_entry`]).
pub fn area_item(t: &Tables, item: i32, kind: i32, area: &AreaInfo, rng: &mut dyn Rng) -> i32 {
    if item >= 0 {
        return item;
    }
    let (list, row, n) = area_entry(kind, area, rng.rand() % 5);
    list_entry(&t.area_items[list as usize], row, n)
}

/// What `AreaItem` reads for a `roll` of `rand() % 5`: the list, its row
/// (`server * 6 + field attribute`, or `server` for the set-off trap box
/// and the statue's second and third), and the entry `base + floor + 1 +
/// roll`, held at 129.
pub fn area_entry(kind: i32, area: &AreaInfo, roll: i32) -> (AreaList, i32, i32) {
    let list = AreaList::from_kind(kind);
    let row = match list {
        AreaList::SukaBox | AreaList::IdolSub => area.server,
        _ => area.server * 6 + area.field_attr,
    };
    (list, row, (area.base + area.floor + 1 + roll).min(129))
}

/// The same on Japan's Vol. 1, whose menus draw for themselves: the row and
/// the entry of `areaItemList` (seven rows a server, the last the story
/// areas') for whatever is opened, or of `idolItemList` for an `idol`. A
/// `story` area's item level names the entry itself; elsewhere `roll` picks
/// one of five. Past a row's 130 come two empty words and the next row.
pub fn first_area_entry(idol: bool, story: bool, area: &AreaInfo, roll: i32) -> (i32, i32) {
    const STRIDE: i32 = 132;
    let a_server = if idol { 6 } else { 7 };
    let row = if story && !idol { 6 } else { area.field_attr.clamp(0, 5) };
    let n = if story { area.base } else { area.base + area.floor + 1 + roll }.max(0);
    (area.server.clamp(0, 4) * a_server + row + n / STRIDE, n % STRIDE)
}

/// Entry `n` of row `row` of an area list, 0 outside it.
pub fn list_entry<R: AsRef<[i32]>>(rows: &[R], row: i32, n: i32) -> i32 {
    let at = |i: i32| usize::try_from(i).ok();
    at(row).and_then(|r| rows.get(r)).and_then(|l| at(n).and_then(|n| l.as_ref().get(n))).copied().unwrap_or(0)
}

/// `ccSpcCheckLevelUp()` (gcmn 0x005a1630): outside the Root Town
/// (`area` non-zero), each member 1-17 (1-20 from Mutation on) away from
/// the party but sharing
/// experience (both flags set) levels up in the save from its stored exp:
/// 1000 a level, the character's `LevelUpParamTbl` row each time (stats
/// clamped 0..999, maxHP and maxSP not clamped), level 99 at most with
/// exp 0. The party's own members level up through
/// [`crate::chara::check_level_up`].
pub fn level_up_absent(t: &Tables, save: &mut SaveData, party: &Party, area: i32) {
    if area == 0 {
        return;
    }
    let flags = save.i32(SAVE_PARTY_MEMBER_FLAG) as u32;
    let exp_flags = save.i32(SAVE_PARTY_MEMBER_EXP) as u32;
    for i in 1..t.chars.len() {
        let bit = 1u32 << i;
        if flags & bit == 0 || exp_flags & bit == 0 || party.slot_of(i as i32) != -1 {
            continue;
        }
        let mut p = SpcParam::from_save(save, i);
        let g = usize::try_from(p.base.id).ok().and_then(|k| t.level_up.get(k)).copied().unwrap_or_default();
        let mut gained = false;
        while i32::from(p.base.exp) - 999 > 0 {
            gained = true;
            p.base.exp = p.base.exp.wrapping_sub(1000);
            p.base.level = p.base.level.wrapping_add(1);
            crate::chara::add_elm(&mut p.elm, &g.elm, 999, 0);
            p.max_hp = p.max_hp.wrapping_add(g.max_hp);
            p.max_sp = p.max_sp.wrapping_add(g.max_sp);
            if p.base.level >= 99 {
                p.base.level = 99;
                p.base.exp = 0;
                break;
            }
        }
        if gained {
            crate::chara::level_up(p.base.id, p.base.level);
        }
        p.store(save, i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exp_table_clamps() {
        let t = Tables { exp_calc: std::array::from_fn(|i| i as i16 * 10), ..Tables::default() };
        let none = Adjustments::default();
        assert_eq!(exp_for_kill(&t, 50, 1, true, none), 200);
        assert_eq!(exp_for_kill(&t, 1, 50, true, none), 0);
        assert_eq!(exp_for_kill(&t, 5, 5, true, none), 100);
        assert_eq!(exp_for_kill(&t, 5, 5, false, none), 60);
    }

    #[test]
    fn chain_kill_bonus_escalates_and_resets() {
        let mut c = ChainKill::default();
        assert_eq!(c.register_kill(0), 0); // 1st kill of a chain: no bonus
        assert_eq!(c.register_kill(100), 10); // within the window: 2nd
        assert_eq!(c.register_kill(200), 20); // 3rd
        assert_eq!(c.register_kill(300), 30); // 4th and on: capped
        assert_eq!(c.register_kill(300 + ChainKill::WINDOW_TICKS + 1), 0); // too far apart: resets
    }

    #[test]
    fn exp_for_kill_applies_chain_bonus() {
        let t = Tables { exp_calc: std::array::from_fn(|i| i as i16 * 10), ..Tables::default() };
        // Same-level kill: base 100. +10% chain bonus -> 110 in party, 66 out (60% of 110).
        let bonus = Adjustments { chain_bonus_pct: 10, ..Adjustments::default() };
        assert_eq!(exp_for_kill(&t, 5, 5, true, bonus), 110);
        assert_eq!(exp_for_kill(&t, 5, 5, false, bonus), 66);
    }

    #[test]
    fn exp_for_kill_applies_room_repeat_scale() {
        let t = Tables { exp_calc: std::array::from_fn(|i| i as i16 * 10), ..Tables::default() };
        // Same-level kill: base 100. Already-cleared room (50%) -> 50; combined
        // with a +10% chain bonus (110) scaled to 50% -> 55.
        let repeat = Adjustments { room_scale_pct: ClearedRooms::REPEAT_PCT, ..Adjustments::default() };
        assert_eq!(exp_for_kill(&t, 5, 5, true, repeat), 50);
        let both = Adjustments { chain_bonus_pct: 10, room_scale_pct: ClearedRooms::REPEAT_PCT };
        assert_eq!(exp_for_kill(&t, 5, 5, true, both), 55);
    }

    #[test]
    fn cleared_rooms_tracks_and_scales() {
        let mut c = ClearedRooms::default();
        assert_eq!(c.scale_pct(0, 2), 100); // not cleared yet: full XP
        c.mark_cleared(0, 2);
        assert_eq!(c.scale_pct(0, 2), ClearedRooms::REPEAT_PCT); // a repeat: reduced
        assert_eq!(c.scale_pct(0, 3), 100); // a different room: unaffected
    }

    #[test]
    fn party_slots() {
        let p = Party { members: [Some(0), Some(1), None], ids: [0, 7, -1], num: 2 };
        assert_eq!(p.slot_of(7), 1);
        assert_eq!(p.slot_of(3), -1);
    }
}
