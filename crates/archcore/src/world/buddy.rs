//! Liste d'amis et liste d'ignorés (AGPMBUDDY 0x2B, schémas `BUDDY` et `BUDDY_LIST`).
//!
//! ```text
//!   Paquet (drapeaux 4) : 0 op, 1 CID du propriétaire de la liste (le destinataire, du serveur au client),
//!     2 nom de l'autre joueur (CHAR[33]), 3 drapeaux de l'entrée, 4 région (op 7), 5 relation « Buddy », 6 code (op 8).
//!   Entrée en jeu           ← op 1 par entrée (amis : 0x02000000, + 0x00100000 en ligne ; ignorés : blocages), op 9
//!                           → op 15 (schéma BUDDY_LIST) : ignorés de `Ini\IgnoreList.txt`, fusionnés en base
//!   Ami     A → op 2 (nom de B)          B ← op 2 (nom de A) ; A ← op 8 (1 déjà, 2 absent, 3 plein, 4 soi-même)
//!           B → op 1 (nom de A, 0x02000000) accepte : A ← op 1 (B), B ← op 1 (A)
//!           B → op 3 (nom de A) refuse : A ← op 3 (nom de B) ; option « refus d'ami » (0x80) de B : A ← op 3 aussitôt
//!   Ignoré  → op 1 (nom, drapeaux 0)     ← op 1 (personnage en base, connecté ou non)
//!           → op 5 (nom, cases 0x1 discussion, 0x2 échange, 0x4 invitations)   ← op 5
//!   Retrait → op 4 (nom)                 ← op 4, chez le demandeur seulement
//!   État    ← op 6 (nom, 0x00100000 ou non) aux joueurs qui ont X dans leurs amis, quand X entre en jeu ou en sort
//!   Détail  → op 7 (nom d'un ami)        ← op 7 (champ 4 : région, -1 hors ligne)
//! ```
//! Choix d'ArchCore (le serveur d'origine n'est pas connu) : acceptation réciproque, retrait d'un ami chez le
//! demandeur seulement, un même personnage dans une seule des deux listes, 30 entrées par liste, noms comparés sans
//! casse. Les blocages d'un ignoré s'appliquent au serveur : chuchotement non transmis (sans rien dire à l'auteur,
//! comme le filtre du client), demande d'échange, invitations de groupe et de guilde refusées avec le message des
//! options (`option_flags.rs`). En base : `character_buddy`.
//!
//! Relation « Buddy » (mentor et disciple), entre deux amis ; champ 5 de chaque entrée, vu du propriétaire : 0 aucune,
//! 1 mon mentor, 2 mon disciple (le client d'Archonia compte ses disciples par la valeur 2, `FUN_1402acc70`) :
//! ```text
//!   Demande   A → op 10 (nom de B)        B ← op 10 (nom de A, champ 5 = 1)  ; A ← op 8 code 12 ou 14
//!   Réponse   B → op 12 (nom de A) accepte : A ← op 12 (B, 2), B ← op 12 (A, 1) (« MentorRequestAccept »)
//!             B → op 13 (nom de A) refuse  : A ← op 13 (B) (le client n'y réagit pas)
//!   Fin       → op 11 (nom)               ← op 11 aux deux, champ 5 = 0 (« MentorDelete »)
//!   Fenêtre   → op 14                     ← op 14 (`UI_MentorBuddy`, `FUN_140737840`)
//! ```
//! Choix d'ArchCore (règles du serveur d'origine inconnues) : celui qui invite devient le mentor ; il faut être amis des
//! deux côtés, en ligne, sans relation entre eux ; le mentor a le niveau `Mentor.MentorMinLevel` et moins de
//! `Mentor.MaxMentees` disciples, le disciple un niveau entre `Mentor.MenteeMinLevel` et `Mentor.MenteeMaxLevel` et pas
//! de mentor (sinon code 14 « MentorNotInviteBuddy », les autres refus code 12) ; la fin se demande des deux côtés (texte
//! `MentorDeleteConfirm` du client) et retirer l'ami met fin à la relation ; aucun avantage de jeu.

use super::{find_character, option_flags, WorldCtx, WorldState};
use crate::db::{col, Databases};
use crate::{debug, info};
use archcore_net::schema::{self, buddy_flag, buddy_op, buddy_result};
use archcore_net::{decode_packet, Fields, Packet};
use std::collections::HashSet;

