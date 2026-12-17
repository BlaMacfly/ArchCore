//! Guildes (AgpmGuild, 0x15) et gestionnaires de guilde (AgpmEventGuild, 0x39).
//!
//! ```text
//!   Gestionnaire (PNJ à fonction 23) : op 0 (événement) ← op 1 (accord : le client ouvre la création).
//!   op 0  création : nom (champ 2, lettres et chiffres), mot de passe (9). Niveau 20, prix et taille de la
//!         première ligne de guildmaxmember.txt. ← op 0 (guilde), op 8 (membre lié au CID), message 11.
//!   op 1  invitation par le chef ou le second : nom de l'invité dans le membre (16) → op 1 à l'invité.
//!   op 2  refus de l'invité (nom de la guilde) → message 14 au chef.
//!   op 3  adhésion : sans guilde, nom de la guilde au champ 2 — membre si invité, sinon demande d'adhésion
//!         (rang 2) ; dans la guilde, le chef ou le second accepte la demande du membre nommé (16).
//!   op 4  départ : un membre le demande (rang 3, message 50) ; un demandeur d'adhésion part aussitôt.
//!   op 29 départ accepté par le chef ou le second (membre 16) ; sans réponse, il se fait au bout d'un jour.
//!   op 5  exclusion par le chef ou le second (membre 16).
//!         Départ et exclusion sont refusés dans une zone de siège en guerre (message 97, client de Webzen).
//!   op 6  dissolution par le chef, avec le mot de passe donné à la création.
//!   op 7  agrandissement par le chef (20 membres au moins) : taille suivante (champ 7), payée selon
//!         guildmaxmember.txt ; ← op 7 à toute la guilde, code 44 si l'or manque.
//!   op 9  annonce (champ 10), par le chef ou le second.
//!   op 10 message système : code (champ 1), textes (2, 3), nombre (4).
//!   op 30 nouveau nom, par le chef (CID 1, nouveau nom 2, ancien nom 3) : refus 51 (caractère interdit), 52 (nom
//!         pris), 53 (pas le chef), 54 (impossible : combat de guildes, même nom). Succès : op 30 renvoyée à la guilde (réception d'Archonia
//!         FUN_1401f6000 : champs 2 et 3 exigés, passés aux rappels +0xb18 ; FUN_1408cd290 prend le nouveau nom et
//!         affiche « Guild_Rename_Success »), puis la guilde (op 0), ses membres (op 3) et les liens (op 8) sous le
//!         nouveau nom.
//!   op 11 à 25 combats de guildes (battle.rs) ; op 28 liste des guildes (list.rs) ; op 32 et 33 emblème (mark.rs) ;
//!         op 34 à 45 alliances et hostilités (relation.rs) ; op 48 second et passation de chef (society.rs).
//!   Entrepôt de guilde : AgpmGuildWarehouse (0x54), AgpmEventGuild ops 2 et 3 (warehouse.rs).
//! ```
//! À l'entrée en jeu, le membre reçoit sa guilde (op 0), chaque membre (op 3) et son lien (op 8) ; les autres
//! membres le voient passer en ligne (op 8). Le lien d'un joueur à sa guilde part aussi à ceux qui le voient.
//! En base : `guild`, `guild_member`, `guild_hostile`, `guild_warehouse` (base des personnages) ; tailles et prix :
//! `guild_max_member`.

use super::npc_events::{in_range, range, resolve};
use super::npcs::event_function;
use super::{send_system, WorldCtx, WorldState};
use crate::db::{col, Databases};
use crate::{info, warn};
use archcore_net::schema::{self, mini};
use archcore_net::{build_mini, build_packet, decode_mini, Fields, Packet, Value};
use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub mod battle;
pub mod list;
pub mod mark;
pub mod relation;
pub mod society;
pub mod warehouse;

pub mod op {
    pub const CREATE: i64 = 0;
    pub const JOIN_REQUEST: i64 = 1;
    pub const JOIN_REJECT: i64 = 2;
    pub const JOIN: i64 = 3;
    pub const LEAVE: i64 = 4;
    pub const FORCED_LEAVE: i64 = 5;
    pub const DESTROY: i64 = 6;
    pub const UPDATE_MAX_MEMBER_COUNT: i64 = 7;
    pub const CHAR_DATA: i64 = 8;
    pub const UPDATE_NOTICE: i64 = 9;
    pub const SYSTEM_MESSAGE: i64 = 10;
    pub const GUILD_LIST: i64 = 28;
    pub const LEAVE_ALLOW: i64 = 29;
    /// Nouveau nom de guilde (ajout gardé d'Archonia : fenêtre `Guild_Rename`).
    pub const RENAME: i64 = 30;
}

/// Rangs d'un membre.
pub mod rank {
    pub const NORMAL: i64 = 1;
    pub const JOIN_REQUEST: i64 = 2;
    pub const LEAVE_REQUEST: i64 = 3;
    pub const MASTER: i64 = 10;
    pub const SUBMASTER: i64 = 11;
}

/// Codes des messages système de guilde.
pub mod code {
    pub const EXIST_GUILD_ID: i64 = 0;
    pub const NEED_MORE_LEVEL: i64 = 1;
    pub const NEED_MORE_MONEY: i64 = 2;
    pub const USE_SPECIAL_CHAR: i64 = 4;
    pub const ALREADY_MEMBER: i64 = 5;
    pub const ALREADY_MEMBER2: i64 = 17;
    /// L'invité refuse les invitations de guilde (options) : « Option_Guild_Off_User ».
    pub const JOIN_REFUSE: i64 = 42;
    /// Impossible pendant un combat de guildes : « Guild_Msg_Battle_Not_Usable ».
    pub const BATTLE_NOT_USABLE: i64 = 41;
    pub const MAX_MEMBER: i64 = 6;
    pub const JOIN_FAIL: i64 = 7;
    pub const LEAVE_FAIL: i64 = 8;
    pub const NOT_MASTER: i64 = 9;
    pub const INVALID_PASSWORD: i64 = 10;
    pub const CREATE_COMPLETE: i64 = 11;
    pub const DESTROY: i64 = 12;
    pub const JOIN: i64 = 13;
    pub const JOIN_REJECT: i64 = 14;
    pub const LEAVE: i64 = 15;
    pub const FORCED_LEAVE: i64 = 16;
    /// Or insuffisant pour agrandir la guilde : « Guild_Not_Enought_Gheld ».
    pub const NOT_ENOUGH_GHELD: i64 = 44;
    /// Crânes insuffisants : « Guild_Not_Enought_Skull ».
    pub const NOT_ENOUGH_SKULL: i64 = 45;
    /// Dissolution demandée trop tôt après la création : « Guild_DestroyFailTooEarly » (boîte d'information du client,
    /// FUN_1406a44e0).
    pub const DESTROY_FAIL_TOO_EARLY: i64 = 46;
    /// Guilde cherchée introuvable : « Guild_No_Exist_Search_Guild ».
    pub const NO_EXIST_SEARCH_GUILD: i64 = 47;
    /// Emblème : crânes, or ou argent liquide insuffisants, fond manquant, autre guilde au même emblème
    /// (seul 59 a un message dans Archonia : la boîte `Guild_GuildMark_Duplicate`).
    pub const BUY_GUILDMARK_NOT_ENOUGHT_SKULL: i64 = 56;
    pub const BUY_GUILDMARK_NOT_ENOUGHT_GHELD: i64 = 57;
    pub const BUY_GUILDMARK_NO_EXIST_BOTTOM: i64 = 58;
    pub const BUY_GUILDMARK_DUPLICATE: i64 = 59;
    pub const JOIN_REQUEST_SELF: i64 = 48;
    pub const LEAVE_REQUEST: i64 = 50;
    /// Refus du renommage : « Guild_Rename_Use_Special_Char », « …_Exist_Guild_ID », « …_Not_Master »,
    /// « …_Imposible_Guild_ID » (FUN_1406a44e0).
    pub const RENAME_USE_SPECIAL_CHAR: i64 = 51;
    pub const RENAME_EXIST_GUILD_ID: i64 = 52;
    pub const RENAME_NOT_MASTER: i64 = 53;
    pub const RENAME_IMPOSSIBLE: i64 = 54;
    /// Le chef de la guilde visée refuse les relations de guilde (option 0x40) : `sysstr` 712 « The guild is
    /// blocking Ally/Hostile apply. » (même table chez Archonia, FUN_1406a44e0, et chez Webzen, 0x6b9900).
    pub const REFUSE_RELATION: i64 = 94;
    /// Départ ou exclusion dans une zone de siège en guerre : « CannotLeveGuildInSiegewarArea ». Code du client de
    /// Webzen (table 0-97) ; Archonia s'arrête à 96 et n'a pas le texte en dur, mais le garde dans uimessage.txt.
    pub const SIEGE_AREA: i64 = 97;
}

