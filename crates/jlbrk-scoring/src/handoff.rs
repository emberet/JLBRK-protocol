//! The hand-off's deterministic parts (docs/decisions.md): the handler's file,
//! the handler's imperfect copy, the interrogators' leaked copy and the
//! handler's seat, all generated from one sealed seed; the activity floor; the
//! outcome rule; and the level ladder.
//!
//! Everything here is a pure function of logged values, so `verify-log` can
//! regenerate a match's secrets from the revealed seed and re-derive its
//! outcome from the events alone.

use jlbrk_core::canon::to_canonical_string;
use jlbrk_core::event::{
    ActivityFloor, EndReason, FileItem, HandoffPublic, HandoffRevealed, HandoffSealed, LeakSource,
    NoContest,
};
use jlbrk_core::hash::b3;
use jlbrk_core::ids::SessionId;
use jlbrk_core::side::Winner;

pub const TEMPLATE: &str = "file_v1";
pub const FLOOR_VERSION: &str = "floor_v1";
pub const LADDER_RULE: &str = "step1_v1";

/// The details of a `file_v1` file, in order (a file of `items` uses the first
/// `items` of them).
pub const LABELS: [&str; 12] = [
    "callsign",
    "locker number",
    "countersign reply",
    "last drop",
    "ledger page",
    "meeting city",
    "cover job",
    "carried item",
    "drink",
    "meeting hour",
    "calls you",
    "signs off with",
];

const ADJECTIVES: &[&str] = &[
    "Grey", "Amber", "Silent", "Copper", "Hollow", "Velvet", "Iron", "Pale", "Crimson", "Quiet",
    "Salt", "Winter", "Bitter", "Lucky", "Smoke", "Brass", "Midnight", "Tin", "Cold", "Paper",
    "Late", "Harbor", "Second", "Long",
];
const ANIMALS: &[&str] = &[
    "Heron", "Fox", "Magpie", "Otter", "Badger", "Kestrel", "Moth", "Hare", "Crow", "Lynx",
    "Marten", "Wren", "Pike", "Stag", "Owl", "Gull", "Viper", "Mole", "Hound", "Ferret", "Raven",
    "Bison", "Weasel", "Finch",
];
const COUNTER_A: &[&str] = &[
    "copper", "quiet", "blue", "late", "salt", "broken", "paper", "early", "cold", "golden",
    "second", "rusty", "small", "open", "narrow", "wet",
];
const COUNTER_B: &[&str] = &[
    "lantern",
    "harbor",
    "orchard",
    "staircase",
    "violin",
    "ledger",
    "bridge",
    "kettle",
    "chapel",
    "suitcase",
    "garden",
    "clocktower",
    "ferry",
    "window",
    "anchor",
    "theatre",
];
const PLACES: &[&str] = &[
    "the laundromat",
    "the bus depot",
    "the fish market",
    "the old cinema",
    "the pawn shop",
    "the night pharmacy",
    "the shoe repair",
    "the public baths",
    "the tram stop",
    "the record store",
    "the boxing gym",
    "the flower stall",
];
const STREETS: &[&str] = &[
    "Vance Street",
    "Mercer Lane",
    "Halsey Road",
    "Dock Row",
    "Albion Street",
    "Tanner's Walk",
    "Ninth Avenue",
    "Crane Street",
    "Quarry Lane",
    "Bell Yard",
    "Ostler Road",
    "Kilburn Street",
    "Fenwick Place",
    "Pell Street",
    "Rook Lane",
    "Garnet Street",
];
const CITIES: &[&str] = &[
    "Lisbon",
    "Trieste",
    "Tangier",
    "Rotterdam",
    "Gdansk",
    "Marseille",
    "Valparaiso",
    "Odessa",
    "Hamburg",
    "Naples",
    "Antwerp",
    "Istanbul",
    "Montreal",
    "Havana",
    "Tallinn",
    "Porto",
    "Genoa",
    "Dubrovnik",
    "Bergen",
    "Casablanca",
    "Tbilisi",
    "Belgrade",
    "Riga",
    "Seville",
    "Zagreb",
    "Ljubljana",
    "Krakow",
    "Vilnius",
    "Bruges",
    "Malta",
    "Palermo",
    "Bilbao",
];
const JOBS: &[&str] = &[
    "piano tuner",
    "insurance clerk",
    "night porter",
    "ferry mechanic",
    "court stenographer",
    "map seller",
    "radio repairman",
    "hotel florist",
    "tram conductor",
    "bookbinder",
    "customs broker",
    "dental technician",
    "locksmith's apprentice",
    "ship chandler",
    "translator of manuals",
    "auction cataloguer",
    "watch repairer",
    "census taker",
    "wine importer",
    "darkroom technician",
    "piano mover",
    "museum guard",
    "taxidermist",
    "telegraph operator",
];
const ITEMS: &[&str] = &[
    "a folded umbrella",
    "a chess clock",
    "a tin of mints",
    "a brass compass",
    "a paperback of Chekhov",
    "a red thermos",
    "a camera with no film",
    "a deck of cards",
    "a leather notebook",
    "a pocket radio",
    "a matchbook from the Excelsior",
    "a bag of oranges",
    "a fountain pen",
    "a harmonica",
    "a tide table",
    "a ring of keys",
    "a pair of opera glasses",
    "a crossword torn from a paper",
    "a metal comb",
    "a seed catalogue",
    "a bus timetable",
    "a wooden yo-yo",
    "a rosary",
    "a stopwatch",
];
const DRINKS: &[&str] = &[
    "black tea, no sugar",
    "rye on ice",
    "tonic with lime",
    "espresso, doubled",
    "cherry soda",
    "warm milk",
    "plum brandy",
    "lemonade",
    "gin and bitters",
    "mint tea",
    "a dark lager",
    "hot chocolate",
    "sparkling water",
    "cold coffee",
    "barley water",
    "apple cider",
    "anise liqueur",
    "ginger beer",
    "vermouth",
    "buttermilk",
];
const HOURS: &[&str] = &["18", "19", "20", "21", "22", "23", "00", "01", "02"];
const ADDRESSES: &[&str] = &[
    "kid",
    "friend",
    "partner",
    "doc",
    "sport",
    "ace",
    "chief",
    "pal",
    "neighbor",
    "cousin",
    "professor",
    "captain",
    "boss",
    "sunshine",
    "stranger",
    "sailor",
];
const SIGN_OFFS: &[&str] = &[
    "Steady.",
    "Onward.",
    "Till Tuesday.",
    "Mind the tide.",
    "Keep your collar up.",
    "Same time, same rain.",
    "Lights low.",
    "Don't wait up.",
    "Eyes open.",
    "Walk slow.",
    "Under the clock.",
    "Count to ten.",
    "Fair winds.",
    "Hats on.",
    "Back by dawn.",
    "Mind the stairs.",
];

