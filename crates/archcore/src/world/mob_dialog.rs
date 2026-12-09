//! Répliques des monstres de l'épisode 8 (`mobdialog.txt`, gardé dans `client_table` par `archcore import`).
//!
//! ```text
//!   Table : table du serveur d'origine livrée avec les clients ; ni Archonia ni le client de Webzen ne la lisent.
//!     Webzen l'a en coréen (20 groupes), Archonia en anglais avec six groupes ajoutés (zones de départ, animaux des
//!     villes, purgatoire) : l'import garde le texte d'Archonia, réduit aux groupes de la table de Webzen.
//!     Colonnes : ID et nom du groupe, TID et nom d'un monstre, puis pour chaque moment les répliques et leur
//!     probabilité (0.1, 0.3 ou 1) : 혼잣말 (repos), 공격 (coup), PC 타켓팅 (cible), die (mort), 스폰 (apparition),
//!     추적 (poursuite), miss (coup manqué). Un groupe court sur plusieurs lignes (un monstre et une réplique de
//!     chaque moment par ligne) jusqu'à une ligne de « - ». Les colonnes 공통대사 (répliques communes) sont vides.
//!     Le tilde coréen « ∼ » (U+223C, 348 fois), absent de Windows-1252, est lu « ~ ».
//!   Le serveur d'origine ne garde de cette table que ses moments et ses probabilités ; le reste est un choix
//!   d'ArchCore :
//!     - la réplique part avec la probabilité de la table, multipliée par `Rules.MobDialogRate` (100 %) ; elle est
//!       tirée au hasard parmi celles du moment ;
//!     - repos : un monstre vivant, hors combat, vu par un joueur, tente sa chance toutes les 30 s ;
//!       cible : quand il prend un joueur pour cible ; coup : à chacun de ses coups normaux ; poursuite : à chaque
//!       trajet vers sa cible ; coup manqué : quand un joueur le manque (raté, esquive) ; mort et apparition ;
//!     - un monstre qui a parlé se tait 10 s pour les moments répétés (repos, coup, poursuite, coup manqué) ;
//!       cible, mort et apparition passent toujours ;
//!     - envoi : discussion normale (type 0) au nom du monstre (champ 1 = son CID), aux joueurs qui le voient ; le
//!       client l'écrit dans la fenêtre de discussion et en bulle au-dessus du monstre (7 s) ; nom du monstre et
//!       réplique dans la langue de chacun (`localized_text`, sorte `mob_dialog` : traductions d'ArchCore).
//!   `/mobdialog` (MJ 2) : état ; `/mobdialog <moment>` : le monstre bavard le plus proche du MJ dit une réplique de
//!     ce moment ; `/mobdialog taux <n>` : taux en pour cent jusqu'au redémarrage (0 : muets).
//! ```

use super::{chat, combat, WorldCtx, WorldState};
use crate::db::{col, Databases};
use crate::{info, warn};
use archcore_net::schema::chat_type;
use rand::Rng;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// Nom de la table dans `client_table`.
pub const TABLE: &str = "mobdialog.txt";
/// Sorte des répliques traduites dans `localized_text` (identifiant : `line_id`).
pub const KIND: &str = "mob_dialog";
/// Silence d'un monstre qui vient de parler, pour les moments répétés.
pub const QUIET: Duration = Duration::from_secs(10);
/// Intervalle entre deux tentatives d'une réplique de repos.
pub const IDLE_PERIOD: Duration = Duration::from_secs(30);
/// Fréquence du passage sur les monstres au repos.
const IDLE_SCAN: Duration = Duration::from_secs(2);
/// Taux le plus haut accepté par `/mobdialog taux`.
pub const MAX_RATE: u32 = 1000;
/// Répliques d'un moment au plus (identifiants sur deux chiffres).
const MAX_LINES: usize = 100;

/// Moment d'une réplique, dans l'ordre des colonnes de la table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Moment {
    Idle,
    Attack,
    Target,
    Die,
    Spawn,
    Chase,
    Miss,
}

impl Moment {
    pub const ALL: [Moment; 7] = [Moment::Idle, Moment::Attack, Moment::Target, Moment::Die, Moment::Spawn, Moment::Chase, Moment::Miss];

    pub fn index(self) -> usize {
        self as usize
    }

    /// Colonne des répliques ; la probabilité est dans la suivante.
    fn column(self) -> usize {
        6 + 2 * self.index()
    }

