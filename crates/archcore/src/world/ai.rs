//! IA des monstres : riposte et poursuite.
//!
//! Un monstre ne s'en prend qu'à ceux qui l'ont frappé. Il retient chaque agresseur avec les dégâts reçus et
//! l'oublie 30 s après son dernier coup. Toutes les 500 ms, il vise celui qui lui a fait le plus de dégâts
//! parmi les joueurs vivants, en jeu et à moins de 5000 unités, et les invocations qui l'ont frappé
//! (`summons.rs`), les dégâts d'un joueur pesés par la préférence de son IA pour sa race et sa classe
//! (`MonsterAi::hate` : « HateRace », « HateClass ») ; il le rejoint, puis le frappe au rythme de sa vitesse d'attaque (une invocation ne reçoit
//! que des coups normaux). Sans agresseur, il rentre à son point d'apparition ; s'il s'en est éloigné de plus
//! de 10 000 unités, il y est ramené d'un coup avec tous ses PV.
//!
//! Marche : un monstre avance pas à pas vers sa destination à chaque tour, comme les joueurs ; il entre dans la
//! vue d'un joueur, ou en sort, quand il change vraiment de secteur. Un monstre posé sur le sol (point
//! d'apparition sans hauteur) suit la hauteur du terrain du client.
//!
//! États spéciaux : étourdi, gelé ou endormi, un monstre ne bouge ni ne frappe ; immobilisé, il ne poursuit
//! pas ; sous « attaque interdite » ou la peur, il ne frappe pas. Il ignore les joueurs invincibles ou
//! invisibles. Le coup d'un monstre peut être esquivé, bloqué ou changé en PV ou PM selon les effets et l'équipement du
//! joueur (`effects::guard` ; blocage : compétences et « BlockRate » des options, facteur de défense 9), et réveille un joueur endormi. Un joueur qui contre-attaque (Counter Attack) lui
//! renvoie, avec sa chance, les dégâts du coup reçu (résultat 12). Le monstre lance aussi les compétences de son
//! IA (`monster_skills.rs`) à la place d'un coup normal ou de la poursuite.
//!
//! Confusion et berserk (états 21 et 24, `status_rules.rs`) : le monstre frappe une cible tirée au hasard ou la plus
//! proche, autres monstres compris ; provoqué (`skill_extra.rs`), il garde le lanceur pour cible. Aggro non ajoutée et
//! aggro cachée (états 6 et 7) : voir `status_rules.rs`. Invocations, suiveurs et renfort : `ai_kin.rs`.
//!
//! Patrouille : un monstre (type « monstre ») au repos, vu par au moins un joueur et dont le point a un rayon,
//! marche toutes les 15 à 45 s vers un endroit tiré au hasard dans sa zone (le carré du rayon autour du point
//! d'apparition, pas autour de la place où il est apparu : il n'en sort pas), hors sol infranchissable ; au plus
//! 16 départs par tour. Un monstre en marche (promenade ou retour) finit son trajet avant d'en prendre un autre.

use super::combat::{self, Attacker, Defender};
use super::effects::{self, status, Guard};
use super::map::WorldMap;
use super::monster_skills;
use super::monsters::{Aggro, Monster, Walk};
use super::{WorldCtx, WorldState};
use crate::debug;
use archcore_net::schema;
use archcore_net::{Fields, Vec3};
use rand::Rng;
use std::time::{Duration, Instant};

/// Un agresseur est oublié ce délai après son dernier coup.
pub const AGGRO_TIME: Duration = Duration::from_secs(30);
/// Fréquence du choix de la cible.
pub const SCAN_INTERVAL: Duration = Duration::from_millis(500);
/// Distance au-delà de laquelle un agresseur n'est plus poursuivi.
pub const CHASE_LIMIT: f64 = 5000.0;
/// Distance au point d'apparition au-delà de laquelle le monstre y est ramené.
pub const LEASH: f64 = 10_000.0;
/// Rayon du corps d'un joueur, ajouté à la portée du monstre.
pub const PLAYER_HIT_RANGE: f64 = 50.0;
/// Marge de portée, pour les positions arrondies.
const REACH_TOLERANCE: f64 = 50.0;
/// Vitesses d'un personnage sans vitesse connue, en dixièmes d'unité par seconde, comme le client Archonia
/// (4000 à la marche, 12000 à la course) ; déplacement le plus long compté.
const DEFAULT_WALK: i32 = 4_000;
const DEFAULT_RUN: i32 = 12_000;
const MAX_TRAVEL: Duration = Duration::from_secs(4);
/// Patrouille : intervalle tiré entre ces bornes, départs au plus par tour, essais pour trouver un endroit libre.
const PATROL_MIN: Duration = Duration::from_secs(15);
const PATROL_MAX: Duration = Duration::from_secs(45);
const MAX_PATROL_PER_TICK: usize = 16;
const PATROL_TRIES: usize = 8;
/// Bit « monstre » du type de personnage.
const TYPE_MONSTER: i64 = 0x4;

