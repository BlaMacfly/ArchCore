//! Boss errants de l'épisode 8 (`spawnbosstemplate.ini` des tables du serveur d'origine, gardé dans `client_table`
//! par `archcore import`).
//!
//! ```text
//!   Table : une section par groupe d'apparition de spawndatatable.txt (IsBoss 1) : big, lord, servant, solo, squad,
//!     tiger ; Position=x:y:z (une ligne par position possible, 2 à 13), RespawnTimeMin et RespawnTimeMax (secondes),
//!     Announcements et SpawnDelayed (0 ou 1).
//!   Le serveur d'origine ne garde de cette table que sa structure (positions au hasard, délai entre deux bornes,
//!   annonces, apparition différée) ; le reste est un choix d'ArchCore :
//!     - à chaque apparition, le boss prend une position de la table au hasard (sa zone de promenade et son retour
//!       quand il abandonne la suivent) ;
//!     - délai de réapparition tiré entre les deux bornes (l'import les écrit aussi dans `monster_spawn`, à la place
//!       des délais de spawndatatable et de la fenêtre des boss d'Archonia) ;
//!     - SpawnDelayed : au démarrage du serveur, le boss attend un délai avant sa première apparition ;
//!     - Announcements : à son apparition, annonce (type 10) à tous les joueurs en jeu, avec le nom de la région dans
//!       la langue de chacun ; rien à sa mort.
//!   `/boss` (MJ 2) : état des boss errants ; `/boss spawn <groupe>` : apparition immédiate (un boss en vie reprend une
//!     autre position), annonce comprise.
//!   Règle `Rules.BossSpawn` (1) ; à 0, chaque boss reste au point de spawninstancetable.txt, apparaît au démarrage
//!     et n'est pas annoncé.
//! ```

use super::monsters::{Life, MonsterRegistry};
use super::{character_remove_packet, chat, WorldCtx, WorldState};
use crate::db::{col, Databases};
use crate::{info, warn};
use archcore_net::schema::chat_type;
use archcore_net::Vec3;
use rand::Rng;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Nom de la table dans `client_table`.
pub const TABLE: &str = "spawnbosstemplate.ini";
/// Écart toléré par `BossTemplate::has` (les positions de la table sont à des milliers d'unités les unes des autres).
pub const NEAR: f32 = 100.0;

/// Une section de la table.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BossTemplate {
    /// Groupe d'apparition (`GroupName` de spawndatatable.txt).
    pub group: String,
    pub positions: Vec<Vec3>,
    /// Délai de réapparition, en secondes.
    pub min_sec: i64,
    pub max_sec: i64,
    pub announce: bool,
    pub delayed: bool,
}

impl BossTemplate {
    /// Position tirée au hasard parmi celles de la table.
    pub fn pick(&self, rng: &mut impl Rng) -> Option<Vec3> {
        (!self.positions.is_empty()).then(|| self.positions[rng.gen_range(0..self.positions.len())])
    }

    /// Position proche (à `NEAR` unités près : le boss se promène autour de sa position) d'une position de la table.
    pub fn has(&self, pos: Vec3) -> bool {
        self.positions.iter().any(|p| (p.x - pos.x).abs() <= NEAR && (p.z - pos.z).abs() <= NEAR)
    }
}

/// Lit la table : sections `[groupe]`, clés `Position` (répétée), `RespawnTimeMin`, `RespawnTimeMax`,
/// `Announcements`, `SpawnDelayed` ; une section sans position est écartée.
pub fn parse(text: &str) -> Vec<BossTemplate> {
    let mut out: Vec<BossTemplate> = Vec::new();
    let mut cur: Option<BossTemplate> = None;
    let flush = |cur: &mut Option<BossTemplate>, out: &mut Vec<BossTemplate>| {
        if let Some(mut t) = cur.take().filter(|t| !t.positions.is_empty()) {
            t.max_sec = t.max_sec.max(t.min_sec);
            out.push(t);
        }
    };
    for line in text.lines() {
        let line = line.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            flush(&mut cur, &mut out);
            cur = Some(BossTemplate { group: name.trim().to_string(), ..Default::default() });
            continue;
        }
        let (Some(t), Some((key, value))) = (cur.as_mut(), line.split_once('=')) else { continue };
        let (key, value) = (key.trim(), value.trim());
        let int = || value.parse::<i64>().unwrap_or(0);
        match key {
            "Position" => {
                let c: Vec<f32> = value.split(':').filter_map(|v| v.trim().parse().ok()).collect();
                if c.len() == 3 {
                    t.positions.push(Vec3::new(c[0], c[1], c[2]));
                }
            }
            "RespawnTimeMin" => t.min_sec = int().max(0),
            "RespawnTimeMax" => t.max_sec = int().max(0),
            "Announcements" => t.announce = int() != 0,
            "SpawnDelayed" => t.delayed = int() != 0,
            _ => {}
        }
    }
    flush(&mut cur, &mut out);
    out
}

