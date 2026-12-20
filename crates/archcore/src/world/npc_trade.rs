//! Boutiques des PNJ (AgcmEventNPCTrade, 0x32).
//!
//! ```text
//!   client → op 0 (événement au champ 0) : demande la liste. Le serveur envoie pour chaque objet un
//!            AGPMITEM op 0 (statut 10, propriétaire = PNJ, case de la boutique), puis un 0x32 op 0 avec
//!            son IID et son détail (prix unitaire, quantité, case) ; un 0x32 op 1 termine la liste.
//!   client → op 2 : achat de l'objet d'IID donné (quantité au champ 2 du détail, case visée aux champs 7-9)
//!            ← op 2, résultat 2 (réussi), 3 (pas assez d'argent), 4 (inventaire plein)…
//!   client → op 3 : vente de l'objet d'inventaire d'IID donné ← op 3, résultat 0 (réussi), 1 (trop d'argent)
//! ```
//! L'achat paie en plus la taxe de la région du joueur (`tax.rs`), qui va à la recette de la région ; la vente n'est pas
//! taxée.
//!
//! Prix d'achat, comme le calculent Archonia et le client Webzen de 2017 : partie entière de « NPC Price » × quantité
//! (`ItemData::buy_price`, prix gardé en centièmes car les flèches et les carreaux valent 0,1 pièce), plus la taxe sur
//! ce montant, le tout doublé pour un meurtrier. Une pile de 10 flèches coûte 1 pièce, de 1 000 en coûte 100 ; moins
//! de 10, rien. « PC Price » (revente) est entier pour le client : quantité × prix. `/merchant` (objet Merchant, `consumables.rs`) ouvre à distance la boutique du marchand le plus proche, valable
//! tant que le joueur reste à portée de l'endroit où il l'a ouverte.
//!
//! Boutique des Shrines (épisode 8) : un objet peut coûter en plus de l'or des points de charisme (« NPC Charisma
//! Price ») et des Shrine Coins (« NPC Shrine Coin », objets TID 53000, toutes les piles de l'inventaire comptées), le
//! tout multiplié par la quantité. Le client n'envoie aucun prix (fenêtre `UI_SHRINEITEM_BUY_CONFIRM` d'Archonia, qui
//! s'ouvre à tout achat) : le serveur relit le modèle. Contrôles dans l'ordre : charisme (résultat 10,
//! « NPCTMSG_NotEnoughCharisma »), pièces (11, « NPCTMSG_NotEnoughShrineCoin »), or (3), place (4) ; puis le charisme,
//! les pièces, l'or et l'objet sont enregistrés ensemble. Ni la taxe ni le doublement du meurtrier ne portent sur le
//! charisme et les pièces (choix d'ArchCore). Les monnaies d'Archonia (Archonium Coin, Siege Token, Bloodmark, résultats
//! 12 à 14) sont ignorées.
//!
//! Listes de la boutique des Shrines : seules les tables du serveur d'origine les ont (armes Lumen et Kaligo, armures
//! Amento, élixirs ; boutiques 432 à 443 sauf 442), sans aucun PNJ qui les tienne ; l'import les garde (`ep8.rs`). La
//! couche de contenu (`content/202612081200_boutique_shrines.sql`) les confie aux PNJ « Event » des quatre villes de
//! race (Anchorville, Golundo, Norine, Cien) : leur fonction 9 enchaîne plusieurs « Template » (listes dans l'ordre) et
//! « Race » ne garde que les objets que la race peut porter ou utiliser (`shop_entries`). Le client ne reçoit que le
//! premier modèle.

use super::items::{alloc_shop_iid, item_add, item_count, item_remove, item_status, ItemCatalog, ShopEntry, SHOP_GRID};
use super::npc_events::{in_range, range, resolve};
use super::npcs::event_function;
use super::{clamp_money, show_money, OpenShop, ShopItem, WorldCtx, WorldState, SAVE_MONEY};
use crate::{info, warn};
use archcore_net::schema::{self, mini};
use archcore_net::{build_mini, decode_mini, Fields, Packet};

pub mod trade_op {
    pub const ITEM: i64 = 0;
    pub const LIST_END: i64 = 1;
    pub const BUY: i64 = 2;
    pub const SELL: i64 = 3;
}

