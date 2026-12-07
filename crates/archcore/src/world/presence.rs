//! Présence des joueurs dans le monde : déplacement, visibilité mutuelle, sauvegarde de la position.
//!
//! Le déplacement est un paquet AGPMOPTIMIZEDCHARMOVE (0x40), drapeaux sur 1 octet :
//! 0 CID, 1 position actuelle, 2 destination, 3 cible suivie, 4 distance de suivi (u16),
//! 5 drapeaux de déplacement, 6 direction. Drapeaux (champ 5) : 0x04 arrêt, 0x01 direction, 0x08 synchro.
//! Visibilité : AGPMCHARACTER op 0 ajoute un personnage chez le client, op 2 le retire. PNJ, monstres et
//! objets au sol se voient dans les 3 × 3 secteurs autour du joueur (`sector.rs`).
//! Marche : le client n'envoie que sa destination ; le serveur avance lui-même le joueur à chaque tour (vitesse
//! de marche ou de course en dixièmes d'unité par seconde), l'arrête à destination et recalcule sa vue quand il
//! change de secteur. Le sol infranchissable n'arrête pas la marche : le client gère lui-même les obstacles,
//! et les tables de blocage arrêteraient le serveur là où le client passe.
//! Une position fournie par le client (champ 1) n'est acceptée que dans la limite de la vitesse permise ; sinon le
//! joueur est renvoyé à la position que le serveur suit (`anticheat.rs`).

use super::{character_add_packet, character_remove_packet, sector, send_nearby_npcs, Player, WorldCtx, WorldState};
use crate::{debug, info, warn};
use archcore_net::schema;
use archcore_net::{Fields, Packet, Vec3};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Drapeau « course » du déplacement.
const MOVE_FAST: i64 = 0x10;

pub mod move_flag {
    pub const STOP: i64 = 0x04;
    pub const SYNC: i64 = 0x08;
    /// Suivi d'un personnage (champs 3 cible et 4 distance).
    pub const FOLLOW: i64 = 0x40;
}

const SAVE_INTERVAL: Duration = Duration::from_secs(60);

/// Le joueur vient d'entrer en jeu : il voit les joueurs proches, et eux le voient.
pub fn enter(_ctx: &WorldCtx, st: &mut WorldState, sid: u32) {
    if let Some(p) = st.players.get_mut(&sid) {
        p.seen_players.clear();
        p.in_game = true;
    }
    refresh(st, sid);
}

/// Le joueur quitte le monde : on le retire chez les autres et on sauvegarde sa position.
pub async fn leave(ctx: &WorldCtx, st: &mut WorldState, sid: u32) -> anyhow::Result<()> {
    let Some(p) = st.players.get_mut(&sid) else { return Ok(()) };
    if !p.in_game {
        return Ok(());
    }
    if let Some(d) = p.dest {
        p.ch.set_pos(d);
    }
    info!("[world] #{sid} {} quitte le monde en {:.0}, {:.0} ({} déplacement(s))", p.ch.name, p.ch.pos_x, p.ch.pos_z, p.move_count);
    p.in_game = false;
    let cid = p.ch.id;
    for other in st.sids() {
        if other == sid {
            continue;
        }
        let o = st.players.get_mut(&other).unwrap();
        if o.seen_players.remove(&cid) {
            o.send_raw(character_remove_packet(cid));
        }
    }
    save(ctx, st, sid).await
}

