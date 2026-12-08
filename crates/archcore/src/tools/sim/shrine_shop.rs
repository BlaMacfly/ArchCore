//! `archcore sim shrineshop` : boutique des Shrines chez les PNJ « Event » des villes de race (couche de contenu
//! `202612081200_boutique_shrines.sql`).
//!
//! GmTest (compte MJ) : 241 500 points de charisme en base, Shrine Coins retirés. Au <Cien> Event (PNJ 519, Dragon
//! Scions) : liste 441, armures Amento des Dragon Scions prises dans 433 (race 4), élixirs 443, soit 16 objets dans cet
//! ordre. Lumen Karon (240 000 points, 120 pièces) avec 119 pièces : refus 11 ; avec 120 (deux piles) : achat, les deux
//! piles retirées (op 1) ; Elixir of Accuracy (1 500 points) : achat, charisme à 0 en base ; un second : refus 10. Au
//! <Anchorville> Event (516, humains) : listes 435, 436 et 443, soit 34 objets dans cet ordre.

use super::{enter_world, step, InWorld, Recv};
use archcore_net::schema::{self, chat_type, mini};
use archcore_net::{build_mini, decode_mini, Fields};

/// Sections de npc.ini des PNJ « Event » de Cien et d'Anchorville, leur position (x, z).
const CIEN_EVENT: (u32, f64, f64) = (519, -592_242.0, 335_917.0);
const ANCHORVILLE_EVENT: (u32, f64, f64) = (516, -476_255.0, -66_219.0);
const SHRINE_COIN: i64 = 53000;
const LUMEN_KARON: i64 = 53114;
const ELIXIR_OF_ACCURACY: i64 = 50131;
/// Résultats d'achat (AgcmEventNPCTrade op 2, champ 6).
const BUY_OK: i64 = 2;
const NOT_ENOUGH_CHARISMA: i64 = 10;
const NOT_ENOUGH_SHRINE_COIN: i64 = 11;

fn say(w: &InWorld, text: &str) -> Fields {
    let ch = &schema::CHATTING;
    Fields::new(ch).with(0, 0).with(1, w.cid).with(2, chat_type::NORMAL).with(6, crate::tools::to_cp1252(text))
}

/// Commande MJ et sa réponse (message système).
async fn gm(w: &mut InWorld, text: &str, expect: &str) -> anyhow::Result<()> {
    w.world.send(&schema::CHATTING, say(w, text)).await?;
    let ch = &schema::CHATTING;
    w.world.expect_where(|q| q.ptype == ch.id && q.fields().text(6).is_some_and(|t| t.contains(expect)), 5000, text).await?;
    Ok(())
}

fn trade_base(npc: u32) -> Vec<u8> {
    let eb = &mini::EVENT_BASE;
    build_mini(eb, &Fields::new(eb).with(0, 3).with(1, crate::world::npcs::NPC_CID_BASE + npc).with(3, 9))
}

/// Ouvre la boutique du PNJ : (IID, TID) des objets reçus, dans l'ordre.
async fn open_shop(w: &mut InWorld, npc: u32) -> anyhow::Result<Vec<(i64, i64)>> {
    let tr = &schema::EVENT_NPC_TRADE;
    w.world.send(tr, Fields::new(tr).with(0, trade_base(npc)).with(1, 0).with(2, w.cid)).await?;
    let mut items = Vec::new();
    loop {
        let p = w.world.expect_where(|p| p.is_trade(), 5000, "fin de liste (op 1)").await?;
        match p.fields().int(1) {
            Some(0) => items.push((p.fields().int(3).unwrap_or(0), decode_mini(&mini::NPC_TRADE_DETAIL, p.fields().bytes(4).unwrap_or_default())?.int(0).unwrap_or(0))),
            Some(1) => break,
            _ => {}
        }
    }
    Ok(items)
}

/// Achat d'un exemplaire : code du résultat, IID de l'objet reçu, IID retirés de l'inventaire (piles de pièces).
async fn buy(w: &mut InWorld, npc: u32, shop: &[(i64, i64)], tid: i64) -> anyhow::Result<(i64, Option<i64>, Vec<i64>)> {
    let (tr, d, it) = (&schema::EVENT_NPC_TRADE, &mini::NPC_TRADE_DETAIL, &schema::ITEM);
    let iid = shop.iter().find(|(_, t)| *t == tid).map(|(i, _)| *i).ok_or_else(|| anyhow::anyhow!("TID {tid} absent de la boutique"))?;
    w.world.send(tr, Fields::new(tr).with(0, trade_base(npc)).with(1, 2).with(2, w.cid).with(3, iid).with(4, build_mini(d, &Fields::new(d).with(2, 1)))).await?;
    let (mut got, mut removed) = (None, Vec::new());
    loop {
        let p = w.world.expect_where(|p| p.is(it, Some(0)) || p.is(it, Some(1)) || (p.is_trade() && p.fields().int(1) == Some(2)), 5000, "résultat d'achat").await?;
        if p.is(it, Some(0)) {
            got = got.or(p.int(2).filter(|_| p.int(3) == Some(tid)));
        } else if p.is(it, Some(1)) {
            removed.push(p.int(2).unwrap_or(0));
        } else {
            return Ok((p.int(6).unwrap_or(-1), got, removed));
        }
    }
}

