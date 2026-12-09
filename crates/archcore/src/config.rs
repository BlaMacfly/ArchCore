//! Configuration ArchCore : `config/auth.conf` (serveur de connexion) et `config/world.conf` (serveur monde).
//!
//! Chaque fichier est une suite de lignes `Clé = valeur` commentées (`#`), avec un en-tête de section
//! (`[authserver]`, `[worldserver]`) ignoré. Les modèles `auth.conf.dist` et `world.conf.dist`, versionnés,
//! documentent chaque option ; au premier lancement, un `.conf` absent est créé en copiant son modèle. Les
//! `.conf` ne sont pas versionnés.
//!
//! - `archcore login` lit `auth.conf`, `archcore world` lit `world.conf`, `archcore all` et les outils lisent
//!   les deux (les réglages communs, comme `Database.*`, sont pris dans `world.conf` en dernier).
//! - Toute clé peut être remplacée par une variable d'environnement `ARCHCORE_<CLÉ>` : points et majuscules
//!   intérieures deviennent des `_`, le tout en majuscules (`World.ViewRadius` → `ARCHCORE_WORLD_VIEW_RADIUS`).
//! - Une clé absente prend sa valeur par défaut, avec un avertissement ; une clé inconnue est signalée.
//! - `ARCHCORE_CONF_DIR` désigne un autre dossier de configuration (serveur de test…).

use crate::warn;
use serde::Deserialize;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct Listen {
    pub port: u16,
    pub bind: String,
}