/// Paquet de déplacement reçu du client (champs d'AGPMOPTIMIZEDCHARMOVE).
pub fn on_move(ctx: &WorldCtx, st: &mut WorldState, sid: u32, packet: &Fields) {
    let Some(p) = st.players.get_mut(&sid) else { return };
    if !p.in_game {
        return;
    }
    if let Some(cid) = packet.int(0).filter(|&c| c != 0) {
        if cid as u32 != p.ch.id {
            warn!("[world] #{sid} déplacement pour le CID {cid} refusé (joueur {})", p.ch.id);
            return;
        }
    }
    if p.dead {
        return;
    }
    // Position : celle que le serveur tient, la marche en cours avancée jusqu'à maintenant. Le vrai client ne
    // l'envoie pas ; si elle est fournie (simulateur, outils), elle la remplace, dans la limite de la vitesse
    // permise (anticheat.rs) : au-delà, tout le paquet est ignoré et le joueur renvoyé à la position suivie.
    let now = Instant::now();
    advance(p, now);
    // Étourdi, gelé, endormi ou immobilisé : la demande de marche est ignorée.
    if p.skills.status_sent & super::effects::status::NO_MOVE != 0 {
        debug!("[world] #{sid} {} : déplacement ignoré (immobilisé)", p.ch.name);
        return;
    }
    let tracked = p.ch.pos();
    let given = packet.vec3(1).filter(Vec3::is_finite);
    if let Some(g) = given {
        let speed = super::anticheat::move_speed(&p.factors);
        let checked = ctx.config.world.anticheat.enabled && p.gm_level == 0;
        if !checked {
            p.move_guard.reset(g, speed, now);
        } else if let Err(r) = p.move_guard.check(g, tracked, speed, now) {
            snap_back(ctx, st, sid, g, r);
            return;
        }
    }
    // Un déplacement demandé par le joueur interrompt son attaque, la compétence en préparation et la
    // course vers un portail.
    p.attack = None;
    p.skills.cast = None;
    // Demande au portail en attente : annulée chez le client aussi (AGPMEVENTTELEPORT op 2).
    if p.portal.take().is_some() {
        p.send_raw(super::portal::canceled_packet(p.ch.id));
    }
    let flags = packet.int(5).unwrap_or(0);
    let dest = packet.vec3(2).filter(Vec3::is_finite);
    let pos = given.unwrap_or_else(|| p.ch.pos());
    p.ch.set_pos(pos);
    p.view_pos = pos;
    p.dest = if flags & move_flag::STOP != 0 { None } else { dest };
    p.move_flags = flags;
    p.direction = packet.int(6).unwrap_or(0);
    p.follow_target = packet.int(3).unwrap_or(0);
    p.follow_distance = packet.int(4).unwrap_or(0);
    p.dirty = true;
    p.move_count += 1;
    if p.move_count == 1 {
        info!(
            "[world] #{sid} premier déplacement reçu de {} : position {}, destination {}, drapeaux 0x{flags:x}",
            p.ch.name,
            if given.is_some() { "fournie" } else { "absente" },
            if dest.is_some() { "fournie" } else { "absente" }
        );
    }
    match dest {
        Some(d) => debug!("[world] #{sid} {} → {:.0}, {:.0} (drapeaux 0x{flags:x}) depuis {:.0}, {:.0} (position suivie {:.0}, {:.0})", p.ch.name, d.x, d.z, pos.x, pos.z, tracked.x, tracked.z),
        None => debug!("[world] #{sid} {} → arrêt (drapeaux 0x{flags:x})", p.ch.name),
    }
    let cid = p.ch.id;
    let mv = move_fields(st, sid);
    for other in st.sids() {
        if other == sid {
            continue;
        }
        let o = &st.players[&other];
        if o.seen_players.contains(&cid) {
            o.send(&schema::OPT_CHAR_MOVE, mv.clone());
        }
    }
    let at = dest.unwrap_or(pos);
    // Section d'objets (ItemSection) de la destination : facteurs recalculés si elle change (equipment.rs).
    super::equipment::on_region_change(ctx, st, sid, pos, at);
    // Rattachement : celui de la position atteinte (`bind_here`), pas de la destination cliquée.
    bind_here(ctx, st, sid);
    refresh(st, sid);
    // Vue autour de la position actuelle, pas de la destination : la marche est suivie par `view_step`.
    send_nearby_npcs(ctx, st, sid, pos);
}

