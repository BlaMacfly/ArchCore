//! `archcore sim compensation` : compensation de compte (AgpmLogin ops 17 à 19).
//!
//! Le MJ offre au compte de B deux Small Life Potion (`/compensation`). B se connecte : la liste des personnages porte
//! l'op 17 (objets « 190:2 ») ; il retient son personnage (op 18) et entre en jeu : les deux potions arrivent dans son
//! inventaire. À la connexion suivante, plus d'op 17.

use super::{enter_world, step, Recv, CHOOSE_COMPENSATION};
use archcore_net::schema::{self, chat_type};
use archcore_net::Fields;
use std::sync::atomic::Ordering;

const POTION: i64 = 190;

pub async fn run(ua: &str, pa: &str, ca: &str, ub: &str, pb: &str, cb: &str) -> anyhow::Result<()> {
    let cfg = crate::config::load()?;
    let ch = &schema::CHATTING;
    let reply = |q: &Recv| q.ptype == ch.id && q.int(2) == Some(chat_type::WHOLE_WORLD);

    step(&format!("{ca} (MJ) offre deux potions au compte de {cb}"));
    let mut a = enter_world(&cfg, ua, pa, ca, "A-").await?;
    let say = Fields::new(ch).with(0, 0).with(1, a.cid).with(2, chat_type::NORMAL).with(6, crate::tools::to_cp1252(&format!("/compensation \"{cb}\" {POTION}:2 \"Essai\"")));
    a.world.send(ch, say).await?;
    let ok = a.world.expect_where(|q| reply(q) && q.fields().text(6).is_some_and(|t| t.contains("compensation")), 3000, "réponse du MJ").await?;
    println!("  ✓ {}", ok.fields().text(6).unwrap_or_default());

    step(&format!("{cb} se connecte : op 17, personnage retenu (op 18), potions à l'arrivée"));
    CHOOSE_COMPENSATION.store(true, Ordering::SeqCst);
    let mut b = enter_world(&cfg, ub, pb, cb, "B-").await?;
    CHOOSE_COMPENSATION.store(false, Ordering::SeqCst);
    let items = b.login_compen.as_ref().map(|c| c.1.clone());
    anyhow::ensure!(items.as_deref() == Some("190:2"), "op 17 : {:?}", b.login_compen);
    let it = &schema::ITEM;
    let got = b.world.expect_where(|q| q.is(it, None) && q.int(3) == Some(POTION) && q.int(1) == Some(2), 5000, "potions de la compensation").await?;
    println!("  ✓ op 17 (190:2), potions reçues (IID {}, quantité {:?})", got.int(2).unwrap_or(0), got.int(5));

    step(&format!("{cb} se reconnecte : plus de compensation"));
    drop(b);
    let b = enter_world(&cfg, ub, pb, cb, "B-").await?;
    anyhow::ensure!(b.login_compen.is_none(), "compensation encore annoncée : {:?}", b.login_compen);
    println!("  ✓ plus d'op 17");
    println!("\ncompensation : OK");
    Ok(())
}