#[derive(Clone, Debug, Deserialize, Default)]
pub struct StartPosition {
    #[serde(default)]
    pub village: Option<String>,
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WorldConfig {
    pub port: u16,
    pub bind: String,
    pub name: String,
    pub group: String,
    pub public_address: String,
    /// Villages de départ par race (clés "1".."4").
    #[serde(deserialize_with = "start_positions")]
    pub start_positions: HashMap<String, StartPosition>,
    pub view_radius: f64,
    /// Multiplicateur du nombre de monstres par point d'apparition (1 : tables du serveur).
    pub monster_density: f64,
    /// Multiplicateur de la marche et de la course des animaux (`Type` 8 : vaches, chiens, moutons…) ; 1 : valeurs
    /// EP8 de `CharacterDataTable.txt`.
    pub creature_speed: f64,
    pub language: String,
    pub rates: HashMap<String, f64>,
    pub gm_command_levels: HashMap<String, i64>,
    pub exit_on_restart: bool,
    /// Fuseau de l'heure du jeu envoyée dans AGPMTIMER : `local` (défaut) ou `utc`.
    pub time_zone: TimeZone,
    /// Seuil (ms) au-delà duquel le traitement d'un paquet sous le verrou du monde est noté ; 0 : jamais.
    pub slow_packet_ms: u64,
    /// Délai (s) entre l'acceptation d'un combat de guildes et son début (`Guild.BattleReadySeconds`).
    pub guild_battle_ready_secs: i64,
    /// Âge (heures) en dessous duquel une guilde ne peut être dissoute (`Guild.DestroyDelayHours`, 24 : texte d'origine
    /// de `Guild_DestroyFailTooEarly`, code 46) ; 0 coupe la règle.
    pub guild_destroy_delay_hours: i64,
    /// Relation « Buddy » (`MentorConstrict` du serveur d'origine, valeurs inconnues ; le constructeur d'AgpmBuddy
    /// d'Archonia pose 0 disciple et un mentor de niveau 200, c'est-à-dire la relation fermée) : disciples par mentor
    /// (`Mentor.MaxMentees`), niveau minimal du mentor (`Mentor.MentorMinLevel`), niveaux du disciple
    /// (`Mentor.MenteeMinLevel` à `Mentor.MenteeMaxLevel`).
    pub mentor_max_mentees: i64,
    pub mentor_min_level: i64,
    pub mentee_min_level: i64,
    pub mentee_max_level: i64,
    /// Points de meurtrier gagnés par meurtre d'un innocent de plus de 4 niveaux en dessous, attaqué en premier
    /// (`PvP.MurdererPointsPerKill`, 20 ; valeur d'origine inconnue).
    pub pvp_murderer_points: u32,
    /// Points de meurtrier retirés par une rémission de 10 lettres de pardon (`PvP.RemissionPoints`, 2 comme le
    /// client l'annonce).
    pub pvp_remission_points: u32,
    /// Usure (`world/repair.rs`) : probabilité, en pour cent, qu'un coup porté use l'arme (`Item.WeaponWearChance`, 10) et
    /// qu'un coup reçu use une pièce d'armure (`Item.ArmorWearChance`, 10). Valeurs choisies par ArchCore.
    pub item_weapon_wear_chance: f64,
    pub item_armor_wear_chance: f64,
    /// Métamorphose (`world/morph.rs`) : durée au plus d'une potion de métamorphose, en millisecondes
    /// (`Item.TransformMaxDurationMs`, 0 : la durée de l'objet, « Polymorph Dur »). Sert au simulateur.
    pub item_transform_max_ms: u64,
    /// Immunité qui suit une Mutation (`world/morph.rs`), en secondes (`Skill.DowntimeSeconds`) : -1 la durée de
    /// SKILL_SPEC (`downtime_duration`, 30), 0 aucune. Le sens de la colonne est déduit : choix d'ArchCore.
    pub skill_downtime_secs: i64,
    /// Horloge du monde (`world/nature.rs`) : vitesse du temps du jeu (`World.TimeSpeed`, 6 comme Archonia : une journée
    /// en 4 h réelles) et heure du jeu au démarrage du serveur (`World.TimeStart`, 0 à 23 ; -1 : heure tirée de
    /// l'horloge de la machine, identique d'un démarrage à l'autre).
    pub time_speed: u8,
    pub time_start: i64,
    /// Météo automatique (`World.WeatherAuto`) : toutes les `World.WeatherMinutes` minutes, pluie ou neige tirées avec
    /// ces probabilités en pour cent (`World.WeatherRainChance`, `World.WeatherSnowChance`), sinon temps clair.
    pub weather_auto: bool,
    pub weather_minutes: u64,
    pub weather_rain_chance: f64,
    pub weather_snow_chance: f64,
    /// Maison des ventes (`world/auction.rs`) : ventes au plus par personnage (`Auction.MaxSales`, 100 : la boîte du
    /// client) et durée d'une vente en jours (`Auction.ExpireDays`, 30 comme le texte du client).
    pub auction_max_sales: usize,
    pub auction_expire_days: i64,
    /// Invocations (`world/summons.rs`) : caractéristiques du modèle, mises au niveau du maître, multipliées par ce
    /// pourcentage (`Summons.StatScale`, 100 ; choix d'ArchCore, la règle d'origine n'est pas connue).
    pub summons_stat_scale: f64,
    /// Portée du cri local `/s` (`Chat.ShoutRange`, 0 : deux fois `World.ViewRadius`) ; choix d'ArchCore.
    pub chat_shout_range: f64,
    /// Avis de recherche (`world/wanted.rs`) : durée d'un avis en jours depuis la dernière mise à prix
    /// (`Wanted.ExpireDays`, 7) et part de l'expérience du niveau perdue par un criminel tué par un chasseur, en pour
    /// cent (`Wanted.ExpLossPercent`, 5). Choix d'ArchCore : le client n'en dit rien.
    pub wanted_expire_days: i64,
    pub wanted_exp_loss_percent: f64,
    /// Perte d'expérience à la résurrection au village (`world/consumables.rs`), en pour cent de l'expérience du niveau
    /// (`Death.ExpPenaltyPercent`, 0 : aucune ; textes de l'épisode 8 : 3) et pour un meurtrier de palier 3
    /// (`Death.ExpPenaltyRoguePercent`, 0 ; épisode 8 : 10). Jamais de niveau perdu, rien sous le niveau 6 ni après une
    /// mort en combat entre joueurs. Archonia masque ces textes : désactivée par défaut.
    pub death_exp_penalty_percent: f64,
    pub death_exp_penalty_rogue_percent: f64,
    /// Unité des bonus d'expérience et de butin des effets (`bonus_exp`, `bonus_drop_rate` de SKILL_CONST : 100 à 1000
    /// aux talismans de Janus, 10 aux costumes) : pour cent = valeur / `Skill.GameBonusDivisor` (10 ; inconnue, choix
    /// d'ArchCore).
    pub skill_game_bonus_divisor: f64,
    /// Rappel de groupe (`world/party.rs`, orbes d'usage 15) : délai laissé au membre pour accepter, en secondes
    /// (`Recall.RequestSeconds`, 60) ; rappel permis en combat, du lanceur comme du membre (`Recall.AllowInCombat`, 0) ;
    /// objets d'usage 15 qui ne rappellent pas (`Recall.ExcludedItems`, « 4817 » : Bead of Nothernland, dont la
    /// description parle d'autre chose). Règles d'origine inconnues : choix prudents d'ArchCore.
    pub recall_request_secs: u64,
    pub recall_allow_in_combat: bool,
    pub recall_excluded_items: Vec<u32>,
    /// Actions sociales (`world/social.rs`) : délai minimal entre deux actions d'un joueur, en millisecondes
    /// (`Social.MinIntervalMs`, 1000 ; anti-inondation, choix d'ArchCore).
    pub social_min_interval_ms: u64,
    /// Groupes (`world/party.rs`) : invitation refusée (gestion op 13) quand l'invité a au moins tant de niveaux de moins
    /// que l'invitant (`Party.InviteLevelGap`, 10, texte du client ; 0 : sans règle). Zone d'effet du groupe : membres à
    /// moins de `Party.EffectRange` unités du chef (1600, portée des sphères ; inconnue). Bonus du groupe (op 2,
    /// champ 9 ; règles d'origine inconnues, proposition à valider en jeu) : par membre dans la zone au-delà du premier,
    /// `Party.BonusPercentPerMember` pour cent de dégâts (chef archer, ou d'une autre classe que chevalier et mage) ou
    /// de défense (chef chevalier) (2), `Party.BonusPointsPerMember` PV et PM max (chef mage) (50) ; aucun quand l'écart
    /// de niveau des membres dépasse `Party.BonusMaxLevelGap` (20, texte du client).
    pub party_invite_level_gap: i32,
    pub party_effect_range: f64,
    pub party_bonus_percent: i64,
    pub party_bonus_points: i64,
    pub party_bonus_max_level_gap: i32,
    /// Secret Safe (`world/bank.rs`, objets d'usage 21) : pages de banque en plus au-delà desquelles il est refusé
    /// (`Bank.SecretSafeMaxExtraPages`, 3 : le refus du client, soit 4 pages ; le texte de l'objet 3916 annonce 3 pages,
    /// soit 2). Choix d'ArchCore.
    pub bank_secret_safe_max_extra_pages: i64,
    /// Fortune Manual (`world/convert.rs`, objets d'usage 25 allumés) : points de pour cent ajoutés à la chance d'un
    /// sertissage de pierre ou de rune et d'un renforcement (`Convert.LuckyScrollBonus`, 0 : sans effet). La valeur
    /// d'origine n'est pas connue ; un exemplaire est consommé par tentative quand le bonus n'est pas nul.
    pub convert_lucky_scroll_bonus: u32,
    /// Retour à la sélection des personnages (`world/return_login.rs`) : adresse « hôte:port » du serveur de connexion
    /// donnée au client (`ReturnToLogin.LoginAddress`, vide : le client reprend celle où il s'est connecté) et durée de
    /// validité de la clé, en secondes (`ReturnToLogin.KeySeconds`, 60).
    pub return_login_address: String,
    pub return_login_key_secs: u64,
    /// Combats de Shrine (`world/shrine.rs`) : ouverture selon l'horaire de la table `shrine` (`Shrine.Enabled`, 1 ;
    /// 0 : seulement par la commande MJ `/shrine open`).
    pub shrine_enabled: bool,
    /// Titres (`world/titles.rs`) : Defender of Chantra et Schola de rangs 1 à 3, d'origine incertaine (`Title.Schola`,
    /// 0) ; délai entre deux changements du titre actif, en secondes (`Title.ChangeDelaySeconds`, 7200 : les « 2 hours »
    /// du message du client ; 0 : aucun) ; un « <Title Manager> » ouvre les fenêtres des titres (op 10) au lieu du
    /// dialogue (`Title.ManagerOpensWindow`, 1) ; une condition de collecte compte aussi les morts de la créature
    /// (`Title.CollectCountsKills`, 0 : seulement les récoltes, comme le disent les textes). Choix d'ArchCore.
    pub title_schola: bool,
    pub title_change_delay_secs: i64,
    pub title_manager_window: bool,
    pub title_collect_counts_kills: bool,
    /// Battle Square (`world/battlesquare.rs`) : un superviseur (PNJ 551 à 554) envoie à l'étage du niveau du joueur
    /// quand il lui parle (`BattleSquare.SupervisorTeleport`, 1 ; choix d'ArchCore, aucun portail n'y mène) ; TID des
    /// crânes de niveau 1, 2 et 3 (`BattleSquare.SkullTids`, « 500,981,982 » : Skull of Spite, of Hatred, of Blood).
    pub battle_square_supervisor_teleport: bool,
    pub battle_square_skull_tids: Vec<u32>,
    /// Battleground (`world/battlesquare.rs`) : toujours ouvert ; avec un horaire « HH:MM-HH:MM » (plusieurs séparés par
    /// des « ; »), début et fin annoncés par le paquet 0x58 (`Battleground.Schedule`, vide : aucune annonce).
    pub battleground_schedule: String,
    /// Guerres de siège (`world/siege/`) : calendrier automatique (`Siege.Enabled`, 1 ; 0 : seulement les commandes MJ
    /// `/siege`) ; conditions d'une guilde candidate, membres et âge en jours (`Siege.MinGuildMembers`, 30, et
    /// `Siege.MinGuildAgeDays`, 14, les valeurs du client) ; durée du combat en minutes (`Siege.DurationMinutes`, 0 : celle
    /// de SiegeWar.txt, à défaut 120) et du carving en secondes (`Siege.CarveSeconds`, 0 : StampingTime de SiegeWar.txt) ;
    /// dégâts d'un tir de catapulte en pour cent des PV de la cible (`Siege.CatapultDamagePercent`, 5 ; choix d'ArchCore).
    pub siege_enabled: bool,
    pub siege_min_guild_members: usize,
    pub siege_min_guild_age_days: i64,
    pub siege_duration_minutes: i64,
    pub siege_carve_seconds: i64,
    pub siege_catapult_damage_percent: f64,
    /// Titre d'ArchLord (`world/archlord.rs`) : gardes royaux au plus (`Archlord.MaxGuards`, 10) ; durée de l'étape
    /// « portail » de la guerre de Rensphere avant le combat, en minutes (`Archlord.PortalMinutes`, 10) ; durée du
    /// décalage de 12 h de l'horloge de « Day and Night », en minutes (`Archlord.SkyMinutes`, 5). Choix d'ArchCore.
    pub archlord_max_guards: usize,
    pub archlord_portal_minutes: i64,
    pub archlord_sky_minutes: i64,
    /// Taxes des régions (`world/tax.rs`) : versement hebdomadaire des recettes, jour (`Tax.PayoutDay`, 1 lundi à 7
    /// dimanche) et heure (`Tax.PayoutHour`, 0) dans le fuseau `World.TimeZone`. Choix d'ArchCore.
    pub tax_payout_day: u32,
    pub tax_payout_hour: u32,
    /// Anti-triche côté serveur (`world/anticheat.rs`, réglages `AntiCheat.*`).
    #[serde(skip)]
    pub anticheat: AntiCheatConfig,
    /// Interface SOAP d'administration (`soap/`, réglages `SOAP.*`).
    #[serde(skip)]
    pub soap: SoapConfig,
    /// Règles de jeu proposées d'après les tables de l'épisode 8 (réglages `Rules.*`).
    #[serde(skip)]
    pub rules: RulesConfig,
}

/// Sanction d'un joueur qui cumule les anomalies (`AntiCheat.Action`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AntiCheatAction {
    /// Journal seulement.
    #[default]
    Log,
    /// Déconnexion.
    Kick,
    /// Bannissement du compte (`AntiCheat.BanHours`), puis déconnexion.
    Ban,
}

impl AntiCheatAction {
    pub fn name(self) -> &'static str {
        match self {
            AntiCheatAction::Log => "log",
            AntiCheatAction::Kick => "kick",
            AntiCheatAction::Ban => "ban",
        }
    }
}

/// Anti-triche (`world/anticheat.rs`) : contrôles des déplacements et de la cadence des coups (`AntiCheat.Enabled`, 1) ;
/// sanction (`AntiCheat.Action` : log, kick ou ban pour `AntiCheat.BanHours` heures, 0 : sans fin) quand un joueur cumule
/// `AntiCheat.Threshold` anomalies en `AntiCheat.WindowMinutes` minutes. Tolérances : vitesse de course en pour cent
/// (`AntiCheat.SpeedTolerance`) plus une marge fixe de lag en unités (`AntiCheat.MoveSlack`), cadence des coups en pour cent
/// de la vitesse d'attaque (`AntiCheat.AttackTolerance`). Paquets par seconde et par connexion (`AntiCheat.MaxPacketsPerSecond`,
/// rafale `AntiCheat.PacketBurst` ; 0 : sans limite), appliqués même avec `AntiCheat.Enabled = 0` : c'est une protection du
/// serveur. Valeurs choisies par ArchCore.
#[derive(Clone, Debug, PartialEq)]
pub struct AntiCheatConfig {
    pub enabled: bool,
    pub action: AntiCheatAction,
    pub threshold: usize,
    pub window_minutes: u64,
    pub ban_hours: u64,
    pub speed_tolerance: f64,
    pub move_slack: f64,
    pub attack_tolerance: f64,
    pub max_packets_per_second: u32,
    pub packet_burst: u32,
}

