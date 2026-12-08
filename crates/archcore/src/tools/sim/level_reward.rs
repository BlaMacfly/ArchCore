//! `archcore sim levelreward` : récompenses de niveau (`world/level_reward.rs`, leveluprewardtable.txt).
//!
//! Second (compte test2, personnage réservé à ce scénario) repart au niveau 1, sans palier reçu, sans objets ni
//! courriers, l'inventaire rempli de papier à lettre. À l'entrée : palier 1, objets Cash dans l'inventaire Cash, les
//! autres par courrier (expéditeur sans personnage). Une case libérée, l'armure du palier (sockets et date de la
//! table) est récupérée du courrier puis portée ; reconnexion avec sa date passée : retirée de l'équipement. Le MJ
//! (GmTest) passe Second au niveau 10 (`/level`, palier 10) puis lui donne l'expérience des niveaux 10 à 19 (`/exp`,
//! palier 20) : objets dans l'inventaire. Une dernière reconnexion ne donne rien de plus.

use super::{enter_world, step, InWorld, Recv};
use crate::db::col;
use crate::world::level_reward::{piles, LevelRewards, RewardLine};
use archcore_net::schema::{self, chat_type, mail_op, mini};
use archcore_net::{build_mini, decode_mini, Fields};
use std::collections::BTreeSet;
use std::time::Duration;

/// Papier à lettre : remplit l'inventaire (pile à part par case).
const FILLER: u32 = 3601;
/// Statuts AGPMITEM : inventaire, équipement, inventaire Cash.
const INVENTORY: i64 = 2;
const EQUIP: i64 = 3;
const CASH: i64 = 51;
/// Expérience du niveau 10 au niveau 20 (level_exp du monde : `exp` pour passer le niveau `level`).
const EXP_10_TO_20: &str = "SELECT CAST(SUM(exp) AS SIGNED) AS exp FROM level_exp WHERE level BETWEEN 10 AND 19";

fn say(w: &InWorld, text: &str) -> Fields {
    let ch = &schema::CHATTING;
    Fields::new(ch).with(0, 0).with(1, w.cid).with(2, chat_type::NORMAL).with(6, crate::tools::to_cp1252(text))
}

fn chat_text(q: &Recv) -> Option<String> {
    (q.ptype == schema::CHATTING.id).then(|| q.fields().text(6)).flatten()
}

/// Commande MJ et sa réponse (message système).
async fn gm(w: &mut InWorld, text: &str, expect: &str) -> anyhow::Result<String> {
    w.world.send(&schema::CHATTING, say(w, text)).await?;
    let q = w.world.expect_where(|q| chat_text(q).is_some_and(|t| t.contains(expect)), 5000, text).await?;
    Ok(chat_text(&q).unwrap_or_default())
}

/// Nombres « N objet(s) » et « dont M par courrier » du message d'un palier.
fn counts(text: &str) -> (usize, usize) {
    let number = |s: &str| s.trim_start().chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0);
    let total = text.split_once(" : ").map(|(_, r)| number(r)).unwrap_or(0);
    let mailed = text.split_once("dont ").map(|(_, r)| number(r)).unwrap_or(0);
    (total, mailed)
}

/// Attend le message du palier, en relevant ce qui arrive avant : objets ajoutés (TID, statut, IID) et courriers
/// (identifiant, TID).
async fn milestone(w: &mut InWorld, level: i32) -> anyhow::Result<((usize, usize), Vec<(i64, i64, i64)>, Vec<(i64, i64)>)> {
    let (it, mb) = (&schema::ITEM, &schema::MAILBOX);
    let tag = format!("du niveau {level} :");
    let (mut items, mut mails) = (Vec::new(), Vec::new());
    loop {
        let q = w.world.expect_where(|q| q.is(it, Some(0)) || q.is(mb, Some(mail_op::ADD)) || chat_text(q).is_some_and(|t| t.contains(&tag)), 8000, &tag).await?;
        if q.is(it, Some(0)) {
            items.push((q.int(3).unwrap_or(0), q.int(1).unwrap_or(0), q.int(2).unwrap_or(0)));
        } else if q.is(mb, Some(mail_op::ADD)) {
            let m = decode_mini(&mini::MAIL, q.fields().bytes(2).unwrap_or_default())?;
            mails.push((m.int(0).unwrap_or(0), m.int(6).unwrap_or(0)));
        } else {
            return Ok((counts(&chat_text(&q).unwrap_or_default()), items, mails));
        }
    }
}