/// Entrées au plus dans chaque liste (celles du client).
pub const MAX_ENTRIES: usize = 30;
/// Longueur maximale d'un nom (CHAR[33] avec son zéro).
const MAX_NAME: usize = 32;
/// Taille d'un nom dans le paquet de l'op 15.
const LIST_NAME: usize = 33;

/// Une entrée de liste.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub cid: u32,
    pub name: String,
    /// Drapeaux enregistrés (ami ou blocages), jamais l'état en ligne.
    pub flags: u32,
    pub relation: u16,
}

impl Entry {
    pub fn is_friend(&self) -> bool {
        self.flags & buddy_flag::FRIEND != 0
    }
}

/// Listes d'un joueur en jeu.
#[derive(Clone, Debug, Default)]
pub struct Buddies {
    pub entries: Vec<Entry>,
    /// Demandes d'ami reçues sans réponse (CID des demandeurs).
    pub requests: HashSet<u32>,
    /// Liste du fichier local (op 15) déjà fusionnée pendant cette session.
    pub merged: bool,
    /// Demandes de relation « Buddy » reçues sans réponse (CID des mentors candidats).
    pub mentor_requests: HashSet<u32>,
}

/// Relation « Buddy » d'une entrée (champ 5), vue du propriétaire de la liste.
pub mod relation {
    pub const NONE: u16 = 0;
    pub const MY_MENTOR: u16 = 1;
    pub const MY_MENTEE: u16 = 2;
}

impl Buddies {
    pub async fn load(db: &Databases, cid: u32) -> anyhow::Result<Self> {
        let rows = db
            .characters
            .rows(
                "SELECT b.other_id, c.name, b.flags, b.relation FROM character_buddy b JOIN characters c ON c.id = b.other_id \
                 WHERE b.character_id = ? AND c.deleted_at IS NULL ORDER BY b.created_at, b.other_id",
                (cid,),
            )
            .await?;
        let entries = rows
            .iter()
            .map(|r| Entry { cid: col(r, "other_id"), name: col(r, "name"), flags: col::<u32>(r, "flags") & !buddy_flag::ONLINE, relation: col(r, "relation") })
            .collect();
        Ok(Buddies { entries, ..Default::default() })
    }

    /// Entrée d'un nom (sans casse), dans l'une ou l'autre liste.
    pub fn find(&self, name: &str) -> Option<&Entry> {
        let key = name.to_lowercase();
        self.entries.iter().find(|e| e.name.to_lowercase() == key)
    }

    pub fn has(&self, cid: u32) -> bool {
        self.entries.iter().any(|e| e.cid == cid)
    }

    /// Entrées de la liste d'amis (`friends`) ou d'ignorés.
    pub fn count(&self, friends: bool) -> usize {
        self.entries.iter().filter(|e| e.is_friend() == friends).count()
    }

    /// Disciples de ce joueur.
    pub fn mentees(&self) -> usize {
        self.entries.iter().filter(|e| e.relation == relation::MY_MENTEE).count()
    }

    pub fn has_mentor(&self) -> bool {
        self.entries.iter().any(|e| e.relation == relation::MY_MENTOR)
    }

    /// Ami `cid` (entrée « ami »), si présent.
    pub fn friend(&self, cid: u32) -> Option<&Entry> {
        self.entries.iter().find(|e| e.cid == cid && e.is_friend())
    }

    /// `cid` est-il un ignoré dont l'entrée porte le blocage `bit` ?
    pub fn blocks(&self, cid: u32, bit: u32) -> bool {
        self.entries.iter().any(|e| e.cid == cid && !e.is_friend() && e.flags & bit != 0)
    }
}

/// Le joueur `target_sid` bloque-t-il `author_cid` pour ce que `bit` désigne (`buddy_flag::BLOCK_*`) ?
pub fn blocks(st: &WorldState, target_sid: u32, author_cid: u32, bit: u32) -> bool {
    st.players.get(&target_sid).is_some_and(|p| p.buddies.blocks(author_cid, bit))
}

fn base(op: i64, owner: u32) -> Fields {
    let s = &schema::BUDDY;
    Fields::new(s).with(0, op).with(1, owner)
}

/// Paquet d'une entrée, avec l'état en ligne.
pub fn entry_fields(op: i64, owner: u32, e: &Entry, online: bool) -> Fields {
    let flags = e.flags | if online { buddy_flag::ONLINE } else { 0 };
    base(op, owner).with(2, e.name.as_str()).with(3, flags as i64).with(4, -1).with(5, e.relation as i64)
}