/// Le monstre `cid` vient d'être frappé par le joueur `attacker` (CID) pour `damage` PV. S'il n'était pas
/// encore engagé, il réagit au pas d'IA suivant : un pas de promenade ou le retour chez lui (qui le
/// rendent indisponible jusqu'à l'arrivée) ne retardent pas sa riposte.
pub fn add_aggro(st: &mut WorldState, cid: u32, attacker: u32, damage: u64, now: Instant) {
    // Aggro non ajoutée (état 6, status_rules.rs) : le porteur n'entre pas dans une liste où il n'est pas déjà.
    if !super::status_rules::adds_aggro(st, cid, attacker) {
        return;
    }
    let fresh = !st.monsters.engaged.contains(&cid);
    let Some(m) = st.monsters.get_mut(cid) else { return };
    if !m.is_alive() {
        return;
    }
    if fresh {
        m.ready_at = m.ready_at.min(now);
        m.scan_at = now;
    }
    match m.aggro.iter_mut().find(|a| a.cid == attacker) {
        Some(a) => {
            a.damage += damage;
            a.until = now + AGGRO_TIME;
        }
        None => m.aggro.push(Aggro { cid: attacker, damage, until: now + AGGRO_TIME }),
    }
    // Une invocation retient ses agresseurs (propension « défense ») mais suit sa propre IA (summons.rs).
    if m.owner.is_none() {
        st.monsters.engaged.insert(cid);
    }
}

/// Monstres « préventifs » (`PreemptiveType` 1 de leur IA) au repos que voit un joueur : chacun engage le joueur le
/// plus proche dans sa portée (`PreemptiveRange`), vivant, attaquable et permis par ses conditions de niveau.
/// Les autres monstres n'attaquent que s'ils sont frappés.
pub fn preemptive_step(st: &mut WorldState, now: Instant) {
    if st.monsters.preemptive_at.is_some_and(|t| now < t) {
        return;
    }
    st.monsters.preemptive_at = Some(now + SCAN_INTERVAL);
    let mut watched: Vec<u32> = st.players.values().filter(|p| p.in_game && !p.dead).flat_map(|p| p.seen_monsters.iter().copied()).collect();
    watched.sort_unstable();
    watched.dedup();
    let mut engage = Vec::new();
    for cid in watched {
        let Some(m) = st.monsters.get(cid) else { continue };
        // Sous Mutation (morph.rs) : passif.
        if !m.is_alive() || st.monsters.engaged.contains(&cid) || !m.aggro.is_empty() || st.monsters.morphs.contains_key(&cid) {
            continue;
        }
        let Some(pre) = st.monsters.ai_of(cid).and_then(|a| a.preemptive.as_ref()) else { continue };
        let stats = st.monsters.stats_of(m.tid);
        if stats.char_type & TYPE_MONSTER == 0 || pre.range <= 0.0 {
            continue;
        }
        let ai = st.monsters.ai_of(cid);
        let near = st
            .players
            .values()
            .filter(|p| p.in_game && !p.dead && p.invincible_until.is_none_or(|u| now >= u))
            // Invisibles et porteurs de l'aggro cachée (état 7) : ignorés.
            .filter(|p| p.skills.status_sent & (status::UNTOUCHABLE | status::HIDE_AGGRO) == 0 && pre.allows(p.factors.status[7]))
            // Tours et gardes de siège : les assaillants de leur château seulement (siege/war.rs).
            .filter(|p| super::siege::war::may_target(st, cid, p.ch.id, false))
            .map(|p| (combat::dist2d(p.ch.pos(), m.pos), p))
            .filter(|(d, _)| *d <= pre.range)
            // Race et classe haïes : distance divisée par leur poids.
            .map(|(d, p)| (d / ai.map(|a| a.hate(p.factors.ftype[0], p.factors.ftype[2])).unwrap_or(1.0).max(0.01), p.ch.id))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, pcid)) = near {
            engage.push((cid, pcid));
        }
    }
    for (cid, pcid) in engage {
        debug!("[ia] {cid:#x} attaque de lui-même le joueur {pcid:#x}");
        add_aggro(st, cid, pcid, 1, now);
    }
}

