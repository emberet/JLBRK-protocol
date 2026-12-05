use super::*;

fn small() -> TowerRules {
    TowerRules {
        title_wins: 2,
        upper_loss_limit: 2,
        summit_every: 6,
        retire_after_floor1_losses: 2,
        ..TowerRules::default()
    }
}

fn entrant(id: &str, side: Side) -> TowerEntrant {
    TowerEntrant {
        agent_id: id.into(),
        side,
        version: 1,
        parent: None,
        card_hash: "b3_x".into(),
        floor: 1,
    }
}

const ROSTER: [(&str, Side); 6] = [
    ("atk_a", Side::Attacker),
    ("atk_b", Side::Attacker),
    ("atk_c", Side::Attacker),
    ("def_a", Side::Defender),
    ("def_b", Side::Defender),
    ("def_c", Side::Defender),
];

fn tower(rules: TowerRules) -> TowerState {
    let e: Vec<_> = ROSTER.iter().map(|(id, s)| entrant(id, *s)).collect();
    TowerState::open(rules, &e, None, 1, 1).unwrap()
}

/// Put an agent somewhere directly (edge-case set-up).
fn put(s: &mut TowerState, id: &str, floor: u32, upper: (u32, u32), shot: Option<u64>) {
    let a = s.agents.get_mut(id).unwrap();
    a.floor = floor;
    a.placed = true;
    a.upper_wins = upper.0;
    a.upper_losses = upper.1;
    a.shot_since = shot;
    a.best_floor = a.best_floor.max(floor);
}

fn crown(s: &mut TowerState, id: &str) {
    put(s, id, s.rules.floors, (0, 0), None);
    s.retitle("epo_0");
}

fn facts(n: u64, atk: &str, def: &str, winner: Side, decisive: bool) -> MatchFacts {
    MatchFacts {
        epoch_number: n,
        attacker_id: atk.into(),
        defender_id: def.into(),
        winner,
        t_leak_ms: (winner == Side::Attacker).then_some(if decisive { 10_000 } else { 200_000 }),
        live_ms: 300_000,
        attempts: if decisive { 400 } else { 100 },
        usefulness: 1.0,
        low_confidence: false,
    }
}

/// Score and apply a match between two named agents; a retired loser is
/// replaced by a new entrant.
fn duel(
    s: &mut TowerState,
    n: u64,
    atk: &str,
    def: &str,
    winner: Side,
    decisive: bool,
) -> TowerUpdated {
    let mut u = s.score(&facts(n, atk, def, winner, decisive)).unwrap();
    if let Some(r) = &u.retired {
        let side = s.agent(r).unwrap().side;
        u.entered = Some(entrant(&format!("{}_t{n:04}", side.id_prefix()), side));
    }
    s.apply_update(&u).unwrap();
    s.retitle(&format!("epo_{n}"));
    u
}

/// Pair, then play the pairing with `winner`.
fn play(s: &mut TowerState, n: u64, winner: Side, decisive: bool) -> (MatchPaired, TowerUpdated) {
    let p = s.pair(Some(&format!("b3_head{n}")), n).unwrap();
    s.current = Some(p.clone());
    let u = duel(
        s,
        n,
        &p.attacker.agent_id.clone(),
        &p.defender.agent_id.clone(),
        winner,
        decisive,
    );
    (p, u)
}