pub async fn run(gm_user: &str, gm_pass: &str, gm_name: &str, user: &str, pass: &str, char_name: &str) -> anyhow::Result<()> {
    let cfg = crate::config::load()?;
    let db = crate::db::Databases::new(&cfg.database);
    let (it, mb) = (&schema::ITEM, &schema::MAILBOX);
    let catalog = crate::world::items::ItemCatalog::load(&db).await?;
    let table = db.world.first("SELECT data FROM client_table WHERE row_idx = 0 AND name = 'leveluprewardtable.txt'", ()).await?;
    let text = table.and_then(|r| serde_json::from_str::<String>(&col::<String>(&r, "data")).ok()).unwrap_or_default();
    let (rewards, _) = LevelRewards::parse(&text, |tid| catalog.get(tid).is_some());
    anyhow::ensure!(!rewards.lines.is_empty(), "leveluprewardtable.txt absent du monde : lancer `archcore import`");
    let row = db.characters.first("SELECT id, template_id FROM characters WHERE name = ? AND deleted_at IS NULL", (char_name.to_string(),)).await?;
    let row = row.ok_or_else(|| anyhow::anyhow!("personnage {char_name} absent"))?;
    let (id, tid): (u32, u32) = (col(&row, "id"), col(&row, "template_id"));
    let templates = crate::character::Templates::load(&db).await?;
    let tpl = templates.get(tid).ok_or_else(|| anyhow::anyhow!("modèle {tid} inconnu"))?;
    let (race, class) = (tpl.race, tpl.class);
    let lines = |level: i32| rewards.for_character(level, race, class).into_iter().cloned().collect::<Vec<RewardLine>>();
    let pieces = |ls: &[RewardLine]| ls.iter().flat_map(|l| piles(&catalog, l)).collect::<Vec<_>>();

    step(&format!("préparation : {char_name} (race {race}, classe {class}) au niveau 1, sans palier ni objet, inventaire rempli"));
    db.characters.exec("UPDATE characters SET level = 1, exp = 0 WHERE id = ?", (id,)).await?;
    db.characters.exec("DELETE FROM character_level_reward WHERE character_id = ?", (id,)).await?;
    db.characters.exec("DELETE FROM mail WHERE recipient_id = ?", (id,)).await?;
    db.characters.exec("DELETE FROM character_items WHERE character_id = ?", (id,)).await?;
    let (l, r, c) = crate::world::items::INVENTORY;
    let values: Vec<String> = (0..l).flat_map(|a| (0..r).flat_map(move |b| (0..c).map(move |d| format!("({id}, {FILLER}, 0, {a}, {b}, {d}, 1)")))).collect();
    db.characters.exec(&format!("INSERT INTO character_items (character_id, template_id, status, layer, row_idx, col_idx, count) VALUES {}", values.join(", ")), ()).await?;

    step(&format!("entrée de {char_name} : palier 1, objets Cash rangés, les autres par courrier"));
    let first = lines(1);
    let want = pieces(&first);
    let (want_cash, want_mail) = (want.iter().filter(|p| p.1).count(), want.iter().filter(|p| !p.1).count());
    let mut w = enter_world(&cfg, user, pass, char_name, "").await?;
    let ((total, mailed), items, mails) = milestone(&mut w, 1).await?;
    anyhow::ensure!((total, mailed) == (want.len(), want_mail), "palier 1 : {total} objet(s) dont {mailed} par courrier, attendu {} dont {want_mail}", want.len());
    let cash_got = items.iter().filter(|i| i.1 == CASH).count();
    anyhow::ensure!(cash_got == want_cash && mails.len() == want_mail, "palier 1 : {cash_got} objet(s) Cash reçus, {} courrier(s) ; attendu {want_cash} et {want_mail}", mails.len());
    let senders = db.characters.first("SELECT COUNT(*) AS n FROM mail WHERE recipient_id = ? AND sender_id IS NULL AND sender_name = 'ArchCore'", (id,)).await?.map(|r| col::<i64>(&r, "n"));
    anyhow::ensure!(senders == Some(want_mail as i64), "courriers du serveur en base : {senders:?}");
    println!("  ✓ {total} objet(s) : {cash_got} dans l'inventaire Cash, {mailed} par courrier (expéditeur « ArchCore », sans personnage)");

    step("une case libérée : l'armure du palier récupérée du courrier (sockets, date de la table)");
    let armour = first.iter().find(|l| l.sockets > 0 && l.expire_secs > 0).cloned().ok_or_else(|| anyhow::anyhow!("palier 1 sans objet serti et daté pour race {race} classe {class}"))?;
    let filler = w.items.iter().find(|i| i.1 == i64::from(FILLER)).map(|i| i.0).ok_or_else(|| anyhow::anyhow!("papier à lettre absent à l'entrée"))?;
    w.world.send(it, Fields::new(it).with(0, 21).with(2, filler)).await?;
    w.world.expect_where(|q| q.is(it, Some(1)) && q.int(2) == Some(filler), 3000, "case libérée").await?;
    let mail_id = mails.iter().find(|m| m.1 == i64::from(armour.tid)).map(|m| m.0).ok_or_else(|| anyhow::anyhow!("courrier de l'objet {} absent", armour.tid))?;
    let m = &mini::MAIL;
    w.world.send(mb, Fields::new(mb).with(0, mail_op::ITEM_SAVE).with(1, w.cid).with(2, build_mini(m, &Fields::new(m).with(0, mail_id)))).await?;
    let got = w.world.expect_where(|q| q.is(it, Some(0)) && q.int(3) == Some(i64::from(armour.tid)), 3000, "armure récupérée").await?;
    anyhow::ensure!(got.int(1) == Some(INVENTORY), "armure rangée au statut {:?}", got.int(1));
    let iid = got.int(2).unwrap_or(0);
    let conv = w.world.expect_where(|q| q.is(&schema::ITEM_CONVERT, Some(0)) && q.int(2) == Some(iid), 3000, "sockets de l'armure").await?;
    anyhow::ensure!(conv.int(6) == Some(i64::from(armour.sockets)), "sockets : {:?}, attendu {}", conv.int(6), armour.sockets);
    let row = db.characters.first("SELECT expire_at, socket_tids, UNIX_TIMESTAMP() AS now FROM character_items WHERE id = ?", (iid,)).await?.ok_or_else(|| anyhow::anyhow!("armure absente en base"))?;
    let (expire_at, now): (i64, i64) = (col(&row, "expire_at"), col(&row, "now"));
    anyhow::ensure!((expire_at - now - armour.expire_secs).abs() < 120, "date de l'armure : {expire_at} (maintenant {now}, durée {})", armour.expire_secs);
    let filled = armour.filled.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
    anyhow::ensure!(col::<String>(&row, "socket_tids") == filled, "TID sertis : {:?}, attendu {filled}", col::<String>(&row, "socket_tids"));
    println!("  ✓ objet {} : {} socket(s) [{filled}], expire dans {} jour(s)", armour.tid, armour.sockets, armour.expire_secs / 86_400);
    w.world.send(it, Fields::new(it).with(0, 2).with(1, EQUIP).with(2, iid)).await?;
    w.world.expect_where(|q| q.is(it, Some(2)) && q.int(2) == Some(iid) && q.int(1) == Some(EQUIP), 3000, "armure portée").await?;
    println!("  ✓ armure portée");

    step("reconnexion avec la date passée : armure retirée de l'équipement");
    drop(w);
    tokio::time::sleep(Duration::from_millis(500)).await;
    db.characters.exec("UPDATE character_items SET expire_at = UNIX_TIMESTAMP() - 1 WHERE id = ?", (iid,)).await?;
    db.characters.exec("DELETE FROM character_items WHERE character_id = ? AND template_id = ?", (id, FILLER)).await?;
    let mut w = enter_world(&cfg, user, pass, char_name, "").await?;
    anyhow::ensure!(w.items.iter().any(|i| i.0 == iid && i.2 == EQUIP), "armure non portée à l'entrée");
    w.world.expect_where(|q| q.is(it, Some(1)) && q.int(2) == Some(iid), 15_000, "armure expirée (op 1)").await?;
    w.world.expect_where(|q| chat_text(q).is_some_and(|t| t.contains("expiration")), 3000, "message d'expiration").await?;
    let left = db.characters.first("SELECT id FROM character_items WHERE id = ?", (iid,)).await?;
    anyhow::ensure!(left.is_none(), "armure expirée encore en base");
    println!("  ✓ op 1 et message, ligne supprimée");

    step(&format!("{gm_name} : /level 10 {char_name} (palier 10), puis /exp jusqu'au niveau 20 (palier 20)"));
    let mut g = enter_world(&cfg, gm_user, gm_pass, gm_name, "").await?;
    gm(&mut g, &format!("/level 10 {char_name}"), "niveau 10").await?;
    let ((total, mailed), _, _) = milestone(&mut w, 10).await?;
    anyhow::ensure!((total, mailed) == (pieces(&lines(10)).len(), 0), "palier 10 : {total} objet(s) dont {mailed} par courrier");
    println!("  ✓ /level 10 : palier 10, {total} objet(s) dans l'inventaire");
    let need = db.world.first(EXP_10_TO_20, ()).await?.map(|r| col::<i64>(&r, "exp")).unwrap_or(0);
    let answer = gm(&mut g, &format!("/exp {need} {char_name}"), "niveau").await?;
    anyhow::ensure!(answer.contains("niveau 20"), "après /exp {need} : {answer}");
    let ((total, mailed), _, _) = milestone(&mut w, 20).await?;
    anyhow::ensure!((total, mailed) == (pieces(&lines(20)).len(), 0), "palier 20 : {total} objet(s) dont {mailed} par courrier");
    println!("  ✓ /exp {need} : niveau 20, palier 20 : {total} objet(s)");
    let got: BTreeSet<i32> = db.characters.rows("SELECT level FROM character_level_reward WHERE character_id = ?", (id,)).await?.iter().map(|r| col(r, "level")).collect();
    anyhow::ensure!(got == [1, 10, 20].into(), "paliers en base : {got:?}");
    for l in lines(10).iter().chain(lines(20).iter()) {
        let n = db.characters.first("SELECT COUNT(*) AS n FROM character_items WHERE character_id = ? AND template_id = ?", (id, l.tid)).await?.map(|r| col::<i64>(&r, "n"));
        anyhow::ensure!(n.unwrap_or(0) > 0, "objet {} du palier {} absent en base", l.tid, l.level);
    }
    println!("  ✓ paliers 1, 10 et 20 en base, objets présents");

    step("reconnexion : rien de plus");
    drop(w);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut w = enter_world(&cfg, user, pass, char_name, "").await?;
    let again = w.world.expect_where(|q| chat_text(q).is_some_and(|t| t.contains("du niveau")), 2500, "aucun palier").await;
    anyhow::ensure!(again.is_err(), "palier redonné à la reconnexion");
    println!("  ✓ aucun palier redonné");
    drop(g);
    db.close().await;
    println!("\nrécompenses de niveau : OK");
    Ok(())
}
