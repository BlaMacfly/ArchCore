//! Textes du client par langue (`archcore import … --webzen`, `archcore export-client-tables`) : descriptions et
//! options des objets, infobulles des compétences, répliques des PNJ, messages de l'interface et des niveaux. Le client
//! d'Archonia n'a traduit qu'une partie de ces textes (rien du tout en portugais) ; le client de Webzen en traduit
//! d'autres. L'export complète les dossiers de langue d'ArchRust avec les traductions de Webzen, de leurs lignes déjà
//! traduites ailleurs et d'ArchCore.
//!
//! ```text
//!   Fichiers : itemtooltipdesc.txt, itemoptiontable.txt, skilltooltip.txt, npcdialog.txt, uimessage.txt,
//!              levelupmessage.txt, sysstr.txt, uievents.txt (messages de l'EventMap d'UI_1024X768.ini) (dossiers fr, de, esp et portu de Webzen ; ini_fr, ini_de, ini_es du
//!              client, ini_pt écrit par l'export).
//!   Cellule  : (clé, colonne). Fichier tabulé : clé = première cellule de la ligne (« clé#2 », « clé#3 »… à sa
//!              deuxième, troisième apparition), colonne = rang compté à partir de 1 ; sysstr.txt : « numéro=texte »,
//!              colonne 1. Seules les colonnes de texte comptent (`text_column`) : les noms des objets, des compétences
//!              et des PNJ restent ceux du client (Webzen en renomme quelques-uns dans ses dossiers de langue).
//!   Import   : cellules d'une langue de Webzen qui diffèrent de la cellule anglaise de la racine (casse comprise), sans
//!              hangûl ni anglais resté tel quel (`webzen::looks_english`) → client_table « textes/<fichier>@<langue> », JSON
//!              { clé : { colonne : [texte anglais d'origine, traduction] } }.
//!   Mémoire  : par langue, forme d'une ligne anglaise (nombres remplacés par une marque) → forme traduite, apprise
//!              des cellules traduites par Webzen et des dossiers de langue du client (la cellule entière, puis ligne à
//!              ligne quand les deux ont autant de « \n ») ; la forme la plus fréquente l'emporte. Les lignes traduites
//!              par ArchCore (sorte « line » des fichiers de traductions, client_table
//!              « traduction/textes/lignes@<langue> ») passent avant. Une paire dont les nombres diffèrent est écartée.
//!   Export   : dans un dossier de langue, une cellule de texte encore égale à celle d'ini/ prend la traduction de
//!              Webzen de la même cellule (même texte anglais d'origine), sinon celle de la mémoire : la cellule
//!              entière, ou chacune de ses lignes (toutes ou rien), nombres de la cellule remis à leur place. Une
//!              cellule déjà traduite garde ses octets. Pas de dossier portugais dans le client : ini_pt reçoit les
//!              fichiers d'ini/ dont au moins une cellule est traduite.
//! ```

use std::collections::{BTreeMap, HashMap};

/// Fichiers de textes complétés par langue (noms du client de Webzen, casse ignorée).
pub const FILES: [&str; 8] = ["itemtooltipdesc.txt", "itemoptiontable.txt", "skilltooltip.txt", "npcdialog.txt", "uimessage.txt", "levelupmessage.txt", "sysstr.txt", EVENTS];

/// Messages de l'`[EventMap]` d'`UI_1024X768.ini` (boîtes et lignes système, `Action=4:…:…:texte`), qu'aucun dossier de
/// langue d'Archonia ni de Webzen ne traduit : fichier tabulé « EventName, Message » tiré du fichier d'interface (chiffré)
/// de chaque dossier (`events_file`), traduit comme les autres et lu par ArchRust par-dessus l'EventMap.
pub const EVENTS: &str = "uievents.txt";