/// Agresseur à viser : le plus de dégâts parmi les joueurs vivants, en jeu et assez proches, et les invocations
/// vivantes qui l'ont frappé (`summons.rs`) ; ceux d'un joueur pesés par la préférence de l'IA pour sa race et sa
/// classe.
pub fn choose_target(st: &WorldState, m: &Monster) -> Option<u32> {
    let ai = st.monsters.ai_of(m.cid);
    let weight = |cid: u32| {
        let p = st.by_cid.get(&cid).and_then(|sid| st.players.get(sid));
        p.zip(ai).map(|(p, a)| a.hate(p.factors.ftype[0], p.factors.ftype[2])).unwrap_or(1.0)
    };
    let candidates = m
        .aggro
        .iter()
        .filter(|a| {
            let player = st.by_cid.get(&a.cid).and_then(|sid| st.players.get(sid)).is_some_and(|p| {
                p.in_game
                    && !p.dead
                    && p.skills.status_sent & status::UNTOUCHABLE == 0
                    && combat::dist2d(p.ch.pos(), m.pos) <= CHASE_LIMIT
                    && super::siege::war::may_target(st, m.cid, a.cid, true)
            });
            player || summon_target(st, a.cid).is_some_and(|pos| combat::dist2d(pos, m.pos) <= CHASE_LIMIT)
        })
        .map(|a| (a.damage, weight(a.cid), a.cid))
        .collect::<Vec<_>>();
    heaviest(&candidates)
}

/// Agresseur retenu parmi (dégâts, poids, CID) : le plus de dégâts pesés.
fn heaviest(list: &[(u64, f64, u32)]) -> Option<u32> {
    list.iter().map(|(d, w, c)| (*d as f64 * w, *c)).max_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, c)| c)
}

/// Position d'une invocation vivante qu'un monstre peut prendre pour cible.
fn summon_target(st: &WorldState, cid: u32) -> Option<Vec3> {
    st.monsters.get(cid).filter(|s| s.owner.is_some() && s.is_alive()).map(|s| s.pos)
}

/// Vitesse en dixièmes d'unité par seconde : celle du monstre, sinon celle d'Archonia par défaut.
fn tenths(speed: i32, fast: bool) -> i32 {
    if speed > 0 { speed } else if fast { DEFAULT_RUN } else { DEFAULT_WALK }
}

/// Temps de trajet d'un monstre sur `distance` unités : `10000 / vitesse × distance` ms, comme le client.
fn travel(distance: f64, speed: i32, fast: bool) -> Duration {
    Duration::from_secs_f64(distance / (tenths(speed, fast) as f64 / 10.0)).min(MAX_TRAVEL)
}

/// Déplace le monstre jusqu'à `dest` (chez les joueurs qui le voient), en courant ou en marchant ; rend le
/// temps de trajet, d'après la vitesse donnée.
pub(super) fn walk(map: &WorldMap, st: &mut WorldState, cid: u32, dest: Vec3, run: i32) -> Duration {
    go(map, st, cid, dest, run, true)
}

/// Hauteur du sol sous `p` pour un monstre posé sur le sol, sinon `p` tel quel.
fn on_ground(map: &WorldMap, st: &WorldState, cid: u32, mut p: Vec3) -> Vec3 {
    if st.monsters.grounded.contains(&cid) {
        if let Some(y) = map.height(p.x as f64, p.z as f64) {
            p.y = y;
        }
    }
    p
}

fn go(map: &WorldMap, st: &mut WorldState, cid: u32, dest: Vec3, speed: i32, fast: bool) -> Duration {
    let Some(from) = st.monsters.get(cid).map(|m| m.pos) else { return Duration::ZERO };
    let dest = on_ground(map, st, cid, dest);
    let mv = &schema::OPT_CHAR_MOVE;
    let flags = if fast { combat::MOVE_FAST } else { 0 };
    let fields = Fields::new(mv).with(0, cid).with(1, from).with(2, dest).with(5, flags).with(6, 0);
    for sid in combat::viewers(st, cid) {
        st.players[&sid].send(mv, fields.clone());
    }
    st.monsters.walking.insert(cid, Walk { dest, speed: tenths(speed, fast) as f64, at: Instant::now(), fast });
    travel(combat::dist2d(from, dest), speed, fast)
}

