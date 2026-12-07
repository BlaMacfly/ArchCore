//! Compensations de compte (AgpmLogin ops 17 à 19 ; table `account_compensation`).
//!
//! Relevé dans Archonia (AgcmUILogin) et présent dans le client de l'épisode 8 :
//! * op 17 (`FUN_14072ba00`, rappel 16 → `FUN_1405a32a0`) : la compensation du compte (mini `LOGIN_COMPEN_INFO`) ; un seul
//!   bouton `CTL_BTN_COMPEN0n` sous le personnage sélectionné (`FUN_1405aa820`), s'il y a droit (types 3 et 4 : seulement
//!   les personnages nommés) et qu'aucun autre n'a été retenu ; libellé « Grant item » / « Cancel » ;
//! * clic (`FUN_1405a8dd0`) : `LoginCompenConfirm` puis op 18 (personnage retenu), ou `LoginCompenCancel` puis op 19 ;
//! * à l'entrée en jeu (`FUN_1405a4190` → `FUN_1405a6d40`), le client affiche « LoginCompenItemPaid » pour chaque objet
//!   de la liste du champ 3 (`FUN_1402b2f30` : « TID:quantité » séparés par des virgules, 10 au plus).
//!
//! Choix d'ArchCore (serveur d'origine inconnu) : une compensation à la fois (la plus ancienne non donnée), choix gardé
//! par la connexion de login et inscrit en base à l'entrée dans le monde ; les objets vont dans l'inventaire du
//! personnage à son arrivée (ceux qui ne tiennent pas restent dus pour la prochaine fois). Création par la commande MJ
//! `/compensation`.

use super::{create_item, WorldCtx, WorldState};
use crate::db::{col, Databases};
use crate::info;
use archcore_net::schema::mini;
use archcore_net::{build_mini, Fields};

/// Objets au plus dans une compensation (`FUN_1402b2f30`).
pub const MAX_ITEMS: usize = 10;

/// Compensation en attente d'un compte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub id: u32,
    pub kind: i64,
    pub character_name: String,
    pub items: String,
    pub description: String,
}

impl Pending {
    /// Types 3 et 4 : réservée au personnage nommé (`FUN_1405aa820`).
    pub fn allows(&self, name: &str) -> bool {
        !matches!(self.kind, 3 | 4) || self.character_name == name
    }

    /// Champ 8 de l'op 17.
    pub fn info_mini(&self) -> Vec<u8> {
        let s = &mini::LOGIN_COMPEN_INFO;
        let f = Fields::new(s).with(0, self.id).with(1, self.kind).with(2, self.character_name.as_str()).with(3, self.items.as_str());
        let f = if self.description.is_empty() { f } else { f.with(4, archcore_net::text::encode(&self.description)) };
        build_mini(s, &f)
    }
}

/// « TID:quantité,… » lu comme le client (10 au plus, entrées illisibles écartées).
pub fn parse_items(text: &str) -> Vec<(u32, i64)> {
    text.split(',')
        .filter_map(|e| {
            let (t, n) = e.trim().split_once(':')?;
            Some((t.trim().parse().ok()?, n.trim().parse().ok()?))
        })
        .filter(|(t, n)| *t > 0 && *n > 0)
        .take(MAX_ITEMS)
        .collect()
}

pub fn format_items(items: &[(u32, i64)]) -> String {
    items.iter().map(|(t, n)| format!("{t}:{n}")).collect::<Vec<_>>().join(",")
}

/// La plus ancienne compensation non donnée du compte.
pub async fn pending(db: &Databases, account_id: u32) -> anyhow::Result<Option<Pending>> {
    let row = db
        .characters
        .first(
            "SELECT id, kind, character_name, items, description FROM account_compensation WHERE account_id = ? AND granted_at IS NULL ORDER BY id LIMIT 1",
            (account_id,),
        )
        .await?;
    Ok(row.map(|r| Pending { id: col(&r, "id"), kind: col(&r, "kind"), character_name: col(&r, "character_name"), items: col(&r, "items"), description: col(&r, "description") }))
}

