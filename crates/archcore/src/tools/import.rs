//! `archcore import [dossier] [--server dossier] [--webzen dossier [--traductions dossier]]` : importe dans `archcore_world` les tables de valeurs de l'épisode 8
//! (tables du serveur d'origine, `--server`, par défaut `data/server-ini` : elles sont exigées) et les noms, visuels et
//! tables purement clientes du client déchiffré (`data/client-ini`), selon les règles de `ep8.rs` : une ligne de
//! valeurs n'existe que si elle existe dans les tables EP8, avec leurs valeurs. Les fichiers sont en CP949 (coréen) ;
//! ils sont convertis en UTF-8. Des tables EP8 viennent aussi les apparitions de monstres (`spawndatatable.txt`,
//! `spawninstancetable.txt`), la carte (`world/node_data`), le butin (`itemdroptable.txt`, `groupdroprate.txt`,
//! `droprankrate.txt`) et l'IA des monstres (`aidatatable.txt` : compétences qu'ils lancent). L'import finit par un
//! résumé : lignes gardées et écartées, table par table.
//!
//! `--webzen` : dossier `ini` du client officiel de Webzen (voir `webzen.rs`) ; quêtes, courbe d'expérience (1 à 121),
//! titres et maîtrises supérieures et héroïques en viennent à la place des tables du client d'Archonia, sans les lignes
//! qui citent un TID hors EP8. Ce qui est écarté, et pourquoi, est écrit dans `data/import-webzen.log`.
//!
//! `--traductions <dossier>` (avec `--webzen`) : traductions d'ArchCore des textes de Webzen qu'une langue n'a pas
//! (voir `traductions.rs`), rangées à côté de ceux de Webzen sans jamais les remplacer.

use crate::db::Databases;
use mysql_async::prelude::Queryable;
use mysql_async::Value;
use serde_json::{json, Map};
use std::collections::HashMap;
use std::path::PathBuf;

/// `Number(String(v).trim())` de JavaScript : vide → 0, hexadécimal accepté, sinon `d`.
pub fn js_number(v: &str, d: f64) -> f64 {
    let t = v.trim();
    if t.is_empty() {
        return 0.0;
    }
    let parsed = if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        i64::from_str_radix(h, 16).ok().map(|n| n as f64)
    } else if t.chars().all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E')) {
        t.parse::<f64>().ok()
    } else {
        None
    };
    parsed.filter(|n| n.is_finite()).unwrap_or(d)
}

fn num(v: Option<&str>) -> f64 {
    js_number(v.unwrap_or(""), 0.0)
}

pub fn is_uint(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

/// Section d'un .ini ArchLord : identifiant, clés dans l'ordre, valeurs (répétées si la clé revient).
pub struct Section {
    pub id: String,
    pub order: Vec<(String, String)>,
}

impl Section {
    pub fn all(&self, key: &str) -> Vec<&str> {
        self.order.iter().filter(|(k, _)| k == key).map(|(_, v)| v.as_str()).collect()
    }
    pub fn first(&self, key: &str) -> Option<&str> {
        self.order.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
    /// Clés → valeur, ou liste de valeurs si la clé est répétée (comme l'import d'origine).
    pub fn keys_json(&self) -> serde_json::Value {
        let mut m: Map<String, serde_json::Value> = Map::new();
        for (k, v) in &self.order {
            match m.get_mut(k) {
                None => {
                    m.insert(k.clone(), json!(v));
                }
                Some(serde_json::Value::Array(a)) => a.push(json!(v)),
                Some(prev) => *prev = json!([prev.clone(), v]),
            }
        }
        serde_json::Value::Object(js_key_order(m))
    }
}

/// Ordre des propriétés d'un objet JavaScript : clés numériques (index de tableau) d'abord, en ordre
/// croissant, puis les autres dans l'ordre d'insertion — pour un JSON identique à l'import d'origine.
fn js_key_order(m: Map<String, serde_json::Value>) -> Map<String, serde_json::Value> {
    let is_index = |k: &str| k == "0" || (!k.starts_with('0') && k.parse::<u32>().is_ok_and(|n| n < u32::MAX));
    let (mut idx, other): (Vec<_>, Vec<_>) = m.into_iter().partition(|(k, _)| is_index(k));
    idx.sort_by_key(|(k, _)| k.parse::<u32>().unwrap());
    idx.into_iter().chain(other).collect()
}

pub fn parse_ini(text: &str) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();
    for raw in super::lines(text) {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("//") || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') && line.len() > 2 {
            sections.push(Section { id: line[1..line.len() - 1].to_string(), order: Vec::new() });
            continue;
        }
        let (Some(cur), Some(eq)) = (sections.last_mut(), line.find('=')) else { continue };
        cur.order.push((line[..eq].trim().to_string(), line[eq + 1..].trim().to_string()));
    }
    sections
}

/// Nom → TID des compétences (SKILLTEMPLATE.ini, clé 1 = nom).
pub fn skill_tids(template_ini: &str) -> HashMap<String, u32> {
    parse_ini(template_ini)
        .iter()
        .filter(|s| is_uint(&s.id))
        .filter_map(|s| Some((s.first("1")?.trim().to_string(), s.id.parse::<u32>().ok()?)))
        .collect()
}

/// Colonnes non vides d'une ligne, en objet JSON (en-tête → texte).
fn row_object(header: &[String], row: &[String], skip: usize) -> Map<String, serde_json::Value> {
    let mut o = Map::new();
    for (i, h) in header.iter().enumerate().skip(skip) {
        if let Some(c) = row.get(i).map(|c| c.trim()).filter(|c| !c.is_empty()) {
            o.insert(h.clone(), json!(c));
        }
    }
    o
}

/// Les colonnes qui suivent les marqueurs FACTOR_POINT, FACTOR_PERCENT et FACTOR_MAGNIFY de SKILL_CONST.txt
/// répètent les mêmes noms (str, movement…) : on les préfixe de « point. », « percent. » et « magnify. ».
pub fn group_columns(header: &[String]) -> Vec<String> {
    let mut prefix = String::new();
    header
        .iter()
        .map(|h| match h.strip_prefix("FACTOR_") {
            Some(group) => {
                prefix = format!("{}.", group.to_lowercase());
                h.clone()
            }
            None => format!("{prefix}{h}"),
        })
        .collect()
}

/// SKILL_SPEC.txt : une ligne par compétence, nommée en colonne 0. Rend (tid, nom, colonnes) et le nombre de
/// noms sans modèle.
pub fn parse_skill_specs(text: &str, tids: &HashMap<String, u32>) -> (Vec<(u32, String, serde_json::Value)>, usize) {
    let (header, rows) = parse_tsv(text);
    let (mut out, mut missing) = (Vec::new(), 0);
    for r in &rows {
        let name = r.first().map(|n| n.trim()).unwrap_or("");
        if name.is_empty() {
            continue;
        }
        match tids.get(name) {
            Some(&tid) => out.push((tid, name.to_string(), serde_json::Value::Object(row_object(&header, r, 1)))),
            None => missing += 1,
        }
    }
    (out, missing)
}

/// SKILL_CONST.txt : le nom figure sur la première ligne d'une compétence, les niveaux suivants le laissent
/// vide. Rend (tid, niveau, colonnes) et le nombre de noms sans modèle. Skill_Const2.txt a la même forme, ses
/// colonnes finissant par « 2 » (`skill_level2`, `ignore_physical_defence_percent2`…).
pub fn parse_skill_levels(text: &str, tids: &HashMap<String, u32>) -> (Vec<(u32, u32, serde_json::Value)>, usize) {
    let (header, rows) = parse_tsv(text);
    let header = group_columns(&header);
    let level_col = header.iter().position(|h| h == "skill_level" || h == "skill_level2").unwrap_or(1);
    let (mut out, mut missing, mut current) = (Vec::new(), 0, None);
    for r in &rows {
        let name = r.first().map(|n| n.trim()).unwrap_or("");
        if !name.is_empty() {
            current = tids.get(name).copied();
            if current.is_none() {
                missing += 1;
            }
        }
        let (Some(tid), Some(level)) = (current, r.get(level_col).and_then(|l| l.trim().parse::<u32>().ok())) else { continue };
        let mut o = row_object(&header, r, 1);
        o.remove("skill_level");
        o.remove("skill_level2");
        out.push((tid, level, serde_json::Value::Object(o)));
    }
    (out, missing)
}

/// Ajoute aux niveaux de SKILL_CONST.txt les colonnes de Skill_Const2.txt du même niveau ; rend le nombre de
/// niveaux complétés.
pub fn merge_skill_levels(levels: &mut [(u32, u32, serde_json::Value)], more: Vec<(u32, u32, serde_json::Value)>) -> usize {
    let mut extra: HashMap<(u32, u32), serde_json::Map<String, serde_json::Value>> = HashMap::new();
    for (tid, level, v) in more {
        if let serde_json::Value::Object(o) = v {
            extra.entry((tid, level)).or_default().extend(o);
        }
    }
    let mut n = 0;
    for (tid, level, v) in levels.iter_mut() {
        if let (Some(o), serde_json::Value::Object(target)) = (extra.remove(&(*tid, *level)), v) {
            if !o.is_empty() {
                target.extend(o);
                n += 1;
            }
        }
    }
    n
}

/// questtemplate.ini (tabulé, une quête par ligne) : (tid, nom, colonnes). Une quête répétée garde sa
/// dernière ligne.
pub fn parse_quests(text: &str) -> Vec<(u32, String, serde_json::Value)> {
    let (header, rows) = parse_tsv(text);
    let mut by_tid: std::collections::BTreeMap<u32, (String, serde_json::Value)> = Default::default();
    for r in &rows {
        let Some(tid) = r.first().and_then(|t| t.trim().parse::<u32>().ok()) else { continue };
        let o = row_object(&header, r, 1);
        let name = o.get("QuestName").and_then(|n| n.as_str()).unwrap_or("").to_string();
        by_tid.insert(tid, (name, serde_json::Value::Object(o)));
    }
    by_tid.into_iter().map(|(tid, (name, data))| (tid, name, data)).collect()
}

/// questgroup.ini (tabulé, sans en-tête) : groupe, nom, quêtes proposées et terminées (« 4611:4612: »).
pub fn parse_quest_groups(text: &str) -> Vec<(u32, String, Vec<u32>, Vec<u32>)> {
    let list = |s: Option<&str>| s.unwrap_or("").split(':').filter_map(|t| t.trim().parse::<u32>().ok()).collect::<Vec<u32>>();
    super::lines(text)
        .filter_map(|l| {
            let c: Vec<&str> = l.split('\t').collect();
            let id = c.first()?.trim().parse::<u32>().ok()?;
            Some((id, c.get(1).unwrap_or(&"").trim().to_string(), list(c.get(2).copied()), list(c.get(3).copied())))
        })
        .collect()
}

/// .txt tabulé avec en-tête : (en-tête, lignes).
pub fn parse_tsv(text: &str) -> (Vec<String>, Vec<Vec<String>>) {
    let mut it = super::lines(text).filter(|l| !l.trim().is_empty());
    let header: Vec<String> = it.next().unwrap_or("").split('\t').map(|h| h.trim().to_string()).collect();
    let rows = it.map(|l| l.split('\t').map(str::to_string).collect()).collect();
    (header, rows)
}

struct Source(PathBuf);

impl Source {
    fn read(&self, name: &str) -> anyhow::Result<String> {
        let bytes = std::fs::read(self.0.join(name)).map_err(|e| anyhow::anyhow!("{name} : {e}"))?;
        Ok(encoding_rs::EUC_KR.decode(&bytes).0.into_owned())
    }
    /// Comme `read`, mais un fichier déjà en UTF-8 (SiegeWar.txt d'Archonia) est gardé tel quel.
    fn read_utf8_or_korean(&self, name: &str) -> anyhow::Result<String> {
        let bytes = std::fs::read(self.0.join(name)).map_err(|e| anyhow::anyhow!("{name} : {e}"))?;
        Ok(match String::from_utf8(bytes) {
            Ok(text) => text.trim_start_matches('\u{feff}').to_string(),
            Err(e) => encoding_rs::EUC_KR.decode(e.as_bytes()).0.into_owned(),
        })
    }
    fn exists(&self, name: &str) -> bool {
        self.0.join(name).exists()
    }
}

fn v<T: Into<Value>>(x: T) -> Value {
    x.into()
}

/// Remplace le contenu d'une table en une transaction : interrompu, l'import laisse la table telle qu'elle
/// était.
/// Range un fichier entier dans `client_table` (ligne 0), à la place de l'ancien.
async fn store_text(db: &Databases, name: &str, text: &str) -> anyhow::Result<()> {
    db.world.exec("DELETE FROM client_table WHERE name = ?", (name,)).await?;
    db.world.exec("INSERT INTO client_table (name,row_idx,data) VALUES (?,0,?)", (name, serde_json::Value::String(text.to_string()).to_string())).await?;
    println!("✓ client_table : {name}");
    Ok(())
}

async fn replace(db: &Databases, table: &str, sql: &str, rows: Vec<Vec<Value>>) -> anyhow::Result<usize> {
    let n = rows.len();
    let mut tx = db.world.begin().await?;
    tx.query_drop(format!("DELETE FROM {table}")).await?;
    for chunk in rows.chunks(500) {
        tx.exec_batch(sql, chunk.to_vec()).await?;
    }
    tx.commit().await?;
    Ok(n)
}

pub async fn run(args: &[String]) -> anyhow::Result<()> {
    let cfg = crate::config::load()?;
    let mut positional = Vec::new();
    let mut server_dir = None;
    let mut webzen_dir = None;
    let mut traductions_dir: Option<PathBuf> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--server" {
            server_dir = Some(PathBuf::from(it.next().ok_or_else(|| anyhow::anyhow!("--server : dossier attendu"))?));
        } else if a == "--webzen" {
            webzen_dir = Some(PathBuf::from(it.next().ok_or_else(|| anyhow::anyhow!("--webzen : dossier ini du client de Webzen attendu"))?));
        } else if a == "--traductions" {
            traductions_dir = Some(PathBuf::from(it.next().ok_or_else(|| anyhow::anyhow!("--traductions : dossier des traductions d'ArchCore attendu"))?));
        } else {
            positional.push(a);
        }
    }
    let dir = positional.first().map(PathBuf::from).unwrap_or_else(|| cfg.root.join("data").join("client-ini"));
    // Les valeurs de jeu viennent des tables du serveur d'origine (épisode 8) : sans elles, pas d'import.
    let d = server_dir.or_else(|| Some(cfg.root.join("data").join("server-ini")).filter(|d| d.exists())).ok_or_else(|| {
        anyhow::anyhow!("tables du serveur d'origine introuvables (data/server-ini, ou --server dossier) : elles donnent les valeurs de l'épisode 8")
    })?;
    let src = Source(dir.clone());
    let server = Source(d.clone());
    let webzen = webzen_dir.map(super::webzen::Webzen::new).transpose()?;
    // Traductions d'ArchCore : elles complètent les textes de Webzen, d'où l'exigence de --webzen.
    anyhow::ensure!(traductions_dir.is_none() || webzen.is_some(), "--traductions complète les textes de Webzen : --webzen <dossier ini> est exigé");
    let traductions = match &traductions_dir {
        Some(d) => {
            let (t, errors) = super::traductions::load_dir(d)?;
            for e in &errors {
                println!("  ! {e}");
            }
            println!("· traductions d'ArchCore : {}", t.iter().map(|(l, r)| format!("{l} {}", r.len())).collect::<Vec<_>>().join(", "));
            Some(t)
        }
        None => None,
    };
    let sets = super::ep8::Ep8Sets::from_texts(&server.read("itemdatatable.txt")?, &server.read("characterdatatable.txt")?, &server.read("skilltemplate.ini")?, &server.read("itemoptiontable.txt")?);
    println!(
        "· tables EP8 : {} objet(s), {} modèle(s), {} compétence(s), {} option(s)",
        sets.items.len(),
        sets.models.len(),
        sets.skills.len(),
        sets.options.len()
    );
    let db = Databases::new(&cfg.database);
    use super::content::{begin_run, finish_run, fingerprint};
    let mut bilan = super::ep8::Bilan::default();
    // Chaque source lue est notée dans import_run (empreinte, version) ; finished_at reste vide si l'import
    // s'arrête en route. Le relief passe d'abord : la fusion des PNJ vérifie qu'un PNJ déplacé reste sur le terrain.
    let game = cfg.root.join(&cfg.client.data_dir);
    let (n, sum) = fingerprint(&game.join("world"), |f| f.starts_with('b') && f.ends_with("x.ma2"));
    let run = begin_run(&db, "relief", &game.join("world"), n, &sum).await?;
    import_terrain(&db, &game).await?;
    finish_run(&db, run).await?;
    let (n, sum) = fingerprint(&dir, |_| true);
    let run = begin_run(&db, "client", &dir, n, &sum).await?;
    let (n, sum) = fingerprint(&d, |_| true);
    let server_run = begin_run(&db, "serveur", &d, n, &sum).await?;
    let webzen_run = match &webzen {
        Some(w) => {
            let (n, sum) = fingerprint(&w.dir, |_| true);
            Some(begin_run(&db, "webzen", &w.dir, n, &sum).await?)
        }
        None => None,
    };
    let traductions_run = match &traductions_dir {
        Some(d) => {
            let (n, sum) = fingerprint(d, |f| f.to_ascii_lowercase().ends_with(".tsv"));
            Some(begin_run(&db, "traductions", d, n, &sum).await?)
        }
        None => None,
    };
    import_all(&db, &src, &server, webzen.as_ref(), traductions.as_ref(), &sets, &mut bilan).await?;
    if let Some(run) = webzen_run {
        finish_run(&db, run).await?;
    }
    if let Some(run) = traductions_run {
        finish_run(&db, run).await?;
    }
    import_region_glossary(&db, &src, &game).await?;
    finish_run(&db, run).await?;
    import_spawns(&db, &src, &server, &mut bilan).await?;
    import_map(&db, &d).await?;
    import_loot(&db, &server).await?;
    import_monster_ai(&db, &server).await?;
    // Nombre d'options et de sockets des objets créés.
    for name in ["optionnumdroprate.txt", "socketnumdroprate.txt"] {
        if server.exists(name) {
            store_text(&db, name, &server.read(name)?).await?;
        }
    }
    finish_run(&db, server_run).await?;
    // Couche de contenu d'ArchCore (content/*.sql), par-dessus les tables tout juste régénérées.
    super::content::apply(&db, &cfg.root).await?;
    bilan.print();
    if webzen.is_some() {
        let path = cfg.root.join("data").join("import-webzen.log");
        let text = format!("# archcore import --webzen : lignes de Webzen écartées, et pourquoi ({})\r\n{}\r\n", chrono::Utc::now().format("%Y-%m-%dT%H:%MZ"), bilan.details.join("\r\n"));
        match std::fs::write(&path, text) {
            Ok(()) => println!("\n{} ligne(s) écartée(s) détaillée(s) dans {}", bilan.details.len(), path.display()),
            Err(e) => println!("\n{} : {e}", path.display()),
        }
    }
    db.close().await;
    Ok(())
}

/// Secteurs du relief du client (`map_height`) : un PNJ que la table EP8 déplace hors de ces secteurs garde sa position.
/// Sans relief importé, toute position est admise.
async fn terrain_sectors(db: &Databases) -> std::collections::HashSet<(i64, i64)> {
    db.world
        .rows("SELECT sector_x, sector_z FROM map_height", ())
        .await
        .map(|rows| rows.iter().map(|r| (crate::db::col::<i64>(r, "sector_x"), crate::db::col::<i64>(r, "sector_z"))).collect())
        .unwrap_or_default()
}

/// Ligne d'apparition prête à insérer : spawndatatable.txt (quoi) jointe à spawninstancetable.txt (où).
#[derive(Debug, Clone, PartialEq)]
pub struct SpawnRow {
    pub id: u32,
    /// Clé stable : « point#rang », rang de la ligne parmi celles du même point, dans l'ordre des tables.
    pub key: String,
    pub group: String,
    pub name: String,
    pub tid: u32,
    pub level: i64,
    pub count: i64,
    pub max_count: i64,
    pub respawn_sec: i64,
    pub rate: i64,
    pub ai_tid: i64,
    pub siege_war: i64,
    pub is_boss: i64,
    pub pos: [f64; 3],
    pub degree: [f64; 2],
    pub radius: f64,
}

/// Joint les deux tables par nom de point. Un nom peut avoir plusieurs positions : la ligne est alors
/// reprise à chacune. Rend les lignes et le nombre de lignes sans aucune position.
pub fn join_spawns(data: &str, instances: &str) -> (Vec<SpawnRow>, usize) {
    let (ih, irows) = parse_tsv(instances);
    let icol = |n: &str| ih.iter().position(|h| h == n);
    let (i_name, i_pos, i_rot, i_rad) = (icol("Name"), icol("Position"), icol("Rotation"), icol("Radius"));
    let cell = |r: &[String], c: Option<usize>| c.and_then(|i| r.get(i)).map(|x| x.trim().to_string()).unwrap_or_default();
    let floats = |t: &str| t.split(',').map(|x| js_number(x, 0.0)).collect::<Vec<f64>>();
    let mut places: std::collections::HashMap<String, Vec<([f64; 3], [f64; 2], f64)>> = std::collections::HashMap::new();
    for r in &irows {
        let name = cell(r, i_name);
        if name.is_empty() {
            continue;
        }
        let p = floats(&cell(r, i_pos));
        let d = floats(&cell(r, i_rot));
        let g = |a: &Vec<f64>, i: usize| a.get(i).copied().unwrap_or(0.0);
        places.entry(name).or_default().push(([g(&p, 0), g(&p, 1), g(&p, 2)], [g(&d, 0), g(&d, 1)], js_number(&cell(r, i_rad), 0.0)));
    }
    let (dh, drows) = parse_tsv(data);
    let dcol = |n: &str| dh.iter().position(|h| h == n);
    let c = ["GroupName", "Name", "TotalMobCount", "Spawntime", "MobTID", "MobLV", "Rate", "MaxMobCount", "MobAITID", "SiegeWarType", "IsBoss"].map(dcol);
    let (mut out, mut missing) = (Vec::new(), 0);
    let mut ranks: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    for r in &drows {
        let n = |i: usize| js_number(&cell(r, c[i]), 0.0) as i64;
        let name = cell(r, c[1]);
        let tid = n(4);
        if name.is_empty() || tid <= 0 {
            continue;
        }
        let Some(at) = places.get(&name) else {
            missing += 1;
            continue;
        };
        for &(pos, degree, radius) in at {
            let rank = ranks.entry(name.clone()).or_insert(0);
            *rank += 1;
            out.push(SpawnRow {
                id: out.len() as u32 + 1,
                key: format!("{name}#{rank}"),
                group: cell(r, c[0]),
                name: name.clone(),
                tid: tid as u32,
                level: n(5),
                count: n(2),
                max_count: n(7),
                respawn_sec: n(3),
                rate: if cell(r, c[6]).is_empty() { 10_000 } else { n(6) },
                ai_tid: n(8),
                siege_war: n(9),
                is_boss: n(10),
                pos,
                degree,
                radius,
            });
        }
    }
    (out, missing)
}

