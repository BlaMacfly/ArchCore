//! `archcore sim follow` : suivi d'un personnage et arrêt (AGPMCHARACTER op 1 du client, `world/presence.rs`).
//!
//! GmTest (MJ) et SimA au nord d'Anchorville, SimA 1 500 unités plus à l'est. GmTest envoie l'op 1 de suivi (mini
//! AGPMCHAR_MOVE : cible SimA, distance 500, drapeaux 0x40) : il reçoit sa marche (AGPMOPTIMIZEDCHARMOVE avec la
//! cible, la distance et une destination à 500 de SimA), que SimA voit aussi. Puis l'op 1 d'arrêt (drapeaux 0x04) :
//! SimA le voit s'arrêter. Un suivi de soi-même est ignoré.

use super::{enter_world, step, Recv};
use archcore_net::schema::{self, mini};
use archcore_net::{build_mini, Fields, Vec3};
use std::time::Duration;

/// Nord d'Anchorville, région 0.
const SPOT: Vec3 = Vec3 { x: -466_468.0, y: 4_700.0, z: -50_010.0 };
const GAP: f32 = 1500.0;

fn op1(cid: u32, m: Fields) -> Fields {
    let c = &schema::CHARACTER;
    Fields::new(c).with(0, 1).with(1, cid).with(5, build_mini(&mini::CHAR_MOVE, &m))
}

pub async fn run(ua: &str, pa: &str, ca: &str, ub: &str, pb: &str, cb: &str) -> anyhow::Result<()> {
    let cfg = crate::config::load()?;
    let (mv, c, cm) = (&schema::OPT_CHAR_MOVE, &schema::CHARACTER, &mini::CHAR_MOVE);
    step(&format!("{ca} (MJ) et {cb} au nord d'Anchorville, {GAP} unités d'écart"));
    let mut a = enter_world(&cfg, ua, pa, ca, "A-").await?;
    let mut b = enter_world(&cfg, ub, pb, cb, "B-").await?;
    let there = Vec3 { x: SPOT.x + GAP, ..SPOT };
    super::gm_place(&mut a, ca, SPOT).await?;
    super::gm_place(&mut a, cb, there).await?;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let (me, other) = (a.cid as i64, b.cid as i64);

    step("suivi de soi-même : ignoré");
    a.world.send(c, op1(a.cid, Fields::new(cm).with(2, a.cid).with(3, 500).with(6, 0x40).with(7, 0))).await?;
    let none = a.world.expect_where(|q: &Recv| q.ptype == mv.id && q.int(0) == Some(me) && q.int(3).is_some(), 1000, "marche").await;
    anyhow::ensure!(none.is_err(), "suivi de soi-même accepté");
    println!("  ✓ aucune marche");

    step(&format!("suivi de {cb} (op 1, drapeaux 0x40, distance 500)"));
    a.world.send(c, op1(a.cid, Fields::new(cm).with(2, b.cid).with(3, 500).with(6, 0x40).with(7, 0))).await?;
    let walk = |q: &Recv| q.ptype == mv.id && q.int(0) == Some(me) && q.int(3) == Some(other);
    let own = a.world.expect_where(walk, 3000, "marche de suivi chez le suiveur").await?;
    let dest = own.fields().vec3(2).ok_or_else(|| anyhow::anyhow!("marche sans destination"))?;
    let gap = ((dest.x - there.x).powi(2) + (dest.z - there.z).powi(2)).sqrt();
    anyhow::ensure!((gap - 500.0).abs() < 2.0 && own.int(4) == Some(500), "destination à {gap:.0} de la cible, distance {:?}", own.int(4));
    anyhow::ensure!(own.int(5).unwrap_or(0) & 0x40 != 0, "drapeaux {:?}", own.int(5));
    println!("  ✓ marche vers {:.0}, {:.0} (à {gap:.0} de {cb}), cible et distance 500, drapeaux 0x40", dest.x, dest.z);
    b.world.expect_where(walk, 3000, "marche de suivi vue par la cible").await?;
    println!("  ✓ {cb} voit la marche");

    step("arrêt (op 1, drapeaux 0x04)");
    tokio::time::sleep(Duration::from_millis(400)).await;
    a.world.send(c, op1(a.cid, Fields::new(cm).with(6, 0x04).with(7, 0))).await?;
    let stop = b.world.expect_where(|q: &Recv| q.ptype == mv.id && q.int(0) == Some(me) && q.int(5).is_some_and(|f| f & 0x04 != 0), 3000, "arrêt vu par la cible").await?;
    anyhow::ensure!(stop.int(3).is_none(), "le suivi continue après l'arrêt");
    println!("  ✓ {cb} le voit s'arrêter, suivi terminé");
    println!("\nsuivi : OK");
    Ok(())
}