    /// Nom anglais (champ des traductions, alias de `/mobdialog`).
    pub fn key(self) -> &'static str {
        ["idle", "attack", "target", "die", "spawn", "chase", "miss"][self.index()]
    }

    /// Nom français (`/mobdialog`).
    pub fn label(self) -> &'static str {
        ["repos", "coup", "cible", "mort", "apparition", "poursuite", "raté"][self.index()]
    }

    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().to_lowercase();
        let s = if s == "rate" || s == "manque" { "raté".to_string() } else { s };
        Moment::ALL.into_iter().find(|m| m.key() == s || m.label() == s)
    }

    /// Moment répété : soumis au silence qui suit une réplique.
    fn repeated(self) -> bool {
        matches!(self, Moment::Idle | Moment::Attack | Moment::Chase | Moment::Miss)
    }
}

/// Identifiant stable d'une réplique : groupe × 1000 + moment × 100 + rang dans le moment.
pub fn line_id(group: u32, moment: Moment, rank: usize) -> u32 {
    group * 1000 + moment.index() as u32 * 100 + rank as u32
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub id: u32,
    pub text: String,
}

/// Un groupe de la table : ses monstres, et par moment ses répliques et leur probabilité.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Group {
    pub id: u32,
    pub name: String,
    pub tids: Vec<u32>,
    pub lines: [Vec<Line>; 7],
    pub chance: [f64; 7],
}

impl Group {
    pub fn lines(&self, moment: Moment) -> &[Line] {
        &self.lines[moment.index()]
    }
}

fn cells(line: &str) -> Vec<&str> {
    line.strip_suffix('\r').unwrap_or(line).split('\t').collect()
}

/// Identifiant de groupe d'une ligne (1ʳᵉ colonne numérique), sinon `None`.
fn group_of_line(c: &[&str]) -> Option<u32> {
    c.first().and_then(|v| v.trim().parse().ok())
}

/// Ligne de « - » qui ferme un groupe.
fn closes(c: &[&str]) -> bool {
    c.first().is_some_and(|v| v.trim() == "-")
}

/// Lit la table (en-tête sur la première ligne). Un groupe sans monstre est écarté.
pub fn parse(text: &str) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    let mut open = false;
    for line in text.lines().skip(1) {
        let c = cells(line);
        if closes(&c) {
            open = false;
            continue;
        }
        if let Some(id) = group_of_line(&c) {
            groups.push(Group { id, name: c.get(1).unwrap_or(&"").trim().to_string(), ..Default::default() });
            open = true;
        }
        let Some(g) = groups.last_mut().filter(|_| open) else { continue };
        if let Some(tid) = c.get(2).and_then(|t| t.trim().parse::<u32>().ok()) {
            if !g.tids.contains(&tid) {
                g.tids.push(tid);
            }
        }
        for m in Moment::ALL {
            let i = m.index();
            if let Some(t) = c.get(m.column()).map(|t| t.trim()).filter(|t| !t.is_empty()) {
                let rank = g.lines[i].len();
                if rank < MAX_LINES {
                    g.lines[i].push(Line { id: line_id(g.id, m, rank), text: t.replace('\u{223C}', "~") });
                }
            }
            if g.chance[i] == 0.0 {
                if let Some(p) = c.get(m.column() + 1).and_then(|p| p.trim().parse::<f64>().ok()) {
                    g.chance[i] = p.clamp(0.0, 1.0);
                }
            }
        }
    }
    groups.retain(|g| !g.tids.is_empty());
    groups
}

/// Identifiants des groupes d'une table (celle de Webzen, en coréen).
pub fn group_ids(text: &str) -> HashSet<u32> {
    text.lines().skip(1).filter_map(|l| group_of_line(&cells(l))).collect()
}

/// Texte de la table réduit aux groupes `keep` (en-tête gardé) ; rend aussi les groupes écartés (ID, nom).
pub fn keep_groups(text: &str, keep: &HashSet<u32>) -> (String, Vec<(u32, String)>) {
    let mut out = Vec::new();
    let mut dropped = Vec::new();
    let mut kept = true;
    for (n, line) in text.lines().enumerate() {
        let c = cells(line);
        if n > 0 {
            if let Some(id) = group_of_line(&c) {
                kept = keep.contains(&id);
                if !kept {
                    dropped.push((id, c.get(1).unwrap_or(&"").trim().to_string()));
                }
            }
        }
        if kept || n == 0 {
            out.push(line);
        }
        if closes(&c) {
            kept = true;
        }
    }
    (out.join("\n"), dropped)
}

