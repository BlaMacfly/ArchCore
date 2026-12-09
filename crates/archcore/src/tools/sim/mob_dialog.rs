//! `archcore sim mobdialog` : répliques des monstres (`world/mob_dialog.rs`, mobdialog.txt).
//!
//! Table gardée par l'import : les 20 groupes de la table de Webzen, sans les groupes ajoutés par Archonia (21 à 26).
//! `/mobdialog` (MJ) : mêmes comptes que la table. Taux porté à 1000 % (toutes les probabilités de la table à 1), le
//! MJ se rend aux Gobelins éclaireurs : un monstre en vue dit une réplique de repos (discussion type 0, champ 1 = son
//! CID, texte de son groupe, dans une langue connue). `/mobdialog <moment>` pour les sept moments : le monstre nommé
//! par la réponse a dit, avant elle, une réplique de ce moment. Combat (niveau du gobelin + 2) : le gobelin le
//! plus proche, frappé, prend le MJ pour cible et le dit ; ses 10 s de silence passées, le MJ quitte son invincibilité
//! (l'IA ne frappe pas un joueur invincible) jusqu'à la réplique suivante du gobelin, une réplique de coup attendue ; le
//! gobelin meurt ensuite et le dit. Fin, même après un échec :
//! taux de la règle du serveur, niveau, invincibilité et position d'origine.

use super::{enter_world, step, InWorld, Recv};
use crate::db::col;
use crate::world::mob_dialog::{parse, Group, Moment, TABLE};
use archcore_net::schema::{self, chat_type, mini};
use archcore_net::{decode_mini, Fields};
use std::collections::{HashMap, HashSet};

/// Gobelin éclaireur (groupe 1).
const SCOUT: u32 = 68;
const MONSTER_CID_BASE: i64 = crate::world::monsters::MONSTER_CID_BASE as i64;

fn say(w: &InWorld, text: &str) -> Fields {
    let ch = &schema::CHATTING;
    Fields::new(ch).with(0, 0).with(1, w.cid).with(2, chat_type::NORMAL).with(6, crate::tools::to_cp1252(text))
}

fn chat_text(q: &Recv) -> Option<String> {
    (q.ptype == schema::CHATTING.id).then(|| q.fields().text(6)).flatten()
}

/// Réponse d'une commande MJ (type 7), pas une réplique de monstre.
fn reply(q: &Recv, expect: &str) -> bool {
    q.int(2) == Some(chat_type::WHOLE_WORLD) && chat_text(q).is_some_and(|t| t.contains(expect))
}

/// Réplique d'un monstre : (CID, nom, texte).
fn speech(q: &Recv) -> Option<(i64, String, String)> {
    if q.ptype != schema::CHATTING.id || q.int(2) != Some(chat_type::NORMAL) {
        return None;
    }
    let cid = q.int(1).filter(|c| *c >= MONSTER_CID_BASE)?;
    Some((cid, q.fields().text(4).unwrap_or_default(), chat_text(q)?))
}

/// Vue d'une créature (0x42 op 1) : (CID, TID).
fn view_of(q: &Recv) -> Option<(i64, u32)> {
    if !q.is(&schema::OPT_VIEW, Some(1)) {
        return None;
    }
    let v = decode_mini(&mini::OPT_VIEW_CHAR, q.fields().bytes(1)?).ok()?;
    Some((v.int(0)?, v.int(1)? as u32))
}

/// Commande MJ et sa réponse ; les vues et les répliques reçues en attendant sont relevées.
async fn gm(w: &mut InWorld, text: &str, expect: &str, seen: &mut Seen) -> anyhow::Result<String> {
    w.world.send(&schema::CHATTING, say(w, text)).await?;
    loop {
        let q = w.world.expect_where(|q| reply(q, expect) || view_of(q).is_some() || speech(q).is_some(), 8000, text).await?;
        if reply(&q, expect) {
            return Ok(chat_text(&q).unwrap_or_default());
        }
        seen.note(&q);
    }
}

/// Monstres vus (CID → TID) et répliques reçues, dans l'ordre.
#[derive(Default)]
struct Seen {
    tids: HashMap<i64, u32>,
    speeches: Vec<(i64, String, String)>,
    /// Le MJ est mort pendant le combat : il ressuscite avant la remise en état.
    gm_dead: bool,
}