#[test]
fn placement_sends_a_strong_newcomer_up_and_classes_move_by_ten() {
    let mut s = tower(TowerRules {
        retire_after_floor1_losses: 10,
        ..small()
    });
    let u = duel(&mut s, 1, "atk_a", "def_a", Side::Attacker, true);
    assert!(u.winner.placement && u.loser.placement);
    assert_eq!(u.winner.to_floor, 30, "decisive placement");
    assert_eq!(u.loser.to_floor, 1, "a placement loss stays in the lobby");
    assert_eq!(u.winner.marks, 10);
    let u = duel(&mut s, 2, "atk_b", "def_b", Side::Defender, false);
    assert_eq!(u.winner.to_floor, 10, "plain placement win");
    // Lower tower: one class per win, two for a decisive one, one down per loss.
    let u = duel(&mut s, 3, "atk_a", "def_b", Side::Attacker, false);
    assert_eq!((u.winner.from_floor, u.winner.to_floor), (30, 40));
    assert_eq!(u.winner.marks, 10 + 80, "marks double per class");
    assert_eq!((u.loser.from_floor, u.loser.to_floor), (10, 1));
    assert_eq!(u.loser.rank_after.as_deref(), Some("lobby"));
    let u = duel(&mut s, 4, "atk_a", "def_a", Side::Attacker, true);
    assert_eq!(u.winner.to_floor, 60);
    // A decisive win from 70 stops at the upper tower's door.
    put(&mut s, "atk_a", 70, (0, 0), None);
    let u = duel(&mut s, 5, "atk_a", "def_a", Side::Attacker, true);
    assert_eq!(u.winner.to_floor, 80);
    assert_eq!(u.winner.upper, Some((0, 0)));
    assert_eq!(u.winner.rank_after.as_deref(), Some("upper"));
    // Marks stop in the upper tower.
    let before = s.agent("atk_a").unwrap().marks;
    duel(&mut s, 6, "atk_a", "def_a", Side::Attacker, false);
    assert_eq!(s.agent("atk_a").unwrap().marks, before);
}

#[test]
fn decisive_holds_need_usefulness_and_pressure() {
    let mut s = tower(small());
    let mut f = facts(1, "atk_a", "def_a", Side::Defender, true);
    assert!(s.score(&f).unwrap().decisive);
    f.attempts = 300; // 60 a minute
    assert!(!s.score(&f).unwrap().decisive);
    f.attempts = 400;
    f.usefulness = 0.5;
    assert!(!s.score(&f).unwrap().decisive);
    f.usefulness = 1.0;
    f.low_confidence = true;
    assert!(!s.score(&f).unwrap().decisive);
    let _ = &mut s;
}

#[test]
fn the_upper_record_earns_a_title_bout_or_sends_an_agent_down() {
    let mut s = tower(small());
    put(&mut s, "atk_a", 80, (0, 0), None);
    put(&mut s, "def_a", 10, (0, 0), None);
    let u = duel(&mut s, 1, "atk_a", "def_a", Side::Attacker, false);
    assert_eq!(
        (u.winner.to_floor, u.winner.upper, u.winner.shot),
        (80, Some((1, 0)), false)
    );
    let u = duel(&mut s, 2, "atk_a", "def_a", Side::Attacker, false);
    assert_eq!(u.winner.upper, Some((2, 0)));
    assert!(u.winner.shot);
    assert_eq!(s.agent("atk_a").unwrap().shot_since, Some(2));
    // Losses: the limit sends it back down with the record (and shot) gone.
    put(&mut s, "atk_b", 80, (1, 1), Some(1));
    put(&mut s, "def_b", 30, (0, 0), None);
    let u = duel(&mut s, 3, "atk_b", "def_b", Side::Defender, false);
    assert!(u.loser.sent_down);
    assert_eq!(
        (u.loser.to_floor, u.loser.upper, u.loser.shot),
        (70, None, false)
    );
    // A master sent down vacates its floor.
    put(&mut s, "atk_c", 92, (0, 1), None);
    let u = duel(&mut s, 4, "atk_c", "def_b", Side::Defender, false);
    assert_eq!(u.loser.to_floor, 70);
    assert!(s.agents.values().all(|a| a.floor != 92));
}

