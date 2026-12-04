use anyhow::{bail, Result};
use recap_backend::{boot, config::Config};
use tracing_subscriber::EnvFilter;

fn main() -> Result<()> {
    tracing_subscriber::fmt().with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .with_target(false).init();
    let mut mock = false;
    let mut force_fallback = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--mock-stt" => mock = true,
            "--force-fallback" => force_fallback = true,
            "--help" | "-h" => {
                println!("recap-backend [--mock-stt] [--force-fallback]");
                return Ok(());
            }
            _ => bail!("Unrecognized argument {arg}"),
        }
    }
    let config = Config::read(mock, force_fallback)?;
    tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(boot::run(config))
}