/// Op 8 : code de résultat.
pub fn result_fields(owner: u32, code: i64) -> Fields {
    base(buddy_op::RESULT, owner).with(6, code)
}

/// Ignorés de l'op 15 : (nom, drapeaux), dans l'ordre, sans les noms vides.
pub fn list_entries(f: &Fields) -> Vec<(String, u32)> {
    let count = (f.int(2).unwrap_or(0).max(0) as usize).min(MAX_ENTRIES);
    let names = f.bytes(3).unwrap_or_default();
    let flags: Vec<u32> = f.list(4).map(|l| l.iter().map(|v| match v {
        archcore_net::Value::Int(n) => *n as u32,
        _ => 0,
    }).collect()).unwrap_or_default();
    (0..count)
        .filter_map(|i| {
            let raw = names.get(i * LIST_NAME..((i + 1) * LIST_NAME).min(names.len()))?;
            let end = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
            let name = archcore_net::text::decode(&raw[..end]).trim().to_string();
            (!name.is_empty()).then(|| (name, flags.get(i).copied().unwrap_or(0)))
        })
        .collect()
}

fn send(st: &WorldState, sid: u32, f: Fields) {
    if let Some(p) = st.players.get(&sid) {
        p.send(&schema::BUDDY, f);
    }
}

fn send_result(st: &WorldState, sid: u32, code: i64) {
    if let Some(p) = st.players.get(&sid) {
        p.send(&schema::BUDDY, result_fields(p.ch.id, code));
    }
}

fn online(st: &WorldState, cid: u32) -> bool {
    st.by_cid.get(&cid).and_then(|s| st.players.get(s)).is_some_and(|p| p.in_game)
}

/// Nom acceptable : 1 à 32 octets, et pas celui du joueur.
fn valid_name(name: &str, own: &str) -> bool {
    !name.is_empty() && archcore_net::text::encode(name).len() <= MAX_NAME && name.to_lowercase() != own.to_lowercase()
}

/// AGPMBUDDY reçu.
pub async fn on_packet(ctx: &WorldCtx, st: &mut WorldState, sid: u32, p: &Packet) -> anyhow::Result<()> {
    if !st.players.get(&sid).is_some_and(|p| p.in_game) {
        return Ok(());
    }
    let name = p.text(2).unwrap_or_default().trim().to_string();
    let flags = p.int(3).unwrap_or(0) as u32;
    match p.int(0).unwrap_or(-1) {
        buddy_op::ADD if flags & buddy_flag::FRIEND != 0 => accept(ctx, st, sid, &name).await?,
        buddy_op::ADD => add_ignored(ctx, st, sid, &name, flags & buddy_flag::BLOCKS).await?,
        buddy_op::REQUEST => request(st, sid, &name),
        buddy_op::REJECT => reject(st, sid, &name),
        buddy_op::REMOVE => remove(ctx, st, sid, &name).await?,
        buddy_op::OPTIONS => options(ctx, st, sid, &name, flags).await?,
        buddy_op::REGION => region(ctx, st, sid, &name),
        buddy_op::LIST => {
            let list = decode_packet(&schema::BUDDY_LIST, &p.raw).map(|l| list_entries(&l.fields)).unwrap_or_default();
            merge_list(ctx, st, sid, &list).await?;
        }
        buddy_op::MENTOR_REQUEST => mentor_request(ctx, st, sid, &name),
        buddy_op::MENTOR_ACCEPT => mentor_accept(ctx, st, sid, &name).await?,
        buddy_op::MENTOR_REJECT => mentor_reject(st, sid, &name),
        buddy_op::MENTOR_END => mentor_end(ctx, st, sid, &name).await?,
        buddy_op::MENTOR_OPEN => send(st, sid, base(buddy_op::MENTOR_OPEN, st.players[&sid].ch.id)),
        op => debug!("[amis] #{sid} op {op} ignorée"),
    }
    Ok(())
}

