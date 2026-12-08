//! Récompenses de niveau de l'épisode 8 (`leveluprewardtable.txt` des tables du serveur d'origine, gardée dans
//! `client_table` par `archcore import`).
//!
//! ```text
//!   Table : Level, Race, Class (0 : toutes ; race et classe du modèle du personnage, classes 1 guerrier, 2 archer,
//!     4 mage), Item_TID, Item_Stack (nombre d'objets), Item_Expire (sec) (durée de l'exemplaire, 0 : sans fin),
//!     Socket_Count, Socket (1/8) à (8/8) (sockets et TID sertis) ; 183 lignes, 18 paliers (1, 10, 20, 30, 35 … 99).
//!   Remise (choix d'ArchCore : celle du serveur d'origine n'est pas connue) : à l'entrée en jeu, à chaque montée de
//!     niveau (combat, quêtes, `/exp`) et par `/level`, chaque palier atteint et pas encore reçu, dans l'ordre, avec
//!     les lignes de la race et de la classe du personnage. Objet Cash dans l'inventaire Cash, les autres dans
//!     l'inventaire, en piles de la taille maximale de l'objet ; un exemplaire daté ou serti est toujours une pile à
//!     part. Ni options tirées ni sockets en plus : ceux de la table. Ce qui ne tient pas part par courrier
//!     (expéditeur « ArchCore », une pile par courrier, `mail.rs`) ; si la boîte n'a pas la place (30 courriers), le
//!     palier et les suivants attendent la prochaine occasion. Palier enregistré (`character_level_reward`) avant la
//!     remise : jamais donné deux fois. Message système par palier.
//!   Durée : date d'expiration de l'exemplaire (`character_items.expire_at`), comptée dès la remise et décomptée par
//!     `lifetime.rs`, objet porté compris ; l'objet ne s'échange pas tant qu'elle court.
//!   Règle `Rules.LevelUpReward` (1).
//! ```

use super::convert::ItemConvert;
use super::items::{convert_add, item_add_of, item_add_with_cash, item_status, stored_status, ItemCatalog, CASH_INVENTORY, INSERT_ITEM};
use super::lifetime::{cash_mini_of, unix_now};
use super::mail::{Attachment, MAX_MAILS};
use super::{send_system, WorldCtx, WorldState};
use crate::db::{col, Databases};
use crate::{info, warn};
use std::collections::BTreeSet;

/// Expéditeur des courriers de récompense.
pub const MAIL_SENDER: &str = "ArchCore";

/// Une ligne de la table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RewardLine {
    pub level: i32,
    /// Race et classe exigées (0 : toutes).
    pub race: i32,
    pub class: i32,
    pub tid: u32,
    pub count: i64,
    /// Durée de l'exemplaire en secondes (0 : sans fin).
    pub expire_secs: i64,
    pub sockets: u8,
    /// TID sertis, dans l'ordre (autant que de sockets au plus).
    pub filled: Vec<u32>,
}

impl RewardLine {
    pub fn fits(&self, race: i32, class: i32) -> bool {
        (self.race == 0 || self.race == race) && (self.class == 0 || self.class == class)
    }

    /// Exemplaire à part (daté ou serti) : jamais réuni à une pile.
    pub fn unique(&self) -> bool {
        self.expire_secs > 0 || self.sockets > 0
    }

    pub fn convert(&self) -> ItemConvert {
        ItemConvert { level: 0, sockets: self.sockets, filled: self.filled.clone() }
    }
}

/// Les lignes de la table, dans son ordre.
#[derive(Clone, Debug, Default)]
pub struct LevelRewards {
    pub lines: Vec<RewardLine>,
}