/// Fait avancer les monstres en marche. Quand l'un change de secteur, il apparaît chez les joueurs qui voient
/// le nouveau (avec sa marche) et disparaît chez ceux qui ne le voient plus.
pub fn walk_step(map: &WorldMap, st: &mut WorldState, now: Instant) {
    let moving: Vec<(u32, Walk)> = st.monsters.walking.iter().map(|(c, w)| (*c, *w)).collect();
    for (cid, w) in moving {
        let Some(from) = st.monsters.get(cid).filter(|m| m.is_alive()).map(|m| m.pos) else {
            st.monsters.walking.remove(&cid);
            continue;
        };
        let (next, arrived) = super::presence::step_toward(from, w.dest, w.speed, now.saturating_duration_since(w.at).as_secs_f64());
        let next = on_ground(map, st, cid, next);
        st.monsters.relocate(cid, next);
        if arrived {
            st.monsters.walking.remove(&cid);
        } else if let Some(x) = st.monsters.walking.get_mut(&cid) {
            x.at = now;
        }
        if super::sector::of(from) == super::sector::of(next) {
            continue;
        }
        let Some(m) = st.monsters.get(cid) else { continue };
        let view = super::monsters::MonsterRegistry::view_packet(&st.monsters, m);
        // Invocation : son état spécial et l'op 0 d'AgpmSummons suivent la vue (summons.rs).
        let extras = st.summons.view_extras(cid, st.monsters.status(cid, now));
        // Mutation : op 11 après la vue (morph.rs).
        let morph = st.monsters.morph_view(cid);
        let mv = &schema::OPT_CHAR_MOVE;
        let fields = Fields::new(mv).with(0, cid).with(1, next).with(2, w.dest).with(5, if arrived { 0x04 } else if w.fast { combat::MOVE_FAST } else { 0 }).with(6, 0);
        for p in st.players.values_mut().filter(|p| p.in_game) {
            if super::sector::sees(p.view_pos, next) && p.seen_monsters.insert(cid) {
                p.send_raw(view.clone());
                for e in extras.iter().chain(&morph) {
                    p.send_raw(e.clone());
                }
                if !arrived {
                    p.send(mv, fields.clone());
                }
            } else if !super::sector::keeps(p.view_pos, next) && p.seen_monsters.remove(&cid) {
                p.send_raw(super::character_remove_packet(cid));
            }
        }
    }
}

/// Endroit de promenade tiré dans la zone : le carré de côté `2 × roam` autour de son centre, hors sol infranchissable.
fn patrol_spot(rng: &mut impl Rng, zone: Vec3, roam: f64, blocked: impl Fn(f64, f64) -> bool) -> Option<(f64, f64)> {
    (0..PATROL_TRIES).map(|_| (zone.x as f64 + rng.gen_range(-roam..roam), zone.z as f64 + rng.gen_range(-roam..roam))).find(|(x, z)| !blocked(*x, *z))
}

/// Promenades des monstres au repos que voit au moins un joueur.
pub fn patrol_step(ctx: &WorldCtx, st: &mut WorldState, now: Instant) {
    let mut watched: Vec<u32> = st.players.values().filter(|p| p.in_game).flat_map(|p| p.seen_monsters.iter().copied()).collect();
    watched.sort_unstable();
    watched.dedup();
    let mut rng = rand::thread_rng();
    let mut started = 0;
    for cid in watched {
        if started >= MAX_PATROL_PER_TICK {
            break;
        }
        let Some(m) = st.monsters.get(cid) else { continue };
        if !m.is_alive() || m.target.is_some() || !m.aggro.is_empty() || m.roam <= 0.0 || now < m.patrol_at || now < m.ready_at || st.monsters.morphs.contains_key(&cid) || st.monsters.walking.contains_key(&cid) {
            continue;
        }
        if st.monsters.status(cid, now) & status::NO_MOVE != 0 {
            continue;
        }
        let stats = st.monsters.stats_of(m.tid);
        let next = now + Duration::from_millis(rng.gen_range(PATROL_MIN.as_millis() as u64..=PATROL_MAX.as_millis() as u64));
        let (home, zone, roam) = (m.home, m.zone, m.roam);
        st.monsters.get_mut(cid).unwrap().patrol_at = next;
        if stats.char_type & TYPE_MONSTER == 0 {
            continue;
        }
        let Some((x, z)) = patrol_spot(&mut rng, zone, roam, |x, z| ctx.map.is_blocked(x, z)) else { continue };
        let dest = Vec3::new(x as f32, home.y, z as f32);
        // Marche sous ses effets (ralentissement), comme l'annoncent ses facteurs.
        let walk_speed = super::effects::speed(stats.walk, st.monsters.mods(cid).movement_pct);
        let t = go(&ctx.map, st, cid, dest, walk_speed, false);
        st.monsters.get_mut(cid).unwrap().ready_at = now + t;
        started += 1;
    }
}

/// Un pas d'IA pour tous les monstres engagés. Rend les monstres tués par une contre-attaque : (session du
/// joueur, monstre), à achever par `combat::kill`.
pub fn step(ctx: &WorldCtx, st: &mut WorldState, now: Instant) -> Vec<(u32, u32)> {
    monster_skills::step(ctx, st, now);
    let engaged: Vec<u32> = st.monsters.engaged.iter().copied().collect();
    let mut killed = Vec::new();
    for cid in engaged {
        if let Some(k) = monster_step(ctx, st, cid, now) {
            killed.push(k);
        }
    }
    killed
}

