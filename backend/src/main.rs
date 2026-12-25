use webb_backend::nixos::generations::get_generations;
use webb_backend::nixos::model::parse_search_results;
use webb_backend::nixos::search::NixConfig;
use webb_backend::os::detect_os;
use webb_backend::packages::PackageService;
use zbus::connection::Builder;

#[tokio::main]
async fn main() -> zbus::Result<()> {
    let os = detect_os();

    let args: Vec<String> = std::env::args().collect();

    match args.get(1).map(String::as_str) {
        Some("--nixpkgs-path") => {
            require_nixos(&os);

            let result = async {
                let config = NixConfig::detect().await?;

                config.nixpkgs_path().await
            }
            .await;

            print_result(result);

            return Ok(());
        }

        Some("--search-raw") | Some("--search") => {
            require_nixos(&os);

            let query = match args.get(2) {
                Some(query) => query,

                None => {
                    eprintln!("Usage: webb-backend {} <query>", args[1]);

                    std::process::exit(1);
                }
            };

            let result = async {
                let config = NixConfig::detect().await?;

                let raw = config.search_raw(query).await?;

                if args[1] == "--search-raw" {
                    return Ok(raw);
                }

                let packages = parse_search_results(&raw, query.trim())?;

                serde_json::to_string_pretty(&packages).map_err(|error| error.to_string())
            }
            .await;

            print_result(result);

            return Ok(());
        }

        Some("--generations") => {
            require_nixos(&os);

            let result = async {
                let generations = get_generations().await?;

                serde_json::to_string_pretty(&generations).map_err(|error| error.to_string())
            }
            .await;

            print_result(result);

            return Ok(());
        }

        Some(argument) => {
            eprintln!("Unknown argument: {argument}");

            std::process::exit(1);
        }

        None => {}
    }

    println!("Webb-shell Backend");
    println!("Version: {}", env!("CARGO_PKG_VERSION"));
    println!("Operating system: {}", os);

    let service = PackageService::new(os);

    let _connection = Builder::session()
        .name("org.webbshell.Packages")
        .serve_at("/org/webbshell/Packages", service)
        .build()
        .await?;

    println!("D-Bus service running...");

    std::future::pending::<()>().await;

    Ok(())
}

fn require_nixos(os: &str) {
    if os != "nixos" {
        eprintln!("This operation requires NixOS.");

        std::process::exit(1);
    }
}

fn print_result(result: Result<String, String>) {
    match result {
        Ok(output) => println!("{output}"),

        Err(error) => {
            eprintln!("{error}");

            std::process::exit(1);
        }
    }
}