impl Seen {
    fn note(&mut self, q: &Recv) {
        if let Some((cid, tid)) = view_of(q) {
            self.tids.insert(cid, tid);
        }
        if let Some(s) = speech(q) {
            self.speeches.push(s);
        }
    }
}

/// Textes admis d'un moment d'un groupe : l'anglais de la table et ses traductions.
fn allowed(g: &Group, m: Moment, tr: &HashMap<u32, Vec<String>>) -> HashSet<String> {
    g.lines(m).iter().flat_map(|l| std::iter::once(l.text.clone()).chain(tr.get(&l.id).cloned().unwrap_or_default())).map(|t| t.trim().to_string()).collect()
}

/// « Nom (TID n, CID 0x…, moment) : « texte » » → (TID, CID, texte).
fn forced_line(line: &str) -> Option<(u32, i64, String)> {
    let inside = line.split_once(" (TID ")?.1;
    let tid = inside.split(',').next()?.trim().parse().ok()?;
    let cid = i64::from_str_radix(inside.split_once("CID 0x")?.1.split(',').next()?.trim(), 16).ok()?;
    let text = line.split_once(" : « ")?.1.strip_suffix(" »")?.to_string();
    Some((tid, cid, text))
}

pub async fn run(gm_user: &str, gm_pass: &str, gm_name: &str) -> anyhow::Result<()> {
    let cfg = crate::config::load()?;
    let db = crate::db::Databases::new(&cfg.database);

    step("table : mobdialog.txt gardé, groupes de Webzen seulement, traductions");
    let row = db.world.first("SELECT data FROM client_table WHERE row_idx = 0 AND name = ?", (TABLE,)).await?;
    let text = row.and_then(|r| serde_json::from_str::<String>(&col::<String>(&r, "data")).ok()).unwrap_or_default();
    let groups = parse(&text);
    anyhow::ensure!(groups.len() == 20, "{TABLE} : {} groupe(s) (20 attendus) ; lancer `archcore import … --webzen …`", groups.len());
    anyhow::ensure!(groups.iter().all(|g| g.id <= 20), "groupe d'Archonia gardé : {:?}", groups.iter().map(|g| g.id).filter(|i| *i > 20).collect::<Vec<_>>());
    let mut tr: HashMap<u32, Vec<String>> = HashMap::new();
    for r in db.world.rows("SELECT ref_id, text FROM localized_text WHERE kind = ?", (crate::world::mob_dialog::KIND,)).await? {
        tr.entry(col(&r, "ref_id")).or_default().push(col(&r, "text"));
    }
    let lines: usize = groups.iter().map(|g| Moment::ALL.iter().map(|m| g.lines(*m).len()).sum::<usize>()).sum();
    let spot = db.world.first("SELECT pos_x, pos_z, level FROM monster_spawn WHERE tid = ? AND count > 0 ORDER BY id LIMIT 1", (SCOUT,)).await?;
    let spot = spot.ok_or_else(|| anyhow::anyhow!("aucun point d'apparition du TID {SCOUT}"))?;
    let (sx, sz, scout_level): (f64, f64, i64) = (col(&spot, "pos_x"), col(&spot, "pos_z"), col(&spot, "level"));
    db.close().await;
    println!("  ✓ {} groupes, {lines} répliques, {} traduite(s) ; gobelins éclaireurs (niveau {scout_level}) en {sx:.0},{sz:.0}", groups.len(), tr.len());
    step("/mobdialog : comptes de la table");
    let mut g = enter_world(&cfg, gm_user, gm_pass, gm_name, "G-").await?;
    let (home, level) = (g.start, g.level);
    let mut seen = Seen::default();
    let state = gm(&mut g, "/mobdialog", "Répliques des monstres", &mut seen).await?;
    anyhow::ensure!(state.contains(&format!("{} groupe(s)", groups.len())) && state.contains(&format!("{lines} réplique(s)")), "réponse : {state}");
    println!("  ✓ {}", state.lines().next().unwrap_or_default());

    step("taux 1000 % ; le MJ (invincible) se rend aux gobelins : réplique de repos");
    let set = gm(&mut g, "/mobdialog taux 1000", "1000 %", &mut seen).await?;
    // Taux d'origine : la règle du serveur (un essai interrompu a pu laisser un autre taux en mémoire).
    let rule: u32 = set.split_once("règle du serveur : ").and_then(|(_, r)| r.split(' ').next()?.parse().ok()).ok_or_else(|| anyhow::anyhow!("règle illisible : {set}"))?;
    let result = trial(&mut g, &mut seen, &groups, &tr, (sx, sz, scout_level)).await;

    step("fin : taux de la règle, niveau, invincibilité et position d'origine");
    if seen.gm_dead {
        let c = &schema::CHARACTER;
        g.world.send(c, Fields::new(c).with(0, 9).with(1, g.cid)).await?;
        g.world.expect_where(|q| q.is(c, Some(1)) && q.int(1) == Some(g.cid as i64) && q.int(11) == Some(0), 5000, "résurrection du MJ").await?;
    }
    gm(&mut g, &format!("/mobdialog taux {rule}"), &format!("{rule} %"), &mut seen).await?;
    gm(&mut g, &format!("/level {level}"), "maintenant niveau", &mut seen).await?;
    gm(&mut g, "/invincible 0", "Invincibilité désactivée", &mut seen).await?;
    gm(&mut g, &format!("/move {},{}", home.x.round(), home.z.round()), "Téléporté", &mut seen).await?;
    result?;
    println!("✓ répliques des monstres : table EP8, repos, sept moments forcés, cible, coup et mort en combat");
    Ok(())
}