fn disengage(st: &mut WorldState, cid: u32) {
    if let Some(m) = st.monsters.get_mut(cid) {
        m.aggro.clear();
        m.target = None;
    }
    st.monsters.engaged.remove(&cid);
}

/// Monstre remis d'un coup à son point, soigné : il sort de la vue de ceux qui le voyaient et y rentre chez ceux qui
/// voient sa place (la vue porte ses PV).
fn teleport_home(ctx: &WorldCtx, st: &mut WorldState, cid: u32) {
    let map = &ctx.map;
    let Some(home) = st.monsters.get(cid).map(|m| m.home) else { return };
    let home = on_ground(map, st, cid, home);
    st.monsters.walking.remove(&cid);
    st.monsters.relocate(cid, home);
    let Some(m) = st.monsters.get_mut(cid) else { return };
    m.hp = m.max_hp;
    let Some(m) = st.monsters.get(cid) else { return };
    for p in st.players.values_mut().filter(|p| p.in_game) {
        if p.seen_monsters.remove(&cid) {
            p.send_raw(super::character_remove_packet(cid));
        }
        if super::sector::sees(p.view_pos, home) && p.seen_monsters.insert(cid) {
            let name = ctx.locale.resolve(crate::locale::kind::MONSTER_NAME, m.tid, &p.language, &m.name);
            p.send_raw(st.monsters.view_packet_named(m, &name));
        }
    }
}

