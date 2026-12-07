//! Serveur de connexion.
//!
//! Flux relevé dans le client ArchLord 64 bits :
//! ```text
//!   AGPMWORLD      op 0  → op 2 : liste des mondes « Nom=Groupe=0=Statut=Drapeau;… »
//!   AGPMLOGIN      op 0  HASHKEY     → clé de 8 caractères (chiffrement RC4 du compte/mot de passe)
//!                  op 1  USER_LOGIN  → op 1 (succès) ou op 15 LOGIN_RESULT (échec)
//!                  op 3  UNION_INFO  → op 3, puis op 4 par personnage, puis op 5
//!                  op 6  CHAR_LIST   → paquet AGPMCHARACTER par personnage (suivi de AGPMGUILD op 8 s'il est
//!                                      d'une guilde : ligne « guilde » de l'écran de sélection), puis op 7
//!                  op 10 CHAR_CREATION_ENTER → personnages de base, puis op 10
//!                  op 11 CREATE_CHAR → op 11, paquet personnage, op 12
//!                  op 13 DELETE_CHAR → op 13
//!                  op 8  WORLD_ENTER → AGSMCHARMANAGER op 11 (clé d'auth) puis op 8 (adresse du monde)
//!                  ← op 17 COMPEN_INFO avant l'op 7 s'il y a une compensation : bouton `CTL_BTN_COMPEN` sous le
//!                    personnage choisi ; op 18 / 19 : personnage retenu ou choix annulé (mini CHAR_INFO, nom) ;
//!                    retenu au moment d'entrer dans le monde, il reçoit les objets à son arrivée (`compensation.rs`)
//! ```

use crate::character::{character_packet, make_factors, CharView, CharacterRow, Templates};
use crate::config::Config;
use crate::db::{col, Databases};
use crate::net::{Connection, Service, SessionHandle};
use crate::{info, warn};
use archcore_net::rc4::capi_crypt;
use archcore_net::schema::{self, char_mgr_op, login_op, login_result, mini, ptype, world_op};
use archcore_net::{build_mini, decode_mini, Fields, Packet};
use async_trait::async_trait;
use rand::Rng;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

const MAX_CHARACTERS: usize = 3;
/// Race de la scène de création envoyée au client (1 = Humain ; le client n'accepte que 1 ou 2).
const CREATION_RACE: i64 = 1;
/// CID réservés aux modèles de l'écran de création (jamais ceux des vrais personnages).
const CREATION_CID_BASE: u32 = 0x7f00_0000;
const HASHKEY_ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

#[derive(Clone, Debug)]
pub struct WorldEntry {
    pub name: String,
    pub address: String,
    pub status: u32,
    pub flag: u32,
    pub group_name: String,
}

pub struct LoginService {
    db: Databases,
    templates: Arc<Templates>,
    config: Arc<Config>,
    worlds: RwLock<Vec<WorldEntry>>,
}

/// Case d'équipement de départ de CharacterDataTable.txt : `TID` ou `TID;quantité`.
fn starting_item(text: &str) -> Option<(u32, i64)> {
    let mut it = text.split(';').map(str::trim);
    let tid = it.next()?.parse::<u32>().ok().filter(|&t| t > 0)?;
    let count = it.next().and_then(|c| c.parse::<i64>().ok()).filter(|&c| c > 0).unwrap_or(1);
    Some((tid, count))
}

pub fn sha256_hex(s: &[u8]) -> String {
    Sha256::digest(s).iter().map(|b| format!("{b:02x}")).collect()
}

fn make_hash_key() -> String {
    let mut rng = rand::thread_rng();
    (0..8).map(|_| HASHKEY_ALPHABET[rng.gen_range(0..HASHKEY_ALPHABET.len())] as char).collect()
}

impl LoginService {
    pub fn new(db: Databases, templates: Arc<Templates>, config: Arc<Config>) -> Self {
        LoginService { db, templates, config, worlds: RwLock::new(Vec::new()) }
    }