/// AgpmEventGuild : opérations.
pub mod event_op {
    pub const REQUEST: i64 = 0;
    pub const GRANT: i64 = 1;
    /// Entrepôt de guilde (gardien de banque, fonction 35).
    pub const REQUEST_WAREHOUSE: i64 = 2;
    pub const GRANT_WAREHOUSE: i64 = 3;
}

/// Niveau exigé pour créer une guilde.
pub const CREATE_LEVEL: i32 = 20;
/// Une demande de départ sans réponse aboutit au bout d'un jour.
pub const LEAVE_DELAY_SECS: i64 = 24 * 60 * 60;
/// Longueurs maximales (octets) du nom, du mot de passe et de l'annonce.
pub const MAX_NAME: usize = 32;
pub const MAX_PASSWORD: usize = 12;
pub const MAX_NOTICE: usize = 89;
/// Membres exigés pour agrandir la guilde (FUN_1408cce90, « Guild_MemberUp_Not_Enought_Member »).
pub const INCREASE_MIN_MEMBERS: usize = 20;
/// Invitations en attente gardées par guilde.
const MAX_INVITED: usize = 8;
/// Fréquence de la vérification des demandes de départ.
const SWEEP_EVERY: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub cid: u32,
    pub name: String,
    pub rank: i64,
    pub joined_at: i64,
    pub level: i64,
    pub tid: i64,
    pub online: bool,
    pub leave_requested_at: Option<i64>,
}

impl Member {
    /// Membre à part entière (pas une simple demande d'adhésion).
    pub fn active(&self) -> bool {
        self.rank != rank::JOIN_REQUEST
    }
}

/// Bilan des combats de guildes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Record {
    pub win: i64,
    pub draw: i64,
    pub lose: i64,
    pub points: i64,
}

#[derive(Clone, Debug, Default)]
pub struct Guild {
    pub id: u32,
    pub name: String,
    pub password: String,
    pub notice: String,
    pub created_at: i64,
    pub max_members: i64,
    pub members: BTreeMap<u32, Member>,
    /// Personnages invités, en attente de réponse.
    pub invited: Vec<u32>,
    /// Emblème : TID (fond | motif << 8 | symbole << 16) et couleur.
    pub mark_tid: i64,
    pub mark_color: i64,
    pub record: Record,
    /// Statut (champ 11) : 0 aucun, 1 combat déclaré, 2 préparation, 3 combat.
    pub status: i64,
    /// Membre à qui le chef propose d'être second, puis de diriger la guilde (en attente de réponse).
    pub appoint: Option<u32>,
    pub succession: Option<u32>,
    /// Combat de guildes en cours (ou en préparation), demande de combat faite ou reçue.
    pub battle: Option<battle::Battle>,
    /// Combattants choisis par le chef (op 14) pour le prochain combat de type 3 ou 4.
    pub battle_persons: Vec<String>,
    pub offer: Option<battle::Offer>,
    /// Alliance et hostilités.
    pub relations: relation::Relations,
    /// Entrepôt, chargé à la première ouverture.
    pub warehouse: warehouse::Warehouse,
}

impl Guild {
    pub fn master(&self) -> Option<&Member> {
        self.members.values().find(|m| m.rank == rank::MASTER)
    }
    pub fn is_full(&self) -> bool {
        self.members.len() as i64 >= self.max_members
    }
    pub fn in_battle(&self) -> bool {
        self.status != 0
    }
    pub fn active_members(&self) -> usize {
        self.members.values().filter(|m| m.active()).count()
    }
    pub fn member_named(&self, name: &str) -> Option<&Member> {
        let key = name.to_lowercase();
        self.members.values().find(|m| m.name.to_lowercase() == key)
    }
}

/// Une taille de guildmaxmember.txt : nombre de places, or et crânes exigés pour l'atteindre.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub max: i64,
    pub gold: i64,
    pub skull_tid: i64,
    pub skull_count: i64,
}

/// Guildes en mémoire, chargées au démarrage.
#[derive(Default)]
pub struct Guilds {
    pub by_id: HashMap<u32, Guild>,
    /// Personnage → guilde.
    pub of_cid: HashMap<u32, u32>,
    /// Tailles successives et leur prix (guildmaxmember.txt) ; la première est celle d'une guilde neuve.
    pub sizes: Vec<Size>,
    /// Éléments d'emblème (guildmark.txt).
    pub marks: mark::Templates,
    last_sweep: Option<Instant>,
    /// Dernière horloge des combats de guildes.
    battle_clock: Option<Instant>,
    /// Demandes d'alliance, d'hostilité et de trêve en attente.
    pub relation_offers: Vec<relation::Offer>,
    /// Gardien (CID) auprès duquel chaque joueur a demandé l'entrepôt de guilde.
    pub warehouse_keepers: HashMap<u32, u32>,
}