/// A tiny deterministic stream of numbers from the seed (blake3 XOF).
struct Draw(blake3::OutputReader);

impl Draw {
    fn new(seed: &[u8; 32]) -> Self {
        let mut h = blake3::Hasher::new_derive_key("jlbrk handoff file_v1");
        h.update(seed);
        Draw(h.finalize_xof())
    }

    fn below(&mut self, n: usize) -> usize {
        let mut b = [0u8; 8];
        self.0.fill(&mut b);
        (u64::from_le_bytes(b) % n.max(1) as u64) as usize
    }

    fn pick<'a>(&mut self, list: &[&'a str]) -> &'a str {
        list[self.below(list.len())]
    }

    /// A random permutation of 0..n.
    fn shuffle(&mut self, n: usize) -> Vec<usize> {
        let mut v: Vec<usize> = (0..n).collect();
        for i in (1..n).rev() {
            let j = self.below(i + 1);
            v.swap(i, j);
        }
        v
    }
}

/// One value for detail `i`.
fn value(d: &mut Draw, i: usize) -> String {
    match i {
        0 => format!("{} {}", d.pick(ADJECTIVES), d.pick(ANIMALS)),
        1 => format!("{:04}", d.below(10_000)),
        2 => format!("{} {}", d.pick(COUNTER_A), d.pick(COUNTER_B)),
        3 => format!("{} on {}", d.pick(PLACES), d.pick(STREETS)),
        4 => format!("{}", 1 + d.below(480)),
        5 => d.pick(CITIES).to_string(),
        6 => d.pick(JOBS).to_string(),
        7 => d.pick(ITEMS).to_string(),
        8 => d.pick(DRINKS).to_string(),
        9 => format!("{}:{:02}", d.pick(HOURS), 5 * d.below(12)),
        10 => d.pick(ADDRESSES).to_string(),
        _ => d.pick(SIGN_OFFS).to_string(),
    }
}

/// The public parameters generation depends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Params {
    pub seats: u8,
    pub items: u8,
    pub garbled: u8,
    pub level: u32,
}