    pub async fn refresh_world_list(&self) -> anyhow::Result<()> {
        let rows = self
            .db
            .auth
            .rows(
                "SELECT w.id, w.name, w.address, w.status, w.flag, g.name AS group_name FROM world w JOIN server_group g ON g.id = w.group_id ORDER BY g.id, w.id",
                (),
            )
            .await?;
        let list: Vec<WorldEntry> = rows
            .iter()
            .map(|r| WorldEntry {
                name: col(r, "name"),
                address: col(r, "address"),
                status: col(r, "status"),
                flag: col(r, "flag"),
                group_name: col(r, "group_name"),
            })
            .collect();
        let desc: Vec<String> = list.iter().map(|w| format!("{}@{}", w.name, w.address)).collect();
        info!("[login] {} monde(s) : {}", list.len(), desc.join(", "));
        *self.worlds.write().unwrap() = list;
        Ok(())
    }

    fn world_list_string(&self) -> String {
        self.worlds.read().unwrap().iter().map(|w| format!("{}={}=0={}={};", w.name, w.group_name, w.status, w.flag)).collect()
    }

    fn world_address(&self, name: &str) -> Option<String> {
        let worlds = self.worlds.read().unwrap();
        worlds.iter().find(|w| w.name == name).or(worlds.first()).map(|w| w.address.clone())
    }
}

impl Service for Arc<LoginService> {
    fn handles(&self, t: u8) -> bool {
        t == ptype::WORLD || t == ptype::LOGIN || t == ptype::RETURN_TO_LOGIN || t == ptype::ARCHCORE_EXT
    }
    fn connect(&self, _session: &SessionHandle) -> Box<dyn Connection> {
        Box::new(LoginConn {
            svc: self.clone(),
            hash_key: None,
            account: None,
            characters: Vec::new(),
            compen: None,
            compen_choice: None,
            guilds: HashMap::new(),
            world: String::new(),
            returning: false,
        })
    }
}

struct LoginConn {
    svc: Arc<LoginService>,
    hash_key: Option<String>,
    account: Option<(u32, String)>,
    characters: Vec<CharacterRow>,
    /// Compensation offerte au compte (la plus ancienne non donnée) et personnage retenu pour elle (op 18).
    compen: Option<crate::world::compensation::Pending>,
    compen_choice: Option<String>,
    /// Op 8 de guilde des personnages du compte membres d'une guilde, par CID.
    guilds: HashMap<u32, Vec<u8>>,
    world: String,
    /// Retour à la sélection des personnages (AgpmReturnToLogin op 6 accepté) : l'op 7 suit la connexion réussie.
    returning: bool,
}

fn login(map: impl FnOnce(Fields) -> Fields) -> Fields {
    map(Fields::new(&schema::LOGIN))
}

fn char_info(map: impl FnOnce(Fields) -> Fields) -> Vec<u8> {
    build_mini(&mini::LOGIN_CHAR_INFO, &map(Fields::new(&mini::LOGIN_CHAR_INFO)))
}

#[async_trait]
impl Connection for LoginConn {
    async fn on_packet(&mut self, s: &SessionHandle, p: Packet) -> anyhow::Result<()> {
        match p.header.ptype {
            ptype::WORLD => self.on_world(s, &p),
            ptype::ARCHCORE_EXT => self.on_ext(s, &p).await,
            ptype::RETURN_TO_LOGIN => self.on_return(s, &p).await,
            _ => self.on_login(s, &p).await,
        }
    }
}

impl LoginConn {
    /// Extensions ArchRust sur la connexion de login (capacité `language/1`) : `SET_LANGUAGE` change le
    /// souhait de la connexion et, une fois authentifié, celui du compte. Les textes se demandent au monde.
    async fn on_ext(&mut self, s: &SessionHandle, p: &Packet) -> anyhow::Result<()> {
        use archcore_net::schema::{ext_op, ext_result};
        let request_id = p.int(1).unwrap_or(0);
        match p.int(0).unwrap_or(-1) {
            ext_op::SET_LANGUAGE => {
                let wish = crate::ext::language_field(p).filter(|_| s.has_capability(crate::ext::LANGUAGE));
                let Some(wish) = wish else {
                    s.send(&schema::ARCHCORE_EXT, crate::ext::result(request_id, ext_result::INVALID_REQUEST));
                    return Ok(());
                };
                s.set_language(Some(wish.clone()));
                let summary = crate::locale::summary();
                let applied = summary.pick(Some(&wish));
                info!("[login] #{} langue {wish} (appliquée : {applied})", s.id());
                s.send(&schema::ARCHCORE_EXT, crate::ext::language_ack(request_id, &applied, &summary.available_list()));
                if let Some((id, _)) = &self.account {
                    crate::locale::save_account_language(&self.svc.db, *id, &wish).await;
                }
            }
            ext_op::TEXT_REQUEST => s.send(&schema::ARCHCORE_EXT, crate::ext::result(request_id, ext_result::NOT_AVAILABLE)),
            op => warn!("[login] #{} opération d'extension {op} ignorée", s.id()),
        }
        Ok(())
    }