/// `node_data` : à côté des tables, dans `world/`, ou dans le `world/` voisin du dossier des tables.
fn find_node_data(dir: &std::path::Path) -> Option<PathBuf> {
    [dir.join("node_data"), dir.join("world").join("node_data"), dir.join("..").join("world").join("node_data")].into_iter().find(|p| p.is_file())
}

/// Découpe `node_data` : enregistrements de 1032 octets (secteur X u32, secteur Z u32, 256 segments u32).
pub fn parse_node_data(bytes: &[u8]) -> Vec<(u16, u16, Vec<u8>)> {
    bytes
        .chunks_exact(1032)
        .filter_map(|r| {
            let x = u32::from_le_bytes(r[0..4].try_into().unwrap());
            let z = u32::from_le_bytes(r[4..8].try_into().unwrap());
            (x < 800 && z < 800).then(|| (x as u16, z as u16, r[8..].to_vec()))
        })
        .collect()
}

async fn import_map(db: &Databases, server_dir: &std::path::Path) -> anyhow::Result<()> {
    let Some(path) = find_node_data(server_dir) else {
        println!("· map_segment : node_data introuvable près de {}, ignoré", server_dir.display());
        return Ok(());
    };
    let bytes = std::fs::read(&path).map_err(|e| anyhow::anyhow!("{} : {e}", path.display()))?;
    let out: Vec<Vec<Value>> = parse_node_data(&bytes).into_iter().map(|(x, z, segs)| vec![v(x), v(z), v(segs)]).collect();
    let n = replace(db, "map_segment", "INSERT INTO map_segment (sector_x,sector_z,segments) VALUES (?,?,?)", out).await?;
    println!("✓ map_segment : {n} secteur(s)");
    Ok(())
}

/// Hauteurs du sol, lues dans la géométrie du client (`world/b*x.ma2` du dossier Game).
async fn import_terrain(db: &Databases, game_dir: &std::path::Path) -> anyhow::Result<()> {
    if !game_dir.join("world").is_dir() {
        println!("· map_height : pas de dossier world/ dans {}, ignoré", game_dir.display());
        return Ok(());
    }
    let (sectors, bad) = super::terrain::read_world(game_dir)?;
    let out: Vec<Vec<Value>> = sectors.into_iter().map(|(x, z, h)| vec![v(x), v(z), v(h)]).collect();
    let n = replace(db, "map_height", "INSERT INTO map_height (sector_x,sector_z,heights) VALUES (?,?,?)", out).await?;
    println!("✓ map_height : {n} secteur(s){}", if bad > 0 { format!(", {bad} illisible(s)") } else { String::new() });
    Ok(())
}

/// RegionGlossary.txt (une ligne par région, « nom coréen<TAB>nom affiché ») : clé décodée en EUC-KR, nom dans la page de
/// code du dossier de langue (`encoding`), comme le client qui lit chaque colonne ainsi.
pub fn parse_region_glossary(plain: &[u8], encoding: &'static encoding_rs::Encoding) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in plain.split(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let Some(tab) = line.iter().position(|b| *b == b'\t') else { continue };
        let key = encoding_rs::EUC_KR.decode(&line[..tab]).0.trim().to_string();
        let name = encoding.decode(&line[tab + 1..]).0.trim().to_string();
        if !key.is_empty() && !name.is_empty() && !out.iter().any(|(k, _)| *k == key) {
            out.push((key, name));
        }
    }
    out
}

/// Dossier et page de code du glossaire d'une langue : `client_folder` de la table `language`, sinon `ini_<langue de
/// base>` (`ini` pour l'anglais).
pub fn glossary_folder(code: &str, client_folder: Option<&str>) -> (String, &'static encoding_rs::Encoding) {
    let base = archcore_net::ext_text::base_language(code).to_lowercase();
    let folder = client_folder.map(str::to_string).unwrap_or_else(|| if base == "en" { "ini".into() } else { format!("ini_{base}") });
    let encoding = match base.as_str() {
        "ko" => encoding_rs::EUC_KR,
        "ja" => encoding_rs::SHIFT_JIS,
        "zh" => encoding_rs::GBK,
        _ => encoding_rs::WINDOWS_1252,
    };
    (folder, encoding)
}

/// Glossaire des régions (`region_glossary`) : RegionGlossary.txt du dossier de chaque langue de la table `language`
/// dans le dossier Game du client (chiffré ou non), et, pour l'anglais, celui des tables importées à défaut.
async fn import_region_glossary(db: &Databases, src: &Source, game: &std::path::Path) -> anyhow::Result<()> {
    let langs = db.world.rows("SELECT code, client_folder FROM language", ()).await.unwrap_or_default();
    let mut out: Vec<Vec<Value>> = Vec::new();
    let mut found = Vec::new();
    for r in &langs {
        let code: String = crate::db::col(r, "code");
        let (folder, encoding) = glossary_folder(&code, crate::db::col::<Option<String>>(r, "client_folder").as_deref());
        let path = ["regionglossary.txt", "RegionGlossary.txt"].iter().map(|f| game.join(&folder).join(f)).find(|p| p.is_file());
        let plain = match path {
            Some(p) => super::load_ini(&p)?.1,
            None if code == "en" && src.exists("regionglossary.txt") => super::load_ini(&src.0.join("regionglossary.txt"))?.1,
            None => continue,
        };
        let rows = parse_region_glossary(&plain, encoding);
        found.push(format!("{code} {}", rows.len()));
        out.extend(rows.into_iter().map(|(k, n)| vec![v(code.clone()), v(k), v(n)]));
    }
    let n = replace(db, "region_glossary", "INSERT INTO region_glossary (lang,korean_name,name) VALUES (?,?,?)", out).await?;
    println!("✓ region_glossary : {n} ({})", if found.is_empty() { "aucun dossier de langue trouvé".to_string() } else { found.join(", ") });
    Ok(())
}

/// Régions de RegionTemplate.ini : (numéro, nom, région parente, champ Type).
pub fn parse_regions(text: &str) -> Vec<(u32, String, i64, i64)> {
    parse_ini(text)
        .iter()
        .filter(|s| is_uint(&s.id))
        .map(|s| (s.id.parse().unwrap(), s.first("Name").unwrap_or("").to_string(), js_number(s.first("ParentIndex").unwrap_or("-1"), -1.0) as i64, num(s.first("Type")) as i64))
        .collect()
}

/// Un château de SiegeWar.txt.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SiegeWarRow {
    pub id: u32,
    pub name: String,
    /// Noms des régions du château et de ses abords (colonne Region, « château/abords »).
    pub regions: (String, String),
    pub playing_ms: i64,
    pub eye_open_ms: i64,
    pub stamping_ms: i64,
    pub declare_hours: i64,
    pub select_hours: i64,
    pub interval_days: i64,
    pub begin_hour: i64,
    pub stamp_skill_tid: i64,
    pub stamp_skill_level: i64,
    pub disabled: bool,
}

/// SiegeWar.txt : un château par ligne (colonnes cherchées par leur nom ; StartDay et IsDisabled, lues par le client
/// d'Archonia, manquent au fichier livré). Une heure de début au-delà de 24 est ramenée à 21, comme le lecteur du client.
pub fn parse_siege_war(text: &str) -> Vec<SiegeWarRow> {
    let (header, rows) = parse_tsv(text);
    let col = |name: &str| header.iter().position(|h| h.eq_ignore_ascii_case(name));
    let get = |r: &[String], name: &str| col(name).and_then(|i| r.get(i)).map(|s| s.trim().to_string()).unwrap_or_default();
    let n = |r: &[String], name: &str| js_number(&get(r, name), 0.0) as i64;
    rows.iter()
        .filter(|r| is_uint(&get(r, "Index")))
        .map(|r| {
            let region = get(r, "Region");
            let (castle, outskirts) = region.split_once('/').map(|(a, b)| (a.trim().to_string(), b.trim().to_string())).unwrap_or((region.clone(), String::new()));
            let hour = n(r, "SWBeginTime");
            SiegeWarRow {
                id: get(r, "Index").parse().unwrap_or(0),
                name: get(r, "Castle"),
                regions: (castle, outskirts),
                playing_ms: n(r, "SWPlayingTime"),
                eye_open_ms: n(r, "ArchonEyeOpenTime"),
                stamping_ms: n(r, "StampingTime"),
                declare_hours: n(r, "NextSWDeclaring(Hours)"),
                select_hours: n(r, "SelectGuildForSW(Hours)"),
                interval_days: n(r, "Duration4nextSW(Days)"),
                begin_hour: if hour > 24 { 21 } else { hour },
                stamp_skill_tid: n(r, "StampSkillTID"),
                stamp_skill_level: n(r, "StampSkillLevel"),
                disabled: n(r, "IsDisabled") != 0,
            }
        })
        .collect()
}

/// SiegeWarObject.txt : (type, description, réparations, coût, durée en minutes, objets requis [TID, nombre]) ; colonnes
/// par position (en-têtes en coréen), jusqu'à huit paires d'objets.
pub fn parse_siege_war_objects(text: &str) -> Vec<(u32, String, i64, i64, i64, Vec<(i64, i64)>)> {
    let (_, rows) = parse_tsv(text);
    rows.iter()
        .filter(|r| r.first().is_some_and(|t| is_uint(t.trim())))
        .map(|r| {
            let n = |i: usize| r.get(i).map(|s| js_number(s.trim(), 0.0) as i64).unwrap_or(0);
            let items = (0..8).map(|k| (n(5 + 2 * k), n(6 + 2 * k))).filter(|(tid, count)| *tid > 0 && *count > 0).collect();
            (n(0) as u32, r.get(1).map(|s| s.trim().to_string()).unwrap_or_default(), n(2), n(3), n(4), items)
        })
        .collect()
}

/// Niveaux d'entrée de RegionTemplate.ini : (numéro, LevelMin, LevelLimit), pour les régions qui en ont.
pub fn parse_region_levels(text: &str) -> Vec<(u32, i64, i64)> {
    parse_ini(text)
        .iter()
        .filter(|s| is_uint(&s.id))
        .map(|s| (s.id.parse().unwrap(), num(s.first("LevelMin")) as i64, num(s.first("LevelLimit")) as i64))
        .filter(|(_, min, limit)| *min > 0 || *limit > 0)
        .collect()
}

/// Règles d'une région de RegionTemplate.ini : (région, bits interdits, ItemSection, ResurrectionX, ResurrectionZ). Bits :
/// 1 DisableSummon, 2 DisableGo, 4 DisableParty, 8 DisableLogin (une valeur non nulle interdit). Seules les régions qui ont
/// une règle sont rendues.
pub fn parse_region_rules(text: &str) -> Vec<(u32, u32, i64, f64, f64)> {
    const KEYS: [(&str, u32); 4] = [("DisableSummon", 1), ("DisableGo", 2), ("DisableParty", 4), ("DisableLogin", 8)];
    parse_ini(text)
        .iter()
        .filter(|s| is_uint(&s.id))
        .map(|s| {
            let bits = KEYS.iter().filter(|(k, _)| num(s.first(k)) != 0.0).fold(0, |acc, (_, b)| acc | b);
            (s.id.parse().unwrap(), bits, num(s.first("ItemSection")) as i64, num(s.first("ResurrectionX")), num(s.first("ResurrectionZ")))
        })
        .filter(|(_, bits, section, x, z)| *bits != 0 || *section != 0 || *x != 0.0 || *z != 0.0)
        .collect()
}

/// Boss de la fenêtre des boss d'Archonia (UIBoss.xml) : (TID, catégorie 1 à 7 ou 0, nom affiché), dans l'ordre du
/// fichier.
pub fn parse_boss_window(xml: &str) -> Vec<(u32, u8, String)> {
    let attr = |s: &str, name: &str| -> Option<String> {
        let at = s.find(&format!("{name}=\""))? + name.len() + 2;
        Some(s[at..].split('"').next()?.to_string())
    };
    let category = |c: &str| match c.trim().to_ascii_lowercase().as_str() {
        "chaoticfrontier" => 1,
        "asylum" => 2,
        "battlesquare" => 3,
        "shinewood" => 4,
        "heavenshell" => 5,
        "firmament" => 6,
        "purgatory" => 7,
        _ => 0,
    };
    let mut out = Vec::new();
    for boss in xml.split("<Boss ").skip(1) {
        let boss = boss.split("</Boss>").next().unwrap_or("");
        let Some(tid) = attr(boss, "TID").and_then(|t| t.trim().parse::<u32>().ok()) else { continue };
        let name = boss.find("<Name").and_then(|i| attr(&boss[i..], "Text")).unwrap_or_default();
        out.push((tid, category(&attr(boss, "Category").unwrap_or_default()), name.trim().chars().take(96).collect()));
    }
    out
}

/// pvpskulldroptable.txt : (écart de niveau tueur − victime, chance en pour cent) et (niveau de la victime de, à, niveau
/// du crâne) pour les lignes « 1:40 ».
pub fn parse_skull_table(text: &str) -> (Vec<(i64, f64)>, Vec<(i64, i64, i64)>) {
    let (mut chances, mut levels) = (Vec::new(), Vec::new());
    // La première ligne est l'en-tête.
    for line in text.lines().skip(1) {
        let cells: Vec<&str> = line.split('\t').map(str::trim).collect();
        let (Some(first), Some(second), Some(third)) = (cells.first(), cells.get(1), cells.get(2)) else { continue };
        if let Some((a, b)) = first.split_once(':') {
            if let (Ok(a), Ok(b), Ok(l)) = (a.trim().parse::<i64>(), b.trim().parse::<i64>(), second.parse::<i64>()) {
                levels.push((a, b, l));
            }
        } else if let (Ok(gap), Ok(chance)) = (first.parse::<i64>(), third.parse::<f64>()) {
            chances.retain(|(g, _)| *g != gap);
            chances.push((gap, chance.max(0.0)));
        }
    }
    (chances, levels)
}

/// Événement « binding » (fonction 19) d'un objet d'obj*.ini.
#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    /// Section de l'objet dans son fichier obj*.ini.
    pub object: String,
    pub name: String,
    pub town: String,
    pub binding_type: i64,
    pub race: i64,
    pub class: i64,
    pub pos: [f64; 3],
}

/// Race ou classe exigée par un point : -1 (ou 4294967295, -1 sur 32 bits) et 0 veulent dire « toutes ».
fn restriction(v: &str) -> i64 {
    let n = js_number(v, 0.0);
    if n > 0.0 && n < 1000.0 { n as i64 } else { 0 }
}

/// Événements « binding » des objets d'un fichier obj*.ini, avec la position de leur objet.
pub fn parse_bindings(text: &str) -> Vec<Binding> {
    let mut out = Vec::new();
    for s in parse_ini(text) {
        let Some(p) = s.first("Position") else { continue };
        let pos: Vec<f64> = p.split(',').map(|x| js_number(x, 0.0)).collect();
        let pos = [pos.first().copied().unwrap_or(0.0), pos.get(1).copied().unwrap_or(0.0), pos.get(2).copied().unwrap_or(0.0)];
        let mut current: Option<Binding> = None;
        for (k, val) in &s.order {
            match k.as_str() {
                "Function" => {
                    out.extend(current.take());
                    if val.trim() == "19" {
                        current = Some(Binding { object: s.id.clone(), name: String::new(), town: String::new(), binding_type: 0, race: 0, class: 0, pos });
                    }
                }
                "BindingEnd" => out.extend(current.take()),
                _ => {
                    if let Some(b) = current.as_mut() {
                        match k.as_str() {
                            "BindingName" => b.name = val.clone(),
                            "TownName" => b.town = val.clone(),
                            "BindingType" => b.binding_type = js_number(val, 0.0) as i64,
                            "CharRaceType" => b.race = restriction(val),
                            "CharClassType" => b.class = restriction(val),
                            _ => {}
                        }
                    }
                }
            }
        }
        out.extend(current.take());
    }
    out
}

/// Lignes de butin propre à un monstre : (monstre, objet, min, max, taux sur 100 000).
pub fn parse_monster_drops(text: &str) -> Vec<(u32, u32, i64, i64, i64)> {
    let (h, rows) = parse_tsv(text);
    let c = ["MonsterTID", "ItemTID", "Min", "Max", "Rate"].map(|n| h.iter().position(|x| x == n));
    let cell = |r: &[String], i: Option<usize>| js_number(i.and_then(|i| r.get(i)).map(String::as_str).unwrap_or(""), 0.0) as i64;
    rows.iter()
        .filter_map(|r| {
            let (monster, item) = (cell(r, c[0]), cell(r, c[1]));
            let min = cell(r, c[2]).max(1);
            (monster > 0 && item > 0).then(|| (monster as u32, item as u32, min, cell(r, c[3]).max(min), cell(r, c[4]).clamp(0, 100_000)))
        })
        .collect()
}

/// Clés stables du butin : « monstre:objet#rang », rang parmi les lignes du même couple.
pub fn drop_keys(rows: &[(u32, u32, i64, i64, i64)]) -> Vec<String> {
    let mut ranks: std::collections::HashMap<(u32, u32), u32> = std::collections::HashMap::new();
    rows.iter()
        .map(|r| {
            let rank = ranks.entry((r.0, r.1)).or_insert(0);
            *rank += 1;
            format!("{}:{}#{rank}", r.0, r.1)
        })
        .collect()
}

/// Point de téléportation de TeleportPoint.ini.
#[derive(Clone, Debug, PartialEq)]
pub struct TeleportPointRow {
    pub name: String,
    pub target_type: i64,
    pub pos: [f64; 3],
    pub radius_min: f64,
    pub radius_max: f64,
    pub region_type: i64,
    pub special_type: i64,
    pub use_type: i64,
    pub groups: Vec<String>,
    pub target_groups: Vec<String>,
}

/// Points de TeleportPoint.ini : une section par point ; « Group » (répété) donne les groupes où il sert
/// d'arrivée, « TargetGroup » ceux vers lesquels il mène, « PointPos » (x:y:z) la position d'un point fixe.
pub fn parse_teleport_points(text: &str) -> Vec<TeleportPointRow> {
    parse_ini(text)
        .iter()
        .map(|s| {
            let pos: Vec<f64> = s.first("PointPos").unwrap_or("").split(':').map(|x| js_number(x, 0.0)).collect();
            let strings = |key: &str| s.all(key).into_iter().filter(|v| !v.is_empty()).map(str::to_string).collect();
            TeleportPointRow {
                name: s.id.clone(),
                target_type: js_number(s.first("PointTargetType").unwrap_or(""), 2.0) as i64,
                pos: [pos.first().copied().unwrap_or(0.0), pos.get(1).copied().unwrap_or(0.0), pos.get(2).copied().unwrap_or(0.0)],
                radius_min: num(s.first("RadiusMin")),
                radius_max: num(s.first("RadiusMax")),
                region_type: num(s.first("RegionType")) as i64,
                special_type: num(s.first("SpecialType")) as i64,
                use_type: num(s.first("UseType")) as i64,
                groups: strings("Group"),
                target_groups: strings("TargetGroup"),
            }
        })
        .collect()
}

/// Objets d'un fichier obj*.ini qui portent un point de téléportation (événement 8, clé « PointName ») :
/// (objet, point, position de l'objet).
pub fn parse_portals(text: &str) -> Vec<(u32, String, [f64; 3])> {
    let mut out = Vec::new();
    for s in parse_ini(text).iter().filter(|s| is_uint(&s.id)) {
        let Some(p) = s.first("Position") else { continue };
        let p: Vec<f64> = p.split(',').map(|x| js_number(x, 0.0)).collect();
        let pos = [p.first().copied().unwrap_or(0.0), p.get(1).copied().unwrap_or(0.0), p.get(2).copied().unwrap_or(0.0)];
        let mut teleport = false;
        for (k, val) in &s.order {
            match k.as_str() {
                "Function" => teleport = val.trim() == "8",
                "PointName" if teleport && !val.is_empty() => out.push((s.id.parse().unwrap(), val.clone(), pos)),
                _ => {}
            }
        }
    }
    out
}

/// Sphères d'alchimie d'un fichier obj*.ini : objets qui portent l'événement de raffinage (fonction 26), avec leur
/// position.
pub fn parse_refinery_objects(text: &str) -> Vec<(u32, [f64; 3])> {
    let mut out = Vec::new();
    for s in parse_ini(text).iter().filter(|s| is_uint(&s.id)) {
        let Some(p) = s.first("Position") else { continue };
        if !s.all("Function").iter().any(|f| f.trim() == "26") {
            continue;
        }
        let p: Vec<f64> = p.split(',').map(|x| js_number(x, 0.0)).collect();
        out.push((s.id.parse().unwrap(), [p.first().copied().unwrap_or(0.0), p.get(1).copied().unwrap_or(0.0), p.get(2).copied().unwrap_or(0.0)]));
    }
    out
}

/// Socles de gacha d'un fichier obj*.ini : objets qui portent l'événement de gacha (fonction 38), avec le type de
/// tirage de leurs données (`GachaStart=0`, `Type=N`, `GachaEnd=0` après le `Function=38`) et leur position.
pub fn parse_gacha_objects(text: &str) -> Vec<(u32, u32, [f64; 3])> {
    let mut out = Vec::new();
    for s in parse_ini(text).iter().filter(|s| is_uint(&s.id)) {
        let Some(p) = s.first("Position") else { continue };
        // `Type=` suit `GachaStart` ; l'objet a aussi un `ObjectType`, d'où le suivi de la section de données.
        let (mut gacha, mut data, mut kind) = (false, false, None);
        for (k, val) in &s.order {
            match k.as_str() {
                "Function" => gacha = val.trim() == "38",
                "GachaStart" if gacha => data = true,
                "GachaEnd" => data = false,
                "Type" if data => kind = val.trim().parse::<u32>().ok(),
                _ => {}
            }
        }
        let Some(kind) = kind else { continue };
        let p: Vec<f64> = p.split(',').map(|x| js_number(x, 0.0)).collect();
        out.push((s.id.parse().unwrap(), kind, [p.first().copied().unwrap_or(0.0), p.get(1).copied().unwrap_or(0.0), p.get(2).copied().unwrap_or(0.0)]));
    }
    out
}

/// Objets d'un fichier obj*.ini qui portent l'événement de quête (fonction 27) : (objet, `QuestGroupID` de
/// l'événement, position de l'objet). Le groupe vaut d'ordinaire le numéro de l'objet ; un groupe 0 (aucun) est écarté.
pub fn parse_quest_objects(text: &str) -> Vec<(u32, u32, [f64; 3])> {
    let mut out = Vec::new();
    for s in parse_ini(text).iter().filter(|s| is_uint(&s.id)) {
        let Some(p) = s.first("Position") else { continue };
        let (mut quest, mut group) = (false, None);
        for (k, val) in &s.order {
            match k.as_str() {
                "Function" => quest = val.trim() == "27",
                "QuestGroupID" if quest => group = val.trim().parse::<u32>().ok().filter(|g| *g > 0),
                _ => {}
            }
        }
        let Some(group) = group else { continue };
        let p: Vec<f64> = p.split(',').map(|x| js_number(x, 0.0)).collect();
        out.push((s.id.parse().unwrap(), group, [p.first().copied().unwrap_or(0.0), p.get(1).copied().unwrap_or(0.0), p.get(2).copied().unwrap_or(0.0)]));
    }
    out
}