/// `uievents.txt` d'un `UI_1024X768.ini` déchiffré : en-tête, puis « nom\ttexte » de chaque événement à message (le premier
/// `Action=4:` de l'événement, comme le client), octets du texte intacts (page de code du dossier).
pub fn events_file(ui_ini: &[u8]) -> Vec<u8> {
    let mut out = b"EventName\tMessage\r\n".to_vec();
    let mut seen = std::collections::HashSet::new();
    let mut event: Option<&[u8]> = None;
    for line in ui_ini.split(|c| *c == b'\n').map(|l| l.strip_suffix(b"\r").unwrap_or(l)) {
        if let Some(name) = line.strip_prefix(b"EventName=") {
            event = Some(name.trim_ascii());
        } else if let (Some(name), Some(rest)) = (event, line.strip_prefix(b"Action=4:")) {
            let mut parts = rest.splitn(3, |c| *c == b':');
            let text = parts.nth(2).map(<[u8]>::trim_ascii).unwrap_or_default();
            if !name.is_empty() && !text.is_empty() && !text.contains(&b'\t') && seen.insert(name.to_vec()) {
                out.extend_from_slice(name);
                out.push(b'\t');
                out.extend_from_slice(text);
                out.extend_from_slice(b"\r\n");
            }
        }
    }
    out
}

/// Préfixe des noms de `client_table` des textes de Webzen (« textes/itemtooltipdesc.txt@fr »).
pub const TABLE_PREFIX: &str = "textes/";

/// Textes traduits d'un fichier : clé → colonne → (texte anglais d'origine, traduction).
pub type Texts = BTreeMap<String, BTreeMap<String, (String, String)>>;

/// Nom de `client_table` des textes de Webzen d'un fichier dans une langue.
pub fn table_name(file: &str, lang: &str) -> String {
    format!("{TABLE_PREFIX}{}@{lang}", file.to_ascii_lowercase())
}

/// Nom de `client_table` des lignes du client traduites par ArchCore dans une langue (sorte « line » des fichiers de
/// traductions) : JSON { ligne anglaise : traduction }.
pub fn lines_name(lang: &str) -> String {
    super::traductions::table_name("textes/lignes", lang)
}

/// Fichier au format « numéro=texte ».
fn keyed_values(file: &str) -> bool {
    file.eq_ignore_ascii_case("sysstr.txt")
}

/// Colonne de texte d'un fichier (les noms d'objets, de compétences et de PNJ restent ceux du client) :
/// description (itemtooltipdesc.txt 2, itemoptiontable.txt 1, skilltooltip.txt 1), message (uimessage.txt et
/// sysstr.txt 1, levelupmessage.txt 3 et 5), réplique (npcdialog.txt, sauf 1 à 3 : nom, numéros et noms des PNJ).
pub fn text_column(file: &str, col: usize) -> bool {
    match file.to_ascii_lowercase().as_str() {
        "itemtooltipdesc.txt" => col == 2,
        "levelupmessage.txt" => col == 3 || col == 5,
        "npcdialog.txt" => col > 3,
        _ => col == 1,
    }
}

/// Lignes d'un fichier (sans fin de ligne) avec leur clé et leurs cellules, octets intacts.
fn rows(bytes: &[u8], kv: bool) -> Vec<(Option<String>, Vec<&[u8]>)> {
    let mut seen: HashMap<Vec<u8>, usize> = HashMap::new();
    bytes
        .split(|c| *c == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l))
        .map(|l| {
            let cells: Vec<&[u8]> = if kv {
                match l.iter().position(|c| *c == b'=') {
                    Some(i) => vec![&l[..i], &l[i + 1..]],
                    None => vec![l],
                }
            } else {
                l.split(|c| *c == b'\t').collect()
            };
            let first = cells.first().map(|c| c.trim_ascii()).unwrap_or_default();
            let key = (cells.len() > 1 && !first.is_empty()).then(|| {
                let n = seen.entry(first.to_vec()).or_default();
                *n += 1;
                let k = String::from_utf8_lossy(first).into_owned();
                if *n == 1 { k } else { format!("{k}#{n}") }
            });
            (key, cells)
        })
        .collect()
}

/// Cellules d'un fichier : (clé, colonne) → texte décodé par `dec`, rogné.
pub fn cells(bytes: &[u8], file: &str, dec: impl Fn(&[u8]) -> String) -> BTreeMap<(String, usize), String> {
    let mut out = BTreeMap::new();
    for (key, cs) in rows(bytes, keyed_values(file)) {
        let Some(key) = key else { continue };
        for (i, c) in cs.iter().enumerate().skip(1) {
            out.insert((key.clone(), i), dec(c).trim().to_string());
        }
    }
    out
}

/// Cellule du dossier anglais de Webzen (CP949).
fn root_text(b: &[u8]) -> String {
    encoding_rs::EUC_KR.decode_without_bom_handling(b).0.into_owned()
}

