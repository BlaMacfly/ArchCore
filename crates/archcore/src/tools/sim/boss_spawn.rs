//! `archcore sim bossspawn` : boss errants (`world/boss_spawn.rs`, spawnbosstemplate.ini).
//!
//! Table gardée par l'import (6 boss, délais écrits dans `monster_spawn`). `/boss` (MJ) : chaque boss attend sa
//! première apparition dans son délai, ou vit à une position de sa table. `/boss spawn tiger` : annonce (type 10) au
//! MJ et à un autre joueur, boss en vie à une position de la table ; le MJ s'y rend (invincible) et voit le boss.
//! Second `/boss spawn tiger` sur le boss en vie : retiré de la vue (op 3), annoncé de nouveau, toujours à une position
//! de la table. Refus : groupe inconnu, action inconnue. Le MJ revient à son point de départ.

use super::{enter_world, step, InWorld, Recv};
use crate::db::col;
use crate::world::boss_spawn::{parse, BossTemplate, TABLE};
use archcore_net::schema::{self, chat_type, mini};
use archcore_net::{decode_mini, Fields, Vec3};
use std::collections::HashMap;

/// Groupe dont le scénario force l'apparition (Invader Tigerorus, 8 positions).
const GROUP: &str = "tiger";

fn say(w: &InWorld, text: &str) -> Fields {
    let ch = &schema::CHATTING;
    Fields::new(ch).with(0, 0).with(1, w.cid).with(2, chat_type::NORMAL).with(6, crate::tools::to_cp1252(text))
}

fn chat_text(q: &Recv) -> Option<String> {
    (q.ptype == schema::CHATTING.id).then(|| q.fields().text(6)).flatten()
}

/// Commande MJ et la première ligne de sa réponse qui contient `expect`.
async fn gm(w: &mut InWorld, text: &str, expect: &str) -> anyhow::Result<String> {
    w.world.send(&schema::CHATTING, say(w, text)).await?;
    let q = w.world.expect_where(|q| chat_text(q).is_some_and(|t| t.contains(expect)), 5000, text).await?;
    Ok(chat_text(&q).unwrap_or_default())
}

/// Annonce d'apparition (type 10).
async fn announcement(w: &mut InWorld, who: &str) -> anyhow::Result<String> {
    let q = w.world.expect_where(|q| chat_text(q).is_some_and(|t| t.contains("est apparu")), 8000, "annonce du boss").await?;
    anyhow::ensure!(q.int(2) == Some(chat_type::SYSTEM_LEVEL3), "annonce chez {who} : type {:?}", q.int(2));
    Ok(chat_text(&q).unwrap_or_default())
}

/// État d'un boss dans la réponse de `/boss`.
#[derive(Debug, PartialEq)]
enum State {
    Alive(f32, f32),
    Dead,
    Waiting(u64),
}

/// Ligne « groupe : nom (TID n) — état ».
fn state_line(line: &str) -> Option<(String, u32, State)> {
    let (group, rest) = line.split_once(" : ")?;
    let tid = rest.split_once("(TID ")?.1.split(')').next()?.trim().parse().ok()?;
    let what = rest.split_once(" — ")?.1;
    let state = if let Some(pos) = what.strip_prefix("en vie en ") {
        let (x, z) = pos.split_once(',')?;
        State::Alive(x.trim().parse().ok()?, z.trim().parse().ok()?)
    } else if let Some(m) = what.strip_prefix("apparition dans ") {
        State::Waiting(m.trim_end_matches(" min").trim().parse().ok()?)
    } else {
        State::Dead
    };
    Some((group.trim().to_string(), tid, state))
}

/// `/boss` : une ligne par boss errant.
async fn states(w: &mut InWorld, count: usize) -> anyhow::Result<HashMap<String, (u32, State)>> {
    w.world.send(&schema::CHATTING, say(w, "/boss")).await?;
    let mut out = HashMap::new();
    while out.len() < count {
        let q = w.world.expect_where(|q| chat_text(q).is_some_and(|t| t.contains("(TID ")), 5000, "ligne de /boss").await?;
        let line = chat_text(&q).unwrap_or_default();
        let (group, tid, state) = state_line(&line).ok_or_else(|| anyhow::anyhow!("ligne illisible : {line}"))?;
        out.insert(group, (tid, state));
    }
    Ok(out)
}