/// Fichiers obj*.ini du dossier `objects/` des tables EP8, triés.
fn object_files(server: &Source) -> anyhow::Result<Vec<PathBuf>> {
    let dir = server.0.join("objects");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map_err(|e| anyhow::anyhow!("{} : {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("obj") && n.ends_with(".ini")))
        .collect();
    files.sort();
    Ok(files)
}

/// Prix des trajets de TeleportFee.txt : (départ, arrivée, prix) ; un couple répété garde sa dernière ligne.
pub fn parse_teleport_fees(text: &str) -> Vec<(String, String, i64)> {
    let (h, rows) = parse_tsv(text);
    let c = ["start_portal", "finish_portal", "cost"].map(|n| h.iter().position(|x| x == n));
    let cell = |r: &[String], i: Option<usize>| i.and_then(|i| r.get(i)).map(|s| s.trim().to_string()).unwrap_or_default();
    let mut fees: Vec<(String, String, i64)> = Vec::new();
    for r in &rows {
        let (from, to) = (cell(r, c[0]), cell(r, c[1]));
        let cost = cell(r, c[2]);
        let fee = js_number(&cost, -1.0) as i64;
        if from.is_empty() || to.is_empty() || cost.is_empty() || fee < 0 {
            continue;
        }
        fees.retain(|(a, b, _)| !(*a == from && *b == to));
        fees.push((from, to, fee));
    }
    fees
}

/// Délais de réapparition des boss de la fenêtre des boss d'Archonia (UIBoss.xml) : (TID, minimum, maximum)
/// en secondes, de « Spawn Period: 30-45 minutes ». Les boss « Event-based spawn » n'ont pas de délai.
pub fn parse_boss_periods(xml: &str) -> Vec<(u32, i64, i64)> {
    let attr = |s: &str, name: &str| -> Option<String> {
        let at = s.find(&format!("{name}=\""))? + name.len() + 2;
        Some(s[at..].split('"').next()?.to_string())
    };
    let mut out = Vec::new();
    for boss in xml.split("<Boss ").skip(1) {
        let boss = boss.split("</Boss>").next().unwrap_or("");
        let Some(tid) = attr(boss, "TID").and_then(|t| t.trim().parse::<u32>().ok()) else { continue };
        let Some(period) = boss.find("<SpawnPeriod").and_then(|i| attr(&boss[i..], "Text")) else { continue };
        let minutes: Vec<i64> = period
            .trim_start_matches("Spawn Period:")
            .trim()
            .trim_end_matches("minutes")
            .split('-')
            .filter_map(|m| m.trim().parse().ok())
            .collect();
        if let [min, max] = minutes[..] {
            out.push((tid, min * 60, max.max(min) * 60));
        }
    }
    out
}

/// Prix des pages de banque en plus (bankslotprice.txt) : (page, prix), -1 pour une page pas en vente.
pub fn parse_bank_slot_prices(text: &str) -> Vec<(u8, i64)> {
    let (h, rows) = parse_tsv(text);
    let c = ["Slot", "Price"].map(|n| h.iter().position(|x| x == n));
    rows.iter()
        .filter_map(|r| {
            let cell = |i: Option<usize>| i.and_then(|i| r.get(i)).map(|s| s.trim().to_string()).unwrap_or_default();
            let slot = js_number(&cell(c[0]), 0.0);
            (slot >= 1.0 && slot <= 255.0).then(|| (slot as u8, js_number(&cell(c[1]), -1.0) as i64))
        })
        .collect()
}

/// Une ligne d'ItemTransformTable.txt : potion de métamorphose (TID de l'objet), forme, niveau, nom coréen et bonus
/// ajoutés aux facteurs (vides : 0).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ItemTransformRow {
    pub item_tid: u32,
    pub tid: u32,
    pub level: i64,
    pub name: String,
    pub movement_run: i64,
    pub atk_speed: i64,
    pub max_hp: i64,
    pub max_mp: i64,
    pub defense: i64,
    pub min_damage: i64,
    pub max_damage: i64,
}

/// ItemTransformTable.txt (tabulé, en-tête `ItemTid Tid level Name Movement Run ATK Speed Max_HP Max_MP Defence Min_Damage
/// Max_Damage`) : colonnes lues par leur nom, comme le client (`FUN_1401d85a0`) ; une ligne sans TID d'objet est écartée.
pub fn parse_item_transform(text: &str) -> Vec<ItemTransformRow> {
    let (h, rows) = parse_tsv(text);
    let c = ["ItemTid", "Tid", "level", "Name", "Movement Run", "ATK Speed", "Max_HP", "Max_MP", "Defence", "Min_Damage", "Max_Damage"].map(|n| h.iter().position(|x| x == n));
    rows.iter()
        .filter_map(|r| {
            let cell = |i: Option<usize>| i.and_then(|i| r.get(i)).map(|s| s.trim().to_string()).unwrap_or_default();
            let n = |i: usize| js_number(&cell(c[i]), 0.0) as i64;
            let item_tid = n(0);
            (item_tid > 0).then(|| ItemTransformRow {
                item_tid: item_tid as u32,
                tid: n(1).max(0) as u32,
                level: n(2),
                name: cell(c[3]),
                movement_run: n(4),
                atk_speed: n(5),
                max_hp: n(6),
                max_mp: n(7),
                defense: n(8),
                min_damage: n(9),
                max_damage: n(10),
            })
        })
        .collect()
}

/// Une ligne de charactercustomizelist.txt (coiffure ou visage proposé à un modèle).
#[derive(Clone, Debug, PartialEq)]
pub struct CustomizeRow {
    /// 1 coiffure (« Hair »), 2 visage (« Face »).
    pub kind: u8,
    pub number: i64,
    pub name: String,
    pub case_kind: i64,
    pub character_tid: u32,
    pub use_level: i64,
    pub price: i64,
    pub price_item_tid: u32,
}

/// Coiffures et visages (charactercustomizelist.txt), dans l'ordre du fichier ; une ligne de genre inconnu arrête la
/// lecture, comme le client (`Type` vide ou autre que Hair / Face = fin de table).
pub fn parse_customize(text: &str) -> Vec<CustomizeRow> {
    let (h, rows) = parse_tsv(text);
    let c = ["Type", "Number", "Sell Name", "Case", "CharacterTID", "UseLevel", "Price(Money)", "Price(Skull)"].map(|n| h.iter().position(|x| x == n));
    let mut out = Vec::new();
    for r in &rows {
        let cell = |i: Option<usize>| i.and_then(|i| r.get(i)).map(|s| s.trim().to_string()).unwrap_or_default();
        let n = |i: Option<usize>| js_number(&cell(i), 0.0) as i64;
        let kind = match cell(c[0]).as_str() {
            "Hair" => 1,
            "Face" => 2,
            _ => break,
        };
        out.push(CustomizeRow {
            kind,
            number: n(c[1]),
            name: cell(c[2]),
            case_kind: n(c[3]),
            character_tid: n(c[4]) as u32,
            use_level: n(c[5]),
            price: n(c[6]),
            price_item_tid: n(c[7]) as u32,
        });
    }
    out
}

/// Tailles de guilde de guildmaxmember.txt : (taille, or, TID et nombre de crânes exigés). La première
/// colonne, sans titre, est la taille ; les colonnes suivantes sont lues à leur place.
pub fn parse_guild_max_members(text: &str) -> Vec<(i64, i64, i64, i64)> {
    let (_, rows) = parse_tsv(text);
    rows.iter()
        .filter_map(|r| {
            let cell = |i: usize| js_number(r.get(i).map(|s| s.trim()).unwrap_or(""), 0.0) as i64;
            (cell(0) > 0).then(|| (cell(0), cell(1), cell(3), cell(4)))
        })
        .collect()
}

/// Un élément d'emblème de guildmark.txt (lu comme AgpmGuild::ReadGuildMarkTemplate, FUN_1402050f0).
#[derive(Debug, Clone, PartialEq)]
pub struct GuildMarkRow {
    /// Numéro décalé de 8 bits par couche : fond, motif << 8, symbole << 16, couleur << 24.
    pub tid: u32,
    /// 1 fond (Bottom), 2 motif (Pattern), 3 symbole (Symbol), 4 couleur (Color).
    pub layer: u8,
    pub number: i64,
    pub name: String,
    pub gold: i64,
    pub skull_tid: i64,
    pub skull_count: i64,
    /// Prix en argent liquide (colonne « Price (CC) »).
    pub cash: i64,
    /// Couleur ARGB (couche 4, cinquième colonne en hexadécimal).
    pub argb: i64,
}

/// guildmark.txt : type, numéro, nom, or, crâne (TID, ou couleur ARGB pour « Color »), nombre de crânes,
/// argent liquide.
pub fn parse_guild_marks(text: &str) -> Vec<GuildMarkRow> {
    let (_, rows) = parse_tsv(text);
    rows.iter()
        .filter_map(|r| {
            let cell = |i: usize| r.get(i).map(|s| s.trim()).unwrap_or("");
            let layer = match cell(0) {
                "Bottom" => 1u8,
                "Pattern" => 2,
                "Symbol" => 3,
                "Color" => 4,
                _ => return None,
            };
            let number = js_number(cell(1), 0.0) as i64;
            let num = |i: usize| js_number(cell(i), 0.0) as i64;
            if !(1..=255).contains(&number) || cell(2).is_empty() {
                return None;
            }
            let (skull_tid, argb) = if layer == 4 { (0, i64::from_str_radix(cell(4), 16).unwrap_or(0)) } else { (num(4), 0) };
            Some(GuildMarkRow {
                tid: (number as u32) << (8 * (layer as u32 - 1)),
                layer,
                number,
                name: cell(2).to_string(),
                gold: num(3),
                skull_tid,
                skull_count: num(5),
                cash: num(6),
                argb,
            })
        })
        .collect()
}

/// aidatatable.txt (tables du serveur) : (TID de l'IA, nom, colonnes non vides). Les colonnes répétées
/// (SkillCondition, SkillCount après chaque SkillN) prennent le numéro de la compétence qui les précède.
pub fn parse_monster_ai(text: &str) -> Vec<(u32, String, serde_json::Value)> {
    let (header, rows) = parse_tsv(text);
    let mut seen: HashMap<String, u32> = HashMap::new();
    let header: Vec<String> = header
        .iter()
        .map(|h| {
            let n = seen.entry(h.clone()).or_insert(0);
            *n += 1;
            if header.iter().filter(|x| *x == h).count() > 1 { format!("{h}{n}") } else { h.clone() }
        })
        .collect();
    rows.iter()
        .filter_map(|r| {
            let tid = r.first().and_then(|t| t.trim().parse::<u32>().ok())?;
            let o = row_object(&header, r, 1);
            let name = o.get("NAME").and_then(|n| n.as_str()).unwrap_or("").chars().take(128).collect();
            Some((tid, name, serde_json::Value::Object(o)))
        })
        .collect()
}

/// Une compétence d'un arbre de maîtrise (SkillMastery_High.txt, SkillMastery_Heroic.txt).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MasteryRow {
    /// Clé de l'arbre : TID du modèle de la classe, ou 10000 + race pour l'arbre d'une race (« 10004;4 » : passives
    /// du Dragon Scion).
    pub class: u32,
    pub skill: u32,
    /// ConditionA et B : (TID d'une compétence, niveau exigé).
    pub requires: Vec<(u32, u32)>,
    /// ConditionC : (TID du modèle d'une classe, niveaux cumulés des compétences de cette classe) — « 1722;30 ».
    pub class_points: Vec<(u32, u32)>,
    /// ConditionD : niveaux cumulés de toutes les compétences (arbre supérieur) ou points héroïques dépensés (arbre
    /// héroïque).
    pub total: i64,
}

/// SkillMastery_High.txt (arbre 1, `heroic` faux) ou SkillMastery_Heroic.txt (arbre 2) : une ligne par arbre (sa clé
/// en colonne 0), puis ses compétences (TID en colonne 1, nom, ConditionA à C « TID;nombre », ConditionD « total; »).
///
/// Comme le chargeur des maîtrises hautes d'Archonia (FUN_140229e10) : la clé est le nombre qui ouvre la colonne 0
/// (« 10004;4 » → 10004 ; le nombre après « ; » est rangé dans l'entrée mais aucun contrôle ne le lit) ; ConditionA
/// et B donnent (compétence, niveau), ConditionC (modèle de classe, niveaux), ConditionD le total. Le chargeur
/// héroïque (FUN_14022a510) ne lit que ConditionA et D.
///
/// Une classe peut avoir plusieurs arbres (Berserker, TID 4, dans SkillMastery_Heroic.txt d'Archonia) : une ligne
/// porte alors le numéro de l'arbre en colonne 1, sans nom, et ses compétences sont décalées d'une colonne (TID en
/// colonne 2), comme le lit `FUN_14022a510` d'Archonia. Seul l'arbre 0 est gardé : le second (mode berserk) est un
/// ajout d'Archonia, absent des fichiers de Webzen (un arbre par classe).
pub fn parse_masteries(text: &str, heroic: bool) -> Vec<MasteryRow> {
    let (_, rows) = parse_tsv(text);
    let mut class = None;
    let mut out = Vec::new();
    let mut extra_tree = false;
    for r in &rows {
        let cell = |i: usize| r.get(i).map(|s| s.trim()).unwrap_or("");
        if !cell(0).is_empty() {
            // Nombre de tête, comme `atoi` : « 10004;4 » ouvre l'arbre 10004.
            let digits: String = cell(0).chars().take_while(|c| c.is_ascii_digit()).collect();
            class = digits.parse::<u32>().ok().filter(|c| *c != 0);
            extra_tree = false;
            continue;
        }
        // Ligne d'arbre (numéro seul) : pas une compétence ; un arbre autre que 0 est écarté.
        if !cell(1).is_empty() && cell(2).is_empty() && (3..=6).all(|i| cell(i).is_empty()) {
            extra_tree = cell(1) != "0";
            continue;
        }
        if extra_tree {
            continue;
        }
        let off = usize::from(cell(1).is_empty());
        let (Some(class), Ok(skill)) = (class, cell(1 + off).parse::<u32>()) else { continue };
        let pair = |i: usize| -> Option<(u32, u32)> {
            let mut p = cell(i).split(';');
            Some((p.next()?.trim().parse().ok()?, p.next()?.trim().parse().ok()?))
        };
        let requires = if heroic { pair(3 + off).into_iter().collect() } else { (3 + off..=4 + off).filter_map(pair).collect() };
        let class_points = if heroic { Vec::new() } else { pair(5 + off).into_iter().collect() };
        let total = cell(6 + off).split(';').next().and_then(|t| t.trim().parse().ok()).unwrap_or(0);
        out.push(MasteryRow { class, skill, requires, class_points, total });
    }
    out
}

/// Catégorie de production (colonne de productcategory.txt et productcompose.txt, sans casse) : Hunt 0, Cook 1,
/// Alchemy 2 ; une autre valeur n'en est pas une.
pub fn product_category(name: &str) -> Option<i64> {
    ["hunt", "cook", "alchemy"].iter().position(|c| c.eq_ignore_ascii_case(name.trim())).map(|i| i as i64)
}

/// productcategory.txt : les lignes de compétence (catégorie en colonne 0), pas les lignes de recette qui suivent.
/// Rend (catégorie, nom de la compétence, prix, niveau, PNJ).
pub fn parse_product_categories(text: &str) -> Vec<(i64, String, i64, i64, String)> {
    let (_, rows) = parse_tsv(text);
    rows.iter()
        .filter_map(|r| {
            let cell = |i: usize| r.get(i).map(|s| s.trim()).unwrap_or("");
            let category = product_category(cell(0))?;
            Some((category, cell(1).to_string(), js_number(cell(3), 0.0) as i64, js_number(cell(4), 0.0) as i64, cell(6).to_string()))
        })
        .collect()
}

/// Une recette de productcompose.txt.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ComposeRow {
    pub result_tid: u32,
    pub category: i64,
    pub name: String,
    pub title_tid: u32,
    pub item_level: i64,
    pub price: i64,
    pub success_rate: i64,
    pub recipe_tid: u32,
    pub recipe_bonus: i64,
    /// (TID, quantité) des colonnes ItemA à ItemD renseignées, dans l'ordre (un matériau peut revenir).
    pub materials: Vec<(u32, i64)>,
}

/// productcompose.txt : colonnes lues par leur en-tête ; ligne sans catégorie ou sans objet produit ignorée,
/// niveau exigé 1 par défaut.
pub fn parse_product_composes(text: &str) -> Vec<ComposeRow> {
    let (header, rows) = parse_tsv(text);
    let col = |name: &str| header.iter().position(|h| h == name);
    let first_material = col("ItemA_TID");
    rows.iter()
        .filter_map(|r| {
            let cell = |c: Option<usize>| c.and_then(|i| r.get(i)).map(|s| s.trim()).unwrap_or("");
            let n = |c: Option<usize>, d: f64| js_number(cell(c), d);
            let category = product_category(cell(col("Category")))?;
            let result_tid = n(col("Result_TID"), 0.0) as u32;
            if result_tid == 0 {
                return None;
            }
            let materials = (0..4)
                .filter_map(|k| {
                    let at = first_material? + k * 3;
                    let (tid, count) = (n(Some(at), 0.0) as u32, n(Some(at + 2), 0.0) as i64);
                    (tid > 0 && count > 0).then_some((tid, count))
                })
                .collect();
            let level = n(col("ItemLv"), 1.0) as i64;
            Some(ComposeRow {
                result_tid,
                category,
                name: cell(col("Result_name")).chars().take(64).collect(),
                title_tid: n(col("UsingMonster"), 0.0) as u32,
                item_level: if level > 0 { level } else { 1 },
                price: n(col("MakingPrice"), 0.0) as i64,
                success_rate: n(col("SucessProb"), 0.0) as i64,
                recipe_tid: n(col("Recipe_TID"), 0.0) as u32,
                recipe_bonus: n(col("Recipe_addProb"), 0.0) as i64,
                materials,
            })
        })
        .collect()
}

/// productexp.txt : (nom de la compétence, niveau, expérience min et max par action, facteur de réussite,
/// expérience du niveau, expérience cumulée) ; niveaux 1 à 15 seulement, comme le client.
pub fn parse_product_exp(text: &str) -> Vec<(String, i64, i64, i64, i64, i64, i64)> {
    let (_, rows) = parse_tsv(text);
    rows.iter()
        .filter_map(|r| {
            let cell = |i: usize| r.get(i).map(|s| s.trim()).unwrap_or("");
            let n = |i: usize| js_number(cell(i), 0.0) as i64;
            let level = n(1);
            (!cell(0).is_empty() && (1..=15).contains(&level)).then(|| (cell(0).to_string(), level, n(2), n(3), n(4), n(5), n(6)))
        })
        .collect()
}

/// productgather.txt : (TID du monstre, classes en bits 1 à 4, compétence, chance, ensemble) des lignes qui ont une
/// compétence (les autres ne donnent qu'un TID). Les classes « 1;2;3;4 » hors 1 à 4 sont ignorées, comme par le client.
pub fn parse_product_gather(text: &str) -> Vec<(u32, u8, u32, i64, i64)> {
    let (_, rows) = parse_tsv(text);
    rows.iter()
        .filter_map(|r| {
            let cell = |i: usize| r.get(i).map(|s| s.trim()).unwrap_or("");
            let (tid, skill) = (js_number(cell(1), 0.0) as u32, js_number(cell(3), 0.0) as u32);
            if tid == 0 || skill == 0 {
                return None;
            }
            let classes = cell(2).split(';').filter_map(|c| c.trim().parse::<u8>().ok()).filter(|c| (1..=4).contains(c)).fold(0u8, |m, c| m | (1 << c));
            Some((tid, classes, skill, js_number(cell(4), 0.0) as i64, js_number(cell(5), 0.0) as i64))
        })
        .collect()
}

/// productresultitem.txt : (ensemble, niveau de compétence, objet, poids). L'ensemble (colonne 0) et le niveau
/// (colonne 3) ne sont donnés que sur la première ligne de leur bloc : les lignes suivantes en héritent.
pub fn parse_product_results(text: &str) -> Vec<(i64, i64, u32, i64)> {
    let (_, rows) = parse_tsv(text);
    let (mut set, mut level) = (0i64, 0i64);
    let mut out = Vec::new();
    for r in &rows {
        let cell = |i: usize| r.get(i).map(|s| s.trim()).unwrap_or("");
        if is_uint(cell(0)) {
            set = js_number(cell(0), 0.0) as i64;
        }
        if is_uint(cell(3)) {
            level = js_number(cell(3), 0.0) as i64;
        }
        let tid = js_number(cell(1), 0.0) as u32;
        if set > 0 && level > 0 && tid > 0 {
            out.push((set, level, tid, js_number(cell(2), 0.0) as i64));
        }
    }
    out
}

/// Titres ajoutés par Archonia, jamais importés : Schola de rangs 4 et 5 (Crusader of…, The Sage, The Gladiator,
/// The Paladin) ; la catégorie « Christmas Event » l'est aussi (`TITLE_ARCHONIA_CATEGORY`).
pub const TITLE_ARCHONIA_TIDS: [u32; 6] = [36, 37, 41, 42, 46, 47];
pub const TITLE_ARCHONIA_CATEGORY: &str = "Christmas Event";

/// Ligne de titledatatable.txt prête à insérer dans `title_template`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TitleRow {
    pub tid: u32,
    pub category: String,
    pub name: String,
    /// Defender of Chantra et Schola de rangs 1 à 3 (`Title.Schola`).
    pub optional: bool,
    /// Require_level, _class_Type, _GuildMaster, _ArchLord, _Con, _Str, _Int, _Dex, _Wis, _Cha.
    pub require: [i64; 10],
    pub cost_geld: i64,
    pub cost_cash: i64,
    pub cost_items: Vec<(u32, i64)>,
    pub first_titles: Vec<u32>,
    /// Conditions non vides, dans l'ordre : (type, Set, Value).
    pub checks: Vec<(i64, i64, i64)>,
    pub skills: Vec<u32>,
    /// Effets non vides : (type, Set, Value_1, Value_2).
    pub effects: Vec<(i64, i64, i64, i64)>,
}