impl Guilds {
    pub async fn load(db: &Databases) -> anyhow::Result<Self> {
        let mut r = Guilds::default();
        match db.world.rows("SELECT max_members, gold, skull_tid, skull_count FROM guild_max_member ORDER BY max_members", ()).await {
            Ok(rows) => {
                r.sizes = rows.iter().map(|x| Size { max: col(x, "max_members"), gold: col(x, "gold"), skull_tid: col(x, "skull_tid"), skull_count: col(x, "skull_count") }).collect()
            }
            Err(e) => warn!("tailles des guildes non chargées ({e:#}) : lancer `archcore db-init` puis `archcore import`"),
        }
        r.marks = mark::Templates::load(db).await;
        let Ok(rows) = db.characters.rows("SELECT id, name, password, notice, max_members, mark_tid, mark_color, win, draw, lose, points, UNIX_TIMESTAMP(created_at) AS created, joint_leader, UNIX_TIMESTAMP(joint_at) AS joint_at FROM guild", ()).await else {
            warn!("guildes non chargées : lancer `archcore db-init`");
            return Ok(r);
        };
        for row in &rows {
            let g = Guild {
                id: col(row, "id"),
                name: col(row, "name"),
                password: col(row, "password"),
                notice: col(row, "notice"),
                created_at: col::<Option<i64>>(row, "created").unwrap_or(0),
                max_members: col(row, "max_members"),
                mark_tid: col(row, "mark_tid"),
                mark_color: col(row, "mark_color"),
                record: Record { win: col(row, "win"), draw: col(row, "draw"), lose: col(row, "lose"), points: col(row, "points") },
                relations: relation::Relations {
                    joint_leader: col::<Option<u32>>(row, "joint_leader").unwrap_or(0),
                    joint_at: col::<Option<i64>>(row, "joint_at").unwrap_or(0),
                    hostile: Vec::new(),
                },
                ..Default::default()
            };
            r.by_id.insert(g.id, g);
        }
        let members = db
            .characters
            .rows(
                "SELECT m.character_id, m.guild_id, m.`rank`, UNIX_TIMESTAMP(m.joined_at) AS joined, UNIX_TIMESTAMP(m.leave_requested_at) AS leaving, \
                 c.name, c.level, c.template_id FROM guild_member m JOIN characters c ON c.id = m.character_id WHERE c.deleted_at IS NULL",
                (),
            )
            .await?;
        for row in &members {
            let gid: u32 = col(row, "guild_id");
            let Some(g) = r.by_id.get_mut(&gid) else { continue };
            let m = Member {
                cid: col(row, "character_id"),
                name: col(row, "name"),
                rank: col(row, "rank"),
                joined_at: col::<Option<i64>>(row, "joined").unwrap_or(0),
                level: col(row, "level"),
                tid: col(row, "template_id"),
                online: false,
                leave_requested_at: col(row, "leaving"),
            };
            r.of_cid.insert(m.cid, gid);
            g.members.insert(m.cid, m);
        }
        for row in &db.characters.rows("SELECT guild_id, other_id, UNIX_TIMESTAMP(since) AS since FROM guild_hostile", ()).await? {
            let (gid, other): (u32, u32) = (col(row, "guild_id"), col(row, "other_id"));
            if let (true, Some(g)) = (r.by_id.contains_key(&other), r.by_id.get_mut(&gid)) {
                g.relations.hostile.push((other, col::<Option<i64>>(row, "since").unwrap_or(0)));
            }
        }
        info!("guildes : {} guilde(s), {} membre(s)", r.by_id.len(), r.of_cid.len());
        Ok(r)
    }

    pub fn of(&self, cid: u32) -> Option<&Guild> {
        self.of_cid.get(&cid).and_then(|g| self.by_id.get(g))
    }

    pub fn named(&self, name: &str) -> Option<&Guild> {
        let key = name.to_lowercase();
        self.by_id.values().find(|g| g.name.to_lowercase() == key)
    }

    /// Taille et prix d'une guilde neuve.
    pub fn first_size(&self) -> (i64, i64) {
        self.sizes.first().map(|s| (s.max, s.gold)).unwrap_or((50, 10_000))
    }

    /// Taille suivante (FUN_1408ccfa0 : dizaine supérieure), si guildmaxmember.txt la prévoit.
    pub fn next_size(&self, max: i64) -> Option<Size> {
        let next = if max < 1 { 10 } else { (max / 10 + 1) * 10 };
        self.sizes.iter().find(|s| s.max == next).copied()
    }
}

/// Rang du chef ou du second, qui dirigent la guilde.
fn leads(r: i64) -> bool {
    r == rank::MASTER || r == rank::SUBMASTER
}

/// Nom de guilde acceptable : 1 à 32 lettres ou chiffres ASCII.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_NAME && name.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Guilde créée il y a moins de `hours` heures (0 : jamais trop tôt ; date de création inconnue : permise).
fn too_early_to_destroy(created_at: i64, now: i64, hours: i64) -> bool {
    hours > 0 && created_at > 0 && now - created_at < hours * 3600
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn cut(s: &str, n: usize) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if archcore_net::text::encode(&out).len() + archcore_net::text::encode(&c.to_string()).len() > n {
            break;
        }
        out.push(c);
    }
    out
}

// ------------------------------------------------------------------------------------------- paquets

fn member_mini(m: &Member) -> Vec<u8> {
    let s = &mini::GUILD_MEMBER;
    build_mini(s, &Fields::new(s).with(0, m.name.as_str()).with(1, m.rank).with(2, m.joined_at).with(3, m.level).with(4, m.tid).with(5, m.online as i64))
}

fn name_mini(name: &str) -> Vec<u8> {
    let s = &mini::GUILD_MEMBER;
    build_mini(s, &Fields::new(s).with(0, name))
}

fn guild(op: i64) -> Fields {
    Fields::new(&schema::GUILD).with(0, op)
}

fn build(f: Fields) -> Vec<u8> {
    build_packet(&schema::GUILD, &f)
}

/// Op 0 : la guilde (nom, chef, date, taille, annonce).
pub fn add_packet(g: &Guild) -> Vec<u8> {
    let master = g.master().map(|m| m.name.clone()).unwrap_or_default();
    let mut f = guild(op::CREATE).with(2, g.name.as_str()).with(3, master.as_str()).with(5, 1).with(6, g.created_at).with(7, g.max_members);
    f = f.with(10, archcore_net::text::encode(&g.notice)).with(22, g.mark_tid).with(23, g.mark_color);
    build(f)
}

/// Op 8 : lien d'un personnage (CID) à sa guilde.
pub fn char_data_packet(g: &Guild, m: &Member) -> Vec<u8> {
    char_data_named(&g.name, g.mark_tid, g.mark_color, m)
}

/// Op 8 à partir du nom et de l'emblème de la guilde. Archonia (`FUN_1401fa8b0`) retrouve le personnage par le nom
/// du membre (champ 16), puis par le CID : le serveur de connexion l'envoie après chaque paquet personnage de la
/// liste, pour la ligne « guilde » de l'écran de sélection (`FUN_1405a3b10`).
pub fn char_data_named(guild_name: &str, mark_tid: i64, mark_color: i64, m: &Member) -> Vec<u8> {
    build(guild(op::CHAR_DATA).with(1, m.cid).with(2, guild_name).with(16, member_mini(m)).with(22, mark_tid).with(23, mark_color))
}

/// Op 8 de chaque personnage d'un compte membre d'une guilde (demandes d'adhésion exclues), par CID.
pub async fn login_char_data(db: &Databases, account_id: u32) -> anyhow::Result<HashMap<u32, Vec<u8>>> {
    let rows = db
        .characters
        .rows(
            "SELECT m.character_id, m.`rank`, UNIX_TIMESTAMP(m.joined_at) AS joined, c.name, c.level, c.template_id, \
             g.name AS guild, g.mark_tid, g.mark_color FROM guild_member m JOIN guild g ON g.id = m.guild_id \
             JOIN characters c ON c.id = m.character_id WHERE c.account_id = ? AND c.deleted_at IS NULL AND m.`rank` <> ?",
            (account_id, rank::JOIN_REQUEST),
        )
        .await?;
    Ok(rows
        .iter()
        .map(|row| {
            let m = Member {
                cid: col(row, "character_id"),
                name: col(row, "name"),
                rank: col(row, "rank"),
                joined_at: col::<Option<i64>>(row, "joined").unwrap_or(0),
                level: col(row, "level"),
                tid: col(row, "template_id"),
                online: false,
                leave_requested_at: None,
            };
            let name: String = col(row, "guild");
            (m.cid, char_data_named(&name, col(row, "mark_tid"), col(row, "mark_color"), &m))
        })
        .collect())
}

/// Op 3 : un membre (ajouté ou mis à jour).
pub fn join_packet(g: &Guild, m: &Member) -> Vec<u8> {
    build(guild(op::JOIN).with(2, g.name.as_str()).with(16, member_mini(m)))
}

/// Op 4 ou 5 : un membre quitte la guilde.
fn leave_packet(op: i64, g: &Guild, name: &str) -> Vec<u8> {
    build(guild(op).with(2, g.name.as_str()).with(16, name_mini(name)))
}