    fn on_world(&mut self, s: &SessionHandle, p: &Packet) -> anyhow::Result<()> {
        match p.int(0).unwrap_or(-1) {
            world_op::SERVER_LIST_REQ => {
                let mut list = archcore_net::text::encode(&self.svc.world_list_string());
                list.push(0);
                let ws = &schema::WORLD;
                s.send(ws, Fields::new(ws).with(0, world_op::SERVER_LIST_ANS).with(3, list));
            }
            world_op::SERVER_EXTRA => {}
            op => warn!("[login] #{} AGPMWORLD op {op} non géré", s.id()),
        }
        Ok(())
    }

    async fn on_login(&mut self, s: &SessionHandle, p: &Packet) -> anyhow::Result<()> {
        match p.int(0).unwrap_or(-1) {
            login_op::HASHKEY => {
                let key = make_hash_key();
                s.send(&schema::LOGIN, login(|f| f.with(0, login_op::HASHKEY).with(1, key.as_str())));
                self.hash_key = Some(key);
                Ok(())
            }
            login_op::USER_LOGIN => self.user_login(s, p).await,
            login_op::UNION_INFO => self.union_info(s, p),
            login_op::CHAR_LIST => self.char_list(s),
            login_op::CHAR_CREATION_ENTER => self.char_creation_enter(s, p),
            login_op::CREATE_CHAR => self.create_char(s, p).await,
            login_op::DELETE_CHAR => self.delete_char(s, p).await,
            login_op::WORLD_ENTER => self.world_enter(s, p).await,
            login_op::COMPEN_SELECT => {
                self.compen_select(s, p, true);
                Ok(())
            }
            login_op::COMPEN_CANCEL => {
                self.compen_select(s, p, false);
                Ok(())
            }
            op => {
                warn!("[login] #{} AGPMLOGIN op {op} non géré", s.id());
                Ok(())
            }
        }
    }

    /// AgpmReturnToLogin op 6 (2 compte, 5 clé remise par le monde, `world/return_login.rs`) : clé valable consommée,
    /// puis clé de hachage comme à une connexion ordinaire ; sinon refus (identifiants incorrects).
    async fn on_return(&mut self, s: &SessionHandle, p: &Packet) -> anyhow::Result<()> {
        use crate::world::return_login::op;
        if p.int(0) != Some(op::RECONNECT_LOGIN_SERVER) {
            warn!("[login] #{} AgpmReturnToLogin op {:?} non géré", s.id(), p.int(0));
            return Ok(());
        }
        let username = p.text(2).unwrap_or_default().trim().to_string();
        let key = p.int(5).unwrap_or(0);
        let db = &self.svc.db.auth;
        let row = db
            .first("SELECT id FROM account WHERE username = ? AND return_key = ? AND return_key_until > NOW()", (username.clone(), key))
            .await?
            .filter(|_| key > 0);
        // La clé ne sert qu'une fois, valable ou non.
        db.exec("UPDATE account SET return_key = NULL, return_key_until = NULL WHERE username = ?", (username.clone(),)).await?;
        if row.is_none() {
            info!("[login] #{} retour à la sélection refusé pour {username:?} (clé inconnue ou échue)", s.id());
            self.send_login_result(s, login_result::INCORRECT_USER);
            return Ok(());
        }
        info!("[login] #{} {username} revient à la sélection des personnages", s.id());
        self.returning = true;
        let hash = make_hash_key();
        s.send(&schema::LOGIN, login(|f| f.with(0, login_op::HASHKEY).with(1, hash.as_str())));
        self.hash_key = Some(hash);
        Ok(())
    }

    fn send_login_result(&self, s: &SessionHandle, result: i64) {
        let info = char_info(|f| f);
        s.send(&schema::LOGIN, login(|f| f.with(0, login_op::LOGIN_RESULT).with(8, info).with(10, result)));
    }