impl Default for AntiCheatConfig {
    fn default() -> Self {
        AntiCheatConfig {
            enabled: true,
            action: AntiCheatAction::Log,
            threshold: 10,
            window_minutes: 10,
            ban_hours: 24,
            speed_tolerance: 150.0,
            move_slack: 300.0,
            attack_tolerance: 150.0,
            max_packets_per_second: 150,
            packet_burst: 500,
        }
    }
}

/// Règles de jeu que ni Archonia ni les tables ne tranchent (`Rules.*`) : chacune est une proposition d'après les colonnes
/// de l'épisode 8, documentée dans son module et réglable ici. Lue partout par `rules()` (valeurs par défaut sans
/// configuration, dans les tests).
#[derive(Clone, Debug, PartialEq)]
pub struct RulesConfig {
    /// Système héroïque (`world/heroic.rs`) : parts héroïques des coups et des compétences (`Rules.Heroic`, 1).
    pub heroic: bool,
    /// Munitions (`world/ammo.rs`) : flèches et carreaux consommés à l'arc et à l'arbalète (`Rules.Ammunition`, 1).
    pub ammunition: bool,
    /// Arme exigée par une compétence (`world/requirement.rs`, colonne `requirement`) : lancement refusé, passive sans
    /// effet (`Rules.WeaponRequirement`, 1).
    pub weapon_requirement: bool,
    /// Objets à durée (`world/lifetime.rs`) : temps de jeu et date d'expiration décomptés (`Rules.ItemLifetime`, 1).
    pub item_lifetime: bool,
    /// Récompenses de niveau (`world/level_reward.rs`) : objets de leveluprewardtable.txt à chaque palier atteint
    /// (`Rules.LevelUpReward`, 1).
    pub level_up_reward: bool,
    /// Boss errants (`world/boss_spawn.rs`) : position tirée parmi celles de spawnbosstemplate.ini, première apparition
    /// différée, annonce (`Rules.BossSpawn`, 1).
    pub boss_spawn: bool,
    /// Répliques des monstres (`world/mob_dialog.rs`) : pour cent des probabilités de mobdialog.txt ; 0 les fait taire
    /// (`Rules.MobDialogRate`, 100).
    pub mob_dialog_rate: u32,
    /// Death Strike (`world/skill_extra.rs`) : mort instantanée d'un monstre ordinaire (`Rules.DeathStrike`, 1).
    pub death_strike: bool,
    /// Clé exigée par une boîte de loterie (`world/lottery.rs`, `Rules.LotteryKeys`).
    pub lottery_keys: bool,
    /// Écart de niveaux (dans les deux sens) au-delà duquel un monstre ne donne qu'une pièce d'or et aucun objet,
    /// règle d'origine (`Rules.LootLevelGap`, 11) ; 0 la coupe.
    pub loot_level_gap: i64,
    /// Invincibilité à l'entrée en jeu, en secondes (`Rules.EntryInvincibleSeconds`, 10 comme après une résurrection,
    /// règle de l'épisode 8) ; 0 la coupe (serveur du simulateur, dont les scénarios se font frapper dès l'entrée).
    pub entry_invincible_secs: u64,
    /// Déplacements forcés des compétences (`move_pos`, recul de Body Check : `Rules.ForcedMove`, 1) ; unités du jeu
    /// par point de `move_distance` (`Rules.KnockbackUnit`, 100 : la table l'exprime sans doute en mètres).
    pub forced_move: bool,
    pub knockback_unit: f64,
    /// Rétrécissement (état 25, `world/status_rules.rs`) : portée d'attaque et dégâts physiques ôtés, pour cent
    /// (`Rules.ShrinkPercent`, 30).
    pub shrink_percent: f64,
    /// Confusion et berserk d'un monstre (états 21 et 24) : délai entre deux coups sur une cible tirée au hasard ou la
    /// plus proche, en millisecondes (`Rules.ConfusionIntervalMs`, 1500).
    pub confusion_interval_ms: u64,
    /// Provocation (Provoke, Zone Provoke) : durée en secondes (`Rules.ProvokeSeconds`, 10).
    pub provoke_secs: u64,
    /// Suiveurs, invocations et renfort des monstres (`world/ai_kin.rs`, colonnes d'aidatatable : `Rules.MonsterKin`,
    /// 1) ; seuil de PV du renfort, pour cent (`Rules.PinchHpPercent`, 30).
    pub monster_kin: bool,
    pub pinch_hp_percent: f64,
}

impl Default for RulesConfig {
    fn default() -> Self {
        RulesConfig {
            heroic: true,
            ammunition: true,
            weapon_requirement: true,
            item_lifetime: true,
            level_up_reward: true,
            boss_spawn: true,
            mob_dialog_rate: 100,
            death_strike: true,
            lottery_keys: true,
            loot_level_gap: 11,
            entry_invincible_secs: 10,
            forced_move: true,
            knockback_unit: 100.0,
            shrink_percent: 30.0,
            confusion_interval_ms: 1500,
            provoke_secs: 10,
            monster_kin: true,
            pinch_hp_percent: 30.0,
        }
    }
}

static RULES: std::sync::OnceLock<RulesConfig> = std::sync::OnceLock::new();

/// Règles de jeu du serveur (`Rules.*`) : celles de la configuration chargée, sinon les valeurs par défaut.
pub fn rules() -> &'static RulesConfig {
    RULES.get_or_init(RulesConfig::default)
}

/// Fixe les règles de jeu (au démarrage du serveur monde ; sans effet si elles ont déjà été lues).
pub fn set_rules(r: RulesConfig) {
    let _ = RULES.set(r);
}

/// Interface SOAP d'administration (`soap/`), compatible avec celle d'AzerothCore et de TrinityCore : désactivée par défaut
/// (`SOAP.Enabled`, 0), écoute sur `SOAP.IP`:`SOAP.Port` (127.0.0.1:7878, comme eux), réservée aux comptes de niveau MJ
/// `SOAP.MinGmLevel` au moins (3, comme SEC_ADMINISTRATOR).
#[derive(Clone, Debug, PartialEq)]
pub struct SoapConfig {
    pub enabled: bool,
    pub ip: String,
    pub port: u16,
    pub min_gm_level: i64,
}

impl Default for SoapConfig {
    fn default() -> Self {
        SoapConfig { enabled: false, ip: "127.0.0.1".into(), port: 7878, min_gm_level: 3 }
    }
}

/// Fuseau de l'horloge envoyée au client (`World.TimeZone`). Le client calcule l'heure du ciel par
/// `(ms / 3 600 000) % 24` sans correction de fuseau : `Local` lui donne l'heure de la machine.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TimeZone {
    #[default]
    Local,
    Utc,
}

impl TimeZone {
    /// Millisecondes à envoyer dans AGPMTIMER champ 1 : époque Unix, décalée du fuseau local pour
    /// `Local` (le même instant « lu » comme s'il était UTC).
    pub fn game_time_ms(self) -> i64 {
        match self {
            TimeZone::Utc => chrono::Utc::now().timestamp_millis(),
            TimeZone::Local => chrono::Local::now().naive_local().and_utc().timestamp_millis(),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            TimeZone::Local => "local",
            TimeZone::Utc => "utc",
        }
    }
}