/// AGPMCHARACTER op 1 du client, déplacement en mini AGPMCHAR_MOVE au champ 5 (Archonia FUN_1404b78d0 et FUN_1404b8750,
/// aussi dans le client de Webzen) :
/// - suivi (bouton « Follow » du menu de personnage, `CharSetFollowTarget`) : drapeaux 0x40, champ 2 la cible, champ 3
///   la distance (500) ; le client l'envoie, immobile, chaque fois que la cible s'éloigne au-delà de 1,3 × la distance.
///   Le serveur le fait courir jusqu'à cette distance de la cible (point sur la ligne qui les joint), à lui et à ceux qui
///   le voient, avec la cible et la distance (règle déduite : le client n'avance pas de lui-même) ;
/// - arrêt (touches relâchées, terrain, action) : drapeaux 0x04, position au champ 0 ; le client s'est déjà arrêté.
pub fn on_character_move(ctx: &WorldCtx, st: &mut WorldState, sid: u32, packet: &Packet) {
    use archcore_net::schema::mini;
    let Some(m) = packet.bytes(5).and_then(|b| archcore_net::decode_mini(&mini::CHAR_MOVE, b).ok()) else { return };
    let flags = m.int(6).unwrap_or(0);
    let s = &schema::OPT_CHAR_MOVE;
    let mut f = Fields::new(s).with(0, packet.int(1).unwrap_or(0)).with(5, flags).with(6, m.int(7).unwrap_or(0));
    if let Some(pos) = m.vec3(0).filter(Vec3::is_finite) {
        f.set(1, pos);
    }
    let follow = flags & move_flag::FOLLOW != 0 && flags & move_flag::STOP == 0;
    if follow {
        let (target, distance) = (m.int(2).unwrap_or(0), m.int(3).unwrap_or(0).clamp(0, u16::MAX as i64));
        let Some(goal) = follow_goal(st, sid, target as u32, distance as f32) else { return };
        f = f.with(2, goal).with(3, target).with(4, distance);
    } else if let Some(dest) = m.vec3(1).filter(Vec3::is_finite) {
        f.set(2, dest);
    }
    on_move(ctx, st, sid, &f);
    // Suivi : le client attend sa marche du serveur.
    if follow && st.players.get(&sid).is_some_and(|p| p.follow_target != 0) {
        let fields = move_fields(st, sid);
        st.players[&sid].send(&schema::OPT_CHAR_MOVE, fields);
    }
}

/// Point où le joueur `sid` doit aller pour suivre `target` (joueur ou monstre qu'il voit) à `distance` : sur la ligne
/// qui les joint, à `distance` de la cible ; sa position s'il en est déjà assez près ; `None` sans cible valable.
fn follow_goal(st: &WorldState, sid: u32, target: u32, distance: f32) -> Option<Vec3> {
    let p = st.players.get(&sid)?;
    if target == 0 || target == p.ch.id {
        return None;
    }
    let to = match st.by_cid.get(&target).and_then(|s| st.players.get(s)) {
        Some(o) if p.seen_players.contains(&target) => o.ch.pos(),
        Some(_) => return None,
        None => st.monsters.get(target).filter(|_| p.seen_monsters.contains(&target)).map(|m| m.pos)?,
    };
    Some(follow_point(p.ch.pos(), to, distance))
}

/// Point à `distance` de `to` sur le segment qui va de `to` à `from` (`from` s'il en est déjà à `distance` ou moins).
pub fn follow_point(from: Vec3, to: Vec3, distance: f32) -> Vec3 {
    let (dx, dz) = (from.x - to.x, from.z - to.z);
    let d = (dx * dx + dz * dz).sqrt();
    if d <= distance || d == 0.0 {
        return from;
    }
    let k = distance / d;
    Vec3::new(to.x + dx * k, to.y, to.z + dz * k)
}

