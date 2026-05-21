//! Standalone headless server. The logic lives in the lib so the egui viewer
//! can embed it on a background thread (see ../viewer).

use local_ext_server as srv;

fn main() {
    let conf = srv::read_conf();
    let out = srv::out_path(&conf);
    let p = srv::port(&conf);
    srv::ensure_config(p, &out);

    eprintln!("config: {}", srv::config_path().display());
    if let Err(e) = srv::serve(p, out) {
        eprintln!("cannot bind 127.0.0.1:{p}: {e}");
        std::process::exit(1);
    }
}