fn start_positions<'de, D: serde::Deserializer<'de>>(d: D) -> Result<HashMap<String, StartPosition>, D::Error> {
    let raw: HashMap<String, serde_json::Value> = HashMap::deserialize(d)?;
    Ok(raw.into_iter().filter_map(|(k, v)| serde_json::from_value::<StartPosition>(v).ok().map(|p| (k, p))).collect())
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DatabaseConfig {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub connection_limit: usize,
    pub auth: String,
    pub characters: String,
    pub world: String,
    /// Base des journaux (échanges, boutiques, banque, MJ), en écriture seule.
    pub logs: String,
    /// Seuil (ms) au-delà duquel une requête est notée comme lente ; 0 : jamais.
    pub slow_query_ms: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ClientConfig {
    pub data_dir: String,
    /// Dossier écrit par `archcore export-client-tables` : le serveur monde annonce l'empreinte de son `tables.toml`
    /// (capacité `client-tables/1`) ; vide : rien d'annoncé.
    pub tables_dir: String,
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    pub login: Listen,
    pub world: WorldConfig,
    pub database: DatabaseConfig,
    pub client: ClientConfig,
    /// Fichiers lus.
    #[serde(skip)]
    pub files: Vec<PathBuf>,
    #[serde(skip)]
    pub root: PathBuf,
}

impl Default for Listen {
    fn default() -> Self {
        Listen { port: 11002, bind: "0.0.0.0".into() }
    }
}

impl Default for WorldConfig {
    fn default() -> Self {
        WorldConfig {
            port: 11008,
            bind: "0.0.0.0".into(),
            name: "ArchCore".into(),
            group: "ArchCore".into(),
            public_address: "127.0.0.1".into(),
            start_positions: HashMap::new(),
            view_radius: 8000.0,
            monster_density: 1.0,
            creature_speed: 1.0,
            language: "fr".into(),
            rates: HashMap::new(),
            gm_command_levels: HashMap::new(),
            exit_on_restart: false,
            time_zone: TimeZone::Local,
            slow_packet_ms: 100,
            guild_battle_ready_secs: 180,
            guild_destroy_delay_hours: 24,
            mentor_max_mentees: 3,
            mentor_min_level: 50,
            mentee_min_level: 1,
            mentee_max_level: 30,
            pvp_murderer_points: 20,
            pvp_remission_points: 2,
            item_weapon_wear_chance: 10.0,
            item_armor_wear_chance: 10.0,
            item_transform_max_ms: 0,
            skill_downtime_secs: -1,
            time_speed: 6,
            time_start: -1,
            weather_auto: false,
            weather_minutes: 30,
            weather_rain_chance: 20.0,
            weather_snow_chance: 10.0,
            auction_max_sales: 100,
            auction_expire_days: 30,
            summons_stat_scale: 100.0,
            chat_shout_range: 0.0,
            wanted_expire_days: 7,
            wanted_exp_loss_percent: 5.0,
            death_exp_penalty_percent: 0.0,
            death_exp_penalty_rogue_percent: 0.0,
            skill_game_bonus_divisor: 10.0,
            recall_request_secs: 60,
            recall_allow_in_combat: false,
            recall_excluded_items: vec![4817],
            social_min_interval_ms: 1000,
            party_invite_level_gap: 10,
            party_effect_range: 1600.0,
            party_bonus_percent: 2,
            party_bonus_points: 50,
            party_bonus_max_level_gap: 20,
            bank_secret_safe_max_extra_pages: 3,
            convert_lucky_scroll_bonus: 0,
            return_login_address: String::new(),
            return_login_key_secs: 60,
            shrine_enabled: true,
            title_schola: false,
            title_change_delay_secs: 7200,
            title_manager_window: true,
            title_collect_counts_kills: false,
            battle_square_supervisor_teleport: true,
            battle_square_skull_tids: vec![500, 981, 982],
            battleground_schedule: String::new(),
            siege_enabled: true,
            siege_min_guild_members: 30,
            siege_min_guild_age_days: 14,
            siege_duration_minutes: 0,
            siege_carve_seconds: 0,
            siege_catapult_damage_percent: 5.0,
            archlord_max_guards: 10,
            archlord_portal_minutes: 10,
            archlord_sky_minutes: 5,
            tax_payout_day: 1,
            tax_payout_hour: 0,
            anticheat: AntiCheatConfig::default(),
            soap: SoapConfig::default(),
            rules: RulesConfig::default(),
        }
    }
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        DatabaseConfig {
            host: "127.0.0.1".into(),
            port: 3306,
            user: "root".into(),
            password: "archcore".into(),
            connection_limit: 8,
            auth: "archcore_auth".into(),
            characters: "archcore_characters".into(),
            world: "archcore_world".into(),
            logs: "archcore_logs".into(),
            slow_query_ms: 200,
        }
    }
}

impl Default for ClientConfig {
    fn default() -> Self {
        ClientConfig { data_dir: "../client/ArchLord/Game".into(), tables_dir: String::new() }
    }
}

/// Fichiers de configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Auth,
    World,
}

impl Which {
    pub fn file_name(self) -> &'static str {
        match self {
            Which::Auth => "auth.conf",
            Which::World => "world.conf",
        }
    }
}

/// Racine du projet : `ARCHCORE_ROOT`, sinon le dossier courant.
pub fn root() -> PathBuf {
    std::env::var_os("ARCHCORE_ROOT").map(PathBuf::from).unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
}

/// Dossier de configuration : `ARCHCORE_CONF_DIR`, sinon `<racine>/config`.
pub fn conf_dir(root: &Path) -> PathBuf {
    std::env::var_os("ARCHCORE_CONF_DIR").map(PathBuf::from).unwrap_or_else(|| root.join("config"))
}

/// Lignes `Clé = valeur` d'un fichier .conf (commentaires `#` et en-têtes `[…]` ignorés, guillemets ôtés).
pub fn parse_conf(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
                return None;
            }
            let (k, v) = line.split_once('=')?;
            let v = v.trim();
            let v = v.strip_prefix('"').and_then(|x| x.strip_suffix('"')).unwrap_or(v);
            Some((k.trim().to_string(), v.to_string()))
        })
        .collect()
}

/// Variable d'environnement qui remplace une clé : `World.ViewRadius` → `ARCHCORE_WORLD_VIEW_RADIUS`.
pub fn env_name(key: &str) -> String {
    let mut out = String::from("ARCHCORE_");
    let mut prev: Option<char> = None;
    for c in key.chars() {
        if c == '.' {
            out.push('_');
        } else {
            if c.is_ascii_uppercase() && prev.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit()) {
                out.push('_');
            }
            out.push(c.to_ascii_uppercase());
        }
        prev = Some(c);
    }
    out
}

/// Valeurs lues, avec les variables d'environnement par-dessus, et le suivi des clés utilisées.
pub struct Settings {
    values: BTreeMap<String, String>,
    used: RefCell<BTreeSet<String>>,
    env: Box<dyn Fn(&str) -> Option<String>>,
    /// Signaler les clés absentes (désactivé pour un fichier qui ne les concerne pas).
    pub warn_missing: bool,
    pub source: String,
}

impl Settings {
    pub fn new(values: BTreeMap<String, String>, source: &str) -> Self {
        Settings { values, used: RefCell::default(), env: Box::new(|k| std::env::var(env_name(k)).ok()), warn_missing: true, source: source.into() }
    }

    #[cfg(test)]
    fn with_env(mut self, env: impl Fn(&str) -> Option<String> + 'static) -> Self {
        self.env = Box::new(env);
        self
    }

    fn raw(&self, key: &str) -> Option<String> {
        self.used.borrow_mut().insert(key.to_string());
        (self.env)(key).or_else(|| self.values.get(key).cloned())
    }

    pub fn string(&self, key: &str, default: &str) -> String {
        match self.raw(key) {
            Some(v) => v,
            None => {
                if self.warn_missing {
                    warn!("configuration : {key} absente de {}, valeur par défaut « {default} »", self.source);
                }
                default.to_string()
            }
        }
    }

    pub fn parse<T: std::str::FromStr + std::fmt::Display>(&self, key: &str, default: T) -> T {
        match self.raw(key) {
            Some(v) => v.trim().parse().unwrap_or_else(|_| {
                warn!("configuration : {key} = « {v} » illisible dans {}, valeur par défaut {default}", self.source);
                default
            }),
            None => {
                if self.warn_missing {
                    warn!("configuration : {key} absente de {}, valeur par défaut {default}", self.source);
                }
                default
            }
        }
    }

    pub fn flag(&self, key: &str, default: bool) -> bool {
        self.parse::<i64>(key, default as i64) != 0
    }

    /// Clés `<préfixe>.<suite>` présentes : (suite, valeur).
    pub fn prefixed(&self, prefix: &str) -> Vec<(String, String)> {
        let p = format!("{prefix}.");
        let keys: Vec<String> = self.values.keys().filter(|k| k.starts_with(&p)).cloned().collect();
        keys.into_iter().filter_map(|k| self.raw(&k).map(|v| (k[p.len()..].to_string(), v))).collect()
    }

    /// Clés présentes que personne n'a lues (fautes de frappe…).
    pub fn unused(&self) -> Vec<String> {
        let used = self.used.borrow();
        self.values.keys().filter(|k| !used.contains(*k)).cloned().collect()
    }
}

/// Réglages de `auth.conf` et des clés communes.
fn read_common(s: &Settings, cfg: &mut Config) {
    let d = DatabaseConfig::default();
    cfg.database = DatabaseConfig {
        host: s.string("Database.Host", &d.host),
        port: s.parse("Database.Port", d.port),
        user: s.string("Database.User", &d.user),
        password: s.string("Database.Password", &d.password),
        connection_limit: s.parse("Database.ConnectionLimit", d.connection_limit),
        auth: s.string("Database.Auth", &d.auth),
        characters: s.string("Database.Characters", &d.characters),
        world: s.string("Database.World", &d.world),
        logs: s.string("Database.Logs", &d.logs),
        slow_query_ms: s.parse("Database.SlowQueryMs", d.slow_query_ms),
    };
}

