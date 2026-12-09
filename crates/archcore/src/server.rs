//! Serveur ArchCore : connexion (login) et monde, sur les bases MariaDB du projet.

use crate::{info, warn};
use std::sync::Arc;
use std::time::Duration;

/// Lance le serveur de connexion, le serveur monde, ou les deux.
pub async fn run(mode: &str) -> anyhow::Result<()> {
    let config = Arc::new(crate::config::load_mode(mode)?);
    // Règles de jeu réglables (`Rules.*`), lues partout par `config::rules()`.
    crate::config::set_rules(config.world.rules.clone());
    let db = crate::db::Databases::new(&config.database);
    crate::world::set_slow_packet_ms(config.world.slow_packet_ms);
    // Débit de paquets permis par connexion, au login comme au monde (world/anticheat.rs).
    crate::net::set_packet_limit(config.world.anticheat.max_packets_per_second, config.world.anticheat.packet_burst);
    db.check().await?;
    // Contrôle de version : refuse une base en retard ou en avance sur cet exécutable.
    crate::migrations::verify(&db, [config.database.auth.as_str(), config.database.characters.as_str(), config.database.world.as_str(), config.database.logs.as_str()]).await?;
    // Cohérence des bases (références entre bases, plages d'identifiants) : signalée, pas bloquante.
    let d = &config.database;
    crate::check::at_startup(&db, &crate::check::Names { auth: &d.auth, characters: &d.characters, world: &d.world }).await;
    let templates = Arc::new(crate::character::Templates::load(&db).await?);
    // Langues proposées et textes localisés ; le résumé sert au HELLO_ACK des deux serveurs.
    let locale = crate::locale::Catalog::load(&db, &config.root, &config.world.language).await;
    crate::locale::install(locale.summary.clone());
    // Empreinte des tables exportées pour le client (`archcore export-client-tables`), annoncée aux clients ArchRust.
    if !config.client.tables_dir.is_empty() {
        let dir = config.root.join(&config.client.tables_dir);
        let found = crate::tools::export::read_fingerprint(&dir);
        match &found {
            Some(f) => info!("tables du client : empreinte {f} ({})", dir.display()),
            None => crate::warn!("tables du client : pas d'empreinte valable dans {} (lancer archcore export-client-tables)", dir.join(crate::tools::export::MANIFEST_FILE).display()),
        }
        crate::ext::set_tables_fingerprint(found);
    }

    // Inscription du monde avant le serveur de connexion : en mode `all`, sa première liste des
    // mondes porte déjà la bonne adresse (sinon, elle est relue toutes les 60 s).
    if mode == "world" || mode == "all" {
        register_world(&db, &config.world).await?;
    }

    if mode == "login" || mode == "all" {
        let svc = Arc::new(crate::login::LoginService::new(db.clone(), templates.clone(), config.clone()));
        svc.refresh_world_list().await?;
        crate::net::serve("login", &config.login, Arc::new(svc.clone())).await?;
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(60));
            tick.tick().await;
            loop {
                tick.tick().await;
                if let Err(e) = svc.refresh_world_list().await {
                    warn!("liste des mondes : {e:#}");
                }
            }
        });
    }

    // Monde lancé : sa sortie propre à l'arrêt (world/shutdown.rs).
    let mut world: Option<Arc<crate::world::World>> = None;
    if mode == "world" || mode == "all" {
        let translator = crate::world::npcs::Translator::load(&config.root, &config.world.language);
        let npcs = crate::world::npcs::NpcRegistry::load(&db, &translator).await?;
        let catalog = crate::world::items::ItemCatalog::load(&db).await?;
        let map = crate::world::map::WorldMap::load(&db).await?;
        let loot = crate::world::loot::LootTables::load(&db).await?;
        let regions = crate::world::regions::Regions::load(&db).await?;
        let skills = crate::world::skills::SkillCatalog::load(&db).await?;
        let quests = crate::world::quests::QuestCatalog::load(&db).await?;
        let portals = crate::world::portal::Portals::load(&db).await?;
        let bank_slot_prices = crate::world::bank::slot_prices(&db).await;
        let convert = crate::world::convert::ConvertTable::load(&db).await?;
        let options = crate::world::options::OptionCatalog::load(&db).await?;
        let recipes = crate::world::refinery::Recipes::load(&db).await?;
        let gacha = crate::world::gacha::GachaCatalog::load(&db).await;
        let cash_mall = crate::world::cashmall::CashMall::load(&db, &catalog).await;
        let level_rewards = crate::world::level_reward::LevelRewards::load(&db, &catalog).await;
        let product = crate::world::product::ProductCatalog::load(&db).await?;
        let customize = crate::world::customize::CustomizeTable::load(&db).await;
        let shrines = crate::world::shrine::ShrineCatalog::load(&db).await;
        let bosses = crate::world::boss::BossCatalog::load(&db).await;
        let boss_spawns = crate::world::boss_spawn::BossSpawns::load(&db).await;
        let mob_dialogs = crate::world::mob_dialog::MobDialogs::load(&db).await;
        let skulls = crate::world::battlesquare::SkullTable::load(&db).await;
        let sieges = crate::world::siege::SiegeCatalog::load(&db).await;
        let titles = crate::world::titles::TitleCatalog::load(&db, config.world.title_schola).await;
        let mut level_exp = Vec::new();
        for r in db.world.rows("SELECT level, exp FROM level_exp ORDER BY level", ()).await? {
            let level: usize = crate::db::col(&r, "level");
            if level >= level_exp.len() {
                level_exp.resize(level + 1, 0);
            }
            level_exp[level] = crate::db::col(&r, "exp");
        }
        let mut monsters = crate::world::monsters::MonsterRegistry::load(&db, &translator, &map, config.world.monster_density, config.world.creature_speed).await?;
        boss_spawns.on_start(&mut monsters, std::time::Instant::now());
        let siege = crate::world::siege::Sieges::load(&db, &sieges, &map, &monsters).await;
        let state = crate::world::WorldState {
            view_radius: config.world.view_radius,
            monsters,
            guilds: crate::world::guild::Guilds::load(&db).await?,
            rates: crate::world::gm::ServerRates::new(&config.world.rates),
            nature: crate::world::nature::Nature::new(config.world.time_zone),
            wanted: crate::world::wanted::Board::load(&db).await,
            archlord: crate::world::archlord::Archlord::load(&db).await,
            tax: crate::world::tax::Taxes::load(&db, &sieges).await,
            siege,
            mob_talk: crate::world::mob_dialog::Talk::new(config.world.rules.mob_dialog_rate),
            ..Default::default()
        };
        let w = Arc::new(crate::world::World {
            ctx: crate::world::WorldCtx { db: db.clone(), templates: templates.clone(), config: config.clone(), npcs, catalog, map, level_exp, loot, regions, skills, quests, locale, portals, bank_slot_prices, convert, options, recipes, gacha, cash_mall, level_rewards, boss_spawns, mob_dialogs, product, customize, shrines, bosses, skulls, sieges, titles, view_radius: config.world.view_radius },
            state: tokio::sync::Mutex::new(state),
        });
        crate::world::presence::spawn_autosave(w.clone());
        crate::world::combat::spawn_ticker(w.clone());
        crate::world::reconnect::spawn_ticker(w.clone());
        crate::world::nature::spawn_ticker(w.clone());
        let listen = crate::config::Listen { port: config.world.port, bind: config.world.bind.clone() };
        crate::net::serve("world", &listen, Arc::new(crate::world::WorldService(w.clone()))).await?;
        crate::world::console::mark_started();
        world = Some(w.clone());
        // Interface SOAP d'administration (SOAP.Enabled), compatible AzerothCore / TrinityCore.
        if config.world.soap.enabled {
            crate::soap::serve(&config.world.soap, Arc::new(crate::world::console::SoapBackend(w.clone()))).await?;
        }
    }

    // Serveur prêt : la mesure des requêtes lentes commence (le chargement du monde n'est pas compté).
    crate::db::set_slow_query_ms(config.database.slow_query_ms);
    stop_signal().await;
    info!("arrêt…");
    // Un second Ctrl+C pendant l'arrêt quitte aussitôt.
    tokio::spawn(async {
        if tokio::signal::ctrl_c().await.is_ok() {
            warn!("arrêt forcé");
            std::process::exit(1);
        }
    });
    if let Some(w) = &world {
        crate::world::shutdown::run(w).await;
    }
    db.close().await;
    info!("arrêt terminé");
    Ok(())
}