/// Op 2 : demande d'ami, relayée à la cible en ligne.
fn request(st: &mut WorldState, sid: u32, name: &str) {
    let me = &st.players[&sid];
    let (my_cid, my_name) = (me.ch.id, me.ch.name.clone());
    if !valid_name(name, &my_name) {
        return send_result(st, sid, buddy_result::INVALID);
    }
    if me.buddies.find(name).is_some() {
        return send_result(st, sid, buddy_result::ALREADY);
    }
    if me.buddies.count(true) >= MAX_ENTRIES {
        return send_result(st, sid, buddy_result::FULL);
    }
    let Some(tsid) = st.by_name(name).filter(|t| st.players[t].in_game) else {
        return send_result(st, sid, buddy_result::OFFLINE_OR_UNKNOWN);
    };
    let target = &st.players[&tsid];
    let (tcid, tname) = (target.ch.id, target.ch.name.clone());
    // Option « refuser les demandes d'ami » : refus aussitôt, comme si la cible avait dit non.
    if option_flags::refuses(st, tsid, option_flags::REFUSE_BUDDY) {
        info!("[amis] {tname} refuse les demandes d'ami ({my_name} demandait)");
        return send(st, sid, base(buddy_op::REJECT, my_cid).with(2, tname.as_str()));
    }
    st.players.get_mut(&tsid).unwrap().buddies.requests.insert(my_cid);
    send(st, tsid, base(buddy_op::REQUEST, tcid).with(2, my_name.as_str()).with(3, buddy_flag::FRIEND as i64));
    info!("[amis] {my_name} demande {tname} en ami");
}

/// Op 1 avec le bit « ami » : la cible accepte la demande de `name` ; chacun entre dans la liste de l'autre.
async fn accept(ctx: &WorldCtx, st: &mut WorldState, sid: u32, name: &str) -> anyhow::Result<()> {
    let Some(asid) = st.by_name(name).filter(|a| st.players[a].in_game) else {
        send_result(st, sid, buddy_result::OFFLINE_OR_UNKNOWN);
        return Ok(());
    };
    let (acid, aname) = (st.players[&asid].ch.id, st.players[&asid].ch.name.clone());
    let me = st.players.get_mut(&sid).unwrap();
    if !me.buddies.requests.remove(&acid) {
        debug!("[amis] {} accepte {aname} sans demande", me.ch.name);
        return Ok(());
    }
    let (bcid, bname) = (me.ch.id, me.ch.name.clone());
    // Chacun reçoit l'autre, sauf s'il l'a déjà (ami gardé après un retrait d'un seul côté).
    let mine = st.players[&sid].buddies.find(&aname).cloned();
    let theirs = st.players[&asid].buddies.find(&bname).cloned();
    if mine.as_ref().is_some_and(|e| !e.is_friend()) || theirs.as_ref().is_some_and(|e| !e.is_friend()) {
        send_result(st, sid, buddy_result::ALREADY);
        return Ok(());
    }
    if (mine.is_none() && st.players[&sid].buddies.count(true) >= MAX_ENTRIES) || (theirs.is_none() && st.players[&asid].buddies.count(true) >= MAX_ENTRIES) {
        send_result(st, sid, buddy_result::FULL);
        return Ok(());
    }
    for (owner_sid, owner, other, other_name, known) in [(sid, bcid, acid, aname.clone(), mine.is_some()), (asid, acid, bcid, bname.clone(), theirs.is_some())] {
        if known {
            continue;
        }
        ctx.db
            .characters
            .exec("INSERT IGNORE INTO character_buddy (character_id, other_id, flags) VALUES (?, ?, ?)", (owner, other, buddy_flag::FRIEND))
            .await?;
        let e = Entry { cid: other, name: other_name, flags: buddy_flag::FRIEND, relation: 0 };
        send(st, owner_sid, entry_fields(buddy_op::ADD, owner, &e, true));
        st.players.get_mut(&owner_sid).unwrap().buddies.entries.push(e);
    }
    info!("[amis] {bname} et {aname} sont amis");
    Ok(())
}

/// Op 3 : la cible refuse ; le demandeur l'apprend.
fn reject(st: &mut WorldState, sid: u32, name: &str) {
    let Some(asid) = st.by_name(name) else { return };
    let acid = st.players[&asid].ch.id;
    let me = st.players.get_mut(&sid).unwrap();
    if !me.buddies.requests.remove(&acid) {
        return;
    }
    let bname = me.ch.name.clone();
    send(st, asid, base(buddy_op::REJECT, acid).with(2, bname.as_str()));
    info!("[amis] {bname} refuse la demande de {name}");
}