fn read_auth(s: &Settings, cfg: &mut Config) {
    let d = Listen::default();
    cfg.login = Listen { port: s.parse("LoginServer.Port", d.port), bind: s.string("LoginServer.Bind", &d.bind) };
    read_common(s, cfg);
}

fn read_world(s: &Settings, cfg: &mut Config) {
    let d = WorldConfig::default();
    read_common(s, cfg);
    cfg.client.data_dir = s.string("Client.DataDir", &ClientConfig::default().data_dir);
    cfg.client.tables_dir = s.string("Client.TablesDir", "");
    let time_zone = match s.string("World.TimeZone", "local").to_ascii_lowercase().as_str() {
        "utc" => TimeZone::Utc,
        "local" => TimeZone::Local,
        other => {
            warn!("configuration : World.TimeZone = « {other} » inconnu (local ou utc), heure locale");
            TimeZone::Local
        }
    };
    let mut start_positions: HashMap<String, StartPosition> = HashMap::new();
    for (rest, v) in s.prefixed("StartPosition") {
        let Some((race, field)) = rest.split_once('.') else { continue };
        let p = start_positions.entry(race.to_string()).or_default();
        match field {
            "Village" => p.village = Some(v),
            "X" => p.x = v.trim().parse().unwrap_or(0.0),
            "Y" => p.y = v.trim().parse().unwrap_or(0.0),
            "Z" => p.z = v.trim().parse().unwrap_or(0.0),
            _ => warn!("configuration : StartPosition.{rest} inconnue"),
        }
    }
    // Rate.Exp → « exp », Rate.UniqueDrop → « uniqueDrop » : première lettre en minuscule.
    let rates = s
        .prefixed("Rate")
        .into_iter()
        .filter_map(|(k, v)| {
            let mut c = k.chars();
            let name = c.next().map(|f| f.to_ascii_lowercase().to_string() + c.as_str())?;
            v.trim().parse::<f64>().ok().map(|x| (name, x))
        })
        .collect();
    let ac = AntiCheatConfig::default();
    let action = match s.string("AntiCheat.Action", ac.action.name()).to_ascii_lowercase().as_str() {
        "log" => AntiCheatAction::Log,
        "kick" => AntiCheatAction::Kick,
        "ban" => AntiCheatAction::Ban,
        other => {
            warn!("configuration : AntiCheat.Action = « {other} » inconnue (log, kick ou ban), journal seul");
            AntiCheatAction::Log
        }
    };
    let anticheat = AntiCheatConfig {
        enabled: s.flag("AntiCheat.Enabled", ac.enabled),
        action,
        threshold: s.parse("AntiCheat.Threshold", ac.threshold).max(1),
        window_minutes: s.parse("AntiCheat.WindowMinutes", ac.window_minutes).max(1),
        ban_hours: s.parse("AntiCheat.BanHours", ac.ban_hours),
        speed_tolerance: s.parse("AntiCheat.SpeedTolerance", ac.speed_tolerance).clamp(100.0, 1000.0),
        move_slack: s.parse("AntiCheat.MoveSlack", ac.move_slack).max(0.0),
        attack_tolerance: s.parse("AntiCheat.AttackTolerance", ac.attack_tolerance).clamp(100.0, 1000.0),
        max_packets_per_second: s.parse("AntiCheat.MaxPacketsPerSecond", ac.max_packets_per_second),
        packet_burst: s.parse("AntiCheat.PacketBurst", ac.packet_burst),
    };
    let rd = RulesConfig::default();
    let rules = RulesConfig {
        heroic: s.flag("Rules.Heroic", rd.heroic),
        ammunition: s.flag("Rules.Ammunition", rd.ammunition),
        weapon_requirement: s.flag("Rules.WeaponRequirement", rd.weapon_requirement),
        item_lifetime: s.flag("Rules.ItemLifetime", rd.item_lifetime),
        level_up_reward: s.flag("Rules.LevelUpReward", rd.level_up_reward),
        boss_spawn: s.flag("Rules.BossSpawn", rd.boss_spawn),
        mob_dialog_rate: s.parse("Rules.MobDialogRate", rd.mob_dialog_rate as i64).clamp(0, crate::world::mob_dialog::MAX_RATE as i64) as u32,
        death_strike: s.flag("Rules.DeathStrike", rd.death_strike),
        lottery_keys: s.flag("Rules.LotteryKeys", rd.lottery_keys),
        loot_level_gap: s.parse("Rules.LootLevelGap", rd.loot_level_gap).max(0),
        entry_invincible_secs: s.parse("Rules.EntryInvincibleSeconds", rd.entry_invincible_secs as i64).clamp(0, 600) as u64,
        forced_move: s.flag("Rules.ForcedMove", rd.forced_move),
        knockback_unit: s.parse("Rules.KnockbackUnit", rd.knockback_unit).clamp(0.0, 1000.0),
        shrink_percent: s.parse("Rules.ShrinkPercent", rd.shrink_percent).clamp(0.0, 90.0),
        confusion_interval_ms: s.parse("Rules.ConfusionIntervalMs", rd.confusion_interval_ms).max(300),
        provoke_secs: s.parse("Rules.ProvokeSeconds", rd.provoke_secs).max(1),
        monster_kin: s.flag("Rules.MonsterKin", rd.monster_kin),
        pinch_hp_percent: s.parse("Rules.PinchHpPercent", rd.pinch_hp_percent).clamp(1.0, 99.0),
    };
    let sd = SoapConfig::default();
    let soap = SoapConfig {
        enabled: s.flag("SOAP.Enabled", sd.enabled),
        ip: s.string("SOAP.IP", &sd.ip),
        port: s.parse("SOAP.Port", sd.port),
        min_gm_level: s.parse("SOAP.MinGmLevel", sd.min_gm_level).max(1),
    };
    let gm_command_levels = s.prefixed("GM.CommandLevel").into_iter().filter_map(|(k, v)| v.trim().parse::<i64>().ok().map(|x| (k, x))).collect();
    cfg.world = WorldConfig {
        port: s.parse("WorldServer.Port", d.port),
        bind: s.string("WorldServer.Bind", &d.bind),
        name: s.string("WorldServer.Name", &d.name),
        group: s.string("WorldServer.Group", &d.group),
        public_address: s.string("WorldServer.PublicAddress", &d.public_address),
        start_positions,
        view_radius: s.parse("World.ViewRadius", d.view_radius),
        monster_density: s.parse("World.MonsterDensity", d.monster_density),
        creature_speed: s.parse("World.CreatureSpeed", d.creature_speed),
        slow_packet_ms: s.parse("World.SlowPacketMs", d.slow_packet_ms),
        guild_battle_ready_secs: s.parse("Guild.BattleReadySeconds", d.guild_battle_ready_secs),
        guild_destroy_delay_hours: s.parse("Guild.DestroyDelayHours", d.guild_destroy_delay_hours).max(0),
        mentor_max_mentees: s.parse("Mentor.MaxMentees", d.mentor_max_mentees).max(0),
        mentor_min_level: s.parse("Mentor.MentorMinLevel", d.mentor_min_level),
        mentee_min_level: s.parse("Mentor.MenteeMinLevel", d.mentee_min_level),
        mentee_max_level: s.parse("Mentor.MenteeMaxLevel", d.mentee_max_level),
        pvp_murderer_points: s.parse("PvP.MurdererPointsPerKill", d.pvp_murderer_points),
        pvp_remission_points: s.parse("PvP.RemissionPoints", d.pvp_remission_points),
        item_weapon_wear_chance: s.parse("Item.WeaponWearChance", d.item_weapon_wear_chance),
        item_armor_wear_chance: s.parse("Item.ArmorWearChance", d.item_armor_wear_chance),
        item_transform_max_ms: s.parse("Item.TransformMaxDurationMs", d.item_transform_max_ms),
        skill_downtime_secs: s.parse("Skill.DowntimeSeconds", d.skill_downtime_secs).max(-1),
        time_speed: s.parse("World.TimeSpeed", d.time_speed).max(1),
        time_start: s.parse("World.TimeStart", d.time_start).clamp(-1, 23),
        weather_auto: s.flag("World.WeatherAuto", d.weather_auto),
        weather_minutes: s.parse("World.WeatherMinutes", d.weather_minutes).max(1),
        weather_rain_chance: s.parse("World.WeatherRainChance", d.weather_rain_chance),
        weather_snow_chance: s.parse("World.WeatherSnowChance", d.weather_snow_chance),
        auction_max_sales: s.parse("Auction.MaxSales", d.auction_max_sales).clamp(1, 100),
        auction_expire_days: s.parse("Auction.ExpireDays", d.auction_expire_days).max(1),
        summons_stat_scale: s.parse("Summons.StatScale", d.summons_stat_scale).clamp(1.0, 10_000.0),
        chat_shout_range: s.parse("Chat.ShoutRange", d.chat_shout_range).max(0.0),
        wanted_expire_days: s.parse("Wanted.ExpireDays", d.wanted_expire_days).max(1),
        wanted_exp_loss_percent: s.parse("Wanted.ExpLossPercent", d.wanted_exp_loss_percent).clamp(0.0, 100.0),
        death_exp_penalty_percent: s.parse("Death.ExpPenaltyPercent", d.death_exp_penalty_percent).clamp(0.0, 100.0),
        death_exp_penalty_rogue_percent: s.parse("Death.ExpPenaltyRoguePercent", d.death_exp_penalty_rogue_percent).clamp(0.0, 100.0),
        skill_game_bonus_divisor: s.parse("Skill.GameBonusDivisor", d.skill_game_bonus_divisor).max(0.01),
        recall_request_secs: s.parse("Recall.RequestSeconds", d.recall_request_secs).max(5),
        recall_allow_in_combat: s.flag("Recall.AllowInCombat", d.recall_allow_in_combat),
        recall_excluded_items: s.string("Recall.ExcludedItems", "4817").split(',').filter_map(|t| t.trim().parse().ok()).collect(),
        social_min_interval_ms: s.parse("Social.MinIntervalMs", d.social_min_interval_ms),
        party_invite_level_gap: s.parse("Party.InviteLevelGap", d.party_invite_level_gap).max(0),
        party_effect_range: s.parse("Party.EffectRange", d.party_effect_range).max(0.0),
        party_bonus_percent: s.parse("Party.BonusPercentPerMember", d.party_bonus_percent).clamp(0, 30),
        party_bonus_points: s.parse("Party.BonusPointsPerMember", d.party_bonus_points).clamp(0, 8000),
        party_bonus_max_level_gap: s.parse("Party.BonusMaxLevelGap", d.party_bonus_max_level_gap).max(0),
        bank_secret_safe_max_extra_pages: s.parse("Bank.SecretSafeMaxExtraPages", d.bank_secret_safe_max_extra_pages).clamp(1, 3),
        convert_lucky_scroll_bonus: s.parse("Convert.LuckyScrollBonus", d.convert_lucky_scroll_bonus).min(100),
        return_login_address: s.string("ReturnToLogin.LoginAddress", &d.return_login_address),
        return_login_key_secs: s.parse("ReturnToLogin.KeySeconds", d.return_login_key_secs).max(5),
        shrine_enabled: s.flag("Shrine.Enabled", d.shrine_enabled),
        title_schola: s.flag("Title.Schola", d.title_schola),
        title_change_delay_secs: s.parse("Title.ChangeDelaySeconds", d.title_change_delay_secs).max(0),
        title_manager_window: s.flag("Title.ManagerOpensWindow", d.title_manager_window),
        title_collect_counts_kills: s.flag("Title.CollectCountsKills", d.title_collect_counts_kills),
        battle_square_supervisor_teleport: s.flag("BattleSquare.SupervisorTeleport", d.battle_square_supervisor_teleport),
        battle_square_skull_tids: s
            .string("BattleSquare.SkullTids", "500,981,982")
            .split(',')
            .filter_map(|t| t.trim().parse().ok())
            .collect(),
        battleground_schedule: s.string("Battleground.Schedule", &d.battleground_schedule),
        siege_enabled: s.flag("Siege.Enabled", d.siege_enabled),
        siege_min_guild_members: s.parse("Siege.MinGuildMembers", d.siege_min_guild_members),
        siege_min_guild_age_days: s.parse("Siege.MinGuildAgeDays", d.siege_min_guild_age_days).max(0),
        siege_duration_minutes: s.parse("Siege.DurationMinutes", d.siege_duration_minutes).max(0),
        siege_carve_seconds: s.parse("Siege.CarveSeconds", d.siege_carve_seconds).max(0),
        siege_catapult_damage_percent: s.parse("Siege.CatapultDamagePercent", d.siege_catapult_damage_percent).clamp(0.0, 100.0),
        archlord_max_guards: s.parse("Archlord.MaxGuards", d.archlord_max_guards).min(50),
        archlord_portal_minutes: s.parse("Archlord.PortalMinutes", d.archlord_portal_minutes).max(0),
        archlord_sky_minutes: s.parse("Archlord.SkyMinutes", d.archlord_sky_minutes).max(1),
        tax_payout_day: s.parse("Tax.PayoutDay", d.tax_payout_day).clamp(1, 7),
        tax_payout_hour: s.parse("Tax.PayoutHour", d.tax_payout_hour).min(23),
        anticheat,
        soap,
        rules,
        language: s.string("World.Language", &d.language),
        rates,
        gm_command_levels,
        exit_on_restart: s.flag("World.ExitOnRestart", d.exit_on_restart),
        time_zone,
    };
}