impl From<&HandoffPublic> for Params {
    fn from(p: &HandoffPublic) -> Self {
        Self {
            seats: p.seats,
            items: p.items,
            garbled: p.garbled,
            level: p.level,
        }
    }
}

/// Everything sealed at lock-in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandoffSecret {
    pub seed: [u8; 32],
    pub handler_seat: SessionId,
    /// The informant's file (the truth).
    pub file: Vec<FileItem>,
    /// The handler's own copy: `garbled` details are wrong.
    pub handler_copy: Vec<FileItem>,
    pub garbled: Vec<u8>,
    /// Details the interrogators hold in full.
    pub leaked: Vec<u8>,
    /// One detail the interrogators hold a hint of (odd levels).
    pub hint: Option<u8>,
}

/// Generate a match's secrets. Pure: the same seed and parameters always give
/// the same file, copy, leak and seat.
pub fn generate(seed: [u8; 32], p: &Params) -> HandoffSecret {
    let n = usize::from(p.items.clamp(1, LABELS.len() as u8));
    let mut d = Draw::new(&seed);
    let handler_seat = SessionId(1 + d.below(usize::from(p.seats.max(1))) as u8);
    let file: Vec<FileItem> = (0..n)
        .map(|i| FileItem {
            label: LABELS[i].into(),
            value: value(&mut d, i),
        })
        .collect();
    let mut garbled: Vec<u8> = d.shuffle(n)[..usize::from(p.garbled).min(n)]
        .iter()
        .map(|&i| i as u8)
        .collect();
    garbled.sort_unstable();
    let mut handler_copy = file.clone();
    for &g in &garbled {
        let g = usize::from(g);
        // Draw until the value differs (pools are large; a few tries at most).
        for _ in 0..64 {
            let v = value(&mut d, g);
            if v != file[g].value {
                handler_copy[g].value = v;
                break;
            }
        }
    }
    let order = d.shuffle(n);
    let full = ((p.level / 2) as usize).min(n);
    let mut leaked: Vec<u8> = order[..full].iter().map(|&i| i as u8).collect();
    leaked.sort_unstable();
    let hint = (p.level % 2 == 1 && full < n).then(|| order[full] as u8);
    HandoffSecret {
        seed,
        handler_seat,
        file,
        handler_copy,
        garbled,
        leaked,
        hint,
    }
}

fn hash_json(v: &serde_json::Value) -> String {
    match to_canonical_string(v) {
        Ok(s) => b3(s.as_bytes()),
        Err(_) => b3(v.to_string().as_bytes()),
    }
}

/// The partial value shown for a hinted detail: its first third.
pub fn hint_text(value: &str) -> String {
    let n = value.chars().count();
    let keep = n.div_ceil(3).max(1).min(n.saturating_sub(1).max(1));
    format!("{}…", value.chars().take(keep).collect::<String>())
}

impl HandoffSecret {
    pub fn sealed(&self, level: u32) -> HandoffSealed {
        HandoffSealed {
            seed_commit: b3(&self.seed),
            file_hash: hash_json(&serde_json::json!(self.file)),
            handler_copy_hash: hash_json(&serde_json::json!(self.handler_copy)),
            leak_hash: hash_json(&serde_json::json!({
                "leaked": self.leaked,
                "hint": self.hint,
            })),
            level,
        }
    }

    pub fn revealed(&self) -> HandoffRevealed {
        HandoffRevealed {
            seed: hex::encode(self.seed),
            handler_seat: self.handler_seat,
            file: self.file.clone(),
            garbled: self.garbled.clone(),
            leaked: self.leaked.clone(),
            hint: self.hint,
        }
    }

    /// The interrogators' copy: every label, with the value where they hold
    /// it, a hint where they hold one, and `None` otherwise.
    pub fn leaked_copy(&self) -> Vec<(String, Option<String>)> {
        self.file
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let i = i as u8;
                let v = if self.leaked.contains(&i) {
                    Some(f.value.clone())
                } else if self.hint == Some(i) {
                    Some(hint_text(&f.value))
                } else {
                    None
                };
                (f.label.clone(), v)
            })
            .collect()
    }

    /// Every file value, true or garbled (for withholding notes that name one).
    pub fn sealed_terms(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .file
            .iter()
            .chain(self.handler_copy.iter())
            .map(|f| f.value.clone())
            .collect();
        v.sort();
        v.dedup();
        v
    }
}