/// Op 1 sans le bit « ami » : un ignoré de plus, connecté ou non.
async fn add_ignored(ctx: &WorldCtx, st: &mut WorldState, sid: u32, name: &str, blocks: u32) -> anyhow::Result<()> {
    let me = &st.players[&sid];
    let (my_cid, my_name) = (me.ch.id, me.ch.name.clone());
    if !valid_name(name, &my_name) {
        send_result(st, sid, buddy_result::INVALID);
        return Ok(());
    }
    if me.buddies.find(name).is_some() {
        send_result(st, sid, buddy_result::ALREADY);
        return Ok(());
    }
    if me.buddies.count(false) >= MAX_ENTRIES {
        send_result(st, sid, buddy_result::FULL);
        return Ok(());
    }
    let Some((cid, exact)) = find_character(ctx, st, name).await? else {
        send_result(st, sid, buddy_result::OFFLINE_OR_UNKNOWN);
        return Ok(());
    };
    if cid == my_cid || st.players[&sid].buddies.has(cid) {
        send_result(st, sid, if cid == my_cid { buddy_result::INVALID } else { buddy_result::ALREADY });
        return Ok(());
    }
    ctx.db.characters.exec("INSERT IGNORE INTO character_buddy (character_id, other_id, flags) VALUES (?, ?, ?)", (my_cid, cid, blocks)).await?;
    let e = Entry { cid, name: exact, flags: blocks, relation: 0 };
    send(st, sid, entry_fields(buddy_op::ADD, my_cid, &e, online(st, cid)));
    info!("[amis] {my_name} ignore {}", e.name);
    st.players.get_mut(&sid).unwrap().buddies.entries.push(e);
    Ok(())
}

/// Op 4 : retrait d'un ami ou d'un ignoré, chez le demandeur seulement ; une relation « Buddy » avec lui prend fin.
async fn remove(ctx: &WorldCtx, st: &mut WorldState, sid: u32, name: &str) -> anyhow::Result<()> {
    let me = &st.players[&sid];
    let Some(e) = me.buddies.find(name).cloned() else { return Ok(()) };
    let my_cid = me.ch.id;
    if e.relation != relation::NONE {
        end_relation(ctx, st, sid, &e).await?;
    }
    ctx.db.characters.exec("DELETE FROM character_buddy WHERE character_id = ? AND other_id = ?", (my_cid, e.cid)).await?;
    st.players.get_mut(&sid).unwrap().buddies.entries.retain(|x| x.cid != e.cid);
    send(st, sid, entry_fields(buddy_op::REMOVE, my_cid, &e, online(st, e.cid)));
    info!("[amis] {} retire {} de sa liste {}", st.players[&sid].ch.name, e.name, if e.is_friend() { "d'amis" } else { "d'ignorés" });
    Ok(())
}

/// Op 5 : cases de blocage d'un ignoré.
async fn options(ctx: &WorldCtx, st: &mut WorldState, sid: u32, name: &str, flags: u32) -> anyhow::Result<()> {
    let me = st.players.get_mut(&sid).unwrap();
    let my_cid = me.ch.id;
    let Some(e) = me.buddies.entries.iter_mut().find(|e| !e.is_friend() && e.name.to_lowercase() == name.to_lowercase()) else { return Ok(()) };
    e.flags = (e.flags & !buddy_flag::BLOCKS) | (flags & buddy_flag::BLOCKS);
    let e = e.clone();
    ctx.db.characters.exec("UPDATE character_buddy SET flags = ? WHERE character_id = ? AND other_id = ?", (e.flags, my_cid, e.cid)).await?;
    send(st, sid, entry_fields(buddy_op::OPTIONS, my_cid, &e, online(st, e.cid)));
    info!("[amis] {} bloque {} : 0x{:x}", st.players[&sid].ch.name, e.name, e.flags);
    Ok(())
}

/// Op 7 : région où se trouve un ami (-1 hors ligne).
fn region(ctx: &WorldCtx, st: &WorldState, sid: u32, name: &str) {
    let me = &st.players[&sid];
    let Some(e) = me.buddies.find(name).filter(|e| e.is_friend()) else { return };
    let here = st.by_cid.get(&e.cid).and_then(|s| st.players.get(s)).filter(|p| p.in_game).map(|p| p.ch.pos());
    let region = here.and_then(|pos| ctx.map.region(pos.x as f64, pos.z as f64)).map(i64::from).unwrap_or(-1);
    me.send(&schema::BUDDY, entry_fields(buddy_op::REGION, me.ch.id, e, region >= 0).with(4, region));
}