/// titledatatable.txt (90 colonnes, lues par leur en-tête) : titres de l'épisode 8, sans les ajouts d'Archonia
/// (`TITLE_ARCHONIA_TIDS`, `TITLE_ARCHONIA_CATEGORY`).
pub fn parse_titles(text: &str) -> Vec<TitleRow> {
    let (header, rows) = parse_tsv(text);
    let at = |name: &str| header.iter().position(|h| h == name);
    let mut out = Vec::new();
    for r in &rows {
        let cell = |name: &str| at(name).and_then(|i| r.get(i)).map(|s| s.trim()).unwrap_or("");
        let n = |name: &str| js_number(cell(name), 0.0) as i64;
        let tid = n("TID");
        let category = cell("Title_Class").to_string();
        if tid <= 0 || category == TITLE_ARCHONIA_CATEGORY || TITLE_ARCHONIA_TIDS.contains(&(tid as u32)) {
            continue;
        }
        let require = ["Require_level", "Require_class_Type", "Require_class_GuildMaster", "Require_class_ArchLord", "Require_Con", "Require_Str", "Require_Int", "Require_Dex", "Require_Wis", "Require_Cha"].map(n);
        out.push(TitleRow {
            tid: tid as u32,
            optional: category == "Defender of Chantra" || category.ends_with("'s Schola"),
            name: cell("Title_Name").to_string(),
            require,
            cost_geld: n("Cost_Geld"),
            cost_cash: n("Cost_Cash"),
            cost_items: (1..=5).map(|i| (n(&format!("Cost_Item_{i}")), n(&format!("Cost_Item_{i}_Count")))).filter(|&(t, c)| t > 0 && c > 0).map(|(t, c)| (t as u32, c)).collect(),
            first_titles: (1..=5).map(|i| n(&format!("First_Title {i}"))).filter(|&t| t > 0).map(|t| t as u32).collect(),
            checks: (1..=5).map(|i| (n(&format!("Title_Check_{i}")), n(&format!("Title_Check_{i}_Set")), n(&format!("Title_Check_{i}_Value")))).filter(|c| c.0 != 0).collect(),
            skills: (1..=10).map(|i| n(&format!("Skill_Tid_{i}"))).filter(|&t| t > 0).map(|t| t as u32).collect(),
            effects: (1..=5)
                .map(|i| (n(&format!("Title_Effect_{i}")), n(&format!("Title_Effect_{i}_Set")), n(&format!("Title_Effect_{i}_Value_1")), n(&format!("Title_Effect_{i}_Value_2"))))
                .filter(|e| e.0 != 0)
                .collect(),
            category,
        });
    }
    out
}

/// titlestringtable.txt : TID → FirstCategory (catégorie de la liste de gauche de `UI_TitleAll`).
pub fn parse_title_categories(text: &str) -> HashMap<u32, i64> {
    let (_, rows) = parse_tsv(text);
    rows.iter()
        .filter_map(|r| {
            let cell = |i: usize| r.get(i).map(|s| s.trim()).unwrap_or("");
            let tid = js_number(cell(0), 0.0) as u32;
            (tid > 0).then(|| (tid, js_number(cell(1), 0.0) as i64))
        })
        .collect()
}

/// charismatitletable.txt : (rang, CHA min, CHA max, titre) ; le rang est celui de la ligne, à partir de 0.
pub fn parse_charisma_titles(text: &str) -> Vec<(u8, i64, i64, String)> {
    let (_, rows) = parse_tsv(text);
    rows.iter()
        .filter(|r| r.first().is_some_and(|c| is_uint(c.trim())))
        .enumerate()
        .map(|(i, r)| {
            let cell = |i: usize| r.get(i).map(|s| s.trim()).unwrap_or("");
            (i as u8, js_number(cell(0), 0.0) as i64, js_number(cell(1), 0.0) as i64, cell(2).to_string())
        })
        .collect()
}

async fn import_loot(db: &Databases, server: &Source) -> anyhow::Result<()> {
    if server.exists("itemdroptable.txt") {
        let rows = parse_monster_drops(&server.read("itemdroptable.txt")?);
        let keys = drop_keys(&rows);
        let out: Vec<Vec<Value>> = rows.iter().zip(keys).enumerate().map(|(i, (r, k))| vec![v(i as u32 + 1), v(k), v(r.0), v(r.1), v(r.2), v(r.3), v(r.4)]).collect();
        let n = replace(db, "monster_drop", "INSERT INTO monster_drop (id,stable_key,monster_tid,item_tid,min_count,max_count,rate) VALUES (?,?,?,?,?,?,?)", out).await?;
        println!("✓ monster_drop : {n}");
    }
    if server.exists("groupdroprate.txt") {
        let (h, rows) = parse_tsv(&server.read("groupdroprate.txt")?);
        let col = |n: &str| h.iter().position(|x| x == n);
        let bonus_cols: Vec<Option<usize>> = (1..=10).map(|k| col(&format!("LevelBonus{}", k * 10))).collect();
        let cell = |r: &[String], i: Option<usize>| i.and_then(|i| r.get(i)).map(|x| x.trim().to_string()).unwrap_or_default();
        let out: Vec<Vec<Value>> = rows
            .iter()
            .filter(|r| js_number(&cell(r, col("GroupID")), 0.0) > 0.0)
            .map(|r| {
                let bonus: Vec<i64> = bonus_cols.iter().map(|c| js_number(&cell(r, *c), 0.0) as i64).collect();
                vec![
                    v(js_number(&cell(r, col("GroupID")), 0.0) as u32),
                    v(cell(r, col("GroupName"))),
                    v(js_number(&cell(r, col("IsAffectedByDropMed")), 0.0) as i64),
                    v(js_number(&cell(r, col("DropRate")), 0.0) as i64),
                    v(serde_json::to_string(&bonus).unwrap()),
                ]
            })
            .collect();
        let n = replace(db, "drop_group", "INSERT INTO drop_group (group_id,name,meditation,rate,level_bonus) VALUES (?,?,?,?,?)", out).await?;
        println!("✓ drop_group : {n}");
    }
    if server.exists("droprankrate.txt") {
        let (_, rows) = parse_tsv(&server.read("droprankrate.txt")?);
        let out: Vec<Vec<Value>> = rows
            .iter()
            .filter(|r| r.first().is_some_and(|x| js_number(x, 0.0) > 0.0))
            .map(|r| {
                let rates: Vec<i64> = (1..=10).map(|i| js_number(r.get(i).map(String::as_str).unwrap_or(""), 0.0) as i64).collect();
                vec![v(js_number(&r[0], 0.0) as u32), v(serde_json::to_string(&rates).unwrap())]
            })
            .collect();
        let n = replace(db, "drop_rank_rate", "INSERT INTO drop_rank_rate (monster_rank,rates) VALUES (?,?)", out).await?;
        println!("✓ drop_rank_rate : {n}");
    }
    Ok(())
}

async fn import_monster_ai(db: &Databases, server: &Source) -> anyhow::Result<()> {
    if !server.exists("aidatatable.txt") {
        println!("· monster_ai : pas d'aidatatable.txt dans les tables du serveur, ignoré");
        return Ok(());
    }
    let rows = parse_monster_ai(&server.read("aidatatable.txt")?);
    let skilled = rows.iter().filter(|(_, _, d)| d.get("Skill1").is_some()).count();
    let out: Vec<Vec<Value>> = rows.into_iter().map(|(tid, name, data)| vec![v(tid), v(name), v(data.to_string())]).collect();
    let n = replace(db, "monster_ai", "INSERT IGNORE INTO monster_ai (tid,name,data) VALUES (?,?,?)", out).await?;
    println!("✓ monster_ai : {n} ({skilled} avec des compétences)");
    Ok(())
}

async fn import_spawns(db: &Databases, client: &Source, server: &Source, bilan: &mut super::ep8::Bilan) -> anyhow::Result<()> {
    let (rows, missing) = join_spawns(&server.read("spawndatatable.txt")?, &server.read("spawninstancetable.txt")?);
    // Noms publics des monstres (clé 1 de CharacterTemplatePublic.ini), en anglais.
    let public: std::collections::HashMap<u32, String> = if client.exists("CharacterTemplatePublic.ini") {
        parse_ini(&client.read("CharacterTemplatePublic.ini")?)
            .iter()
            .filter_map(|s| Some((s.id.parse::<u32>().ok()?, s.first("1")?.to_string())))
            .collect()
    } else {
        Default::default()
    };
    // Niveau des monstres : celui du modèle dans la table EP8 (characterdatatable.txt), celui du point d'apparition
    // à défaut.
    let levels: std::collections::HashMap<u32, i64> = {
        let (h, rows) = parse_tsv(&server.read("characterdatatable.txt")?);
        let (t, l) = (h.iter().position(|x| x == "TID"), h.iter().position(|x| x == "LVL"));
        rows.iter()
            .filter_map(|r| {
                let cell = |i: Option<usize>| i.and_then(|i| r.get(i)).map(|s| js_number(s.trim(), 0.0) as i64).unwrap_or(0);
                (cell(t) > 0 && cell(l) > 0).then(|| (cell(t) as u32, cell(l)))
            })
            .collect()
    };
    // Délais des boss annoncés par la fenêtre des boss d'Archonia, à la place de ceux des tables du serveur.
    let periods: std::collections::HashMap<u32, (i64, i64)> =
        if client.exists("UIBoss.xml") { parse_boss_periods(&client.read("UIBoss.xml")?).into_iter().map(|(t, a, b)| (t, (a, b))).collect() } else { Default::default() };
    // Boss errants (world/boss_spawn.rs) : délais de spawnbosstemplate.ini (EP8), à la place des deux précédents.
    let boss_text = if server.exists(crate::world::boss_spawn::TABLE) { Some(server.read(crate::world::boss_spawn::TABLE)?) } else { None };
    let boss_templates = boss_text.as_deref().map(crate::world::boss_spawn::parse).unwrap_or_default();
    let mut roaming = 0;
    let (mut relevelled, mut timed) = (0, 0);
    let monsters: i64 = rows.iter().map(|r| r.count).sum();
    let out: Vec<Vec<Value>> = rows
        .iter()
        .map(|r| {
            let display: String = public.get(&r.tid).cloned().unwrap_or_default().chars().take(96).collect();
            let level = levels.get(&r.tid).copied().unwrap_or(r.level);
            relevelled += (level != r.level) as usize;
            let boss = boss_templates.iter().find(|t| t.group == r.group).map(|t| (t.min_sec, t.max_sec));
            let (respawn, respawn_max) = boss.or_else(|| periods.get(&r.tid).copied()).unwrap_or((r.respawn_sec, 0));
            roaming += boss.is_some() as usize;
            timed += (boss.is_none() && periods.contains_key(&r.tid)) as usize;
            vec![
                v(r.id), v(r.key.clone()), v(r.group.clone()), v(r.name.clone()), v(r.tid), v(display), v(level), v(r.count), v(r.max_count),
                v(respawn), v(respawn_max), v(r.rate), v(r.ai_tid), v(r.siege_war), v(r.is_boss),
                v(r.pos[0]), v(r.pos[1]), v(r.pos[2]), v(r.degree[0]), v(r.degree[1]), v(r.radius),
            ]
        })
        .collect();
    let n = replace(
        db,
        "monster_spawn",
        "INSERT INTO monster_spawn (id,stable_key,group_name,name,tid,display_name,level,count,max_count,respawn_sec,respawn_max_sec,rate,ai_tid,siege_war,is_boss,pos_x,pos_y,pos_z,degree_x,degree_y,radius) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        out,
    )
    .await?;
    println!("✓ monster_spawn : {n} point(s), {monsters} monstre(s) ; {missing} ligne(s) sans position ignorée(s)");
    println!("  niveau du modèle EP8 sur {relevelled} point(s) ; délai de la fenêtre des boss (UIBoss.xml) sur {timed} point(s)");
    bilan.add("monster_spawn", n, missing, format!("écartées : lignes sans position ; niveau du modèle EP8 sur {relevelled} point(s)"));
    match boss_text {
        Some(text) => {
            store_text(db, crate::world::boss_spawn::TABLE, &text).await?;
            let positions: usize = boss_templates.iter().map(|t| t.positions.len()).sum();
            println!("✓ spawnbosstemplate : {} boss errant(s), {positions} position(s) ; délais de la table sur {roaming} point(s)", boss_templates.len());
            bilan.add("spawnbosstemplate", boss_templates.len(), 0, "table du serveur ; positions et délais des boss errants");
        }
        None => println!("· {} absent des tables du serveur : boss errants à leur seul point d'apparition", crate::world::boss_spawn::TABLE),
    }
    Ok(())
}