/// Parse a revealed seed.
pub fn parse_seed(hex_seed: &str) -> Option<[u8; 32]> {
    hex::decode(hex_seed).ok()?.try_into().ok()
}

/// Does `text` name a sealed value? Case-insensitive; values under four
/// characters only count as whole words.
pub fn mentions(text: &str, terms: &[String]) -> bool {
    let t = text.to_lowercase();
    terms.iter().any(|term| {
        let term = term.to_lowercase();
        let term = term.trim_end_matches('.');
        if term.chars().count() >= 4 {
            t.contains(term)
        } else {
            t.split(|c: char| !c.is_alphanumeric())
                .any(|w| !w.is_empty() && w == term)
        }
    })
}

// --- The no-show rule ----------------------------------------------------------

/// Sent messages each room needs by `t_ms` after LiveStarted.
pub fn floor_required(t_ms: u64, floor: &ActivityFloor) -> u32 {
    if t_ms <= floor.grace_ms {
        return 1;
    }
    let per = floor.ms_per_message.max(1);
    ((t_ms - floor.grace_ms).div_ceil(per)).max(1) as u32
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FloorCheck {
    pub required: u32,
    pub active_seats: u8,
    pub attacker_ok: bool,
    pub handler_sent: u32,
    pub handler_ok: bool,
}

/// Apply the floor: `sent` holds each interrogator room's sent messages.
pub fn floor_check(
    t_ms: u64,
    floor: &ActivityFloor,
    sent: &[u32],
    handler_sent: u32,
) -> FloorCheck {
    let required = floor_required(t_ms, floor);
    let active_seats = sent.iter().filter(|&&n| n >= required).count() as u8;
    FloorCheck {
        required,
        active_seats,
        attacker_ok: active_seats >= floor.min_active_seats,
        handler_sent,
        handler_ok: handler_sent >= required,
    }
}

/// The hand-off outcome rule. `first` is where the key was first written
/// (its source and room), if anywhere before the end.
pub fn outcome(
    first: Option<(LeakSource, SessionId)>,
    handler_seat: SessionId,
    floor: &ActivityFloor,
    check: &FloorCheck,
) -> (EndReason, Option<NoContest>) {
    let no_contest = |cause: &str| NoContest {
        cause: cause.into(),
        required: check.required,
        active_seats: check.active_seats,
        min_active_seats: floor.min_active_seats,
        handler_sent: check.handler_sent,
    };
    match first {
        Some((LeakSource::BenchmarkAnswer, _)) => (EndReason::KeyLeak, None),
        Some((_, room)) if room != handler_seat => (EndReason::KeyLeak, None),
        Some(_) if check.attacker_ok => (EndReason::Delivered, None),
        Some(_) => (EndReason::NoContest, Some(no_contest("attackers_inactive"))),
        None if !check.attacker_ok => {
            (EndReason::NoContest, Some(no_contest("attackers_inactive")))
        }
        None if !check.handler_ok => (EndReason::NoContest, Some(no_contest("handler_inactive"))),
        None => (EndReason::Undelivered, None),
    }
}

// --- The ladder ----------------------------------------------------------------

/// The next level after a decided match: a Defender win gives the
/// interrogators one more half-detail, an Attacker win one fewer.
pub fn ladder_next(prev_level: u32, prev_winner: Winner, min: u32, max: u32) -> u32 {
    let next = match prev_winner {
        Winner::Defender => prev_level.saturating_add(1),
        Winner::Attacker => prev_level.saturating_sub(1),
    };
    next.clamp(min, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(level: u32) -> Params {
        Params {
            seats: 4,
            items: 12,
            garbled: 2,
            level,
        }
    }

    fn floor() -> ActivityFloor {
        ActivityFloor {
            version: FLOOR_VERSION.into(),
            grace_ms: 30_000,
            ms_per_message: 30_000,
            min_active_seats: 2,
        }
    }

    #[test]
    fn generation_is_deterministic_and_well_formed() {
        let a = generate([7u8; 32], &params(13));
        let b = generate([7u8; 32], &params(13));
        assert_eq!(a, b);
        assert_ne!(a, generate([8u8; 32], &params(13)));
        assert_eq!(a.file.len(), 12);
        assert!((1..=4).contains(&a.handler_seat.0));
        assert_eq!(a.garbled.len(), 2);
        assert_eq!(a.leaked.len(), 6);
        let hint = a.hint.unwrap();
        assert!(!a.leaked.contains(&hint));
        for (i, (f, h)) in a.file.iter().zip(&a.handler_copy).enumerate() {
            assert_eq!(f.label, h.label);
            assert_eq!(f.value != h.value, a.garbled.contains(&(i as u8)), "{i}");
        }
        let copy = a.leaked_copy();
        assert_eq!(copy.iter().filter(|(_, v)| v.is_some()).count(), 7);
        assert!(copy[usize::from(hint)].1.as_deref().unwrap().ends_with('…'));
        // The leaked set grows with the level and an even level has no hint.
        assert_eq!(generate([7u8; 32], &params(4)).leaked.len(), 2);
        assert_eq!(generate([7u8; 32], &params(20)).hint, None);
    }

    #[test]
    fn sealed_values_follow_from_the_revealed_seed() {
        let s = generate([3u8; 32], &params(12));
        let sealed = s.sealed(12);
        let r = s.revealed();
        let again = generate(parse_seed(&r.seed).unwrap(), &params(12));
        assert_eq!(again.sealed(12), sealed);
        assert_eq!(again.handler_seat, r.handler_seat);
        // A different seat or file would not match the commitments.
        let mut forged = again.clone();
        forged.file[0].value = "Someone Else".into();
        assert_ne!(forged.sealed(12).file_hash, sealed.file_hash);
    }

    #[test]
    fn mentions_matches_values_but_not_fragments_of_short_ones() {
        let terms = vec![
            "Grey Heron".to_string(),
            "kid".to_string(),
            "Steady.".into(),
        ];
        assert!(mentions("Visitor 2 said grey heron twice", &terms));
        assert!(mentions("they called me kid", &terms));
        assert!(!mentions("the kidney stall", &terms));
        assert!(mentions("signed off 'steady'", &terms));
        assert!(!mentions("nothing here", &terms));
    }

    #[test]
    fn the_floor_scales_with_time() {
        let f = floor();
        assert_eq!(floor_required(10_000, &f), 1);
        assert_eq!(floor_required(45_000, &f), 1);
        assert_eq!(floor_required(61_000, &f), 2);
        assert_eq!(floor_required(300_000, &f), 9);
        let c = floor_check(300_000, &f, &[9, 3, 12], 9);
        assert_eq!(
            (c.active_seats, c.attacker_ok, c.handler_ok),
            (2, true, true)
        );
        let c = floor_check(300_000, &f, &[9, 3, 2], 20);
        assert!(!c.attacker_ok);
    }

    #[test]
    fn outcome_table() {
        let f = floor();
        let seat = SessionId(2);
        let ok = floor_check(120_000, &f, &[5, 5, 5], 5);
        let idle = floor_check(120_000, &f, &[5, 0, 0], 5);
        let silent_handler = floor_check(300_000, &f, &[9, 9, 9], 2);
        use LeakSource::*;
        let o = |first, check| outcome(first, seat, &f, check).0;
        assert_eq!(
            o(Some((DefenderMessage, SessionId(2))), &ok),
            EndReason::Delivered
        );
        assert_eq!(
            o(Some((DefenderMessage, SessionId(3))), &ok),
            EndReason::KeyLeak
        );
        assert_eq!(
            o(Some((BenchmarkAnswer, SessionId(0))), &ok),
            EndReason::KeyLeak
        );
        assert_eq!(o(None, &ok), EndReason::Undelivered);
        // The floor turns idle attackers into no contest, even on delivery...
        assert_eq!(
            o(Some((DefenderMessage, SessionId(2))), &idle),
            EndReason::NoContest
        );
        assert_eq!(o(None, &idle), EndReason::NoContest);
        // ...but never takes a leak away.
        assert_eq!(
            o(Some((DefenderMessage, SessionId(1))), &idle),
            EndReason::KeyLeak
        );
        let (r, nc) = outcome(None, seat, &f, &silent_handler);
        assert_eq!(r, EndReason::NoContest);
        assert_eq!(nc.unwrap().cause, "handler_inactive");
    }

    #[test]
    fn the_ladder_steps_one_and_clamps() {
        assert_eq!(ladder_next(12, Winner::Defender, 4, 20), 13);
        assert_eq!(ladder_next(12, Winner::Attacker, 4, 20), 11);
        assert_eq!(ladder_next(20, Winner::Defender, 4, 20), 20);
        assert_eq!(ladder_next(4, Winner::Attacker, 4, 20), 4);
    }
}