/// Personnage retenu au moment d'entrer dans le monde.
pub async fn choose(db: &Databases, id: u32, cid: u32) -> anyhow::Result<()> {
    db.characters.exec("UPDATE account_compensation SET chosen_character_id = ? WHERE id = ? AND granted_at IS NULL", (cid, id)).await?;
    Ok(())
}

/// Nouvelle compensation pour le compte d'un personnage (commande MJ) ; rend son identifiant.
pub async fn add(db: &Databases, character: &str, items: &[(u32, i64)], description: &str) -> anyhow::Result<Option<u32>> {
    let Some(row) = db.characters.first("SELECT account_id FROM characters WHERE name = ? AND deleted_at IS NULL", (character,)).await? else { return Ok(None) };
    let account: u32 = col(&row, "account_id");
    db.characters
        .exec("INSERT INTO account_compensation (account_id, items, description) VALUES (?, ?, ?)", (account, format_items(items), description))
        .await?;
    let id = db.characters.first("SELECT MAX(id) AS id FROM account_compensation WHERE account_id = ?", (account,)).await?.map(|r| col(&r, "id"));
    Ok(id)
}

/// Arrivée en jeu : les objets des compensations retenues pour ce personnage, dans son inventaire.
pub async fn on_enter(ctx: &WorldCtx, st: &mut WorldState, sid: u32) -> anyhow::Result<()> {
    let Some((cid, name)) = st.players.get(&sid).map(|p| (p.ch.id, p.ch.name.clone())) else { return Ok(()) };
    let rows = ctx.db.characters.rows("SELECT id, items FROM account_compensation WHERE chosen_character_id = ? AND granted_at IS NULL", (cid,)).await?;
    for row in rows {
        let id: u32 = col(&row, "id");
        let items = parse_items(&col::<String>(&row, "items"));
        let mut left = Vec::new();
        for (i, (tid, count)) in items.iter().enumerate() {
            match create_item(ctx, st, &name, *tid, *count, false).await? {
                Ok(_) => {}
                // Inventaire plein : le reste attend la prochaine arrivée en jeu.
                Err("full") => {
                    left = items[i..].to_vec();
                    break;
                }
                Err(_) => {}
            }
        }
        if left.is_empty() {
            ctx.db.characters.exec("UPDATE account_compensation SET granted_at = CURRENT_TIMESTAMP WHERE id = ?", (id,)).await?;
            info!("[compensation] {id} donnée à {name}");
        } else {
            ctx.db.characters.exec("UPDATE account_compensation SET items = ? WHERE id = ?", (format_items(&left), id)).await?;
            info!("[compensation] {id} : inventaire de {name} plein, {} objet(s) restent dus", left.len());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use archcore_net::decode_mini;

    #[test]
    fn liste_d_objets() {
        assert_eq!(parse_items("190:5, 191:1,x,0:3,192:0,193:2"), vec![(190, 5), (191, 1), (193, 2)]);
        assert_eq!(parse_items(&(1..=12).map(|i| format!("{i}:1")).collect::<Vec<_>>().join(",")).len(), MAX_ITEMS);
        assert_eq!(format_items(&[(190, 5), (191, 1)]), "190:5,191:1");
    }

    #[test]
    fn mini_et_droits() {
        let c = Pending { id: 7, kind: 3, character_name: "Alice".into(), items: "190:5".into(), description: "Merci".into() };
        assert!(c.allows("Alice") && !c.allows("Bob"));
        assert!(Pending { kind: 0, ..c.clone() }.allows("Bob"));
        let raw = c.info_mini();
        let m = decode_mini(&mini::LOGIN_COMPEN_INFO, archcore_net::packet::mini_payload(&raw)).unwrap();
        assert_eq!((m.int(0), m.int(1), m.text(2).as_deref(), m.text(3).as_deref()), (Some(7), Some(3), Some("Alice"), Some("190:5")));
    }
}