/// Répliques chargées au démarrage.
#[derive(Default)]
pub struct MobDialogs {
    pub groups: Vec<Group>,
    by_tid: HashMap<u32, usize>,
}

impl MobDialogs {
    pub fn new(groups: Vec<Group>) -> Self {
        let mut by_tid = HashMap::new();
        for (i, g) in groups.iter().enumerate() {
            for t in &g.tids {
                by_tid.entry(*t).or_insert(i);
            }
        }
        MobDialogs { groups, by_tid }
    }

    pub async fn load(db: &Databases) -> Self {
        let text = match db.world.first("SELECT data FROM client_table WHERE name = ? AND row_idx = 0", (TABLE,)).await {
            Ok(Some(r)) => serde_json::from_str::<String>(&col::<String>(&r, "data")).unwrap_or_default(),
            Ok(None) => {
                info!("répliques des monstres : {TABLE} absent (relancer `archcore import`)");
                return Self::default();
            }
            Err(e) => {
                warn!("répliques des monstres : client_table non lue ({e:#})");
                return Self::default();
            }
        };
        let d = Self::new(parse(&text));
        info!("répliques des monstres : {} groupe(s), {} monstre(s), {} réplique(s)", d.groups.len(), d.by_tid.len(), d.line_count());
        d
    }

    pub fn of(&self, tid: u32) -> Option<&Group> {
        self.by_tid.get(&tid).map(|&i| &self.groups[i])
    }

    pub fn monster_count(&self) -> usize {
        self.by_tid.len()
    }

    pub fn line_count(&self) -> usize {
        self.groups.iter().map(|g| g.lines.iter().map(Vec::len).sum::<usize>()).sum()
    }
}

/// État des répliques : taux en cours, silences, prochaines tentatives au repos.
pub struct Talk {
    /// Pour cent des probabilités de la table (`Rules.MobDialogRate`, changé par `/mobdialog taux`).
    pub rate: u32,
    quiet_until: HashMap<u32, Instant>,
    idle_at: HashMap<u32, Instant>,
    scan_at: Option<Instant>,
}

impl Default for Talk {
    fn default() -> Self {
        Talk::new(100)
    }
}

impl Talk {
    pub fn new(rate: u32) -> Self {
        Talk { rate: rate.min(MAX_RATE), quiet_until: HashMap::new(), idle_at: HashMap::new(), scan_at: None }
    }
}

/// Probabilité d'une réplique : celle de la table, multipliée par le taux (pour cent), au plus 1.
pub fn chance(table: f64, rate: u32) -> f64 {
    (table * rate as f64 / 100.0).clamp(0.0, 1.0)
}

/// Le monstre `cid` parle peut-être (moment `moment`, probabilité de la table et taux) : vrai s'il a parlé.
pub fn say(ctx: &WorldCtx, st: &mut WorldState, cid: u32, moment: Moment, now: Instant) -> bool {
    let rate = st.mob_talk.rate;
    if rate == 0 {
        return false;
    }
    let Some(m) = st.monsters.get(cid).filter(|m| m.owner.is_none()) else { return false };
    let Some(g) = ctx.mob_dialogs.of(m.tid) else { return false };
    if g.lines(moment).is_empty() || (moment.repeated() && st.mob_talk.quiet_until.get(&cid).is_some_and(|t| now < *t)) {
        return false;
    }
    let viewers = combat::viewers(st, cid);
    if viewers.is_empty() {
        return false;
    }
    let mut rng = rand::thread_rng();
    if !rng.gen_bool(chance(g.chance[moment.index()], rate)) {
        return false;
    }
    let line = &g.lines(moment)[rng.gen_range(0..g.lines(moment).len())];
    send(ctx, st, cid, line, &viewers);
    st.mob_talk.quiet_until.insert(cid, now + QUIET);
    true
}

/// Réplique envoyée aux joueurs `viewers`, chacun dans sa langue. Rend le texte dans la langue du serveur.
fn send(ctx: &WorldCtx, st: &WorldState, cid: u32, line: &Line, viewers: &[u32]) {
    let Some(m) = st.monsters.get(cid) else { return };
    for p in viewers.iter().filter_map(|sid| st.players.get(sid)) {
        let name = ctx.locale.resolve(crate::locale::kind::MONSTER_NAME, m.tid, &p.language, &m.name);
        let text = ctx.locale.resolve(KIND, line.id, &p.language, &line.text);
        p.send_raw(chat::chat_packet(chat_type::NORMAL, Some(cid), Some(&name), None, &text));
    }
}