/// Texte qui contient `n` lettres de suite.
fn letters(s: &str, n: usize) -> bool {
    let mut run = 0;
    for c in s.chars() {
        run = if c.is_alphabetic() { run + 1 } else { 0 };
        if run >= n {
            return true;
        }
    }
    false
}

/// Texte qui contient au moins un mot (trois lettres de suite).
fn textual(s: &str) -> bool {
    letters(s, 3)
}

/// Ligne à traduire : au moins deux lettres de suite (« HP +50 » → « PV +50 »).
fn wordy(s: &str) -> bool {
    letters(s, 2)
}

/// Traductions d'un fichier dans une langue de Webzen (`code` de la table `language`) : (textes, cellules restées en
/// anglais écartées).
pub fn language_texts(root: &[u8], lang: &[u8], file: &str, code: &str) -> (Texts, usize) {
    let english = cells(root, file, root_text);
    let mut out = Texts::new();
    let mut left = 0;
    for ((key, col), t) in cells(lang, file, super::webzen::cell_text) {
        let Some(origin) = english.get(&(key.clone(), col)).filter(|_| text_column(file, col)) else { continue };
        if t.is_empty() || origin.is_empty() || t.to_lowercase() == origin.to_lowercase() || !textual(&t) || super::webzen::has_hangul(&t) {
            continue;
        }
        if super::webzen::looks_english(&t, code) {
            left += 1;
            continue;
        }
        out.entry(key).or_default().insert(col.to_string(), (origin.clone(), t));
    }
    (out, left)
}

/// Séparateur des lignes d'une cellule (« \n » écrit en toutes lettres dans les fichiers du client).
const NL: &str = "\\n";

/// Marque d'un nombre dans la forme d'une ligne.
const NUM: char = '\u{E000}';

static NUMBER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\d+(?:[.,]\d+)?").expect("motif des nombres"));

/// Forme d'une ligne (nombres remplacés par une marque) et ses nombres, dans l'ordre.
fn shape(s: &str) -> (String, Vec<&str>) {
    let nums = NUMBER.find_iter(s).map(|m| m.as_str()).collect();
    (NUMBER.replace_all(s, regex::NoExpand(&NUM.to_string())).into_owned(), nums)
}

/// Les mêmes nombres, dans le même ordre (condition d'une ligne traduite par ArchCore).
pub fn numbers_match(english: &str, translated: &str) -> bool {
    shape(english.trim()).1 == shape(translated.trim()).1
}

/// Mémoire de traduction d'une langue : forme d'une ligne anglaise → forme traduite. Les traductions d'ArchCore passent
/// avant ; sinon la forme la plus fréquente des cellules déjà traduites (Webzen, puis le client ; à égalité, la première).
#[derive(Debug, Default)]
pub struct Memory {
    fixed: HashMap<String, String>,
    votes: HashMap<String, Vec<(String, usize)>>,
}

impl Memory {
    /// Paire de lignes, retenue si les nombres sont les mêmes et dans le même ordre. `same` : une ligne restée telle
    /// quelle compte aussi (nom d'objet ou de recette dans une description traduite).
    fn pair(&mut self, english: &str, translated: &str, same: bool) {
        let (e, t) = (english.trim(), translated.trim());
        if !wordy(e) || t.is_empty() || super::webzen::has_hangul(t) {
            return;
        }
        let ((se, ne), (st, nt)) = (shape(e), shape(t));
        if ne != nt {
            return;
        }
        let st = if st.to_lowercase() == se.to_lowercase() { se.clone() } else { st };
        if st == se && !same {
            return;
        }
        let v = self.votes.entry(se).or_default();
        match v.iter_mut().find(|(x, _)| *x == st) {
            Some((_, n)) => *n += 1,
            None => v.push((st, 1)),
        }
    }

    /// Cellule anglaise et sa traduction : la cellule entière, puis ligne à ligne si elles en ont autant.
    pub fn learn(&mut self, english: &str, translated: &str) {
        if english.trim() == translated.trim() {
            return;
        }
        self.pair(english, translated, false);
        let (a, b): (Vec<&str>, Vec<&str>) = (english.split(NL).collect(), translated.split(NL).collect());
        if a.len() > 1 && a.len() == b.len() {
            for (x, y) in a.iter().zip(&b) {
                self.pair(x, y, true);
            }
        }
    }