impl LevelRewards {
    /// Lit la table (colonnes repérées par leur nom) ; `known` écarte une ligne dont l'objet est inconnu (et ne garde
    /// que les TID sertis connus). Rend aussi le nombre de lignes écartées.
    pub fn parse(text: &str, known: impl Fn(u32) -> bool) -> (Self, usize) {
        let mut lines = text.lines();
        let Some(header) = lines.next() else { return (Self::default(), 0) };
        let columns: Vec<&str> = header.trim_start_matches('\u{feff}').split('\t').map(str::trim).collect();
        let at = |name: &str| columns.iter().position(|c| *c == name);
        let (level, race, class, tid, stack, expire, sockets) =
            (at("Level"), at("Race"), at("Class"), at("Item_TID"), at("Item_Stack"), at("Item_Expire (sec)"), at("Socket_Count"));
        let socket_cols: Vec<usize> = (1..=8).filter_map(|i| at(&format!("Socket ({i}/8)"))).collect();
        let (mut out, mut dropped) = (Vec::new(), 0);
        for line in lines.filter(|l| !l.trim().is_empty()) {
            let c: Vec<&str> = line.split('\t').map(str::trim).collect();
            let num = |i: Option<usize>| i.and_then(|i| c.get(i)).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0).max(0.0) as i64;
            let (lv, t) = (num(level) as i32, num(tid) as u32);
            if lv <= 0 || t == 0 || !known(t) {
                dropped += 1;
                continue;
            }
            let sockets = num(sockets).clamp(0, 8) as u8;
            let filled: Vec<u32> = socket_cols.iter().map(|&i| num(Some(i)) as u32).filter(|&s| s != 0 && known(s)).take(sockets as usize).collect();
            out.push(RewardLine { level: lv, race: num(race) as i32, class: num(class) as i32, tid: t, count: num(stack).max(1), expire_secs: num(expire), sockets, filled });
        }
        (LevelRewards { lines: out }, dropped)
    }

    /// Paliers de la table, croissants.
    pub fn levels(&self) -> BTreeSet<i32> {
        self.lines.iter().map(|l| l.level).collect()
    }

    /// Paliers atteints au niveau `level` et pas encore reçus, croissants.
    pub fn due(&self, level: i32, received: &BTreeSet<i32>) -> Vec<i32> {
        self.levels().into_iter().filter(|l| *l <= level && !received.contains(l)).collect()
    }

    /// Lignes d'un palier pour une race et une classe.
    pub fn for_character(&self, level: i32, race: i32, class: i32) -> Vec<&RewardLine> {
        self.lines.iter().filter(|l| l.level == level && l.fits(race, class)).collect()
    }

    /// Table gardée par `archcore import`.
    pub async fn load(db: &Databases, catalog: &ItemCatalog) -> Self {
        let row = db.world.first("SELECT data FROM client_table WHERE row_idx = 0 AND name = 'leveluprewardtable.txt'", ()).await.ok().flatten();
        let text = row.and_then(|r| serde_json::from_str::<String>(&col::<String>(&r, "data")).ok()).unwrap_or_default();
        let (rewards, dropped) = Self::parse(&text, |tid| catalog.get(tid).is_some());
        if rewards.lines.is_empty() {
            warn!("récompenses de niveau : leveluprewardtable.txt absent ou vide : lancer `archcore import`");
        } else {
            info!("récompenses de niveau : {} ligne(s), {} palier(s) ({dropped} écartée(s) : objet inconnu)", rewards.lines.len(), rewards.levels().len());
        }
        rewards
    }
}

/// Piles d'une ligne : (nombre, Cash ?).
pub fn piles(catalog: &ItemCatalog, line: &RewardLine) -> Vec<(i64, bool)> {
    let stack = if line.unique() { 1 } else { catalog.get(line.tid).map(|d| d.stack).unwrap_or(1).max(1) };
    let cash = catalog.is_cash(line.tid);
    super::cashmall::piles(line.count, stack).into_iter().map(|n| (n, cash)).collect()
}

/// Courriers qu'il faudrait au pire pour `need` piles (inventaire, Cash) quand il reste `free` places.
pub fn mails_needed(need: (usize, usize), free: (usize, usize)) -> usize {
    need.0.saturating_sub(free.0) + need.1.saturating_sub(free.1)
}

/// Donne les paliers dus au joueur (entrée en jeu, montée de niveau, `/level`).
pub async fn grant_pending(ctx: &WorldCtx, st: &mut WorldState, sid: u32) -> anyhow::Result<()> {
    if !crate::config::rules().level_up_reward || ctx.level_rewards.lines.is_empty() {
        return Ok(());
    }
    let Some(p) = st.players.get(&sid) else { return Ok(()) };
    let (cid, level, race, class) = (p.ch.id, p.ch.level, p.factors.ftype[0], p.factors.ftype[2]);
    let received: BTreeSet<i32> =
        ctx.db.characters.rows("SELECT level FROM character_level_reward WHERE character_id = ?", (cid,)).await?.iter().map(|r| col::<i32>(r, "level")).collect();
    for milestone in ctx.level_rewards.due(level, &received) {
        let lines: Vec<RewardLine> = ctx.level_rewards.for_character(milestone, race, class).into_iter().cloned().collect();
        if !give_milestone(ctx, st, sid, milestone, &lines).await? {
            break;
        }
    }
    Ok(())
}