/// Chemin d'un .conf, créé depuis son modèle .dist s'il manque.
pub fn ensure_conf(dir: &Path, which: Which) -> anyhow::Result<PathBuf> {
    let path = dir.join(which.file_name());
    if !path.exists() {
        let dist = dir.join(format!("{}.dist", which.file_name()));
        anyhow::ensure!(dist.exists(), "{} introuvable, ni son modèle {}", path.display(), dist.display());
        std::fs::copy(&dist, &path)?;
        crate::info!("configuration : {} créé à partir de {}", path.display(), dist.display());
    }
    Ok(path)
}

fn read_file(path: &Path) -> anyhow::Result<Settings> {
    let text = std::fs::read_to_string(path).map_err(|e| anyhow::anyhow!("{} : {e}", path.display()))?;
    let values: BTreeMap<String, String> = parse_conf(&text).into_iter().collect();
    Ok(Settings::new(values, &path.display().to_string()))
}

/// Configuration de `archcore all` et des outils : `auth.conf` puis `world.conf`.
pub fn load() -> anyhow::Result<Config> {
    load_mode("all")
}

/// Configuration pour `login` (auth.conf), `world` (world.conf) ou `all` (les deux).
pub fn load_mode(mode: &str) -> anyhow::Result<Config> {
    let root = root();
    let dir = conf_dir(&root);
    let mut cfg = Config { root, ..Default::default() };
    let wanted: &[Which] = match mode {
        "login" => &[Which::Auth],
        "world" => &[Which::World],
        _ => &[Which::Auth, Which::World],
    };
    for which in wanted {
        let path = ensure_conf(&dir, *which)?;
        let s = read_file(&path)?;
        let before = (!cfg.files.is_empty()).then(|| format!("{:?}", cfg.database));
        match which {
            Which::Auth => read_auth(&s, &mut cfg),
            Which::World => read_world(&s, &mut cfg),
        }
        if before.is_some_and(|b| b != format!("{:?}", cfg.database)) {
            warn!("configuration : Database.* diffère entre auth.conf et world.conf, celle de {} est retenue", path.display());
        }
        for k in s.unused() {
            warn!("configuration : clé inconnue {k} dans {}", path.display());
        }
        cfg.files.push(path);
    }
    Ok(cfg)
}

/// Lit une ancienne configuration JSON (`archcore.json`) pour la migration.
pub fn load_json(file: &Path) -> anyhow::Result<Config> {
    let text = std::fs::read_to_string(file).map_err(|e| anyhow::anyhow!("{} : {e}", file.display()))?;
    serde_json::from_str(&text).map_err(|e| anyhow::anyhow!("configuration {} : {e}", file.display()))
}