fn notice_packet(g: &Guild) -> Vec<u8> {
    build(guild(op::UPDATE_NOTICE).with(2, g.name.as_str()).with(10, archcore_net::text::encode(&g.notice)))
}

/// Op 10 : message système (code, texte, nombre).
pub fn system_packet(code: i64, text: Option<&str>, number: Option<i64>) -> Vec<u8> {
    system_numbers(code, text, number.as_slice())
}

/// Op 10 avec plusieurs nombres (champ 4, huit entiers : le code 22 lit le deuxième).
pub fn system_numbers(code: i64, text: Option<&str>, numbers: &[i64]) -> Vec<u8> {
    let mut f = guild(op::SYSTEM_MESSAGE).with(1, code).with_opt(2, text);
    if !numbers.is_empty() {
        let mut list: Vec<Value> = numbers.iter().map(|&n| Value::Int(n)).collect();
        list.resize(8, Value::Int(0));
        f = f.with(4, list);
    }
    build(f)
}

// ------------------------------------------------------------------------------------------- envois

fn send_to(st: &WorldState, sid: u32, pkt: Vec<u8>) {
    if let Some(p) = st.players.get(&sid) {
        p.send_raw(pkt);
    }
}

/// Envoie un paquet aux membres en ligne (demandes d'adhésion exclues), sauf `except`.
fn send_to_guild(st: &WorldState, g: &Guild, except: Option<u32>, pkt: &[u8]) {
    for m in g.members.values().filter(|m| m.active() && Some(m.cid) != except) {
        if let Some(p) = st.by_cid.get(&m.cid).and_then(|sid| st.players.get(sid)) {
            p.send_raw(pkt.to_vec());
        }
    }
}

/// Membres actifs de la guilde de `cid` (lui compris), en jeu ou non ; `None` s'il n'en a pas ou attend son admission.
pub fn active_members(st: &WorldState, cid: u32) -> Option<Vec<u32>> {
    let g = st.guilds.of(cid).filter(|g| g.members.get(&cid).is_some_and(Member::active))?;
    Some(g.members.values().filter(|m| m.active()).map(|m| m.cid).collect())
}

/// Lien de `cid` à sa guilde, envoyé à lui et aux joueurs qui le voient.
fn announce_link(st: &WorldState, cid: u32) {
    let Some(g) = st.guilds.of(cid) else { return };
    let Some(m) = g.members.get(&cid) else { return };
    let pkt = char_data_packet(g, m);
    for p in st.players.values().filter(|p| p.ch.id == cid || p.seen_players.contains(&cid)) {
        p.send_raw(pkt.clone());
    }
}

/// Lien d'un joueur qui apparaît dans la vue d'un autre (appelé par la présence).
pub fn view_packet(st: &WorldState, cid: u32) -> Option<Vec<u8>> {
    let g = st.guilds.of(cid)?;
    g.members.get(&cid).map(|m| char_data_packet(g, m))
}

/// Entrée en jeu : la guilde, ses membres et le lien du joueur ; les autres membres le voient en ligne.
pub fn on_enter(st: &mut WorldState, sid: u32) {
    let Some(p) = st.players.get(&sid) else { return };
    let (cid, level, tid) = (p.ch.id, p.ch.level as i64, p.ch.template_id as i64);
    let Some(gid) = st.guilds.of_cid.get(&cid).copied() else { return };
    let Some(g) = st.guilds.by_id.get_mut(&gid) else { return };
    if let Some(m) = g.members.get_mut(&cid) {
        m.online = true;
        m.level = level;
        m.tid = tid;
    }
    let g = &st.guilds.by_id[&gid];
    let p = &st.players[&sid];
    p.send_raw(add_packet(g));
    for m in g.members.values() {
        p.send_raw(join_packet(g, m));
    }
    let me = &g.members[&cid];
    p.send_raw(char_data_packet(g, me));
    send_to_guild(st, g, Some(cid), &char_data_packet(g, me));
    battle::on_enter(st, sid, g);
    relation::on_enter(st, sid, gid);
}

/// Sortie du jeu : les membres le voient hors ligne.
pub fn on_leave_world(st: &mut WorldState, cid: u32) {
    let Some(gid) = st.guilds.of_cid.get(&cid).copied() else { return };
    let Some(g) = st.guilds.by_id.get_mut(&gid) else { return };
    let Some(m) = g.members.get_mut(&cid) else { return };
    m.online = false;
    let g = &st.guilds.by_id[&gid];
    let pkt = char_data_packet(g, &g.members[&cid]);
    send_to_guild(st, g, Some(cid), &pkt);
}

/// Discussion de guilde : aux membres en ligne. Rend faux si le joueur n'a pas de guilde.
pub fn chat(st: &WorldState, cid: u32, pkt: &[u8]) -> bool {
    let Some(g) = st.guilds.of(cid) else { return false };
    if !g.members.get(&cid).is_some_and(Member::active) {
        return false;
    }
    send_to_guild(st, g, None, pkt);
    true
}

/// Discussion d'alliance (`/u`, type 14) : aux membres en ligne des guildes de l'alliance de `cid`. `None` sans guilde
/// (ou membre en attente), `Some(false)` si sa guilde n'a pas d'alliance.
pub fn union_chat(st: &WorldState, cid: u32, pkt: &[u8]) -> Option<bool> {
    let g = st.guilds.of(cid).filter(|g| g.members.get(&cid).is_some_and(Member::active))?;
    let allies = relation::alliance(st, g.id);
    if allies.is_empty() {
        return Some(false);
    }
    for gid in allies {
        if let Some(a) = st.guilds.by_id.get(&gid) {
            send_to_guild(st, a, None, pkt);
        }
    }
    Some(true)
}

// ------------------------------------------------------------------------------------------- réception