pub mod trade_result {
    pub const SELL_SUCCEEDED: i64 = 0;
    pub const SELL_EXCEED_MONEY: i64 = 1;
    pub const BUY_SUCCEEDED: i64 = 2;
    pub const BUY_NOT_ENOUGH_MONEY: i64 = 3;
    pub const BUY_FULL_INVENTORY: i64 = 4;
    pub const INVALID_ITEM: i64 = 5;
    pub const INVALID_COUNT: i64 = 6;
    /// Meurtrier de palier 2 ou plus : « Alert_NPCTrade_MurdererRejectBuyItem ».
    pub const NO_SELL_TO_MURDERER: i64 = 9;
    /// Boutique des Shrines : charisme ou Shrine Coins insuffisants (rappels 10 et 11 d'AgcmEventNPCTrade).
    pub const BUY_NOT_ENOUGH_CHARISMA: i64 = 10;
    pub const BUY_NOT_ENOUGH_SHRINE_COIN: i64 = 11;
}

/// Argent maximal dans l'inventaire.
pub const MAX_MONEY: i64 = 1_000_000_000;

/// Shrine Coin (« Arena Coin » dans Archonia) : objet d'ItemType 2 et de Type 6, monnaie de la boutique des Shrines.
pub const SHRINE_COIN: u32 = 53000;

/// Ce que coûte un achat : or (taxe comprise), points de charisme, Shrine Coins.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cost {
    pub gold: i64,
    pub charisma: i64,
    pub coins: i64,
}

impl Cost {
    /// Charisme et pièces de `count` exemplaires de l'objet ; l'or (`gold`, déjà taxé) est donné.
    pub fn of(data: &super::items::ItemData, count: i64, gold: i64) -> Self {
        Cost { gold, charisma: data.charisma_price.max(0) * count, coins: data.coin_price.max(0) * count }
    }

    /// Le joueur peut payer, sinon le résultat du refus : charisme (10), pièces (11), or (3), dans cet ordre.
    pub fn afford(&self, charisma: i64, coins: i64, money: i64) -> Result<(), i64> {
        if self.charisma > charisma {
            return Err(trade_result::BUY_NOT_ENOUGH_CHARISMA);
        }
        if self.coins > coins {
            return Err(trade_result::BUY_NOT_ENOUGH_SHRINE_COIN);
        }
        if self.gold > money {
            return Err(trade_result::BUY_NOT_ENOUGH_MONEY);
        }
        Ok(())
    }
}

/// Piles de Shrine Coins à entamer pour en payer `need` : (IID, quantité restante, 0 : pile retirée), dans l'ordre des
/// piles données. `None` si elles n'y suffisent pas.
pub fn coin_plan(piles: &[(u32, i64)], need: i64) -> Option<Vec<(u32, i64)>> {
    let mut left = need;
    let mut plan = Vec::new();
    for &(iid, count) in piles {
        if left <= 0 {
            break;
        }
        let taken = count.min(left);
        left -= taken;
        plan.push((iid, count - taken));
    }
    (left <= 0).then_some(plan)
}

pub async fn on_packet(ctx: &WorldCtx, st: &mut WorldState, sid: u32, p: &Packet) -> anyhow::Result<()> {
    // Sous métamorphose (sauf l'ArchLord) : pas de boutique, comme aucun dialogue de PNJ (morph.rs).
    if !st.players.contains_key(&sid) || super::morph::restricted(st, sid) {
        return Ok(());
    }
    match p.int(1).unwrap_or(-1) {
        trade_op::ITEM => open(ctx, st, sid, p),
        trade_op::BUY => buy(ctx, st, sid, p).await?,
        trade_op::SELL => sell(ctx, st, sid, p).await?,
        op => warn!("[boutique] #{sid} op {op} inattendu"),
    }
    Ok(())
}

