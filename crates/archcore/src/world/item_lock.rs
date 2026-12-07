//! Verrou des objets (fenêtre `UI_ItemLock` d'Archonia, bouton cadenas `CONTROL_LockButton` de l'inventaire) : ajout
//! d'Archonia gardé (absent du client de Webzen).
//!
//! ```text
//!   Client → serveur : AGPMITEM op 36, IID (champ 2), CID (4), champ 19 = 0x2000 (Archonia FUN_1407c1a10 puis
//!     FUN_1401ca610, « Confirm » de la fenêtre) pour un objet de l'inventaire (2), du sac du familier (13), de
//!     l'inventaire étendu (15) ou de l'inventaire Cash (51). Chaque demande verrouille ou déverrouille.
//!   Serveur → client : op 36, IID, CID, champ 19 = drapeaux de l'objet (0x2000 verrouillé, 0 sinon) ; à l'entrée en
//!     jeu, après les objets, une op 36 par objet verrouillé.
//! ```
//! Le client montre « Item_Locked_Type » (« Locked ») dans l'info-bulle d'un objet au bit 0x2000. Un objet verrouillé
//! ne se vend pas au marchand (« Sell All » le laisse : texte de la confirmation d'Archonia), ne se détruit pas, ne
//! s'échange pas, ne se met pas en vente et ne part pas par courrier (règles d'ArchCore, déduites de ce texte). En
//! base : `character_items.locked`. Choix d'ArchCore : la demande bascule le seul verrou et la réponse porte les
//! drapeaux complets. Archonia, à la réception de l'op 36 (FUN_1401b0e10), passe le champ 19 au rappel 0x6F
//! d'AgpmItem (abonnement FUN_1401737f0) ; l'abonné, et donc s'il remplace ou bascule, n'a pas été trouvé.

use super::items::{item_op, status_flag_packet, status_flags_update};
use super::{send_system, WorldCtx, WorldState};
use crate::{debug, info};
use archcore_net::Packet;

/// L'objet `iid` du joueur `sid` est verrouillé.
pub fn is_locked(st: &WorldState, sid: u32, iid: u32) -> bool {
    st.players.get(&sid).is_some_and(|p| p.inventory.locked.contains(&iid))
}

/// Refus d'une action qui ferait quitter son personnage à un objet lié par un MJ (`/create … 1`) : message au joueur,
/// vrai si refusé. Règle d'ArchCore : « non échangeable » sans exception, parchemin Marvel compris.
pub fn refuse_bound(st: &WorldState, sid: u32, iid: u32, what: &str) -> bool {
    if !super::items::iid_bound(iid) {
        return false;
    }
    send_system(st, sid, &format!("Objet lié à votre personnage : {what} impossible."));
    true
}

/// Refus d'une action sur un objet verrouillé : message au joueur, vrai si refusé.
pub fn refuse_locked(st: &WorldState, sid: u32, iid: u32, what: &str) -> bool {
    if !is_locked(st, sid, iid) {
        return false;
    }
    send_system(st, sid, &format!("Objet verrouillé : {what} impossible (déverrouillez-le d'abord avec le cadenas de l'inventaire)."));
    true
}

/// À l'entrée en jeu, les objets verrouillés : op 36 (ArchRust) et op 2 au champ 19 (Archonia, qui ignore l'op 36) ;
/// les objets liés par un MJ et non verrouillés : op 2 aux drapeaux de liaison (l'instantané d'entrée n'en porte pas).
pub fn on_enter(st: &WorldState, sid: u32) {
    let Some(p) = st.players.get(&sid) else { return };
    let inv = &p.inventory;
    let held = inv.items.values().chain(inv.equipment.values()).chain(inv.cash.values()).chain(inv.sub.values()).chain(inv.charging.values()).chain(p.bank.items.values());
    for i in held.filter(|i| super::items::iid_bound(i.iid) && !inv.locked.contains(&i.iid)) {
        p.send_raw(status_flags_update(i.iid, i.tid, p.ch.id, false));
    }
    for iid in &p.inventory.locked {
        p.send_raw(status_flag_packet(*iid, p.ch.id, true));
        let held = p.inventory.get_usable(*iid).or_else(|| p.inventory.equipment.values().find(|i| i.iid == *iid)).or_else(|| p.bank.items.get(iid));
        if let Some(tid) = held.map(|i| i.tid) {
            p.send_raw(status_flags_update(*iid, tid, p.ch.id, true));
        }
    }
}