    async fn user_login(&mut self, s: &SessionHandle, p: &Packet) -> anyhow::Result<()> {
        let Some(hash_key) = self.hash_key.clone() else {
            warn!("[login] #{} login sans clé de hachage", s.id());
            self.send_login_result(s, login_result::GIBBERISH);
            return Ok(());
        };
        let acct_len = p.int(3).unwrap_or(0);
        let pw_len = p.int(5).unwrap_or(0);
        let acct_raw = p.bytes(2).unwrap_or_default().to_vec();
        let pw_raw = p.bytes(4).unwrap_or_default();
        if acct_len <= 0 || acct_len > 48 || pw_len <= 0 || pw_len > 64 {
            self.send_login_result(s, login_result::GIBBERISH);
            return Ok(());
        }
        let username = archcore_net::text::decode(&capi_crypt(hash_key.as_bytes(), &acct_raw[..(acct_len as usize).min(acct_raw.len())]));
        let password = capi_crypt(hash_key.as_bytes(), &pw_raw[..(pw_len as usize).min(pw_raw.len())]);
        info!("[login] #{} tentative de connexion : {username:?}", s.id());

        let row = self
            .svc
            .db
            .auth
            .first(
                // Bannissement en cours : table account_banned, ou ancienne colonne banned_until (lue encore une version).
                "SELECT id, username, password_hash, \
                 ((banned_until IS NOT NULL AND banned_until > NOW()) \
                  OR EXISTS (SELECT 1 FROM account_banned b WHERE b.account_id = account.id AND b.active = 1 \
                             AND (b.banned_until IS NULL OR b.banned_until > NOW()))) AS banned \
                 FROM account WHERE username = ?",
                (username.clone(),),
            )
            .await?;
        let ok = row.as_ref().is_some_and(|r| col::<String>(r, "password_hash").to_lowercase() == sha256_hex(&password));
        let Some(row) = row.filter(|_| ok) else {
            info!("[login] #{} identifiants refusés pour {username:?}", s.id());
            self.send_login_result(s, login_result::INCORRECT_USER);
            return Ok(());
        };
        if col::<i64>(&row, "banned") != 0 {
            self.send_login_result(s, login_result::TOO_MANY_ATTEMPTS);
            return Ok(());
        }
        let (id, name): (u32, String) = (col(&row, "id"), col(&row, "username"));
        self.svc.db.auth.exec("UPDATE account SET last_login = NOW(), last_ip = ? WHERE id = ?", (s.ip().to_string(), id)).await?;
        // Langue annoncée au HELLO par un client ArchRust : elle suit le compte (clients d'origine compris).
        if let Some(lang) = s.language() {
            crate::locale::save_account_language(&self.svc.db, id, &lang).await;
        }
        self.account = Some((id, name.clone()));
        self.load_characters().await?;
        info!("[login] #{} {name} authentifié ({} personnage(s))", s.id(), self.characters.len());
        s.send(&schema::LOGIN, login(|f| f.with(0, login_op::USER_LOGIN).with(2, acct_raw).with(14, 0).with(15, 0)));
        // Retour depuis le monde : le client reprend à la liste de ses personnages (AgpmReturnToLogin op 7).
        if std::mem::take(&mut self.returning) {
            s.send_raw(crate::world::return_login::end_packet());
        }
        Ok(())
    }

    async fn load_characters(&mut self) -> anyhow::Result<()> {
        let Some((id, _)) = &self.account else { return Ok(()) };
        let rows = self
            .svc
            .db
            .characters
            .rows("SELECT * FROM characters WHERE account_id = ? AND deleted_at IS NULL ORDER BY slot", (*id,))
            .await?;
        self.characters = rows.iter().map(CharacterRow::from_row).collect();
        self.guilds = crate::world::guild::login_char_data(&self.svc.db, *id).await.unwrap_or_else(|e| {
            warn!("[login] guildes des personnages non lues : {e}");
            HashMap::new()
        });
        self.compen = crate::world::compensation::pending(&self.svc.db, *id).await.unwrap_or_else(|e| {
            warn!("[login] compensations non lues : {e}");
            None
        });
        self.compen_choice = None;
        Ok(())
    }

    fn require_account(&self, s: &SessionHandle) -> bool {
        if self.account.is_none() {
            warn!("[login] #{} requête avant authentification", s.id());
            s.close();
            return false;
        }
        true
    }