/// Articles de la boutique d'un événement de PNJ : les listes de tous ses « Template », dans l'ordre (npc.ini n'en donne
/// qu'une ; la couche de contenu en enchaîne plusieurs) ; avec « Race », seulement les objets que cette race peut porter
/// ou utiliser (ceux sans restriction de race restent).
pub fn shop_entries<'a>(catalog: &'a ItemCatalog, event: &super::npcs::NpcEvent) -> Vec<&'a ShopEntry> {
    let race = event.param("Race").and_then(|v| v.trim().parse::<i64>().ok()).filter(|&r| r > 0);
    let fits = |tid: u32| {
        let Some(race) = race else { return true };
        let Some(d) = catalog.get(tid) else { return false };
        let admits = |races: &[i64]| races.is_empty() || races.contains(&race);
        d.equip.as_ref().is_none_or(|e| admits(&e.races)) && d.use_restrict.as_ref().is_none_or(|u| admits(&u.races))
    };
    shop_templates(event).into_iter().flat_map(|t| catalog.shop(t).iter()).filter(|e| fits(e.tid)).collect()
}

/// Modèles de liste (« Template ») d'un événement de boutique, dans l'ordre.
pub fn shop_templates(event: &super::npcs::NpcEvent) -> Vec<i64> {
    event.params.iter().filter(|(k, _)| k == "Template").filter_map(|(_, v)| v.trim().parse().ok()).collect()
}

/// Grille de la boutique pour le n-ième objet.
pub fn shop_grid(slot: i64) -> [i64; 3] {
    let (_, rows, cols) = SHOP_GRID;
    let per_layer = rows * cols;
    [slot / per_layer, (slot % per_layer) / cols, slot % cols]
}

fn open(ctx: &WorldCtx, st: &mut WorldState, sid: u32, p: &Packet) {
    let base = p.bytes(0).and_then(|b| decode_mini(&mini::EVENT_BASE, b).ok()).unwrap_or_else(|| Fields::new(&mini::EVENT_BASE));
    let found = resolve(&ctx.npcs, &base);
    let npc = found.map(|(n, _)| n);
    let event = npc.and_then(|n| n.events.iter().find(|e| e.function == event_function::NPC_TRADE));
    let (Some(npc), Some(event)) = (npc, event) else {
        warn!(
            "[boutique] #{sid} boutique inconnue (source {}, événement {})",
            base.int(1).map(|v| v.to_string()).unwrap_or("-".into()),
            base.int(2).map(|v| v.to_string()).unwrap_or("-".into())
        );
        return;
    };
    let player = st.players.get_mut(&sid).unwrap();
    if !in_range(npc, player, range::NPC_TRADE) {
        warn!("[boutique] #{sid} {} trop loin de {}", player.ch.name, npc.name);
        return;
    }
    send_shop(ctx, st, sid, npc, event, &base, None);
}

/// Ouvre à distance (`/merchant`, `consumables.rs`) la boutique du marchand `npc` : la même liste qu'auprès de lui,
/// valable tant que le joueur reste à portée de l'endroit où il l'a ouverte.
pub fn open_remote(ctx: &WorldCtx, st: &mut WorldState, sid: u32, npc: &super::npcs::Npc) {
    let Some(event) = npc.events.iter().find(|e| e.function == event_function::NPC_TRADE) else { return };
    let Some(player) = st.players.get(&sid) else { return };
    let at = super::presence::position_now(player, std::time::Instant::now());
    let base = Fields::new(&mini::EVENT_BASE).with(0, 3).with(1, npc.cid).with(2, event.event_id).with(3, event_function::NPC_TRADE);
    send_shop(ctx, st, sid, npc, event, &base, Some((at.x as f64, at.z as f64)));
}