/// Pièces ajoutées par `/additem` : IID de la nouvelle pile (op 0), s'il y en a une.
async fn add_coins(w: &mut InWorld, n: i64) -> anyhow::Result<Option<i64>> {
    let it = &schema::ITEM;
    w.world.send(&schema::CHATTING, say(w, &format!("/additem {SHRINE_COIN} {n}"))).await?;
    let mut pile = None;
    loop {
        let q = w.world.expect_where(|q| q.is(it, Some(0)) || (q.ptype == schema::CHATTING.id && q.fields().text(6).is_some_and(|t| t.contains("ajouté"))), 5000, "pièces ajoutées").await?;
        if q.ptype == schema::CHATTING.id {
            return Ok(pile);
        }
        if q.int(3) == Some(SHRINE_COIN) {
            pile = q.int(2);
        }
    }
}

pub async fn run(user: &str, pass: &str, char_name: &str) -> anyhow::Result<()> {
    let cfg = crate::config::load()?;
    let it = &schema::ITEM;
    step("préparation : 241 500 points de charisme, aucune Shrine Coin");
    let db = crate::db::Databases::new(&cfg.database);
    db.characters.exec("UPDATE characters SET charisma = 241500 WHERE name = ?", (char_name.to_string(),)).await?;
    db.characters
        .exec("DELETE FROM character_items WHERE template_id = ? AND character_id = (SELECT id FROM characters WHERE name = ?)", (SHRINE_COIN, char_name.to_string()))
        .await?;

    step(&format!("{char_name} entre en jeu, au <Cien> Event (Dragon Scions)"));
    let mut w = enter_world(&cfg, user, pass, char_name, "").await?;
    gm(&mut w, &format!("/move {},{}", CIEN_EVENT.1 + 200.0, CIEN_EVENT.2), "porté en").await?;
    let shop = open_shop(&mut w, CIEN_EVENT.0).await?;
    let tids: Vec<i64> = shop.iter().map(|(_, t)| *t).collect();
    let mut want = vec![53114, 53115];
    want.extend(53246..=53250);
    want.extend(50131..=50139);
    anyhow::ensure!(tids == want, "boutique de Cien : {tids:?}, attendu {want:?}");
    println!("  ✓ 16 objets : Lumen Karon et Xenon (441), armures Amento des Dragon Scions (433, race 4), élixirs (443)");

    step("Lumen Karon (240 000 points, 120 pièces) avec 119 pièces : refus 11");
    let mut piles = Vec::new();
    piles.extend(add_coins(&mut w, 99).await?);
    piles.extend(add_coins(&mut w, 20).await?);
    anyhow::ensure!(piles.len() == 2, "deux piles de pièces attendues : {piles:?}");
    let (code, got, _) = buy(&mut w, CIEN_EVENT.0, &shop, LUMEN_KARON).await?;
    anyhow::ensure!(code == NOT_ENOUGH_SHRINE_COIN && got.is_none(), "119 pièces : code {code}, objet {got:?}");
    println!("  ✓ code 11 (NPCTMSG_NotEnoughShrineCoin), rien de reçu");

    step("avec 120 pièces : achat, les deux piles retirées");
    add_coins(&mut w, 1).await?;
    let (code, karon, removed) = buy(&mut w, CIEN_EVENT.0, &shop, LUMEN_KARON).await?;
    anyhow::ensure!(code == BUY_OK && karon.is_some(), "120 pièces : code {code}, objet {karon:?}");
    anyhow::ensure!(piles.iter().all(|p| removed.contains(p)), "piles {piles:?}, retirées {removed:?}");
    println!("  ✓ code 2, Lumen Karon reçu (IID {:?}), piles {piles:?} retirées (op 1)", karon.unwrap_or(0));

    step("Elixir of Accuracy (1 500 points) : achat, puis refus 10");
    let (code, elixir, _) = buy(&mut w, CIEN_EVENT.0, &shop, ELIXIR_OF_ACCURACY).await?;
    anyhow::ensure!(code == BUY_OK && elixir.is_some(), "élixir : code {code}, objet {elixir:?}");
    let charisma = db.characters.first("SELECT charisma FROM characters WHERE name = ?", (char_name.to_string(),)).await?.map(|r| crate::db::col::<i64>(&r, "charisma"));
    anyhow::ensure!(charisma == Some(0), "charisme en base après les achats : {charisma:?} (0 attendu)");
    let (code, got, _) = buy(&mut w, CIEN_EVENT.0, &shop, ELIXIR_OF_ACCURACY).await?;
    anyhow::ensure!(code == NOT_ENOUGH_CHARISMA && got.is_none(), "sans charisme : code {code}, objet {got:?}");
    println!("  ✓ élixir reçu, charisme à 0 en base, second élixir : code 10 (NPCTMSG_NotEnoughCharisma)");
    for iid in [karon, elixir].into_iter().flatten() {
        w.world.send(it, Fields::new(it).with(0, 21).with(2, iid)).await?;
        w.world.expect_where(|q: &Recv| q.is(it, Some(1)) && q.int(2) == Some(iid), 3000, "objet détruit").await?;
    }

    step("<Anchorville> Event (humains)");
    gm(&mut w, &format!("/move {},{}", ANCHORVILLE_EVENT.1 + 200.0, ANCHORVILLE_EVENT.2), "porté en").await?;
    let tids: Vec<i64> = open_shop(&mut w, ANCHORVILLE_EVENT.0).await?.iter().map(|(_, t)| *t).collect();
    let mut want: Vec<i64> = (53101..=53109).collect();
    want.push(53116);
    want.extend(53201..=53215);
    want.extend(50131..=50139);
    anyhow::ensure!(tids == want, "boutique d'Anchorville : {tids:?}, attendu {want:?}");
    println!("  ✓ 34 objets : armes Lumen (435), armures Amento des humains (436), élixirs (443)");
    db.close().await;
    println!("\nboutique des Shrines : OK");
    Ok(())
}
