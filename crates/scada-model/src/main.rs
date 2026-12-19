use scada_model::Project;
use std::{env, fs, path::Path, process::ExitCode};
fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    if args.len() != 3 || !matches!(args[1].as_str(), "validate" | "manifest") {
        eprintln!("Usage: scada-model validate <project.json>\n       scada-model manifest <project.json|project.bantoscada>");
        return ExitCode::FAILURE;
    }
    if args[1] == "manifest" {
        return match scada_model::manifest::read_versions(Path::new(&args[2])) {
            Ok(versions) => {
                println!(
                    "{}",
                    serde_json::to_string(&versions).expect("serializable manifest")
                );
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("Cannot read Project manifest: {error}");
                ExitCode::FAILURE
            }
        };
    }
    match fs::read_to_string(&args[2])
        .map_err(|e| e.to_string())
        .and_then(|s| Project::from_json(&s))
    {
        Ok(_) => {
            println!("Project is valid");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("Invalid project: {e}");
            ExitCode::FAILURE
        }
    }
}