/// Ctrl+C (le lanceur ArchHome l'envoie), fermeture de la console Windows, ou fin d'un redémarrage annoncé
/// (`World.ExitOnRestart`).
async fn stop_signal() {
    #[cfg(windows)]
    let close = async {
        match tokio::signal::windows::ctrl_close() {
            Ok(mut c) => {
                c.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(windows))]
    let close = std::future::pending::<()>();
    tokio::select! {
        r = tokio::signal::ctrl_c() => {
            if let Err(e) = r {
                warn!("Ctrl+C : {e}");
                std::future::pending::<()>().await;
            }
        }
        _ = close => {}
        _ = crate::world::shutdown::requested() => {}
    }
}

/// Inscrit ce monde dans la liste du serveur de connexion d'après la configuration :
/// `WorldServer.Name`, `WorldServer.Group` et `WorldServer.PublicAddress`:`WorldServer.Port`.
/// La ligne écrite par `db-init` gardait `127.0.0.1:11008` quelle que soit la configuration, si
/// bien qu'un monde sur un autre port ou une autre machine renvoyait les clients au mauvais endroit.
async fn register_world(db: &crate::db::Databases, w: &crate::config::WorldConfig) -> anyhow::Result<()> {
    let address = format!("{}:{}", w.public_address.trim(), w.port);
    // Le paquet de connexion porte l'adresse sur 23 octets au plus (colonne `world.address`).
    if address.len() > 23 {
        anyhow::bail!("WorldServer.PublicAddress : « {address} » dépasse 23 caractères");
    }
    let auth = &db.auth;
    let group_id: u32 = match auth.first("SELECT id FROM server_group WHERE name = ?", (w.group.clone(),)).await? {
        Some(r) => crate::db::col(&r, "id"),
        None => {
            let id: u32 = auth.first("SELECT COALESCE(MAX(id), 0) + 1 AS id FROM server_group", ()).await?.map(|r| crate::db::col(&r, "id")).unwrap_or(1);
            auth.exec("INSERT INTO server_group (id, name) VALUES (?, ?)", (id, w.group.clone())).await?;
            id
        }
    };
    if auth.first("SELECT id FROM world WHERE name = ?", (w.name.clone(),)).await?.is_some() {
        auth.exec("UPDATE world SET group_id = ?, address = ? WHERE name = ?", (group_id, address.clone(), w.name.clone())).await?;
    } else {
        let id: u32 = auth.first("SELECT COALESCE(MAX(id), 0) + 1 AS id FROM world", ()).await?.map(|r| crate::db::col(&r, "id")).unwrap_or(1);
        auth.exec("INSERT INTO world (id, group_id, name, address) VALUES (?, ?, ?, ?)", (id, group_id, w.name.clone(), address.clone())).await?;
    }
    info!("[world] inscrit dans la liste des mondes : {} ({}) à {address}", w.name, w.group);
    Ok(())
}