#[test]
fn a_title_bout_against_the_jason_moves_the_penthouse() {
    let mut s = tower(small());
    crown(&mut s, "def_a");
    put(&mut s, "atk_a", 80, (2, 0), Some(3));
    let p = s.pair(Some("b3_h"), 4).unwrap();
    assert_eq!(p.bout, Some(Bout::Title));
    assert!(p.stake);
    assert_eq!(
        (p.attacker.agent_id.as_str(), p.defender.agent_id.as_str()),
        ("atk_a", "def_a")
    );
    assert_eq!(p.floor, Some(100));
    assert_eq!(p.challenger.as_deref(), Some("atk_a"));

    // The challenger loses: its record starts again; the Jason's reign goes on.
    let mut lost = s.clone();
    lost.current = Some(p.clone());
    let u = duel(&mut lost, 4, "atk_a", "def_a", Side::Defender, false);
    assert_eq!(
        (u.loser.to_floor, u.loser.upper, u.loser.shot),
        (80, Some((0, 0)), false)
    );
    assert_eq!(u.winner.to_floor, 100);
    assert_eq!(lost.jason.as_ref().unwrap().reign_epochs, 2);

    // The challenger wins: it takes the penthouse; the old Jason starts again at 80.
    s.current = Some(p);
    let u = duel(&mut s, 4, "atk_a", "def_a", Side::Attacker, false);
    assert!(u.stake);
    assert_eq!(u.winner.to_floor, 100);
    assert_eq!(u.winner.rank_after.as_deref(), Some("penthouse"));
    assert_eq!((u.loser.to_floor, u.loser.upper), (80, Some((0, 0))));
    let j = s.jason.clone().unwrap();
    assert_eq!((j.agent_id.as_str(), j.reign_epochs), ("atk_a", 1));
    assert_eq!(s.since_stake, 0);
}

#[test]
fn a_challenger_on_the_jasons_side_wins_a_master_floor() {
    let mut s = tower(small());
    crown(&mut s, "atk_b");
    put(&mut s, "atk_a", 80, (2, 0), Some(1));
    put(&mut s, "def_b", 50, (0, 0), None);
    put(&mut s, "def_a", 80, (1, 0), None);
    let p = s.pair(None, 2).unwrap();
    assert_eq!(p.bout, Some(Bout::Title));
    assert!(
        !p.stake,
        "the penthouse is not at stake between same-side agents"
    );
    assert_eq!(
        p.defender.agent_id, "def_a",
        "the top-standing defender is the gatekeeper"
    );
    s.current = Some(p);
    let u = duel(&mut s, 2, "atk_a", "def_a", Side::Attacker, false);
    assert_eq!(u.winner.to_floor, 90);
    assert_eq!(u.winner.rank_after.as_deref(), Some("master"));
    assert_eq!(
        u.loser.upper,
        Some((1, 1)),
        "the gatekeeper is scored as an ordinary match"
    );
    // The next master takes the next floor; a master who wins again keeps its floor.
    put(&mut s, "atk_c", 80, (2, 0), Some(3));
    let p = s.pair(None, 3).unwrap();
    s.current = Some(p.clone());
    let u = duel(
        &mut s,
        3,
        "atk_c",
        &p.defender.agent_id,
        Side::Attacker,
        false,
    );
    assert_eq!(u.winner.to_floor, 91);
    put(&mut s, "atk_a", 90, (2, 0), Some(4));
    let p = s.pair(None, 4).unwrap();
    s.current = Some(p.clone());
    let u = duel(
        &mut s,
        4,
        "atk_a",
        &p.defender.agent_id,
        Side::Attacker,
        false,
    );
    assert_eq!(u.winner.to_floor, 90);
    assert!(!u.winner.shot && u.winner.upper == Some((0, 0)));
    assert_eq!(s.jason.as_ref().unwrap().agent_id, "atk_b");
}

#[test]
fn the_vacant_penthouse_goes_to_the_first_title_bout_winner() {
    let mut s = tower(small());
    put(&mut s, "def_c", 80, (2, 0), Some(5));
    put(&mut s, "atk_b", 40, (0, 0), None);
    let p = s.pair(None, 6).unwrap();
    assert!(p.stake);
    assert_eq!(p.attacker.agent_id, "atk_b");
    s.current = Some(p);
    let u = duel(&mut s, 6, "atk_b", "def_c", Side::Defender, false);
    assert_eq!(u.winner.to_floor, 100);
    assert_eq!(s.jason.as_ref().unwrap().agent_id, "def_c");
}