/// Partie en jeu : repos, moments forcés, combat. Le MJ est remis en état par l'appelant, même en cas d'échec.
async fn trial(g: &mut InWorld, seen: &mut Seen, groups: &[Group], tr: &HashMap<u32, Vec<String>>, (sx, sz, scout_level): (f64, f64, i64)) -> anyhow::Result<()> {
    let group_of = |tid: u32| groups.iter().find(|g| g.tids.contains(&tid));
    gm(g, "/invincible 1", "Invincibilité activée", seen).await?;
    gm(g, &format!("/move {sx:.0},{sz:.0}"), "Téléporté", seen).await?;
    let idle = |seen: &Seen, s: &(i64, String, String)| {
        seen.tids.get(&s.0).and_then(|t| group_of(*t)).is_some_and(|gr| allowed(gr, Moment::Idle, tr).contains(s.2.trim()))
    };
    let started = std::time::Instant::now();
    let said = loop {
        if let Some(s) = seen.speeches.iter().find(|s| idle(seen, s)) {
            break s.clone();
        }
        anyhow::ensure!(started.elapsed().as_secs() < 45, "aucune réplique de repos en 45 s ({} monstre(s) en vue, répliques : {:?})", seen.tids.len(), seen.speeches);
        if let Ok(q) = g.world.expect_where(|q| view_of(q).is_some() || speech(q).is_some(), 3000, "").await {
            seen.note(&q);
        }
    };
    anyhow::ensure!(!said.1.is_empty(), "réplique sans nom de monstre");
    println!("  ✓ {} ({:#x}, TID {}) : « {} » après {:.0} s", said.1, said.0, seen.tids[&said.0], said.2, started.elapsed().as_secs_f64());

    step("/mobdialog <moment> : le monstre nommé par la réponse a dit une réplique de ce moment");
    // Le plus proche des gobelins éclaireurs nommés : la proie du combat.
    let mut nearest = None;
    for m in Moment::ALL {
        let before = seen.speeches.len();
        let line = gm(g, &format!("/mobdialog {}", m.key()), "(TID ", seen).await?;
        let (tid, cid, text) = forced_line(&line).ok_or_else(|| anyhow::anyhow!("réponse illisible : {line}"))?;
        let gr = group_of(tid).ok_or_else(|| anyhow::anyhow!("TID {tid} sans groupe"))?;
        anyhow::ensure!(allowed(gr, m, tr).contains(text.trim()), "{} : « {text} » n'est pas une réplique de ce moment (groupe {})", m.label(), gr.id);
        anyhow::ensure!(seen.speeches[before..].iter().any(|s| s.0 == cid && s.2.trim() == text.trim()), "{} : réplique de {cid:#x} non reçue avant la réponse", m.label());
        if tid == SCOUT {
            nearest.get_or_insert(cid);
        }
        println!("  ✓ {} : {line}", m.label());
    }

    step(&format!("combat (niveau {}) : le gobelin frappé dit sa cible, frappe le MJ sans invincibilité et le dit, meurt et le dit", scout_level + 2));
    gm(g, &format!("/level {}", scout_level + 2), "maintenant niveau", seen).await?;
    let prey = nearest.ok_or_else(|| anyhow::anyhow!("aucun gobelin éclaireur nommé par /mobdialog"))?;
    let scout = group_of(SCOUT).unwrap();
    let act = &schema::OPT_CHAR_ACTION;
    // Une action suffit : le serveur enchaîne les coups jusqu'à la mort de la cible.
    g.world.send(act, Fields::new(act).with(0, g.cid).with(1, prey as u32).with(6, 1)).await?;
    let c = &schema::CHARACTER;
    let (mut targeted, mut exposed, mut struck, mut died, mut dead, mut others) = (false, false, false, false, false, 0);
    let (lines_of, mut read) = (|m: Moment| allowed(scout, m, tr), seen.speeches.len());
    let started = std::time::Instant::now();
    // Dernière réplique du gobelin (silence des moments répétés) et dernier signe du combat.
    let (mut last_line, mut last_news) = (started, started);
    let me = g.cid as i64;
    let died_now = |q: &Recv, cid: i64| q.is(c, Some(1)) && q.int(1) == Some(cid) && q.int(11) == Some(2);
    while !(dead && died) {
        anyhow::ensure!(started.elapsed().as_secs() < 120, "combat inachevé en 120 s : cible dite {targeted}, coup dit {struck}, mort {dead}, mort dite {died}");
        // Répliques du gobelin relevées pendant une commande MJ, sinon la suivante.
        let mut heard: Vec<String> = seen.speeches[read..].iter().filter(|s| s.0 == prey).map(|s| s.2.trim().to_string()).collect();
        read = seen.speeches.len();
        if heard.is_empty() {
            let Ok(q) = g.world.expect_where(|q| speech(q).is_some_and(|s| s.0 == prey) || died_now(q, prey) || died_now(q, me), 2000, "").await else {
                if targeted && !struck && !exposed && last_line.elapsed().as_millis() > 11_000 {
                    // Silence passé : le gobelin frappe et le dit dès que le MJ n'est plus invincible.
                    exposed = true;
                    gm(g, "/invincible 0", "Invincibilité désactivée", seen).await?;
                } else if last_news.elapsed().as_secs() > 15 {
                    // Le MJ relance son attaque (cible perdue).
                    last_news = std::time::Instant::now();
                    g.world.send(act, Fields::new(act).with(0, g.cid).with(1, prey as u32).with(6, 1)).await?;
                }
                continue;
            };
            last_news = std::time::Instant::now();
            if died_now(&q, me) {
                seen.gm_dead = true;
                anyhow::bail!("le MJ meurt sans invincibilité avant la réplique de coup du gobelin");
            }
            if died_now(&q, prey) {
                dead = true;
                continue;
            }
            heard.push(speech(&q).unwrap().2.trim().to_string());
        }
        for text in heard {
            last_line = std::time::Instant::now();
            if !dead && !targeted && lines_of(Moment::Target).contains(&text) {
                targeted = true;
            } else if dead && lines_of(Moment::Die).contains(&text) {
                died = true;
            } else {
                if exposed && !struck && lines_of(Moment::Attack).contains(&text) {
                    struck = true;
                } else {
                    others += 1;
                }
                if exposed {
                    // Réplique de coup dite, ou autre réplique qui relance le silence : le MJ redevient invincible.
                    exposed = false;
                    gm(g, "/invincible 1", "Invincibilité activée", seen).await?;
                }
            }
        }
    }
    anyhow::ensure!(targeted && struck, "le gobelin {prey:#x} n'a pas dit sa cible ({targeted}) ou son coup ({struck})");
    println!("  ✓ {prey:#x} : réplique de cible, de coup, {others} autre(s), mort puis réplique de mort en {:.0} s", started.elapsed().as_secs_f64());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reponse_forcee() {
        assert_eq!(
            forced_line("Goblin Scout (TID 68, CID 0x40001234, poursuite) : « Hahaha!! Coward!! »"),
            Some((68, 0x4000_1234, "Hahaha!! Coward!!".to_string()))
        );
        assert_eq!(forced_line("Téléporté en 1, 2."), None);
    }
}