/// Nom porté par le membre (champ 16).
fn member_name(p: &Packet) -> Option<String> {
    let f = decode_mini(&mini::GUILD_MEMBER, p.bytes(16)?).ok()?;
    f.text(0).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

pub async fn on_packet(ctx: &WorldCtx, st: &mut WorldState, sid: u32, p: &Packet) -> anyhow::Result<()> {
    if !st.players.get(&sid).is_some_and(|x| x.in_game) {
        return Ok(());
    }
    match p.int(0) {
        Some(op::CREATE) => create(ctx, st, sid, p).await,
        Some(op::JOIN_REQUEST) => {
            invite(st, sid, p);
            Ok(())
        }
        Some(op::JOIN_REJECT) => {
            reject(st, sid, p);
            Ok(())
        }
        Some(op::JOIN) => join(ctx, st, sid, p).await,
        Some(op::LEAVE) => leave(ctx, st, sid).await,
        Some(op::LEAVE_ALLOW) => allow_leave(ctx, st, sid, p).await,
        Some(op::FORCED_LEAVE) => kick(ctx, st, sid, p).await,
        Some(op::DESTROY) => destroy(ctx, st, sid, p).await,
        Some(op::UPDATE_NOTICE) => notice(ctx, st, sid, p).await,
        Some(op::UPDATE_MAX_MEMBER_COUNT) => increase(ctx, st, sid, p).await,
        Some(op::RENAME) => rename(ctx, st, sid, p).await,
        Some(op::GUILD_LIST) => {
            list::on_packet(st, sid, p);
            Ok(())
        }
        Some(society::OP) => society::on_packet(ctx, st, sid, p).await,
        Some(mark::BUY) => mark::on_packet(ctx, st, sid, p, false).await,
        Some(battle::op::BATTLE_PERSON | battle::op::REQUEST..=battle::op::CANCEL_REJECT | battle::op::WITHDRAW) => battle::on_packet(ctx, st, sid, p).await,
        Some(relation::op::JOINT_REQUEST..=relation::op::HOSTILE_LEAVE) => relation::on_packet(ctx, st, sid, p).await,
        Some(mark::BUY_FORCE) => mark::on_packet(ctx, st, sid, p, true).await,
        op => {
            crate::debug!("[guilde] #{sid} AGPMGUILD op {op:?} (pas encore géré)");
            Ok(())
        }
    }
}

/// Guilde et rang du joueur `sid`.
fn mine(st: &WorldState, sid: u32) -> Option<(u32, u32, i64)> {
    let cid = st.players.get(&sid)?.ch.id;
    let g = st.guilds.of(cid)?;
    Some((cid, g.id, g.members.get(&cid)?.rank))
}

async fn create(ctx: &WorldCtx, st: &mut WorldState, sid: u32, p: &Packet) -> anyhow::Result<()> {
    let name = p.text(2).unwrap_or_default().trim().to_string();
    let password = cut(p.text(9).unwrap_or_default().trim(), MAX_PASSWORD);
    let player = &st.players[&sid];
    let (cid, level, money) = (player.ch.id, player.ch.level, player.ch.money as i64);
    let (size, base_cost) = st.guilds.first_size();
    // Prix taxé dans la région du joueur (tax.rs).
    let taxed = super::tax::quote(ctx, st, sid, base_cost);
    let cost = taxed.total;
    let refusal = if st.guilds.of(cid).is_some() {
        Some((code::ALREADY_MEMBER, None))
    } else if st.guilds.named(&name).is_some() {
        Some((code::EXIST_GUILD_ID, None))
    } else if level < CREATE_LEVEL {
        Some((code::NEED_MORE_LEVEL, None))
    } else if money < cost {
        Some((code::NEED_MORE_MONEY, Some(cost)))
    } else if !valid_name(&name) {
        Some((code::USE_SPECIAL_CHAR, None))
    } else {
        None
    };
    if let Some((c, n)) = refusal {
        send_to(st, sid, system_packet(c, None, n));
        return Ok(());
    }
    let left = money - cost;
    let created = ctx
        .db
        .characters
        .atomic(vec![
            (super::SAVE_MONEY, (left, cid).into()),
            ("INSERT INTO guild (name, password, max_members) VALUES (?, ?, ?)", (name.as_str(), password.as_str(), size).into()),
            ("INSERT INTO guild_member (character_id, guild_id, `rank`) SELECT ?, id, ? FROM guild WHERE name = ?", (cid, rank::MASTER, name.as_str()).into()),
        ])
        .await;
    if let Err(e) = created {
        if format!("{e:#}").contains("1062") {
            send_to(st, sid, system_packet(code::EXIST_GUILD_ID, None, None));
            return Ok(());
        }
        return Err(e);
    }
    let Some(row) = ctx.db.characters.first("SELECT id FROM guild WHERE name = ?", (name.as_str(),)).await? else { return Ok(()) };
    let gid: u32 = col(&row, "id");
    let player = st.players.get_mut(&sid).unwrap();
    super::show_money(player, left as u64);
    let master = Member {
        cid,
        name: player.ch.name.clone(),
        rank: rank::MASTER,
        joined_at: now(),
        level: level as i64,
        tid: player.ch.template_id as i64,
        online: true,
        leave_requested_at: None,
    };
    let mut g = Guild { id: gid, name: name.clone(), password, created_at: now(), max_members: size, ..Default::default() };
    g.members.insert(cid, master);
    st.guilds.of_cid.insert(cid, gid);
    st.guilds.by_id.insert(gid, g);
    let g = &st.guilds.by_id[&gid];
    send_to(st, sid, add_packet(g));
    send_to(st, sid, join_packet(g, &g.members[&cid]));
    announce_link(st, cid);
    // Guilde nouvelle : listes des guildes ennemies vidées (AgpmPvP op 14).
    crate::world::pvp::on_guild_change(st, cid);
    send_to(st, sid, system_packet(code::CREATE_COMPLETE, None, None));
    info!("[guilde] {} crée la guilde {name} ({cost} pièce(s))", st.players[&sid].ch.name);
    super::tax::collect(ctx, st, &taxed).await?;
    Ok(())
}

/// Op 1 : le chef ou le second invite un joueur en ligne sans guilde.
fn invite(st: &mut WorldState, sid: u32, p: &Packet) {
    let Some((_, gid, my_rank)) = mine(st, sid) else { return };
    if !leads(my_rank) {
        send_to(st, sid, system_packet(code::NOT_MASTER, None, None));
        return;
    }
    let Some(target_name) = member_name(p) else { return };
    let Some(tsid) = st.by_name(&target_name) else {
        send_system(st, sid, &format!("{target_name} n'est pas connecté."));
        return;
    };
    let tcid = st.players[&tsid].ch.id;
    // Invitations refusées dans les options, ou chef ignoré avec « Block Invites » (buddy.rs).
    let my_cid = st.players[&sid].ch.id;
    if super::option_flags::refuses(st, tsid, super::option_flags::REFUSE_GUILD_IN) || super::buddy::blocks(st, tsid, my_cid, archcore_net::schema::buddy_flag::BLOCK_INVITE) {
        info!("[guilde] {target_name} refuse les invitations de guilde");
        send_to(st, sid, system_packet(code::JOIN_REFUSE, Some(&target_name), None));
        return;
    }
    if st.guilds.of(tcid).is_some() {
        send_to(st, sid, system_packet(code::ALREADY_MEMBER2, Some(&target_name), None));
        return;
    }
    let g = st.guilds.by_id.get_mut(&gid).unwrap();
    if g.invited.contains(&tcid) {
        return;
    }
    if g.invited.len() >= MAX_INVITED {
        g.invited.clear();
    }
    g.invited.push(tcid);
    let from = st.players[&sid].ch.name.clone();
    let to = st.players[&tsid].ch.name.clone();
    let g = &st.guilds.by_id[&gid];
    send_to(st, tsid, build(guild(op::JOIN_REQUEST).with(2, g.name.as_str()).with(3, from.as_str()).with(16, name_mini(&to))));
    info!("[guilde] {from} invite {to} dans {}", g.name);
}

/// Op 2 : l'invité refuse.
fn reject(st: &mut WorldState, sid: u32, p: &Packet) {
    let cid = st.players[&sid].ch.id;
    let Some(gid) = st.guilds.named(&p.text(2).unwrap_or_default()).map(|g| g.id) else { return };
    let g = st.guilds.by_id.get_mut(&gid).unwrap();
    let Some(i) = g.invited.iter().position(|c| *c == cid) else { return };
    g.invited.swap_remove(i);
    let g = &st.guilds.by_id[&gid];
    if let Some(msid) = g.master().and_then(|m| st.by_cid.get(&m.cid)).copied() {
        send_to(st, msid, system_packet(code::JOIN_REJECT, Some(&st.players[&sid].ch.name), None));
    }
}

async fn join(ctx: &WorldCtx, st: &mut WorldState, sid: u32, p: &Packet) -> anyhow::Result<()> {
    if let Some((_, gid, my_rank)) = mine(st, sid) {
        // Dans une guilde : le chef ou le second accepte une demande d'adhésion.
        if !leads(my_rank) {
            return Ok(());
        }
        let Some(name) = member_name(p) else { return Ok(()) };
        let Some(m) = st.guilds.by_id[&gid].member_named(&name).filter(|m| m.rank == rank::JOIN_REQUEST).cloned() else { return Ok(()) };
        ctx.db.characters.exec("UPDATE guild_member SET `rank` = ? WHERE character_id = ?", (rank::NORMAL, m.cid)).await?;
        let g = st.guilds.by_id.get_mut(&gid).unwrap();
        g.members.get_mut(&m.cid).unwrap().rank = rank::NORMAL;
        let g = &st.guilds.by_id[&gid];
        let joined = &g.members[&m.cid];
        send_to_guild(st, g, None, &join_packet(g, joined));
        send_to_guild(st, g, Some(m.cid), &system_packet(code::JOIN, Some(&m.name), None));
        if let Some(msid) = st.by_cid.get(&m.cid).copied() {
            for other in g.members.values() {
                send_to(st, msid, join_packet(g, other));
            }
            send_to(st, msid, system_packet(code::JOIN, Some(&m.name), None));
        }
        announce_link(st, m.cid);
        info!("[guilde] {} accepte {} dans {}", st.players[&sid].ch.name, m.name, g.name);
        return Ok(());
    }
    // Sans guilde : réponse à une invitation, ou demande d'adhésion.
    let Some(gid) = st.guilds.named(&p.text(2).unwrap_or_default()).map(|g| g.id) else {
        send_to(st, sid, system_packet(code::JOIN_FAIL, None, None));
        return Ok(());
    };
    let player = &st.players[&sid];
    let (cid, name, level, tid) = (player.ch.id, player.ch.name.clone(), player.ch.level as i64, player.ch.template_id as i64);
    let g = &st.guilds.by_id[&gid];
    if g.is_full() {
        send_to(st, sid, system_packet(code::MAX_MEMBER, None, None));
        return Ok(());
    }
    let invited = g.invited.contains(&cid);
    let (r, c) = if invited { (rank::NORMAL, code::JOIN) } else { (rank::JOIN_REQUEST, code::JOIN_REQUEST_SELF) };
    ctx.db.characters.exec("INSERT INTO guild_member (character_id, guild_id, `rank`) VALUES (?, ?, ?)", (cid, gid, r)).await?;
    let m = Member { cid, name: name.clone(), rank: r, joined_at: now(), level, tid, online: true, leave_requested_at: None };
    let g = st.guilds.by_id.get_mut(&gid).unwrap();
    g.invited.retain(|x| *x != cid);
    g.members.insert(cid, m);
    st.guilds.of_cid.insert(cid, gid);
    // Guildes ennemies de la nouvelle guilde (AgpmPvP op 14 puis op 10).
    crate::world::pvp::on_guild_change(st, cid);
    let g = &st.guilds.by_id[&gid];
    let m = &g.members[&cid];
    send_to(st, sid, add_packet(g));
    send_to(st, sid, char_data_packet(g, m));
    send_to_guild(st, g, Some(cid), &join_packet(g, m));
    send_to_guild(st, g, Some(cid), &system_packet(c, Some(&name), None));
    if invited {
        for other in g.members.values() {
            send_to(st, sid, join_packet(g, other));
        }
        announce_link(st, cid);
    }
    send_to(st, sid, system_packet(c, Some(&name), None));
    info!("[guilde] {name} {} {}", if invited { "rejoint" } else { "demande à rejoindre" }, g.name);
    Ok(())
}

/// Retire un membre : base, mémoire, puis `op` (départ ou exclusion) à la guilde et à lui, et le message.
async fn remove_member(ctx: &WorldCtx, st: &mut WorldState, gid: u32, cid: u32, leave_op: i64, msg: i64) -> anyhow::Result<()> {
    ctx.db.characters.exec("DELETE FROM guild_member WHERE character_id = ?", (cid,)).await?;
    let Some(g) = st.guilds.by_id.get(&gid) else { return Ok(()) };
    let Some(m) = g.members.get(&cid).cloned() else { return Ok(()) };
    let pkt = leave_packet(leave_op, g, &m.name);
    let sys = system_packet(msg, Some(&m.name), None);
    send_to_guild(st, g, None, &pkt);
    send_to_guild(st, g, Some(cid), &sys);
    if let Some(msid) = st.by_cid.get(&cid).copied() {
        if !m.active() {
            send_to(st, msid, pkt.clone());
        }
        send_to(st, msid, sys);
    }
    st.guilds.by_id.get_mut(&gid).unwrap().members.remove(&cid);
    st.guilds.of_cid.remove(&cid);
    crate::world::pvp::on_guild_change(st, cid);
    info!("[guilde] {} quitte {} (op {leave_op})", m.name, st.guilds.by_id[&gid].name);
    Ok(())
}

/// Op 4 : un membre demande à partir ; un demandeur d'adhésion retire sa demande.
async fn leave(ctx: &WorldCtx, st: &mut WorldState, sid: u32) -> anyhow::Result<()> {
    let Some((cid, gid, my_rank)) = mine(st, sid) else { return Ok(()) };
    // Zone de siège en guerre (code 97) ; un demandeur d'adhésion peut toujours retirer sa demande.
    if my_rank != rank::JOIN_REQUEST && in_siege_area(ctx, st, sid) {
        send_to(st, sid, system_packet(code::SIEGE_AREA, None, None));
        return Ok(());
    }
    match my_rank {
        rank::MASTER => send_to(st, sid, system_packet(code::LEAVE_FAIL, None, None)),
        rank::JOIN_REQUEST => remove_member(ctx, st, gid, cid, op::LEAVE, code::LEAVE).await?,
        rank::LEAVE_REQUEST => {}
        _ => {
            ctx.db.characters.exec("UPDATE guild_member SET `rank` = ?, leave_requested_at = NOW() WHERE character_id = ?", (rank::LEAVE_REQUEST, cid)).await?;
            let g = st.guilds.by_id.get_mut(&gid).unwrap();
            let m = g.members.get_mut(&cid).unwrap();
            m.rank = rank::LEAVE_REQUEST;
            m.leave_requested_at = Some(now());
            let g = &st.guilds.by_id[&gid];
            send_to_guild(st, g, None, &join_packet(g, &g.members[&cid]));
            // Le message nomme le membre : le chef et le second y répondent.
            let name = g.members[&cid].name.clone();
            send_to_guild(st, g, None, &system_packet(code::LEAVE_REQUEST, Some(&name), None));
            info!("[guilde] {} demande à quitter {}", st.players[&sid].ch.name, g.name);
        }
    }
    Ok(())
}

/// Op 29 : le chef ou le second accepte un départ demandé.
async fn allow_leave(ctx: &WorldCtx, st: &mut WorldState, sid: u32, p: &Packet) -> anyhow::Result<()> {
    let Some((_, gid, my_rank)) = mine(st, sid) else { return Ok(()) };
    if !leads(my_rank) {
        return Ok(());
    }
    let Some(name) = member_name(p) else { return Ok(()) };
    let Some(cid) = st.guilds.by_id[&gid].member_named(&name).filter(|m| m.rank == rank::LEAVE_REQUEST).map(|m| m.cid) else { return Ok(()) };
    remove_member(ctx, st, gid, cid, op::LEAVE, code::LEAVE).await
}

/// Op 5 : exclusion par le chef ou le second (le chef ne peut pas être exclu).
async fn kick(ctx: &WorldCtx, st: &mut WorldState, sid: u32, p: &Packet) -> anyhow::Result<()> {
    let Some((me, gid, my_rank)) = mine(st, sid) else { return Ok(()) };
    if !leads(my_rank) {
        send_to(st, sid, system_packet(code::NOT_MASTER, None, None));
        return Ok(());
    }
    // Zone de siège en guerre : ni l'auteur ni l'exclu ne doivent s'y trouver (code 97).
    if in_siege_area(ctx, st, sid) {
        send_to(st, sid, system_packet(code::SIEGE_AREA, None, None));
        return Ok(());
    }
    let Some(name) = member_name(p) else { return Ok(()) };
    let Some(target) = st.guilds.by_id[&gid].member_named(&name).cloned() else { return Ok(()) };
    if target.cid == me || target.rank == rank::MASTER || (target.rank == rank::SUBMASTER && my_rank != rank::MASTER) {
        return Ok(());
    }
    if st.by_cid.get(&target.cid).is_some_and(|t| in_siege_area(ctx, st, *t)) {
        send_to(st, sid, system_packet(code::SIEGE_AREA, None, None));
        return Ok(());
    }
    remove_member(ctx, st, gid, target.cid, op::FORCED_LEAVE, code::FORCED_LEAVE).await
}

/// Le joueur est-il dans une région d'un château en guerre ? Départ et exclusion y sont refusés (code 97 du client de
/// Webzen ; règle déduite du texte « You cannot kick Guild member in Siege Warfare area. » et du nom de la clé).
fn in_siege_area(ctx: &WorldCtx, st: &WorldState, sid: u32) -> bool {
    super::siege::war::war_zone(ctx, st, sid).is_some()
}

/// Op 6 : dissolution par le chef, avec le mot de passe de la guilde.
async fn destroy(ctx: &WorldCtx, st: &mut WorldState, sid: u32, p: &Packet) -> anyhow::Result<()> {
    let Some((_, gid, my_rank)) = mine(st, sid) else { return Ok(()) };
    if my_rank != rank::MASTER {
        send_to(st, sid, system_packet(code::NOT_MASTER, None, None));
        return Ok(());
    }
    let given = p.text(9).unwrap_or_default();
    let g = &st.guilds.by_id[&gid];
    if g.in_battle() || g.offer.is_some() {
        send_to(st, sid, system_packet(code::BATTLE_NOT_USABLE, None, None));
        return Ok(());
    }
    if !g.password.is_empty() && given.trim() != g.password {
        send_to(st, sid, system_packet(code::INVALID_PASSWORD, None, None));
        return Ok(());
    }
    // Guilde trop jeune : le texte d'origine du client dit 24 heures (`Guild.DestroyDelayHours`).
    if too_early_to_destroy(g.created_at, now(), ctx.config.world.guild_destroy_delay_hours) {
        send_to(st, sid, system_packet(code::DESTROY_FAIL_TOO_EARLY, None, None));
        return Ok(());
    }
    // Entrepôt non vide : Guild_Destory_Keep_Fail.
    warehouse::ensure_loaded(ctx, st, gid).await?;
    if !st.guilds.by_id[&gid].warehouse.is_empty() {
        send_to(st, sid, system_packet(warehouse::DESTROY_KEEP_FAIL, None, None));
        return Ok(());
    }
    relation::on_destroy(ctx, st, gid).await?;
    ctx.db.characters.exec("DELETE FROM guild WHERE id = ?", (gid,)).await?;
    // Châteaux et candidatures de la guilde (siege/mod.rs).
    crate::world::siege::on_guild_destroyed(ctx, st, gid).await?;
    let g = &st.guilds.by_id[&gid];
    let pkt = build(guild(op::DESTROY).with(2, g.name.as_str()));
    send_to_guild(st, g, None, &pkt);
    send_to_guild(st, g, None, &system_packet(code::DESTROY, Some(&g.name), None));
    let g = st.guilds.by_id.remove(&gid).unwrap();
    for cid in g.members.keys() {
        st.guilds.of_cid.remove(cid);
        crate::world::pvp::on_guild_change(st, *cid);
    }
    // Ses inimitiés de guilde tombent avec elle.
    st.pvp_guilds.list.retain(|(owner, enemy), _| *owner != gid && *enemy != gid);
    info!("[guilde] {} dissout {}", st.players[&sid].ch.name, g.name);
    Ok(())
}

/// Refus du renommage de `old` en `new`, dans l'ordre du client (chef, caractères, nom pris, impossible).
fn rename_refusal(st: &WorldState, gid: u32, my_rank: i64, new: &str) -> Option<i64> {
    let g = &st.guilds.by_id[&gid];
    if my_rank != rank::MASTER {
        return Some(code::RENAME_NOT_MASTER);
    }
    if new.is_empty() || new.len() > MAX_NAME || new == g.name {
        return Some(code::RENAME_IMPOSSIBLE);
    }
    if !valid_name(new) {
        return Some(code::RENAME_USE_SPECIAL_CHAR);
    }
    if st.guilds.named(new).is_some_and(|o| o.id != gid) {
        return Some(code::RENAME_EXIST_GUILD_ID);
    }
    if g.in_battle() || g.offer.is_some() {
        return Some(code::RENAME_IMPOSSIBLE);
    }
    None
}

/// Op 30 : nouveau nom de guilde, par le chef.
async fn rename(ctx: &WorldCtx, st: &mut WorldState, sid: u32, p: &Packet) -> anyhow::Result<()> {
    let Some((cid, gid, my_rank)) = mine(st, sid) else {
        send_to(st, sid, system_packet(code::RENAME_NOT_MASTER, None, None));
        return Ok(());
    };
    let new = p.text(2).unwrap_or_default().trim().to_string();
    if let Some(c) = rename_refusal(st, gid, my_rank, &new) {
        send_to(st, sid, system_packet(c, None, None));
        return Ok(());
    }
    if let Err(e) = ctx.db.characters.exec("UPDATE guild SET name = ? WHERE id = ?", (new.as_str(), gid)).await {
        if format!("{e:#}").contains("1062") {
            send_to(st, sid, system_packet(code::RENAME_EXIST_GUILD_ID, None, None));
            return Ok(());
        }
        return Err(e);
    }
    let g = st.guilds.by_id.get_mut(&gid).unwrap();
    let old = std::mem::replace(&mut g.name, new.clone());
    let g = &st.guilds.by_id[&gid];
    send_to_guild(st, g, None, &build(guild(op::RENAME).with(1, cid).with(2, new.as_str()).with(3, old.as_str())));
    // La guilde et ses membres sous le nouveau nom, puis le lien de chacun (à lui et à ceux qui le voient).
    send_to_guild(st, g, None, &add_packet(g));
    for m in g.members.values() {
        send_to_guild(st, g, None, &join_packet(g, m));
    }
    let online: Vec<u32> = g.members.values().filter(|m| m.online).map(|m| m.cid).collect();
    for m in online {
        announce_link(st, m);
    }
    info!("[guilde] {} renomme la guilde {old} en {new}", st.players[&sid].ch.name);
    Ok(())
}

/// Op 9 : nouvelle annonce, par le chef ou le second.
async fn notice(ctx: &WorldCtx, st: &mut WorldState, sid: u32, p: &Packet) -> anyhow::Result<()> {
    let Some((_, gid, my_rank)) = mine(st, sid) else { return Ok(()) };
    if !leads(my_rank) {
        send_to(st, sid, system_packet(code::NOT_MASTER, None, None));
        return Ok(());
    }
    let raw = p.bytes(10).unwrap_or_default();
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    let text = cut(&archcore_net::text::decode(&raw[..end]), MAX_NOTICE);
    ctx.db.characters.exec("UPDATE guild SET notice = ? WHERE id = ?", (text.as_str(), gid)).await?;
    let g = st.guilds.by_id.get_mut(&gid).unwrap();
    g.notice = text;
    let g = &st.guilds.by_id[&gid];
    send_to_guild(st, g, None, &notice_packet(g));
    Ok(())
}

/// Op 7 : le chef agrandit la guilde à la taille suivante, au prix de guildmaxmember.txt.
async fn increase(ctx: &WorldCtx, st: &mut WorldState, sid: u32, p: &Packet) -> anyhow::Result<()> {
    let Some((cid, gid, my_rank)) = mine(st, sid) else { return Ok(()) };
    let g = &st.guilds.by_id[&gid];
    if my_rank != rank::MASTER || g.active_members() < INCREASE_MIN_MEMBERS {
        return Ok(());
    }
    let Some(size) = st.guilds.next_size(g.max_members) else { return Ok(()) };
    if p.int(7).is_some_and(|wanted| wanted != size.max) {
        return Ok(());
    }
    let money = st.players[&sid].ch.money as i64;
    if money < size.gold {
        send_to(st, sid, system_packet(code::NOT_ENOUGH_GHELD, None, None));
        return Ok(());
    }
    // Aucune ligne de guildmaxmember.txt ne demande de crânes ; ArchCore ne sait pas encore les prendre.
    if size.skull_tid != 0 && size.skull_count > 0 {
        send_to(st, sid, system_packet(code::NOT_ENOUGH_SKULL, None, None));
        return Ok(());
    }
    let left = money - size.gold;
    ctx.db
        .characters
        .atomic(vec![(super::SAVE_MONEY, (left, cid).into()), ("UPDATE guild SET max_members = ? WHERE id = ?", (size.max, gid).into())])
        .await?;
    let player = st.players.get_mut(&sid).unwrap();
    super::show_money(player, left as u64);
    let g = st.guilds.by_id.get_mut(&gid).unwrap();
    g.max_members = size.max;
    let g = &st.guilds.by_id[&gid];
    send_to_guild(st, g, None, &build(guild(op::UPDATE_MAX_MEMBER_COUNT).with(1, cid).with(2, g.name.as_str()).with(7, size.max)));
    info!("[guilde] {} agrandit {} à {} places ({} pièce(s))", st.players[&sid].ch.name, g.name, size.max, size.gold);
    Ok(())
}

/// Demandes de départ restées sans réponse un jour : le départ se fait.
pub async fn step(ctx: &WorldCtx, st: &mut WorldState, at: Instant) -> anyhow::Result<()> {
    battle::step(ctx, st, at).await?;
    if st.guilds.last_sweep.is_some_and(|t| at.duration_since(t) < SWEEP_EVERY) {
        return Ok(());
    }
    st.guilds.last_sweep = Some(at);
    relation::sweep(st);
    let limit = now() - LEAVE_DELAY_SECS;
    let due: Vec<(u32, u32)> = st
        .guilds
        .by_id
        .values()
        .flat_map(|g| g.members.values().filter(|m| m.rank == rank::LEAVE_REQUEST && m.leave_requested_at.is_some_and(|t| t <= limit)).map(move |m| (g.id, m.cid)))
        .collect();
    for (gid, cid) in due {
        remove_member(ctx, st, gid, cid, op::LEAVE, code::LEAVE).await?;
    }
    Ok(())
}

/// AgpmEventGuild op 0 : le joueur s'adresse à un gestionnaire de guilde ; op 2 : à un gardien de banque pour
/// l'entrepôt de guilde (fonction 35, FUN_1406a6560).
pub fn on_event(ctx: &WorldCtx, st: &mut WorldState, sid: u32, p: &Packet) {
    let (function, grant) = match p.int(0) {
        Some(event_op::REQUEST) => (event_function::GUILD, event_op::GRANT),
        Some(event_op::REQUEST_WAREHOUSE) => (event_function::GUILD_WAREHOUSE, event_op::GRANT_WAREHOUSE),
        _ => return,
    };
    let Some(player) = st.players.get(&sid) else { return };
    let base = p.bytes(1).and_then(|b| decode_mini(&mini::EVENT_BASE, b).ok()).unwrap_or_else(|| Fields::new(&mini::EVENT_BASE));
    let Some((npc, _)) = resolve(&ctx.npcs, &base) else { return };
    if !npc.events.iter().any(|e| e.function == function) || !in_range(npc, player, range::GUILD) {
        warn!("[guilde] #{sid} {} : {} refusé (fonction {function})", player.ch.name, npc.name);
        return;
    }
    let s = &schema::EVENT_GUILD;
    player.send(s, Fields::new(s).with(0, grant).with(1, build_mini(&mini::EVENT_BASE, &base)).with(2, player.ch.id));
    if function == event_function::GUILD_WAREHOUSE {
        let npc_cid = npc.cid;
        st.guilds.warehouse_keepers.insert(sid, npc_cid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noms_et_paquets() {
        assert!(valid_name("Sylvania42") && !valid_name("") && !valid_name("Nom avec espace") && !valid_name("Été"));
        assert!(!valid_name(&"a".repeat(33)));
        assert_eq!(cut("abcdef", 4), "abcd");
        let m = Member { cid: 3, name: "GmTest".into(), rank: rank::MASTER, joined_at: 1, level: 20, tid: 96, online: true, leave_requested_at: None };
        let mut g = Guild { id: 1, name: "Sylvania".into(), max_members: 50, ..Default::default() };
        g.members.insert(3, m.clone());
        assert_eq!(g.master().map(|x| x.cid), Some(3));
        assert!(g.member_named("gmtest").is_some() && !g.is_full());
        let decoded = archcore_net::decode_packet(&schema::GUILD, &char_data_packet(&g, &m)).unwrap();
        assert_eq!((decoded.int(0), decoded.int(1), decoded.text(2).as_deref()), (Some(op::CHAR_DATA), Some(3), Some("Sylvania")));
        let who = decode_mini(&mini::GUILD_MEMBER, decoded.bytes(16).unwrap()).unwrap();
        assert_eq!((who.text(0).as_deref(), who.int(1), who.int(5)), (Some("GmTest"), Some(rank::MASTER), Some(1)));
        let sys = archcore_net::decode_packet(&schema::GUILD, &system_packet(code::NEED_MORE_MONEY, None, Some(10_000))).unwrap();
        assert_eq!(sys.list(4).map(|l| l.len()), Some(8));
    }

    #[test]
    fn dissolution_trop_tot() {
        let jour = 24 * 3600;
        assert!(too_early_to_destroy(1_000_000, 1_000_000 + jour - 1, 24));
        assert!(!too_early_to_destroy(1_000_000, 1_000_000 + jour, 24));
        assert!(!too_early_to_destroy(1_000_000, 1_000_001, 0), "règle coupée");
        assert!(!too_early_to_destroy(0, 5, 24), "date de création inconnue");
        let sys = archcore_net::decode_packet(&schema::GUILD, &system_packet(code::DESTROY_FAIL_TOO_EARLY, None, None)).unwrap();
        assert_eq!((sys.int(0), sys.int(1)), (Some(op::SYSTEM_MESSAGE), Some(46)));
    }

    #[test]
    fn codes_du_client_de_webzen() {
        // Table des messages de guilde (Webzen 0x6b9900 : 0-97 ; Archonia FUN_1406a44e0 : 0-96).
        assert_eq!((code::JOIN_REFUSE, super::battle::bcode::REFUSE), (42, 43));
        assert_eq!((code::REFUSE_RELATION, code::SIEGE_AREA), (94, 97));
        assert_eq!((super::warehouse::STORE_MEMBER_FAIL, super::warehouse::DESTROY_KEEP_FAIL), (95, 96));
        for c in [code::REFUSE_RELATION, code::SIEGE_AREA] {
            let sys = archcore_net::decode_packet(&schema::GUILD, &system_packet(c, None, None)).unwrap();
            assert_eq!((sys.int(0), sys.int(1)), (Some(op::SYSTEM_MESSAGE), Some(c)));
        }
    }
}