/// Monstres au repos vus par un joueur : une tentative de réplique de repos toutes les `IDLE_PERIOD` (la première à un
/// instant tiré dans la période, pour qu'ils ne parlent pas tous ensemble).
pub fn idle_step(ctx: &WorldCtx, st: &mut WorldState, now: Instant) {
    if st.mob_talk.scan_at.is_some_and(|t| now < t) {
        return;
    }
    st.mob_talk.scan_at = Some(now + IDLE_SCAN);
    st.mob_talk.quiet_until.retain(|_, t| now < *t);
    if st.mob_talk.rate == 0 || ctx.mob_dialogs.groups.is_empty() {
        st.mob_talk.idle_at.clear();
        return;
    }
    let mut watched: Vec<u32> = st.players.values().filter(|p| p.in_game).flat_map(|p| p.seen_monsters.iter().copied()).collect();
    watched.sort_unstable();
    watched.dedup();
    let talkers: Vec<u32> = watched
        .into_iter()
        .filter(|cid| {
            st.monsters.get(*cid).is_some_and(|m| {
                m.is_alive() && m.owner.is_none() && m.target.is_none() && ctx.mob_dialogs.of(m.tid).is_some_and(|g| !g.lines(Moment::Idle).is_empty())
            }) && !st.monsters.engaged.contains(cid)
        })
        .collect();
    let keep: HashSet<u32> = talkers.iter().copied().collect();
    st.mob_talk.idle_at.retain(|cid, _| keep.contains(cid));
    let mut rng = rand::thread_rng();
    let mut due = Vec::new();
    for cid in talkers {
        match st.mob_talk.idle_at.get(&cid) {
            Some(t) if now >= *t => due.push(cid),
            Some(_) => {}
            None => {
                let first = now + IDLE_PERIOD.mul_f64(rng.gen_range(0.0..1.0));
                st.mob_talk.idle_at.insert(cid, first);
            }
        }
    }
    for cid in due {
        st.mob_talk.idle_at.insert(cid, now + IDLE_PERIOD);
        say(ctx, st, cid, Moment::Idle, now);
    }
}

/// `/mobdialog <moment>` : le monstre vivant le plus proche du MJ `sid`, parmi ceux qu'il voit et qui ont des répliques
/// de ce moment, en dit une, sans tirage ni silence.
pub fn force(ctx: &WorldCtx, st: &mut WorldState, sid: u32, moment: Moment, now: Instant) -> Result<String, String> {
    let p = st.players.get(&sid).ok_or("personnage absent du monde")?;
    let (pos, lang) = (p.ch.pos(), p.language.clone());
    let cid = p
        .seen_monsters
        .iter()
        .filter_map(|cid| st.monsters.get(*cid))
        .filter(|m| m.is_alive() && m.owner.is_none() && ctx.mob_dialogs.of(m.tid).is_some_and(|g| !g.lines(moment).is_empty()))
        .min_by(|a, b| combat::dist2d(a.pos, pos).total_cmp(&combat::dist2d(b.pos, pos)))
        .map(|m| m.cid)
        .ok_or_else(|| format!("aucun monstre en vue n'a de réplique « {} »", moment.label()))?;
    let m = st.monsters.get(cid).ok_or("monstre disparu")?;
    let g = ctx.mob_dialogs.of(m.tid).ok_or("monstre sans répliques")?;
    let line = g.lines(moment)[rand::thread_rng().gen_range(0..g.lines(moment).len())].clone();
    let (tid, name) = (m.tid, ctx.locale.resolve(crate::locale::kind::MONSTER_NAME, m.tid, &lang, &m.name));
    let viewers = combat::viewers(st, cid);
    send(ctx, st, cid, &line, &viewers);
    st.mob_talk.quiet_until.insert(cid, now + QUIET);
    Ok(format!("{name} (TID {tid}, CID {cid:#x}, {}) : « {} »", moment.label(), ctx.locale.resolve(KIND, line.id, &lang, &line.text)))
}

/// Réponse de `/mobdialog` sans argument.
pub fn describe(ctx: &WorldCtx, st: &WorldState) -> String {
    let d = &ctx.mob_dialogs;
    if d.groups.is_empty() {
        return format!("Répliques des monstres : aucune ({TABLE} absent, relancer `archcore import`).");
    }
    let moments: Vec<String> = Moment::ALL.iter().map(|m| format!("{} {}", m.label(), d.groups.iter().map(|g| g.lines(*m).len()).sum::<usize>())).collect();
    format!(
        "Répliques des monstres : {} groupe(s), {} monstre(s), {} réplique(s) ; taux {} %.\nMoments : {}.",
        d.groups.len(),
        d.monster_count(),
        d.line_count(),
        st.mob_talk.rate,
        moments.join(", ")
    )
}

