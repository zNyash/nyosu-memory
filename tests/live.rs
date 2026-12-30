//! Runs against the real osu!, so it's skipped by default.
//! Run it with osu! open: `cargo test --test live -- --ignored`.

use nyosu_memory::Osu;

#[test]
#[ignore = "needs a running osu!"]
fn finds_osu_and_reads_the_screen() {
    let mut osu = Osu::find().unwrap().expect("osu! should be running");
    osu.screen().unwrap();
}