/// Un palier : place vérifiée (inventaire, inventaire Cash, puis boîte aux lettres), palier enregistré, objets
/// donnés. Rend faux si le palier attend (boîte aux lettres trop pleine).
async fn give_milestone(ctx: &WorldCtx, st: &mut WorldState, sid: u32, milestone: i32, lines: &[RewardLine]) -> anyhow::Result<bool> {
    let Some(p) = st.players.get(&sid) else { return Ok(false) };
    let (cid, name) = (p.ch.id, p.ch.name.clone());
    let pieces: Vec<(usize, i64, bool)> = lines.iter().enumerate().flat_map(|(i, l)| piles(&ctx.catalog, l).into_iter().map(move |(n, cash)| (i, n, cash))).collect();
    let need = (pieces.iter().filter(|x| !x.2).count(), pieces.iter().filter(|x| x.2).count());
    let cash_slots = (CASH_INVENTORY.0 * CASH_INVENTORY.1 * CASH_INVENTORY.2) as usize;
    let free = (p.inventory.free_slots(), cash_slots.saturating_sub(p.inventory.cash.len()));
    if mails_needed(need, free) > MAX_MAILS.saturating_sub(p.mailbox.mails.len()) {
        send_system(st, sid, &format!("Récompenses du niveau {milestone} en attente : faites de la place dans l'inventaire ou la boîte aux lettres."));
        info!("[récompense] {name} : palier {milestone} en attente (inventaire et boîte aux lettres pleins)");
        return Ok(false);
    }
    // Palier enregistré avant la remise : jamais donné deux fois.
    ctx.db.characters.exec("INSERT IGNORE INTO character_level_reward (character_id, level) VALUES (?, ?)", (cid, milestone)).await?;
    let (mut given, mut mailed) = (0, 0);
    for (i, n, cash) in pieces {
        let line = &lines[i];
        if add_piece(ctx, st, sid, line, n, cash).await? {
            given += 1;
        } else {
            mail_piece(ctx, st, sid, milestone, line, n).await?;
            mailed += 1;
        }
    }
    if given + mailed > 0 {
        let by_mail = if mailed > 0 { format!(", dont {mailed} par courrier (inventaire plein)") } else { String::new() };
        send_system(st, sid, &format!("Récompenses du niveau {milestone} : {} objet(s){by_mail}.", given + mailed));
    }
    info!("[récompense] {name} reçoit le palier {milestone} : {given} pile(s), {mailed} par courrier");
    Ok(true)
}

/// Une pile dans l'inventaire (Cash ou non) ; faux s'il n'y a pas de place.
async fn add_piece(ctx: &WorldCtx, st: &mut WorldState, sid: u32, line: &RewardLine, n: i64, cash: bool) -> anyhow::Result<bool> {
    let stack = if line.unique() { 1 } else { ctx.catalog.get(line.tid).map(|d| d.stack).unwrap_or(1).max(1) };
    let Some(p) = st.players.get_mut(&sid) else { return Ok(false) };
    let cid = p.ch.id;
    let added = if cash { p.inventory.add_cash(&ctx.db, line.tid, n, stack).await? } else { p.inventory.add(&ctx.db, line.tid, n, stack, None).await? };
    let Some((it, created)) = added else { return Ok(false) };
    if !created {
        p.send_raw(p.inventory.count_packet(&it, cid));
        return Ok(true);
    }
    let expire_at = if line.expire_secs > 0 { unix_now() + line.expire_secs } else { 0 };
    let it = p.inventory.set_reward_state(&ctx.db, it.iid, &line.convert(), expire_at).await?.unwrap_or(it);
    if cash {
        p.send_raw(item_add_with_cash(&it, cid, item_status::CASH_INVENTORY, None, Some(cash_mini_of(&p.inventory, it.iid))));
    } else {
        p.send_raw(item_add_of(&it, cid, item_status::INVENTORY, Some(it.grid)));
    }
    if let Some(c) = convert_add(&it, cid) {
        p.send_raw(c);
    }
    Ok(true)
}

