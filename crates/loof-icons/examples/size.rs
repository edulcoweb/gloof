//! Reports the embedded blobs and the inflated catalogues: `cargo run --release --example size`.
use loof_icons::{Catalog, Pack};
use std::time::Instant;

fn main() {
    let (mut packed, mut raw) = (0, 0);
    for pack in Pack::ALL {
        let t = Instant::now();
        let c = Catalog::load(pack);
        println!(
            "{:9} {:5} icons  embedded {:8} B  inflated {:8} B  load {:?}",
            pack.id(),
            c.len(),
            pack.embedded_len(),
            c.text_len(),
            t.elapsed()
        );
        packed += pack.embedded_len();
        raw += c.text_len();
    }
    println!("total embedded {packed} B, inflated {raw} B");
}