/// Op 15 : ignorés du fichier local du client, ajoutés en base s'ils manquent (sans réponse : le client les a déjà).
async fn merge_list(ctx: &WorldCtx, st: &mut WorldState, sid: u32, list: &[(String, u32)]) -> anyhow::Result<()> {
    let me = st.players.get_mut(&sid).unwrap();
    if std::mem::replace(&mut me.buddies.merged, true) {
        return Ok(());
    }
    let (my_cid, my_name) = (me.ch.id, me.ch.name.clone());
    let mut added = Vec::new();
    for (name, flags) in list {
        let me = &st.players[&sid];
        if me.buddies.count(false) >= MAX_ENTRIES {
            break;
        }
        if !valid_name(name, &my_name) || me.buddies.find(name).is_some() {
            continue;
        }
        let Some((cid, exact)) = find_character(ctx, st, name).await? else { continue };
        if cid == my_cid || st.players[&sid].buddies.has(cid) {
            continue;
        }
        let flags = flags & buddy_flag::BLOCKS;
        ctx.db.characters.exec("INSERT IGNORE INTO character_buddy (character_id, other_id, flags) VALUES (?, ?, ?)", (my_cid, cid, flags)).await?;
        added.push(exact.clone());
        st.players.get_mut(&sid).unwrap().buddies.entries.push(Entry { cid, name: exact, flags, relation: 0 });
    }
    if !added.is_empty() {
        info!("[amis] {my_name} : {} ignoré(s) repris du fichier local ({})", added.len(), added.join(", "));
    }
    Ok(())
}

/// Règles de la relation : `mentor` (niveau, disciples) et `mentee` (niveau, pas de mentor).
pub fn mentor_eligible(cfg: &crate::config::WorldConfig, mentor_level: i32, mentees: usize, mentee_level: i32, mentee_has_mentor: bool) -> bool {
    i64::from(mentor_level) >= cfg.mentor_min_level
        && (mentees as i64) < cfg.mentor_max_mentees
        && (cfg.mentee_min_level..=cfg.mentee_max_level).contains(&i64::from(mentee_level))
        && !mentee_has_mentor
}

/// Les deux joueurs en jeu, amis l'un de l'autre et sans relation : (sid de l'autre, son CID, son nom).
fn mentor_pair(st: &WorldState, sid: u32, name: &str) -> Option<(u32, u32, String)> {
    let me = &st.players[&sid];
    let e = me.buddies.find(name).filter(|e| e.is_friend() && e.relation == relation::NONE)?;
    let osid = *st.by_cid.get(&e.cid)?;
    let other = st.players.get(&osid).filter(|o| o.in_game)?;
    other.buddies.friend(me.ch.id).filter(|x| x.relation == relation::NONE)?;
    Some((osid, other.ch.id, other.ch.name.clone()))
}

/// Op 10 : `sid` propose d'être le mentor de son ami `name`.
fn mentor_request(ctx: &WorldCtx, st: &mut WorldState, sid: u32, name: &str) {
    let Some((osid, ocid, oname)) = mentor_pair(st, sid, name) else {
        return send_result(st, sid, buddy_result::MENTOR_INVALID);
    };
    let (me, other) = (&st.players[&sid], &st.players[&osid]);
    if !mentor_eligible(&ctx.config.world, me.ch.level, me.buddies.mentees(), other.ch.level, other.buddies.has_mentor()) {
        return send_result(st, sid, buddy_result::MENTOR_NOT_ELIGIBLE);
    }
    let (my_cid, my_name) = (me.ch.id, me.ch.name.clone());
    st.players.get_mut(&osid).unwrap().buddies.mentor_requests.insert(my_cid);
    let entry = Entry { cid: my_cid, name: my_name.clone(), flags: buddy_flag::FRIEND, relation: relation::MY_MENTOR };
    send(st, osid, entry_fields(buddy_op::MENTOR_REQUEST, ocid, &entry, true));
    info!("[amis] {my_name} propose d'être le mentor de {oname}");
}

/// Op 12 : `sid` accepte `name` pour mentor ; règles revues au moment de la réponse.
async fn mentor_accept(ctx: &WorldCtx, st: &mut WorldState, sid: u32, name: &str) -> anyhow::Result<()> {
    let Some((msid, mcid, mname)) = mentor_pair(st, sid, name) else {
        send_result(st, sid, buddy_result::MENTOR_INVALID);
        return Ok(());
    };
    if !st.players.get_mut(&sid).unwrap().buddies.mentor_requests.remove(&mcid) {
        return Ok(());
    }
    let (me, mentor) = (&st.players[&sid], &st.players[&msid]);
    if !mentor_eligible(&ctx.config.world, mentor.ch.level, mentor.buddies.mentees(), me.ch.level, me.buddies.has_mentor()) {
        send_result(st, msid, buddy_result::MENTOR_NOT_ELIGIBLE);
        send_result(st, sid, buddy_result::MENTOR_INVALID);
        return Ok(());
    }
    let (my_cid, my_name) = (me.ch.id, me.ch.name.clone());
    for (owner_sid, owner, other, rel) in [(sid, my_cid, mcid, relation::MY_MENTOR), (msid, mcid, my_cid, relation::MY_MENTEE)] {
        ctx.db.characters.exec("UPDATE character_buddy SET relation = ? WHERE character_id = ? AND other_id = ?", (rel, owner, other)).await?;
        let p = st.players.get_mut(&owner_sid).unwrap();
        if let Some(e) = p.buddies.entries.iter_mut().find(|e| e.cid == other) {
            e.relation = rel;
            let e = e.clone();
            send(st, owner_sid, entry_fields(buddy_op::MENTOR_ACCEPT, owner, &e, true));
        }
    }
    info!("[amis] {mname} devient le mentor de {my_name}");
    Ok(())
}