    /// Ligne (ou cellule) traduite par ArchCore : faux, et rien de retenu, si les nombres diffèrent.
    pub fn fix(&mut self, english: &str, translated: &str) -> bool {
        let ((se, ne), (st, nt)) = (shape(english.trim()), shape(translated.trim()));
        if ne != nt || st.is_empty() || !wordy(&se) {
            return false;
        }
        self.fixed.insert(se, st);
        true
    }

    fn best(&self, se: &str) -> Option<&str> {
        if let Some(t) = self.fixed.get(se) {
            return Some(t);
        }
        let mut best: Option<&(String, usize)> = None;
        for x in self.votes.get(se)? {
            if best.is_none_or(|b| x.1 > b.1) {
                best = Some(x);
            }
        }
        best.map(|(t, _)| t.as_str())
    }

    /// Ligne traduite, nombres de la ligne anglaise remis à leur place.
    fn fill(&self, english: &str) -> Option<String> {
        let (se, nums) = shape(english);
        let mut nums = nums.into_iter();
        let mut out = String::new();
        for c in self.best(&se)?.chars() {
            match c {
                NUM => out.push_str(nums.next().unwrap_or_default()),
                c => out.push(c),
            }
        }
        Some(out)
    }

    /// Texte anglais d'une cellule traduit : la cellule entière, sinon chacune de ses lignes qui contient un mot (toutes,
    /// ou rien). Le résultat peut être le texte anglais lui-même (noms restés tels quels).
    pub fn translate(&self, english: &str) -> Option<String> {
        let e = english.trim();
        if let Some(t) = self.fill(e) {
            return Some(t);
        }
        let lines: Vec<&str> = e.split(NL).collect();
        if lines.len() < 2 {
            return None;
        }
        let mut parts = Vec::with_capacity(lines.len());
        for l in lines {
            let t = l.trim();
            if !wordy(t) {
                parts.push(l.to_string());
                continue;
            }
            let (start, end) = (&l[..l.len() - l.trim_start().len()], &l[l.trim_end().len()..]);
            parts.push(format!("{start}{}{end}", self.fill(t)?));
        }
        Some(parts.join(NL))
    }
}

/// Fichier `base` (cellules lues par `dec`) dont chaque cellule de texte encore en anglais prend la traduction de Webzen
/// de la même cellule (même texte anglais d'origine), sinon celle de la mémoire, encodée en `enc`. Une cellule est en
/// anglais si elle vaut celle d'`english` (le même fichier d'ini/, cellules de `cells`). Le reste du fichier garde ses
/// octets, l'en-tête d'un fichier tabulé (sa première ligne) aussi. Rend (octets, cellules remplacées, cellules de texte
/// restées en anglais faute de traduction).
pub fn apply(
    base: &[u8],
    file: &str,
    dec: impl Fn(&[u8]) -> String,
    enc: &'static encoding_rs::Encoding,
    webzen: &Texts,
    memory: &Memory,
    english: &BTreeMap<(String, usize), String>,
) -> (Vec<u8>, usize, usize) {
    let kv = keyed_values(file);
    let mut out = Vec::with_capacity(base.len() + base.len() / 4);
    let (mut n, mut left) = (0, 0);
    let raw: Vec<&[u8]> = base.split(|c| *c == b'\n').collect();
    let mut header = !kv;
    for (i, ((key, cs), line)) in rows(base, kv).into_iter().zip(raw.iter()).enumerate() {
        if i > 0 {
            out.push(b'\n');
        }
        let cr = line.ends_with(b"\r");
        // La première ligne d'un fichier tabulé est son en-tête : jamais traduite.
        let Some(key) = key.filter(|_| !std::mem::replace(&mut header, false)) else {
            out.extend_from_slice(line);
            continue;
        };
        for (j, c) in cs.iter().enumerate() {
            if j > 0 {
                out.push(if kv { b'=' } else { b'\t' });
            }
            let current = dec(c);
            let cur = current.trim();
            let candidate = j > 0 && text_column(file, j) && wordy(cur);
            let by_cell = || webzen.get(&key)?.get(&j.to_string()).filter(|(o, _)| o == cur).map(|(_, t)| t.clone());
            let by_memory = || english.get(&(key.clone(), j)).filter(|e| *e == cur).and_then(|_| memory.translate(cur));
            match candidate.then(|| by_cell().or_else(by_memory)) {
                Some(Some(t)) if t != cur => {
                    out.extend(super::export::encode(&t, enc));
                    n += 1;
                }
                Some(None) if english.get(&(key.clone(), j)).is_some_and(|e| e == cur) => {
                    left += 1;
                    out.extend_from_slice(c);
                }
                _ => out.extend_from_slice(c),
            }
        }
        if cr {
            out.push(b'\r');
        }
    }
    (out, n, left)
}