/// `/mobdialog taux <n>`.
pub fn set_rate(st: &mut WorldState, rate: i64) -> Result<String, String> {
    if !(0..=MAX_RATE as i64).contains(&rate) {
        return Err(format!("taux entre 0 et {MAX_RATE} (pour cent des probabilités de la table)"));
    }
    st.mob_talk.rate = rate as u32;
    st.mob_talk.idle_at.clear();
    Ok(format!("Taux des répliques des monstres : {rate} % (règle du serveur : {} %).", crate::config::rules().mob_dialog_rate))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "ID\ttname\tnpcid list\tnpc name list\tc%\tc\tidle\tp\tattack\tp\ttarget\tp\tdie\tp\tspawn\tp\tchase\tp\tmiss\tp";

    fn table() -> String {
        [
            HEADER,
            "1\tGoblin\t68\tGoblin Scout\t\t\tI smell blood!\t0.3\tTake that\u{223C}\t0.1\tWho is that?\t0.1\tI die!\t0.3\tHmm...\t0.3\tCoward!\t0.3\tYou missed!\t0.3",
            "\t\t69\tGoblin Ranger\t\t\tWhere to hunt?\t\tJoy!\t\tEnemies!\t\t...\t\tSo...\t\tTig!\t\tBooo!\t",
            "\t\t\t\t\t\tGoble goble\t\t\t\t\t\t\t\t\t\t\t\t\t",
            "-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-",
            "21\tHuman Starting Area\t1000\tGuard\t\t\tHello\t1\t\t\t\t\t\t\t\t\t\t\t\t",
            "-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-",
            "2\tGoblin Chief\t275\tGoblin Chief\t\t\tYippee!\t0.3\t\t\t\t\t\t1\t\t\t\t\t\t",
        ]
        .join("\r\n")
    }

    #[test]
    fn lecture() {
        let g = parse(&table());
        assert_eq!(g.iter().map(|g| g.id).collect::<Vec<_>>(), vec![1, 21, 2]);
        assert_eq!(g[0].tids, vec![68, 69]);
        assert_eq!(g[0].lines(Moment::Idle).iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), vec!["I smell blood!", "Where to hunt?", "Goble goble"]);
        assert_eq!(g[0].lines(Moment::Idle)[2].id, 1002);
        assert_eq!(g[0].lines(Moment::Miss)[1], Line { id: 1601, text: "Booo!".into() });
        assert_eq!(g[0].chance, [0.3, 0.1, 0.1, 0.3, 0.3, 0.3, 0.3]);
        // Tilde coréen → « ~ » (Windows-1252).
        assert_eq!(g[0].lines(Moment::Attack)[0].text, "Take that~");
        // Probabilité sans réplique : rien à dire.
        assert!(g[2].lines(Moment::Die).is_empty());
        assert_eq!(g[2].chance[Moment::Die.index()], 1.0);
        let d = MobDialogs::new(g);
        assert_eq!(d.of(69).map(|g| g.id), Some(1));
        assert_eq!((d.monster_count(), d.line_count()), (4, 17));
    }

    #[test]
    fn groupes_de_webzen() {
        let webzen = format!("{HEADER}\n1\t고블린\t68\n-\t-\n2\t고블린 대장\t275\n");
        let keep = group_ids(&webzen);
        assert_eq!(keep, [1, 2].into_iter().collect());
        let (text, dropped) = keep_groups(&table(), &keep);
        assert_eq!(dropped, vec![(21, "Human Starting Area".to_string())]);
        assert_eq!(parse(&text).iter().map(|g| g.id).collect::<Vec<_>>(), vec![1, 2]);
        assert!(text.starts_with("ID\t"));
    }

    #[test]
    fn moments_et_taux() {
        assert_eq!(Moment::parse("poursuite"), Some(Moment::Chase));
        assert_eq!(Moment::parse("MISS"), Some(Moment::Miss));
        assert_eq!(Moment::parse("rate"), Some(Moment::Miss));
        assert_eq!(Moment::parse("danse"), None);
        assert_eq!(chance(0.3, 100), 0.3);
        assert_eq!(chance(0.1, 1000), 1.0);
        assert_eq!(chance(1.0, 0), 0.0);
        assert!(Moment::Attack.repeated() && !Moment::Target.repeated() && !Moment::Die.repeated());
    }
}
