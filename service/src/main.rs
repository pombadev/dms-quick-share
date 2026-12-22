mod api;
mod cli;
mod daemon;
mod engine;

use rqs_lib::hdl::borrowed_network;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("qshare=warn")).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some(borrowed_network::GUARD_ARGUMENT) => {
            std::process::exit(borrowed_network::run_guard(&args[1..]).await?)
        }
        Some(daemon::ENGINE_ARGUMENT) => engine::run(args.into_iter().skip(1)).await,
        _ => cli::run().await,
    }
}
