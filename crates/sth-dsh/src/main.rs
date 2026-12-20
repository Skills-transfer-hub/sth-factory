mod runtime;

fn main() {
    let result = runtime::Options::parse(std::env::args_os().skip(1)).and_then(|options| {
        if options.probe {
            let result = runtime::probe(&options);
            match &result {
                Ok(version) => println!("{}", serde_json::json!({"available":true,"version_output":version,"model_called":false})),
                Err(error) => println!("{}", serde_json::json!({"available":false,"error":error.to_string(),"model_called":false})),
            }
            result.map(|_| ())
        } else {
            runtime::run(&options, std::io::stdin().lock(), std::io::stdout().lock())
        }
    });
    if let Err(error) = result {
        eprintln!("DeepSeek runtime contract error: {error:#}");
        std::process::exit(2);
    }
}