/// AGPMITEM op 36 : verrouille ou déverrouille un objet de l'inventaire, du sac du familier, de l'inventaire étendu
/// ou de l'inventaire Cash.
pub async fn on_request(ctx: &WorldCtx, st: &mut WorldState, sid: u32, p: &Packet) -> anyhow::Result<()> {
    debug_assert_eq!(p.int(0), Some(item_op::UPDATE_STATUS_FLAG));
    let iid = p.int(2).unwrap_or(0) as u32;
    let Some(player) = st.players.get_mut(&sid) else { return Ok(()) };
    let Some(item) = player.inventory.get_usable(iid).cloned() else {
        debug!("[verrou] {} : objet {iid} hors de l'inventaire, ignoré", player.ch.name);
        return Ok(());
    };
    let locked = !player.inventory.locked.contains(&iid);
    ctx.db.characters.exec("UPDATE character_items SET locked = ? WHERE id = ?", (i64::from(locked), iid)).await?;
    if locked {
        player.inventory.locked.insert(iid);
    } else {
        player.inventory.locked.remove(&iid);
    }
    player.send_raw(status_flag_packet(iid, player.ch.id, locked));
    player.send_raw(status_flags_update(iid, item.tid, player.ch.id, locked));
    let label = ctx.catalog.get(item.tid).map(|d| d.name.clone()).unwrap_or_default();
    info!("[verrou] {} {} {label} ({iid})", player.ch.name, if locked { "verrouille" } else { "déverrouille" });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use archcore_net::{decode_packet, schema};

    #[test]
    fn paquet_du_verrou() {
        let p = decode_packet(&schema::ITEM, &status_flag_packet(77, 9, true)).unwrap();
        assert_eq!((p.int(0), p.int(2), p.int(4), p.int(19)), (Some(36), Some(77), Some(9), Some(0x2000)));
        let p = decode_packet(&schema::ITEM, &status_flag_packet(77, 9, false)).unwrap();
        assert_eq!(p.int(19), Some(0));
    }

    /// Archonia remplace ses drapeaux par le champ 19 : l'op 2 porte liaison et verrou ensemble, l'op 0 d'un objet lié
    /// ses bits de liaison (0x1 | 0x8), rien pour un objet ordinaire.
    #[test]
    fn drapeaux_du_champ_19() {
        use crate::world::items::{item_add_of, set_bound_tids, Grid, InventoryItem};
        set_bound_tids([999_001]);
        let p = decode_packet(&schema::ITEM, &status_flags_update(77, 999_001, 9, true)).unwrap();
        assert_eq!((p.int(0), p.int(2), p.int(3), p.int(19)), (Some(2), Some(77), Some(999_001), Some(0x2009)));
        let p = decode_packet(&schema::ITEM, &status_flags_update(78, 999_002, 9, false)).unwrap();
        assert_eq!(p.int(19), Some(0));
        let item = |tid| InventoryItem { iid: 5, tid, count: 1, grid: [0, 0, 0] as Grid, conv: Default::default(), options: Vec::new(), durability: -1 };
        let add = decode_packet(&schema::ITEM, &item_add_of(&item(999_001), 9, 2, Some([0, 0, 0]))).unwrap();
        assert_eq!(add.int(19), Some(0x9));
        let add = decode_packet(&schema::ITEM, &item_add_of(&item(999_002), 9, 2, Some([0, 0, 0]))).unwrap();
        assert_eq!(add.int(19), None);
    }
}