fn monster_step(ctx: &WorldCtx, st: &mut WorldState, cid: u32, now: Instant) -> Option<(u32, u32)> {
    let map = &ctx.map;
    let Some(m) = st.monsters.get(cid).cloned() else {
        st.monsters.engaged.remove(&cid);
        return None;
    };
    if !m.is_alive() || m.owner.is_some() {
        disengage(st, cid);
        return None;
    }
    // Mutation (morph.rs) : ni coup, ni compétence, ni poursuite jusqu'à la fin de la forme ; agresseurs gardés.
    if st.monsters.morphs.contains_key(&cid) {
        return None;
    }
    let stats = st.monsters.stats_of(m.tid);
    // Trop loin de chez lui : ramené d'un coup, soigné.
    if combat::dist2d(m.pos, m.home) > LEASH {
        disengage(st, cid);
        teleport_home(ctx, st, cid);
        debug!("[ia] {} ({cid:#x}) trop loin de son point : ramené", m.name);
        return None;
    }
    if now < m.ready_at {
        return None;
    }
    let state = st.monsters.status(cid, now);
    if state & status::HELPLESS != 0 {
        return None;
    }
    // Confusion, berserk (status_rules.rs) : une cible tirée au hasard ou la plus proche, monstres compris.
    let mut forced = None;
    if let Some(berserk) = super::status_rules::frenzied(state) {
        match super::status_rules::frenzy_target(st, &m, berserk, &mut rand::thread_rng()) {
            Some((t, false)) => {
                super::status_rules::strike_monster(st, cid, t, now);
                return None;
            }
            Some((t, true)) => {
                add_aggro(st, cid, t, 1, now);
                forced = Some(t);
            }
            None => {}
        }
    }
    let Some(m) = st.monsters.get(cid).cloned() else { return None };
    let aggro: Vec<Aggro> = m.aggro.iter().copied().filter(|a| a.until > now).collect();
    if aggro.is_empty() {
        // Plus personne à poursuivre : il rentre.
        disengage(st, cid);
        if combat::dist2d(m.pos, m.home) > 1.0 {
            let run = super::effects::speed(stats.run, st.monsters.mods(cid).movement_pct);
            let t = walk(map, st, cid, m.home, run);
            st.monsters.get_mut(cid).unwrap().ready_at = now + t;
        }
        return None;
    }
    let mut target = m.target;
    let valid = |t: u32| st.by_cid.get(&t).and_then(|sid| st.players.get(sid)).is_some_and(|p| p.in_game && !p.dead) || summon_target(st, t).is_some();
    if now >= m.scan_at || !target.is_some_and(valid) {
        let mut probe = m.clone();
        probe.aggro = aggro.clone();
        target = choose_target(st, &probe);
    }
    // Cible imposée : confusion, berserk, provocation (skill_extra.rs).
    if let Some(t) = forced.or_else(|| super::skill_extra::provoker(st, cid, now)) {
        target = Some(t);
    }
    {
        let mm = st.monsters.get_mut(cid).unwrap();
        mm.aggro = aggro;
        mm.target = target;
        if now >= mm.scan_at {
            mm.scan_at = now + SCAN_INTERVAL;
        }
    }
    let Some(tcid) = target else { return None };
    // Nouveau joueur pris pour cible : réplique peut-être (mob_dialog.rs).
    if m.target != Some(tcid) && st.by_cid.contains_key(&tcid) {
        super::mob_dialog::say(ctx, st, cid, super::mob_dialog::Moment::Target, now);
    }
    if let Some(at) = summon_target(st, tcid) {
        strike_summon(ctx, st, &m, &stats, state, tcid, at, now);
        return None;
    }
    let sid = st.by_cid[&tcid];
    let p = &st.players[&sid];
    let shielded = p.invincible_until.is_some_and(|t| now < t);
    // Position actuelle de la cible (suivie par le serveur), pas sa destination : le monstre vise le joueur, pas
    // l'endroit où il va.
    let ppos = p.ch.pos();
    // Rétrécissement (état 25) : portée réduite.
    let reach = stats.range.max(50) as f64 * super::status_rules::shrink_keep(state) + PLAYER_HIT_RANGE;
    let distance = combat::dist2d(m.pos, ppos);
    if distance > reach + REACH_TOLERANCE {
        // Une compétence qui porte déjà jusqu'à la cible part à la place de la poursuite.
        if let Some(slot) = (!shielded).then(|| monster_skills::ready_skill(ctx, st, &m, distance, now)).flatten() {
            monster_skills::begin(ctx, st, cid, slot, tcid, ppos, now);
            return None;
        }
        if state & status::NO_MOVE != 0 {
            return None;
        }
        // Poursuite : jusqu'au bord de la portée.
        let k = ((distance - reach * 0.8) / distance).max(0.0) as f32;
        let dest = Vec3::new(m.pos.x + (ppos.x - m.pos.x) * k, ppos.y, m.pos.z + (ppos.z - m.pos.z) * k);
        let run = super::effects::speed(stats.run, st.monsters.mods(cid).movement_pct);
        let t = walk(map, st, cid, dest, run);
        debug!("[ia] {} ({cid:#x}) poursuit : {distance:.0} unités, vers {:.0}, {:.0} en {:.1} s", m.name, dest.x, dest.z, t.as_secs_f64());
        st.monsters.get_mut(cid).unwrap().ready_at = now + t;
        super::mob_dialog::say(ctx, st, cid, super::mob_dialog::Moment::Chase, now);
        return None;
    }
    if let Some(slot) = (!shielded).then(|| monster_skills::ready_skill(ctx, st, &m, distance, now)).flatten() {
        monster_skills::begin(ctx, st, cid, slot, tcid, ppos, now);
        return None;
    }
    let normal = st.monsters.ai_of(cid).is_none_or(|a| a.normal_attack);
    if shielded || state & status::NO_ATTACK != 0 || !normal {
        st.monsters.get_mut(cid).unwrap().ready_at = now + SCAN_INTERVAL;
        return None;
    }
    let mods = st.monsters.mods(cid);
    let mut attacker = Attacker::of_monster(m.level as i32, &stats, &mods);
    let shrink = super::status_rules::shrink_keep(state);
    (attacker.min_damage, attacker.max_damage) = (attacker.min_damage * shrink, attacker.max_damage * shrink);
    let target = Defender::of_player(&p.factors);
    let penalty = attacker.defense_penalty(&target);
    let defender = attacker.pierce(&target);
    let mut rng = rand::thread_rng();
    let (mut outcome, physical) = combat::strike_at(&mut rng, combat::monster_hit_chance(&attacker, &defender), &attacker, &defender);
    let mut parts = vec![(combat::RESULT_PHYSICAL, physical)];
    if outcome == combat::result::SUCCESS {
        let spirit = effects::monster_spirit(&stats.spirit, &mods);
        let chance = combat::spirit_chance(false, m.level as i32, p.factors.status[7]);
        parts.extend(combat::spirit_hits(&mut rng, chance, &spirit, &defender.resist, true));
        // Part héroïque (heroic.rs) : la défense héroïque du joueur compte, pas ses résistances.
        super::heroic::push(&mut parts, super::heroic::hit(&mut rng, &attacker, &defender));
    }
    let mut damage: i32 = parts.iter().map(|(_, d)| d).sum();
    let speed = super::effects::speed(stats.attack_speed, mods.atk_speed_pct).max(1) as u64;
    st.monsters.get_mut(cid).unwrap().ready_at = now + Duration::from_millis(60_000 / speed);
    // Qui frappe s'arrête (le client arrête aussi le monstre au début de son coup).
    st.monsters.walking.remove(&cid);
    let mut countered = 0;
    let mut converted_hp = None;
    if outcome == combat::result::SUCCESS {
        let p = st.players.get_mut(&sid).unwrap();
        // Effets et équipement (esquive et coups changés en PV des options) ; blocage des options (facteur de défense 9).
        let mut mods = effects::of_player(p);
        mods.block += p.factors.defense_rate[9] as f64;
        let guard = effects::guard(&mut rng, &mods, p.skills.status_sent, damage, attacker.ranged, penalty);
        if matches!(guard, Guard::Hit | Guard::Block) && effects::counter(&mut rng, &mods) {
            countered = damage;
        }
        match guard {
            Guard::Hit => {
                effects::lift_status(&mut p.skills.effects, status::SLEEP);
            }
            Guard::Evade => outcome = if attacker.ranged { combat::result::DODGE } else { combat::result::EVADE },
            Guard::Block => outcome = combat::result::BLOCK,
            Guard::ToHp(n) | Guard::ToMp(n) => {
                let (i, max) = if matches!(guard, Guard::ToHp(_)) { (crate::character::POINT_HP, 0) } else { (1, 1) };
                p.factors.point[i] = (p.factors.point[i] + n.max(0)).min(p.factors.point_max[max]);
                outcome = combat::result::MISS;
                let c = &archcore_net::schema::CHARACTER;
                let (pcid, f) = (p.ch.id, crate::character::factors_mini(&p.factors));
                p.send(c, Fields::new(c).with(0, 1).with(1, pcid).with(7, f));
                converted_hp = matches!(guard, Guard::ToHp(_)).then_some(pcid);
            }
        }
        if guard != Guard::Hit {
            damage = 0;
            parts.clear();
            debug!("[ia] {} ({cid:#x}) : coup {guard:?}", m.name);
        }
    }
    debug!("[ia] {} ({cid:#x}) frappe : résultat {outcome}, {damage} dégât(s)", m.name);
    combat::hit_player(st, sid, cid, outcome, &parts);
    super::mob_dialog::say(ctx, st, cid, super::mob_dialog::Moment::Attack, now);
    // Coup changé en PV : effet visuel (op 10, type 6).
    if let Some(pcid) = converted_hp {
        combat::send_around(st, sid, &effects::additional_effect_packet(pcid, effects::additional::CONVERT_HP, cid));
    }
    if outcome == combat::result::SUCCESS && damage > 0 {
        monster_skills::on_hit(ctx, st, cid, sid, now);
        // Enchaînement 3 (Frost Armor…) : l'effet additionnel du porteur sur le monstre (skill_extra.rs).
        super::skill_extra::on_bearer_hit(ctx, st, sid, cid, now);
    }
    if countered > 0 {
        return counter(st, sid, cid, countered, now);
    }
    None
}