/// Envoie la liste de la boutique de `npc` ; `remote_at` : ouverte à distance depuis cette position.
fn send_shop(ctx: &WorldCtx, st: &mut WorldState, sid: u32, npc: &super::npcs::Npc, event: &super::npcs::NpcEvent, base: &Fields, remote_at: Option<(f64, f64)>) {
    let template = shop_templates(event).iter().map(i64::to_string).collect::<Vec<_>>().join("+");
    let template = match event.param("Race") {
        Some(r) => format!("{template}, race {}", r.trim()),
        None => template,
    };
    // Une boutique déjà ouverte est retirée du client avant d'en envoyer une nouvelle copie.
    close(st, sid);
    let player = st.players.get_mut(&sid).unwrap();
    let event_base = build_mini(&mini::EVENT_BASE, base);
    let mut items = Vec::new();
    for entry in shop_entries(&ctx.catalog, event) {
        let Some(data) = ctx.catalog.get(entry.tid) else { continue };
        let grid = shop_grid(items.len() as i64);
        if grid[0] >= SHOP_GRID.0 {
            break;
        }
        // Prix en pièces entières : le champ du détail est entier et Archonia ne s'en sert pas (FUN_1401c4580 ne
        // l'applique jamais) ; le client prend le prix exact de son propre modèle d'objet.
        let item = ShopItem { iid: alloc_shop_iid(), tid: entry.tid, count: entry.count, price: data.npc_price, grid };
        // Propriétaire = le PNJ : le client rattache l'objet à ce personnage.
        player.send_raw(item_add(item.iid, item.tid, Some(npc.cid), item.count, item_status::NPC_TRADE, Some(grid)));
        let d = &mini::NPC_TRADE_DETAIL;
        let detail = build_mini(
            d,
            &Fields::new(d).with(0, item.tid).with(1, item.price).with(2, item.count).with(3, item_status::NPC_TRADE).with(4, grid[0]).with(5, grid[1]).with(6, grid[2]),
        );
        let s = &schema::EVENT_NPC_TRADE;
        player.send(s, Fields::new(s).with(0, event_base.clone()).with(1, trade_op::ITEM).with(3, item.iid).with(4, detail));
        items.push(item);
    }
    let s = &schema::EVENT_NPC_TRADE;
    player.send(s, Fields::new(s).with(1, trade_op::LIST_END).with(2, player.ch.id));
    let v = |i: usize| base.int(i).map(|x| x.to_string()).unwrap_or("-".into());
    info!(
        "[boutique] {} ouvre la boutique de {} (modèle {template}, {} objet(s), demande : source {}/{}, événement {}, fonction {})",
        player.ch.name, npc.name, items.len(), v(0), v(1), v(2), v(3)
    );
    player.shop = Some(OpenShop { npc_cid: npc.cid, items, remote_at });
}

/// Retire du client les objets de la dernière boutique ouverte.
pub fn close(st: &mut WorldState, sid: u32) {
    let Some(player) = st.players.get_mut(&sid) else { return };
    let Some(shop) = player.shop.take() else { return };
    for item in &shop.items {
        player.send_raw(item_remove(item.iid, Some(shop.npc_cid)));
    }
}

fn result(st: &WorldState, sid: u32, op: i64, res: i64) {
    let p = &st.players[&sid];
    let s = &schema::EVENT_NPC_TRADE;
    p.send(s, Fields::new(s).with(1, op).with(2, p.ch.id).with(6, res));
}

/// Boutique ouverte et PNJ encore à portée : (CID du PNJ, nom du PNJ).
fn active_shop(ctx: &WorldCtx, st: &WorldState, sid: u32) -> Option<(u32, String)> {
    let p = st.players.get(&sid)?;
    let shop = p.shop.as_ref()?;
    let npc = ctx.npcs.get(shop.npc_cid)?;
    let near = match shop.remote_at {
        Some(at) => super::npc_events::near_point(p, at, range::NPC_TRADE),
        None => in_range(npc, p, range::NPC_TRADE),
    };
    near.then(|| (npc.cid, npc.name.clone()))
}

