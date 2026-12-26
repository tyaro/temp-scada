//! SCADA の初期 Project 契約。共通 JSON Schema をブラウザと CLI で使う。
//! Hub 接続・Tauri・式評価には依存しない。package の版の照会も提供する。
use serde_json::Value;
pub mod alarms;
pub mod automations;
mod connections;
pub mod convert;
mod equipment;
mod json_contract;
pub mod manifest;
pub mod package;
pub mod recording_admission;
pub mod recording_management;
pub mod recording_operations;
pub mod recording_plan;
#[cfg(test)]
mod recording_project_tests;
pub mod recording_wire;
mod screen_template;
pub mod screens;
pub mod trend_definitions;
#[cfg(test)]
mod trend_project_tests;
pub use equipment::{EquipmentReadBinding, EquipmentReadType};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

pub const SCHEMA: &str = include_str!("../schema/project.schema.json");
pub const MAX_FOLDER_DEPTH: usize = 16;
static VALIDATOR: LazyLock<jsonschema::Validator> = LazyLock::new(|| {
    let recording: Value = serde_json::from_str(recording_plan::RECORDING_PLAN_SCHEMA)
        .expect("bundled recording plan JSON");
    let localization: Value =
        serde_json::from_str(include_str!("../schema/project-localization.schema.json"))
            .expect("localization schema JSON");
    trend_definitions::schema_options()
        .with_resource(
            localization["$id"]
                .as_str()
                .expect("localization schema ID"),
            jsonschema::Resource::from_contents(localization.clone())
                .expect("localization resource"),
        )
        .with_resource(
            recording["$id"].as_str().expect("recording plan schema ID"),
            jsonschema::Resource::from_contents(recording.clone())
                .expect("recording plan resource"),
        )
        .build(&serde_json::from_str(SCHEMA).expect("bundled schema JSON"))
        .expect("bundled schema is valid")
});

static LEGACY_VALIDATOR: LazyLock<jsonschema::Validator> = LazyLock::new(|| {
    jsonschema::validator_for(
        &serde_json::from_str(include_str!("../schema/legacy.project.schema.json"))
            .expect("legacy schema JSON"),
    )
    .expect("valid legacy schema")
});

/// Projection only. Call after schema validation; hidden/unplaced definitions retain originals.
fn referenced_assets(value: &Value) -> HashSet<&str> {
    let screens = value["screens"].as_array().unwrap();
    let symbols = value["symbols"].as_array().unwrap();
    screens
        .iter()
        .filter_map(|screen| screen.get("backgroundImage"))
        .map(|image| image["assetId"].as_str().unwrap())
        .chain(screens.iter().chain(symbols.iter()).flat_map(|owner| {
            owner["objects"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|object| object["shape"]["type"] == "image")
                .map(|object| object["shape"]["assetId"].as_str().unwrap())
        }))
        .collect()
}

/// 今の保存版。Editor が保存する版で、`convert` の変換先。
pub const CURRENT_VERSION: &str = "0.38.0";
/// schema がそのまま受け付ける保存版（0.1.0 は読込時に移す）。
const SAVED_VERSIONS: [&str; 2] = ["0.37.0", CURRENT_VERSION];

/// 検査を通った Project。`.0` は画面のひな形（#536）を行ごとの画面に展開した形で、
/// 読取り・書込みの照合・画面切替はこれを使う。`.1` は、ひな形があるときだけ持つ
/// 保存した形（ひな形と表の行）。ひな形が無ければ 2 つは同じなので持たない。
#[derive(Debug, Clone, PartialEq)]
pub struct Project(Value, Option<Box<Value>>);

/// 画面 Text の読み取り参照。Hub 内部 ID や現在値は含めない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextBinding {
    pub screen_id: String,
    pub object_id: String,
    pub external_name: String,
}

/// 画面直下の表の行の選択と一括の操作（#312 W4a、screen-write-entry §6）。
/// `select` と `actions` は組で持つ（schema の `dependentRequired`）。選択の列の
/// セルは値の出どころを持たず、選べる行（`equipmentSlot` のセルのある行）では
/// 文字も持たない（チェックを描く）。1 行の機器は 1 つ。`actions` の slot・ボタン
/// が行の機器の種別にあるかは保存時に見ず、host が行ごとに確かめる。TS の
/// `validateTableSelect` と同じ順と文言。
fn validate_table_select(shape: &Value, in_symbol: bool, columns: usize) -> Result<(), String> {
    let Some(select) = shape.get("select") else {
        return Ok(());
    };
    if in_symbol {
        return Err("表の行の選択と一括の操作は画面直下の表だけに設定できます".into());
    }
    let column = select["column"].as_u64().unwrap_or(u64::MAX);
    if usize::try_from(column).map_or(true, |column| column >= columns) {
        return Err("表の選択の列が表の外です".into());
    }
    let column = column as usize;
    let mut selectable = false;
    for row in shape["cells"].as_array().into_iter().flatten() {
        let row = row.as_array().map(Vec::as_slice).unwrap_or_default();
        let mut equipment = row
            .iter()
            .filter_map(|cell| cell["equipmentSlot"]["equipmentId"].as_str());
        let first = equipment.next();
        if let Some(first) = first {
            if equipment.any(|other| other != first) {
                return Err("表の選択の行に複数の機器があります".into());
            }
        }
        let Some(cell) = row.get(column) else {
            continue;
        };
        if ["binding", "slotBinding", "equipmentSlot"]
            .iter()
            .any(|key| cell.get(*key).is_some())
        {
            return Err("表の選択の列のセルにはタグ・slotを持てません".into());
        }
        if first.is_some() {
            selectable = true;
            if cell["text"] != "" {
                return Err("表の選べる行の選択の列のセルは文字を空にしてください".into());
            }
        }
    }
    if !selectable {
        return Err("表に選べる行（機器のslotのセルのある行）がありません".into());
    }
    Ok(())
}

/// 面の図形（塗りと枠線を持つ矩形・楕円・多角形）かどうかの唯一の判定。新しい面の図形はここに足す。
fn is_area_shape(shape: &Value) -> bool {
    shape["type"] == "rectangle" || shape["type"] == "ellipse" || shape["type"] == "polygon"
}

/// 多角形の一直線の判定に使う許容差。TypeScript と同じ値。
const POLYGON_COLLINEAR_EPSILON: f64 = 1e-9;