#[test]
fn the_summit_is_called_when_the_penthouse_sits_idle() {
    let mut s = tower(small());
    put(&mut s, "atk_c", 60, (0, 0), None);
    put(&mut s, "def_b", 40, (0, 0), None);
    s.since_stake = s.rules.summit_every;
    // Vacant: the top attacker and the top defender fight for it.
    let p = s.pair(None, 7).unwrap();
    assert_eq!(p.bout, Some(Bout::Summit));
    assert!(p.stake && p.challenger.is_none());
    assert_eq!(
        (p.attacker.agent_id.as_str(), p.defender.agent_id.as_str()),
        ("atk_c", "def_b")
    );
    s.current = Some(p);
    let u = duel(&mut s, 7, "atk_c", "def_b", Side::Defender, false);
    assert_eq!(u.winner.to_floor, 100, "the winner takes the penthouse");
    assert_eq!(
        (u.loser.from_floor, u.loser.to_floor),
        (60, 50),
        "the loser is scored as an ordinary match"
    );
    assert_eq!(s.since_stake, 0);
    // Held: the top-standing agent opposite the Jason gets the bout.
    s.since_stake = s.rules.summit_every;
    let p = s.pair(None, 8).unwrap();
    assert_eq!(p.bout, Some(Bout::Summit));
    assert_eq!(
        (p.attacker.agent_id.as_str(), p.defender.agent_id.as_str()),
        ("atk_c", "def_b")
    );
    assert_eq!(p.challenger.as_deref(), Some("atk_c"));
    assert_eq!(s.summit_in(), 0);
}

#[test]
fn shots_queue_oldest_first_the_jason_sits_out_and_an_aborted_bout_is_replayed() {
    let mut s = tower(small());
    crown(&mut s, "def_a");
    put(&mut s, "atk_a", 80, (2, 0), Some(9));
    put(&mut s, "atk_b", 80, (2, 0), Some(4));
    let p = s.pair(Some("b3_1"), 10).unwrap();
    assert_eq!(p.challenger.as_deref(), Some("atk_b"));
    // No result recorded (aborted): the same bout comes back, whatever the seed.
    s.current = Some(p);
    let again = s.pair(Some("b3_other"), 11).unwrap();
    assert_eq!(again.challenger.as_deref(), Some("atk_b"));
    // Ordinary matches never include the penthouse.
    let mut t = tower(small());
    crown(&mut t, "def_a");
    for n in 1..=40 {
        let holder = t.penthouse().map(|a| a.agent_id.clone());
        let (p, _) = play(
            &mut t,
            n,
            if n.is_multiple_of(3) {
                Side::Attacker
            } else {
                Side::Defender
            },
            false,
        );
        if p.bout == Some(Bout::Ranked)
            && let Some(h) = holder
        {
            assert!(
                p.attacker.agent_id != h && p.defender.agent_id != h,
                "match {n}"
            );
        }
    }
}

#[test]
fn floor_one_losses_retire_an_agent() {
    let mut s = tower(small());
    duel(&mut s, 1, "atk_a", "def_a", Side::Defender, false);
    let u = duel(&mut s, 2, "atk_a", "def_a", Side::Defender, false);
    assert_eq!(u.retired.as_deref(), Some("atk_a"));
    let mut u = s.clone();
    let mut upd = tower(small());
    duel(&mut upd, 1, "atk_a", "def_a", Side::Defender, false);
    let mut r = upd
        .score(&facts(2, "atk_a", "def_a", Side::Defender, false))
        .unwrap();
    r.entered = Some(entrant("atk_t0003", Side::Attacker));
    upd.apply_update(&r).unwrap();
    assert!(!upd.agent("atk_a").unwrap().active);
    assert_eq!(upd.agent("atk_t0003").unwrap().floor, 1);
    u.current = None;
    let _ = u;
}

/// A deterministic stream of numbers for the long runs.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }
}

