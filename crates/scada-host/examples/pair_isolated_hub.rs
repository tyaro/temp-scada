//! Register the #534 acceptance Hub key in the current Windows user's SCADA profile.
use scada_host::{local_bootstrap, DEFAULT_HUB_ENDPOINT};
use std::io::{self, BufRead};
use zeroize::Zeroizing;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    if let Err(message) = pair().await {
        eprintln!("{message}");
        std::process::exit(1);
    }
}

async fn pair() -> Result<(), &'static str> {
    let expected = std::env::args()
        .nth(1)
        .ok_or("Expected the guest computer name.")?;
    let actual = std::env::var("COMPUTERNAME").map_err(|_| "Expected Windows.")?;
    if actual.eq_ignore_ascii_case("MSI-A13") || !actual.eq_ignore_ascii_case(&expected) {
        return Err("Use the named acceptance guest.");
    }
    let bootstrap = local_bootstrap()?;
    if let Some(record) = bootstrap
        .record()
        .map_err(|_| "Cannot read the Hub record.")?
    {
        if record.endpoint != DEFAULT_HUB_ENDPOINT {
            return Err("The SCADA profile already points at a different Hub.");
        }
    }

    let mut input = Zeroizing::new(String::new());
    if io::stdin().lock().read_line(&mut input).is_err() || input.trim().is_empty() {
        return Err("Expected a Hub API key on stdin.");
    }
    let result = bootstrap
        .adopt_manual_key(DEFAULT_HUB_ENDPOINT, input.trim().to_owned())
        .await
        .map_err(|_| "Failed to validate and save the Hub key.")?;
    if !result.status.is_connected() {
        return Err("Hub remains disconnected. Check the API key permissions.");
    }
    if !result.catalog.is_some_and(|catalog| {
        catalog
            .tags
            .iter()
            .any(|tag| tag.external_name == "calc.I8.Trip")
    }) {
        return Err("Hub is connected but calc.I8.Trip is absent from the catalog.");
    }
    println!("PASS SCADA Hub key saved and calc.I8.Trip visible");
    Ok(())
}