/// Position refusée par l'anti-triche : le joueur s'arrête à la position que le serveur suit, qui lui est renvoyée
/// comme une téléportation (0x40 arrêt synchronisé, AGPMCHARACTER op 1) ; ceux qui le voient le voient arrêté.
fn snap_back(ctx: &WorldCtx, st: &mut WorldState, sid: u32, given: Vec3, r: super::anticheat::Refused) {
    let Some(p) = st.players.get_mut(&sid) else { return };
    let pos = p.ch.pos();
    p.dest = None;
    p.dirty = true;
    let speed = super::anticheat::move_speed(&p.factors);
    let mv = &schema::OPT_CHAR_MOVE;
    p.send(mv, Fields::new(mv).with(0, p.ch.id).with(1, pos).with(2, pos).with(5, super::MOVE_STOP_SYNC).with(6, p.direction));
    let c = &schema::CHARACTER;
    p.send(c, Fields::new(c).with(0, 1).with(1, p.ch.id).with(5, crate::character::move_mini(crate::character::MoveMini { pos, dest: None, flags: super::MOVE_STOP_SYNC })));
    broadcast_move(st, sid);
    let what = super::anticheat::move_kind(&r);
    let details = format!(
        "{:.0} unités demandées, {:.0} permises (course {}, crédit plein {:.0}) : {:.0}, {:.0} → {:.0}, {:.0} ; renvoyé en {:.0}, {:.0}",
        r.distance, r.allowed, speed, r.full, pos.x, pos.z, given.x, given.z, pos.x, pos.z
    );
    super::anticheat::report(ctx, st, sid, what, &details);
}

/// Un pas de marche : `speed` en dixièmes d'unité par seconde, `dt` en secondes. Rend la nouvelle position
/// (hauteur inchangée en chemin) et vrai si la destination est atteinte.
pub fn step_toward(pos: Vec3, dest: Vec3, speed: f64, dt: f64) -> (Vec3, bool) {
    let (dx, dz) = ((dest.x - pos.x) as f64, (dest.z - pos.z) as f64);
    let total = (dx * dx + dz * dz).sqrt();
    let done = speed.max(0.0) * dt / 10.0;
    if total <= 0.0 || done >= total {
        return (dest, true);
    }
    (Vec3::new(pos.x + (done * dx / total) as f32, pos.y, pos.z + (done * dz / total) as f32), false)
}

/// Vitesse de la marche en cours (course ou marche), en dixièmes d'unité par seconde.
fn walk_speed(p: &super::Player) -> f64 {
    (if p.move_flags & MOVE_FAST != 0 { p.factors.status[9] } else { p.factors.status[8] }) as f64
}

/// Position du joueur à `now`, la marche en cours avancée jusque-là, sans toucher à la position suivie.
pub fn position_now(p: &super::Player, now: Instant) -> Vec3 {
    match p.dest.filter(|_| !p.dead) {
        Some(dest) => step_toward(p.ch.pos(), dest, walk_speed(p), now.saturating_duration_since(p.moved_at).as_secs_f64()).0,
        None => p.ch.pos(),
    }
}

/// Avance la marche d'un joueur jusqu'à `now` ; arrêt à destination.
fn advance(p: &mut super::Player, now: Instant) {
    let dt = now.saturating_duration_since(p.moved_at).as_secs_f64();
    p.moved_at = now;
    let Some(dest) = p.dest else { return };
    // Mort, étourdi, gelé, endormi ou immobilisé : il ne marche pas.
    if p.dead || p.skills.status_sent & super::effects::status::NO_MOVE != 0 {
        return;
    }
    let speed = walk_speed(p);
    let from = p.ch.pos();
    let (next, arrived) = step_toward(from, dest, speed, dt);
    p.ch.set_pos(next);
    // La marche du serveur consomme le crédit de distance des positions du client (anticheat.rs).
    p.move_guard.walked(super::anticheat::dist2d(from, next), super::anticheat::move_speed(&p.factors), now);
    if arrived {
        p.dest = None;
    }
}

