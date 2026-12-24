//! The screens an operator view can open, for another application's menu (#536
//! T3). Contract: docs/design/editor/screen-template.md
use crate::{convert, manifest::Format, Project};
use serde::Serialize;
use serde_json::Value;
use std::path::Path;

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenList {
    pub project_id: String,
    pub project_revision: u64,
    pub screens: Vec<ScreenEntry>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenEntry {
    /// What `screenId` takes. A template's page has the id of its table row.
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name_translations: Option<Value>,
    /// The template the page comes from; `null` for an ordinary screen.
    pub template_id: Option<String>,
}

impl Project {
    /// The pages in display order. The header and the footer of the operator
    /// frame are left out: they cannot be opened as a page.
    pub fn screen_list(&self) -> ScreenList {
        let frame = &self.as_value()["operatorFrame"];
        let rows = |project: &Value| project["screens"].as_array().unwrap().clone();
        let saved = rows(self.saved_value());
        let template_of = |page: &Value| {
            saved
                .iter()
                .find(|screen| {
                    screen["template"]["instances"]
                        .as_array()
                        .is_some_and(|rows| rows.iter().any(|row| row["id"] == *page))
                })
                .map(|screen| text(&screen["id"]))
        };
        ScreenList {
            project_id: self.id().into(),
            project_revision: self.revision(),
            screens: rows(self.as_value())
                .iter()
                .filter(|screen| {
                    screen["id"] != frame["headerScreenId"]
                        && screen["id"] != frame["footerScreenId"]
                })
                .map(|screen| ScreenEntry {
                    id: text(&screen["id"]),
                    name: text(&screen["name"]),
                    name_translations: screen.get("nameTranslations").cloned(),
                    template_id: template_of(&screen["id"]),
                })
                .collect(),
        }
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap().into()
}

/// Checks the whole Project file, then lists its screens.
pub fn read_screens(path: &Path) -> Result<ScreenList, String> {
    let package = convert::load(path, Format::of(path)?)?;
    Ok(Project::from_json(&package.document.to_string())?.screen_list())
}
