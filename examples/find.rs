//! Prints the pid of the running osu!, if any: `cargo run --example find`

fn main() {
    match nyosu_memory::process::find::find_osu_pid() {
        Some(pid) => println!("osu! is running as pid {pid}"),
        None => println!("osu! isn't running"),
    }
}