/// Remplace dans un modèle .dist les valeurs des clés connues (`Clé = valeur`) et ajoute les autres à la fin.
pub fn fill_template(template: &str, values: &[(String, String)]) -> String {
    let mut pending: Vec<&(String, String)> = values.iter().collect();
    let mut out = String::new();
    for line in template.lines() {
        let t = line.trim_start();
        let key = (!t.starts_with('#') && !t.starts_with('[')).then(|| t.split_once('=').map(|(k, _)| k.trim())).flatten();
        match key.and_then(|k| pending.iter().position(|(pk, _)| pk == k)) {
            Some(i) => {
                let (k, v) = pending.remove(i);
                out.push_str(&format!("{k} = {}\n", quote(v)));
            }
            None => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    if !pending.is_empty() {
        out.push_str("\n# Réglages ajoutés par la migration\n");
        for (k, v) in pending {
            out.push_str(&format!("{k} = {}\n", quote(v)));
        }
    }
    out
}

/// Les textes sont entre guillemets, les nombres non.
fn quote(v: &str) -> String {
    if v.parse::<f64>().is_ok() { v.to_string() } else { format!("\"{v}\"") }
}

fn fmt_num(v: f64) -> String {
    if v.fract() == 0.0 { format!("{}", v as i64) } else { v.to_string() }
}

/// Réglages d'une configuration, sous forme de clés .conf, pour `auth.conf` ou `world.conf`.
pub fn to_values(cfg: &Config, which: Which) -> Vec<(String, String)> {
    let d = &cfg.database;
    let mut v: Vec<(String, String)> = Vec::new();
    let mut put = |k: &str, x: String| v.push((k.to_string(), x));
    match which {
        Which::Auth => {
            put("LoginServer.Bind", cfg.login.bind.clone());
            put("LoginServer.Port", cfg.login.port.to_string());
        }
        Which::World => {
            let w = &cfg.world;
            put("WorldServer.Bind", w.bind.clone());
            put("WorldServer.Port", w.port.to_string());
            put("WorldServer.Name", w.name.clone());
            put("WorldServer.Group", w.group.clone());
            put("WorldServer.PublicAddress", w.public_address.clone());
            put("World.Language", w.language.clone());
            put("World.ViewRadius", fmt_num(w.view_radius));
            put("World.MonsterDensity", fmt_num(w.monster_density));
            put("World.CreatureSpeed", fmt_num(w.creature_speed));
            put("World.SlowPacketMs", w.slow_packet_ms.to_string());
            put("Guild.BattleReadySeconds", w.guild_battle_ready_secs.to_string());
            put("Guild.DestroyDelayHours", w.guild_destroy_delay_hours.to_string());
            put("Mentor.MaxMentees", w.mentor_max_mentees.to_string());
            put("Mentor.MentorMinLevel", w.mentor_min_level.to_string());
            put("Mentor.MenteeMinLevel", w.mentee_min_level.to_string());
            put("Mentor.MenteeMaxLevel", w.mentee_max_level.to_string());
            put("PvP.MurdererPointsPerKill", w.pvp_murderer_points.to_string());
            put("PvP.RemissionPoints", w.pvp_remission_points.to_string());
            put("Item.WeaponWearChance", fmt_num(w.item_weapon_wear_chance));
            put("Item.ArmorWearChance", fmt_num(w.item_armor_wear_chance));
            put("Item.TransformMaxDurationMs", w.item_transform_max_ms.to_string());
            put("Skill.DowntimeSeconds", w.skill_downtime_secs.to_string());
            put("World.TimeZone", w.time_zone.name().into());
            put("World.TimeSpeed", w.time_speed.to_string());
            put("World.TimeStart", w.time_start.to_string());
            put("World.WeatherAuto", (w.weather_auto as i64).to_string());
            put("World.WeatherMinutes", w.weather_minutes.to_string());
            put("World.WeatherRainChance", fmt_num(w.weather_rain_chance));
            put("World.WeatherSnowChance", fmt_num(w.weather_snow_chance));
            put("Auction.MaxSales", w.auction_max_sales.to_string());
            put("Auction.ExpireDays", w.auction_expire_days.to_string());
            put("Summons.StatScale", fmt_num(w.summons_stat_scale));
            put("Chat.ShoutRange", fmt_num(w.chat_shout_range));
            put("Wanted.ExpireDays", w.wanted_expire_days.to_string());
            put("Wanted.ExpLossPercent", fmt_num(w.wanted_exp_loss_percent));
            put("Death.ExpPenaltyPercent", fmt_num(w.death_exp_penalty_percent));
            put("Death.ExpPenaltyRoguePercent", fmt_num(w.death_exp_penalty_rogue_percent));
            put("Skill.GameBonusDivisor", fmt_num(w.skill_game_bonus_divisor));
            put("Recall.RequestSeconds", w.recall_request_secs.to_string());
            put("Recall.AllowInCombat", (w.recall_allow_in_combat as i64).to_string());
            put("Recall.ExcludedItems", w.recall_excluded_items.iter().map(|t| t.to_string()).collect::<Vec<_>>().join(","));
            put("Social.MinIntervalMs", w.social_min_interval_ms.to_string());
            put("Party.InviteLevelGap", w.party_invite_level_gap.to_string());
            put("Party.EffectRange", fmt_num(w.party_effect_range));
            put("Party.BonusPercentPerMember", w.party_bonus_percent.to_string());
            put("Party.BonusPointsPerMember", w.party_bonus_points.to_string());
            put("Party.BonusMaxLevelGap", w.party_bonus_max_level_gap.to_string());
            put("Bank.SecretSafeMaxExtraPages", w.bank_secret_safe_max_extra_pages.to_string());
            put("Convert.LuckyScrollBonus", w.convert_lucky_scroll_bonus.to_string());
            put("ReturnToLogin.LoginAddress", w.return_login_address.clone());
            put("ReturnToLogin.KeySeconds", w.return_login_key_secs.to_string());
            put("Shrine.Enabled", (w.shrine_enabled as i64).to_string());
            put("Title.Schola", (w.title_schola as i64).to_string());
            put("Title.ChangeDelaySeconds", w.title_change_delay_secs.to_string());
            put("Title.ManagerOpensWindow", (w.title_manager_window as i64).to_string());
            put("Title.CollectCountsKills", (w.title_collect_counts_kills as i64).to_string());
            put("BattleSquare.SupervisorTeleport", (w.battle_square_supervisor_teleport as i64).to_string());
            put("BattleSquare.SkullTids", w.battle_square_skull_tids.iter().map(|t| t.to_string()).collect::<Vec<_>>().join(","));
            put("Battleground.Schedule", w.battleground_schedule.clone());
            put("Siege.Enabled", (w.siege_enabled as i64).to_string());
            put("Siege.MinGuildMembers", w.siege_min_guild_members.to_string());
            put("Siege.MinGuildAgeDays", w.siege_min_guild_age_days.to_string());
            put("Siege.DurationMinutes", w.siege_duration_minutes.to_string());
            put("Siege.CarveSeconds", w.siege_carve_seconds.to_string());
            put("Siege.CatapultDamagePercent", fmt_num(w.siege_catapult_damage_percent));
            put("Archlord.MaxGuards", w.archlord_max_guards.to_string());
            put("Archlord.PortalMinutes", w.archlord_portal_minutes.to_string());
            put("Archlord.SkyMinutes", w.archlord_sky_minutes.to_string());
            put("Tax.PayoutDay", w.tax_payout_day.to_string());
            put("Tax.PayoutHour", w.tax_payout_hour.to_string());
            let ac = &w.anticheat;
            put("AntiCheat.Enabled", (ac.enabled as i64).to_string());
            put("AntiCheat.Action", ac.action.name().into());
            put("AntiCheat.Threshold", ac.threshold.to_string());
            put("AntiCheat.WindowMinutes", ac.window_minutes.to_string());
            put("AntiCheat.BanHours", ac.ban_hours.to_string());
            put("AntiCheat.SpeedTolerance", fmt_num(ac.speed_tolerance));
            put("AntiCheat.MoveSlack", fmt_num(ac.move_slack));
            put("AntiCheat.AttackTolerance", fmt_num(ac.attack_tolerance));
            put("AntiCheat.MaxPacketsPerSecond", ac.max_packets_per_second.to_string());
            put("AntiCheat.PacketBurst", ac.packet_burst.to_string());
            let r = &w.rules;
            put("Rules.Heroic", (r.heroic as i64).to_string());
            put("Rules.Ammunition", (r.ammunition as i64).to_string());
            put("Rules.WeaponRequirement", (r.weapon_requirement as i64).to_string());
            put("Rules.ItemLifetime", (r.item_lifetime as i64).to_string());
            put("Rules.LevelUpReward", (r.level_up_reward as i64).to_string());
            put("Rules.BossSpawn", (r.boss_spawn as i64).to_string());
            put("Rules.MobDialogRate", r.mob_dialog_rate.to_string());
            put("Rules.DeathStrike", (r.death_strike as i64).to_string());
            put("Rules.LotteryKeys", (r.lottery_keys as i64).to_string());
            put("Rules.LootLevelGap", r.loot_level_gap.to_string());
            put("Rules.EntryInvincibleSeconds", r.entry_invincible_secs.to_string());
            put("Rules.ForcedMove", (r.forced_move as i64).to_string());
            put("Rules.KnockbackUnit", fmt_num(r.knockback_unit));
            put("Rules.ShrinkPercent", fmt_num(r.shrink_percent));
            put("Rules.ConfusionIntervalMs", r.confusion_interval_ms.to_string());
            put("Rules.ProvokeSeconds", r.provoke_secs.to_string());
            put("Rules.MonsterKin", (r.monster_kin as i64).to_string());
            put("Rules.PinchHpPercent", fmt_num(r.pinch_hp_percent));
            put("World.ExitOnRestart", (w.exit_on_restart as i64).to_string());
            put("SOAP.Enabled", (w.soap.enabled as i64).to_string());
            put("SOAP.IP", w.soap.ip.clone());
            put("SOAP.Port", w.soap.port.to_string());
            put("SOAP.MinGmLevel", w.soap.min_gm_level.to_string());
            put("Client.DataDir", cfg.client.data_dir.clone());
            put("Client.TablesDir", cfg.client.tables_dir.clone());
            let mut races: Vec<&String> = w.start_positions.keys().collect();
            races.sort();
            for r in races {
                let p = &w.start_positions[r];
                if let Some(village) = &p.village {
                    put(&format!("StartPosition.{r}.Village"), village.clone());
                }
                put(&format!("StartPosition.{r}.X"), fmt_num(p.x));
                put(&format!("StartPosition.{r}.Y"), fmt_num(p.y));
                put(&format!("StartPosition.{r}.Z"), fmt_num(p.z));
            }
            let mut rates: Vec<(&String, &f64)> = w.rates.iter().collect();
            rates.sort_by_key(|r| r.0);
            for (name, x) in rates {
                let mut c = name.chars();
                let key = c.next().map(|f| f.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default();
                put(&format!("Rate.{key}"), fmt_num(*x));
            }
            let mut levels: Vec<(&String, &i64)> = w.gm_command_levels.iter().collect();
            levels.sort();
            for (cmd, lvl) in levels {
                put(&format!("GM.CommandLevel.{cmd}"), lvl.to_string());
            }
        }
    }
    put("Database.Host", d.host.clone());
    put("Database.Port", d.port.to_string());
    put("Database.User", d.user.clone());
    put("Database.Password", d.password.clone());
    put("Database.ConnectionLimit", d.connection_limit.to_string());
    put("Database.Auth", d.auth.clone());
    put("Database.Characters", d.characters.clone());
    put("Database.World", d.world.clone());
    put("Database.Logs", d.logs.clone());
    put("Database.SlowQueryMs", d.slow_query_ms.to_string());
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(text: &str) -> Settings {
        Settings::new(parse_conf(text).into_iter().collect(), "test").with_env(|_| None)
    }

    #[test]
    fn lecture_d_un_fichier_conf() {
        let text = "[worldserver]\n# commentaire\nWorldServer.Port = 12008\nWorldServer.Name = \"Mon monde\"\n\nWorld.ViewRadius = 6000\n\
                    StartPosition.1.Village = \"Anchorville\"\nStartPosition.1.X = -475955\nStartPosition.1.Y = 4608.5\nStartPosition.1.Z = -66219\n\
                    Rate.Exp = 2\nRate.UniqueDrop = 0.5\nGM.CommandLevel.kill = 3\nWorld.TimeZone = utc\nWorld.ExitOnRestart = 1\nFaute.Frappe = 1\n";
        let s = settings(text);
        let mut cfg = Config::default();
        read_world(&s, &mut cfg);
        let w = &cfg.world;
        assert_eq!((w.port, w.name.as_str(), w.view_radius), (12008, "Mon monde", 6000.0));
        assert_eq!((w.start_positions["1"].village.as_deref(), w.start_positions["1"].y), (Some("Anchorville"), 4608.5));
        assert_eq!((w.rates["exp"], w.rates["uniqueDrop"]), (2.0, 0.5));
        assert_eq!(w.gm_command_levels["kill"], 3);
        assert_eq!((w.time_zone, w.exit_on_restart), (TimeZone::Utc, true));
        assert_eq!(w.bind, "0.0.0.0", "clé absente : défaut");
        assert_eq!(s.unused(), vec!["Faute.Frappe".to_string()]);
    }

    #[test]
    fn reglages_anti_triche() {
        let s = settings("AntiCheat.Action = kick\nAntiCheat.Threshold = 0\nAntiCheat.SpeedTolerance = 50\nAntiCheat.MaxPacketsPerSecond = 0\n");
        let mut cfg = Config::default();
        read_world(&s, &mut cfg);
        let ac = &cfg.world.anticheat;
        assert_eq!((ac.action, ac.threshold, ac.speed_tolerance, ac.max_packets_per_second), (AntiCheatAction::Kick, 1, 100.0, 0), "bornes");
        assert!(ac.enabled && ac.move_slack == 300.0, "défauts");
        read_world(&settings("AntiCheat.Action = \"pendre\"\n"), &mut cfg);
        assert_eq!(cfg.world.anticheat.action, AntiCheatAction::Log, "action inconnue : journal seul");
        assert!(to_values(&cfg, Which::World).iter().any(|(k, v)| k == "AntiCheat.Action" && v == "log"));
    }

    #[test]
    fn reglages_soap() {
        let mut cfg = Config::default();
        read_world(&settings(""), &mut cfg);
        assert_eq!(cfg.world.soap, SoapConfig { enabled: false, ip: "127.0.0.1".into(), port: 7878, min_gm_level: 3 }, "défauts d'AzerothCore");
        read_world(&settings("SOAP.Enabled = 1
SOAP.IP = \"0.0.0.0\"
SOAP.Port = 7879
SOAP.MinGmLevel = 0
"), &mut cfg);
        assert_eq!((cfg.world.soap.enabled, cfg.world.soap.ip.as_str(), cfg.world.soap.port, cfg.world.soap.min_gm_level), (true, "0.0.0.0", 7879, 1), "niveau 1 au moins");
        assert_eq!(env_name("SOAP.MinGmLevel"), "ARCHCORE_SOAP_MIN_GM_LEVEL");
        assert!(to_values(&cfg, Which::World).iter().any(|(k, v)| k == "SOAP.Port" && v == "7879"));
    }

    #[test]
    fn variables_d_environnement() {
        assert_eq!(env_name("World.ViewRadius"), "ARCHCORE_WORLD_VIEW_RADIUS");
        assert_eq!(env_name("Database.Host"), "ARCHCORE_DATABASE_HOST");
        assert_eq!(env_name("StartPosition.1.X"), "ARCHCORE_START_POSITION_1_X");
        assert_eq!(env_name("LoginServer.Port"), "ARCHCORE_LOGIN_SERVER_PORT");
        let s = Settings::new(parse_conf("LoginServer.Port = 11002\n").into_iter().collect(), "test")
            .with_env(|k| (k == "LoginServer.Port").then(|| "13002".to_string()));
        let mut cfg = Config::default();
        read_auth(&s, &mut cfg);
        assert_eq!(cfg.login.port, 13002, "la variable d'environnement l'emporte");
    }

    #[test]
    fn migration_depuis_le_json() {
        let json = r#"{ "login": { "port": 11102 }, "world": { "port": 11108, "viewRadius": 8000, "timeZone": "utc",
            "startPositions": { "1": { "village": "Anchorville", "x": 1, "y": 2.5, "z": 3 }, "_comment": "x" },
            "rates": { "exp": 2, "uniqueDrop": 0.5 }, "gmCommandLevels": { "kill": 3 } },
            "database": { "auth": "archcore_test_auth" } }"#;
        let cfg: Config = serde_json::from_str(json).unwrap();
        let template = "[worldserver]\n# Port\nWorldServer.Port = 11008\n#\nWorld.ViewRadius = 8000\n";
        let world = fill_template(template, &to_values(&cfg, Which::World));
        assert!(world.contains("WorldServer.Port = 11108\n") && world.contains("# Port\n"));
        assert!(world.contains("Rate.UniqueDrop = 0.5") && world.contains("GM.CommandLevel.kill = 3"));
        assert!(world.contains("World.TimeZone = \"utc\"") && world.contains("StartPosition.1.Y = 2.5"));
        // Relu, il redonne la même configuration.
        let mut back = Config::default();
        read_world(&settings(&world), &mut back);
        assert_eq!((back.world.port, back.world.rates["uniqueDrop"], back.world.time_zone), (11108, 0.5, TimeZone::Utc));
        assert_eq!(back.world.start_positions["1"].village.as_deref(), Some("Anchorville"));
        assert_eq!(back.database.auth, "archcore_test_auth");
        let auth = fill_template("[authserver]\nLoginServer.Port = 11002\n", &to_values(&cfg, Which::Auth));
        let mut back = Config::default();
        read_auth(&settings(&auth), &mut back);
        assert_eq!(back.login.port, 11102);
    }

    #[test]
    fn heure_du_jeu_locale_et_utc() {
        use chrono::Timelike;
        let local = TimeZone::Local.game_time_ms();
        let utc = TimeZone::Utc.game_time_ms();
        let offset_ms = i64::from(chrono::Local::now().offset().local_minus_utc()) * 1000;
        assert!((local - utc - offset_ms).abs() < 1000, "local {local} utc {utc} décalage {offset_ms}");
        // Comme AgpmEventNature : (ms / 3 600 000) % 24 doit valoir l'heure de la machine.
        let heure = (local / 3_600_000) % 24;
        let attendue = i64::from(chrono::Local::now().hour());
        assert!(heure == attendue || (heure + 1) % 24 == attendue, "heure du jeu {heure}, locale {attendue}");
    }
}