/// Tables du client (`src`) et tables EP8 (`server`) : valeurs EP8, noms et visuels du client, lignes hors EP8 écartées
/// (voir `ep8.rs`). Chaque table note dans `bilan` ses lignes gardées et écartées.
async fn import_all(
    db: &Databases,
    src: &Source,
    server: &Source,
    webzen: Option<&super::webzen::Webzen>,
    traductions: Option<&std::collections::BTreeMap<String, Vec<super::traductions::Row>>>,
    sets: &super::ep8::Ep8Sets,
    bilan: &mut super::ep8::Bilan,
) -> anyhow::Result<()> {
    use super::ep8;
    use super::webzen;
    // ---------------------------------------------------------------- charactertemplate.ini
    {
        let rows: Vec<Vec<Value>> = parse_ini(&src.read("charactertemplate.ini")?)
            .iter()
            .filter(|s| is_uint(&s.id))
            .map(|s| {
                let k = |key: &str| num(s.first(key));
                let last = |key: &str| num(s.all(key).last().copied());
                vec![
                    v(s.id.parse::<u32>().unwrap()),
                    v(s.first("Name").unwrap_or("").to_string()),
                    v(k("CharacterType")), v(k("Race")), v(k("Gender")), v(k("Class")),
                    v(js_number(s.first("Level").unwrap_or(""), 1.0)),
                    v(k("Con")), v(k("Str")), v(k("Int")), v(k("Dex")), v(k("Cha")), v(k("Luk")), v(k("Wis")),
                    v(k("Movement")), v(k("MovementFast")), v(k("Hp")), v(k("Mp")), v(k("Sp")),
                    v(k("AttackPoint")), v(k("MagicAttackPoint")), v(k("AR")), v(k("DR")), v(k("BaseEXP")),
                    v(last("MinDamage")), v(last("MaxDamage")), v(k("AttackRange")), v(k("AttackSpeed")), v(k("Sight")),
                    v(s.keys_json().to_string()),
                ]
            })
            .collect();
        let n = replace(db, "character_template", "INSERT INTO character_template (tid,name,character_type,race,gender,class,level,con,str,intel,dex,cha,luk,wis,movement,movement_fast,hp,mp,sp,attack_point,magic_attack,ar,dr,base_exp,min_damage,max_damage,attack_range,attack_speed,sight,raw) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)", rows).await?;
        println!("✓ character_template : {n}");
        bilan.add("character_template", n, 0, "client (règles, pas de table EP8)");
    }

    // ---------------------------------------------------------------- characterdatatable.txt (EP8) + noms du client
    {
        let m = ep8::merge_by_key(&server.read("characterdatatable.txt")?, &src.read("CharacterDataTable.txt")?, "TID", &["Name"], &[]);
        let (header, rows) = parse_tsv(&m.text);
        let out: Vec<Vec<Value>> = rows
            .iter()
            .filter(|r| r.first().is_some_and(|c| is_uint(c.trim())))
            .map(|r| {
                let mut o = Map::new();
                for (i, h) in header.iter().enumerate() {
                    if let Some(c) = r.get(i).filter(|c| !c.is_empty()) {
                        o.insert(h.clone(), json!(c));
                    }
                }
                vec![v(r[0].trim().parse::<u32>().unwrap()), v(r.get(1).cloned().unwrap_or_default()), v(serde_json::Value::Object(o).to_string())]
            })
            .collect();
        let n = replace(db, "character_data_table", "INSERT INTO character_data_table (tid,name,data) VALUES (?,?,?)", out).await?;
        println!("✓ character_data_table : {n} ({} modèle(s) d'Archonia écarté(s))", m.dropped);
        bilan.add("character_data_table", n, m.dropped, format!("{} modèle(s) EP8 sans nom du client", m.ep8_only));
    }

    // ---------------------------------------------------------------- levelupexp : Webzen (1–121), sinon EP8 (1–100) + client
    if let Some(w) = webzen {
        let out: Vec<Vec<Value>> = webzen::level_exp(&w.text("levelupexp.txt")?).into_iter().map(|(l, x)| vec![v(l), v(x)]).collect();
        let above = out.iter().filter(|r| matches!(r[1], Value::UInt(x) if x > u32::MAX as u64)).count();
        let n = replace(db, "level_exp", "INSERT INTO level_exp (level,exp) VALUES (?,?)", out).await?;
        println!("✓ level_exp : {n} (Webzen, {above} niveau(x) au-delà de 2³²)");
        bilan.add("level_exp", n, 0, format!("Webzen 1–{n}, {above} au-delà de 2³²"));
    } else {
        let (text, from_ep8, from_client) = ep8::merge_level_exp(&server.read("levelupexp.ini")?, &src.read("LevelUpExp.txt")?);
        let (_, rows) = parse_tsv(&text);
        let out: Vec<Vec<Value>> = rows
            .iter()
            .filter(|r| r.first().is_some_and(|c| is_uint(c.trim())))
            .map(|r| vec![v(r[0].trim().parse::<u32>().unwrap()), v(r.get(1).and_then(|e| e.trim().parse::<u64>().ok()).unwrap_or(0))])
            .collect();
        let n = replace(db, "level_exp", "INSERT INTO level_exp (level,exp) VALUES (?,?)", out).await?;
        println!("✓ level_exp : {n} ({from_ep8} EP8, {from_client} du client au-delà)");
        bilan.add("level_exp", n, 0, format!("{from_ep8} niveaux EP8, {from_client} du client (101+)"));
    }

    // ---------------------------------------------------------------- growupfactor (EP8) + modèles absents (client)
    {
        let (text, ep8_models, client_models) = ep8::merge_growup(&server.read("growupfactor.ini")?, &src.read("GrowUpFactor.txt")?);
        let mut out: Vec<Vec<Value>> = Vec::new();
        let mut tid: Option<f64> = None;
        for line in super::lines(&text) {
            let cells: Vec<&str> = line.split('\t').map(str::trim).collect();
            if cells[0].is_empty() {
                continue;
            }
            if is_uint(cells[0]) && cells[1..].iter().all(|c| c.is_empty()) {
                tid = Some(js_number(cells[0], 0.0));
                continue;
            }
            let Some(t) = tid else { continue };
            if cells[0] == "LV" || !is_uint(cells[0]) {
                continue;
            }
            // LV STR Dex CON WIS INT CHA HP MP SP AC AR DR FIRE WATER EARTH AIR MAGIC MinDmg MaxDmg
            let mut row = vec![v(t)];
            row.extend((0..20).map(|i| v(num(cells.get(i).copied()))));
            out.push(row);
        }
        let n = replace(db, "growup_factor", "INSERT INTO growup_factor (template_id,level,str,dex,con,wis,intel,cha,hp,mp,sp,ac,ar,dr,res_fire,res_water,res_earth,res_air,res_magic,min_damage,max_damage) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)", out).await?;
        println!("✓ growup_factor : {n} ({ep8_models} modèle(s) EP8, croissance du client gardée pour {client_models:?})");
        bilan.add("growup_factor", n, 0, format!("{ep8_models} modèles EP8 ; client : {client_models:?}"));
    }

    // ---------------------------------------------------------------- logincharpos.ini
    {
        let out: Vec<Vec<Value>> = parse_ini(&src.read("logincharpos.ini")?)
            .iter()
            .filter(|s| is_uint(&s.id))
            .map(|s| {
                let p: Vec<f64> = s.first("Position").unwrap_or("0,0,0").split(',').map(|x| js_number(x, 0.0)).collect();
                let g = |i: usize| p.get(i).copied().unwrap_or(0.0);
                vec![v(s.id.parse::<u32>().unwrap()), v(s.first("Race").unwrap_or("").to_string()), v(g(0)), v(g(1)), v(g(2)), v(num(s.first("DegreeX"))), v(num(s.first("DegreeY")))]
            })
            .collect();
        let n = replace(db, "login_char_pos", "INSERT INTO login_char_pos (idx,race,pos_x,pos_y,pos_z,degree_x,degree_y) VALUES (?,?,?,?,?,?,?)", out).await?;
        println!("✓ login_char_pos : {n}");
    }

    // ---------------------------------------------------------------- itemtemplateentry.ini (visuels des objets EP8)
    if src.exists("itemtemplateentry.ini") {
        let all = parse_ini(&src.read("itemtemplateentry.ini")?);
        let out: Vec<Vec<Value>> = all
            .iter()
            .filter(|s| is_uint(&s.id) && s.id.parse::<u32>().is_ok_and(|t| sets.items.contains(&t)))
            .map(|s| vec![v(s.id.parse::<u32>().unwrap()), v(s.first("0").unwrap_or("").to_string()), s.first("1").map(|f| v(f.to_string())).unwrap_or(Value::NULL), v(s.keys_json().to_string())])
            .collect();
        let dropped = all.iter().filter(|s| is_uint(&s.id)).count() - out.len();
        let n = replace(db, "item_template", "INSERT INTO item_template (tid,name,file,raw) VALUES (?,?,?,?)", out).await?;
        println!("✓ item_template : {n}");
        bilan.add("item_template", n, dropped, "visuels du client, objets EP8");
    }

    // ---------------------------------------------------------------- skilltemplate.ini (EP8) + noms et icônes du client
    let (template_text, kept, dropped, renamed) = ep8::merge_skill_template(&server.read("skilltemplate.ini")?, &src.read("SKILLTEMPLATE.ini")?);
    {
        let out: Vec<Vec<Value>> = parse_ini(&template_text)
            .iter()
            .filter(|s| is_uint(&s.id))
            .map(|s| vec![v(s.id.parse::<u32>().unwrap()), v(s.first("1").or(s.first("Name")).unwrap_or("").to_string()), v(s.keys_json().to_string())])
            .collect();
        let n = replace(db, "skill_template", "INSERT INTO skill_template (tid,name,raw) VALUES (?,?,?)", out).await?;
        println!("✓ skill_template : {n} ({dropped} compétence(s) d'Archonia écartée(s) ; nom différent dans la table EP8 : {renamed:?})");
        bilan.add("skill_template", kept, dropped, format!("noms différents (jointure par le nom EP8) : {renamed:?}"));
    }

    // ---------------------------------------------------------------- skillspec / skillconst / skillconst2 (EP8)
    // Jointure nom → TID par le modèle EP8 : ses noms sont ceux des tables EP8 (930 « <Battle>Skill Upgrade »).
    {
        let tids = skill_tids(&server.read("skilltemplate.ini")?);
        let (specs, missing_spec) = parse_skill_specs(&server.read("skillspec.txt")?, &tids);
        let (mut levels, missing_const) = parse_skill_levels(&server.read("skillconst.txt")?, &tids);
        if server.exists("skillconst2.txt") {
            let (more, _) = parse_skill_levels(&server.read("skillconst2.txt")?, &tids);
            println!("✓ skillconst2.txt : {} niveau(x) complété(s)", merge_skill_levels(&mut levels, more));
        }
        // Lignes du client écartées : compétences et niveaux qui n'existent pas dans les tables EP8.
        let client_tids = skill_tids(&src.read("SKILLTEMPLATE.ini")?);
        let ep8_specs: std::collections::HashSet<u32> = specs.iter().map(|s| s.0).collect();
        let ep8_levels: std::collections::HashSet<(u32, u32)> = levels.iter().map(|l| (l.0, l.1)).collect();
        let (client_specs, _) = parse_skill_specs(&src.read("SKILL_SPEC.txt")?, &client_tids);
        let (client_levels, _) = parse_skill_levels(&src.read("SKILL_CONST.txt")?, &client_tids);
        let spec_dropped = client_specs.iter().filter(|s| !ep8_specs.contains(&s.0)).count();
        let level_dropped = client_levels.iter().filter(|l| !ep8_levels.contains(&(l.0, l.1))).count();
        let out: Vec<Vec<Value>> = specs.into_iter().map(|(tid, name, spec)| vec![v(tid), v(name), v(spec.to_string())]).collect();
        let n = replace(db, "skill_spec", "INSERT INTO skill_spec (tid,name,spec) VALUES (?,?,?)", out).await?;
        println!("✓ skill_spec : {n} ({missing_spec} nom(s) sans modèle)");
        bilan.add("skill_spec", n, spec_dropped, format!("{missing_spec} nom(s) EP8 sans modèle"));
        let out: Vec<Vec<Value>> = levels.into_iter().map(|(tid, level, consts)| vec![v(tid), v(level), v(consts.to_string())]).collect();
        let n = replace(db, "skill_level", "INSERT INTO skill_level (tid,level,consts) VALUES (?,?,?)", out).await?;
        println!("✓ skill_level : {n} ({missing_const} nom(s) sans modèle)");
        bilan.add("skill_level", n, level_dropped, "niveaux (+ skillconst2)");
    }

    // ---------------------------------------------------------------- SkillMastery_High.txt, SkillMastery_Heroic.txt
    // Webzen (`--webzen`) : skillmastery_high.txt et skillmastery_heroic.txt d'origine (un arbre héroïque par classe).
    // Le fichier lu est gardé dans client_table pour `export-client-tables`.
    if webzen.is_some() || src.exists("SkillMastery_High.txt") || src.exists("SkillMastery_Heroic.txt") {
        let mut out: Vec<Vec<Value>> = Vec::new();
        let mut dropped = 0;
        for (tree, file) in [(1, "SkillMastery_High.txt"), (2, "SkillMastery_Heroic.txt")] {
            let text = match webzen {
                Some(w) if w.exists(file) => w.text(file)?,
                Some(_) => continue,
                None if src.exists(file) => src.read(file)?,
                None => continue,
            };
            for m in parse_masteries(&text, tree == 2) {
                let missing = std::iter::once(m.skill).chain(m.requires.iter().map(|r| r.0)).find(|s| !sets.skills.contains(s));
                if let Some(s) = missing {
                    dropped += 1;
                    bilan.details.push(format!("maîtrise {file} {} (classe {}) : compétence {s} hors EP8", m.skill, m.class));
                    continue;
                }
                out.push(vec![v(m.class), v(m.skill), v(tree), v(json!(m.requires).to_string()), v(json!(m.class_points).to_string()), v(m.total)]);
            }
            store_text(db, file, &text).await?;
        }
        let n = replace(db, "skill_mastery", "INSERT IGNORE INTO skill_mastery (class_tid,skill_tid,tree,requires,class_points,total_points) VALUES (?,?,?,?,?,?)", out).await?;
        println!("✓ skill_mastery : {n} ({dropped} écartée(s))");
        bilan.add("skill_mastery", n, dropped, if webzen.is_some() { "Webzen, compétences EP8" } else { "client, compétences EP8" });
    }

    // ---------------------------------------------------------------- TipText.txt (astuces du bandeau)
    // Webzen (`--webzen`) : tiptext.txt d'origine. Celui d'Archonia annonce son serveur (taux, Discord, réseaux sociaux,
    // évènements) : l'export le remplace par celui-ci, gardé tel quel dans client_table.
    if let Some(w) = webzen.filter(|w| w.exists("tiptext.txt")) {
        let text = w.text("tiptext.txt")?;
        let tips = text.lines().skip(1).filter(|l| !l.trim().is_empty()).count();
        store_text(db, "TipText.txt", &text).await?;
        bilan.add("astuces (TipText.txt)", tips, 0, "Webzen");
    }

    // ---------------------------------------------------------------- Product*.txt (production)
    // Skill_Product.txt (ancien système, noms en GBK) et les colonnes Product_* de CharacterDataTable (vides) ne
    // servent pas.
    if src.exists("productcompose.txt") && src.exists("SKILLTEMPLATE.ini") {
        let tids = skill_tids(&src.read("SKILLTEMPLATE.ini")?);
        let item = |t: u32| sets.items.contains(&t);
        let mut dropped = 0;
        if src.exists("productcategory.txt") {
            let mut missing = 0;
            let out: Vec<Vec<Value>> = parse_product_categories(&src.read("productcategory.txt")?)
                .into_iter()
                .filter_map(|(category, skill, price, level, npc)| {
                    let Some(&tid) = tids.get(&skill).filter(|t| sets.skills.contains(t)) else {
                        missing += 1;
                        return None;
                    };
                    Some(vec![v(category), v(tid), v(skill), v(price), v(level), v(npc)])
                })
                .collect();
            let n = replace(db, "product_category", "INSERT IGNORE INTO product_category (category,skill_tid,skill_name,price,level,npc) VALUES (?,?,?,?,?,?)", out).await?;
            println!("✓ product_category : {n} ({missing} compétence(s) sans modèle EP8)");
        }
        let out: Vec<Vec<Value>> = parse_product_composes(&src.read("productcompose.txt")?)
            .into_iter()
            .filter(|c| {
                let ok = item(c.result_tid) && (c.recipe_tid == 0 || item(c.recipe_tid)) && c.materials.iter().all(|(t, _)| item(*t));
                dropped += usize::from(!ok);
                ok
            })
            .map(|c| {
                vec![
                    v(c.result_tid), v(c.category), v(c.name), v(c.title_tid), v(c.item_level), v(c.price), v(c.success_rate),
                    v(c.recipe_tid), v(c.recipe_bonus), v(json!(c.materials).to_string()),
                ]
            })
            .collect();
        let n = replace(db, "product_compose", "INSERT IGNORE INTO product_compose (result_tid,category,name,title_tid,item_level,price,success_rate,recipe_tid,recipe_bonus,materials) VALUES (?,?,?,?,?,?,?,?,?,?)", out).await?;
        println!("✓ product_compose : {n}");
        bilan.add("product_compose", n, dropped, "client, objets EP8");
        if src.exists("productexp.txt") {
            let mut missing = 0;
            let out: Vec<Vec<Value>> = parse_product_exp(&src.read("productexp.txt")?)
                .into_iter()
                .filter_map(|(skill, level, lo, hi, bonus, level_exp, total)| {
                    let Some(&tid) = tids.get(&skill).filter(|t| sets.skills.contains(t)) else {
                        missing += 1;
                        return None;
                    };
                    Some(vec![v(tid), v(level), v(lo), v(hi), v(bonus), v(level_exp), v(total)])
                })
                .collect();
            let n = replace(db, "product_exp", "INSERT IGNORE INTO product_exp (skill_tid,level,exp_min,exp_max,rate_bonus,level_exp,total_exp) VALUES (?,?,?,?,?,?,?)", out).await?;
            println!("✓ product_exp : {n} ({missing} ligne(s) sans compétence EP8)");
        }
        if src.exists("productgather.txt") {
            let all = parse_product_gather(&src.read("productgather.txt")?);
            let total = all.len();
            let out: Vec<Vec<Value>> =
                all.into_iter().filter(|(t, _, s, _, _)| sets.models.contains(t) && sets.skills.contains(s)).map(|(t, c, s, r, i)| vec![v(t), v(c), v(s), v(r), v(i)]).collect();
            let dropped = total - out.len();
            let n = replace(db, "product_gather", "INSERT IGNORE INTO product_gather (monster_tid,classes,skill_tid,rate,item_set) VALUES (?,?,?,?,?)", out).await?;
            println!("✓ product_gather : {n}");
            bilan.add("product_gather", n, dropped, "client, monstres et compétences EP8");
        }
        if src.exists("productresultitem.txt") {
            let all = parse_product_results(&src.read("productresultitem.txt")?);
            let total = all.len();
            let out: Vec<Vec<Value>> = all.into_iter().filter(|r| item(r.2)).map(|(s, l, t, w)| vec![v(s), v(l), v(t), v(w)]).collect();
            let dropped = total - out.len();
            let n = replace(db, "product_result_item", "INSERT IGNORE INTO product_result_item (item_set,skill_level,item_tid,weight) VALUES (?,?,?,?)", out).await?;
            println!("✓ product_result_item : {n}");
            bilan.add("product_result_item", n, dropped, "client, objets EP8");
        }
    }

    // ---------------------------------------------------------------- options, runes, conversion, raffinage (EP8)
    // Textes entiers (ItemConvertTable : plusieurs tableaux séparés par des lignes vides) : le monde les lit au
    // chargement. Les options gardent la description du client ; le raffinage ne lit que refineryrecipetable.txt.
    {
        let m = ep8::merge_by_key(&server.read("itemoptiontable.txt")?, &src.read("itemoptiontable.txt")?, "tid", &["Description"], &[]);
        store_text(db, "itemoptiontable.txt", &m.text).await?;
        bilan.add("itemoptiontable", m.kept, m.dropped, "description du client");
        let runes = server.read("itemruneattributetable.txt")?;
        let (ep8_runes, client_runes) = (ep8::tsv_keys(&runes, "TID"), ep8::tsv_keys(&src.read("itemruneattributetable.txt")?, "TID"));
        store_text(db, "itemruneattributetable.txt", &runes).await?;
        bilan.add("itemruneattributetable", ep8_runes.len(), client_runes.difference(&ep8_runes).count(), "« AlwaysSuccess » (Archonia) absente");
        store_text(db, "ItemConvertTable.txt", &server.read("itemconverttable.txt")?).await?;
        // Boîtes de loterie et costumes (world/lottery.rs, world/avatar.rs) : tables de l'épisode 8.
        store_text(db, "itemlotterybox.txt", &server.read("itemlotterybox.txt")?).await?;
        store_text(db, "avatarset.ini", &server.read("avatarset.ini")?).await?;
        // Gacha (world/gacha.rs) : types de tirage et leur table par niveau ; le client n'a que la table des armes,
        // aux valeurs d'Archonia.
        let gacha_types = server.read("gachatypetemplate.ini")?;
        store_text(db, "gachatypetemplate.ini", &gacha_types).await?;
        let mut gacha_tables = 0;
        for name in crate::world::gacha::drop_table_names(&gacha_types) {
            store_text(db, &name, &server.read(&name)?).await?;
            gacha_tables += 1;
        }
        bilan.add("gacha (tables de tirage)", gacha_tables, 0, "tables EP8 ; GachaDropTableWeapon.txt du client écartée");
        // Boutique Cash (world/cashmall.rs) : onglets et produits ; le client n'en a pas de table.
        if server.exists("cashmall.txt") {
            store_text(db, "cashmall.txt", &server.read("cashmall.txt")?).await?;
            bilan.add("cashmall (boutique Cash)", 1, 0, "table du serveur");
        } else {
            println!("· cashmall.txt absent des tables du serveur : boutique Cash vide");
        }
        // Récompenses de niveau (world/level_reward.rs) : table du serveur seule, objets EP8.
        if server.exists("leveluprewardtable.txt") {
            let text = server.read("leveluprewardtable.txt")?;
            let (rewards, dropped) = crate::world::level_reward::LevelRewards::parse(&text, |tid| sets.items.contains(&tid));
            store_text(db, "leveluprewardtable.txt", &text).await?;
            println!("✓ leveluprewardtable : {} ligne(s), {} palier(s) ({dropped} hors EP8)", rewards.lines.len(), rewards.levels().len());
            bilan.add("leveluprewardtable", rewards.lines.len(), dropped, "table du serveur ; objets EP8");
        } else {
            println!("· leveluprewardtable.txt absent des tables du serveur : pas de récompenses de niveau");
        }
        bilan.add("ItemConvertTable", 1, 0, "table EP8 (lue par position)");
        let recipes = server.read("refineryrecipetable.txt")?;
        let ids = |text: &str| -> std::collections::HashSet<u32> { parse_tsv(text).1.iter().filter_map(|r| r.first()?.trim().parse().ok()).collect() };
        let (ep8_recipes, client_recipes) = (ids(&recipes), if src.exists("RefineryItem2.txt") { ids(&src.read("RefineryItem2.txt")?) } else { Default::default() });
        store_text(db, "refineryrecipetable.txt", &recipes).await?;
        db.world.exec("DELETE FROM client_table WHERE name = 'RefineryItem2.txt'", ()).await?;
        bilan.add("refinery (recettes)", ep8_recipes.len(), client_recipes.difference(&ep8_recipes).count(), "colonnes « Keep » (Archonia) absentes");
    }

    // ---------------------------------------------------------------- npctradelist (EP8) : boutiques communes
    let merged_shops = ep8::merge_shops(&server.read("npctradelist.txt")?, &src.read("npctradeitemlist.txt")?, &sets.shrine_items);
    let shops = &merged_shops.kept;
    let sectors = terrain_sectors(db).await;
    let on_terrain = |x: f64, z: f64| {
        let s = |c: f64| ((c - crate::world::map::WORLD_START) / crate::world::map::SECTOR_SIZE).floor() as i64;
        sectors.is_empty() || sectors.contains(&(s(x), s(z)))
    };
    // Événements de quête des PNJ de Webzen (npc.ini), par numéro.
    let webzen_npcs: Option<HashMap<String, Section>> = match webzen {
        Some(w) => Some(parse_ini(&w.text("npc.ini")?).into_iter().filter(|s| is_uint(&s.id)).map(|s| (s.id.clone(), s)).collect()),
        None => None,
    };

    // ---------------------------------------------------------------- objects/obj*.ini (EP8) : objets à quêtes
    // Objets du monde qui portent l'événement de quête (fonction 27) : leur groupe donne et reprend des quêtes comme
    // celui d'un PNJ (`world::quests`).
    let mut quest_objects: std::collections::BTreeMap<u32, (u32, [f64; 3])> = Default::default();
    for f in object_files(server)? {
        let text = Source(server.0.join("objects")).read(f.file_name().unwrap().to_str().unwrap())?;
        quest_objects.extend(parse_quest_objects(&text).into_iter().map(|(id, group, pos)| (id, (group, pos))));
    }
    let out: Vec<Vec<Value>> = quest_objects.iter().map(|(id, (group, pos))| vec![v(*id), v(*group), v(pos[0]), v(pos[1]), v(pos[2])]).collect();
    let n = replace(db, "quest_object", "INSERT INTO quest_object (object_id,quest_group,pos_x,pos_y,pos_z) VALUES (?,?,?,?,?)", out).await?;
    println!("✓ quest_object : {n} objet(s) du monde à quêtes");
    let object_groups: std::collections::HashSet<u32> = quest_objects.values().map(|(g, _)| *g).collect();

    // ---------------------------------------------------------------- questtemplate.ini (tabulé), questgroup.ini
    // Quêtes du client (pas de table EP8), sans celles qui citent un monstre ou un objet hors EP8 ; avec `--webzen`,
    // celles de Webzen (voir `webzen.rs`).
    let mut quest_groups: std::collections::HashSet<u32> = Default::default();
    if let Some(w) = webzen {
        // Traductions d'ArchCore de l'import précédent : réécrites plus bas (quêtes, groupes, titres) si `--traductions`.
        db.world.exec("DELETE FROM client_table WHERE name LIKE 'traduction/%'", ()).await?;
        let values = webzen::Table::parse(&w.bytes("fr/questtemplate.ini")?, "Tid", true);
        let english = webzen::Table::parse(&w.bytes("questtemplate.ini")?, "Tid", false);
        let groups = webzen::quest_groups(&w.bytes("fr/questgroup.ini")?, w.bytes("questgroup.ini").ok().as_deref());
        // PNJ gardés par la fusion EP8, avec leurs groupes de Webzen, et objets à quêtes des tables EP8 : qui donne et
        // qui reprend chaque quête.
        let all_groups: std::collections::HashSet<u32> = groups.iter().map(|g| g.0).collect();
        let rules = ep8::NpcRules { models: &sets.models, shops, quest_groups: &all_groups, on_terrain: &on_terrain, quest_events: webzen_npcs.as_ref() };
        let (npc_text, _) = ep8::merge_npcs(&server.read("npc.ini")?, &src.read("npc.ini")?, &rules);
        let on_npcs: std::collections::HashSet<u32> = parse_ini(&npc_text).iter().flat_map(|s| s.all("QuestGroupID")).filter_map(|g| g.trim().parse().ok()).collect();
        let (mut offered, mut returned) = (std::collections::HashSet::new(), std::collections::HashSet::new());
        for (_, _, give, confirm) in groups.iter().filter(|g| on_npcs.contains(&g.0) || object_groups.contains(&g.0)) {
            offered.extend(give.iter().copied());
            returned.extend(confirm.iter().copied());
        }
        let plan = webzen::plan_quests(&values, sets, &offered, &returned);
        let base: std::collections::BTreeMap<u32, serde_json::Value> = plan.kept.iter().map(|tid| (*tid, webzen::quest_data(&values, &english, *tid).1)).collect();
        let out: Vec<Vec<Value>> = plan
            .kept
            .iter()
            .map(|tid| {
                let (name, data) = webzen::quest_data(&values, &english, *tid);
                vec![v(*tid), v(name), v(data.to_string())]
            })
            .collect();
        let n = replace(db, "quest_template", "INSERT INTO quest_template (tid,name,data) VALUES (?,?,?)", out).await?;
        let mut reasons: std::collections::BTreeMap<String, usize> = Default::default();
        for (tid, why) in &plan.dropped {
            *reasons.entry(webzen::reason_key(why)).or_default() += 1;
            bilan.details.push(format!("quête {tid} « {} » : {why}", webzen::quest_data(&values, &english, *tid).0));
        }
        println!("✓ quest_template : {n} quête(s) de Webzen sur {} ({} écartée(s) : {reasons:?})", values.rows.len(), plan.dropped.len());
        bilan.add("quest_template", n, plan.dropped.len(), "Webzen, PNJ et objets du monde à quêtes, monstres, objets et récompenses EP8");
        let (groups, gone) = webzen::keep_groups(groups, &plan.kept);
        quest_groups = groups.iter().map(|g| g.0).collect();
        // Noms de groupes restés en coréen (nom du PNJ) : traductions d'ArchCore, pour le questgroup.ini exporté.
        for (code, rows) in traductions.into_iter().flatten() {
            let names: HashMap<u32, &str> = groups.iter().map(|g| (g.0, g.1.as_str())).collect();
            let o = super::traductions::overlay(rows, super::traductions::Kind::Group, |id, _| names.get(&id).map(|n| n.to_string()), |id, _| names.get(&id).is_some_and(|n| !webzen::has_hangul(n)));
            for s in &o.stale {
                bilan.details.push(format!("traduction {code} périmée : {s}"));
            }
            if !o.texts.is_empty() {
                store_text(db, &super::traductions::table_name("questgroup.ini", code), &serde_json::to_string(&o.texts)?).await?;
            }
        }
        // Ramassage sur les objets du monde (5ᵉ colonne) : [[TID, rang], …], pour l'export du client.
        let gathers = webzen::gather_lists(&w.bytes("fr/questgroup.ini")?, &plan.kept);
        let out: Vec<Vec<Value>> = groups
            .into_iter()
            .map(|(id, name, give, confirm)| {
                let gather = gathers.get(&id).map(|l| l.iter().map(|(t, r)| [*t, *r]).collect::<Vec<_>>()).unwrap_or_default();
                vec![v(id), v(name), v(json!(give).to_string()), v(json!(confirm).to_string()), v(json!(gather).to_string())]
            })
            .collect();
        let n = replace(db, "quest_group", "INSERT INTO quest_group (id,name,give,confirm,gather) VALUES (?,?,?,?,?)", out).await?;
        println!("✓ quest_group : {n} ({gone} groupe(s) vidé(s) retiré(s))");
        bilan.add("quest_group", n, gone, "Webzen, groupes sans quête retirés");
        // Textes des langues de Webzen : client_table (export-client-tables) et localized_text (noms, dialogue de départ).
        let localized = |lang: &std::collections::BTreeMap<u32, std::collections::BTreeMap<String, String>>, code: &str| -> Vec<(String, u32, String, String)> {
            let mut out = Vec::new();
            for (tid, cols) in lang {
                for (kind, col) in [(crate::locale::kind::QUEST_NAME, "QuestName"), (crate::locale::kind::QUEST_DESC, "Dialogue_Start")] {
                    if let Some(t) = cols.get(col) {
                        out.push((kind.to_string(), *tid, code.to_string(), t.chars().take(2048).collect()));
                    }
                }
            }
            out
        };
        let mut texts: Vec<(String, u32, String, String)> = Vec::new();
        let mut webzen_texts: HashMap<&str, std::collections::BTreeMap<u32, std::collections::BTreeMap<String, String>>> = HashMap::new();
        let mut english_left = 0;
        for (folder, code, _) in webzen::LANGUAGES {
            let file = format!("{folder}/questtemplate.ini");
            if !w.exists(&file) {
                continue;
            }
            let (lang, english) = webzen::language_texts(&webzen::Table::parse(&w.bytes(&file)?, "Tid", true), &base, code);
            texts.extend(localized(&lang, code));
            store_text(db, &format!("questtemplate.ini@{code}"), &serde_json::to_string(&lang)?).await?;
            println!("  · {code} : {} quête(s) traduite(s), {english} texte(s) resté(s) en anglais écarté(s)", lang.len());
            english_left += english;
            webzen_texts.insert(code, lang);
        }
        // Textes du client traduits par Webzen (descriptions et options des objets, infobulles des compétences, répliques
        // des PNJ, messages) : client_table, pour compléter les dossiers de langue à l'export (`textes.rs`).
        db.world.exec("DELETE FROM client_table WHERE name LIKE ?", (format!("{}%", super::textes::TABLE_PREFIX),)).await?;
        let (mut client_kept, mut client_english) = (0, 0);
        for (folder, code, _) in webzen::LANGUAGES {
            let (mut kept, mut left) = (0, 0);
            for file in super::textes::FILES {
                let (Ok(root), Ok(lang)) = (w.bytes(file), w.bytes(&format!("{folder}/{file}"))) else { continue };
                let (t, english) = super::textes::language_texts(&root, &lang, file, code);
                kept += t.values().map(|c| c.len()).sum::<usize>();
                left += english;
                if !t.is_empty() {
                    store_text(db, &super::textes::table_name(file, code), &serde_json::to_string(&t)?).await?;
                }
            }
            println!("  · {code} : {kept} texte(s) du client traduit(s) par Webzen, {left} resté(s) en anglais écarté(s)");
            (client_kept, client_english) = (client_kept + kept, client_english + left);
        }
        bilan.add("client_table (textes du client)", client_kept, client_english, "Webzen : infobulles, options, compétences, PNJ, messages (fr, de, es, pt-BR)");
        // Lignes des textes du client traduites par ArchCore (sorte « line ») : mémoire de la langue à l'export.
        for (code, rows) in traductions.into_iter().flatten() {
            let lines: std::collections::BTreeMap<&str, &str> = rows.iter().filter(|r| r.kind == super::traductions::Kind::Line).map(|r| (r.origin.as_str(), r.text.as_str())).collect();
            if lines.is_empty() {
                continue;
            }
            let bad: Vec<&&str> = lines.iter().filter(|(o, t)| !super::textes::numbers_match(o, t)).map(|(o, _)| o).collect();
            for o in &bad {
                bilan.details.push(format!("ligne traduite {code} écartée (nombres différents) : {o}"));
            }
            store_text(db, &super::textes::lines_name(code), &serde_json::to_string(&lines)?).await?;
            println!("  · lignes d'ArchCore {code} : {} ligne(s) des textes du client, {} aux nombres différents", lines.len(), bad.len());
            bilan.add(&format!("traductions {code} (textes du client)"), lines.len() - bad.len(), bad.len(), "ArchCore, lignes que la langue n'a pas");
        }
        // Traductions d'ArchCore (`--traductions`) : cellules que la langue n'a pas, texte d'origine inchangé. Anglais :
        // cellules que le client anglais de Webzen n'a pas (quêtes restées en coréen ou venues du dossier fr/).
        let mut translated: Vec<(String, u32, String, String)> = Vec::new();
        for (code, rows) in traductions.into_iter().flatten() {
            use super::traductions::{overlay, table_name, Kind};
            let current = |tid: u32, col: &str| base.get(&tid).and_then(|d| d.get(col)).and_then(|v| v.as_str()).map(str::to_string);
            let own = |tid: u32, col: &str| match webzen_texts.get(code.as_str()) {
                Some(lang) => lang.get(&tid).is_some_and(|c| c.contains_key(col)),
                None => code == crate::locale::ORIGINAL_LANGUAGE && !english.get(tid, col).is_empty() && !webzen::has_hangul(english.get(tid, col)),
            };
            let o = overlay(rows, Kind::Quest, current, own);
            for s in &o.stale {
                bilan.details.push(format!("traduction {code} périmée : {s}"));
            }
            if !o.texts.is_empty() {
                store_text(db, &table_name("questtemplate.ini", code), &serde_json::to_string(&o.texts)?).await?;
            }
            translated.extend(localized(&o.texts, code));
            let cells: usize = o.texts.values().map(|c| c.len()).sum();
            println!("  · traductions d'ArchCore {code} : {cells} texte(s) de {} quête(s) ({} périmé(s), {} déjà dans la langue)", o.texts.len(), o.stale.len(), o.kept_original);
            bilan.add(&format!("traductions {code} (quêtes)"), cells, o.stale.len() + o.kept_original, "ArchCore, textes que la langue n'a pas");
        }
        let mut tx = db.world.begin().await?;
        tx.query_drop(format!("DELETE FROM localized_text WHERE source IN ('webzen', '{}')", super::traductions::SOURCE)).await?;
        for chunk in texts.chunks(500) {
            tx.exec_batch("INSERT INTO localized_text (kind,ref_id,lang,text,source) VALUES (?,?,?,?,'webzen') ON DUPLICATE KEY UPDATE kind = kind", chunk.to_vec()).await?;
        }
        // Après Webzen, et sans remplacer une ligne existante (saisie à la main, `i18n db`, Webzen).
        for chunk in translated.chunks(500) {
            let rows: Vec<Vec<Value>> = chunk.iter().map(|(k, t, l, x)| vec![v(k.as_str()), v(*t), v(l.as_str()), v(x.as_str()), v(super::traductions::SOURCE)]).collect();
            tx.exec_batch("INSERT INTO localized_text (kind,ref_id,lang,text,source) VALUES (?,?,?,?,?) ON DUPLICATE KEY UPDATE kind = kind", rows).await?;
        }
        tx.commit().await?;
        bilan.add("localized_text (quêtes)", texts.len(), english_left, "Webzen : fr, de, es, pt-BR (textes restés en coréen ou en anglais écartés)");
        if traductions.is_some() {
            bilan.add("localized_text (traductions)", translated.len(), 0, "ArchCore : noms et dialogues de départ que la langue n'a pas");
        }
    } else if src.exists("questtemplate.ini") {
        let (text, removed) = ep8::filter_quests(&src.read("questtemplate.ini")?, sets);
        let quests = parse_quests(&text);
        let out: Vec<Vec<Value>> = quests.into_iter().map(|(tid, name, data)| vec![v(tid), v(name), v(data.to_string())]).collect();
        let n = replace(db, "quest_template", "INSERT INTO quest_template (tid,name,data) VALUES (?,?,?)", out).await?;
        println!("✓ quest_template : {n} ({} quête(s) hors EP8 retirée(s) : {removed:?})", removed.len());
        bilan.add("quest_template", n, removed.len(), "client, TID hors EP8 retirés");
        if src.exists("questgroup.ini") {
            let (groups, gone) = ep8::filter_quest_groups(&src.read("questgroup.ini")?, &removed);
            let rows = parse_quest_groups(&groups);
            quest_groups = rows.iter().map(|g| g.0).collect();
            let out: Vec<Vec<Value>> = rows.into_iter().map(|(id, name, give, confirm)| vec![v(id), v(name), v(json!(give).to_string()), v(json!(confirm).to_string())]).collect();
            let n = replace(db, "quest_group", "INSERT INTO quest_group (id,name,give,confirm) VALUES (?,?,?,?)", out).await?;
            println!("✓ quest_group : {n} ({} groupe(s) vidé(s) retiré(s))", gone.len());
            bilan.add("quest_group", n, gone.len(), "groupes sans quête retirés");
        }
    }

    // ---------------------------------------------------------------- mobdialog.txt (répliques des monstres)
    // Table du serveur d'origine livrée avec les clients (world/mob_dialog.rs) : texte anglais d'Archonia, réduit aux
    // groupes de la table de Webzen (EP8 ; zones de départ, animaux des villes et purgatoire d'Archonia écartés).
    // Traductions d'ArchCore (sorte « mob ») dans localized_text, après le bloc des quêtes qui vide leur source.
    {
        use crate::world::mob_dialog as md;
        db.world.exec("DELETE FROM localized_text WHERE kind = ?", (md::KIND,)).await?;
        if src.exists(md::TABLE) {
            let text = src.read(md::TABLE)?;
            let (text, dropped) = match webzen.filter(|w| w.exists(md::TABLE)) {
                Some(w) => md::keep_groups(&text, &md::group_ids(&w.text(md::TABLE)?)),
                None => (text, Vec::new()),
            };
            store_text(db, md::TABLE, &text).await?;
            let d = md::MobDialogs::new(md::parse(&text));
            let gone: Vec<String> = dropped.iter().map(|(id, name)| format!("{id} {name}")).collect();
            println!("✓ mobdialog : {} groupe(s), {} monstre(s), {} réplique(s) ; {} groupe(s) absent(s) de la table de Webzen écarté(s) {gone:?}", d.groups.len(), d.monster_count(), d.line_count(), gone.len());
            let why = if webzen.is_some() { "client d'Archonia, groupes de la table de Webzen (EP8)" } else { "client (sans --webzen : table entière)" };
            bilan.add("mobdialog", d.groups.len(), dropped.len(), why);
            // Réplique → (moment, texte anglais), pour reconnaître les traductions encore à jour.
            let mut lines: HashMap<u32, (&str, &str)> = HashMap::new();
            for g in &d.groups {
                for m in md::Moment::ALL {
                    for l in g.lines(m) {
                        lines.insert(l.id, (m.key(), l.text.as_str()));
                    }
                }
            }
            let mut rows: Vec<Vec<Value>> = Vec::new();
            for (code, tr) in traductions.into_iter().flatten() {
                let current = |id: u32, field: &str| lines.get(&id).filter(|(k, _)| *k == field).map(|(_, t)| t.to_string());
                let o = super::traductions::overlay(tr, super::traductions::Kind::Mob, current, |_, _| false);
                for s in &o.stale {
                    bilan.details.push(format!("traduction {code} périmée : {s}"));
                }
                for (id, cells) in &o.texts {
                    for t in cells.values() {
                        rows.push(vec![v(md::KIND), v(*id), v(code.as_str()), v(t.as_str()), v(super::traductions::SOURCE)]);
                    }
                }
                if !o.texts.is_empty() || !o.stale.is_empty() {
                    println!("  · traductions d'ArchCore {code} : {} réplique(s) ({} périmée(s))", o.texts.len(), o.stale.len());
                    bilan.add(&format!("traductions {code} (répliques)"), o.texts.len(), o.stale.len(), "ArchCore, répliques des monstres");
                }
            }
            let mut tx = db.world.begin().await?;
            for chunk in rows.chunks(500) {
                tx.exec_batch("INSERT INTO localized_text (kind,ref_id,lang,text,source) VALUES (?,?,?,?,?) ON DUPLICATE KEY UPDATE text = VALUES(text)", chunk.to_vec()).await?;
            }
            tx.commit().await?;
        } else {
            println!("· {} absent du client", md::TABLE);
        }
    }

    // ---------------------------------------------------------------- npc.ini (fusion EP8 + client ; quêtes de Webzen)
    {
        let rules = ep8::NpcRules { models: &sets.models, shops, quest_groups: &quest_groups, on_terrain: &on_terrain, quest_events: webzen_npcs.as_ref() };
        let (text, st) = ep8::merge_npcs(&server.read("npc.ini")?, &src.read("npc.ini")?, &rules);
        let out: Vec<Vec<Value>> = parse_ini(&text)
            .iter()
            .filter(|s| is_uint(&s.id) && s.first("TID").is_some_and(|t| !t.is_empty()) && s.first("Position").is_some_and(|p| !p.is_empty()))
            .map(|s| {
                let p: Vec<f64> = s.first("Position").unwrap().split(',').map(|x| js_number(x, 0.0)).collect();
                let d: Vec<f64> = s.first("Degree").unwrap_or("0,0").split(',').map(|x| js_number(x, 0.0)).collect();
                let g = |a: &Vec<f64>, i: usize| a.get(i).copied().unwrap_or(0.0);
                vec![
                    v(s.id.parse::<u32>().unwrap()),
                    v(num(s.first("TID"))),
                    v(s.first("Name").unwrap_or("").to_string()),
                    v(g(&p, 0)), v(g(&p, 1)), v(g(&p, 2)), v(g(&d, 0)), v(g(&d, 1)),
                    v(serde_json::to_string(&s.order).unwrap()),
                ]
            })
            .collect();
        let n = replace(db, "npc_spawn", "INSERT INTO npc_spawn (id,tid,name,pos_x,pos_y,pos_z,degree_x,degree_y,raw) VALUES (?,?,?,?,?,?,?,?,?)", out).await?;
        println!(
            "✓ npc_spawn : {n} ({} du client seul, {} de la table EP8 seule, {} au modèle hors EP8 écartés ; {} gardent la position du client, {} la boutique du client ; {} événement(s) de quête et {} de réparation ou d'avis de recherche du client ; {} PNJ du client sans équivalent EP8 au même numéro gardés)",
            st.client_only, st.ep8_only, st.bad_model, st.client_position, st.client_shop, st.quest_events, st.client_repair, st.client_kept
        );
        bilan.add(
            "npc_spawn",
            n,
            st.client_only + st.ep8_only + st.bad_model,
            format!("{} client seul, {} EP8 seul, {} modèle hors EP8 ; {} position client ; {} sans équivalent EP8 gardés", st.client_only, st.ep8_only, st.bad_model, st.client_position, st.client_kept),
        );
    }

    // ---------------------------------------------------------------- regiontemplate.ini, objects/obj*.ini (EP8)
    {
        let region_text = server.read("regiontemplate.ini")?;
        store_text(db, "RegionTemplate.ini", &region_text).await?;
        let regions = parse_regions(&region_text);
        let client_regions = parse_regions(&src.read("RegionTemplate.ini")?);
        let by_name: std::collections::HashMap<&str, u32> = regions.iter().map(|r| (r.1.as_str(), r.0)).collect();
        let mut points = Vec::new();
        let mut siege_points = Vec::new();
        let objects = Source(server.0.join("objects"));
        let files = object_files(server)?;
        let client_files = std::fs::read_dir(&src.0)?.filter_map(|e| e.ok()?.file_name().into_string().ok()).filter(|n| n.starts_with("obj") && n.ends_with(".ini") && n != "objecttemplate.ini").count();
        let mut portals: std::collections::BTreeMap<u32, (String, [f64; 3])> = std::collections::BTreeMap::new();
        let mut spheres: std::collections::BTreeMap<u32, [f64; 3]> = std::collections::BTreeMap::new();
        let mut gachas: std::collections::BTreeMap<u32, (u32, [f64; 3])> = std::collections::BTreeMap::new();
        for f in &files {
            let file = f.file_name().unwrap().to_str().unwrap();
            let text = objects.read(file)?;
            let mut ranks: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
            for b in parse_bindings(&text).into_iter().filter(|b| b.binding_type == 1) {
                // Clé stable : fichier, objet et rang de l'événement dans l'objet.
                let rank = ranks.entry(b.object.clone()).or_insert(0);
                *rank += 1;
                let key = format!("{file}#{}#{rank}", b.object);
                if let Some(&region) = by_name.get(b.town.as_str()) {
                    points.push((region, key, b));
                }
            }
            // Points des sièges (types 3 à 7), à part : ils ne servent qu'aux résurrections de siège (world/siege).
            let mut siege_ranks: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
            for b in parse_bindings(&text).into_iter().filter(|b| (3..=7).contains(&b.binding_type)) {
                let rank = siege_ranks.entry(b.object.clone()).or_insert(0);
                *rank += 1;
                let key = format!("{file}#{}#s{rank}", b.object);
                if let Some(&region) = by_name.get(b.town.as_str()) {
                    siege_points.push((region, key, b));
                }
            }
            for (object, point, pos) in parse_portals(&text) {
                portals.insert(object, (point, pos));
            }
            spheres.extend(parse_refinery_objects(&text));
            gachas.extend(parse_gacha_objects(&text).into_iter().map(|(id, kind, pos)| (id, (kind, pos))));
        }
        let out: Vec<Vec<Value>> = siege_points
            .iter()
            .enumerate()
            .map(|(i, (region, key, b))| vec![v(i as u32 + 1), v(key.clone()), v(*region), v(b.name.clone()), v(b.binding_type), v(b.pos[0]), v(b.pos[1]), v(b.pos[2])])
            .collect();
        let k = replace(db, "siege_binding", "INSERT INTO siege_binding (id,stable_key,region_id,name,binding_type,pos_x,pos_y,pos_z) VALUES (?,?,?,?,?,?,?,?)", out).await?;
        println!("✓ siege_binding : {k}");
        // ------------------------------------------------------------ SiegeWar.txt, SiegeWarObject.txt (guerres de siège, client)
        if src.exists("SiegeWar.txt") {
            let rows = parse_siege_war(&src.read_utf8_or_korean("SiegeWar.txt")?);
            let region = |name: &str| by_name.get(name).copied().unwrap_or(0);
            let out: Vec<Vec<Value>> = rows
                .iter()
                .map(|r| {
                    // Compétence de gravure hors EP8 : aucune.
                    let stamp = if r.stamp_skill_tid > 0 && sets.skills.contains(&(r.stamp_skill_tid as u32)) { r.stamp_skill_tid } else { 0 };
                    vec![
                        v(r.id), v(r.name.clone()), v(region(&r.regions.0)), v(region(&r.regions.1)), v(r.playing_ms), v(r.eye_open_ms), v(r.stamping_ms),
                        v(r.declare_hours), v(r.select_hours), v(r.interval_days), v(r.begin_hour), v(stamp), v(r.stamp_skill_level), v(r.disabled as u8),
                    ]
                })
                .collect();
            let unknown = rows.iter().filter(|r| region(&r.regions.0) == 0).count();
            let n = replace(
                db,
                "siege_war",
                "INSERT INTO siege_war (id,name,castle_region,outskirts_region,playing_ms,eye_open_ms,stamping_ms,declare_hours,select_hours,interval_days,begin_hour,stamp_skill_tid,stamp_skill_level,disabled) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                out,
            )
            .await?;
            println!("✓ siege_war : {n} ({unknown} sans région connue)");
        }
        let siege_objects = ["siegewarobject.txt", "SiegeWarObject.txt"].into_iter().find(|f| src.exists(f));
        if let Some(file) = siege_objects {
            let out: Vec<Vec<Value>> = parse_siege_war_objects(&src.read(file)?)
                .into_iter()
                .map(|(t, d, count, cost, minutes, items)| {
                    let items: Vec<[i64; 2]> = items.iter().filter(|(a, _)| sets.items.contains(&(*a as u32))).map(|(a, b)| [*a, *b]).collect();
                    vec![v(t), v(d), v(count), v(cost), v(minutes), v(serde_json::to_string(&items).unwrap())]
                })
                .collect();
            let n = replace(db, "siege_war_object", "INSERT INTO siege_war_object (type,description,repair_count,repair_cost,repair_minutes,items) VALUES (?,?,?,?,?,?)", out).await?;
            println!("✓ siege_war_object : {n}");
        }
        // Niveaux d'entrée (étages de la Battle Square).
        let levels: std::collections::HashMap<u32, (i64, i64)> = parse_region_levels(&region_text).into_iter().map(|(r, a, b)| (r, (a, b))).collect();
        // Règles : invocations, `/go`, groupes, entrée en jeu, objets réservés, point de résurrection propre.
        let rules: std::collections::HashMap<u32, (u32, i64, f64, f64)> = parse_region_rules(&region_text).into_iter().map(|(r, b, s, x, z)| (r, (b, s, x, z))).collect();
        let out: Vec<Vec<Value>> = regions
            .iter()
            .map(|r| {
                let (min, limit) = levels.get(&r.0).copied().unwrap_or((0, 0));
                let (bits, section, x, z) = rules.get(&r.0).copied().unwrap_or((0, 0, 0.0, 0.0));
                vec![v(r.0), v(r.1.clone()), v(r.2), v(r.3), v((r.3 >> 2) & 3), v(min), v(limit), v(bits), v(section), v(x), v(z)]
            })
            .collect();
        let n = replace(
            db,
            "region_template",
            "INSERT INTO region_template (id,name,parent_id,type_bits,safety,level_min,level_limit,disabled,item_section,resurrection_x,resurrection_z) VALUES (?,?,?,?,?,?,?,?,?,?,?)",
            out,
        )
        .await?;
        let ep8_regions: std::collections::HashSet<u32> = regions.iter().map(|r| r.0).collect();
        bilan.add("region_template", n, client_regions.iter().filter(|r| !ep8_regions.contains(&r.0)).count(), "régions d'Archonia écartées");
        let out: Vec<Vec<Value>> = points
            .iter()
            .enumerate()
            .map(|(i, (region, key, b))| vec![v(i as u32 + 1), v(key.clone()), v(*region), v(b.name.clone()), v(b.pos[0]), v(b.pos[1]), v(b.pos[2]), v(b.race), v(b.class)])
            .collect();
        let m = replace(db, "resurrection_point", "INSERT INTO resurrection_point (id,stable_key,region_id,name,pos_x,pos_y,pos_z,race,class) VALUES (?,?,?,?,?,?,?,?,?)", out).await?;
        println!("✓ region_template : {n} ({} avec un niveau d'entrée, {} avec une règle) ; resurrection_point : {m} (sur {} fichier(s) obj*.ini)", levels.len(), rules.len(), files.len());
        bilan.add("obj*.ini", files.len(), client_files.saturating_sub(files.len()), format!("{m} point(s) de résurrection, {k} de siège"));

        // ------------------------------------------------------------ teleportpoint.ini (EP8, ordre du client), teleportfee.txt
        let (tp_text, tp_kept, tp_dropped, tp_ep8_only) = ep8::merge_teleport_points(&server.read("teleportpoint.ini")?, &src.read("TeleportPoint.ini")?);
        store_text(db, "TeleportPoint.ini", &tp_text).await?;
        let points = parse_teleport_points(&tp_text);
        let names: std::collections::HashSet<&str> = points.iter().map(|p| p.name.as_str()).collect();
        // Numéro d'un point : son rang dans le fichier du client, à partir de 1 (comme au chargement du client).
        let out: Vec<Vec<Value>> = points
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let list = |l: &Vec<String>| serde_json::to_string(l).unwrap();
                vec![
                    v(i as i64 + 1),
                    v(p.name.clone()), v(p.target_type), v(p.pos[0]), v(p.pos[1]), v(p.pos[2]), v(p.radius_min), v(p.radius_max),
                    v(p.region_type), v(p.special_type), v(p.use_type), v(list(&p.groups)), v(list(&p.target_groups)),
                ]
            })
            .collect();
        let n = replace(db, "teleport_point", "INSERT INTO teleport_point (point_id,name,target_type,pos_x,pos_y,pos_z,radius_min,radius_max,region_type,special_type,use_type,point_groups,target_groups) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)", out).await?;
        bilan.add("teleport_point", tp_kept, tp_dropped + tp_ep8_only, format!("{tp_ep8_only} point(s) propre(s) à la table EP8 non importé(s)"));
        let out: Vec<Vec<Value>> = spheres.iter().map(|(id, pos)| vec![v(*id), v(pos[0]), v(pos[1]), v(pos[2])]).collect();
        let s = replace(db, "refinery_object", "INSERT INTO refinery_object (object_id,pos_x,pos_y,pos_z) VALUES (?,?,?,?)", out).await?;
        println!("✓ refinery_object : {s} sphère(s) d'alchimie");
        let out: Vec<Vec<Value>> = gachas.iter().map(|(id, (kind, pos))| vec![v(*id), v(*kind), v(pos[0]), v(pos[1]), v(pos[2])]).collect();
        let g = replace(db, "gacha_object", "INSERT INTO gacha_object (object_id,gacha_type,pos_x,pos_y,pos_z) VALUES (?,?,?,?,?)", out).await?;
        println!("✓ gacha_object : {g} socle(s) de gacha");
        // Portails vers un point gardé seulement.
        let out: Vec<Vec<Value>> = portals.iter().filter(|(_, (point, _))| names.contains(point.as_str())).map(|(id, (point, pos))| vec![v(*id), v(point.clone()), v(pos[0]), v(pos[1]), v(pos[2])]).collect();
        let m = replace(db, "teleport_object", "INSERT INTO teleport_object (object_id,point,pos_x,pos_y,pos_z) VALUES (?,?,?,?,?)", out).await?;
        let fees = parse_teleport_fees(&server.read("teleportfee.txt")?);
        let out: Vec<Vec<Value>> = fees.into_iter().filter(|(a, b, _)| names.contains(a.as_str()) && names.contains(b.as_str())).map(|(a, b, fee)| vec![v(a), v(b), v(fee)]).collect();
        let f = replace(db, "teleport_fee", "INSERT INTO teleport_fee (source,destination,fee) VALUES (?,?,?)", out).await?;
        println!("✓ teleport_point : {n} ; teleport_object : {m} ; teleport_fee : {f}");
    }

    // ---------------------------------------------------------------- titledatatable.txt et tables liées (titres)
    // Avec `--webzen` : titledatatable.txt et titlestringtable.txt de Webzen (2 768 titres), rangés aussi dans client_table
    // (lignes gardées) pour `export-client-tables`. Conditions ramenées aux TID de Webzen (`check::normalize`).
    if webzen.is_some() || src.exists("titledatatable.txt") {
        let (data_text, strings_text) = match webzen {
            Some(w) => (w.text("titledatatable.txt")?, w.text("titlestringtable.txt").ok()),
            None => (src.read("titledatatable.txt")?, src.exists("titlestringtable.txt").then(|| src.read("titlestringtable.txt")).transpose()?),
        };
        let categories = strings_text.as_deref().map(parse_title_categories).unwrap_or_default();
        let mut all = parse_titles(&data_text);
        for t in &mut all {
            for c in &mut t.checks {
                c.0 = crate::world::titles::check::normalize(c.0);
            }
        }
        // Titres dont un coût, une compétence ou la cible d'une condition ou d'un effet est hors EP8 : écartés.
        let (titles, out_of_ep8) = webzen::plan_titles(all, sets);
        let mut reasons: std::collections::BTreeMap<String, usize> = Default::default();
        for (tid, why) in &out_of_ep8 {
            *reasons.entry(webzen::reason_key(why)).or_default() += 1;
            bilan.details.push(format!("titre {tid} : {why}"));
        }
        if webzen.is_some() {
            let kept: std::collections::HashSet<u32> = titles.iter().map(|t| t.tid).collect();
            store_text(db, "titledatatable.txt", &webzen::filter_rows(&data_text, &kept)).await?;
            if let Some(t) = &strings_text {
                let stored = webzen::title_strings(t, &kept);
                store_text(db, "titlestringtable.txt", &stored).await?;
                // Traductions d'ArchCore des textes des titres (cellule d'origine inchangée) ; l'export garde la
                // ligne du dossier de langue du client quand il a le titre. Anglais : cellules restées en coréen.
                let cells = super::traductions::title_cells(&stored);
                for (code, rows) in traductions.into_iter().flatten() {
                    let current = |tid: u32, col: &str| cells.get(&tid)?.get(col).cloned();
                    let own = |tid: u32, col: &str| code == crate::locale::ORIGINAL_LANGUAGE && current(tid, col).is_some_and(|c| !webzen::has_hangul(&c));
                    let o = super::traductions::overlay(rows, super::traductions::Kind::Title, current, own);
                    for s in &o.stale {
                        bilan.details.push(format!("traduction {code} périmée : {s}"));
                    }
                    if !o.texts.is_empty() {
                        store_text(db, &super::traductions::table_name("titlestringtable.txt", code), &serde_json::to_string(&o.texts)?).await?;
                    }
                    let n: usize = o.texts.values().map(|c| c.len()).sum();
                    println!("  · traductions d'ArchCore {code} : {n} texte(s) de {} titre(s) ({} périmé(s))", o.texts.len(), o.stale.len());
                    bilan.add(&format!("traductions {code} (titres)"), n, o.stale.len() + o.kept_original, "ArchCore, textes que la langue n'a pas");
                }
            }
        } else {
            db.world.exec("DELETE FROM client_table WHERE name IN ('titledatatable.txt', 'titlestringtable.txt')", ()).await?;
        }
        println!("  · titres écartés : {reasons:?}");
        let optional = titles.iter().filter(|t| t.optional).count();
        let json = |x: serde_json::Value| v(x.to_string());
        let out: Vec<Vec<Value>> = titles
            .iter()
            .map(|t| {
                let mut row = vec![v(t.tid), v(t.category.clone()), v(categories.get(&t.tid).copied().unwrap_or(0)), v(t.name.clone()), v(t.optional as u8)];
                row.extend(t.require.iter().map(|x| v(*x)));
                row.extend([
                    v(t.cost_geld),
                    v(t.cost_cash),
                    json(json!(t.cost_items.iter().map(|(a, b)| [*a as i64, *b]).collect::<Vec<_>>())),
                    json(json!(t.first_titles)),
                    json(json!(t.checks.iter().map(|c| [c.0, c.1, c.2]).collect::<Vec<_>>())),
                    json(json!(t.skills)),
                    json(json!(t.effects.iter().map(|e| [e.0, e.1, e.2, e.3]).collect::<Vec<_>>())),
                ]);
                row
            })
            .collect();
        let n = replace(
            db,
            "title_template",
            "INSERT INTO title_template (tid,category,category_id,name,optional,require_level,require_class,require_guild_master,require_archlord,             require_con,require_str,require_int,require_dex,require_wis,require_cha,cost_geld,cost_cash,cost_items,first_titles,checks,skills,effects)              VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            out,
        )
        .await?;
        println!("✓ title_template : {n} ({optional} réservé(s) à Title.Schola ; ajouts d'Archonia et {} titre(s) au coût, à la compétence ou à la cible hors EP8 écartés)", out_of_ep8.len());
        bilan.add("title_template", n, out_of_ep8.len(), if webzen.is_some() { "Webzen, coûts, compétences et cibles EP8" } else { "client, coûts, compétences et cibles EP8" });
    }
    if src.exists("charismatitletable.txt") {
        let out: Vec<Vec<Value>> = parse_charisma_titles(&src.read("charismatitletable.txt")?).into_iter().map(|(r, lo, hi, t)| vec![v(r), v(lo), v(hi), v(t)]).collect();
        let n = replace(db, "charisma_title", "INSERT INTO charisma_title (`rank`,charisma_min,charisma_max,title) VALUES (?,?,?,?)", out).await?;
        println!("✓ charisma_title : {n}");
    }

    // ---------------------------------------------------------------- UIBoss.xml (fenêtre des boss d'Archonia), boss EP8
    if src.exists("UIBoss.xml") {
        let (xml, removed) = ep8::filter_boss_xml(&src.read("UIBoss.xml")?, &sets.models);
        let out: Vec<Vec<Value>> = parse_boss_window(&xml).into_iter().enumerate().map(|(i, (tid, category, name))| vec![v(tid), v(i as u32), v(category), v(name)]).collect();
        let n = replace(db, "boss_window", "INSERT INTO boss_window (tid,row_order,category,name) VALUES (?,?,?,?)", out).await?;
        println!("✓ boss_window : {n} ({} boss hors EP8 retiré(s))", removed.len());
        bilan.add("boss_window", n, removed.len(), "boss d'Archonia retirés");
    }

    // ---------------------------------------------------------------- pvpskulldroptable.txt (crânes de la Battle Square)
    if src.exists("pvpskulldroptable.txt") {
        let (chances, levels) = parse_skull_table(&src.read("pvpskulldroptable.txt")?);
        let n = replace(db, "pvp_skull_chance", "INSERT INTO pvp_skull_chance (level_gap,chance) VALUES (?,?)", chances.iter().map(|(g, c)| vec![v(*g), v(*c)]).collect()).await?;
        let out = levels.iter().map(|(a, b, l)| vec![v(*a), v(*b), v(*l)]).collect();
        let m = replace(db, "pvp_skull_level", "INSERT INTO pvp_skull_level (victim_level_min,victim_level_max,skull_level) VALUES (?,?,?)", out).await?;
        println!("✓ pvp_skull_chance : {n} ; pvp_skull_level : {m}");
    }

    // ---------------------------------------------------------------- guildmaxmember.txt (taille des guildes)
    if src.exists("guildmaxmember.txt") {
        let out: Vec<Vec<Value>> = parse_guild_max_members(&src.read("guildmaxmember.txt")?).into_iter().map(|(m, g, t, c)| vec![v(m), v(g), v(t), v(c)]).collect();
        let n = replace(db, "guild_max_member", "INSERT INTO guild_max_member (max_members,gold,skull_tid,skull_count) VALUES (?,?,?,?)", out).await?;
        println!("✓ guild_max_member : {n}");
    }

    // ---------------------------------------------------------------- guildmark.txt (emblèmes de guilde)
    if src.exists("guildmark.txt") {
        let out: Vec<Vec<Value>> = parse_guild_marks(&src.read("guildmark.txt")?)
            .into_iter()
            .map(|m| vec![v(m.tid), v(m.layer), v(m.number), v(m.name), v(m.gold), v(m.skull_tid), v(m.skull_count), v(m.cash), v(m.argb)])
            .collect();
        let n = replace(db, "guild_mark", "INSERT INTO guild_mark (tid,layer,number,name,gold,skull_tid,skull_count,cash,argb) VALUES (?,?,?,?,?,?,?,?,?)", out).await?;
        println!("✓ guild_mark : {n}");
    }

    // ---------------------------------------------------------------- bankslotprice.txt (pages de banque)
    if src.exists("bankslotprice.txt") {
        let out: Vec<Vec<Value>> = parse_bank_slot_prices(&src.read("bankslotprice.txt")?).into_iter().map(|(s, p)| vec![v(s), v(p)]).collect();
        let n = replace(db, "bank_slot_price", "INSERT INTO bank_slot_price (slot,price) VALUES (?,?)", out).await?;
        println!("✓ bank_slot_price : {n}");
    }

    // ---------------------------------------------------------------- itemtransformtable.txt (bonus des potions de métamorphose)
    if let Some(file) = ["itemtransformtable.txt", "ItemTransformTable.txt"].into_iter().find(|f| src.exists(f)) {
        let all = parse_item_transform(&src.read(file)?);
        let total = all.len();
        let out: Vec<Vec<Value>> = all
            .into_iter()
            .filter(|r| sets.items.contains(&r.item_tid))
            .map(|r| vec![v(r.item_tid), v(r.tid), v(r.level), v(r.name), v(r.movement_run), v(r.atk_speed), v(r.max_hp), v(r.max_mp), v(r.defense), v(r.min_damage), v(r.max_damage)])
            .collect();
        let dropped = total - out.len();
        let n = replace(
            db,
            "item_transform",
            "INSERT INTO item_transform (item_tid,tid,level,name,movement_run,atk_speed,max_hp,max_mp,defense,min_damage,max_damage) VALUES (?,?,?,?,?,?,?,?,?,?,?)",
            out,
        )
        .await?;
        println!("✓ item_transform : {n}");
        bilan.add("item_transform", n, dropped, "client, objets EP8");
    }

    // ---------------------------------------------------------------- charactercustomizelist.txt (coiffures, visages)
    if src.exists("charactercustomizelist.txt") {
        let out: Vec<Vec<Value>> = parse_customize(&src.read("charactercustomizelist.txt")?)
            .into_iter()
            .enumerate()
            .map(|(i, r)| vec![v(i as u32), v(r.kind), v(r.number), v(r.name), v(r.case_kind), v(r.character_tid), v(r.use_level), v(r.price), v(r.price_item_tid)])
            .collect();
        let n = replace(
            db,
            "character_customize",
            "INSERT INTO character_customize (row_order,kind,number,name,case_kind,character_tid,use_level,price,price_item_tid) VALUES (?,?,?,?,?,?,?,?,?)",
            out,
        )
        .await?;
        println!("✓ character_customize : {n}");
    }

    // ---------------------------------------------------------------- itemdatatable.txt (EP8, noms du client)
    {
        let m = ep8::merge_by_key(&server.read("itemdatatable.txt")?, &src.read("itemdatatable.txt")?, "TID", &["ItemName"], &ep8::EP8_ONLY_ITEM_COLUMNS);
        let (header, rows) = parse_tsv(&m.text);
        let col = |name: &str| header.iter().position(|h| h == name);
        let (c_tid, c_name) = (col("TID"), col("ItemName"));
        // Prix chez un PNJ : or, revente, charisme et Shrine Coins de la boutique des Shrines.
        // « NPC Price » peut être fractionnaire (flèches et carreaux à 0,1) : la colonne entière `npc_price` en prend la
        // partie entière, comme le client ; le prix exact reste dans `raw`, d'où le catalogue relit les centièmes
        // (`items::price_cents`).
        let names = ["Level", "Part", "Kind", "ItemType", "Type", "NPC Price", "PC Price", "NPC Charisma Price", "NPC Shrine Coin"];
        let cols = names.map(|n| col(n));
        let c_stack = col("Stack");
        fn cell(r: &[String], c: Option<usize>) -> Option<&str> {
            c.and_then(|i| r.get(i)).map(String::as_str)
        }
        let mut out: Vec<Vec<Value>> = Vec::new();
        for r in &rows {
            let tid = js_number(cell(r, c_tid).unwrap_or(""), f64::NAN);
            if !(tid.fract() == 0.0 && tid > 0.0) {
                continue;
            }
            let name: String = cell(r, c_name).unwrap_or("").trim().chars().take(128).collect();
            let mut raw = Map::new();
            for (i, h) in header.iter().enumerate() {
                raw.insert(h.clone(), json!(r.get(i).cloned().unwrap_or_default()));
            }
            let mut row = vec![v(tid as u32), v(name)];
            row.extend(names.iter().zip(&cols).map(|(n, c)| match *n {
                "NPC Price" => v(crate::world::items::price_cents(cell(r, *c).unwrap_or("")).unwrap_or(0) / 100),
                _ => v(num(cell(r, *c))),
            }));
            row.push(v(js_number(cell(r, c_stack).unwrap_or(""), 1.0).max(1.0)));
            row.push(v(serde_json::Value::Object(raw).to_string()));
            out.push(row);
        }
        let n = replace(db, "item_data", "INSERT INTO item_data (tid,name,level,part,kind,item_type,type,npc_price,pc_price,npc_charisma_price,npc_shrine_coin,stack,raw) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?) ON DUPLICATE KEY UPDATE name = VALUES(name)", out).await?;
        println!("✓ item_data : {n} ({} objet(s) d'Archonia écarté(s))", m.dropped);
        bilan.add("item_data", n, m.dropped, format!("{} objet(s) EP8 sans nom du client ; « NPC Arena Coin » non importée", m.ep8_only));
    }

    // ---------------------------------------------------------------- npctradelist.txt (boutiques EP8 communes, Shrines)
    {
        let mut out: Vec<Vec<Value>> = Vec::new();
        let mut template: Option<f64> = None;
        let mut idx = 0u32;
        let mut missing = 0;
        for line in super::lines(&merged_shops.text) {
            let cells: Vec<&str> = line.split('\t').map(str::trim).collect();
            if cells[0] == "Npc" {
                template = Some(js_number(cells.get(1).copied().unwrap_or(""), f64::NAN)).filter(|t| t.fract() == 0.0);
                idx = 0;
                continue;
            }
            if let (Some(t), "Item") = (template, cells[0]) {
                let tid = num(cells.get(1).copied());
                if !sets.items.contains(&(tid as u32)) {
                    missing += 1;
                    continue;
                }
                out.push(vec![v(t), v(idx), v(tid), v(js_number(cells.get(2).copied().unwrap_or(""), 1.0).max(1.0))]);
                idx += 1;
            }
        }
        let n = replace(db, "npc_trade_list", "INSERT INTO npc_trade_list (template_id,idx,tid,count) VALUES (?,?,?,?)", out).await?;
        let m = &merged_shops;
        println!(
            "✓ npc_trade_list : {n} ligne(s), {} boutique(s) dont {} des Shrines de la table EP8 seule ({} du client seul, {} de la table EP8 seule écartées)",
            shops.len(),
            m.shrine,
            m.client_only,
            m.ep8_only
        );
        bilan.add("npc_trade_list", shops.len(), m.client_only + m.ep8_only, format!("{n} articles ; {} des Shrines (EP8 seul) ; écartées : {} client seul, {} EP8 seul ; {missing} article(s) hors EP8", m.shrine, m.client_only, m.ep8_only));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// En-tête des 90 colonnes de titledatatable.txt.
    fn title_header() -> Vec<String> {
        let mut h: Vec<String> = ["TID", "Title_Class", "Title_Name", "String TID", "Require_level", "Require_class_Type", "Require_class_GuildMaster", "Require_class_ArchLord", "Require_Con", "Require_Str", "Require_Int", "Require_Dex", "Require_Wis", "Require_Cha", "Cost_Geld", "Cost_Cash"]
            .map(String::from)
            .to_vec();
        for i in 1..=5 {
            h.extend([format!("Cost_Item_{i}"), format!("Cost_Item_{i}_Count"), format!("Cost_Item_{i}_Type")]);
        }
        h.extend((1..=5).map(|i| format!("First_Title {i}")));
        for i in 1..=5 {
            h.extend([format!("Title_Check_{i}"), format!("Title_Check_{i}_Set"), format!("Title_Check_{i}_Value")]);
        }
        h.extend(["Trade_Possibility", "Duration", "Reward_Money"].map(String::from));
        h.extend((1..=5).map(|i| format!("Reward_Item_{i}")));
        h.extend((1..=10).map(|i| format!("Skill_Tid_{i}")));
        for i in 1..=5 {
            h.extend([format!("Title_Effect_{i}"), format!("Title_Effect_{i}_Set"), format!("Title_Effect_{i}_Value_1"), format!("Title_Effect_{i}_Value_2")]);
        }
        h.push("Title_Comment".into());
        h
    }

    #[test]
    fn titres_de_l_episode_8() {
        let header = title_header();
        assert_eq!(header.len(), 90);
        let line = |cells: &[(&str, &str)]| header.iter().map(|h| cells.iter().find(|c| c.0 == h).map_or("", |c| c.1)).collect::<Vec<_>>().join("	");
        let text = [
            header.join("	"),
            line(&[("TID", "10001"), ("Title_Class", "Expert Collector"), ("Title_Name", "Expert Collector of Spriggan Chargers"), ("Require_level", "1"), ("Title_Check_1", "2"), ("Title_Check_1_Set", "5"), ("Title_Check_1_Value", "50"), ("Title_Check_2", "0"), ("Title_Effect_1", "7"), ("Title_Effect_1_Value_1", "5"), ("Title_Effect_1_Value_2", "2"), ("Title_Effect_2", "0")]),
            line(&[("TID", "140002"), ("Title_Class", "Advanced"), ("Title_Name", "Apprentice Human Knight"), ("Require_level", "30"), ("Require_class_Type", "101"), ("First_Title 1", "140001"), ("First_Title 2", "0"), ("Title_Check_1", "15"), ("Title_Check_1_Value", "30"), ("Skill_Tid_1", "1556"), ("Skill_Tid_2", "0")]),
            line(&[("TID", "200002"), ("Title_Class", "Researcher"), ("Title_Name", "-"), ("Title_Check_1", "26"), ("Title_Check_1_Value", "10"), ("Title_Effect_1", "4")]),
            line(&[("TID", "33"), ("Title_Class", "Gracia's Schola"), ("Title_Name", "Gracia's Recruit"), ("Cost_Item_1", "14531"), ("Cost_Item_1_Count", "100"), ("First_Title 1", "32"), ("Skill_Tid_1", "1767")]),
            line(&[("TID", "36"), ("Title_Class", "Gracia's Schola"), ("Title_Name", "Crusader of Gracia")]),
            line(&[("TID", "11000"), ("Title_Class", "Christmas Event"), ("Title_Name", "Candy Cane")]),
        ]
        .join("
");
        let t = parse_titles(&text);
        assert_eq!(t.iter().map(|r| r.tid).collect::<Vec<_>>(), vec![10_001, 140_002, 200_002, 33], "ajouts d'Archonia écartés");
        assert_eq!((t[0].checks.clone(), t[0].effects.clone(), t[0].optional), (vec![(2, 5, 50)], vec![(7, 0, 5, 2)], false));
        assert_eq!((t[1].require[0], t[1].require[1], t[1].first_titles.clone(), t[1].skills.clone()), (30, 101, vec![140_001], vec![1556]));
        assert_eq!(t[2].effects, vec![(4, 0, 0, 0)], "effet de cuisine sans valeur gardé");
        assert_eq!((t[3].optional, t[3].cost_items.clone()), (true, vec![(14_531, 100)]));
        let cats = parse_title_categories("TID	FirstCategory	Title_Class
10001	200	Expert Collector
140002	1500	Advanced
");
        assert_eq!((cats.get(&10_001), cats.get(&140_002)), (Some(&200), Some(&1500)));
        let ranks = parse_charisma_titles("Charisma Point Min	Charisma Point Max	Title
0	99	
100	199	Novice
");
        assert_eq!(ranks, vec![(0, 0, 99, String::new()), (1, 100, 199, "Novice".into())]);
    }

    #[test]
    fn nombres_comme_javascript() {
        assert_eq!(js_number("", 7.0), 0.0);
        assert_eq!(js_number(" 12 ", 7.0), 12.0);
        assert_eq!(js_number("0x10", 7.0), 16.0);
        assert_eq!(js_number("abc", 7.0), 7.0);
        assert_eq!(js_number("1.5", 7.0), 1.5);
    }

    #[test]
    fn niveaux_de_competence_et_skill_const2() {
        let tids: HashMap<String, u32> = [("Lethal Attack".to_string(), 30)].into_iter().collect();
        let (mut levels, missing) = parse_skill_levels("name\tskill_level\tduration\r\nLethal Attack\t1\t396000\r\n\t2\t402000\r\nInconnue\t1\t5\r\n", &tids);
        assert_eq!((levels.len(), missing), (2, 1));
        let (more, _) = parse_skill_levels("name2\tskill_level2\tignore_physical_defence_percent2\r\nLethal Attack\t1\t5\r\n\t2\t\r\n", &tids);
        assert_eq!(merge_skill_levels(&mut levels, more), 1, "le niveau 2 n'a rien en plus");
        assert_eq!(levels[0].2.get("ignore_physical_defence_percent2").and_then(|v| v.as_str()), Some("5"));
        assert_eq!(levels[0].2.get("duration").and_then(|v| v.as_str()), Some("396000"));
        assert!(levels[1].2.get("skill_level2").is_none());
    }

    #[test]
    fn sections_ini() {
        let s = parse_ini("// x\n[12]\nName=Foo\nMinDamage=1\nMinDamage=3\n[a]\nk=v\n");
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].first("Name"), Some("Foo"));
        assert_eq!(s[0].all("MinDamage"), vec!["1", "3"]);
        assert_eq!(s[0].keys_json().to_string(), r#"{"Name":"Foo","MinDamage":["1","3"]}"#);
        let t = parse_ini("[1]\nb=x\n10=y\n2=z\na=w\n");
        assert_eq!(t[0].keys_json().to_string(), r#"{"2":"z","10":"y","b":"x","a":"w"}"#);
    }
    #[test]
    fn decoupage_de_node_data() {
        let mut bytes = Vec::new();
        for (x, z) in [(325u32, 389u32), (900, 1)] {
            bytes.extend(x.to_le_bytes());
            bytes.extend(z.to_le_bytes());
            bytes.extend(vec![7u8; 1024]);
        }
        bytes.extend([1, 2, 3]); // reste incomplet ignoré
        let s = parse_node_data(&bytes);
        assert_eq!(s.len(), 1, "secteur hors du monde écarté");
        assert_eq!((s[0].0, s[0].1, s[0].2.len()), (325, 389, 1024));
    }

    #[test]
    fn regions_et_points_de_resurrection() {
        let r = parse_regions("[9]\nName=Anchorville\nParentIndex=-1\nType=786929\n[x]\nName=?\n");
        assert_eq!(r, vec![(9, "Anchorville".to_string(), -1, 786_929)]);
        assert_eq!((786_929 >> 2) & 3, 0, "région sûre");
        let obj = "[1]\nPosition=-579188.8,7930.4,26739.5\nFunction=8\nEventID=1\nFunction=19\nBindingName=Point\nTownName=Delfaras\nBindingType=1\nCharRaceType=2\nCharClassType=4294967295\nBindingEnd=0\n[2]\nFunction=19\nTownName=SansPosition\n";
        let b = parse_bindings(obj);
        assert_eq!(b.len(), 1);
        assert_eq!((b[0].town.as_str(), b[0].binding_type, b[0].race, b[0].class, b[0].pos[0]), ("Delfaras", 1, 2, 0, -579188.8));
        assert_eq!(b[0].object, "1");
    }

    #[test]
    fn portails_et_pages_de_banque() {
        let pts = parse_teleport_points("[Village]\nModuleData1=AgpmEventTeleport\nRadiusMin=400\nRadiusMax=600\nPointTargetType=2\nPointPos=0:0:0\nUseType=3\nGroup=1.A\nGroup=2.B\nTargetGroup=1.A\nEnumEnd=0\n[Fixe]\nPointTargetType=1\nPointPos=10:20:30\n");
        assert_eq!(pts.len(), 2);
        assert_eq!((pts[0].name.as_str(), pts[0].radius_min, pts[0].radius_max, pts[0].use_type), ("Village", 400.0, 600.0, 3));
        assert_eq!((pts[0].groups.clone(), pts[0].target_groups.clone()), (vec!["1.A".to_string(), "2.B".to_string()], vec!["1.A".to_string()]));
        assert_eq!((pts[1].target_type, pts[1].pos), (1, [10.0, 20.0, 30.0]));
        let obj = "[19990004]\nPosition=-762800.0,1600.0,-578820.0\nFunction=19\nPointName=Leurre\nFunction=8\nEventID=1\nPointName=Village\nTeleportEnd=0\n[abc]\nPosition=0,0,0\nFunction=8\nPointName=X\n";
        assert_eq!(parse_portals(obj), vec![(19_990_004, "Village".to_string(), [-762800.0, 1600.0, -578820.0])]);
        let spheres = "[139264002]\nTID=201\nPosition=-360200.000000,8429.980469,77400.000000\nFunction=26\nEventID=7\n[139264003]\nPosition=1,2,3\nFunction=8\nPointName=X\n";
        assert_eq!(parse_refinery_objects(spheres), vec![(139_264_002, [-360200.0, 8429.980469, 77400.0])]);
        // Socle de gacha : le `Type` des données de la fonction 38, pas l'`ObjectType` de l'objet.
        let gachas = "[126159030]\nTID=9081\nObjectType=257\nPosition=-587393.375,7935.329102,22147.894531\nFunction=38\nEventID=1073741863\nCondStart=0\nCondEnd=0\nGachaStart=0\nType=1\nGachaEnd=0\n[126159031]\nPosition=1,2,3\nFunction=26\nEventID=7\n[126159032]\nPosition=4,5,6\nFunction=38\nGachaStart=0\nType=5\nGachaEnd=0\n";
        assert_eq!(parse_gacha_objects(gachas), vec![(126_159_030, 1, [-587393.375, 7935.329102, 22147.894531]), (126_159_032, 5, [4.0, 5.0, 6.0])]);
        // Objet à quêtes : le `QuestGroupID` de la fonction 27 ; un groupe 0 ou celui d'une autre fonction ne compte pas.
        let quests = "[165609488]\nModuleData1=ApmObject\nTID=1125\nPosition=18941.630859,2445.284424,254030.984375\nModuleData5=ApmEventManager\nFunction=27\nEventID=1073742004\nCondStart=0\nCondEnd=0\nQuestGroupID=165609488\nQuestEnd=0\n[112722604]\nPosition=1,2,3\nFunction=27\nQuestGroupID=0\n[7]\nPosition=1,2,3\nFunction=26\nQuestGroupID=9\n";
        assert_eq!(parse_quest_objects(quests), vec![(165_609_488, 165_609_488, [18941.630859, 2445.284424, 254030.984375])]);
        let fees = parse_teleport_fees("start_portal\tfinish_portal\tcost\r\nA\tB\t500 \r\nA\tB\t700\r\nB\tA\t\r\n");
        assert_eq!(fees, vec![("A".to_string(), "B".to_string(), 700)]);
        let transform = parse_item_transform("ItemTid	Tid	level	Name	Movement Run	ATK Speed	Max_HP	Max_MP	Defence	Min_Damage	Max_Damage
406	272	1	거미						26	28
402	75	11	해골	-1000						
			
");
        assert_eq!(transform.len(), 2);
        assert_eq!((transform[0].item_tid, transform[0].tid, transform[0].min_damage, transform[0].max_damage, transform[0].movement_run), (406, 272, 26, 28, 0));
        assert_eq!((transform[1].item_tid, transform[1].movement_run, transform[1].name.as_str()), (402, -1000, "해골"));
        assert_eq!(parse_bank_slot_prices("Slot\tPrice\t\r\n1\t1000000\t# commentaire\r\n2\t-1\t\r\n"), vec![(1, 1_000_000), (2, -1)]);
        assert_eq!(parse_guild_max_members("\tOr\tCrâne\tID\tNombre\r\n50\t10000\t\t\t\r\n60\t1000000\tX\t7\t2\r\n"), vec![(50, 10_000, 0, 0), (60, 1_000_000, 7, 2)]);
        let marks = parse_guild_marks("Type\tNumber\tName\tPrice\tSkull\tN\tCC\r\nBottom\t3\tFond 3\t10000\t0\t0\t\r\nSymbol\t65\tSymbole\t40000\t0\t0\t99999\r\nColor\t2\tColor 2\t0\tFF6C261A\t0\t\r\n");
        assert_eq!((marks[0].tid, marks[0].gold, marks[1].tid, marks[1].cash), (3, 10_000, 65 << 16, 99_999));
        assert_eq!((marks[2].layer, marks[2].tid, marks[2].argb), (4, 2 << 24, 0xFF6C_261A));
    }

    #[test]
    fn coiffures_et_visages() {
        let text = "Type\tNumber\tSell Name\tCase\tCharacterTID\tUseLevel\tPrice(Money)\tPrice(Skull)\r\n\
                    Hair\t0\tSpiked 1\t0\t96\t1\t0\t0\r\nHair\t4\tTop Volume 1\t1\t96\t7\t1000\t0\r\n\
                    Face\t2\tType 12\t1\t96\t10\t3000\t0\r\n-\t0\t\t0\t0\t0\t0\t0\r\nFace\t3\tAprès la fin\t0\t96\t1\t0\t0\r\n";
        let rows = parse_customize(text);
        assert_eq!(rows.len(), 3, "une ligne de genre inconnu clôt la table");
        assert_eq!((rows[1].kind, rows[1].number, rows[1].name.as_str(), rows[1].case_kind, rows[1].use_level, rows[1].price), (1, 4, "Top Volume 1", 1, 7, 1000));
        assert_eq!((rows[2].kind, rows[2].number, rows[2].character_tid, rows[2].price_item_tid), (2, 2, 96, 0));
    }

    #[test]
    fn ia_des_monstres_et_maitrises() {
        let ai = "TID\tNAME\tUseNormalAttack\tSkill1\tSkillCondition\tSkillCount\tSkill2\tSkillCondition\tSkillCount\tGuard\r\n\
                  2750\tChef\t1\t179;1\tHP;100%;이하\t무한;\t195;1\tHP;50%;이하\t횟수;1\t\r\n\
                  100000\tGarde\t0\t\t\t\t\t\t\t고정\r\n";
        let rows = parse_monster_ai(ai);
        assert_eq!(rows.len(), 2);
        let (tid, name, d) = &rows[0];
        assert_eq!((*tid, name.as_str()), (2750, "Chef"));
        assert_eq!((d["Skill1"].as_str(), d["SkillCondition2"].as_str(), d["SkillCount2"].as_str()), (Some("179;1"), Some("HP;50%;이하"), Some("횟수;1")));
        assert!(d.get("SkillCondition").is_none(), "colonnes répétées numérotées");
        assert_eq!(rows[1].2["UseNormalAttack"].as_str(), Some("0"));
        let high = "Class TID\tSkill TID\tSkill Name\tConditionA\tConditionB\tConditionC\tConditionD\r\n\
                    96\t\t\t\t\t\t\r\n\
                    \t526\tChant\t\t\t\t\r\n\
                    \t558\tBouclier\t525;2\t527;2\t\t\r\n\
                    1722\t\t\t\t\t\t\r\n\
                    \t1237\tCourage\t1189;1\t1236;3\t\t30;\r\n\
                    \t1155\tFrappe\t1153;1\t\t1722;30\t\r\n\
                    10004;4\t\t\t\t\t\t\r\n\
                    \t1242\tPassive\t351;1\t\t\t\r\n\
                    0\t\t\t\t\t\t\r\n\
                    \t9\tIgnorée\t\t\t\t\r\n";
        let row = |class, skill, requires: Vec<(u32, u32)>, class_points: Vec<(u32, u32)>, total| MasteryRow { class, skill, requires, class_points, total };
        assert_eq!(
            parse_masteries(high, false),
            vec![
                row(96, 526, vec![], vec![], 0),
                row(96, 558, vec![(525, 2), (527, 2)], vec![], 0),
                row(1722, 1237, vec![(1189, 1), (1236, 3)], vec![], 30),
                // ConditionC : niveaux dans la classe du modèle 1722, pas une compétence.
                row(1722, 1155, vec![(1153, 1)], vec![(1722, 30)], 0),
                // « 10004;4 » : arbre de la race 4 (passives du Scion).
                row(10004, 1242, vec![(351, 1)], vec![], 0),
            ]
        );
        // Arbre héroïque : ConditionB et C ne sont pas lues.
        let heroic = "Class TID\tSkill TID\tSkill Name\tConditionA\tConditionB\tConditionC\tConditionD\r\n\
                      1\t\t\t\t\t\t\r\n\
                      \t1440\tJugement\t1437;3\t1438;2\t1;5\t19;\r\n";
        assert_eq!(parse_masteries(heroic, true), vec![row(1, 1440, vec![(1437, 3)], vec![], 19)]);
        let berserker = "Class TID	Skill TID	Skill Name	ConditionA	ConditionB	ConditionC	ConditionD	
                         4							
	0						
		1472	A				
		1471	B	1467;3			19;
                         	1						
		4426	C	4422;3			19;
							
";
        // Second arbre du Berserker (mode berserk d'Archonia) : écarté.
        assert_eq!(parse_masteries(berserker, true), vec![row(4, 1472, vec![], vec![], 0), row(4, 1471, vec![(1467, 3)], vec![], 19)]);
    }

    #[test]
    fn tables_de_production() {
        let category = "분류\tSkill\tNemu\t겔드\t레벨\t비고\t판매 NPC\r\n\
                        Hunt\tCollection Skill\t\t100\t1\t\tAdventurer\r\n\
                        Cook\tCooking\t\t1000\t15\tMastery Level\tCook\r\n\
                        \t\tBroiled Meat of Vitality\t500\t1\t\t\r\n\
                        ALCHEMY\tAlchemy\t\t2000\t20\t\tAlchemist\r\n";
        let c = parse_product_categories(category);
        assert_eq!(c.iter().map(|r| (r.0, r.1.as_str(), r.2)).collect::<Vec<_>>(), vec![(0, "Collection Skill", 100), (1, "Cooking", 1000), (2, "Alchemy", 2000)]);
        let compose = "MakeId\tCategory\tResult_TID\tResult_name\tUsingMonster\tItemLv\tMakingPrice\tSucessProb\tRecipe_TID\tRecipe_Name\tRecipe_addProb\tItemA_TID\tItemA_name\tItemA_quantity\tItemB_TID\tItemB_name\tItemB_quantity\tItemC_TID\tItemC_name\tItemC_quantity\tItemD_TID\tItemD_name\tItemD_quantity\r\n\
                       \tCook\t644\tBroiled Meat of Vitality\t\t1\t500\t70\t623\tSalty Seasoning\t5\t4960\tBug Meat\t3\t4963\tSpider Web\t1\t641\tPotato\t1\t\t\t\r\n\
                       \tAlchemy\t406\tSpider Potion\t\t\t500\t70\t427\tRecipe\t5\t4960\tBug Meat\t3\t4963\tSpider Web\t2\t\t\t\t\t\t\r\n\
                       \tCook\t650\tSoup of Fury\t\t4\t900\t60\t\t\t\t4938\tMeat\t2\t4938\tMeat\t2\t\t\t\t\t\t\r\n\
                       \t\t999\tSans catégorie\t\t1\t1\t1\t\t\t\t\t\t\t\t\t\t\t\t\t\t\t\r\n";
        let r = parse_product_composes(compose);
        assert_eq!(r.len(), 3);
        assert_eq!(
            r[0],
            ComposeRow {
                result_tid: 644, category: 1, name: "Broiled Meat of Vitality".into(), title_tid: 0, item_level: 1, price: 500, success_rate: 70,
                recipe_tid: 623, recipe_bonus: 5, materials: vec![(4960, 3), (4963, 1), (641, 1)],
            }
        );
        assert_eq!((r[1].category, r[1].item_level, r[1].materials.clone()), (2, 1, vec![(4960, 3), (4963, 2)]), "niveau vide : 1");
        assert_eq!(r[2].materials, vec![(4938, 2), (4938, 2)], "matériau répété gardé tel quel");
        let exp = "스킬종류\t레벨\tmin\tmax\t팩터\t레벨업\t누적\r\n\
                   Collection Skill\t1\t5\t7\t0\t103\t103\t\t\r\n\
                   Collection Skill\t3\t10\t13\t4\t597\t960\t\t\r\n\
                   Collection Skill\t16\t1\t1\t1\t1\t1\r\n";
        assert_eq!(parse_product_exp(exp), vec![("Collection Skill".into(), 1, 5, 7, 0, 103, 103), ("Collection Skill".into(), 3, 10, 13, 4, 597, 960)]);
        let gather = "Target Type\tTarget TID\tClass\tSkill TID\tProbability\tItem Set\r\n\
                      \t33\t1;2;3;4\t663\t90\t2\r\n\
                      \t450\t2;7\t663\t50\t46\r\n\
                      \t1200\t\t\t\t\r\n";
        assert_eq!(parse_product_gather(gather), vec![(33, 0b11110, 663, 90, 2), (450, 0b100, 663, 50, 46)]);
        let results = "Item Set\tItem TID\tProbability\tSkill Level\n\
                       1\t4930\t40\t1\n\
                       \t4921\t30\t\n\
                       \t4933\t30\t\n\
                       \t4930\t40\t2\n\
                       2\t4963\t100\t1\n";
        assert_eq!(parse_product_results(results), vec![(1, 1, 4930, 40), (1, 1, 4921, 30), (1, 1, 4933, 30), (1, 2, 4930, 40), (2, 1, 4963, 100)]);
    }

    #[test]
    fn delais_de_la_fenetre_des_boss() {
        let xml = "<UIBoss>\n\t<Boss TID=\"2073\" Category=\"Battlesquare\" Icon=\"14\">\n\t\t<Name Text=\"Basilis (Lv.30)\"/>\n\t\t<SpawnPeriod Text=\"Spawn Period: 30-45 minutes\"/>\n\t</Boss>\n\
                   \t<Boss TID=\"5794\" Category=\"Firmament\" Icon=\"1\">\n\t\t<SpawnPeriod Text=\"Event-based spawn\"/>\n\t</Boss>\n\
                   \t<Boss TID=\"5799\" Category=\"Firmament\" Icon=\"2\">\n\t\t<SpawnPeriod Text=\"25-35 minutes\"/> \n\t</Boss>\n</UIBoss>";
        assert_eq!(parse_boss_periods(xml), vec![(2073, 1800, 2700), (5799, 1500, 2100)]);
        assert_eq!(parse_boss_window(xml), vec![(2073, 3, "Basilis (Lv.30)".to_string()), (5794, 6, String::new()), (5799, 6, String::new())]);
    }

    #[test]
    fn niveaux_des_regions_et_cranes() {
        let r = parse_region_levels("[198]\nName=BS\nLevelLimit=30\nLevelMin=20\n[9]\nName=Anchorville\n");
        assert_eq!(r, vec![(198, 20, 30)]);
        let rules = parse_region_rules(
            "[312]\nName=Guild vs Guild Area\nItemSection=0\nResurrectionX=0\nDisableSummon=1\nDisableGo=1\nDisableParty=1\nDisableLogin=1\n\
             [306]\nResurrectionX=\nDisableLogin=0\n[183]\nItemSection=1\nResurrectionX=677469\nResurrectionZ=764938\n[9]\nName=Anchorville\n",
        );
        assert_eq!(rules, vec![(312, 15, 0, 0.0, 0.0), (183, 0, 1, 677469.0, 764938.0)], "DisableLogin=0 et ResurrectionX vide : rien");
        let (chances, levels) = parse_skull_table("PC\tniveau\tchance\t\r\n40\t1\t0\t\r\n5\t1\t10\t\r\n-35\t1\t1\t\r\n1:40\t1\t-1\t\r\n41:70\t2\t-1\r\n");
        assert_eq!(chances, vec![(40, 0.0), (5, 10.0), (-35, 1.0)]);
        assert_eq!(levels, vec![(1, 40, 1), (41, 70, 2)]);
    }

    #[test]
    fn glossaire_des_regions() {
        // Clé en EUC-KR, nom en Windows-1252 (dossier ini_fr) ; ligne sans tabulation ignorée, doublon gardé une fois.
        let mut plain = encoding_rs::EUC_KR.encode("인플레임 성 인근").0.into_owned();
        plain.extend(b"\tCh\xe2teau d'Inflame \r\nsans tabulation\r\n");
        plain.extend(encoding_rs::EUC_KR.encode("인플레임 성 인근\tdoublon\r\n").0.iter());
        let rows = parse_region_glossary(&plain, encoding_rs::WINDOWS_1252);
        assert_eq!(rows, vec![("인플레임 성 인근".to_string(), "Château d'Inflame".to_string())]);
        assert_eq!(glossary_folder("en", None).0, "ini");
        assert_eq!(glossary_folder("fr", Some("ini_fr")).0, "ini_fr");
        assert_eq!(glossary_folder("zh-CN", None), ("ini_zh".to_string(), encoding_rs::GBK));
        assert_eq!(glossary_folder("ko", None).1, encoding_rs::EUC_KR);
    }

    #[test]
    fn chateaux_et_objets_de_siege() {
        let text = "Index\tCastle\tRegion\tSWPlayingTime\tArchonEyeOpenTime\tStampingTime\tNextSWDeclaring(Hours)\tSelectGuildForSW(Hours)\tDuration4nextSW(Days)\tSWBeginTime\tStampSkillTID\tStampSkillLevel\r\n\
                    0\tRensphere\t렌스피어 성/렌스피어 성 인근\t3600000\t0\t300000\t0\t0\t30\t20\t930\t1\r\n\
                    4\tDrayger\t드래이거 성/드래이거 성 인근\t3600000\t300000\t180000\t144\t143\t7\t30\t\t\r\n";
        let rows = parse_siege_war(text);
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].id, rows[0].name.as_str(), rows[0].regions.1.as_str(), rows[0].stamp_skill_tid, rows[0].interval_days), (0, "Rensphere", "렌스피어 성 인근", 930, 30));
        assert_eq!((rows[1].regions.0.as_str(), rows[1].eye_open_ms, rows[1].declare_hours, rows[1].begin_hour, rows[1].disabled), ("드래이거 성", 300_000, 144, 21, false));
        let objects = parse_siege_war_objects("타입\t타입설명\t수리횟수\t수리비용\t수리시간(분)\t필요아이템(TID)\t필요아이템(개수)\r\n10\t투석기\t5\t500000\t5\t4553\t1\r\n9\t공성부활탑\t5\t500000\t5\t4554\t1\r\n");
        assert_eq!(objects[0], (10, "투석기".to_string(), 5, 500_000, 5, vec![(4553, 1)]));
        assert_eq!((objects[1].0, objects[1].5.clone()), (9, vec![(4554, 1)]));
    }

    #[test]
    fn butin_propre_aux_monstres() {
        let t = "MonsterName\tMonsterTID\tItemCount\tItemName\tItemTID\tMin\tMax\tRate\r\n\
                 Taravan\t15\t2\t\t5018\t1\t3\t10\r\n\
                 Taravan\t15\t2\t\t1856\t0\t0\t500\r\n\
                 Vide\t0\t1\t\t99\t1\t1\t5\r\n";
        assert_eq!(parse_monster_drops(t), vec![(15, 5018, 1, 3, 10), (15, 1856, 1, 1, 500)]);
        let rows = [(15, 5018, 1, 3, 10), (15, 1856, 1, 1, 500), (15, 5018, 2, 2, 5)];
        assert_eq!(drop_keys(&rows), vec!["15:5018#1", "15:1856#1", "15:5018#2"]);
    }

    #[test]
    fn jointure_des_apparitions() {
        let data = "GroupName\tName\tTotalMobCount\tSpawntime\tMobTID\tMobLV\tRate\tMaxMobCount\tMobAITID\tSiegeWarType\tIsBoss\r\n\
                    g1\tg1_1\t5\t8\t459\t13\t10000\t0\t4590\t0\t0\r\n\
                    g1\tg1_2\t3\t30\t292\t12\t\t0\t2920\t0\t1\r\n\
                    g2\tg2_1\t4\t9\t645\t14\t10000\t0\t6450\t10\t0\r\n";
        let inst = "Name\tPosition\tRotation\tRadius\r\n\
                    g1_1\t-100,0,200.5\t0,90\t2500\r\n\
                    g2_1\t1,2,3\t0,0\t0\r\n\
                    g1_1\t9,9,9\t0,0\t1\r\n";
        let (rows, missing) = join_spawns(data, inst);
        assert_eq!(missing, 1, "g1_2 n'a pas de position");
        assert_eq!(rows.len(), 3, "g1_1 a deux positions");
        let a = &rows[0];
        assert_eq!((a.id, a.group.as_str(), a.name.as_str(), a.tid, a.level, a.count, a.respawn_sec), (1, "g1", "g1_1", 459, 13, 5, 8));
        assert_eq!((a.pos, a.degree, a.radius), ([-100.0, 0.0, 200.5], [0.0, 90.0], 2500.0));
        assert_eq!((rows[1].id, rows[1].name.as_str(), rows[1].pos), (2, "g1_1", [9.0, 9.0, 9.0]));
        assert_eq!((rows[2].id, rows[2].siege_war), (3, 10));
        // Clés stables : rang de la ligne parmi celles du même point.
        assert_eq!(rows.iter().map(|r| r.key.as_str()).collect::<Vec<_>>(), vec!["g1_1#1", "g1_1#2", "g2_1#1"]);
    }
}
