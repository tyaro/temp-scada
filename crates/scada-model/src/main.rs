use scada_model::Project;
use std::{env, fs, path::Path, process::ExitCode};

const USAGE: &str = "Usage: scada-model validate <project.json>
       scada-model manifest <project.json|project.bantoscada>
       scada-model screens <project.json|project.bantoscada>
       scada-model convert <input.json|input.bantoscada> <new output file>";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        ["validate", file] => fs::read_to_string(file)
            .map_err(|e| e.to_string())
            .and_then(|s| Project::from_json(&s))
            .map(|_| "Project is valid".into())
            .map_err(|e| format!("Invalid project: {e}")),
        ["manifest", file] => scada_model::manifest::read_versions(Path::new(file))
            .map(|versions| serde_json::to_string(&versions).expect("serializable manifest"))
            .map_err(|e| format!("Cannot read Project manifest: {e}")),
        ["screens", file] => scada_model::screens::read_screens(Path::new(file))
            .map(|list| serde_json::to_string_pretty(&list).expect("serializable screens"))
            .map_err(|e| format!("Cannot list the screens: {e}")),
        ["convert", input, output] => {
            scada_model::convert::convert_file(Path::new(input), Path::new(output))
                .map(|report| serde_json::to_string_pretty(&report).expect("serializable report"))
                .map_err(|e| format!("Cannot convert Project: {e}"))
        }
        _ => Err(USAGE.into()),
    };
    match result {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