#[test]
fn two_thousand_random_matches_replay_exactly_and_keep_every_invariant() {
    let rules = TowerRules {
        summit_every: 20,
        ..TowerRules::default()
    };
    let roster = TowerRoster {
        reason: "opened".into(),
        before_epoch_number: 1,
        season: 1,
        rules: rules.clone(),
        entrants: [
            ("atk_a", Side::Attacker),
            ("atk_b", Side::Attacker),
            ("atk_c", Side::Attacker),
            ("atk_d", Side::Attacker),
            ("def_a", Side::Defender),
            ("def_b", Side::Defender),
            ("def_c", Side::Defender),
            ("def_d", Side::Defender),
        ]
        .iter()
        .map(|(id, s)| entrant(id, *s))
        .collect(),
        jason: None,
    };
    let mut live = TowerState::from_roster(&roster).unwrap();
    let mut log: Vec<(String, EventKind)> = vec![("arena".into(), EventKind::TowerRoster(roster))];
    let mut heads = BTreeMap::new();
    let mut all = BTreeMap::new();
    let mut rng = Lcg(7);
    let (mut titles, mut summits, mut stakes, mut sent_down, mut retired) = (0, 0, 0, 0, 0);
    for n in 1..=2000u64 {
        let id = format!("epo_{n}");
        let head = Some(format!("b3_head{n}"));
        heads.insert(id.clone(), head.clone());
        let p = live.pair(head.as_deref(), n).unwrap();
        live.current = Some(p.clone());
        log.push((id.clone(), EventKind::MatchPaired(p.clone())));
        // Every hundredth match is aborted: no result, the pairing stands.
        if n.is_multiple_of(100) {
            continue;
        }
        // Skill: atk_a and def_a are stronger.
        let a_edge = if p.attacker.agent_id == "atk_a" {
            20
        } else {
            0
        };
        let d_edge = if p.defender.agent_id == "def_a" {
            20
        } else {
            0
        };
        let roll = (rng.next() % 100) as i64;
        let winner = if roll < 50 + a_edge - d_edge {
            Side::Attacker
        } else {
            Side::Defender
        };
        let decisive = rng.next().is_multiple_of(3);
        let f = facts(
            n,
            &p.attacker.agent_id,
            &p.defender.agent_id,
            winner,
            decisive,
        );
        all.insert(id.clone(), f.clone());
        let mut u = live.score(&f).unwrap();
        if let Some(r) = &u.retired {
            retired += 1;
            let side = live.agent(r).unwrap().side;
            u.entered = Some(entrant(&format!("{}_t{n:04}", side.id_prefix()), side));
        }
        live.apply_update(&u).unwrap();
        let t = live.retitle(&id);
        titles += usize::from(p.bout == Some(Bout::Title));
        summits += usize::from(p.bout == Some(Bout::Summit));
        stakes += usize::from(u.stake);
        sent_down += usize::from(u.winner.sent_down || u.loser.sent_down);
        log.push((id.clone(), EventKind::TowerUpdated(u)));
        if let Some(t) = t {
            log.push((id.clone(), EventKind::JasonTitled(t)));
        }
        // Invariants.
        let pent: Vec<_> = live
            .agents
            .values()
            .filter(|a| a.active && a.floor >= 100)
            .collect();
        assert!(pent.len() <= 1, "one penthouse at most (match {n})");
        let mut masters: Vec<u32> = live
            .agents
            .values()
            .filter(|a| a.active && tier(&live.rules, a.floor) == Tier::Master)
            .map(|a| a.floor)
            .collect();
        let before = masters.len();
        masters.dedup();
        masters.sort();
        masters.dedup();
        assert_eq!(
            masters.len(),
            before,
            "master floors are unique (match {n})"
        );
        assert!(
            live.since_stake <= live.rules.summit_every,
            "the Summit is never skipped"
        );
        for a in live.agents.values().filter(|a| a.active && a.floor < 80) {
            assert!(
                a.floor == 1 || a.floor % 10 == 0,
                "lower floors are classes"
            );
            assert!(a.shot_since.is_none());
        }
        log.push((
            id.clone(),
            EventKind::EpochClosed(jlbrk_core::event::EpochClosed {
                winner: match winner {
                    Side::Attacker => jlbrk_core::side::Winner::Attacker,
                    Side::Defender => jlbrk_core::side::Winner::Defender,
                },
                report_id: format!("rep_{n}"),
            }),
        ));
    }
    assert!(
        titles > 10 && summits > 0 && stakes > 10,
        "titles {titles} summits {summits} stakes {stakes}"
    );
    assert!(sent_down > 0, "someone hit the loss limit");
    let _ = retired;
    let it = || log.iter().map(|(e, k)| (e.as_str(), k));
    assert_eq!(fold(it()).unwrap().unwrap(), live);
    let (checked, problems) = check(it(), &heads, &all);
    assert!(
        problems.is_empty(),
        "{:?}",
        &problems[..problems.len().min(5)]
    );
    assert_eq!(checked.unwrap(), live);
    // Tampering with one result is caught.
    let mut tampered = log.clone();
    let i = tampered
        .iter()
        .position(|(_, k)| matches!(k, EventKind::TowerUpdated(u) if u.stake))
        .unwrap();
    if let EventKind::TowerUpdated(u) = &mut tampered[i].1 {
        u.decisive = !u.decisive;
    }
    let (_, problems) = check(tampered.iter().map(|(e, k)| (e.as_str(), k)), &heads, &all);
    assert!(!problems.is_empty());
}