/// Position du boss du groupe, en vie et sur une position de sa table.
fn alive_at(states: &HashMap<String, (u32, State)>, t: &BossTemplate) -> anyhow::Result<(f32, f32)> {
    match states.get(&t.group) {
        Some((_, State::Alive(x, z))) if t.has(Vec3::new(*x, 0.0, *z)) => Ok((*x, *z)),
        other => anyhow::bail!("{} : {other:?} (attendu en vie à une position de la table)", t.group),
    }
}

/// Vue d'une créature (0x42 op 1) : (CID, TID, position).
fn view_of(q: &Recv) -> Option<(i64, i64, Vec3)> {
    if !q.is(&schema::OPT_VIEW, Some(1)) {
        return None;
    }
    let v = decode_mini(&mini::OPT_VIEW_CHAR, q.fields().bytes(1)?).ok()?;
    Some((v.int(0)?, v.int(1)?, v.vec3(8)?))
}

pub async fn run(gm_user: &str, gm_pass: &str, gm_name: &str, user: &str, pass: &str, char_name: &str) -> anyhow::Result<()> {
    let cfg = crate::config::load()?;
    let db = crate::db::Databases::new(&cfg.database);

    step("table : spawnbosstemplate.ini gardé, délais de la table dans monster_spawn");
    let row = db.world.first("SELECT data FROM client_table WHERE row_idx = 0 AND name = ?", (TABLE,)).await?;
    let text = row.and_then(|r| serde_json::from_str::<String>(&col::<String>(&r, "data")).ok()).unwrap_or_default();
    let templates = parse(&text);
    anyhow::ensure!(templates.len() == 6, "{TABLE} : {} boss (6 attendus) ; lancer `archcore import`", templates.len());
    for t in &templates {
        let r = db.world.first("SELECT respawn_sec, respawn_max_sec FROM monster_spawn WHERE group_name = ? AND count > 0", (t.group.clone(),)).await?;
        let r = r.ok_or_else(|| anyhow::anyhow!("{} : aucun point d'apparition", t.group))?;
        let (min, max): (i64, i64) = (col(&r, "respawn_sec"), col(&r, "respawn_max_sec"));
        anyhow::ensure!((min, max) == (t.min_sec, t.max_sec), "{} : délais {min}-{max} en base, {}-{} dans la table", t.group, t.min_sec, t.max_sec);
    }
    let positions: usize = templates.iter().map(|t| t.positions.len()).sum();
    println!("  ✓ {} boss, {positions} positions, délais de la table en base", templates.len());
    db.close().await;
    let tiger = templates.iter().find(|t| t.group == GROUP).ok_or_else(|| anyhow::anyhow!("groupe {GROUP} absent"))?;

    step("/boss : chaque boss attend dans son délai ou vit à une position de sa table");
    let mut g = enter_world(&cfg, gm_user, gm_pass, gm_name, "G-").await?;
    let home = g.start;
    let now = states(&mut g, templates.len()).await?;
    for t in &templates {
        match now.get(&t.group) {
            Some((_, State::Waiting(min))) => anyhow::ensure!(*min <= (t.max_sec as u64).div_ceil(60), "{} : apparition dans {min} min (au plus {} s)", t.group, t.max_sec),
            Some((_, State::Alive(..))) => {
                alive_at(&now, t)?;
            }
            Some((_, State::Dead)) => {}
            None => anyhow::bail!("{} absent de /boss", t.group),
        }
    }
    let line = |g: &str| now.get(g).map(|(tid, s)| format!("{g} {tid} {s:?}")).unwrap_or_default();
    println!("  ✓ {}", templates.iter().map(|t| line(&t.group)).collect::<Vec<_>>().join(" ; "));
    let tiger_tid = now[GROUP].0 as i64;

    step(&format!("/boss spawn {GROUP} : annonce au MJ et à {char_name}, boss en vie à une position de la table"));
    let mut a = enter_world(&cfg, user, pass, char_name, "A-").await?;
    gm(&mut g, &format!("/boss spawn {GROUP}"), "apparition demandée").await?;
    let text = announcement(&mut g, gm_name).await?;
    announcement(&mut a, char_name).await?;
    let (x, z) = alive_at(&states(&mut g, templates.len()).await?, tiger)?;
    println!("  ✓ « {text} » chez les deux joueurs ; {GROUP} en {x},{z}");

    step("le MJ (invincible) se rend auprès du boss : il le voit à cette position");
    gm(&mut g, "/invincible 1", "Invincibilité activée").await?;
    // Les vues arrivent avant la réponse de /move : relevées pendant l'attente.
    g.world.send(&schema::CHATTING, say(&g, &format!("/move {x},{z}"))).await?;
    let mut seen = None;
    loop {
        let q = g.world.expect_where(|q| view_of(q).is_some_and(|v| v.1 == tiger_tid) || chat_text(q).is_some_and(|t| t.contains("Téléporté")), 8000, "/move").await?;
        match view_of(&q) {
            Some(v) => seen = Some(v),
            None => break,
        }
    }
    if seen.is_none() {
        seen = view_of(&g.world.expect_where(|q| view_of(q).is_some_and(|v| v.1 == tiger_tid), 8000, "vue du boss").await?);
    }
    let (cid, _, pos) = seen.unwrap();
    anyhow::ensure!((pos.x - x).abs() < 1500.0 && (pos.z - z).abs() < 1500.0, "boss vu en {},{} (annoncé en {x},{z})", pos.x, pos.z);
    println!("  ✓ {cid:#x} (TID {tiger_tid}) vu en {:.0},{:.0}", pos.x, pos.z);

    step(&format!("/boss spawn {GROUP} sur le boss en vie : retiré de la vue, annoncé de nouveau"));
    // Le retrait (op 3) part avant la réponse de la commande.
    g.world.send(&schema::CHATTING, say(&g, &format!("/boss spawn {GROUP}"))).await?;
    let c = &schema::CHARACTER;
    let removed = |q: &Recv| q.is(c, Some(3)) && q.int(1) == Some(cid);
    let first = g.world.expect_where(|q| removed(q) || chat_text(q).is_some_and(|t| t.contains("apparition demandée")), 5000, "retrait du boss (op 3)").await?;
    anyhow::ensure!(removed(&first), "réponse de /boss spawn avant le retrait du boss : {:?}", chat_text(&first));
    g.world.expect_where(|q| chat_text(q).is_some_and(|t| t.contains("apparition demandée")), 5000, "réponse de /boss spawn").await?;
    announcement(&mut g, gm_name).await?;
    let (x2, z2) = alive_at(&states(&mut g, templates.len()).await?, tiger)?;
    println!("  ✓ op 3, annonce, {GROUP} en {x2},{z2}");

    step("refus : groupe inconnu, action inconnue");
    gm(&mut g, "/boss spawn dragon", "groupe inconnu").await?;
    gm(&mut g, "/boss tue", "action inconnue").await?;
    println!("  ✓ deux refus");

    step("fin : le MJ revient à son point de départ, invincibilité retirée");
    gm(&mut g, &format!("/move {},{}", home.x.round(), home.z.round()), "Téléporté").await?;
    gm(&mut g, "/invincible 0", "Invincibilité désactivée").await?;
    println!("✓ boss errants : table, délais, apparition forcée, annonce, positions de la table");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lignes_de_boss() {
        assert_eq!(state_line("tiger : Invader Tigerorus [CF FoP] (TID 1578) — en vie en -485785,-487301"), Some(("tiger".into(), 1578, State::Alive(-485785.0, -487301.0))));
        assert_eq!(state_line("lord : Vampire Prince (TID 724) — apparition dans 97 min"), Some(("lord".into(), 724, State::Waiting(97))));
        assert_eq!(state_line("big : Invader Commander (TID 428) — mort (cadavre au sol)"), Some(("big".into(), 428, State::Dead)));
        assert_eq!(state_line("Téléporté en 1, 2."), None);
    }
}