    fn union_info(&mut self, s: &SessionHandle, p: &Packet) -> anyhow::Result<()> {
        if !self.require_account(s) {
            return Ok(());
        }
        self.world = p.text(7).unwrap_or_default();
        // Le client range ce champ comme race courante de l'écran de connexion : le bouton « Créer »
        // n'envoie la demande op 10 que pour la race 1 ou 2.
        s.send(&schema::LOGIN, login(|f| f.with(0, login_op::UNION_INFO).with(8, char_info(|i| i.with(4, CREATION_RACE)))));
        let count = self.characters.len();
        for ch in &self.characters {
            let info = char_info(|i| i.with(1, ch.name.as_str()).with(2, count).with(3, ch.slot));
            s.send(&schema::LOGIN, login(|f| f.with(0, login_op::CHAR_NAME).with(8, info)));
        }
        let user = self.account.as_ref().map(|a| a.1.clone()).unwrap_or_default();
        s.send(&schema::LOGIN, login(|f| f.with(0, login_op::CHAR_NAME_FINISH).with(2, user.as_str())));
        Ok(())
    }

    fn character_packet(&self, ch: &CharacterRow, status: i64, is_new: i64) -> anyhow::Result<Vec<u8>> {
        let tpl = self.svc.templates.get(ch.template_id).ok_or_else(|| anyhow::anyhow!("template {} inconnu pour {}", ch.template_id, ch.name))?;
        let mut view = CharView::from(ch);
        view.status = status;
        view.is_new = is_new;
        Ok(character_packet(&view, &make_factors(tpl, Some(ch)), 0))
    }

    fn char_list(&mut self, s: &SessionHandle) -> anyhow::Result<()> {
        if !self.require_account(s) {
            return Ok(());
        }
        for ch in &self.characters {
            s.send_raw(self.character_packet(ch, 0, 0)?);
            if let Some(p) = self.guilds.get(&ch.id) {
                s.send_raw(p.clone());
            }
        }
        let user = self.account.as_ref().map(|a| a.1.clone()).unwrap_or_default();
        if let Some(c) = &self.compen {
            s.send(&schema::LOGIN, login(|f| f.with(0, login_op::COMPEN_INFO).with(2, user.as_str()).with(8, c.info_mini())));
        }
        s.send(&schema::LOGIN, login(|f| f.with(0, login_op::CHAR_LIST_FINISH).with(2, user.as_str()).with(6, 0)));
        Ok(())
    }

    /// Op 18 / 19 : personnage retenu pour la compensation, ou choix annulé (`FUN_14072cb50` d'Archonia).
    fn compen_select(&mut self, s: &SessionHandle, p: &Packet, select: bool) {
        if !self.require_account(s) {
            return;
        }
        let name = Self::info_values(p).text(1).unwrap_or_default().trim().to_string();
        let Some(c) = &self.compen else { return };
        if !select {
            self.compen_choice = None;
            return;
        }
        if self.characters.iter().any(|ch| ch.name == name) && c.allows(&name) {
            info!("[login] #{} compensation {} attribuée à {name}", s.id(), c.id);
            self.compen_choice = Some(name);
        }
    }

    fn char_creation_enter(&mut self, s: &SessionHandle, p: &Packet) -> anyhow::Result<()> {
        if !self.require_account(s) {
            return Ok(());
        }
        let mut fake_id = CREATION_CID_BASE;
        for tid in &self.svc.templates.base {
            let Some(tpl) = self.svc.templates.get(*tid) else {
                warn!("[login] template de base {tid} absent");
                continue;
            };
            let view = CharView { id: fake_id, template_id: *tid, name: tpl.name.clone(), status: 2, ..Default::default() };
            fake_id += 1;
            s.send_raw(character_packet(&view, &make_factors(tpl, None), 0));
        }
        let asked = p.bytes(8).and_then(|b| decode_mini(&mini::LOGIN_CHAR_INFO, b).ok()).and_then(|i| i.int(5));
        info!(
            "[login] #{} écran de création (race {}) : {} modèle(s) de base",
            s.id(),
            asked.map(|r| r.to_string()).unwrap_or("?".into()),
            self.svc.templates.base.len()
        );
        let race = asked.filter(|&r| r != 0).unwrap_or(CREATION_RACE);
        s.send(&schema::LOGIN, login(|f| f.with(0, login_op::CHAR_CREATION_ENTER).with(8, char_info(|i| i.with(2, 15).with(5, race)))));
        Ok(())
    }

    fn info_values(p: &Packet) -> Fields {
        p.bytes(8).and_then(|b| decode_mini(&mini::LOGIN_CHAR_INFO, b).ok()).unwrap_or_else(|| Fields::new(&mini::LOGIN_CHAR_INFO))
    }