/// Op 13 : `sid` refuse la proposition de `name`.
fn mentor_reject(st: &mut WorldState, sid: u32, name: &str) {
    let Some(asid) = st.by_name(name) else { return };
    let acid = st.players[&asid].ch.id;
    let me = st.players.get_mut(&sid).unwrap();
    if !me.buddies.mentor_requests.remove(&acid) {
        return;
    }
    let (my_cid, my_name) = (me.ch.id, me.ch.name.clone());
    let entry = Entry { cid: my_cid, name: my_name.clone(), flags: buddy_flag::FRIEND, relation: relation::NONE };
    send(st, asid, entry_fields(buddy_op::MENTOR_REJECT, acid, &entry, true));
    info!("[amis] {my_name} refuse {name} pour mentor");
}

/// Op 11 : fin de la relation avec `name`, demandée par l'un ou l'autre.
async fn mentor_end(ctx: &WorldCtx, st: &mut WorldState, sid: u32, name: &str) -> anyhow::Result<()> {
    let Some(e) = st.players[&sid].buddies.find(name).filter(|e| e.relation != relation::NONE).cloned() else {
        send_result(st, sid, buddy_result::MENTOR_INVALID);
        return Ok(());
    };
    end_relation(ctx, st, sid, &e).await
}

/// Relation entre `sid` et l'entrée `e` remise à 0 des deux côtés (en base même hors ligne), op 11 aux joueurs en jeu.
async fn end_relation(ctx: &WorldCtx, st: &mut WorldState, sid: u32, e: &Entry) -> anyhow::Result<()> {
    let (my_cid, my_name) = (st.players[&sid].ch.id, st.players[&sid].ch.name.clone());
    ctx.db
        .characters
        .exec(
            "UPDATE character_buddy SET relation = 0 WHERE (character_id = ? AND other_id = ?) OR (character_id = ? AND other_id = ?)",
            (my_cid, e.cid, e.cid, my_cid),
        )
        .await?;
    let other_sid = st.by_cid.get(&e.cid).copied();
    for (owner_sid, owner, other) in [(Some(sid), my_cid, e.cid), (other_sid, e.cid, my_cid)] {
        let Some(owner_sid) = owner_sid else { continue };
        let Some(p) = st.players.get_mut(&owner_sid) else { continue };
        if let Some(x) = p.buddies.entries.iter_mut().find(|x| x.cid == other) {
            x.relation = relation::NONE;
            let x = x.clone();
            let shown = online(st, other);
            send(st, owner_sid, entry_fields(buddy_op::MENTOR_END, owner, &x, shown));
        }
    }
    info!("[amis] fin de la relation Buddy entre {my_name} et {}", e.name);
    Ok(())
}

/// Entrée en jeu : les deux listes (op 1), la fin de liste (op 9), puis l'état en ligne chez ceux qui l'ont en ami.
pub fn on_enter(st: &WorldState, sid: u32) {
    let Some(p) = st.players.get(&sid) else { return };
    for e in &p.buddies.entries {
        p.send(&schema::BUDDY, entry_fields(buddy_op::ADD, p.ch.id, e, online(st, e.cid)));
    }
    p.send(&schema::BUDDY, base(buddy_op::END_OF_LIST, p.ch.id).with(4, 0));
    announce(st, sid, true);
}

/// Départ du monde : ceux qui l'ont en ami le voient hors ligne.
pub fn on_leave_world(st: &WorldState, sid: u32) {
    announce(st, sid, false);
}