/// Fait marcher les joueurs ; à chaque changement de secteur, leur vue est recalculée (PNJ, monstres, objets
/// au sol, joueurs).
pub fn move_step(ctx: &WorldCtx, st: &mut WorldState, now: Instant) {
    for sid in st.sids() {
        let Some(p) = st.players.get_mut(&sid) else { continue };
        if !p.in_game {
            continue;
        }
        if crate::probe::every_second(sid) {
            let (pos, dest) = (p.ch.pos(), p.dest);
            crate::probe::line(&format!(
                "POS #{sid} {} ({:.0}, {:.0}, {:.0}) secteur {:?} dest {} vus {} monstres, {} PNJ",
                p.ch.name,
                pos.x,
                pos.y,
                pos.z,
                sector::of(pos),
                dest.map(|d| format!("({:.0}, {:.0})", d.x, d.z)).unwrap_or_else(|| "-".into()),
                p.seen_monsters.len(),
                p.seen_npcs.len()
            ));
        }
        if p.dest.is_none() {
            p.moved_at = now;
            continue;
        }
        advance(p, now);
        // Région sûre traversée pendant la marche : nouveau rattachement.
        if let Some(region) = ctx.map.region(p.ch.pos_x, p.ch.pos_z).filter(|r| ctx.regions.is_safe(*r)) {
            p.bound_region = region;
        }
        let at = p.ch.pos();
        let changed = sector::of(at) != sector::of(p.view_pos);
        p.view_pos = at;
        if changed {
            debug!("[vue] #{sid} {} passe au secteur {:?} en {:.0}, {:.0}", p.ch.name, sector::of(at), at.x, at.z);
            send_nearby_npcs(ctx, st, sid, at);
            refresh(st, sid);
        }
    }
}

/// Rattachement à la région sûre où se trouve le joueur (marche, arrivée d'une téléportation), comme en entrant dans
/// une région sûre ; une région dangereuse ne le change pas.
pub fn bind_here(ctx: &WorldCtx, st: &mut WorldState, sid: u32) {
    let Some(p) = st.players.get_mut(&sid) else { return };
    if let Some(region) = ctx.map.region(p.ch.pos_x, p.ch.pos_z).filter(|r| ctx.regions.is_safe(*r)) {
        p.bound_region = region;
    }
}

/// Recalcule ce que voit `sid` et qui le voit : ajoute les joueurs entrés dans les secteurs voisins, retire
/// ceux qui en sont sortis. Symétrique.
pub fn refresh(st: &mut WorldState, sid: u32) {
    let Some(p) = st.players.get(&sid) else { return };
    if !p.in_game {
        return;
    }
    let me = p.view_pos;
    for other in st.sids() {
        if other == sid {
            continue;
        }
        let o = &st.players[&other];
        if !o.in_game {
            continue;
        }
        // Apparition dans les 3 × 3 secteurs, retrait au-delà des 5 × 5 (voir `sector.rs`).
        let (see, keep) = (sector::sees(me, o.view_pos), sector::keeps(me, o.view_pos));
        let (me_cid, o_cid) = (st.players[&sid].ch.id, o.ch.id);
        // Les membres d'un même groupe se voient à toute distance.
        let grouped = st.parties.same(me_cid, o_cid);
        let mine = grouped || if st.players[&sid].seen_players.contains(&o_cid) { keep } else { see };
        let theirs = grouped || if st.players[&other].seen_players.contains(&me_cid) { keep } else { see };
        set_visible(st, sid, other, mine);
        set_visible(st, other, sid, theirs);
    }
}

/// Rend `target` visible (ou non) pour `viewer`.
pub(super) fn set_visible(st: &mut WorldState, viewer: u32, target: u32, visible: bool) {
    let t = &st.players[&target];
    let tid = t.ch.id;
    let add = character_add_packet(t);
    let gear = super::equipment::view_packets(t);
    // Monture portée, ou Alcadia de l'ArchLord (op 6, archlord.rs).
    let ride = super::ride::view_packet(t).or_else(|| super::archlord::dragon_view(st, tid));
    let link = super::guild::view_packet(st, tid);
    // Métamorphose : op 11 après le personnage (TID d'origine) et son équipement (morph.rs).
    let morph = super::morph::view_packet(t);
    // Titre actif : op 9 d'AgpmTitle (titles.rs), le paquet personnage n'en portant aucun.
    let title = super::titles::view_packet(t);
    // Ses effets en cours (AGPMSKILL op 6).
    let buffs = super::skills::all_buffs(st, target, false);
    let has_dest = t.dest.is_some();
    let mv = if has_dest { Some(move_fields(st, target)) } else { None };
    let v = st.players.get_mut(&viewer).unwrap();
    if visible && v.seen_players.insert(tid) {
        v.send_raw(add);
        // Équipement porté, après le personnage auquel il se rattache.
        for g in gear {
            v.send_raw(g);
        }
        // Monture : le client la crée déjà en voyant l'objet sur un personnage marqué monté ; l'op 2 est sans risque.
        if let Some(r) = ride {
            v.send_raw(r);
        }
        // Guilde à laquelle il appartient.
        if let Some(l) = link {
            v.send_raw(l);
        }
        if let Some(m) = morph {
            v.send_raw(m);
        }
        if let Some(t) = title {
            v.send_raw(t);
        }
        if let Some(b) = buffs {
            v.send_raw(b);
        }
        if let Some(mv) = mv {
            v.send(&schema::OPT_CHAR_MOVE, mv);
        }
    } else if !visible && v.seen_players.remove(&tid) {
        v.send_raw(character_remove_packet(tid));
    }
}

