//! The server's batch records against a real Hub (S10b B6): the core with the
//! product's reader, writer and recorder, told what to do by one JSON object a
//! line on its standard input, and answering one a line. Run by
//! `scripts/batch-acceptance`, which also kills it.
//!
//! The first line gives the profile directory, the addresses and the test
//! keys. They are for an isolated Hub made for the test, never on argv.
use std::collections::BTreeMap;
use std::error::Error;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use banto_tagclient::{DbApiKey, DbClient, Endpoint, RestClient, SecretApiKey};
use scada_server::{
    BatchRecorder, DatasetError, DatasetExport, HubBatchRecorder, LedgerNumber, LedgerNumberStore,
    RestHubReader, RestHubWriter, ServerConfig, ServerCore, ServerError, ServiceId,
};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::mpsc;

const USER: &str = "受入の管理者";

type Failed = Box<dyn Error>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Setup {
    profile: PathBuf,
    /// Stands in for the Windows credential store: outside the profile.
    numbers: PathBuf,
    hub: String,
    key: String,
    /// The Hub, or the relay in front of it that loses answers.
    db: String,
    db_key: String,
}

/// The ledger's numbers in a file. Only this process uses it.
#[derive(Debug)]
struct FileNumbers(PathBuf);

impl FileNumbers {
    fn all(&self) -> BTreeMap<String, LedgerNumber> {
        let text = std::fs::read_to_string(&self.0).unwrap_or_else(|_| "{}".into());
        serde_json::from_str(&text).expect("the numbers")
    }
}

impl LedgerNumberStore for FileNumbers {
    fn get(&self, server: ServiceId) -> Result<Option<LedgerNumber>, ServerError> {
        Ok(self.all().get(&server.to_string()).copied())
    }

    fn set(&self, server: ServiceId, number: LedgerNumber) -> Result<(), ServerError> {
        let mut all = self.all();
        all.insert(server.to_string(), number);
        let next = self.0.with_extension("next");
        let text = serde_json::to_string(&all).expect("the numbers");
        // Replaced whole: the process may be killed at any moment.
        std::fs::write(&next, text).expect("the numbers");
        std::fs::rename(&next, &self.0).expect("the numbers");
        Ok(())
    }
}

fn client(setup: &Setup) -> Result<RestClient, Failed> {
    let key = SecretApiKey::new(setup.key.clone())?;
    Ok(RestClient::new(Endpoint::new(&setup.hub)?, key)?)
}

fn recorder(setup: &Setup, hub_id: &str, key: &str) -> Result<Arc<dyn BatchRecorder>, Failed> {
    let client = DbClient::new(Endpoint::new(&setup.db)?, DbApiKey::new(key.to_owned())?)?;
    Ok(Arc::new(HubBatchRecorder::new(hub_id.to_owned(), client)))
}

fn arg<T: serde::de::DeserializeOwned>(from: &Value, name: &str) -> Result<T, Failed> {
    serde_json::from_value(from[name].clone()).map_err(|e| format!("{name}: {e}").into())
}

fn told(error: DatasetError) -> String {
    format!("{error:?}")
}