/// Textes rangés dans `client_table` (JSON d'une chaîne, `export::Data::texts`) : vides s'ils manquent.
pub fn stored<T: serde::de::DeserializeOwned + Default>(texts: &HashMap<String, String>, name: &str) -> T {
    texts.get(name).and_then(|t| serde_json::from_str(t).ok()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cp949(s: &str) -> Vec<u8> {
        encoding_rs::EUC_KR.encode(s).0.into_owned()
    }

    fn w1252(s: &str) -> Vec<u8> {
        encoding_rs::WINDOWS_1252.encode(s).0.into_owned()
    }

    #[test]
    fn textes_d_une_langue_de_webzen() {
        let root = cp949("TID\t이름\t설명\r\n198\tPassport\tReturns you to the last town you visited.\r\n200\tStone\t돌\r\n201\tRing\tSame text\r\n202\tCape\tKeeps you warm in the snow and the rain.\r\n203\tAmblord Beak\tUsed in cooking\r\n204\tRobe\tMoonElf\r\n");
        let lang = w1252("TID\t이름\t설명\r\n198\tPassport\tSe rend à la dernière ville visitée.\r\n200\tStone\t돌\r\n201\tRing\tSame text\r\n202\tCape\tIt keeps you warm and you will like it.\r\n203\tArmbroad Beak\tSert en cuisine\r\n204\tRobe\tMoonelf\r\n");
        let (t, left) = language_texts(&root, &lang, "itemtooltipdesc.txt", "fr");
        assert_eq!(t["198"]["2"], ("Returns you to the last town you visited.".to_string(), "Se rend à la dernière ville visitée.".to_string()));
        assert!(!t.contains_key("200") && !t.contains_key("201"), "coréen et texte identique écartés");
        assert!(!t["203"].contains_key("1") && t["203"].contains_key("2"), "nom renommé par Webzen non repris, description reprise");
        assert!(!t.contains_key("204"), "casse seule changée");
        assert_eq!((t.len(), left), (2, 1), "texte resté en anglais compté");
        assert!(text_column("npcdialog.txt", 5) && !text_column("npcdialog.txt", 3) && text_column("LevelUpMessage.txt", 5) && !text_column("levelupmessage.txt", 4));
    }

    #[test]
    fn cles_repetees_et_fichier_numero_texte() {
        let tab = b"Name\tDescription\nSlash\tA\nSlash\tB\n";
        let c = cells(tab, "skilltooltip.txt", |b| String::from_utf8_lossy(b).into_owned());
        assert_eq!((c[&("Slash".into(), 1)].as_str(), c[&("Slash#2".into(), 1)].as_str()), ("A", "B"));
        let kv = cells(b"0=Option\r\n1=Material\r\n1=Again=x\r\n", "sysstr.txt", |b| String::from_utf8_lossy(b).into_owned());
        assert_eq!((kv[&("1".into(), 1)].as_str(), kv[&("1#2".into(), 1)].as_str()), ("Material", "Again=x"));
    }

    #[test]
    fn memoire_par_ligne() {
        let mut m = Memory::default();
        m.learn("Attack Speed +5%", "Vitesse d'attaque +5 %");
        m.learn("Attack Speed +7%", "Vitesse d'attaque +7 %");
        m.learn("Attack Speed +3%", "Vit. d'attaque +3 %");
        m.learn(r"Cooking material:\n\nMolten Stew\nHP +50", r"Ingrédient de cuisine :\n\nMolten Stew\nPV +50");
        m.learn("Level 3 stone", "Pierre de niveau 4");
        m.learn("MoonElf", "Moonelf");
        assert_eq!(m.translate("Attack Speed +12%").as_deref(), Some("Vitesse d'attaque +12 %"), "forme la plus fréquente, nombre remis");
        assert_eq!(m.translate(r"HP +80\nMolten Stew\n\nCooking material:").as_deref(), Some(r"PV +80\nMolten Stew\n\nIngrédient de cuisine :"), "ligne à ligne, nom gardé");
        assert_eq!(m.translate(r"HP +80\nUnknown line"), None, "toutes les lignes ou rien");
        assert_eq!((m.translate("Level 5 stone"), m.translate("MoonElf")), (None, None), "nombres différents, casse seule");
        assert!(m.fix("Attack Speed +1%", "Vitesse d'attaque : +1 %") && !m.fix("HP +1", "PV +2"));
        assert_eq!(m.translate("Attack Speed +9%").as_deref(), Some("Vitesse d'attaque : +9 %"), "ArchCore avant les votes");
        assert!(numbers_match("Lv 3, +1.5%", "Niv. 3, +1.5 %") && !numbers_match("1.5", "1,5"));
    }

    #[test]
    fn messages_de_l_eventmap() {
        let ini = b"[UI]\r\nEventName=A\r\nAction=4:0:1:Hello: world\r\nAction=4:3:0:Second\r\nEventName=B\r\nAction=1:x\r\nEventName=C\r\nAction=4:3:0:\xc9t\xe9\r\n";
        assert_eq!(events_file(ini), b"EventName\tMessage\r\nA\tHello: world\r\nC\t\xc9t\xe9\r\n".to_vec(), "premier message, deux-points du texte gardés, octets intacts");
        let c = cells(&events_file(ini), EVENTS, |b| String::from_utf8_lossy(b).into_owned());
        assert_eq!(c.get(&("A".to_string(), 1)).map(String::as_str), Some("Hello: world"));
        assert!(text_column(EVENTS, 1));
    }

    #[test]
    fn export_d_un_fichier_de_langue() {
        let webzen: Texts = [("84".to_string(), [("2".to_string(), ("Used for potions".to_string(), "Sert aux potions".to_string()))].into())].into();
        let mut memory = Memory::default();
        memory.learn("Shield of the north", "Bouclier du nord é");
        memory.learn("Old text", "Ancien");
        let english = cells(b"TID\tName\tDescription\r\n84\tBell\tUsed for potions\r\n85\tBox\tEnglish\r\n90\tShard\tNew text\r\n92\tOther\tShield of the north\r\n95\tShield of the north\tOld text\r\n", "itemtooltipdesc.txt", |b| String::from_utf8_lossy(b).into_owned());
        // 84 : même cellule chez Webzen ; 85 : déjà traduite ; 90 : sans traduction ; 92 : mémoire, accent en
        // Windows-1252 ; 95 : nom (colonne 1) non touché, description différente de celle d'ini/ (déjà traduite).
        let base = b"TID\tName\tDescription\r\n84\tBell\tUsed for potions\r\n85\tBox\tDeja traduit\r\n90\tShard\tNew text\r\n92\tOther\tShield of the north\r\n95\tShield of the north\tOld text 2\r\n";
        let (out, n, left) = apply(base, "itemtooltipdesc.txt", super::super::webzen::cell_text, encoding_rs::WINDOWS_1252, &webzen, &memory, &english);
        let expected = [&b"TID\tName\tDescription\r\n84\tBell\tSert aux potions\r\n85\tBox\tDeja traduit\r\n90\tShard\tNew text\r\n92\tOther\tBouclier du nord "[..], &[0xe9], b"\r\n95\tShield of the north\tOld text 2\r\n"].concat();
        assert_eq!((String::from_utf8_lossy(&out), n, left), (String::from_utf8_lossy(&expected), 2, 1));
        assert_eq!(out, expected, "octets gardés");
        let mut m = Memory::default();
        m.learn("Price", "Prix");
        let en = cells(b"0=\xbf\xc9\r\n3=Price\r\n", "sysstr.txt", |b| String::from_utf8_lossy(b).into_owned());
        let (kv, n, _) = apply(b"0=\xbf\xc9\r\n3=Price\r\n", "sysstr.txt", super::super::webzen::cell_text, encoding_rs::WINDOWS_1252, &Texts::new(), &m, &en);
        assert_eq!((kv, n), (b"0=\xbf\xc9\r\n3=Prix\r\n".to_vec(), 1));
        assert_eq!((table_name("ItemTooltipDesc.txt", "pt-BR"), lines_name("fr")), ("textes/itemtooltipdesc.txt@pt-BR".to_string(), "traduction/textes/lignes@fr".to_string()));
    }
}