/// Une pile par courrier : exemplaire rangé au statut « courrier » avec ses sockets et sa date, puis la lettre.
async fn mail_piece(ctx: &WorldCtx, st: &mut WorldState, sid: u32, milestone: i32, line: &RewardLine, n: i64) -> anyhow::Result<()> {
    let Some(cid) = st.players.get(&sid).map(|p| p.ch.id) else { return Ok(()) };
    let iid = ctx.db.characters.exec(INSERT_ITEM, (cid, line.tid, stored_status::MAILBOX, 0, 0, 0, n)).await? as u32;
    let conv = line.convert();
    let expire_at = if line.expire_secs > 0 { unix_now() + line.expire_secs } else { 0 };
    ctx.db
        .characters
        .exec("UPDATE character_items SET socket_count = ?, socket_tids = ?, expire_at = ? WHERE id = ?", (conv.sockets, conv.filled_column(), expire_at, iid))
        .await?;
    let item_name = ctx.catalog.get(line.tid).map(|d| d.name.clone()).unwrap_or_else(|| format!("objet {}", line.tid));
    let subject = format!("Récompense du niveau {milestone}");
    let body = format!("Votre inventaire était plein : voici {n} × {item_name}, récompense du niveau {milestone}.");
    super::mail::send_from_server(ctx, st, sid, MAIL_SENDER, &subject, &body, Some(Attachment { iid, tid: line.tid, count: n })).await
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = "Level\tRace\tClass\tItem_TID\tItem_Stack\tItem_Expire (sec)\tSocket_Count\tSocket (1/8)\tSocket (2/8)\tSocket (3/8)\tSocket (4/8)\tSocket (5/8)\tSocket (6/8)\tSocket (7/8)\tSocket (8/8)\r\n\
1\t1\t1\t6608\t1\t0\t\t\t\t\t\t\t\t\t\r\n\
1\t0\t0\t190\t99\t0\t\t\t\t\t\t\t\t\t\r\n\
1\t1\t1\t3951\t1\t5184000\t4\t1170\t607\t604\t601\t\t\t\t\r\n\
1\t2\t4\t6613\t1\t0\t\t\t\t\t\t\t\t\t\r\n\
10\t0\t0\t9999\t1\t0\t\t\t\t\t\t\t\t\t\r\n\
10\t0\t0\t11487\t1\t2592000\t1\t9050\t\t\t\t\t\t\t\r\n\
6\t0\t0\t7387\t3\t0\t\t\t\t\t\t\t\t\t\r\n";

    #[test]
    fn table_et_paliers() {
        let (r, dropped) = LevelRewards::parse(TABLE, |t| t != 9999 && t != 604);
        assert_eq!(dropped, 1, "objet inconnu écarté");
        assert_eq!(r.levels().into_iter().collect::<Vec<_>>(), vec![1, 6, 10]);
        let armour = &r.lines[2];
        assert_eq!((armour.tid, armour.expire_secs, armour.sockets, armour.filled.clone()), (3951, 5_184_000, 4, vec![1170, 607, 601]), "TID serti inconnu retiré");
        assert!(armour.unique() && !r.lines[1].unique());
        assert_eq!(r.lines[1].count, 99);
        let knight: Vec<u32> = r.for_character(1, 1, 1).iter().map(|l| l.tid).collect();
        assert_eq!(knight, vec![6608, 190, 3951]);
        let sorcerer: Vec<u32> = r.for_character(1, 2, 4).iter().map(|l| l.tid).collect();
        assert_eq!(sorcerer, vec![190, 6613]);
        assert_eq!(r.due(9, &[1].into()), vec![6], "palier 1 déjà reçu, 10 pas atteint");
        assert_eq!(r.due(99, &BTreeSet::new()), vec![1, 6, 10]);
        assert_eq!(r.due(0, &BTreeSet::new()), Vec::<i32>::new());
    }

    #[test]
    fn place_et_courrier() {
        assert_eq!(mails_needed((5, 3), (10, 10)), 0);
        assert_eq!(mails_needed((5, 3), (2, 10)), 3);
        assert_eq!(mails_needed((5, 3), (0, 1)), 7);
    }
}