/// Boss errants du monde : modèles de la table et points d'apparition qui les suivent.
#[derive(Default)]
pub struct BossSpawns {
    pub templates: Vec<BossTemplate>,
    /// Point d'apparition (`monster_spawn.id`) → indice dans `templates`.
    pub by_spawn: HashMap<u32, usize>,
}

impl BossSpawns {
    pub async fn load(db: &Databases) -> Self {
        let mut s = BossSpawns::default();
        let text = match db.world.first("SELECT data FROM client_table WHERE name = ? AND row_idx = 0", (TABLE,)).await {
            Ok(Some(r)) => serde_json::from_str::<String>(&col::<String>(&r, "data")).unwrap_or_default(),
            Ok(None) => {
                info!("boss errants : {TABLE} absent (relancer `archcore import --server …`)");
                return s;
            }
            Err(e) => {
                warn!("boss errants : client_table non lue ({e:#})");
                return s;
            }
        };
        s.templates = parse(&text);
        match db.world.rows("SELECT id, group_name FROM monster_spawn WHERE count > 0", ()).await {
            Ok(rows) => {
                for r in &rows {
                    let group: String = col(r, "group_name");
                    if let Some(i) = s.templates.iter().position(|t| t.group == group) {
                        s.by_spawn.insert(col(r, "id"), i);
                    }
                }
            }
            Err(e) => warn!("boss errants : monster_spawn non lue ({e:#})"),
        }
        info!("boss errants : {} modèle(s), {} point(s) d'apparition", s.templates.len(), s.by_spawn.len());
        s
    }

    pub fn of_spawn(&self, spawn_id: u32) -> Option<&BossTemplate> {
        self.by_spawn.get(&spawn_id).map(|&i| &self.templates[i])
    }

    /// Au démarrage : délais de la table sur les boss suivis ; apparition différée, ou position tirée au hasard.
    pub fn on_start(&self, reg: &mut MonsterRegistry, now: Instant) {
        if !crate::config::rules().boss_spawn || self.by_spawn.is_empty() {
            return;
        }
        let mut rng = rand::thread_rng();
        let cids: Vec<u32> = reg.monsters.iter().filter(|m| self.by_spawn.contains_key(&m.spawn_id) && m.owner.is_none()).map(|m| m.cid).collect();
        let (mut waiting, mut placed) = (0, 0);
        for cid in cids {
            let Some(t) = reg.get(cid).and_then(|m| self.of_spawn(m.spawn_id)) else { continue };
            let t = t.clone();
            if let Some(m) = reg.get_mut(cid) {
                m.respawn_sec = t.min_sec;
                m.respawn_max_sec = t.max_sec;
            }
            if t.delayed {
                let delay = super::combat::respawn_delay(t.min_sec, t.max_sec, &mut rng);
                if let Some(m) = reg.get_mut(cid) {
                    m.life = Life::Gone { respawn_at: now + Duration::from_secs(delay as u64) };
                }
                reg.pending.insert(cid);
                waiting += 1;
            } else if let Some(pos) = t.pick(&mut rng) {
                place(reg, cid, pos);
                placed += 1;
            }
        }
        info!("boss errants : {waiting} en attente de leur première apparition, {placed} placé(s) au hasard");
    }
}

/// Pose un boss à une nouvelle position : position, retour et zone de promenade.
fn place(reg: &mut MonsterRegistry, cid: u32, pos: Vec3) {
    reg.relocate(cid, pos);
    if let Some(m) = reg.get_mut(cid) {
        m.home = pos;
        m.zone = pos;
    }
}

/// Réapparition d'un monstre (cycle de vie, `combat::life_step`) : un boss errant prend une position de la table au
/// hasard. Rend vrai s'il doit être annoncé une fois visible.
pub fn before_respawn(ctx: &WorldCtx, st: &mut WorldState, cid: u32) -> bool {
    if !crate::config::rules().boss_spawn {
        return false;
    }
    let Some(t) = st.monsters.get(cid).and_then(|m| ctx.boss_spawns.of_spawn(m.spawn_id)) else { return false };
    if let Some(pos) = t.pick(&mut rand::thread_rng()) {
        place(&mut st.monsters, cid, pos);
    }
    t.announce
}

/// Annonce d'apparition (type 10) à tous les joueurs en jeu, avec le nom de la région dans la langue de chacun.
pub fn announce(ctx: &WorldCtx, st: &WorldState, cid: u32) {
    let Some(m) = st.monsters.get(cid) else { return };
    let (tid, name, pos) = (m.tid, m.name.clone(), m.pos);
    let region = ctx.map.region(pos.x as f64, pos.z as f64);
    // Nom du boss et de la région dans la langue du joueur (locale.rs).
    let text = |lang: &str| {
        let name = ctx.locale.resolve(crate::locale::kind::MONSTER_NAME, tid, lang, &name);
        match region {
            Some(r) => format!("{name} est apparu : {}.", ctx.locale.region_name(r, lang)),
            None => format!("{name} est apparu."),
        }
    };
    for p in st.players.values().filter(|p| p.in_game) {
        p.send_raw(chat::chat_packet(chat_type::SYSTEM_LEVEL3, None, None, None, &text(&p.language)));
    }
    info!("[boss] {} ({:.0}, {:.0})", text(&ctx.config.world.language), pos.x, pos.z);
}

