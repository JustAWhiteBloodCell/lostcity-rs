//! The fires of the title screen against `golden/title.mts`.
mod common;

use common::{Golden, Rng, jag};
use lc_render::{Canvas, FLAMES, Flames, IndexedSprite, Sprite};

#[test]
fn flames_match_the_reference() {
    let Some(title) = jag("title") else { return };
    let mut golden = Golden::load("title.txt");
    let runes = (0..12).map(|n| IndexedSprite::load(&title, "runes", n).unwrap()).collect();
    let mut rng = Rng(19);
    let mut flames = Flames::new(runes, move || rng.next() as f64 / 2f64.powi(32));
    let behind = [0u32, 7].map(|n| (0..(FLAMES.0 * FLAMES.1) as u32).map(|i| (i + n).wrapping_mul(0x9e37_79b1) & 0xffffff).collect());
    let behind = behind.map(|pixels| Sprite::new(FLAMES.0, FLAMES.1, pixels).unwrap());
    let mut sides = [Canvas::new(FLAMES.0, FLAMES.1), Canvas::new(FLAMES.0, FLAMES.1)];
    let mut spent = std::time::Duration::ZERO;
    for i in 1..=700 {
        let start = std::time::Instant::now();
        flames.burn(i * 2);
        for (side, behind) in sides.iter_mut().zip(&behind) {
            behind.draw_opaque(side, 0, 0);
        }
        flames.draw(sides.each_mut());
        spent += start.elapsed();
        if i % 25 == 0 {
            golden.image(&format!("flames/left/{i}"), &sides[0]);
            golden.image(&format!("flames/right/{i}"), &sides[1]);
        }
    }
    println!("{:?} each", spent / 700);
    golden.finish();
}