/// Le monstre `m` vise une invocation (`summons.rs`) en `at` : poursuite jusqu'à sa portée, puis coup normal au rythme
/// de sa vitesse d'attaque (ses compétences restent pour les joueurs). L'invocation tombée à 0 PV disparaît.
#[allow(clippy::too_many_arguments)]
fn strike_summon(ctx: &WorldCtx, st: &mut WorldState, m: &Monster, stats: &super::monsters::MonsterStats, state: u64, tcid: u32, at: Vec3, now: Instant) {
    let cid = m.cid;
    let Some(s) = st.monsters.get(tcid).cloned() else { return };
    let sstats = st.monsters.stats_for(&s);
    let reach = stats.range.max(50) as f64 + sstats.hit_range as f64;
    let distance = combat::dist2d(m.pos, at);
    if distance > reach + REACH_TOLERANCE {
        if state & status::NO_MOVE != 0 {
            return;
        }
        let k = ((distance - reach * 0.8) / distance).max(0.0) as f32;
        let dest = Vec3::new(m.pos.x + (at.x - m.pos.x) * k, at.y, m.pos.z + (at.z - m.pos.z) * k);
        let run = super::effects::speed(stats.run, st.monsters.mods(cid).movement_pct);
        let t = walk(&ctx.map, st, cid, dest, run);
        st.monsters.get_mut(cid).unwrap().ready_at = now + t;
        return;
    }
    let normal = st.monsters.ai_of(cid).is_none_or(|a| a.normal_attack);
    if state & status::NO_ATTACK != 0 || !normal {
        st.monsters.get_mut(cid).unwrap().ready_at = now + SCAN_INTERVAL;
        return;
    }
    let mods = st.monsters.mods(cid);
    let attacker = Attacker::of_monster(m.level as i32, stats, &mods);
    let defender = Defender::of_monster(s.level as i32, &sstats, &st.monsters.mods(tcid));
    let mut rng = rand::thread_rng();
    let (outcome, physical) = combat::strike_at(&mut rng, combat::monster_hit_chance(&attacker, &defender), &attacker, &defender);
    let mut parts = vec![(combat::RESULT_PHYSICAL, physical)];
    if outcome == combat::result::SUCCESS {
        let spirit = effects::monster_spirit(&stats.spirit, &mods);
        parts.extend(combat::spirit_hits(&mut rng, combat::spirit_chance(false, m.level as i32, s.level as i32), &spirit, &defender.resist, false));
    }
    let damage: i32 = parts.iter().map(|(_, d)| d).sum();
    let speed = super::effects::speed(stats.attack_speed, mods.atk_speed_pct).max(1) as u64;
    st.monsters.get_mut(cid).unwrap().ready_at = now + Duration::from_millis(60_000 / speed);
    st.monsters.walking.remove(&cid);
    let target = st.monsters.get_mut(tcid).unwrap();
    target.hp = (target.hp - damage).max(0);
    let hp = target.hp;
    let factors = (damage > 0).then(|| combat::parts_factors(hp, sstats.max_mp, &parts));
    let watchers = combat::viewers(st, tcid);
    combat::broadcast(st, &watchers, &combat::action_packet(cid, tcid, outcome, factors));
    debug!("[ia] {} ({cid:#x}) frappe l'invocation {tcid:#x} : résultat {outcome}, {damage} dégât(s), {hp} PV", m.name);
    if hp == 0 {
        super::summons::died(st, tcid);
    }
}