/// Réponse de `/boss` : une ligne par boss errant (groupe, nom, état, position ou temps restant).
pub fn describe(ctx: &WorldCtx, st: &WorldState, now: Instant) -> String {
    let mut lines = Vec::new();
    for m in st.monsters.monsters.iter().filter(|m| ctx.boss_spawns.by_spawn.contains_key(&m.spawn_id)) {
        let group = ctx.boss_spawns.of_spawn(m.spawn_id).map_or("", |t| t.group.as_str());
        let what = match m.life {
            Life::Alive => format!("en vie en {:.0},{:.0}", m.pos.x, m.pos.z),
            Life::Dead { .. } => "mort (cadavre au sol)".to_string(),
            Life::Gone { respawn_at } => format!("apparition dans {} min", respawn_at.saturating_duration_since(now).as_secs().div_ceil(60)),
        };
        lines.push(format!("{group} : {} (TID {}) — {what}", m.name, m.tid));
    }
    if lines.is_empty() {
        "Aucun boss errant (spawnbosstemplate.ini absent ou règle Rules.BossSpawn à 0).".into()
    } else {
        lines.join("\n")
    }
}

/// `/boss spawn <groupe>` : apparition au prochain tour du cycle de vie ; un boss en vie est d'abord retiré.
pub fn force(ctx: &WorldCtx, st: &mut WorldState, group: &str, now: Instant) -> Result<String, String> {
    let Some(i) = ctx.boss_spawns.templates.iter().position(|t| t.group.eq_ignore_ascii_case(group)) else {
        let known: Vec<&str> = ctx.boss_spawns.templates.iter().map(|t| t.group.as_str()).collect();
        return Err(format!("groupe inconnu : {group} ({})", known.join(", ")));
    };
    let spawns: Vec<u32> = ctx.boss_spawns.by_spawn.iter().filter(|e| *e.1 == i).map(|e| *e.0).collect();
    let cids: Vec<u32> = st.monsters.monsters.iter().filter(|m| spawns.contains(&m.spawn_id)).map(|m| m.cid).collect();
    let mut names = Vec::new();
    for cid in cids {
        let Some(m) = st.monsters.get_mut(cid) else { continue };
        if matches!(m.life, Life::Dead { .. }) {
            return Err(format!("{} : cadavre encore au sol", m.name));
        }
        names.push(m.name.clone());
        let was_alive = m.is_alive();
        m.life = Life::Gone { respawn_at: now };
        m.aggro.clear();
        m.target = None;
        st.monsters.pending.insert(cid);
        st.monsters.walking.remove(&cid);
        if was_alive {
            let gone = character_remove_packet(cid);
            for p in st.players.values_mut() {
                if p.seen_monsters.remove(&cid) {
                    p.send_raw(gone.clone());
                }
            }
        }
    }
    if names.is_empty() {
        return Err(format!("{group} : aucun monstre"));
    }
    Ok(format!("{} : apparition demandée.", names.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "[squad]\r\nAnnouncements=1\r\nSpawnDelayed=1\r\nPosition=-434559:22592:-430581\r\nPosition=-437844:22524:-438563\r\nRespawnTimeMin=1800\r\nRespawnTimeMax=2700\r\nEnumEnd=0\r\n[vide]\r\nRespawnTimeMin=10\r\n[lord]\r\nAnnouncements=0\r\nSpawnDelayed=0\r\nPosition=62014:12317:22255\r\nRespawnTimeMin=5400\r\nRespawnTimeMax=10\r\n";

    #[test]
    fn table() {
        let t = parse(TEXT);
        assert_eq!(t.len(), 2, "section sans position écartée");
        assert_eq!(t[0].group, "squad");
        assert_eq!(t[0].positions, vec![Vec3::new(-434559.0, 22592.0, -430581.0), Vec3::new(-437844.0, 22524.0, -438563.0)]);
        assert_eq!((t[0].min_sec, t[0].max_sec, t[0].announce, t[0].delayed), (1800, 2700, true, true));
        assert_eq!((t[1].group.as_str(), t[1].min_sec, t[1].max_sec, t[1].announce, t[1].delayed), ("lord", 5400, 5400, false, false), "borne haute relevée à la basse");
    }

    #[test]
    fn tirage() {
        let t = &parse(TEXT)[0];
        let mut rng = rand::thread_rng();
        let seen: std::collections::HashSet<i64> = (0..200).map(|_| t.pick(&mut rng).unwrap().x as i64).collect();
        assert_eq!(seen.len(), 2, "les deux positions sortent");
        assert!(t.has(Vec3::new(-437844.0, 0.0, -438563.0)) && !t.has(Vec3::new(0.0, 0.0, 0.0)));
        assert!(BossTemplate::default().pick(&mut rng).is_none());
        for _ in 0..50 {
            let d = super::super::combat::respawn_delay(t.min_sec, t.max_sec, &mut rng);
            assert!((1800..=2700).contains(&d));
        }
    }
}