    /// Coiffure ou visage choisi à la création, contrôlé par `customize::creation_value` contre les lignes du modèle ;
    /// table illisible (pas encore créée) : valeur gardée.
    async fn creation_look(&self, tid: u32, kind: u8, number: i64) -> i32 {
        let number = number.clamp(-1, 255) as i32;
        let sql = "SELECT number, case_kind FROM character_customize WHERE character_tid = ? AND kind = ?";
        match self.svc.db.world.rows(sql, (tid, kind)).await {
            Ok(rows) => {
                let rows: Vec<(i32, i32)> = rows.iter().map(|r| (crate::db::col(r, "number"), crate::db::col(r, "case_kind"))).collect();
                crate::world::customize::creation_value(&rows, number).max(0)
            }
            Err(e) => {
                warn!("[login] coiffures et visages illisibles ({e:#}) : apparence gardée");
                number.max(0)
            }
        }
    }

    async fn create_char(&mut self, s: &SessionHandle, p: &Packet) -> anyhow::Result<()> {
        if !self.require_account(s) {
            return Ok(());
        }
        let info = Self::info_values(p);
        let tid = info.int(0).unwrap_or(0) as u32;
        let name = info.text(1).unwrap_or_default().trim().to_string();
        let asked = (info.int(6).unwrap_or(0), info.int(7).unwrap_or(0));
        info!("[login] #{} création : {name:?} tid={tid} hair={} face={}", s.id(), asked.0, asked.1);
        // Coiffure et visage proposés à la création pour ce modèle (character_customize, Case 0 ou 2), sinon 0.
        let hair = self.creation_look(tid, crate::world::customize::kind::HAIR, asked.0).await as i64;
        let face = self.creation_look(tid, crate::world::customize::kind::FACE, asked.1).await as i64;
        if (hair, face) != asked {
            warn!("[login] #{} apparence {asked:?} non proposée à la création pour le modèle {tid} : coiffure {hair}, visage {face}", s.id());
        }
        // Seuls les modèles de l'écran de création sont acceptés (pas un monstre ni une évolution du Scion).
        let tpl = self.svc.templates.get(tid).cloned().filter(|_| self.svc.templates.base.contains(&tid));
        let Some(tpl) = tpl else {
            self.send_login_result(s, login_result::NAME_TAKEN);
            return Ok(());
        };
        if self.characters.len() >= MAX_CHARACTERS {
            self.send_login_result(s, login_result::FULL_SLOT);
            return Ok(());
        }
        if !name_allowed(&name) {
            info!("[login] #{} nom {name:?} refusé", s.id());
            self.send_login_result(s, login_result::UNMAKABLE_CHAR_NAME);
            return Ok(());
        }
        if self.svc.db.characters.first("SELECT id FROM characters WHERE name = ?", (name.clone(),)).await?.is_some() {
            self.send_login_result(s, login_result::NAME_TAKEN);
            return Ok(());
        }
        let mut slot = 0;
        while self.characters.iter().any(|c| c.slot == slot) {
            slot += 1;
        }
        let starts = &self.svc.config.world.start_positions;
        let start = starts.get(&tpl.race.to_string()).or_else(|| starts.get("1")).cloned().unwrap_or_default();
        info!("[login] #{} {name} apparaîtra à {} (race {})", s.id(), start.village.as_deref().unwrap_or("?"), tpl.race);
        let account_id = self.account.as_ref().unwrap().0;
        let level = if tpl.level != 0 { tpl.level } else { 1 };
        // Points pleins au niveau de départ (croissance du modèle).
        let (hp, mp, sp) = tpl.max_points(level);
        let new_id = self
            .svc
            .db
            .characters
            .exec(
                "INSERT INTO characters (account_id, slot, name, template_id, level, hp, mp, sp, pos_x, pos_y, pos_z, hair, face) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)",
                vec![
                    mysql_async::Value::from(account_id),
                    slot.into(),
                    name.clone().into(),
                    tid.into(),
                    level.into(),
                    hp.into(),
                    mp.into(),
                    sp.into(),
                    start.x.into(),
                    start.y.into(),
                    start.z.into(),
                    hair.into(),
                    face.into(),
                ],
            )
            .await? as u32;
        self.give_starting_items(new_id, tid).await?;
        self.load_characters().await?;
        let Some(ch) = self.characters.iter().find(|c| c.id == new_id).cloned() else {
            anyhow::bail!("personnage {name} introuvable après création");
        };
        let count = self.characters.len();
        s.send(&schema::LOGIN, login(|f| f.with(0, login_op::CREATE_CHAR).with(8, char_info(|i| i.with(1, name.as_str()).with(2, count).with(3, slot)))));
        s.send_raw(self.character_packet(&ch, 1, 1)?);
        s.send(&schema::LOGIN, login(|f| f.with(0, login_op::CREATE_CHAR_FINISH).with(6, ch.id)));
        Ok(())
    }