/// 多角形の頂点を検証する（schema の後に呼ぶ）。TypeScript の `validatePolygonPoints` と
/// 同じ規則・同じ演算順（`mul_add` を使わない）。
fn validate_polygon_points(points: &[Value]) -> Result<(), String> {
    if points.len() < 3 || points.len() > 64 {
        return Err("多角形の頂点は3〜64個です".into());
    }
    let mut coords = Vec::with_capacity(points.len());
    for p in points {
        let (Some(x), Some(y)) = (p["x"].as_f64(), p["y"].as_f64()) else {
            return Err("多角形の頂点は0以上1以下の有限の値です".into());
        };
        if !x.is_finite()
            || !y.is_finite()
            || !(0.0..=1.0).contains(&x)
            || !(0.0..=1.0).contains(&y)
        {
            return Err("多角形の頂点は0以上1以下の有限の値です".into());
        }
        coords.push((x, y));
    }
    let (mut min_x, mut max_x, mut min_y, mut max_y) =
        (coords[0].0, coords[0].0, coords[0].1, coords[0].1);
    for &(x, y) in &coords {
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    if min_x != 0.0 || max_x != 1.0 || min_y != 0.0 || max_y != 1.0 {
        return Err("多角形の頂点の外接矩形は枠（0〜1）に一致させてください".into());
    }
    for (i, a) in coords.iter().enumerate() {
        let b = coords[(i + 1) % coords.len()];
        if a.0 == b.0 && a.1 == b.1 {
            return Err("多角形の隣り合う頂点が同じです".into());
        }
    }
    if coords
        .iter()
        .all(|&(x, y)| (x - y).abs() < POLYGON_COLLINEAR_EPSILON)
        || coords
            .iter()
            .all(|&(x, y)| (x + y - 1.0).abs() < POLYGON_COLLINEAR_EPSILON)
    {
        return Err("多角形の頂点がすべて一直線上にあります".into());
    }
    Ok(())
}

fn validate_image_crop(value: &Value, image: &Value) -> Result<(), String> {
    if let Some(crop) = image.get("crop") {
        let asset = value["assets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|asset| asset["id"] == image["assetId"])
            .unwrap();
        let x = crop["x"].as_f64().unwrap();
        let y = crop["y"].as_f64().unwrap();
        let width = crop["width"].as_f64().unwrap();
        let height = crop["height"].as_f64().unwrap();
        let epsilon = 16.0 * f64::EPSILON;
        let source_width = asset["width"].as_f64().unwrap();
        let source_height = asset["height"].as_f64().unwrap();
        if x + width > 1.0 + epsilon
            || y + height > 1.0 + epsilon
            || width.min(1.0 - x) * source_width < 1.0 - epsilon * source_width
            || height.min(1.0 - y) * source_height < 1.0 - epsilon * source_height
        {
            return Err("切出し範囲は画像の内側・元画像の1画素以上にしてください。".into());
        }
    }
    Ok(())
}

fn normalize_project_text(value: &mut Value) {
    for key in ["screens", "symbols"] {
        let Some(owners) = value.get_mut(key).and_then(Value::as_array_mut) else {
            continue;
        };
        for owner in owners {
            let Some(objects) = owner.get_mut("objects").and_then(Value::as_array_mut) else {
                continue;
            };
            for object in objects {
                let Some(shape) = object.get_mut("shape") else {
                    continue;
                };
                // Symbol 配置の、配置ごとの文言（#345）。
                if shape.get("type").and_then(Value::as_str) == Some("symbol") {
                    let values = shape.get_mut("textValues").and_then(Value::as_object_mut);
                    for owner in values.into_iter().flat_map(|map| map.values_mut()) {
                        normalize_text_owner(owner);
                    }
                    continue;
                }
                // Text の文言と、面の図形の文字（#305）。画面切替ボタンの label は文字列で別の型なので、種類で分ける。
                let target = if shape.get("type").and_then(Value::as_str) == Some("text") {
                    Some(shape)
                } else if is_area_shape(shape) {
                    shape.get_mut("label").filter(|label| label.is_object())
                } else {
                    None
                };
                if let Some(owner) = target {
                    normalize_text_owner(owner);
                }
            }
        }
    }
}

/// `text` と `textTranslations` の改行を LF に直す。
fn normalize_text_owner(owner: &mut Value) {
    if let Some(text) = owner.get_mut("text") {
        normalize_text_newlines(text);
    }
    if let Some(map) = owner
        .get_mut("textTranslations")
        .and_then(Value::as_object_mut)
    {
        for text in map.values_mut() {
            normalize_text_newlines(text);
        }
    }
}

/// Symbol の配置ごとの文言（#345、docs/design/graphics/symbol-text-argument.md）の宣言・
/// 参照・値の照合。宣言の id は定義の中だけで一意（Project 全体の id の検査には入れない）。
/// TS の `validateSymbolTexts` と同じ順と文言。
fn validate_symbol_texts(project: &Value) -> Result<(), String> {
    let mut declared: HashMap<&str, HashSet<&str>> = HashMap::new();
    for definition in project["symbols"].as_array().unwrap() {
        let mut ids = HashSet::new();
        let mut names = HashSet::new();
        for argument in definition["textArguments"].as_array().into_iter().flatten() {
            if !ids.insert(argument["id"].as_str().unwrap()) {
                return Err("「配置ごとの文言」の宣言の ID が重複しています".into());
            }
            if !names.insert(argument["name"].as_str().unwrap()) {
                return Err("「配置ごとの文言」の宣言の名前が重複しています".into());
            }
        }
        for object in definition["objects"].as_array().unwrap() {
            if let Some(id) = text_argument_of(&object["shape"]) {
                if !ids.contains(id) {
                    return Err("文字が指す「配置ごとの文言」の宣言が見つかりません".into());
                }
            }
        }
        declared.insert(definition["id"].as_str().unwrap(), ids);
    }
    for screen in project["screens"].as_array().unwrap() {
        for object in screen["objects"].as_array().unwrap() {
            let shape = &object["shape"];
            if text_argument_of(shape).is_some() {
                return Err("「配置ごとの文言」は共有定義の中の文字にだけ付けられます".into());
            }
            let Some(values) = shape.get("textValues").and_then(Value::as_object) else {
                continue;
            };
            let ids = shape["symbolId"].as_str().and_then(|id| declared.get(id));
            if !values
                .keys()
                .all(|id| ids.is_some_and(|ids| ids.contains(id.as_str())))
            {
                return Err("Symbol 配置の文言に、定義に無い宣言の値があります".into());
            }
        }
    }
    Ok(())
}

/// Text か図形の文字が指す「配置ごとの文言」の宣言の id。
fn text_argument_of(shape: &Value) -> Option<&str> {
    let owner = if shape["type"] == "text" {
        shape
    } else {
        shape.get("label")?
    };
    owner.get("textArgument")?["argumentId"].as_str()
}

/// `owner["text"]` の CR・CRLF・U+2028・U+2029 を LF に直す。TypeScript の `normalizeTextNewlines` と同じ。
fn normalize_text_newlines(value: &mut Value) {
    if let Some(text) = value.as_str().filter(|text| {
        text.contains('\r') || text.contains('\u{2028}') || text.contains('\u{2029}')
    }) {
        let normalized = text
            .replace("\r\n", "\n")
            .replace(['\r', '\u{2028}', '\u{2029}'], "\n");
        *value = Value::String(normalized);
    }
}

impl Project {
    pub fn id(&self) -> &str {
        self.0["manifest"]["projectId"].as_str().unwrap()
    }

    /// The checked Project document, read-only (for host checks such as the
    /// operation write's resolution, which read parts no typed view covers).
    ///
    /// 画面のひな形は行ごとの画面に展開してある（保存した形は `saved_value`）。
    pub fn as_value(&self) -> &Value {
        &self.0
    }

    /// 保存した形の Project（画面のひな形と表の行を持つ）。保存・版の変換・digest に使う。
    pub fn saved_value(&self) -> &Value {
        self.1.as_deref().unwrap_or(&self.0)
    }

    pub fn revision(&self) -> u64 {
        // 共通 schema が JS safe integer に制限する。JSON の 1.0 も整数として受理する。
        self.0["manifest"]["projectRevision"].as_f64().unwrap() as u64
    }

    /// The Project's desired recording plan document, if it has one.
    pub fn recording_plan(&self) -> Option<&Value> {
        self.0.get("recordingPlan")
    }

    /// The `planId` of the Project's desired recording plan, if it has one.
    pub fn recording_plan_id(&self) -> Option<&str> {
        self.0.get("recordingPlan")?["planId"].as_str()
    }

    /// 画面の Text・液位の結合と、表の結合したセル（行優先の順）の結合。
    /// 表は同じ object_id で複数返すことがある。
    pub fn text_bindings(&self) -> Vec<TextBinding> {
        self.0["screens"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|screen| {
                screen["objects"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .flat_map(move |object| {
                        let shape = &object["shape"];
                        let bindings: Vec<&Value> = if shape["type"] == "table" {
                            shape["cells"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .flat_map(|row| row.as_array().into_iter().flatten())
                                .filter_map(|cell| cell.get("binding"))
                                .collect()
                        } else {
                            // 図形の塗りの `binding` と、図形の中の文字の `label.binding`（#598 S3）。
                            shape
                                .get("binding")
                                .into_iter()
                                .chain(shape.get("label").and_then(|label| label.get("binding")))
                                .collect()
                        };
                        bindings.into_iter().map(move |binding| TextBinding {
                            screen_id: screen["id"].as_str().unwrap().into(),
                            object_id: object["id"].as_str().unwrap().into(),
                            external_name: binding["externalName"].as_str().unwrap().into(),
                        })
                    })
            })
            .collect()
    }
    pub fn from_json(input: &str) -> Result<Self, String> {
        let mut value: Value = serde_json::from_str(input).map_err(|e| e.to_string())?;
        if value["manifest"]["schemaVersion"].as_str() == Some("0.1.0") {
            LEGACY_VALIDATOR
                .validate(&value)
                .map_err(|e| e.to_string())?;
            value["manifest"]["schemaVersion"] = Value::String("0.37.0".into());
            value["manifest"]["minRuntimeVersion"] = Value::String("0.37.0".into());
            for screen in value["screens"].as_array_mut().unwrap() {
                screen["background"] = Value::String("#0b1220".into());
                screen["folders"] = serde_json::json!([]);
                screen["groups"] = serde_json::json!([]);
                for object in screen["objects"].as_array_mut().unwrap() {
                    object["rotation"] = serde_json::json!(0);
                    if object["shape"]["type"] == "text" {
                        object["shape"]["style"] = serde_json::json!({"fontSize":(object["height"].as_f64().unwrap() * 0.7).min(512.0),"fontWeight":"normal","align":"left"});
                    }
                    // 旧形式の移行。旧形式に無い図形を足しても対象を広げない。
                    if object["shape"]["type"] == "rectangle"
                        || object["shape"]["type"] == "ellipse"
                    {
                        object["shape"]["paint"] = serde_json::json!({"fill":{"enabled":true,"paint":{"type":"solid","color":object["fill"].clone(),"alpha":1}},"stroke":null});
                        object.as_object_mut().unwrap().remove("fill");
                    }
                }
            }
            value["symbols"] = serde_json::json!([]);
            value["assets"] = serde_json::json!([]);
        }
        if let Some(version) = value["manifest"]["schemaVersion"].as_str() {
            if !SAVED_VERSIONS.contains(&version) {
                return Err(format!(
                    "Project の版 {} は開けません（開ける版: 0.1.0・{}）",
                    version.chars().take(40).collect::<String>(),
                    SAVED_VERSIONS.join("・")
                ));
            }
        }
        normalize_project_text(&mut value);
        VALIDATOR.validate(&value).map_err(|e| e.to_string())?;
        // 画面のひな形（#536）を展開する。以降の検査は、展開後の画面に、`template` の
        // 欄を外したひな形の画面を足した形（`check`）に当てる。
        let saved = value;
        let expansion = screen_template::expand(&saved)?;
        if let Some(expansion) = &expansion {
            VALIDATOR.validate(&expansion.runtime).map_err(|e| {
                screen_template::locate(
                    &expansion.origins,
                    &e.instance_path.to_string(),
                    &e.to_string(),
                )
            })?;
        }
        let value = expansion
            .as_ref()
            .map_or(&saved, |expansion| &expansion.check);
        if let Some(plan) = value.get("recordingPlan") {
            recording_plan::validate_recording_plan(plan)
                .map_err(|_| "記録希望設定の形式・重複・予算を確認してください".to_string())?;
        }
        let definitions = value
            .get("trends")
            .cloned()
            .unwrap_or_else(|| serde_json::json!([]));
        trend_definitions::validate_trend_definitions(
            &serde_json::json!({"version":1,"kind":"trendDefinitions","definitions":definitions}),
        )
        .map_err(|_| "トレンド定義の形式・重複・予算を確認してください".to_string())?;
        let trend_ids: HashSet<&str> = value["trends"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|row| row["id"].as_str().unwrap())
            .collect();
        for owner in value["screens"]
            .as_array()
            .unwrap()
            .iter()
            .chain(value["symbols"].as_array().unwrap())
        {
            for object in owner["objects"].as_array().unwrap() {
                if object["shape"]["type"] != "trend" {
                    continue;
                }
                if owner.get("background").is_none() {
                    return Err("Symbol定義にはトレンドを配置できません".into());
                }
                if !trend_ids.contains(object["shape"]["trendId"].as_str().unwrap()) {
                    return Err("トレンドの参照先が見つかりません".into());
                }
            }
        }
        let mut ids = HashSet::new();
        ids.insert(value["manifest"]["projectId"].as_str().unwrap());
        let used_assets = referenced_assets(value);
        let mut asset_ids = HashSet::new();
        let mut hashes = HashSet::new();
        let mut total_bytes = 0u64;
        for asset in value["assets"].as_array().unwrap() {
            let id = asset["id"].as_str().unwrap();
            if !ids.insert(id) {
                return Err("ID が重複しています".into());
            }
            asset_ids.insert(id);
            if !hashes.insert(asset["sha256"].as_str().unwrap()) {
                return Err("同じ画像hashの資産宣言が重複しています".into());
            }
            if asset["width"].as_f64().unwrap() * asset["height"].as_f64().unwrap() > 16_000_000.0 {
                return Err("画像は1600万画素以下にしてください".into());
            }
            total_bytes += asset["byteLength"].as_f64().unwrap() as u64;
            if !used_assets.contains(id) {
                return Err("未使用の画像資産宣言があります".into());
            }
        }
        if total_bytes > 64 * 1024 * 1024 {
            return Err("Projectの画像容量が64MiBを超えています".into());
        }
        if !used_assets.is_subset(&asset_ids) {
            return Err("画像の資産が見つかりません".into());
        }
        for definition in value["symbols"].as_array().unwrap() {
            let mut names = HashSet::new();
            for slot in definition["readSlots"].as_array().into_iter().flatten() {
                if !names.insert(slot["name"].as_str().unwrap()) {
                    return Err("Symbolの読取slot名が重複しています".into());
                }
            }
        }
        validate_symbol_texts(value)?;
        let symbols: HashSet<_> = value["symbols"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["id"].as_str().unwrap())
            .collect();
        for screen in value["screens"]
            .as_array()
            .unwrap()
            .iter()
            .chain(value["symbols"].as_array().unwrap())
        {
            if !ids.insert(screen["id"].as_str().unwrap()) {
                return Err("ID が重複しています".into());
            }
            let folders: HashMap<_, _> = screen["folders"]
                .as_array()
                .unwrap()
                .iter()
                .map(|folder| (folder["id"].as_str().unwrap(), folder))
                .collect();
            let mut folder_orders = HashSet::new();
            for folder in screen["folders"].as_array().unwrap() {
                if !ids.insert(folder["id"].as_str().unwrap()) {
                    return Err("ID が重複しています".into());
                }
                if !folder_orders.insert(folder["order"].as_f64().unwrap() as u64) {
                    return Err("フォルダーの order が重複しています".into());
                }
                let mut visited = HashSet::new();
                let mut current = Some(folder);
                while let Some(item) = current {
                    if !visited.insert(item["id"].as_str().unwrap()) {
                        return Err("フォルダーの親に循環があります".into());
                    }
                    if visited.len() > MAX_FOLDER_DEPTH {
                        return Err("フォルダーの階層は16段までです".into());
                    }
                    current = if let Some(parent) = item.get("parentId").and_then(Value::as_str) {
                        Some(
                            *folders
                                .get(parent)
                                .ok_or("同じ所有先の親フォルダーが見つかりません")?,
                        )
                    } else {
                        None
                    };
                }
            }
            if let Some(image) = screen.get("backgroundImage") {
                validate_image_crop(value, image)?;
            }
            let mut orders = HashSet::new();
            for object in screen["objects"].as_array().unwrap() {
                if let Some(folder) = object.get("folderId").and_then(Value::as_str) {
                    if !folders.contains_key(folder) {
                        return Err("同じ所有先の所属フォルダーが見つかりません".into());
                    }
                }
                if !ids.insert(object["id"].as_str().unwrap()) {
                    return Err("ID が重複しています".into());
                }
                let shape = &object["shape"];
                if shape["type"] == "image" {
                    validate_image_crop(value, shape)?;
                }

                if is_area_shape(shape) && shape["paint"]["fill"]["paint"]["type"] == "pattern" {
                    let pattern = &shape["paint"]["fill"]["paint"];
                    if pattern["size"].as_f64().unwrap()
                        > pattern["spacing"].as_f64().unwrap() / 2.0
                    {
                        return Err("模様の太さは間隔の半分以下にしてください。".into());
                    }
                }

                if is_area_shape(shape)
                    && shape["paint"]["fill"]["paint"]["type"] == "radialGradient"
                {
                    let paint = &shape["paint"]["fill"]["paint"];
                    let radius = paint["radius"].as_f64().unwrap();
                    let x = paint["center"]["x"].as_f64().unwrap();
                    let y = paint["center"]["y"].as_f64().unwrap();
                    let width = object["width"].as_f64().unwrap();
                    let height = object["height"].as_f64().unwrap();
                    if [
                        width * (x - radius),
                        width * (x + radius),
                        height * (y - radius),
                        height * (y + radius),
                    ]
                    .iter()
                    .any(|v| !v.is_finite())
                    {
                        return Err(
                            "放射グラデーションの描画座標が有限の範囲を超えています。".into()
                        );
                    }
                }
                if is_area_shape(shape)
                    && shape["paint"]["fill"]["paint"]["type"] == "linearGradient"
                {
                    let width = object["width"].as_f64().unwrap();
                    let height = object["height"].as_f64().unwrap();
                    let radians = shape["paint"]["fill"]["paint"]["angle"]
                        .as_f64()
                        .unwrap()
                        .to_radians();
                    let clean = |v: f64| if v.abs() < 1e-12 { 0.0 } else { v };
                    let ux = clean(radians.cos());
                    let uy = clean(radians.sin());
                    let half = (width / 2.0) * ux.abs() + (height / 2.0) * uy.abs();
                    let dx = half * ux;
                    let dy = half * uy;
                    if [
                        width / 2.0 - dx,
                        height / 2.0 - dy,
                        width / 2.0 + dx,
                        height / 2.0 + dy,
                    ]
                    .iter()
                    .any(|v| !v.is_finite())
                    {
                        return Err("グラデーションの描画座標が有限の範囲を超えています。".into());
                    }
                }

                if symbols.contains(screen["id"].as_str().unwrap())
                    && shape.get("boolColor").is_some()
                {
                    return Err("Symbol 定義内の図形にはタグの色を設定できません".into());
                }
                // 図形の中の文字の状態表示は画面直下だけ（#598 D2=A）。schema で binding と表示は揃う。
                if symbols.contains(screen["id"].as_str().unwrap())
                    && shape
                        .get("label")
                        .and_then(|label| label.get("binding"))
                        .is_some()
                {
                    return Err(
                        "Symbol 定義内の図形の文字にはタグの状態表示を設定できません".into(),
                    );
                }
                if symbols.contains(screen["id"].as_str().unwrap())
                    && shape.get("binding").is_some()
                {
                    return Err("Symbol 定義内の直接タグ割り当てには対応していません".into());
                }
                if shape.get("press").is_some()
                    && (shape["type"] != "text" || shape.get("slotBinding").is_none())
                {
                    return Err("押すと書く指定はslotのあるTextだけに設定できます".into());
                }
                if shape["type"] == "switch" {
                    // #312 W2a: 機器の文脈が要るので Symbol 定義の中だけ。指す slot は bool・state。
                    if !symbols.contains(screen["id"].as_str().unwrap()) {
                        return Err("切替スイッチは共有定義の中だけに置けます".into());
                    }
                    // 宣言が無い slot は下の slotBinding の検査で断る。
                    if screen["readSlots"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|slot| {
                            slot["name"] == shape["slotBinding"]["slotName"]
                                && slot["type"] != "bool"
                                && slot["type"] != "state"
                        })
                    {
                        return Err("切替スイッチにはboolかstateのslotが必要です".into());
                    }
                }
                if shape.get("equipmentProperty").is_some()
                    && !symbols.contains(screen["id"].as_str().unwrap())
                {
                    return Err("機器情報は共有定義内のTextだけに設定できます".into());
                }
                if let Some(binding) = shape.get("slotBinding") {
                    if !symbols.contains(screen["id"].as_str().unwrap()) {
                        return Err("slot表示は共有定義内のTextだけに設定できます".into());
                    }
                    if !screen["readSlots"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|slot| slot["name"] == binding["slotName"])
                    {
                        return Err("Symbolの読取slot宣言が見つかりません".into());
                    }
                }
                if shape["type"] == "level" {
                    let (min, max) = (shape["min"].as_f64(), shape["max"].as_f64());
                    if !matches!((min, max), (Some(min), Some(max)) if min.is_finite() && max.is_finite() && min < max)
                    {
                        return Err("液位の下限は上限より小さくしてください".into());
                    }
                    if let Some(binding) = shape.get("slotBinding") {
                        if !screen["readSlots"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .any(|slot| {
                                slot["name"] == binding["slotName"] && slot["type"] == "number"
                            })
                        {
                            return Err("液位にはnumberのslotが必要です".into());
                        }
                    }
                }
                if shape["type"] == "table" {
                    let (rows, columns) = (
                        shape["rows"].as_array().map_or(0, Vec::len),
                        shape["columns"].as_array().map_or(0, Vec::len),
                    );
                    let cells = shape["cells"].as_array();
                    if !cells.is_some_and(|cells| {
                        cells.len() == rows
                            && cells
                                .iter()
                                .all(|row| row.as_array().is_some_and(|row| row.len() == columns))
                    }) {
                        return Err("表のセルの数を行と列の数に合わせてください".into());
                    }
                    let table_cells = || {
                        cells
                            .into_iter()
                            .flatten()
                            .flat_map(|row| row.as_array().into_iter().flatten())
                    };
                    if table_cells().any(|cell| {
                        cell.get("format").is_some()
                            && cell.get("binding").is_none()
                            && cell.get("slotBinding").is_none()
                            && cell.get("equipmentSlot").is_none()
                    }) {
                        return Err("表のセルの書式はタグかslotのあるセルだけに付けられます".into());
                    }
                    if table_cells().any(|cell| {
                        cell.get("boolDisplay").is_some()
                            && (cell.get("binding").is_none() || cell.get("format").is_some())
                    }) {
                        return Err(
                            "表のセルのbool表示はタグのあるセルだけに付けられ、書式と同時に持てません"
                                .into(),
                        );
                    }
                    if table_cells().any(|cell| {
                        cell.get("stateTarget").is_some()
                            && cell.get("boolDisplay").is_none()
                            && cell.get("stateColors").is_none()
                    }) {
                        return Err(
                            "状態の色の使い先はbool表示か状態の色のあるセルだけに付けられます"
                                .into(),
                        );
                    }
                    let in_symbol = symbols.contains(screen["id"].as_str().unwrap());
                    if in_symbol && table_cells().any(|cell| cell.get("boolDisplay").is_some()) {
                        return Err("Symbol 定義内の表のセルにはbool表示を設定できません".into());
                    }
                    if in_symbol && table_cells().any(|cell| cell.get("binding").is_some()) {
                        return Err("Symbol 定義内の直接タグ割り当てには対応していません".into());
                    }
                    if in_symbol && table_cells().any(|cell| cell.get("equipmentSlot").is_some()) {
                        return Err("表のセルの機器のslotは画面直下の表だけに設定できます".into());
                    }
                    if table_cells().any(|cell| {
                        cell.get("press").is_some()
                            && cell.get("slotBinding").is_none()
                            && cell.get("equipmentSlot").is_none()
                    }) {
                        return Err("押すと書く指定はslotのあるセルだけに設定できます".into());
                    }
                    validate_table_select(shape, in_symbol, columns)?;
                    let read_slots = || screen["readSlots"].as_array().into_iter().flatten();
                    for cell in table_cells() {
                        let Some(binding) = cell.get("slotBinding") else {
                            continue;
                        };
                        if !in_symbol {
                            return Err("表のセルのslotは共有定義内の表だけに設定できます".into());
                        }
                        let Some(slot) =
                            read_slots().find(|slot| slot["name"] == binding["slotName"])
                        else {
                            return Err("Symbolの読取slot宣言が見つかりません".into());
                        };
                        if cell.get("stateColors").is_some()
                            && slot["type"] != "bool"
                            && slot["type"] != "state"
                        {
                            return Err("状態の色に従う指定にはboolかstateのslotが必要です".into());
                        }
                    }
                }
                if shape.get("stateColors").is_some()
                    && !screen["readSlots"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|slot| {
                            slot["name"] == shape["slotBinding"]["slotName"]
                                && (slot["type"] == "bool" || slot["type"] == "state")
                        })
                {
                    return Err("状態の色に従う指定にはboolかstateのslotが必要です".into());
                }
                if let Some(state_color) = shape.get("stateColor") {
                    let owner_in_symbol = symbols.contains(screen["id"].as_str().unwrap());
                    let source = screen["objects"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|item| item["id"] == state_color["textId"]);
                    // A definition follows a state-colored slot Text; a screen follows a
                    // bound Text with `boolDisplay` on the same screen.
                    if !source.is_some_and(|source| {
                        let source_shape = &source["shape"];
                        if source_shape["type"] != "text" {
                            return false;
                        }
                        if !owner_in_symbol {
                            return source_shape.get("boolDisplay").is_some()
                                && source_shape.get("binding").is_some();
                        }
                        source_shape.get("stateColors").is_some()
                            && screen["readSlots"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .any(|slot| {
                                    slot["name"] == source_shape["slotBinding"]["slotName"]
                                        && (slot["type"] == "bool" || slot["type"] == "state")
                                })
                    }) {
                        return Err(
                            "状態色の配色元Textが見つからないか、状態の色に従うTextではありません"
                                .into(),
                        );
                    }
                    if shape["type"] != "polyline"
                        && (shape["paint"]["fill"]["enabled"] != true
                            || shape["paint"]["fill"]["paint"]["type"] != "solid")
                    {
                        return Err("状態色の追従には有効な単色塗りが必要です".into());
                    }
                }
                if let Some(bool_color) = shape.get("boolColor") {
                    if shape["type"] != "polyline"
                        && (shape["paint"]["fill"]["enabled"] != true
                            || shape["paint"]["fill"]["paint"]["type"] != "solid")
                    {
                        return Err("タグの色には有効な単色塗りが必要です".into());
                    }
                    let unknown = bool_color["unknownColor"].as_str().unwrap().to_lowercase();
                    if ["true", "false"].iter().any(|key| {
                        bool_color[key]["color"].as_str().unwrap().to_lowercase() == unknown
                    }) {
                        return Err("取得不能の色は真・偽の色と別の色にしてください".into());
                    }
                }
                if shape["type"] == "symbol"
                    && !symbols.contains(shape["symbolId"].as_str().unwrap())
                {
                    return Err("Symbol 定義が見つかりません".into());
                }
                if shape["type"] == "polygon" {
                    validate_polygon_points(shape["points"].as_array().unwrap())?;
                }
                if shape["type"] == "polyline" {
                    let points = shape["points"].as_array().unwrap();
                    if points.iter().all(|p| {
                        p["x"].as_f64() == points[0]["x"].as_f64()
                            && p["y"].as_f64() == points[0]["y"].as_f64()
                    }) {
                        return Err("線には異なる2点が必要です".into());
                    }
                }
                if !orders.insert(object["order"].as_f64().expect("schema validated number") as u64)
                {
                    return Err("同一画面の order が重複しています".into());
                }
            }
        }
        validate_groups(value, &mut ids)?;
        connections::validate(value)?;
        equipment::validate(value, &mut ids)?;
        validate_screen_views(value)?;
        validate_nav_buttons(value)?;
        validate_page_lists(value)?;
        validate_event_lists(value)?;
        validate_screen_text_displays(value)?;
        validate_operator_frame(value)?;
        alarms::validate(value)?;
        automations::validate(value)?;
        Ok(match expansion {
            Some(expansion) => Self(expansion.runtime, Some(Box::new(saved))),
            None => Self(saved, None),
        })
    }

    /// 初期開発用 JSON。0.1.0 は読込時に移行する。archive export はまだ行わない。
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self.saved_value()).expect("validated JSON") + "\n"
    }
}

/// One level only. Count hidden objects and Symbol children, without recursive rendering.
fn validate_groups<'a>(project: &'a Value, ids: &mut HashSet<&'a str>) -> Result<(), String> {
    for screen in project["screens"].as_array().unwrap() {
        let mut objects: Vec<_> = screen["objects"].as_array().unwrap().iter().collect();
        objects.sort_by(|a, b| {
            a["order"]
                .as_f64()
                .unwrap()
                .total_cmp(&b["order"].as_f64().unwrap())
        });
        let positions: HashMap<_, _> = objects
            .iter()
            .enumerate()
            .map(|(index, object)| (object["id"].as_str().unwrap(), index))
            .collect();
        let mut assigned = HashSet::new();
        for group in screen["groups"].as_array().unwrap() {
            if !ids.insert(group["id"].as_str().unwrap()) {
                return Err("ID が重複しています".into());
            }
            let members = group["memberIds"].as_array().unwrap();
            let start = *positions
                .get(members[0].as_str().unwrap())
                .ok_or("グループの配置が見つかりません")?;
            let folder = objects[start].get("folderId");
            for (index, member) in members.iter().enumerate() {
                let id = member.as_str().unwrap();
                if !assigned.insert(id) {
                    return Err("配置は複数グループに所属できません".into());
                }
                if positions.get(id) != Some(&(start + index)) {
                    return Err("グループは描画順で連続する配置を指定してください".into());
                }
                if objects[start + index].get("folderId") != folder {
                    return Err("グループは同じフォルダーの配置を指定してください".into());
                }
            }
        }
    }
    Ok(())
}

/// 画面直下の Text の `boolDisplay`・`stateDisplay` と、図形の中の文字（`label`）の表示（#598）の
/// 意味の検査。schema の後に呼ぶ。`stateDisplay` の取得不能の色は状態の色と別の色（大文字小文字を
/// 区別しない）、状態の行の値（ビット）は重複しない。TS の `validateScreenTextDisplays` と同じ理由で拒否する。
/// 既存の Text の `boolDisplay` の同じ色は、保存済みプロジェクトを開けるよう拒否しない（Inspector で警告）。
/// `label.boolDisplay` は新しい項目なので、図形の `boolColor`（#343）と同じく同じ色を拒否する。
/// 仕様: docs/design/graphics/state-text.md
fn validate_screen_text_displays(project: &Value) -> Result<(), String> {
    let color = |label: &Value| label["color"].as_str().unwrap().to_lowercase();
    let state_display = |display: &Value| -> Result<(), String> {
        let rows = display["rows"].as_array().unwrap();
        let mut matches = HashSet::new();
        for row in rows {
            // JSON 1.0 is a schema integer too, so compare by numeric value.
            if !matches.insert(row["match"].as_f64().unwrap() as i64) {
                return Err("状態の行の値（ビット）が重複しています".into());
            }
        }
        let unknown = display["unknownColor"].as_str().unwrap().to_lowercase();
        if rows
            .iter()
            .chain([&display["otherwise"]])
            .any(|label| color(label) == unknown)
        {
            return Err("取得不能の色は状態の行・該当なしの色と別の色にしてください".into());
        }
        Ok(())
    };
    for screen in project["screens"].as_array().unwrap() {
        for object in screen["objects"].as_array().unwrap() {
            let shape = &object["shape"];
            if shape["type"] == "text" {
                if let Some(display) = shape.get("stateDisplay") {
                    state_display(display)?;
                }
                continue;
            }
            let Some(label) = shape.get("label").filter(|label| label.is_object()) else {
                continue;
            };
            if let Some(display) = label.get("stateDisplay") {
                state_display(display)?;
            }
            if let Some(display) = label.get("boolDisplay") {
                let unknown = display["unknownColor"].as_str().unwrap().to_lowercase();
                if [&display["true"], &display["false"]]
                    .iter()
                    .any(|state| color(state) == unknown)
                {
                    return Err("取得不能の色は真・偽の色と別の色にしてください".into());
                }
            }
        }
    }
    Ok(())
}

/// 画面切替ボタンの行き先の画面が存在すること。自身の画面を行き先にしてよい。
/// 戻る・進む・アラーム一覧（`alarmList`）・操作履歴（`operationList`）・ブザー停止（`silenceBuzzer`）・印刷（`print`）は画面を指さないので、形は schema だけで検査する。
/// 次・前のページ（`nextPage`・`previousPage`）はひな形の展開が行のページに置き換えるので、
/// ここに残っていれば普通の画面のボタンで、行き先が決まらない。
/// 仕様: docs/design/graphics/nav-button.md
fn validate_nav_buttons(project: &Value) -> Result<(), String> {
    let screens = project["screens"].as_array().unwrap();
    let ids: HashSet<&str> = screens.iter().map(|s| s["id"].as_str().unwrap()).collect();
    for screen in screens {
        for object in screen["objects"].as_array().unwrap() {
            let shape = &object["shape"];
            if shape["type"] != "navButton" {
                continue;
            }
            match shape["target"]["kind"].as_str() {
                Some("screen") => {}
                Some("nextPage" | "previousPage") => {
                    return Err("「次のページ」「前のページ」の行き先は、ひな形の画面のボタンにだけ指定できます".into());
                }
                _ => continue,
            }
            if !ids.contains(shape["target"]["screenId"].as_str().unwrap()) {
                return Err("画面切替ボタンの行き先の画面が見つかりません".into());
            }
        }
    }
    Ok(())
}

/// 画面の一覧（`pageList`）に並べる画面が存在し、運転表示の枠のヘッダー・フッターでないこと。
/// ひな形の画面は、展開が行のページに置き換えてからここへ来る。
/// 仕様: docs/design/graphics/page-list.md
fn validate_page_lists(project: &Value) -> Result<(), String> {
    let screens = project["screens"].as_array().unwrap();
    let ids: HashSet<&str> = screens.iter().map(|s| s["id"].as_str().unwrap()).collect();
    let frame = &project["operatorFrame"];
    let framed = [&frame["headerScreenId"], &frame["footerScreenId"]];
    for object in screens
        .iter()
        .flat_map(|s| s["objects"].as_array().unwrap())
    {
        if object["shape"]["type"] != "pageList" {
            continue;
        }
        for id in object["shape"]["screenIds"].as_array().unwrap() {
            if !ids.contains(id.as_str().unwrap()) {
                return Err("画面の一覧に並べる画面が見つかりません".into());
            }
            if framed.contains(&id) {
                return Err("ヘッダー・フッターの画面は画面の一覧に並べられません".into());
            }
        }
    }
    Ok(())
}

/// 警報・履歴の一覧は 1 画面に 8 個まで。出す表は Project にあること。形は schema が検査する。
/// 仕様: docs/design/graphics/event-list-part.md
fn validate_event_lists(project: &Value) -> Result<(), String> {
    let tables = project["alarms"]["tables"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    for screen in project["screens"].as_array().unwrap() {
        let lists: Vec<&Value> = screen["objects"]
            .as_array()
            .unwrap()
            .iter()
            .map(|object| &object["shape"])
            .filter(|shape| shape["type"] == "eventList")
            .collect();
        if lists.len() > 8 {
            return Err("警報の一覧は1つの画面に8個まで置けます".into());
        }
        if lists
            .iter()
            .filter_map(|shape| shape.get("table"))
            .any(|id| !tables.iter().any(|table| &table["id"] == id))
        {
            return Err("警報の一覧に出す警報の表が見つかりません".into());
        }
    }
    Ok(())
}

/// 運転表示の枠。指定した画面が存在し、開始・ヘッダー・フッターは別の画面で、
/// ヘッダー・フッターの画面は画面切替ボタンの行き先にできない。
/// 仕様: docs/design/graphics/operator-frame.md
fn validate_operator_frame(project: &Value) -> Result<(), String> {
    let frame = &project["operatorFrame"];
    if frame.is_null() {
        return Ok(());
    }
    let screens = project["screens"].as_array().unwrap();
    let ids: HashSet<&str> = screens.iter().map(|s| s["id"].as_str().unwrap()).collect();
    let mut used: Vec<&str> = Vec::new();
    for key in ["startScreenId", "headerScreenId", "footerScreenId"] {
        let Some(id) = frame[key].as_str() else {
            continue;
        };
        if !ids.contains(id) {
            return Err("運転表示の枠の画面が見つかりません".into());
        }
        if used.contains(&id) {
            return Err("運転表示の開始・ヘッダー・フッターは別の画面にしてください".into());
        }
        used.push(id);
    }
    let framed: Vec<&str> = ["headerScreenId", "footerScreenId"]
        .iter()
        .filter_map(|key| frame[*key].as_str())
        .collect();
    for screen in screens {
        for object in screen["objects"].as_array().unwrap() {
            let shape = &object["shape"];
            if shape["type"] == "navButton"
                && shape["target"]["kind"] == "screen"
                && framed.contains(&shape["target"]["screenId"].as_str().unwrap())
            {
                return Err("ヘッダー・フッターの画面は画面切替ボタンの行き先にできません".into());
            }
        }
    }
    Ok(())
}

fn validate_screen_views(project: &Value) -> Result<(), String> {
    let screens = project["screens"].as_array().unwrap();
    let symbols: HashMap<_, _> = project["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["id"].as_str().unwrap(),
                s["objects"].as_array().unwrap().len(),
            )
        })
        .collect();
    let mut costs = HashMap::new();
    let mut refs: HashMap<&str, Vec<&str>> = HashMap::new();
    for screen in screens {
        let id = screen["id"].as_str().unwrap();
        let mut cost = 0usize;
        for object in screen["objects"].as_array().unwrap() {
            let shape = &object["shape"];
            if shape["type"] == "screenView" {
                let target = shape["screenId"].as_str().unwrap();
                if target == id {
                    return Err("自分自身の画面は埋め込めません。".into());
                }
                refs.entry(id).or_default().push(target);
            } else {
                cost += 1;
                if shape["type"] == "symbol" {
                    cost += symbols[shape["symbolId"].as_str().unwrap()];
                }
            }
        }
        costs.insert(id, cost);
    }
    for (id, targets) in &refs {
        if targets.len() > 32 {
            return Err("画面内の埋込Viewは32件以下にしてください。".into());
        }
        let mut cost = costs[id];
        for target in targets {
            let target_cost = costs.get(target).ok_or("参照する画面が見つかりません。")?;
            if refs.contains_key(target) {
                return Err("埋込Viewを持つ画面は埋め込めません（入れ子・循環参照）。".into());
            }
            cost += 1 + target_cost;
        }
        if cost > 20_000 {
            return Err("埋込後の描画配置数は20,000件以下にしてください。".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conveyor_route_round_trips_and_rejects_invalid_counts_and_duplicate_vertices() {
        let project =
            Project::from_json(include_str!("../../../examples/conveyor.project.json")).unwrap();
        let mut json: Value = serde_json::from_str(&project.to_json()).unwrap();
        let path = "/screens/0/conveyor";
        assert_eq!(json.pointer(path).unwrap()["count"], 150);
        json.pointer_mut(path).unwrap()["count"] = serde_json::json!(151);
        assert!(Project::from_json(&json.to_string()).is_err());
        let route = json.pointer_mut(path).unwrap();
        route["count"] = serde_json::json!(1);
        route["points"][1] = route["points"][0].clone();
        assert!(Project::from_json(&json.to_string()).is_err());
    }

    #[test]
    fn saved_symbol_image_retains_unplaced_original_and_validates_crop() {
        let mut value: Value =
            serde_json::from_str(include_str!("../../../examples/symbol-image.project.json"))
                .unwrap();
        assert!(Project::from_json(&value.to_string()).is_ok());
        value["screens"][0]["objects"] = serde_json::json!([]);
        value["symbols"][0]["objects"][1]["visible"] = serde_json::json!(false);
        assert!(Project::from_json(&value.to_string()).is_ok());
        let mut missing = value.clone();
        missing["assets"] = serde_json::json!([]);
        assert!(Project::from_json(&missing.to_string()).is_err());
        value["symbols"][0]["objects"][1]["shape"]["crop"] =
            serde_json::json!({"x":0.5,"y":0,"width":0.5,"height":1});
        assert!(Project::from_json(&value.to_string()).is_ok());
        value["symbols"][0]["objects"][1]["shape"]["crop"] =
            serde_json::json!({"x":1,"y":0,"width":1,"height":1});
        assert!(Project::from_json(&value.to_string()).is_err());
    }

    #[test]
    fn image_reference_projection_matches_shared_low_level_cases() {
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/image-reference-cases.json"))
                .unwrap();
        for case in cases["cases"].as_array().unwrap() {
            let actual = referenced_assets(&case["project"]);
            let expected: HashSet<_> = case["expected"]
                .as_array()
                .unwrap()
                .iter()
                .map(|id| id.as_str().unwrap())
                .collect();
            assert_eq!(actual, expected, "{}", case["name"]);
        }
    }

    #[test]
    fn shared_state_color_contract() {
        let base: Value =
            serde_json::from_str(include_str!("../../../examples/state-color.project.json"))
                .unwrap();
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../examples/state-color-cases.json")).unwrap();
        for case in cases {
            let mut input = base.clone();
            let node = input
                .pointer_mut(case["target"].as_str().unwrap())
                .unwrap()
                .as_object_mut()
                .unwrap();
            let key = case["key"].as_str().unwrap();
            if case["remove"] == true {
                node.remove(key);
            } else {
                node.insert(key.into(), case["value"].clone());
            }
            assert_eq!(
                Project::from_json(&input.to_string()).is_ok(),
                case["valid"].as_bool().unwrap(),
                "{}",
                case["name"]
            );
        }
        let project = Project::from_json(&base.to_string()).unwrap();
        assert_eq!(Project::from_json(&project.to_json()).unwrap().0, project.0);
    }
    #[test]
    fn shared_numeric_format_contract() {
        let base: Value = serde_json::from_str(include_str!(
            "../../../examples/read-presentation.project.json"
        ))
        .unwrap();
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../examples/numeric-format-cases.json"))
                .unwrap();
        for case in cases {
            let mut input = base.clone();
            input
                .pointer_mut(case["target"].as_str().unwrap())
                .unwrap()
                .as_object_mut()
                .unwrap()
                .insert(case["key"].as_str().unwrap().into(), case["value"].clone());
            let parsed = Project::from_json(&input.to_string());
            assert_eq!(
                parsed.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{}",
                case["name"]
            );
            if let Ok(project) = parsed {
                assert_eq!(
                    Project::from_json(&project.to_json()).unwrap().0,
                    project.0,
                    "{}",
                    case["name"]
                );
            }
        }
    }
    #[test]
    fn shared_screen_bool_display_contract() {
        let base: Value = serde_json::from_str(include_str!(
            "../../../examples/read-presentation.project.json"
        ))
        .unwrap();
        let cases: Vec<Value> = serde_json::from_str(include_str!(
            "../../../examples/screen-bool-display-cases.json"
        ))
        .unwrap();
        for case in cases {
            let mut input = base.clone();
            let target = input
                .pointer_mut(case["target"].as_str().unwrap())
                .unwrap()
                .as_object_mut()
                .unwrap();
            target.insert(case["key"].as_str().unwrap().into(), case["value"].clone());
            for (key, value) in case["also"].as_object().into_iter().flatten() {
                target.insert(key.clone(), value.clone());
            }
            let parsed = Project::from_json(&input.to_string());
            assert_eq!(
                parsed.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{} {:?}",
                case["name"],
                parsed.as_ref().err()
            );
            if let Ok(project) = parsed {
                assert_eq!(
                    Project::from_json(&project.to_json()).unwrap().0,
                    project.0,
                    "{}",
                    case["name"]
                );
            }
        }
    }
    #[test]
    fn shared_state_text_contract() {
        let base: Value = serde_json::from_str(include_str!(
            "../../../examples/read-presentation.project.json"
        ))
        .unwrap();
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../examples/state-text-cases.json")).unwrap();
        for case in cases {
            let mut input = base.clone();
            let target = input
                .pointer_mut(case["target"].as_str().unwrap())
                .unwrap()
                .as_object_mut()
                .unwrap();
            for (key, value) in case["set"].as_object().unwrap() {
                target.insert(key.clone(), value.clone());
            }
            let parsed = Project::from_json(&input.to_string());
            assert_eq!(
                parsed.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{} {:?}",
                case["name"],
                parsed.as_ref().err()
            );
            if let Ok(project) = parsed {
                assert_eq!(
                    Project::from_json(&project.to_json()).unwrap().0,
                    project.0,
                    "{}",
                    case["name"]
                );
            }
        }
    }
    #[test]
    fn shared_state_blink_contract() {
        let base: Value = serde_json::from_str(include_str!(
            "../../../examples/read-presentation.project.json"
        ))
        .unwrap();
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../examples/state-blink-cases.json")).unwrap();
        for case in cases {
            let mut input = base.clone();
            for change in case["set"].as_array().unwrap() {
                let pointer = change[0].as_str().unwrap();
                let (parent, key) = pointer.rsplit_once('/').unwrap();
                match input.pointer_mut(parent).unwrap() {
                    Value::Array(items) => {
                        let index: usize = key.parse().unwrap();
                        if index == items.len() {
                            items.push(change[1].clone());
                        } else {
                            items[index] = change[1].clone();
                        }
                    }
                    Value::Object(map) => {
                        map.insert(key.into(), change[1].clone());
                    }
                    _ => panic!("{pointer}"),
                }
            }
            let parsed = Project::from_json(&input.to_string());
            assert_eq!(
                parsed.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{} {:?}",
                case["name"],
                parsed.as_ref().err()
            );
            if let Ok(project) = parsed {
                assert_eq!(
                    Project::from_json(&project.to_json()).unwrap().0,
                    project.0,
                    "{}",
                    case["name"]
                );
            }
        }
    }
    #[test]
    fn shared_level_contract() {
        let base: Value = serde_json::from_str(include_str!(
            "../../../examples/read-presentation.project.json"
        ))
        .unwrap();
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../examples/level-cases.json")).unwrap();
        for case in cases {
            let mut input = base.clone();
            input
                .pointer_mut(case["target"].as_str().unwrap())
                .unwrap()
                .as_array_mut()
                .unwrap()
                .push(case["object"].clone());
            let parsed = Project::from_json(&input.to_string());
            assert_eq!(
                parsed.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{} {:?}",
                case["name"],
                parsed.as_ref().err()
            );
            if let Ok(project) = parsed {
                assert_eq!(
                    Project::from_json(&project.to_json()).unwrap().0,
                    project.0,
                    "{}",
                    case["name"]
                );
            }
        }
    }
    /// 警報の一覧。仕様: docs/design/graphics/event-list-part.md
    #[test]
    fn shared_event_list_contract() {
        let base: Value =
            serde_json::from_str(include_str!("../../../examples/process.project.json")).unwrap();
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../examples/event-list-cases.json")).unwrap();
        for case in cases {
            let mut input = base.clone();
            if case.get("alarms").is_some_and(Value::is_null) {
                input.as_object_mut().unwrap().remove("alarms");
            }
            if let Some(tables) = case.get("tables") {
                input["alarms"]["tables"] = tables.clone();
            }
            if let Some(localization) = case.get("localization") {
                input["localization"] = localization.clone();
                input["manifest"]["schemaVersion"] = "0.38.0".into();
                input["manifest"]["minRuntimeVersion"] = "0.38.0".into();
            }
            let target = input
                .pointer_mut(case["target"].as_str().unwrap())
                .unwrap()
                .as_array_mut()
                .unwrap();
            for index in 0..case["count"].as_u64().unwrap_or(1) {
                let mut object = case["object"].clone();
                if index > 0 {
                    object["id"] = format!("0199f6aa-0000-7000-8000-00000000d{index:03}").into();
                    object["order"] = (980 + index).into();
                }
                target.push(object);
            }
            let parsed = Project::from_json(&input.to_string());
            assert_eq!(
                parsed.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{} {:?}",
                case["name"],
                parsed.as_ref().err()
            );
            match parsed {
                Ok(project) => assert_eq!(project.0, input, "{}", case["name"]),
                Err(error) => {
                    if let Some(expected) = case["error"].as_str() {
                        assert!(error.contains(expected), "{} {error}", case["name"]);
                    }
                }
            }
        }
    }
    #[test]
    fn shared_page_list_contract() {
        let base: Value = serde_json::from_str(include_str!(
            "../../../examples/read-presentation.project.json"
        ))
        .unwrap();
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../examples/page-list-cases.json")).unwrap();
        for case in cases {
            let mut input = base.clone();
            input["screens"][0]["objects"]
                .as_array_mut()
                .unwrap()
                .push(case["object"].clone());
            if let Some(frame) = case.get("operatorFrame") {
                input["operatorFrame"] = frame.clone();
            }
            let parsed = Project::from_json(&input.to_string());
            assert_eq!(
                parsed.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{} {:?}",
                case["name"],
                parsed.as_ref().err()
            );
            match parsed {
                Ok(project) => assert_eq!(project.0, input, "{}", case["name"]),
                Err(error) => {
                    if let Some(expected) = case.get("error") {
                        assert!(
                            error.contains(expected.as_str().unwrap()),
                            "{}: {error}",
                            case["name"]
                        );
                    }
                }
            }
        }
    }
    #[test]
    fn shared_nav_button_contract() {
        let base: Value = serde_json::from_str(include_str!(
            "../../../examples/read-presentation.project.json"
        ))
        .unwrap();
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../examples/nav-button-cases.json")).unwrap();
        for case in cases {
            let mut input = base.clone();
            input
                .pointer_mut(case["target"].as_str().unwrap())
                .unwrap()
                .as_array_mut()
                .unwrap()
                .push(case["object"].clone());
            let parsed = Project::from_json(&input.to_string());
            assert_eq!(
                parsed.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{} {:?}",
                case["name"],
                parsed.as_ref().err()
            );
            if let Ok(project) = parsed {
                assert_eq!(
                    Project::from_json(&project.to_json()).unwrap().0,
                    project.0,
                    "{}",
                    case["name"]
                );
            }
        }
    }
    #[test]
    fn shared_operator_frame_contract() {
        let base: Value = serde_json::from_str(include_str!(
            "../../../examples/read-presentation.project.json"
        ))
        .unwrap();
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../examples/operator-frame-cases.json"))
                .unwrap();
        for case in cases {
            let mut input = base.clone();
            for id in case["extraScreens"].as_array().into_iter().flatten() {
                input["screens"]
                    .as_array_mut()
                    .unwrap()
                    .push(serde_json::json!({
                        "id": id, "name": "追加画面", "width": 1920, "height": 1080,
                        "background": "#ffffff", "objects": [], "folders": [], "groups": []
                    }));
            }
            if let Some(button) = case.get("navButton") {
                input["screens"][0]["objects"]
                    .as_array_mut()
                    .unwrap()
                    .push(serde_json::json!({
                        "id": "0199f6ab-0000-7000-8000-000000000f01", "order": 900,
                        "x": 10, "y": 10, "width": 120, "height": 36, "rotation": 0,
                        "shape": {
                            "type": "navButton",
                            "target": { "kind": "screen", "screenId": button["screenId"] },
                            "label": "枠", "fontSize": 16,
                            "fill": "#1e293b", "textColor": "#e2e8f0"
                        }
                    }));
            }
            if !case["operatorFrame"].is_null() {
                input["operatorFrame"] = case["operatorFrame"].clone();
            }
            let parsed = Project::from_json(&input.to_string());
            assert_eq!(
                parsed.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{} {:?}",
                case["name"],
                parsed.as_ref().err()
            );
            if let Ok(project) = parsed {
                assert_eq!(
                    Project::from_json(&project.to_json()).unwrap().0,
                    project.0,
                    "{}",
                    case["name"]
                );
            }
        }
    }
    #[test]
    fn shared_table_contract() {
        let base: Value = serde_json::from_str(include_str!(
            "../../../examples/read-presentation.project.json"
        ))
        .unwrap();
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../examples/table-cases.json")).unwrap();
        for case in cases {
            let mut input = base.clone();
            input
                .pointer_mut(case["target"].as_str().unwrap())
                .unwrap()
                .as_array_mut()
                .unwrap()
                .push(case["object"].clone());
            let parsed = Project::from_json(&input.to_string());
            assert_eq!(
                parsed.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{} {:?}",
                case["name"],
                parsed.as_ref().err()
            );
            if let Ok(project) = parsed {
                assert_eq!(
                    Project::from_json(&project.to_json()).unwrap().0,
                    project.0,
                    "{}",
                    case["name"]
                );
            }
        }
    }
    #[test]
    fn shared_clock_contract() {
        let base: Value = serde_json::from_str(include_str!(
            "../../../examples/read-presentation.project.json"
        ))
        .unwrap();
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../examples/clock-cases.json")).unwrap();
        for case in cases {
            let mut input = base.clone();
            input
                .pointer_mut(case["target"].as_str().unwrap())
                .unwrap()
                .as_array_mut()
                .unwrap()
                .push(case["object"].clone());
            let parsed = Project::from_json(&input.to_string());
            assert_eq!(
                parsed.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{} {:?}",
                case["name"],
                parsed.as_ref().err()
            );
            if let Ok(project) = parsed {
                assert_eq!(
                    Project::from_json(&project.to_json()).unwrap().0,
                    project.0,
                    "{}",
                    case["name"]
                );
            }
        }
    }
    #[test]
    fn shared_switch_contract() {
        let base: Value = serde_json::from_str(include_str!(
            "../../../examples/read-presentation.project.json"
        ))
        .unwrap();
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../examples/switch-cases.json")).unwrap();
        for case in cases {
            let mut input = base.clone();
            input
                .pointer_mut(case["target"].as_str().unwrap())
                .unwrap()
                .as_array_mut()
                .unwrap()
                .push(case["object"].clone());
            let parsed = Project::from_json(&input.to_string());
            assert_eq!(
                parsed.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{} {:?}",
                case["name"],
                parsed.as_ref().err()
            );
            if let Ok(project) = parsed {
                assert_eq!(
                    Project::from_json(&project.to_json()).unwrap().0,
                    project.0,
                    "{}",
                    case["name"]
                );
            }
        }
    }
    #[test]
    fn text_bindings_include_bound_table_cells() {
        let mut input: Value = serde_json::from_str(include_str!(
            "../../../examples/read-presentation.project.json"
        ))
        .unwrap();
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../examples/table-cases.json")).unwrap();
        let case = cases
            .iter()
            .find(|case| case["name"] == "screen table with bound cells and formats")
            .unwrap();
        input["screens"][0]["objects"]
            .as_array_mut()
            .unwrap()
            .push(case["object"].clone());
        let screen_id = input["screens"][0]["id"].as_str().unwrap().to_string();
        let object_id = case["object"]["id"].as_str().unwrap().to_string();
        let added: Vec<TextBinding> = Project::from_json(&input.to_string())
            .unwrap()
            .text_bindings()
            .into_iter()
            .filter(|binding| binding.object_id == object_id)
            .collect();
        assert_eq!(
            added,
            ["Demo.Number", "Demo.Other"].map(|name| TextBinding {
                screen_id: screen_id.clone(),
                object_id: object_id.clone(),
                external_name: name.into(),
            })
        );
    }
    #[test]
    fn text_bindings_include_shape_label_bindings() {
        // #598 S3: 図形の塗りのタグの後に、図形の中の文字のタグ（label.binding）を返す。
        let mut input: Value = serde_json::from_str(include_str!(
            "../../../examples/read-presentation.project.json"
        ))
        .unwrap();
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../examples/state-text-cases.json")).unwrap();
        let case = cases
            .iter()
            .find(|case| case["name"] == "polygon label and the shape fill bound to different tags")
            .unwrap();
        let target = input
            .pointer_mut(case["target"].as_str().unwrap())
            .unwrap()
            .as_object_mut()
            .unwrap();
        for (key, value) in case["set"].as_object().unwrap() {
            target.insert(key.clone(), value.clone());
        }
        let object_id = target["id"].as_str().unwrap().to_string();
        let names: Vec<String> = Project::from_json(&input.to_string())
            .unwrap()
            .text_bindings()
            .into_iter()
            .filter(|binding| binding.object_id == object_id)
            .map(|binding| binding.external_name)
            .collect();
        assert_eq!(names, ["Demo.Run", "Demo.Status"]);
    }
    #[test]
    fn flow_sample_burner_box_reads_its_label_state_tag() {
        // #598 S5: フロー図のサンプルの「バーナ 点火」の箱は、塗りの bit と文字の状態を別のタグで読む。
        let project = Project::from_json(include_str!(
            "../../../examples/shape-label-flow.project.json"
        ))
        .unwrap();
        let names: Vec<String> = project
            .text_bindings()
            .into_iter()
            .filter(|binding| binding.object_id == "0199f306-0000-7000-8000-000000000006")
            .map(|binding| binding.external_name)
            .collect();
        assert_eq!(names, ["PLC01.Step.Ignition", "PLC01.Burner.Status"]);
    }
    #[test]
    fn shared_symbol_read_slot_contract() {
        let base: Value =
            serde_json::from_str(include_str!("../../../examples/symbol-slots.project.json"))
                .unwrap();
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../examples/symbol-slot-cases.json")).unwrap();
        for case in cases {
            let mut input = base.clone();
            let node = input
                .pointer_mut(case["target"].as_str().unwrap())
                .unwrap()
                .as_object_mut()
                .unwrap();
            let key = case["key"].as_str().unwrap();
            if case["remove"] == true {
                node.remove(key);
            } else {
                node.insert(key.into(), case["value"].clone());
            }
            assert_eq!(
                Project::from_json(&input.to_string()).is_ok(),
                case["valid"].as_bool().unwrap(),
                "{}",
                case["name"]
            );
        }
        let project = Project::from_json(&base.to_string()).unwrap();
        assert_eq!(Project::from_json(&project.to_json()).unwrap().0, project.0);
    }
    #[test]
    fn geometric_groups_share_browser_contract() {
        let sample: Value =
            serde_json::from_str(include_str!("../../../examples/minimal.project.json")).unwrap();
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../examples/geometric-group-cases.json"))
                .unwrap();
        for case in cases {
            let mut value = sample.clone();
            value["screens"][0]["groups"] = case["groups"].clone();
            if case["foldered"] == true {
                value["screens"][0]["folders"] = serde_json::json!([{ "id":"0199f200-0000-7000-8000-000000000001", "name":"部分", "order":0 }]);
                value["screens"][0]["objects"][0]["folderId"] =
                    serde_json::json!("0199f200-0000-7000-8000-000000000001");
            }
            assert_eq!(
                Project::from_json(&value.to_string()).is_ok(),
                case["valid"].as_bool().unwrap(),
                "{}",
                case["name"]
            );
        }
    }
    #[test]
    fn screen_views_share_browser_contract() {
        let sample: Value = serde_json::from_str(include_str!(
            "../../../examples/embedded-screen.project.json"
        ))
        .unwrap();
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../examples/screen-view-cases.json")).unwrap();
        let original = Project::from_json(&sample.to_string()).unwrap();
        assert_eq!(Project::from_json(&original.to_json()).unwrap(), original);
        for case in cases {
            let mut value = sample.clone();
            let path = case["path"].as_str().unwrap();
            let (parent, key) = path.rsplit_once('/').unwrap();
            let target = value.pointer_mut(parent).unwrap();
            if target.is_array() {
                target[key.parse::<usize>().unwrap()] = case["value"].clone();
            } else {
                target[key] = case["value"].clone();
            }
            assert_eq!(
                Project::from_json(&value.to_string()).is_ok(),
                case["valid"].as_bool().unwrap(),
                "{}",
                case["name"]
            );
        }
    }
    #[test]
    fn screen_view_budgets_share_browser_contract() {
        let cases: Vec<Value> = serde_json::from_str(include_str!(
            "../../../examples/screen-view-budget-cases.json"
        ))
        .unwrap();
        for case in cases {
            let mut value: Value = serde_json::from_str(include_str!(
                "../../../examples/embedded-screen.project.json"
            ))
            .unwrap();
            let count = |key: &str| case[key].as_u64().unwrap() as usize;
            let symbol_id = value["symbols"][0]["id"].clone();
            value["symbols"][0]["folders"] = serde_json::json!([]);
            value["symbols"][0]["objects"]=Value::Array((0..count("children")).map(|i|serde_json::json!({"id":format!("0199ff03-0000-7000-8000-{i:012}"),"order":i,"x":0,"y":0,"width":5,"height":5,"rotation":0,"visible":false,"shape":{"type":"rectangle","paint":{"fill":{"enabled":true,"paint":{"type":"solid","color":"#000000","alpha":1}},"stroke":null}}})).collect());
            value["screens"][1]["folders"] = serde_json::json!([]);
            value["screens"][1]["objects"]=Value::Array((0..count("instances")).map(|i|serde_json::json!({"id":format!("0199ff04-0000-7000-8000-{i:012}"),"order":i,"x":0,"y":0,"width":5,"height":5,"rotation":0,"fill":"#000000","visible":false,"shape":{"type":"symbol","symbolId":symbol_id,"colorMode":"definition"}})).collect());
            let template = value["screens"][0]["objects"][1].clone();
            let mut objects = vec![value["screens"][0]["objects"][0].clone()];
            for i in 0..count("views") {
                let mut object = template.clone();
                object["id"] = Value::String(format!("0199ff05-0000-7000-8000-{i:012}"));
                object["order"] = serde_json::json!(i + 1);
                object["visible"] = Value::Bool(false);
                objects.push(object);
            }
            value["screens"][0]["objects"] = Value::Array(objects);
            assert_eq!(
                Project::from_json(&value.to_string()).is_ok(),
                case["valid"].as_bool().unwrap(),
                "{}",
                case["name"]
            );
        }
    }
    fn folder_fixture(case: &Value, definition: bool) -> Value {
        let mut value: Value =
            serde_json::from_str(include_str!("../../../examples/process.project.json")).unwrap();
        let (owner_kind, foreign_kind) = if definition {
            ("symbols", "screens")
        } else {
            ("screens", "symbols")
        };
        let foreign_id = "0199fb01-0000-7000-8000-000000000001";
        let missing_id = "0199fbff-0000-7000-8000-000000000001";
        let owner_id = value[owner_kind][0]["id"].clone();
        let object_id = value[owner_kind][0]["objects"][0]["id"].clone();
        let project_id = value["manifest"]["projectId"].clone();
        value[foreign_kind][0]["folders"] =
            serde_json::json!([{ "id": foreign_id, "name": "別の所有先", "order": 0 }]);
        let count = case["count"].as_u64().unwrap_or(2) as usize;
        let mut folders: Vec<Value> = (0..count).map(|index| serde_json::json!({
            "id": format!("0199fb00-0000-7000-8000-{:012}", index+1),
            "name": if case["sameNames"] == true { case["nameValue"].clone() } else { Value::String(format!("設備 {}",index+1)) },
            "order": index,
        })).collect();
        if !folders.is_empty() {
            if let Some(name) = case.get("nameValue") {
                folders[0]["name"] = name.clone();
            }
            if let Some(order) = case.get("order") {
                folders[0]["order"] = order.clone();
            }
            match case["collision"].as_str() {
                Some("owner") => folders[0]["id"] = owner_id,
                Some("object") => folders[0]["id"] = object_id,
                Some("manifest") => folders[0]["id"] = project_id,
                Some("foreign") => folders[0]["id"] = Value::String(foreign_id.into()),
                Some("folder") => folders[1]["id"] = folders[0]["id"].clone(),
                None => {}
                _ => panic!("unknown folder collision fixture"),
            }
            if case["duplicateOrder"] == true {
                folders[1]["order"] = folders[0]["order"].clone();
            }
            if case["chain"] != false {
                for index in 1..folders.len() {
                    folders[index]["parentId"] = folders[index - 1]["id"].clone();
                }
            }
            if case["extraField"] == true {
                folders[0]["futureFeature"] = Value::Bool(true);
            }
            if let Some(parent) = case["parent"].as_str() {
                folders[0]["parentId"] = match parent {
                    "missing" => Value::String(missing_id.into()),
                    "foreign" => Value::String(foreign_id.into()),
                    "self" => folders[0]["id"].clone(),
                    "cycle" => folders[1]["id"].clone(),
                    "null" => Value::Null,
                    _ => panic!("unknown parent fixture"),
                };
            }
        }
        let first_id = folders
            .first()
            .map(|folder| folder["id"].clone())
            .unwrap_or(Value::Null);
        let last_id = folders.last().map(|folder| folder["id"].clone());
        let owner = &mut value[owner_kind][0];
        owner["folders"] = Value::Array(folders);
        if let Some(id) = last_id {
            for object in owner["objects"].as_array_mut().unwrap() {
                object["folderId"] = id.clone();
            }
        }
        if let Some(membership) = case["membership"].as_str() {
            owner["objects"][0]["folderId"] = match membership {
                "missing" => Value::String(missing_id.into()),
                "foreign" => Value::String(foreign_id.into()),
                "null" => Value::Null,
                "array" => Value::Array(vec![first_id]),
                _ => panic!("unknown membership fixture"),
            };
        }
        if case["folders"] == "missing" {
            owner.as_object_mut().unwrap().remove("folders");
        }
        if case["folders"] == "null" {
            owner["folders"] = Value::Null;
        }
        value
    }

    #[test]
    fn image_crop_shares_the_browser_contract() {
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/image-crop-cases.json")).unwrap();
        for case in cases.as_array().unwrap() {
            let mut value: Value =
                serde_json::from_str(include_str!("../../../examples/minimal.project.json"))
                    .unwrap();
            let id = "0199fc00-0000-7000-8000-000000001100";
            value["assets"] = serde_json::json!([{"id":id,"sha256":"1".repeat(64),"mime":"image/png","byteLength":100,"width":400,"height":200,"name":"原本.png"}]);
            let mut object = serde_json::json!({"id":"0199fc00-0000-7000-8000-000000001101","order":0,"x":100,"y":120,"width":200,"height":150,"rotation":0,"fill":"#000000","shape":{"type":"image","assetId":id,"fit":"contain"}});
            if let Some(crop) = case.get("crop") {
                object["shape"]["crop"] = crop.clone();
            }
            value["screens"][0]["objects"] = serde_json::json!([object]);
            assert_eq!(
                Project::from_json(&value.to_string()).is_ok(),
                case["valid"].as_bool().unwrap(),
                "{}",
                case["name"]
            );
        }
    }

    #[test]
    fn background_crop_shares_the_browser_contract() {
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/image-crop-cases.json")).unwrap();
        for case in cases.as_array().unwrap() {
            let mut value: Value =
                serde_json::from_str(include_str!("../../../examples/minimal.project.json"))
                    .unwrap();
            let id = "0199fc00-0000-7000-8000-000000001100";
            value["assets"] = serde_json::json!([{"id":id,"sha256":"8".repeat(64),"mime":"image/png","byteLength":100,"width":400,"height":200,"name":"background.png"}]);
            let mut image = serde_json::json!({"assetId":id,"fit":"original","opacity":0.4});
            if let Some(crop) = case.get("crop") {
                image["crop"] = crop.clone();
            }
            value["screens"][0]["backgroundImage"] = image;
            assert_eq!(
                Project::from_json(&value.to_string()).is_ok(),
                case["valid"].as_bool().unwrap(),
                "{}",
                case["name"]
            );
        }
    }

    #[test]
    fn image_fit_shares_the_browser_contract() {
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/image-fit-cases.json")).unwrap();
        for case in cases.as_array().unwrap() {
            let mut value: Value =
                serde_json::from_str(include_str!("../../../examples/minimal.project.json"))
                    .unwrap();
            let id = "0199fc00-0000-7000-8000-000000001100";
            value["assets"] = serde_json::json!([{"id":id,"sha256":"3".repeat(64),"mime":"image/png","byteLength":100,"width":400,"height":200,"name":"fit.png"}]);
            let mut object = serde_json::json!({"id":"0199fc00-0000-7000-8000-000000001101","order":0,"x":100,"y":120,"width":200,"height":150,"rotation":37,"opacity":0.4,"fill":"#000000","shape":{"type":"image","assetId":id,"crop":{"x":0.25,"y":0,"width":0.5,"height":1}}});
            if let Some(fit) = case.get("fit") {
                object["shape"]["fit"] = fit.clone();
            }
            value["screens"][0]["objects"] = serde_json::json!([object]);
            let result = Project::from_json(&value.to_string());
            assert_eq!(
                result.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{}",
                case["name"]
            );
            if let Ok(project) = result {
                assert_eq!(
                    project.0["screens"][0]["objects"][0]["shape"]["fit"],
                    case["fit"]
                );
            }
        }
    }

    #[test]
    fn image_placements_share_assets_include_symbol_children_and_reject_missing_references() {
        let mut value: Value =
            serde_json::from_str(include_str!("../../../examples/minimal.project.json")).unwrap();
        let id = "0199fc00-0000-7000-8000-000000001100";
        value["assets"] = serde_json::json!([{"id":id,"sha256":"0".repeat(64),"mime":"image/png","byteLength":100,"width":400,"height":200,"name":"設備.png"}]);
        let object = serde_json::json!({"id":"0199fc00-0000-7000-8000-000000001101","order":0,"x":100,"y":120,"width":200,"height":150,"rotation":37,"opacity":0.4,"fill":"#000000","shape":{"type":"image","assetId":id,"fit":"contain"}});
        value["screens"][0]["objects"] = serde_json::json!([object]);
        assert!(Project::from_json(&value.to_string()).is_ok());
        value["screens"][0]["backgroundImage"] =
            serde_json::json!({"assetId":id,"fit":"contain","opacity":0.5});
        assert!(Project::from_json(&value.to_string()).is_ok());
        let mut missing = value.clone();
        missing["assets"] = serde_json::json!([]);
        assert!(Project::from_json(&missing.to_string())
            .unwrap_err()
            .contains("資産"));
        let mut alpha = value.clone();
        alpha["screens"][0]["objects"][0]["colorAlpha"] = serde_json::json!(0.5);
        assert!(Project::from_json(&alpha.to_string()).is_err());
        let mut child = object.clone();
        child["id"] = serde_json::json!("0199fc00-0000-7000-8000-000000001103");
        value["symbols"] = serde_json::json!([{"id":"0199fc00-0000-7000-8000-000000001102","name":"共有","width":200,"height":150,"folders":[],"objects":[child]}]);
        assert!(Project::from_json(&value.to_string()).is_ok());
    }

    #[test]
    fn layer_folders_share_the_browser_contract() {
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/layer-folder-cases.json"))
                .unwrap();
        let baseline =
            Project::from_json(include_str!("../../../examples/process.project.json")).unwrap();
        for definition in [false, true] {
            for case in cases.as_array().unwrap() {
                let value = folder_fixture(case, definition);
                let result = Project::from_json(&value.to_string());
                assert_eq!(
                    result.is_ok(),
                    case["valid"].as_bool().unwrap(),
                    "definition={definition}: {}: {:?}",
                    case["name"],
                    result.as_ref().err()
                );
                if let Ok(project) = result {
                    assert_eq!(Project::from_json(&project.to_json()).unwrap().0, project.0);
                    assert_eq!(project.text_bindings(), baseline.text_bindings());
                }
            }
        }
    }
    const SAMPLE: &str = include_str!("../../../examples/minimal.project.json");
    #[test]
    fn background_is_required_and_does_not_belong_to_symbols() {
        let mut missing: Value = serde_json::from_str(SAMPLE).unwrap();
        missing["screens"][0]
            .as_object_mut()
            .unwrap()
            .remove("background");
        assert!(Project::from_json(&missing.to_string()).is_err());
        let mut symbols: Value =
            serde_json::from_str(include_str!("../../../examples/process.project.json")).unwrap();
        symbols["symbols"][0]["background"] = Value::String("#ffffff".into());
        assert!(Project::from_json(&symbols.to_string()).is_err());
        let light = include_str!("../../../examples/process-light.project.json");
        let project = Project::from_json(light).unwrap();
        assert_eq!(project.0["screens"][0]["background"], "#ffffff");
        assert_eq!(Project::from_json(&project.to_json()).unwrap(), project);
    }
    #[test]
    fn placement_names_share_the_browser_contract_and_survive_round_trip() {
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/placement-name-cases.json"))
                .unwrap();
        for case in cases.as_array().unwrap() {
            for path in [
                "/screens/0/objects/2",
                "/screens/0/objects/7",
                "/screens/0/objects/10",
                "/symbols/0/objects/0",
            ] {
                let mut value: Value =
                    serde_json::from_str(include_str!("../../../examples/process.project.json"))
                        .unwrap();
                value.pointer_mut(path).unwrap()["name"] = case["value"].clone();
                let result = Project::from_json(&value.to_string());
                assert_eq!(
                    result.is_ok(),
                    case["valid"].as_bool().unwrap(),
                    "{}: {}",
                    case["name"],
                    path
                );
                if let Ok(project) = result {
                    assert_eq!(Project::from_json(&project.to_json()).unwrap(), project);
                }
            }
        }
        let mut old: Value = serde_json::from_str(SAMPLE).unwrap();
        old["manifest"]["schemaVersion"] = serde_json::json!("0.4.0");
        assert!(Project::from_json(&old.to_string()).is_err());
    }
    #[test]
    fn edit_lock_is_optional_boolean_and_preserved_for_all_placements() {
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/edit-lock-cases.json")).unwrap();
        for case in cases.as_array().unwrap() {
            for path in [
                "/screens/0/objects/2",
                "/screens/0/objects/7",
                "/screens/0/objects/10",
                "/symbols/0/objects/0",
            ] {
                let mut value: Value =
                    serde_json::from_str(include_str!("../../../examples/process.project.json"))
                        .unwrap();
                value.pointer_mut(path).unwrap()["locked"] = case["value"].clone();
                let result = Project::from_json(&value.to_string());
                assert_eq!(
                    result.is_ok(),
                    case["valid"].as_bool().unwrap(),
                    "{}: {}",
                    case["name"],
                    path
                );
                if let Ok(project) = result {
                    assert_eq!(Project::from_json(&project.to_json()).unwrap(), project);
                }
            }
        }
        let mut old: Value = serde_json::from_str(SAMPLE).unwrap();
        old["manifest"]["schemaVersion"] = serde_json::json!("0.5.0");
        assert!(Project::from_json(&old.to_string()).is_err());
    }
    #[test]
    fn static_visibility_is_boolean_and_preserves_hidden_references() {
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/visibility-cases.json")).unwrap();
        for case in cases.as_array().unwrap() {
            for path in [
                "/screens/0/objects/2",
                "/screens/0/objects/7",
                "/screens/0/objects/10",
                "/symbols/0/objects/0",
            ] {
                let mut value: Value =
                    serde_json::from_str(include_str!("../../../examples/process.project.json"))
                        .unwrap();
                value.pointer_mut(path).unwrap()["visible"] = case["value"].clone();
                let result = Project::from_json(&value.to_string());
                assert_eq!(
                    result.is_ok(),
                    case["valid"].as_bool().unwrap(),
                    "{}: {}",
                    case["name"],
                    path
                );
                if let Ok(project) = result {
                    assert_eq!(Project::from_json(&project.to_json()).unwrap(), project);
                }
            }
        }
        let mut value: Value =
            serde_json::from_str(include_str!("../../../examples/tag-binding.project.json"))
                .unwrap();
        let before = Project::from_json(&value.to_string())
            .unwrap()
            .text_bindings();
        value["screens"][0]["objects"][2]["visible"] = Value::Bool(false);
        let hidden = Project::from_json(&value.to_string()).unwrap();
        assert_eq!(hidden.text_bindings(), before);
        assert_eq!(hidden.0["screens"][0]["objects"][2]["visible"], false);
    }
    /// `examples/` の Project のサンプルはどれも読み込めて、保存し直しても同じになる。
    /// 旧形式（legacy）は読込時の移行の後の形で往復する。サンプルを足せばこの試験に入る。
    #[test]
    fn every_sample_project_is_valid_and_round_trips() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let mut names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.ends_with(".project.json"))
            .collect();
        names.sort();
        assert!(names.len() >= 30, "{names:?}");
        for name in names {
            let source = std::fs::read_to_string(dir.join(&name)).unwrap();
            let project = Project::from_json(&source).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(
                Project::from_json(&project.to_json()).unwrap(),
                project,
                "{name}"
            );
        }
    }
    #[test]
    fn image_assets_share_the_browser_contract() {
        let base: Value =
            serde_json::from_str(include_str!("../../../examples/minimal.project.json")).unwrap();
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/image-asset-cases.json")).unwrap();
        for case in cases.as_array().unwrap() {
            let mut value = base.clone();
            let asset = serde_json::json!({"id":"0199fc00-0000-7000-8000-000000001100","sha256":"0".repeat(64),"mime":"image/png","byteLength":100,"width":100,"height":60,"name":"設備背景.png"});
            value["assets"] = serde_json::json!([asset]);
            value["screens"][0]["backgroundImage"] = serde_json::json!({"assetId":"0199fc00-0000-7000-8000-000000001100","fit":"contain","opacity":1});
            for (field, target) in [("assetPatch", "asset"), ("imagePatch", "image")] {
                if let Some(patch) = case[field].as_object() {
                    for (key, entry) in patch {
                        if target == "asset" {
                            value["assets"][0][key] = entry.clone();
                        } else {
                            value["screens"][0]["backgroundImage"][key] = entry.clone();
                        }
                    }
                }
            }
            if case["removeAssets"] == true {
                value["assets"] = serde_json::json!([]);
            }
            if case["omitImage"] == true {
                value["screens"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("backgroundImage");
            }
            if case["duplicateHash"] == true {
                let mut duplicate = value["assets"][0].clone();
                duplicate["id"] = serde_json::json!("0199fc00-0000-7000-8000-000000001101");
                value["assets"].as_array_mut().unwrap().push(duplicate);
            }
            if case["projectId"] == true {
                let id = value["manifest"]["projectId"].clone();
                value["assets"][0]["id"] = id.clone();
                value["screens"][0]["backgroundImage"]["assetId"] = id;
            }
            if case["oldVersion"] == true {
                value["manifest"]["schemaVersion"] = serde_json::json!("0.15.0");
                value["manifest"]["minRuntimeVersion"] = serde_json::json!("0.15.0");
            }
            assert_eq!(
                Project::from_json(&value.to_string()).is_ok(),
                case["valid"] == true,
                "{case}"
            );
        }
    }
    #[test]
    fn color_alpha_shares_the_browser_contract() {
        let base: Value =
            serde_json::from_str(include_str!("../../../examples/process.project.json")).unwrap();
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/opacity-cases.json")).unwrap();
        for owners in ["screens", "symbols"] {
            for index in 0..base[owners][0]["objects"].as_array().unwrap().len() {
                for field in ["colorAlpha", "strokeAlpha"] {
                    if field == "strokeAlpha"
                        && base[owners][0]["objects"][index]["shape"]["type"] != "rectangle"
                        && base[owners][0]["objects"][index]["shape"]["type"] != "ellipse"
                    {
                        continue;
                    }
                    for case in cases.as_array().unwrap() {
                        let mut value = base.clone();
                        let object = &mut value[owners][0]["objects"][index];
                        let (target, key) = if field == "colorAlpha" {
                            (object, "colorAlpha")
                        } else {
                            if object["shape"]["paint"]["stroke"].is_null() {
                                object["shape"]["paint"]["stroke"] =
                                    serde_json::json!({"color":"#334155", "width":4});
                            }
                            (&mut object["shape"]["paint"]["stroke"], "alpha")
                        };
                        if case["missing"] == true {
                            target.as_object_mut().unwrap().remove(key);
                        } else {
                            target[key] = case["value"].clone();
                        }
                        assert_eq!(
                            Project::from_json(&value.to_string()).is_ok(),
                            case["valid"] == true
                                && !(field == "colorAlpha"
                                    && ["rectangle", "ellipse"].contains(
                                        &base[owners][0]["objects"][index]["shape"]["type"]
                                            .as_str()
                                            .unwrap()
                                    )
                                    && case.get("missing").is_none()),
                            "{owners} {index} {field} {case}"
                        );
                    }
                }
            }
        }
    }
    #[test]
    fn opacity_shares_the_browser_contract() {
        let base: Value =
            serde_json::from_str(include_str!("../../../examples/process.project.json")).unwrap();
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/opacity-cases.json")).unwrap();
        for owners in ["screens", "symbols"] {
            for index in 0..base[owners][0]["objects"].as_array().unwrap().len() {
                for case in cases.as_array().unwrap() {
                    let mut value = base.clone();
                    let object = value[owners][0]["objects"][index].as_object_mut().unwrap();
                    if case["missing"] == true {
                        object.remove("opacity");
                    } else {
                        object.insert("opacity".into(), case["value"].clone());
                    }
                    assert_eq!(
                        Project::from_json(&value.to_string()).is_ok(),
                        case["valid"] == true,
                        "{owners} {index} {case}"
                    );
                }
            }
        }
        let mut old = base;
        old["manifest"]["schemaVersion"] = serde_json::json!("0.13.0");
        old["manifest"]["minRuntimeVersion"] = serde_json::json!("0.13.0");
        assert!(Project::from_json(&old.to_string()).is_err());
    }
    #[test]
    fn rotation_shares_the_browser_contract() {
        let base: Value =
            serde_json::from_str(include_str!("../../../examples/process.project.json")).unwrap();
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/rotation-cases.json")).unwrap();
        for owners in ["screens", "symbols"] {
            for index in 0..base[owners][0]["objects"].as_array().unwrap().len() {
                for case in cases.as_array().unwrap() {
                    let mut value = base.clone();
                    let object = value[owners][0]["objects"][index].as_object_mut().unwrap();
                    if case["missing"] == true {
                        object.remove("rotation");
                    } else {
                        object.insert("rotation".into(), case["angle"].clone());
                    }
                    assert_eq!(
                        Project::from_json(&value.to_string()).is_ok(),
                        case["valid"] == true,
                        "{owners} {index} {case}"
                    );
                }
            }
        }
        let mut old = base;
        old["manifest"]["schemaVersion"] = serde_json::json!("0.10.0");
        old["manifest"]["minRuntimeVersion"] = serde_json::json!("0.10.0");
        assert!(Project::from_json(&old.to_string()).is_err());
    }
    #[test]
    fn line_hops_share_the_browser_contract() {
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/line-hop-cases.json")).unwrap();
        let base: Value =
            serde_json::from_str(include_str!("../../../examples/process.project.json")).unwrap();
        for case in cases["cases"].as_array().unwrap() {
            let mut value = base.clone();
            let owner = case["owner"].as_str().unwrap();
            for (key, entry) in case["set"].as_object().unwrap() {
                value[owner][0][key] = entry.clone();
            }
            assert_eq!(
                Project::from_json(&value.to_string()).is_ok(),
                case["valid"] == true,
                "{}",
                case["name"]
            );
        }
    }
    #[test]
    fn flip_shares_the_browser_contract() {
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/flip-cases.json")).unwrap();
        let sample = |name: &str| -> Value {
            serde_json::from_str(match name {
                "shape-paint" => include_str!("../../../examples/shape-paint.project.json"),
                "process" => include_str!("../../../examples/process.project.json"),
                "symbol-image" => include_str!("../../../examples/symbol-image.project.json"),
                "trend" => include_str!("../../../examples/trend.project.json"),
                other => panic!("unknown sample {other}"),
            })
            .unwrap()
        };
        for case in cases["placements"].as_array().unwrap() {
            let mut value = sample(case["sample"].as_str().unwrap());
            let owners = case["owner"].as_str().unwrap();
            if let Some(object) = case.get("object") {
                value[owners][0]["objects"]
                    .as_array_mut()
                    .unwrap()
                    .push(object.clone());
            } else {
                let object = value[owners]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .flat_map(|owner| owner["objects"].as_array_mut().unwrap().iter_mut())
                    .find(|o| o["shape"]["type"] == case["shape"])
                    .unwrap();
                for (key, flag) in case["set"].as_object().unwrap() {
                    object[key] = flag.clone();
                }
            }
            assert_eq!(
                Project::from_json(&value.to_string()).is_ok(),
                case["valid"] == true,
                "{}",
                case["name"]
            );
        }
    }
    #[test]
    fn polygon_symbol_sample_is_valid() {
        let project = Project::from_json(include_str!(
            "../../../examples/polygon-symbols.project.json"
        ));
        assert!(project.is_ok(), "{project:?}");
    }
    #[test]
    fn logic_interlock_sample_is_valid() {
        let project = Project::from_json(include_str!(
            "../../../examples/logic-interlock.project.json"
        ));
        assert!(project.is_ok(), "{project:?}");
    }
    #[test]
    fn instrument_faceplate_sample_is_valid() {
        let project = Project::from_json(include_str!(
            "../../../examples/instrument-faceplate.project.json"
        ));
        assert!(project.is_ok(), "{project:?}");
    }
    #[test]
    fn polygon_shares_the_browser_contract() {
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/polygon-cases.json")).unwrap();
        for case in cases.as_array().unwrap() {
            let mut value: Value = serde_json::from_str(match case["sample"].as_str().unwrap() {
                "process" => include_str!("../../../examples/process.project.json"),
                "stateColor" => include_str!("../../../examples/state-color.project.json"),
                other => panic!("unknown sample {other}"),
            })
            .unwrap();
            let object = value.pointer_mut(case["target"].as_str().unwrap()).unwrap();
            object["shape"] = case["shape"].clone();
            if let Some(patch) = case.get("objectPatch").and_then(Value::as_object) {
                object.as_object_mut().unwrap().extend(patch.clone());
            }
            let result = Project::from_json(&value.to_string());
            assert_eq!(
                result.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{}: {:?}",
                case["name"],
                result.err()
            );
            if let Ok(project) = result {
                assert_eq!(Project::from_json(&project.to_json()).unwrap(), project);
            }
        }
    }
    #[test]
    fn rectangle_form_shares_the_browser_contract() {
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/rectangle-form-cases.json"))
                .unwrap();
        for case in cases.as_array().unwrap() {
            let mut value: Value =
                serde_json::from_str(include_str!("../../../examples/process.project.json"))
                    .unwrap();
            let target = "/screens/0/objects/2/shape";
            *value.pointer_mut(target).unwrap() = case["shape"].clone();
            let result = Project::from_json(&value.to_string());
            assert_eq!(
                result.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{}: {:?}",
                case["name"],
                result.err()
            );
            if let Ok(project) = result {
                let again = Project::from_json(&project.to_json()).unwrap();
                assert_eq!(
                    again.as_value().pointer(target).unwrap()["form"],
                    case["shape"]["form"]
                );
            }
        }
    }
    #[test]
    fn shape_label_shares_the_browser_contract() {
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/shape-label-cases.json")).unwrap();
        for case in cases.as_array().unwrap() {
            let mut value: Value = serde_json::from_str(match case["sample"].as_str().unwrap() {
                "process" => include_str!("../../../examples/process.project.json"),
                "stateColor" => include_str!("../../../examples/state-color.project.json"),
                "demoWater" => include_str!("../../../examples/demo-water.project.json"),
                "symbolImage" => include_str!("../../../examples/symbol-image.project.json"),
                other => panic!("unknown sample {other}"),
            })
            .unwrap();
            let target = case["target"].as_str().unwrap();
            let object = value.pointer_mut(target).unwrap();
            if let Some(shape) = case.get("shape") {
                object["shape"] = shape.clone();
            }
            if let Some(patch) = case.get("shapePatch").and_then(Value::as_object) {
                object["shape"]
                    .as_object_mut()
                    .unwrap()
                    .extend(patch.clone());
            }
            if let Some(patch) = case.get("objectPatch").and_then(Value::as_object) {
                object.as_object_mut().unwrap().extend(patch.clone());
            }
            let result = Project::from_json(&value.to_string());
            assert_eq!(
                result.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{}: {:?}",
                case["name"],
                result.err()
            );
            if let Ok(project) = result {
                if let Some(expected) = case.get("expectedText") {
                    assert_eq!(
                        &project.as_value().pointer(target).unwrap()["shape"]["label"]["text"],
                        expected,
                        "{}",
                        case["name"]
                    );
                }
                assert_eq!(Project::from_json(&project.to_json()).unwrap(), project);
            }
        }
    }
    #[test]
    fn shape_bit_color_shares_the_browser_contract() {
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/shape-bit-color-cases.json"))
                .unwrap();
        for case in cases.as_array().unwrap() {
            let mut value: Value = serde_json::from_str(match case["sample"].as_str().unwrap() {
                "process" => include_str!("../../../examples/process.project.json"),
                "stateColor" => include_str!("../../../examples/state-color.project.json"),
                "demoWater" => include_str!("../../../examples/demo-water.project.json"),
                other => panic!("unknown sample {other}"),
            })
            .unwrap();
            let target = case["target"].as_str().unwrap();
            let object = value.pointer_mut(target).unwrap();
            if let Some(shape) = case.get("shape") {
                object["shape"] = shape.clone();
            }
            if let Some(patch) = case.get("shapePatch").and_then(Value::as_object) {
                object["shape"]
                    .as_object_mut()
                    .unwrap()
                    .extend(patch.clone());
            }
            let result = Project::from_json(&value.to_string());
            assert_eq!(
                result.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{}: {:?}",
                case["name"],
                result.err()
            );
            if let (Some(error), Err(actual)) = (case["error"].as_str(), &result) {
                assert_eq!(actual, error, "{}", case["name"]);
            }
            if let Ok(project) = result {
                assert_eq!(Project::from_json(&project.to_json()).unwrap(), project);
                let shape = &project.as_value().pointer(target).unwrap()["shape"];
                let object_id = project.as_value().pointer(target).unwrap()["id"]
                    .as_str()
                    .unwrap()
                    .to_string();
                let names: Vec<String> = project
                    .text_bindings()
                    .into_iter()
                    .filter(|binding| binding.object_id == object_id)
                    .map(|binding| binding.external_name)
                    .collect();
                let expected: Vec<String> = shape
                    .get("boolColor")
                    .map(|_| vec![shape["binding"]["externalName"].as_str().unwrap().into()])
                    .unwrap_or_default();
                assert_eq!(names, expected, "{}", case["name"]);
            }
        }
    }
    #[test]
    fn polygon_accepts_exponent_and_rejects_non_finite_points() {
        let mut value: Value =
            serde_json::from_str(include_str!("../../../examples/process.project.json")).unwrap();
        let paint = value["screens"][0]["objects"][2]["shape"]["paint"].clone();
        value["screens"][0]["objects"][2]["shape"] = serde_json::json!({
            "type": "polygon",
            "points": [{"x": 0, "y": 1}, {"x": 0.5, "y": 0}, {"x": 1, "y": 1}],
            "paint": paint,
        });
        let text = value
            .to_string()
            .replace(r#"{"x":1,"y":1}"#, r#"{"x":1e0,"y":1e0}"#);
        assert!(text.contains("1e0"));
        Project::from_json(&text).unwrap();
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let points = [
                serde_json::json!({"x": 0, "y": 1}),
                serde_json::json!({"x": 0.5, "y": 0}),
                serde_json::json!({"x": 1, "y": 1}),
            ];
            assert!(validate_polygon_points(&points).is_ok());
            // serde_json は非有限の f64 を null にするので、as_f64 が無い場合も同じく拒否する。
            let mut with_bad = points.to_vec();
            with_bad.push(serde_json::json!({"x": bad, "y": 0.5}));
            assert!(validate_polygon_points(&with_bad).is_err());
        }
    }
    #[test]
    fn shape_paint_shares_the_browser_contract() {
        let pattern =
            Project::from_json(include_str!("../../../examples/pattern-paint.project.json"))
                .unwrap();
        assert_eq!(Project::from_json(&pattern.to_json()).unwrap(), pattern);
        let gradient = Project::from_json(include_str!(
            "../../../examples/gradient-paint.project.json"
        ))
        .unwrap();
        assert_eq!(Project::from_json(&gradient.to_json()).unwrap(), gradient);
        let sample =
            Project::from_json(include_str!("../../../examples/shape-paint.project.json")).unwrap();
        assert_eq!(Project::from_json(&sample.to_json()).unwrap(), sample);
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/shape-paint-cases.json")).unwrap();
        for case in cases.as_array().unwrap() {
            let mut value: Value =
                serde_json::from_str(include_str!("../../../examples/process.project.json"))
                    .unwrap();
            let kind = case["kind"].as_str().unwrap_or("rectangle");
            let index = value["screens"][0]["objects"]
                .as_array()
                .unwrap()
                .iter()
                .position(|o| {
                    o["shape"]["type"] == if kind == "ellipse" { "rectangle" } else { kind }
                })
                .unwrap();
            if kind == "ellipse" {
                value["screens"][0]["objects"][index]["shape"]["type"] =
                    Value::String("ellipse".into());
            }
            if case["definition"] == true {
                let mut child = value["screens"][0]["objects"][index].clone();
                child["id"] = value["symbols"][0]["objects"][0]["id"].clone();
                child["order"] = value["symbols"][0]["objects"][0]["order"].clone();
                value["symbols"][0]["objects"][0] = child;
            }
            let object = if case["definition"] == true {
                &mut value["symbols"][0]["objects"][0]
            } else {
                &mut value["screens"][0]["objects"][index]
            };
            if let Some(patch) = case.get("objectPatch").and_then(Value::as_object) {
                object.as_object_mut().unwrap().extend(patch.clone());
            }
            if case["omit"] == true {
                object["shape"].as_object_mut().unwrap().remove("paint");
            } else {
                object["shape"]["paint"] = case["paint"].clone();
            }
            let result = Project::from_json(&value.to_string());
            assert_eq!(
                result.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{}",
                case["name"]
            );
            if let Ok(project) = result {
                assert_eq!(Project::from_json(&project.to_json()).unwrap(), project);
            }
        }
    }
    #[test]
    fn symbol_color_modes_share_the_browser_contract() {
        let sample =
            Project::from_json(include_str!("../../../examples/symbol-color.project.json"))
                .unwrap();
        assert_eq!(Project::from_json(&sample.to_json()).unwrap(), sample);
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/symbol-color-cases.json"))
                .unwrap();
        for case in cases.as_array().unwrap() {
            let mut value: Value =
                serde_json::from_str(include_str!("../../../examples/process.project.json"))
                    .unwrap();
            let kind = case
                .get("primitive")
                .and_then(Value::as_str)
                .unwrap_or("symbol");
            let index = value["screens"][0]["objects"]
                .as_array()
                .unwrap()
                .iter()
                .position(|object| {
                    object["shape"]["type"] == if kind == "ellipse" { "rectangle" } else { kind }
                })
                .unwrap();
            if kind == "ellipse" {
                value["screens"][0]["objects"][index]["shape"] = serde_json::json!({"type":"ellipse","paint":{"fill":{"enabled":true,"paint":{"type":"solid","color":"#83bfcd","alpha":1}},"stroke":null}});
            }
            if case["definition"] == true {
                let mut child = value["screens"][0]["objects"][index].clone();
                child["id"] = value["symbols"][0]["objects"][0]["id"].clone();
                value["symbols"][0]["objects"][0] = child;
            }
            let object = if case["definition"] == true {
                &mut value["symbols"][0]["objects"][0]
            } else {
                &mut value["screens"][0]["objects"][index]
            };
            if case["omitMode"] == true {
                object["shape"].as_object_mut().unwrap().remove("colorMode");
            } else {
                object["shape"]["colorMode"] = case["mode"].clone();
            }
            if case["omitFill"] == true {
                object.as_object_mut().unwrap().remove("fill");
            }
            if let Some(fill) = case.get("fill") {
                object["fill"] = fill.clone();
            }
            if case["extra"] == true {
                object["shape"]["extra"] = Value::Bool(true);
            }
            let result = Project::from_json(&value.to_string());
            assert_eq!(
                result.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{}",
                case["name"]
            );
            if let Ok(project) = result {
                assert_eq!(Project::from_json(&project.to_json()).unwrap(), project);
            }
        }
    }
    #[test]
    fn contract_cases() {
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/contract-cases.json")).unwrap();
        for case in cases.as_array().unwrap() {
            let mut value: Value = serde_json::from_str(SAMPLE).unwrap();
            *value.pointer_mut(case["path"].as_str().unwrap()).unwrap() = case["value"].clone();
            assert_eq!(
                Project::from_json(&value.to_string()).is_ok(),
                case["valid"].as_bool().unwrap(),
                "{}",
                case["name"]
            );
        }
    }
    #[test]
    fn line_styles_share_the_browser_contract() {
        let sample: Value =
            serde_json::from_str(include_str!("../../../examples/process.project.json")).unwrap();
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/line-style-cases.json")).unwrap();
        for owner in ["screens", "symbols"] {
            for i in 0..sample[owner][0]["objects"].as_array().unwrap().len() {
                let kind = sample[owner][0]["objects"][i]["shape"]["type"]
                    .as_str()
                    .unwrap();
                if !["rectangle", "ellipse", "polyline"].contains(&kind) {
                    continue;
                }
                for case in cases.as_array().unwrap() {
                    let mut value = sample.clone();
                    let shape = &mut value[owner][0]["objects"][i]["shape"];
                    let target = if kind == "polyline" {
                        shape
                    } else {
                        if shape["paint"]["stroke"].is_null() {
                            shape["paint"]["stroke"] =
                                serde_json::json!({"color":"#334155","width":4});
                        }
                        &mut shape["paint"]["stroke"]
                    };
                    if case.get("missing").is_some() {
                        target.as_object_mut().unwrap().remove("lineStyle");
                    } else {
                        target["lineStyle"] = case["value"].clone();
                    }
                    assert_eq!(
                        Project::from_json(&value.to_string()).is_ok(),
                        case["valid"].as_bool().unwrap(),
                        "{owner}/{i}: {}",
                        case["name"]
                    );
                }
            }
        }
    }
    #[test]
    fn line_arrows_share_the_browser_contract() {
        let sample: Value =
            serde_json::from_str(include_str!("../../../examples/process.project.json")).unwrap();
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/line-arrow-cases.json")).unwrap();
        let mut checked = 0;
        for owner in ["screens", "symbols"] {
            for i in 0..sample[owner][0]["objects"].as_array().unwrap().len() {
                if sample[owner][0]["objects"][i]["shape"]["type"] != "polyline" {
                    continue;
                }
                for case in cases.as_array().unwrap() {
                    let mut value = sample.clone();
                    let shape = &mut value[owner][0]["objects"][i]["shape"];
                    if case.get("missing").is_some() {
                        shape.as_object_mut().unwrap().remove("arrow");
                    } else {
                        shape["arrow"] = case["value"].clone();
                    }
                    assert_eq!(
                        Project::from_json(&value.to_string()).is_ok(),
                        case["valid"].as_bool().unwrap(),
                        "{owner}/{i}: {}",
                        case["name"]
                    );
                }
                checked += 1;
            }
        }
        assert!(checked >= 2, "screen and definition lines");
    }
    #[test]
    fn text_styles_share_the_browser_contract() {
        let cases: Value =
            serde_json::from_str(include_str!("../../../examples/text-style-cases.json")).unwrap();
        for case in cases.as_array().unwrap() {
            let mut value: Value = serde_json::from_str(SAMPLE).unwrap();
            let object = value["screens"][0]["objects"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|o| o["shape"]["type"] == "text")
                .unwrap();
            if case.get("missing").is_some() {
                object["shape"].as_object_mut().unwrap().remove("style");
            } else {
                object["shape"]["style"] = case["value"].clone();
            }
            assert_eq!(
                Project::from_json(&value.to_string()).is_ok(),
                case["valid"].as_bool().unwrap(),
                "{}",
                case["name"]
            );
        }
        let lines: Value =
            serde_json::from_str(include_str!("../../../examples/text-line-cases.json")).unwrap();
        for case in lines.as_array().unwrap() {
            let mut value: Value = serde_json::from_str(SAMPLE).unwrap();
            let object = value["screens"][0]["objects"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|o| o["shape"]["type"] == "text")
                .unwrap();
            object["shape"]["text"] = case["text"].clone();
            let parsed = Project::from_json(&value.to_string());
            assert_eq!(
                parsed.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{:?}",
                case["text"]
            );
            if let Ok(project) = parsed {
                let text = project.0["screens"][0]["objects"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|object| object["shape"]["type"] == "text")
                    .unwrap()["shape"]["text"]
                    .clone();
                assert_eq!(&text, case.get("normalized").unwrap_or(&case["text"]));
                assert_eq!(Project::from_json(&project.to_json()).unwrap(), project);
            }
        }
    }
    #[test]
    fn canonicalizes_text_in_both_screens_and_definitions_without_losing_display_sources() {
        let mut value: Value = serde_json::from_str(include_str!(
            "../../../examples/equipment-property.project.json"
        ))
        .unwrap();
        for key in ["screens", "symbols"] {
            for owner in value[key].as_array_mut().unwrap() {
                let object = owner["objects"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|object| object["shape"]["type"] == "text")
                    .unwrap();
                object["shape"]["text"] = serde_json::json!("\r\n A \rB\u{2028}\u{2029}");
            }
        }
        let original = value.clone();
        let project = Project::from_json(&value.to_string()).unwrap();
        for key in ["screens", "symbols"] {
            let owners = project.0[key].as_array().unwrap();
            let old_owners = original[key].as_array().unwrap();
            for (owner, before) in owners.iter().zip(old_owners) {
                for (object, old) in owner["objects"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .zip(before["objects"].as_array().unwrap())
                {
                    if old["shape"]["text"] == serde_json::json!("\r\n A \rB\u{2028}\u{2029}") {
                        let mut expected = old.clone();
                        expected["shape"]["text"] = serde_json::json!("\n A \nB\n\n");
                        assert_eq!(object, &expected);
                    } else {
                        assert_eq!(object, old);
                    }
                }
            }
        }
        assert_eq!(Project::from_json(&project.to_json()).unwrap(), project);
        let mut old = project.0.clone();
        old["manifest"]["schemaVersion"] = serde_json::json!("0.31.0");
        old["manifest"]["minRuntimeVersion"] = serde_json::json!("0.31.0");
        assert!(Project::from_json(&old.to_string()).is_err());
    }

    #[test]
    fn text_wrap_round_trips_original_and_rejects_previous_schema() {
        let mut value: Value = serde_json::from_str(SAMPLE).unwrap();
        let object = value["screens"][0]["objects"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|o| o["shape"]["type"] == "text")
            .unwrap();
        object["shape"]["style"]["wrap"] = serde_json::json!("word");
        object["shape"]["text"] = serde_json::json!(" alpha beta\n\n日本語 ");
        let project = Project::from_json(&value.to_string()).unwrap();
        assert_eq!(project.0, value);
        assert_eq!(Project::from_json(&project.to_json()).unwrap(), project);
        value["manifest"]["schemaVersion"] = serde_json::json!("0.32.0");
        value["manifest"]["minRuntimeVersion"] = serde_json::json!("0.32.0");
        assert!(Project::from_json(&value.to_string()).is_err());
    }

    #[test]
    fn migrates_legacy_without_losing_geometry_or_identity() {
        let input = include_str!("../../../examples/legacy.project.json");
        let old: Value = serde_json::from_str(input).unwrap();
        let project = Project::from_json(input).unwrap();
        assert_eq!(project.0["manifest"]["schemaVersion"], "0.37.0");
        assert_eq!(project.0["manifest"]["minRuntimeVersion"], "0.37.0");
        assert_eq!(
            project.0["manifest"]["projectId"],
            old["manifest"]["projectId"]
        );
        assert_eq!(
            project.0["manifest"]["projectRevision"],
            old["manifest"]["projectRevision"]
        );
        let mut screens = old["screens"].clone();
        for screen in screens.as_array_mut().unwrap() {
            screen["background"] = Value::String("#0b1220".into());
            screen["folders"] = serde_json::json!([]);
            screen["groups"] = serde_json::json!([]);
            for object in screen["objects"].as_array_mut().unwrap() {
                object["rotation"] = serde_json::json!(0);
                if object["shape"]["type"] == "text" {
                    object["shape"]["style"] = serde_json::json!({"fontSize":(object["height"].as_f64().unwrap() * 0.7).min(512.0),"fontWeight":"normal","align":"left"});
                }
                if object["shape"]["type"] == "rectangle" || object["shape"]["type"] == "ellipse" {
                    object["shape"]["paint"] = serde_json::json!({"fill":{"enabled":true,"paint":{"type":"solid","color":object["fill"].clone(),"alpha":1}},"stroke":null});
                    object.as_object_mut().unwrap().remove("fill");
                }
            }
        }
        assert_eq!(project.0["screens"], screens);
        assert_eq!(project.0["symbols"], serde_json::json!([]));
        let mut large_text = old.clone();
        let text = large_text["screens"][0]["objects"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|o| o["shape"]["type"] == "text")
            .unwrap();
        text["height"] = serde_json::json!(1000);
        let migrated = Project::from_json(&large_text.to_string()).unwrap();
        let text = migrated.0["screens"][0]["objects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["shape"]["type"] == "text")
            .unwrap();
        assert_eq!(text["height"], 1000);
        assert_eq!(text["shape"]["style"]["fontSize"], 512.0);
        let mut invalid = old;
        invalid["futureFeature"] = Value::Bool(true);
        assert!(Project::from_json(&invalid.to_string()).is_err());
    }
    #[test]
    fn process_contract_and_round_trip() {
        let sample = include_str!("../../../examples/process.project.json");
        let project = Project::from_json(sample).unwrap();
        assert_eq!(Project::from_json(&project.to_json()).unwrap(), project);
        let cases: Value = serde_json::from_str(include_str!(
            "../../../examples/process-contract-cases.json"
        ))
        .unwrap();
        for case in cases.as_array().unwrap() {
            let mut value: Value = serde_json::from_str(sample).unwrap();
            *value.pointer_mut(case["path"].as_str().unwrap()).unwrap() = case["value"].clone();
            assert_eq!(
                Project::from_json(&value.to_string()).is_ok(),
                case["valid"].as_bool().unwrap(),
                "{}",
                case["name"]
            );
        }
    }
}