/// Fait courir le joueur jusqu'à `dest` sur ordre du serveur (à lui et aux joueurs qui le voient).
pub fn run_to(st: &mut WorldState, sid: u32, dest: Vec3, now: Instant) {
    let Some(p) = st.players.get_mut(&sid) else { return };
    advance(p, now);
    p.dest = Some(dest);
    p.move_flags = super::combat::MOVE_FAST;
    p.moved_at = now;
    p.dirty = true;
    broadcast_move(st, sid);
}

/// Arrête le joueur là où il est (à lui et aux joueurs qui le voient).
pub fn stop(st: &mut WorldState, sid: u32) {
    let Some(p) = st.players.get_mut(&sid) else { return };
    advance(p, Instant::now());
    p.dest = None;
    p.dirty = true;
    broadcast_move(st, sid);
}

/// Lanceur figé au début de son incantation : Archonia arrête toujours le personnage avant de jouer le clip
/// (`FUN_14069d250`), et son client n'envoie pas d'arrêt (un ordre de déplacement annulerait l'incantation, voir
/// `on_move`). Position avancée jusqu'à `now`, destination et suivi effacés ; l'arrêt n'est diffusé qu'aux joueurs
/// qui le voient (le lanceur s'arrête de lui-même au paquet d'incantation, un arrêt reçu lui ferait renvoyer un STOP).
/// Rien à faire s'il ne marchait pas.
pub fn stop_for_cast(st: &mut WorldState, sid: u32, now: Instant) {
    let Some(p) = st.players.get_mut(&sid) else { return };
    advance(p, now);
    if p.dest.is_none() && p.follow_target == 0 {
        return;
    }
    p.dest = None;
    p.follow_target = 0;
    p.follow_distance = 0;
    p.dirty = true;
    let cid = p.ch.id;
    let fields = move_fields(st, sid);
    for (other, o) in &st.players {
        if *other != sid && o.seen_players.contains(&cid) {
            o.send(&schema::OPT_CHAR_MOVE, fields.clone());
        }
    }
}

fn broadcast_move(st: &WorldState, sid: u32) {
    let fields = move_fields(st, sid);
    let cid = st.players[&sid].ch.id;
    for (other, o) in &st.players {
        if *other == sid || o.seen_players.contains(&cid) {
            o.send(&schema::OPT_CHAR_MOVE, fields.clone());
        }
    }
}

/// Champs du paquet de déplacement d'un joueur, relayé aux autres.
pub fn move_fields(st: &WorldState, sid: u32) -> Fields {
    let p = &st.players[&sid];
    let pos = p.ch.pos();
    let s = &schema::OPT_CHAR_MOVE;
    let follow = p.follow_target != 0;
    Fields::new(s)
        .with(0, p.ch.id)
        .with(1, pos)
        .with(2, p.dest.unwrap_or(pos))
        .with_opt(3, follow.then_some(p.follow_target))
        .with_opt(4, follow.then_some(p.follow_distance))
        .with(5, if p.dest.is_some() { p.move_flags & !move_flag::STOP } else { move_flag::STOP | move_flag::SYNC })
        .with(6, p.direction)
}