async fn buy(ctx: &WorldCtx, st: &mut WorldState, sid: u32, p: &Packet) -> anyhow::Result<()> {
    let Some((_, npc_name)) = active_shop(ctx, st, sid) else {
        warn!("[boutique] #{sid} achat sans boutique ouverte à portée");
        return Ok(());
    };
    let iid = p.int(3).unwrap_or(0) as u32;
    let entry = st.players[&sid].shop.as_ref().and_then(|s| s.items.iter().find(|i| i.iid == iid).cloned());
    let Some((entry, data)) = entry.and_then(|e| ctx.catalog.get(e.tid).map(|d| (e, d))) else {
        result(st, sid, trade_op::BUY, trade_result::INVALID_ITEM);
        return Ok(());
    };
    let detail = p.bytes(4).and_then(|b| decode_mini(&mini::NPC_TRADE_DETAIL, b).ok());
    let count = detail.and_then(|d| d.int(2)).filter(|&c| c > 0).unwrap_or(entry.count);
    if count < 1 || count > data.stack {
        result(st, sid, trade_op::BUY, trade_result::INVALID_COUNT);
        return Ok(());
    }
    // Meurtrier : prix doublé dès le palier 1 (« ConfirmMsg_BuyNPCTradeItemMurderer ») ; au palier 2, les
    // objets de genre 0x20 ne se vendent plus.
    let rogue = super::pvp::murderer_level(st.players[&sid].ch.murderer);
    if rogue >= 2 && data.kind & 0x20 != 0 {
        result(st, sid, trade_op::BUY, trade_result::NO_SELL_TO_MURDERER);
        return Ok(());
    }
    // Calcul du client : partie entière de prix × quantité (0,1 pièce la flèche), plus la taxe de la région du joueur
    // sur ce montant (tax.rs, versée à la recette de la région), le tout doublé pour un meurtrier.
    let taxed = super::tax::quote(ctx, st, sid, data.buy_price(count)).times(if rogue >= 1 { 2 } else { 1 });
    let price = taxed.total;
    let cost = Cost::of(data, count, price);
    let player = &st.players[&sid];
    let money = player.ch.money as i64;
    // Shrine Coins : toutes les piles de l'inventaire, comme les compte le client.
    let piles: Vec<(u32, i64)> = player.inventory.items.values().filter(|i| i.tid == SHRINE_COIN).map(|i| (i.iid, i.count)).collect();
    let coins_held: i64 = piles.iter().map(|(_, n)| n).sum();
    if let Err(code) = cost.afford(player.ch.charisma as i64, coins_held, money) {
        result(st, sid, trade_op::BUY, code);
        return Ok(());
    }
    let wanted = match (p.int(7), p.int(8), p.int(9)) {
        (Some(l), Some(r), Some(c)) => Some([l, r, c]),
        _ => None,
    };
    let player = st.players.get_mut(&sid).unwrap();
    let Some(place) = player.inventory.placement(entry.tid, count, data.stack, wanted) else {
        result(st, sid, trade_op::BUY, trade_result::BUY_FULL_INVENTORY);
        return Ok(());
    };
    let cid = player.ch.id;
    let coins = coin_plan(&piles, cost.coins).unwrap_or_default();
    // L'objet et le paiement (or, charisme, pièces) sont enregistrés ensemble ; l'insertion en dernier, pour son IID.
    let left = clamp_money(money - price);
    let charisma_left = (player.ch.charisma as i64 - cost.charisma).max(0) as u32;
    let mut stmts: Vec<(&str, mysql_async::Params)> = vec![(SAVE_MONEY, (left, cid).into())];
    if cost.charisma > 0 {
        stmts.push(("UPDATE characters SET charisma = ? WHERE id = ?", (charisma_left, cid).into()));
    }
    for &(iid, n) in &coins {
        stmts.push(if n > 0 {
            ("UPDATE character_items SET count = ? WHERE id = ? AND character_id = ?", (n, iid, cid).into())
        } else {
            ("DELETE FROM character_items WHERE id = ? AND character_id = ?", (iid, cid).into())
        });
    }
    stmts.push(player.inventory.placement_sql(entry.tid, count, place));
    let new_iid = ctx.db.characters.atomic(stmts).await? as u32;
    for &(iid, n) in &coins {
        if n > 0 {
            let pile = player.inventory.items.get_mut(&iid).map(|i| {
                i.count = n;
                i.clone()
            });
            if let Some(pile) = pile {
                player.send_raw(item_count(&pile, cid));
            }
        } else {
            player.inventory.items.remove(&iid);
            player.send_raw(item_remove(iid, Some(cid)));
        }
    }
    if cost.charisma > 0 {
        player.ch.charisma = charisma_left;
        player.factors.status[4] = charisma_left as i32;
        super::skills::send_points(player);
    }
    let (item, created) = player.inventory.apply_placement(entry.tid, count, place, new_iid);
    // Options fixes du modèle (« OptionTID »).
    let item = if created { super::options::with_fixed(ctx, &mut player.inventory, item).await? } else { item };
    player.send_raw(if created {
        super::items::item_add_of(&item, cid, item_status::INVENTORY, Some(item.grid))
    } else {
        item_count(&item, cid)
    });
    show_money(player, left);
    let name = player.ch.name.clone();
    result(st, sid, trade_op::BUY, trade_result::BUY_SUCCEEDED);
    crate::journal::shop(&ctx.db, (cid, &name), &npc_name, "achat", data.tid, item.iid, count as i64, price as i64);
    let extra = match (cost.charisma, cost.coins) {
        (0, 0) => String::new(),
        (c, s) => format!(", {c} point(s) de charisme et {s} Shrine Coin(s)"),
    };
    info!(
        "[boutique] {name} achète {count} × {} (TID {}) pour {price}{extra} à {npc_name}{}",
        data.name,
        data.tid,
        if taxed.tax > 0 { format!(" (dont {} de taxe)", taxed.tax) } else { String::new() }
    );
    super::tax::collect(ctx, st, &taxed).await?;
    Ok(())
}