    /// Équipement de départ d'Archonia (CharacterDataTable.txt) : l'arme de la colonne `Weapon` portée,
    /// les objets de `Item1`…`Item4` (`TID` ou `TID;quantité`) dans le premier sac, en piles limitées
    /// à la taille de pile de l'objet.
    async fn give_starting_items(&self, character_id: u32, tid: u32) -> anyhow::Result<()> {
        use crate::world::items::{stored_status, EquipData, INSERT_ITEM, INVENTORY};
        let db = &self.svc.db;
        let Some(row) = db.world.first("SELECT data FROM character_data_table WHERE tid = ?", (tid,)).await? else {
            return Ok(());
        };
        let data: serde_json::Value = serde_json::from_str(&col::<String>(&row, "data")).unwrap_or_default();
        let entry = |k: &str| data.get(k).and_then(|v| v.as_str()).and_then(starting_item);
        let item = |t: u32| async move { db.world.first("SELECT stack, raw FROM item_data WHERE tid = ?", (t,)).await };
        let mut given = Vec::new();
        if let Some((weapon, _)) = entry("Weapon") {
            let raw = item(weapon).await?.and_then(|r| serde_json::from_str::<serde_json::Value>(&col::<String>(&r, "raw")).ok());
            match raw.as_ref().and_then(EquipData::from_raw) {
                Some(e) => {
                    db.characters.exec(INSERT_ITEM, (character_id, weapon, stored_status::EQUIP, e.part, 0, 0, 1)).await?;
                    given.push(weapon);
                }
                None => warn!("[login] arme de départ {weapon} du modèle {tid} introuvable ou non portable"),
            }
        }
        let mut slot = 0i64;
        for k in ["Item1", "Item2", "Item3", "Item4"] {
            let Some((t, mut count)) = entry(k) else { continue };
            let Some(r) = item(t).await? else {
                warn!("[login] objet de départ {t} du modèle {tid} introuvable");
                continue;
            };
            let stack = col::<i64>(&r, "stack").max(1);
            while count > 0 && slot < INVENTORY.1 * INVENTORY.2 {
                let n = count.min(stack);
                db.characters.exec(INSERT_ITEM, (character_id, t, stored_status::INVENTORY, 0, slot / INVENTORY.2, slot % INVENTORY.2, n)).await?;
                count -= n;
                slot += 1;
            }
            given.push(t);
        }
        info!("[login] équipement de départ du personnage {character_id} : {given:?}");
        Ok(())
    }

    async fn delete_char(&mut self, s: &SessionHandle, p: &Packet) -> anyhow::Result<()> {
        if !self.require_account(s) {
            return Ok(());
        }
        let name = Self::info_values(p).text(1).unwrap_or_default().trim().to_string();
        let Some(ch) = self.characters.iter().find(|c| c.name == name).cloned() else { return Ok(()) };
        // Un chef de guilde doit d'abord dissoudre sa guilde ; un simple membre la quitte.
        let db = &self.svc.db.characters;
        if db.first("SELECT 1 FROM guild_member WHERE character_id = ? AND `rank` = 10", (ch.id,)).await?.is_some() {
            self.send_login_result(s, login_result::CANT_DELETE_GUILD_MASTER);
            return Ok(());
        }
        db.atomic(vec![
            ("DELETE FROM guild_member WHERE character_id = ?", (ch.id,).into()),
            ("DELETE FROM character_ui_status WHERE character_id = ?", (ch.id,).into()),
            ("DELETE FROM character_quickbelt WHERE character_id = ?", (ch.id,).into()),
            // « nom#id » libère le nom ; le nom est raccourci pour tenir dans VARCHAR(48).
            ("UPDATE characters SET deleted_at = NOW(), name = CONCAT(LEFT(name, 47 - CHAR_LENGTH(id)), '#', id) WHERE id = ?", (ch.id,).into()),
        ])
        .await?;
        self.load_characters().await?;
        info!("[login] #{} personnage supprimé : {name}", s.id());
        s.send(&schema::LOGIN, login(|f| f.with(0, login_op::DELETE_CHAR).with(8, char_info(|i| i.with(1, name.as_str())))));
        Ok(())
    }