/// PV, PM, PE, mort et rattachement d'un joueur, comme `Player::saved_points`.
pub fn points_key(p: &Player) -> (i32, i32, i32, bool, u16) {
    let f = &p.factors.point;
    (f[0], f[1], f[2], p.dead, p.bound_region)
}

/// Enregistre la position, les PV, PM et PE, l'état mort et la région de rattachement.
pub async fn save(ctx: &WorldCtx, st: &mut WorldState, sid: u32) -> anyhow::Result<()> {
    let Some(p) = st.players.get_mut(&sid) else { return Ok(()) };
    let key = points_key(p);
    let (hp, mp, sp, dead, bound) = key;
    ctx.db
        .characters
        .exec(
            "UPDATE characters SET pos_x = ?, pos_y = ?, pos_z = ?, hp = ?, mp = ?, sp = ?, dead = ?, bound_region = ? WHERE id = ?",
            (p.ch.pos_x, p.ch.pos_y, p.ch.pos_z, hp, mp, sp, dead as i64, bound as u32, p.ch.id),
        )
        .await?;
    p.dirty = false;
    p.saved_points = key;
    Ok(())
}

/// Enregistre les objets en cours d'utilisation du joueur s'ils ont changé (`consumables::in_use_to_save`).
pub async fn save_in_use(ctx: &WorldCtx, st: &mut WorldState, sid: u32) -> anyhow::Result<()> {
    let Some(p) = st.players.get_mut(&sid) else { return Ok(()) };
    let now = super::consumables::in_use_to_save(p);
    if now == p.inventory.saved_in_use {
        return Ok(());
    }
    super::items::Inventory::save_in_use(&ctx.db, p.ch.id, &now).await?;
    p.inventory.saved_in_use = now;
    Ok(())
}

/// Sauvegarde périodique des joueurs qui ont bougé ou dont les PV, PM, l'état ou le rattachement ont changé, et de
/// leurs objets en cours d'utilisation.
pub fn spawn_autosave(world: Arc<super::World>) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(SAVE_INTERVAL);
        tick.tick().await;
        loop {
            tick.tick().await;
            let mut st = world.state.lock().await;
            for sid in st.sids() {
                let p = &st.players[&sid];
                if p.in_game && (p.dirty || points_key(p) != p.saved_points) {
                    if let Err(e) = save(&world.ctx, &mut st, sid).await {
                        warn!("[world] sauvegarde des positions : {e:#}");
                    }
                }
                if st.players[&sid].in_game {
                    if let Err(e) = save_in_use(&world.ctx, &mut st, sid).await {
                        warn!("[world] sauvegarde des objets en cours d'utilisation : {e:#}");
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn point_de_suivi() {
        let to = Vec3::new(0.0, 50.0, 0.0);
        let p = follow_point(Vec3::new(1000.0, 0.0, 0.0), to, 500.0);
        assert_eq!((p.x, p.y, p.z), (500.0, 50.0, 0.0));
        let p = follow_point(Vec3::new(0.0, 0.0, -2000.0), to, 500.0);
        assert_eq!((p.x, p.z), (0.0, -500.0));
        let near = Vec3::new(300.0, 0.0, 0.0);
        assert_eq!(follow_point(near, to, 500.0).x, 300.0, "déjà assez près : il reste");
    }

    #[test]
    fn pas_de_marche() {
        let from = Vec3::new(0.0, 0.0, 0.0);
        let to = Vec3::new(3000.0, 10.0, 4000.0);
        // Course à 5000 (500 unités par seconde) : 2 s font 1000 unités sur 5000, hauteur inchangée en chemin.
        assert_eq!(step_toward(from, to, 5000.0, 2.0), (Vec3::new(600.0, 0.0, 800.0), false));
        assert_eq!(step_toward(from, to, 5000.0, 20.0), (to, true), "arrivé");
        assert_eq!(step_toward(to, to, 5000.0, 0.1), (to, true), "déjà là");
    }
}