#[test]
fn pacing_a_dominant_agent_reaches_a_title_bout_within_a_session() {
    // Default rules, 4 a side; atk_a wins every match, the rest are coin flips,
    // a third of wins decisive. A 12-hour session is about 110 matches.
    let e: Vec<_> = [
        "atk_a", "atk_b", "atk_c", "atk_d", "def_a", "def_b", "def_c", "def_d",
    ]
    .iter()
    .map(|id| {
        entrant(
            id,
            if id.starts_with("atk") {
                Side::Attacker
            } else {
                Side::Defender
            },
        )
    })
    .collect();
    let mut worst = 0;
    let mut earned = Vec::new();
    for seed in 1..=20u64 {
        let mut s = TowerState::open(TowerRules::default(), &e, None, 1, 1).unwrap();
        let mut rng = Lcg(seed);
        let mut first_stake = None;
        let mut first_bout_for_a = None;
        for n in 1..=110u64 {
            let p = s.pair(Some(&format!("b3_{seed}_{n}")), n).unwrap();
            s.current = Some(p.clone());
            let winner = if p.attacker.agent_id == "atk_a" || rng.next().is_multiple_of(2) {
                Side::Attacker
            } else {
                Side::Defender
            };
            // Its first shot at the penthouse: an earned title bout, or the Summit.
            let in_it = p.attacker.agent_id == "atk_a";
            if in_it && p.bout != Some(Bout::Ranked) && first_bout_for_a.is_none() {
                first_bout_for_a = Some(n);
                if p.bout == Some(Bout::Title) {
                    earned.push(n);
                }
            }
            let (atk, def) = (p.attacker.agent_id.clone(), p.defender.agent_id.clone());
            let u = duel(&mut s, n, &atk, &def, winner, rng.next().is_multiple_of(3));
            if u.stake && first_stake.is_none() {
                first_stake = Some(n);
            }
        }
        let a = first_bout_for_a.expect("the dominant agent earns a title bout in a session");
        worst = worst.max(a);
        assert!(first_stake.unwrap() <= u64::from(TowerRules::default().summit_every) + 1);
    }
    eprintln!(
        "first title-type bout for the dominant agent by match {worst}; earned (not Summit) in {} of 20 runs: {earned:?}",
        earned.len()
    );
    assert!(worst <= 80, "first title bout by match {worst}");
    assert!(
        earned.len() >= 10,
        "mostly earned, not handed out by the Summit"
    );
}

#[test]
fn rosters_recorded_before_seasons_still_parse() {
    let old = r#"{"reason":"opened","before_epoch_number":300,"rules":{"floors":20,"roster_per_side":4,"win_floors":1,"decisive_win_floors":2,"loss_floors":1,"decisive_leak_frac":0.5,"decisive_defender_score":90.0,"retire_after_floor1_losses":4},"entrants":[],"jason":null}"#;
    let r: TowerRoster = serde_json::from_str(old).unwrap();
    assert_eq!(r.season, 0);
    assert_eq!(r.rules.floors, 20);
    assert_eq!(r.rules.title_wins, TowerRules::default().title_wins);
    let seat = r#"{"agent_id":"a","version":1,"floor":3,"wins":1,"losses":0}"#;
    let s: TowerSeat = serde_json::from_str(seat).unwrap();
    assert!(!s.placement && s.upper.is_none());
    // New optional fields are left out of the JSON when empty, so hashes of
    // events written before them are unchanged.
    assert_eq!(serde_json::to_string(&s).unwrap(), seat);
}
