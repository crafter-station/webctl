/// The shim is a forwarder, and everything it does not do is deliberate.
///
/// It knows one fact about the world: its site name. It has no IR, no registry
/// path, and no parser. `schema` and the 127/64 exit codes are therefore
/// delegated to `surfacer exec` rather than implemented here, because both
/// answers require reading the descriptor. Implementing them locally would mean
/// the shim resolving `~/.surfacer/sites/<site>/ir.json` and re-deriving the
/// operation list, which is a second implementation of `exec` that can disagree
/// with the first. The existing test `authed_shim_shells_to_exec_and_bakes_no_auth`
/// guards the same boundary for auth, for the same reason.
///
/// The one thing the shim owns is the exit code when there is no code to
/// forward. A child terminated by a signal has `code() == None`, which is a
/// system-level failure, so it maps to 2 rather than to the 1 that means the
/// caller asked for something invalid. Returning 1 there told an agent to stop
/// retrying something a retry could fix.
pub fn shim_main_rs(site_name: &str, surfacer_binary: &str) -> String {
    format!(
        "fn main() {{
    let args: Vec<String> = std::env::args().skip(1).collect();
    let status = std::process::Command::new({surfacer_binary:?})
        .arg(\"exec\")
        .arg({site_name:?})
        .args(&args)
        .status()
        .expect(\"failed to execute surfacer\");
    std::process::exit(status.code().unwrap_or(2));
}}
",
    )
}

pub fn shim_cargo_toml(site_name: &str) -> String {
    format!(
        "[package]
name = {site_name:?}
version = \"0.1.0\"
edition = \"2024\"

[[bin]]
name = {site_name:?}
path = \"main.rs\"
"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_shim_source_generation() {
        let source = shim_main_rs("sunat", "/usr/local/bin/surfacer");

        assert!(source.contains("\"sunat\""));
        assert!(source.contains("\"/usr/local/bin/surfacer\""));
        assert!(source.contains(".arg(\"exec\")"));
    }
}
