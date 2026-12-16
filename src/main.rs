mod catalog;
mod cli;
mod config;
mod packages;
mod process;
mod session;
mod storage;

fn main() -> std::io::Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let Some((action, rest)) = args.split_first() else {
        println!("{}", cli::HELP);
        return Ok(());
    };
    match action.as_str() {
        "serve" => session::run(cli::parse(rest)?),
        "entry" => config::entry(rest),
        "wrap" => config::wrap(rest),
        "catalogs" => catalog::describe(),
        "audit" => config::audit(rest),
        "dedupe" => config::dedupe(rest),
        "--version" | "version" | "-V" => {
            println!("mcp-on-demand {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "--help" | "help" | "-h" => {
            println!("{}", cli::HELP);
            Ok(())
        }
        _ => Err(cli::invalid("unknown subcommand. Try --help")),
    }
}