async fn run(core: &ServerCore, setup: &Setup, ask: &Value) -> Result<Value, Failed> {
    let text = |name: &str| ask[name].as_str().unwrap_or_default().to_owned();
    Ok(match text("do").as_str() {
        "apply" => {
            let applied = core
                .apply_automations(&text("project"), "sha256:b6", USER)
                .await;
            serde_json::to_value(applied.map_err(|e| format!("{e:?}"))?)?
        }
        "status" => serde_json::to_value(core.automation_status()?)?,
        "runs" => serde_json::to_value(core.automation_runs(arg(ask, "limit")?)?)?,
        "batch" => serde_json::to_value(core.automation_batch_shown(&text("run"))?)?,
        "queued" => serde_json::to_value(core.queued_automation_batches()?)?,
        "sending" => serde_json::to_value(core.batch_sending()?)?,
        "resume" => json!(core.resume_batch_sending(&text("stop"), USER)?),
        "resend" => {
            json!(core.resend_automation_batch(&text("run"), &arg(ask, "confirmed")?, USER)?)
        }
        "drop" => json!(core.drop_automation_batch(&text("run"), arg(ask, "changes")?, USER)?),
        "hold" => json!(core.hold_automation_batch(&text("run"), arg(ask, "changes")?, USER)?),
        "move" => serde_json::to_value(core.move_automation_batches(&arg(ask, "same")?, USER)?)?,
        "clean" => {
            json!(core.retry_automation_cleanup(&text("request"), &text("run"))?)
        }
        "key" => {
            let recorder = recorder(setup, &text("hubId"), &text("key"))?;
            core.set_batch_recorder(Some(recorder));
            Value::Null
        }
        "datasets" => serde_json::to_value(core.datasets().await.map_err(told)?)?,
        "list" => serde_json::to_value(core.dataset_list(text("name")).await.map_err(told)?)?,
        "page" => {
            let page = core.dataset_page(arg(ask, "query")?, arg(ask, "cursor")?);
            serde_json::to_value(page.await.map_err(told)?)?
        }
        "export" => {
            let (path, progress) = (PathBuf::from(text("path")), Arc::<DatasetExport>::default());
            let exported = core.export_dataset(arg(ask, "query")?, path, progress);
            serde_json::to_value(exported.await.map_err(told)?)?
        }
        // The screens read both every few seconds.
        "look" => {
            let mut took = Vec::new();
            for _ in 0..arg::<u32>(ask, "times")? {
                let started = Instant::now();
                core.automation_status()?;
                core.queued_automation_batches()?;
                took.push(u64::try_from(started.elapsed().as_micros())?);
                tokio::time::sleep(std::time::Duration::from_millis(arg(ask, "everyMs")?)).await;
            }
            json!(took)
        }
        other => return Err(format!("no {other:?}").into()),
    })
}

#[tokio::main]
async fn main() -> Result<(), Failed> {
    let (line, mut lines) = mpsc::unbounded_channel();
    std::thread::spawn(move || {
        for read in std::io::stdin().lines().map_while(Result::ok) {
            if line.send(read).is_err() {
                return;
            }
        }
    });
    let setup = lines.recv().await.ok_or("no setup")?;
    let setup: Arc<Setup> = Arc::new(serde_json::from_str(&setup)?);
    let core = Arc::new(ServerCore::start(ServerConfig::new(&setup.profile))?);
    core.use_ledger_numbers(Arc::new(FileNumbers(setup.numbers.clone())));
    let read = Arc::new(client(&setup)?);
    // Kept with the key at its registration in the product.
    let hub_id = loop {
        match read.fetch_status().await {
            Ok(status) => break status.hub_id.ok_or("the Hub has no id")?,
            Err(_) => tokio::time::sleep(std::time::Duration::from_millis(200)).await,
        }
    };
    core.set_batch_recorder(Some(recorder(&setup, &hub_id, &setup.db_key)?));
    let (now, feed) = (Arc::clone(&read), Arc::clone(&setup));
    let reader = RestHubReader::new(Arc::new(move || Some(Arc::clone(&now))))
        .with_feed(Arc::new(move || client(&feed).ok()));
    core.set_hub_reader(Some(Arc::new(reader)));
    let status = Arc::clone(&read);
    let writer = RestHubWriter::new(
        Arc::new(client(&setup)?),
        Arc::new(move || Some(Arc::clone(&status))),
    );
    core.set_hub_writer(Some(Arc::new(writer)));
    println!("{}", json!({ "ready": hub_id }));

    let asked = tokio::task::LocalSet::new();
    asked
        .run_until(async {
            while let Some(line) = lines.recv().await {
                let (core, setup) = (Arc::clone(&core), Arc::clone(&setup));
                // Side by side: the screens read while a file is written.
                tokio::task::spawn_local(async move {
                    let ask: Value = serde_json::from_str(&line).expect("a request");
                    let answer = match run(&core, &setup, &ask).await {
                        Ok(value) => json!({ "id": ask["id"], "ok": value }),
                        Err(error) => json!({ "id": ask["id"], "error": error.to_string() }),
                    };
                    println!("{answer}");
                });
            }
        })
        .await;
    Ok(())
}