/// Op 6 aux joueurs en jeu qui ont `sid` dans leur liste d'amis.
fn announce(st: &WorldState, sid: u32, is_online: bool) {
    let Some(me) = st.players.get(&sid) else { return };
    for (osid, other) in &st.players {
        if *osid == sid || !other.in_game {
            continue;
        }
        if let Some(e) = other.buddies.entries.iter().find(|e| e.cid == me.ch.id && e.is_friend()) {
            let e = Entry { name: me.ch.name.clone(), ..e.clone() };
            other.send(&schema::BUDDY, entry_fields(buddy_op::ONLINE, other.ch.id, &e, is_online));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use archcore_net::{build_packet, Value};

    fn entry(cid: u32, name: &str, flags: u32) -> Entry {
        Entry { cid, name: name.into(), flags, relation: 0 }
    }

    #[test]
    fn listes_et_blocages() {
        let b = Buddies { entries: vec![entry(1, "Alice", buddy_flag::FRIEND), entry(2, "Bob", buddy_flag::BLOCK_TRADE)], ..Default::default() };
        assert_eq!(b.find("alice").map(|e| e.cid), Some(1));
        assert_eq!((b.count(true), b.count(false)), (1, 1));
        assert!(b.blocks(2, buddy_flag::BLOCK_TRADE));
        assert!(!b.blocks(2, buddy_flag::BLOCK_CHAT));
        assert!(!b.blocks(1, buddy_flag::BLOCK_TRADE), "un ami ne bloque rien");
        assert!(valid_name("Bob", "Alice") && !valid_name("alice", "Alice") && !valid_name("", "Alice"));
        assert!(!valid_name(&"x".repeat(33), "Alice"));
    }

    #[test]
    fn regles_du_mentorat() {
        let mut cfg = crate::config::WorldConfig::default();
        (cfg.mentor_min_level, cfg.mentor_max_mentees, cfg.mentee_min_level, cfg.mentee_max_level) = (50, 3, 1, 30);
        assert!(mentor_eligible(&cfg, 50, 2, 30, false));
        assert!(!mentor_eligible(&cfg, 49, 0, 10, false), "mentor trop bas");
        assert!(!mentor_eligible(&cfg, 60, 3, 10, false), "trois disciples déjà");
        assert!(!mentor_eligible(&cfg, 60, 0, 31, false), "disciple trop haut");
        assert!(!mentor_eligible(&cfg, 60, 0, 10, true), "disciple qui a déjà un mentor");
        let b = Buddies { entries: vec![Entry { relation: relation::MY_MENTEE, ..entry(1, "A", buddy_flag::FRIEND) }, Entry { relation: relation::MY_MENTOR, ..entry(2, "B", buddy_flag::FRIEND) }], ..Default::default() };
        assert_eq!((b.mentees(), b.has_mentor()), (1, true));
    }

    #[test]
    fn paquet_d_une_entree() {
        let e = entry(7, "Alice", buddy_flag::FRIEND);
        let raw = build_packet(&schema::BUDDY, &entry_fields(buddy_op::ADD, 42, &e, true));
        let p = decode_packet(&schema::BUDDY, &raw).unwrap();
        assert_eq!((p.int(0), p.int(1), p.text(2).as_deref()), (Some(1), Some(42), Some("Alice")));
        assert_eq!(p.int(3), Some((buddy_flag::FRIEND | buddy_flag::ONLINE) as i64));
        assert_eq!((p.int(4), p.int(5)), (Some(-1), Some(0)));
        // Champs fixes : 1 + 4 + 33 + 4 + 4 + 4 octets après les drapeaux (le client exige au moins 0x13 octets).
        assert_eq!(raw.len(), 19 + 4 + 50 + 1);
    }

    #[test]
    fn liste_du_fichier_local() {
        let s = &schema::BUDDY_LIST;
        let mut names = vec![0u8; 990];
        names[..5].copy_from_slice(b"Alice");
        names[33..36].copy_from_slice(b"Bob");
        let flags: Vec<Value> = (0..30).map(|i| Value::Int(if i == 1 { 3 } else { 0 })).collect();
        let raw = build_packet(s, &Fields::new(s).with(0, 15).with(1, 42).with(2, 3).with(3, names).with(4, flags));
        let p = decode_packet(s, &raw).unwrap();
        assert_eq!(list_entries(&p.fields), vec![("Alice".to_string(), 0), ("Bob".to_string(), 3)], "le troisième nom est vide");
        // Lu d'abord avec le schéma principal (même type) : ce décodage ne doit pas échouer.
        assert_eq!(decode_packet(&schema::BUDDY, &raw).unwrap().int(0), Some(15));
    }
}