async fn sell(ctx: &WorldCtx, st: &mut WorldState, sid: u32, p: &Packet) -> anyhow::Result<()> {
    let Some((_, npc_name)) = active_shop(ctx, st, sid) else {
        warn!("[boutique] #{sid} vente sans boutique ouverte à portée");
        return Ok(());
    };
    let iid = p.int(3).unwrap_or(0) as u32;
    // Objet verrouillé (item_lock.rs) : « Sell All » le laisse.
    if super::item_lock::is_locked(st, sid, iid) {
        result(st, sid, trade_op::SELL, trade_result::INVALID_ITEM);
        return Ok(());
    }
    // Un objet proposé à l'échange ne se vend pas.
    // Un objet de quête (« QuestItem ») ne se vend pas non plus.
    let inv = &st.players[&sid].inventory;
    let held = inv.get(iid).or_else(|| inv.sub.get(&iid).filter(|_| super::pet_bag::available(ctx, st, sid))).or_else(|| inv.charging.get(&iid).filter(|_| super::charging::available(ctx, st, sid)));
    let item = held.cloned().filter(|i| !super::trade::is_offered(st, sid, iid) && !ctx.catalog.quest_items.contains_key(&i.tid));
    let Some((item, data)) = item.and_then(|i| ctx.catalog.get(i.tid).map(|d| (i, d))) else {
        result(st, sid, trade_op::SELL, trade_result::INVALID_ITEM);
        return Ok(());
    };
    // « PC Price » est un entier pour le client (facteur sans centièmes, contrairement à « NPC Price ») : rien à arrondir.
    let price = data.pc_price * item.count;
    let money = st.players[&sid].ch.money as i64;
    if money + price > MAX_MONEY {
        result(st, sid, trade_op::SELL, trade_result::SELL_EXCEED_MONEY);
        return Ok(());
    }
    let player = st.players.get_mut(&sid).unwrap();
    let cid = player.ch.id;
    // L'objet part et le paiement arrive ensemble.
    let total = clamp_money(money + price);
    ctx.db
        .characters
        .atomic(vec![("DELETE FROM character_items WHERE id = ? AND character_id = ?", (item.iid, cid).into()), (SAVE_MONEY, (total, cid).into())])
        .await?;
    player.inventory.consumed(item.iid, item.count);
    player.send_raw(item_remove(item.iid, Some(cid)));
    show_money(player, total);
    let name = player.ch.name.clone();
    result(st, sid, trade_op::SELL, trade_result::SELL_SUCCEEDED);
    crate::journal::shop(&ctx.db, (cid, &name), &npc_name, "vente", data.tid, item.iid, item.count, price);
    info!("[boutique] {name} vend {} × {} (TID {}) pour {price} à {npc_name}", item.count, data.name, data.tid);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::items::{ItemCatalog, ItemData, ShopEntry};

    fn item(tid: u32, gold: i64, charisma: i64, coins: i64) -> ItemData {
        ItemData {
            tid,
            name: format!("objet {tid}"),
            npc_price: gold,
            npc_price_cents: gold * 100,
            pc_price: 0,
            charisma_price: charisma,
            coin_price: coins,
            stack: 99,
            equip: None,
            potion: None,
            scroll: None,
            stone: None,
            usable_type: 0,
            option_tids: Vec::new(),
            kind: 0,
            bound_type: 0,
            cash: 0,
            enable_on_ride: false,
            auction_category: (0, 0),
            event_item: false,
            use_restrict: None,
        }
    }

    #[test]
    fn boutique_des_shrines_fictive() {
        // Boutique fictive (modèle 900) : Elixir of Cold-hearted Spirit (2 000 charisme), Letter of Great Pardon
        // (75 pièces), et un objet aux trois prix.
        let mut c = ItemCatalog::default();
        for d in [item(50139, 0, 2000, 0), item(1836, 0, 0, 75), item(7000, 100, 10, 5)] {
            c.items.insert(d.tid, d);
        }
        c.shops.insert(900, vec![ShopEntry { tid: 50139, count: 1 }, ShopEntry { tid: 1836, count: 1 }, ShopEntry { tid: 7000, count: 1 }]);
        let cost = |tid: u32, n: i64| {
            let d = c.get(tid).unwrap();
            Cost::of(d, n, d.buy_price(n))
        };
        assert_eq!(c.shop(900).len(), 3);
        // Quantité : tous les prix multipliés.
        assert_eq!(cost(7000, 3), Cost { gold: 300, charisma: 30, coins: 15 });
        assert_eq!(cost(50139, 1).afford(1999, 0, 0), Err(trade_result::BUY_NOT_ENOUGH_CHARISMA));
        assert_eq!(cost(50139, 1).afford(2000, 0, 0), Ok(()));
        assert_eq!(cost(1836, 2).afford(0, 149, 0), Err(trade_result::BUY_NOT_ENOUGH_SHRINE_COIN));
        assert_eq!(cost(1836, 2).afford(0, 150, 0), Ok(()));
        // Ordre des contrôles : charisme, pièces, or.
        assert_eq!(cost(7000, 1).afford(0, 0, 0), Err(trade_result::BUY_NOT_ENOUGH_CHARISMA));
        assert_eq!(cost(7000, 1).afford(10, 0, 0), Err(trade_result::BUY_NOT_ENOUGH_SHRINE_COIN));
        assert_eq!(cost(7000, 1).afford(10, 5, 99), Err(trade_result::BUY_NOT_ENOUGH_MONEY));
        assert_eq!(cost(7000, 1).afford(10, 5, 100), Ok(()));
        // Pièces prises pile après pile ; 0 : pile retirée.
        assert_eq!(coin_plan(&[(1, 40), (2, 60)], 75), Some(vec![(1, 0), (2, 25)]));
        assert_eq!(coin_plan(&[(1, 40)], 40), Some(vec![(1, 0)]));
        assert_eq!(coin_plan(&[(1, 40), (2, 60)], 0), Some(vec![]));
        assert_eq!(coin_plan(&[(1, 40)], 41), None);
    }

    #[test]
    fn fleches_au_prix_du_client() {
        use crate::world::items::{buy_price, price_cents};
        use crate::world::tax::{tax_of, Taxed};
        // « NPC Price » de la flèche (TID 194) et du carreau (238) dans itemdatatable.txt.
        assert_eq!(price_cents("0.1000000015"), Some(10));
        assert_eq!((price_cents(" 1200 "), price_cents("20.00"), price_cents(""), price_cents("x")), (Some(120_000), Some(2000), None, None));
        let arrow = ItemData { npc_price: 0, npc_price_cents: 10, stack: 99_999, ..item(194, 0, 0, 0) };
        // Piles des boutiques (10, 100, 500, 1 000) ; en deçà de 10, partie entière nulle.
        let piles: Vec<i64> = [10, 100, 500, 1000, 1, 9, 15, 99_999].iter().map(|&n| arrow.buy_price(n)).collect();
        assert_eq!(piles, vec![1, 10, 50, 100, 0, 0, 1, 9999]);
        // Webzen 2017 garde le prix en flottant 32 bits (0,1f) et multiplie en x87 : même partie entière qu'Archonia
        // (centièmes × 0,01 en double) pour toute quantité d'une pile.
        let webzen = |n: i64| (0.1f32 as f64 * n as f64) as i64;
        assert!((1..=99_999).all(|n| buy_price(10, n) == webzen(n)));
        // Prix entiers inchangés.
        assert_eq!((buy_price(120_000, 3), buy_price(2000, 1)), (3600, 20));
        // Taxe sur le montant entier, puis doublement du meurtrier (taxe comprise).
        let taxed = |n: i64, ratio: i32| {
            let base = arrow.buy_price(n);
            Taxed { total: base + tax_of(base, ratio), tax: tax_of(base, ratio), region: Some(1) }
        };
        assert_eq!(taxed(1000, 10), Taxed { total: 110, tax: 10, region: Some(1) });
        assert_eq!(taxed(100, 10).total, 11);
        assert_eq!(taxed(10, 50), Taxed { total: 1, tax: 0, region: Some(1) }, "taxe de 0,5 tronquée");
        assert_eq!(taxed(1000, 10).times(2), Taxed { total: 220, tax: 20, region: Some(1) });
        assert_eq!(taxed(10, 50).times(2).total, 2, "doublé après la taxe, pas taxé après le doublement (3)");
        // Refus faute d'argent sur le prix taxé.
        assert_eq!(Cost::of(&arrow, 1000, taxed(1000, 10).total).afford(0, 0, 109), Err(trade_result::BUY_NOT_ENOUGH_MONEY));
        assert_eq!(Cost::of(&arrow, 1000, taxed(1000, 10).total).afford(0, 0, 110), Ok(()));
        assert_eq!(Cost::of(&arrow, 9, taxed(9, 10).total).afford(0, 0, 0), Ok(()), "9 flèches pour rien, comme dans le client");
    }

    #[test]
    fn plusieurs_listes_et_race() {
        use crate::world::items::EquipData;
        use crate::world::npcs::NpcEvent;
        let mut c = ItemCatalog::default();
        let armour = |tid: u32, races: Vec<i64>| ItemData { equip: Some(EquipData { races, ..Default::default() }), ..item(tid, 0, 120_000, 60) };
        // Karon (Dragon Scions), casques Amento des chevaliers (humains) et des Dragon Scions, élixir sans restriction.
        for d in [armour(53114, vec![4]), armour(53201, vec![1]), armour(53246, vec![4]), item(50131, 0, 1500, 0)] {
            c.items.insert(d.tid, d);
        }
        let entry = |tid: u32| ShopEntry { tid, count: 1 };
        c.shops.insert(441, vec![entry(53114)]);
        c.shops.insert(433, vec![entry(53201), entry(53246)]);
        c.shops.insert(443, vec![entry(50131)]);
        let event = |params: &[(&str, &str)]| NpcEvent { function: 9, event_id: 0, params: params.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() };
        let tids = |e: &NpcEvent| shop_entries(&c, e).iter().map(|e| e.tid).collect::<Vec<_>>();
        let cien = event(&[("NPCTradeStart", "0"), ("Template", "441"), ("Template", "433"), ("Template", "443"), ("Race", "4"), ("NPCTradeEnd", "0")]);
        assert_eq!(tids(&cien), vec![53114, 53246, 50131], "listes dans l'ordre, casque des chevaliers retiré");
        assert_eq!(shop_templates(&cien), vec![441, 433, 443]);
        assert_eq!(tids(&event(&[("Template", "433")])), vec![53201, 53246], "sans « Race » : toute la liste");
        assert_eq!(tids(&event(&[("Template", "433"), ("Race", "1")])), vec![53201]);
        assert_eq!(tids(&event(&[("Template", "999")])), Vec::<u32>::new(), "liste inconnue : boutique vide");
    }

    #[test]
    fn grille_de_la_boutique() {
        assert_eq!(super::shop_grid(0), [0, 0, 0]);
        assert_eq!(super::shop_grid(1), [0, 0, 1]);
        assert_eq!(super::shop_grid(5), [0, 1, 1]);
        assert_eq!(super::shop_grid(80), [1, 0, 0]);
    }
}