/// Contre-attaque : les dégâts du coup reçu reviennent au monstre, annoncés comme un coup du joueur
/// (AGPMOPTIMIZEDCHARACTION, résultat 12) ; rend (session, monstre) si le monstre en meurt.
fn counter(st: &mut WorldState, sid: u32, cid: u32, damage: i32, now: Instant) -> Option<(u32, u32)> {
    let pcid = st.players.get(&sid).filter(|p| p.in_game && !p.dead)?.ch.id;
    let m = st.monsters.get_mut(cid).filter(|m| m.is_alive())?;
    m.hp = (m.hp - damage).max(0);
    let (hp, tid, name) = (m.hp, m.tid, m.name.clone());
    st.monsters.wake(cid);
    let max_mp = st.monsters.stats_of(tid).max_mp;
    let watchers = combat::viewers(st, cid);
    combat::broadcast(st, &watchers, &combat::action_packet(pcid, cid, combat::result::COUNTER_ATTACK, Some(combat::damage_factors(hp, max_mp, damage))));
    add_aggro(st, cid, pcid, damage as u64, now);
    debug!("[ia] contre-attaque sur {name} ({cid:#x}) : {damage} dégât(s) renvoyé(s), {hp} PV");
    (hp == 0).then_some((sid, cid))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duree_de_trajet() {
        assert_eq!(travel(385.0, 3850, true), Duration::from_secs(1));
        assert_eq!(travel(1200.0, 0, true), Duration::from_secs(1), "course inconnue : 12000");
        assert_eq!(travel(400.0, 0, false), Duration::from_secs(1), "marche inconnue : 4000");
        assert_eq!(travel(1e9, 3850, true), MAX_TRAVEL);
    }

    #[test]
    fn promenade_dans_la_zone() {
        // Point d'apparition en (1000, -500), rayon 200 : quelle que soit la place du monstre, il reste dans le carré.
        let zone = Vec3::new(1000.0, 0.0, -500.0);
        let mut rng = <rand::rngs::StdRng as rand::SeedableRng>::seed_from_u64(23);
        for _ in 0..500 {
            let (x, z) = patrol_spot(&mut rng, zone, 200.0, |_, _| false).unwrap();
            assert!((800.0..1200.0).contains(&x) && (-700.0..-300.0).contains(&z), "{x}, {z}");
        }
        assert_eq!(patrol_spot(&mut rng, zone, 200.0, |_, _| true), None, "tout est infranchissable");
        let mut libres = 0;
        for _ in 0..500 {
            if let Some((x, _)) = patrol_spot(&mut rng, zone, 200.0, |x, _| x < 1000.0) {
                assert!(x >= 1000.0, "sol infranchissable évité");
                libres += 1;
            }
        }
        assert!(libres > 0, "au moins une destination réellement trouvée");
    }

    #[test]
    fn preference_de_cible() {
        // 100 dégâts d'un orc guerrier contre 90 d'un mage humain haï à 120 % (race) et 125 % (classe) : le mage.
        assert_eq!(heaviest(&[(100, 1.0, 1), (90, 1.5, 2)]), Some(2));
        assert_eq!(heaviest(&[(100, 1.0, 1), (60, 1.5, 2)]), Some(1));
        assert_eq!(heaviest(&[]), None);
    }
}