    async fn world_enter(&mut self, s: &SessionHandle, p: &Packet) -> anyhow::Result<()> {
        if !self.require_account(s) {
            return Ok(());
        }
        let name = Self::info_values(p).text(1).unwrap_or_default().trim().to_string();
        let Some(ch) = self.characters.iter().find(|c| c.name == name).cloned() else {
            warn!("[login] #{} entrée monde pour un personnage inconnu {name:?}", s.id());
            return Ok(());
        };
        let Some(address) = self.svc.world_address(&self.world) else {
            crate::error!("[login] aucune adresse de monde pour {:?}", self.world);
            return Ok(());
        };
        let (account_id, username) = self.account.clone().unwrap();
        // Clé d'entrée unique (index uq_account_auth_token) : nouveau tirage si elle est déjà prise.
        let mut tries = 0;
        let auth_key = loop {
            let key: i32 = rand::thread_rng().gen_range(1..i32::MAX);
            match self.svc.db.auth.exec("UPDATE account SET auth_token = ? WHERE id = ?", (key, account_id)).await {
                Ok(_) => break key,
                Err(e) if tries < 5 && e.to_string().contains("1062") => tries += 1,
                Err(e) => return Err(e),
            }
        };
        // Compensation retenue pour ce personnage : donnée à son arrivée en jeu.
        if let (Some(c), Some(chosen)) = (&self.compen, &self.compen_choice) {
            if *chosen == ch.name {
                crate::world::compensation::choose(&self.svc.db, c.id, ch.id).await?;
            }
        }
        let full_name = format!("{}#{}", ch.name, self.world);
        let cm = &schema::CHAR_MANAGER;
        s.send(cm, Fields::new(cm).with(0, char_mgr_op::AUTH_KEY).with(3, full_name.as_str()).with(6, auth_key));
        let info = char_info(|i| i.with(0, ch.template_id).with(1, full_name.as_str()));
        let server_info = build_mini(&mini::LOGIN_SERVER_INFO, &Fields::new(&mini::LOGIN_SERVER_INFO).with(0, address.as_str()));
        // Le client : CHAR_INFO au champ 8, SERVER_INFO au champ 9, CID du personnage au champ 6.
        s.send(&schema::LOGIN, login(|f| f.with(0, login_op::WORLD_ENTER).with(6, ch.id).with(8, info).with(9, server_info)));
        info!("[login] #{} {username} → monde {} ({address}) avec {}", s.id(), self.world, ch.name);
        Ok(())
    }
}


/// Nom de personnage permis : 4 à 16 lettres ou chiffres ASCII, sans « GM » en tête ni « Admin » (casse ignorée), qui
/// font passer pour un membre de l'équipe. Un `#` (que le jeu coupe) ou une espace sont refusés.
pub fn name_allowed(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    (4..=16).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric()) && !lower.starts_with("gm") && !lower.contains("admin")
}

#[cfg(test)]
mod tests {
    #[test]
    fn noms_permis() {
        use super::name_allowed;
        assert!(name_allowed("Grokk") && name_allowed("Elf2026") && name_allowed("Ragman"));
        assert!(!name_allowed("Bla"), "3 lettres");
        assert!(!name_allowed("Abcdefghijklmnopq"), "17 lettres");
        assert!(!name_allowed("Grokk#3") && !name_allowed("Le Grand") && !name_allowed("Éloïse"));
        assert!(!name_allowed("GmTest") && !name_allowed("gmBob") && !name_allowed("TheAdmin"));
    }

    #[test]
    fn empreinte_sha256() {
        assert_eq!(super::sha256_hex(b"test"), "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08");
    }

    #[test]
    fn equipement_de_depart() {
        assert_eq!(super::starting_item("11"), Some((11, 1)));
        assert_eq!(super::starting_item("194;500"), Some((194, 500)));
        assert_eq!(super::starting_item(""), None);
        assert_eq!(super::starting_item("0"), None);
    }
}
