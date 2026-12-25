//! 画面のひな形の展開（#536、docs/design/editor/screen-template.md）。
//!
//! 保存した Project は、ひな形の画面（`template` の欄を持つ画面）と表の行を持つ。
//! 展開は、ひな形の画面を行ごとの普通の画面に置き換えた Project を作る。読取り・
//! 書込みの照合・画面切替は展開後を使う。TypeScript の `screen-template.ts` と同じ
//! 結果・同じ文言にする（共通の契約: `examples/screen-template-cases.json`）。

use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};

pub(crate) struct Expansion {
    /// ひな形の画面を行ごとの画面に置き換えた Project。Runtime が使う。
    pub runtime: Value,
    /// `runtime` に、`template` の欄を外したひな形の画面を足したもの。行が 0 件の
    /// ひな形の中身も今ある検査に通すために使う。
    pub check: Value,
    /// `runtime` の画面ごとの出どころ。ひな形から作った画面は（ひな形の名前、何行目）。
    pub origins: Vec<Option<(String, usize)>>,
}

/// ひな形が 1 つも無いときは `None`（保存した形をそのまま使う）。
pub(crate) fn expand(saved: &Value) -> Result<Option<Expansion>, String> {
    let screens = saved["screens"].as_array().unwrap();
    if screens
        .iter()
        .all(|screen| screen.get("template").is_none())
    {
        return Ok(None);
    }
    // 展開後の画面の枚数は、行を複製する前に数える（保存した形は画面 100 件 × 行
    // 100 件まで書けるので、複製してから schema で拒否すると過大な複製になる）。
    let pages: usize = screens
        .iter()
        .map(|screen| match screen.get("template") {
            Some(template) => template["instances"].as_array().unwrap().len(),
            None => 1,
        })
        .sum();
    if pages > MAX_SCREENS {
        return Err(format!(
            "ひな形の行を展開すると画面が {pages} 枚になります。{MAX_SCREENS} 枚までにしてください"
        ));
    }
    // 画面の一覧に並べたひな形を、どのページに替えるか。
    let pages_of: HashMap<&str, Vec<Value>> = screens
        .iter()
        .filter_map(|screen| {
            let rows = screen.get("template")?["instances"].as_array().unwrap();
            let pages = rows.iter().map(|row| row["id"].clone()).collect();
            Some((screen["id"].as_str().unwrap(), pages))
        })
        .collect();
    let mut runtime = Vec::new();
    let mut check = Vec::new();
    let mut origins = Vec::new();
    let mut template_ids = HashSet::new();
    for screen in screens {
        let Some(template) = screen.get("template") else {
            let mut screen = screen.clone();
            resolve_page_lists(&mut screen, &pages_of);
            runtime.push(screen.clone());
            check.push(screen);
            origins.push(None);
            continue;
        };
        let title = screen["name"].as_str().unwrap();
        template_ids.insert(screen["id"].as_str().unwrap());
        let mut names = HashSet::new();
        for parameter in template["parameters"].as_array().unwrap() {
            let name = parameter["name"].as_str().unwrap();
            if !names.insert(name) {
                return Err(format!(
                    "ひな形「{title}」: 引数の名前「{name}」が重複しています"
                ));
            }
        }
        let mut equipment = EquipmentRows::new(saved, screen)
            .map_err(|problem| format!("ひな形「{title}」: {problem}"))?;
        let mut plain = screen.clone();
        plain.as_object_mut().unwrap().remove("template");
        resolve_page_lists(&mut plain, &pages_of);
        let source = plain.clone();
        // ひな形そのものには次・前のページが無い。
        resolve_page_steps(&mut plain, None, None);
        // 行が無くても、ひな形の中の書き方は確かめる。
        substitute_screen(&mut plain.clone(), &Check(&names))
            .map_err(|(part, problem)| format!("ひな形「{title}」の{part}: {problem}"))?;
        let rows = template["instances"].as_array().unwrap();
        for (index, row) in rows.iter().enumerate() {
            let number = index + 1;
            let values = row["values"].as_object().unwrap();
            let translations = row.get("valueTranslations").and_then(Value::as_object);
            let declared = values.len() == names.len()
                && values.keys().all(|name| names.contains(name.as_str()))
                && translations.into_iter().flat_map(Map::values).all(|map| {
                    map.as_object()
                        .unwrap()
                        .keys()
                        .all(|name| names.contains(name.as_str()))
                });
            if !declared {
                return Err(format!(
                    "ひな形「{title}」の {number} 行目: 引数の値が宣言と合いません"
                ));
            }
            let mut page = source.clone();
            let page_id = |index: usize| rows.get(index).and_then(|row| row["id"].as_str());
            resolve_page_steps(
                &mut page,
                index.checked_sub(1).and_then(page_id),
                page_id(index + 1),
            );
            let targets = hide_objects(&mut page, row)
                .and_then(|()| equipment.row(row, number, &page["objects"]))
                .map_err(|problem| format!("ひな形「{title}」の {number} 行目: {problem}"))?;
            let row_id = row["id"].as_str().unwrap();
            renew_ids(&mut page, row_id);
            replace_equipment(&mut page["objects"], &targets);
            substitute_screen(
                &mut page,
                &Fill {
                    values,
                    translations,
                },
            )
            .map_err(|(part, problem)| format!("ひな形「{title}」の{part}: {problem}"))?;
            runtime.push(page.clone());
            check.push(page);
            origins.push(Some((title.to_string(), number)));
        }
        check.push(plain);
    }
    if runtime.is_empty() {
        return Err("表示する画面がありません。ひな形に行を足してください".into());
    }
    let mut expanded = saved.clone();
    expanded["screens"] = Value::Array(runtime);
    // 行が 0 件のひな形だけが使う画像は、展開後には使用先が無い。展開後の Project も
    // 普通の Project として読める（未使用の画像資産宣言が無い）ように、宣言から外す。
    let used: HashSet<String> = crate::referenced_assets(&expanded)
        .into_iter()
        .map(str::to_string)
        .collect();
    expanded["assets"]
        .as_array_mut()
        .unwrap()
        .retain(|asset| used.contains(asset["id"].as_str().unwrap()));
    if refers_to(&expanded, &template_ids) {
        return Err(
            "ひな形の画面は、行き先・埋め込み・運転表示の枠に指定できません。行のページを指定してください"
                .into(),
        );
    }
    let mut checked = saved.clone();
    checked["screens"] = Value::Array(check);
    Ok(Some(Expansion {
        runtime: expanded,
        check: checked,
        origins,
    }))
}

/// 展開後の画面の上限（schema の `screens` の `maxItems`）。
const MAX_SCREENS: usize = 100;

/// 画面の一覧（`pageList`）に並べたひな形の画面を、その場所で、表の並びの行のページに
/// 替える。先に並んでいるページは繰り返さない。
fn resolve_page_lists(screen: &mut Value, pages_of: &HashMap<&str, Vec<Value>>) {
    for object in screen["objects"].as_array_mut().unwrap() {
        let shape = &mut object["shape"];
        if shape["type"] != "pageList" {
            continue;
        }
        let mut seen = HashSet::new();
        let ids: Vec<Value> = shape["screenIds"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|id| match pages_of.get(id.as_str().unwrap()) {
                Some(pages) => pages.as_slice(),
                None => std::slice::from_ref(id),
            })
            .filter(|id| seen.insert(id.as_str().unwrap()))
            .cloned()
            .collect();
        shape["screenIds"] = Value::Array(ids);
    }
}

/// 画面切替ボタンの行き先「次のページ」「前のページ」を、表の隣の行のページに替える。
/// 隣の行が無ければ行き先を外す（押せないボタンになる）。
fn resolve_page_steps(page: &mut Value, previous: Option<&str>, next: Option<&str>) {
    for object in page["objects"].as_array_mut().unwrap() {
        let shape = object["shape"].as_object_mut().unwrap();
        if shape["type"] != "navButton" {
            continue;
        }
        let step = match shape
            .get("target")
            .and_then(|target| target["kind"].as_str())
        {
            Some("nextPage") => next,
            Some("previousPage") => previous,
            _ => continue,
        };
        match step {
            Some(id) => {
                shape["target"] = serde_json::json!({ "kind": "screen", "screenId": id });
            }
            None => {
                shape.remove("target");
            }
        }
    }
}

/// 行の `hiddenObjectIds` の部品を、ページから取り除く。隠した部品はタグを読まず、
/// 機器の対応も要らない。グループからは外し（残りが 1 つならグループも無くす）、
/// 隠した部品への配管の接続は外す（端点の位置は保存した値のまま）。
fn hide_objects(page: &mut Value, row: &Value) -> Result<(), String> {
    let hidden: HashSet<&str> = row
        .get("hiddenObjectIds")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|id| id.as_str().unwrap())
        .collect();
    if hidden.is_empty() {
        return Ok(());
    }
    let is_hidden = |id: &Value| hidden.contains(id.as_str().unwrap());
    let objects = page["objects"].as_array_mut().unwrap();
    let before = objects.len();
    objects.retain(|object| !is_hidden(&object["id"]));
    if before - objects.len() != hidden.len() {
        return Err("隠す部品がひな形に見つかりません".into());
    }
    for object in objects {
        let title = object
            .get("name")
            .unwrap_or(&object["id"])
            .as_str()
            .unwrap()
            .to_string();
        let shape = object["shape"].as_object_mut().unwrap();
        if shape
            .get("stateColor")
            .is_some_and(|color| is_hidden(&color["textId"]))
        {
            return Err(format!(
                "部品「{title}」の色が、隠す部品に従っています。一緒に隠すか、色の設定を変えてください"
            ));
        }
        if let Some(ends) = shape.get_mut("connections").and_then(Value::as_object_mut) {
            ends.retain(|_, end| !is_hidden(&end["targetObjectId"]));
            if ends.is_empty() {
                shape.remove("connections");
            }
        }
    }
    let groups = page["groups"].as_array_mut().unwrap();
    for group in groups.iter_mut() {
        group["memberIds"]
            .as_array_mut()
            .unwrap()
            .retain(|id| !is_hidden(id));
    }
    groups.retain(|group| group["memberIds"].as_array().unwrap().len() > 1);
    Ok(())
}

/// 機器を指す項目（Symbol 配置の `equipmentId`、表のセルの `equipmentSlot`）の機器を、
/// 重複なしで集める。
fn used_equipment<'a>(value: &'a Value, used: &mut Vec<&'a str>) {
    match value {
        Value::Object(map) => {
            for (key, item) in map {
                match item.as_str() {
                    Some(id) if key == "equipmentId" => {
                        if !used.contains(&id) {
                            used.push(id);
                        }
                    }
                    _ => used_equipment(item, used),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| used_equipment(item, used)),
        _ => {}
    }
}

/// `used_equipment` が集める項目を、この行の機器に替える。
fn replace_equipment(value: &mut Value, targets: &HashMap<&str, &str>) {
    match value {
        Value::Object(map) => {
            for (key, item) in map {
                match item.as_str().and_then(|id| targets.get(id)) {
                    Some(target) if key == "equipmentId" => *item = Value::String((*target).into()),
                    _ => replace_equipment(item, targets),
                }
            }
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| replace_equipment(item, targets)),
        _ => {}
    }
}

/// ひな形に置いた機器の、行ごとの置き換え先の検査（書込みの境界）。画面で使う機器は、
/// すべての行が別々の機器へ対応させる「ページごとの機器」か、`sharedEquipment` に明示
/// した「全ページで共通の機器」のどちらかにする。どちらでもないまま展開すると、行の
/// ページの書込み・小窓・札が代表の機器を指し、host の id の照合では防げない。
struct EquipmentRows<'a> {
    /// 機器の id →（種別の id、機器番号）。
    ledger: HashMap<&'a str, (&'a str, &'a str)>,
    shared: HashSet<&'a str>,
    /// 画面で使う機器のうち、共通でないもの。
    paged: Vec<&'a str>,
    /// これまでの行が使った機器 → その行の番号。
    taken: HashMap<&'a str, usize>,
}
impl<'a> EquipmentRows<'a> {
    fn new(saved: &'a Value, screen: &'a Value) -> Result<Self, String> {
        let ledger: HashMap<_, _> = saved["equipment"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| {
                (
                    item["id"].as_str().unwrap(),
                    (
                        item["typeId"].as_str().unwrap(),
                        item["code"].as_str().unwrap(),
                    ),
                )
            })
            .collect();
        let shared: HashSet<_> = screen["template"]["sharedEquipment"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|id| id.as_str().unwrap())
            .collect();
        if shared.iter().any(|id| !ledger.contains_key(id)) {
            return Err("共通の機器が台帳に見つかりません".into());
        }
        let mut paged = Vec::new();
        used_equipment(&screen["objects"], &mut paged);
        paged.retain(|id| !shared.contains(id));
        if paged.iter().any(|id| !ledger.contains_key(id)) {
            return Err("関連付けた機器が見つかりません".into());
        }
        Ok(Self {
            ledger,
            shared,
            paged,
            taken: HashMap::new(),
        })
    }

    /// 行の対応を確かめ、画面で使う機器の置き換え先を返す。画面で使っていない機器
    /// （この行で隠した部品だけが使う機器を含む）の対応は、台帳にあることだけを
    /// 確かめて、展開には使わない。`objects` は、隠した部品を除いた行の部品。
    fn row(
        &mut self,
        row: &'a Value,
        number: usize,
        objects: &Value,
    ) -> Result<HashMap<&'a str, &'a str>, String> {
        let mut shown = Vec::new();
        used_equipment(objects, &mut shown);
        let given = row.get("equipment").and_then(Value::as_object);
        let mut entries: Vec<(&str, &str)> = given
            .into_iter()
            .flatten()
            .map(|(from, to)| (from.as_str(), to.as_str().unwrap()))
            .collect();
        entries.sort_unstable();
        for (from, to) in entries {
            let (Some((_, code)), true) = (self.ledger.get(from), self.ledger.contains_key(to))
            else {
                return Err("対応の機器が台帳に見つかりません".into());
            };
            if self.shared.contains(from) {
                return Err(format!(
                    "共通の機器「{code}」には、行ごとの機器を指定できません"
                ));
            }
        }
        let mut targets = HashMap::new();
        for from in self.paged.iter().filter(|from| shown.contains(*from)) {
            let (kind, code) = self.ledger[from];
            let Some(to) = given.and_then(|map| map.get(*from)).and_then(Value::as_str) else {
                return Err(format!("機器「{code}」に対応する機器がありません。ひな形の表で、行ごとの機器か全ページで共通かを選んでください"));
            };
            let (to_kind, to_code) = self.ledger[to];
            if to_kind != kind {
                return Err(format!(
                    "機器「{code}」に、種別の違う機器「{to_code}」が対応しています"
                ));
            }
            if self.shared.contains(to) {
                return Err(format!(
                    "機器「{to_code}」は共通の機器なので、行ごとの機器にできません"
                ));
            }
            if let Some(other) = self.taken.insert(to, number) {
                return Err(if other == number {
                    format!("機器「{to_code}」が 1 つの行で重複しています")
                } else {
                    format!("機器「{to_code}」は {other} 行目でも使っています")
                });
            }
            targets.insert(*from, to);
        }
        Ok(targets)
    }
}

/// 画面を指す項目（`screenId`・運転表示の枠の 3 項目）が、ひな形の画面を指しているか。
fn refers_to(value: &Value, template_ids: &HashSet<&str>) -> bool {
    match value {
        Value::Object(map) => map.iter().any(|(key, item)| {
            (matches!(
                key.as_str(),
                "screenId" | "startScreenId" | "headerScreenId" | "footerScreenId"
            ) && item.as_str().is_some_and(|id| template_ids.contains(id)))
                || refers_to(item, template_ids)
        }),
        Value::Array(items) => items.iter().any(|item| refers_to(item, template_ids)),
        _ => false,
    }
}

/// 行の id と元の id から、展開後の id を決める。2 つの id（小文字の文字列）を
/// つないだ ASCII の SHA-256 の先頭 16 バイトを、UUIDv7 の形（版 7・variant 10）に
/// する。排他的論理和は、連番に近い id どうし（見本や外部のツールが作る id）で
/// 重なるので使わない。
pub(crate) fn derive_id(row_id: &str, id: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("{row_id}{id}").as_bytes());
    let mut out = [0u8; 16];
    out.copy_from_slice(&digest[..16]);
    out[6] = (out[6] & 0x0f) | 0x70;
    out[8] = (out[8] & 0x3f) | 0x80;
    let hex: String = out.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

/// ページの id を行の id にし、画面の中の id と、それを指す項目を付け替える。
/// 付け替える項目は TS の `renewOwnerIds` と同じ（フォルダー・配置・グループ・
/// 配色元の Text・接続の端）に、搬送区画の id を加えたもの。
fn renew_ids(page: &mut Value, row_id: &str) {
    let renew = |value: &mut Value| {
        if let Some(id) = value.as_str() {
            *value = Value::String(derive_id(row_id, id));
        }
    };
    page["id"] = Value::String(row_id.into());
    if let Some(conveyor) = page.get_mut("conveyor") {
        renew(&mut conveyor["id"]);
    }
    for folder in page["folders"].as_array_mut().unwrap() {
        renew(&mut folder["id"]);
        if let Some(parent) = folder.get_mut("parentId") {
            renew(parent);
        }
    }
    for group in page["groups"].as_array_mut().unwrap() {
        renew(&mut group["id"]);
        for member in group["memberIds"].as_array_mut().unwrap() {
            renew(member);
        }
    }
    for object in page["objects"].as_array_mut().unwrap() {
        renew(&mut object["id"]);
        if let Some(folder) = object.get_mut("folderId") {
            renew(folder);
        }
        let shape = &mut object["shape"];
        if let Some(source) = shape
            .get_mut("stateColor")
            .and_then(|v| v.get_mut("textId"))
        {
            renew(source);
        }
        if let Some(ends) = shape.get_mut("connections").and_then(Value::as_object_mut) {
            for end in ends.values_mut() {
                if let Some(target) = end.get_mut("targetObjectId") {
                    renew(target);
                }
            }
        }
    }
}

/// `{名前}` の置き換え方。`locale` は訳の言語（原文は `None`）。
trait Lookup {
    fn value(&self, name: &str, locale: Option<&str>) -> Option<String>;
}

/// 書き方だけを確かめる（宣言にある名前はそのまま残す）。
struct Check<'a>(&'a HashSet<&'a str>);
impl Lookup for Check<'_> {
    fn value(&self, name: &str, _: Option<&str>) -> Option<String> {
        self.0.contains(name).then(String::new)
    }
}

struct Fill<'a> {
    values: &'a Map<String, Value>,
    translations: Option<&'a Map<String, Value>>,
}
impl Lookup for Fill<'_> {
    fn value(&self, name: &str, locale: Option<&str>) -> Option<String> {
        locale
            .and_then(|locale| self.translations?.get(locale)?.get(name))
            .or_else(|| self.values.get(name))
            .and_then(Value::as_str)
            .map(str::to_string)
    }
}

/// 1 つの文字列の `{名前}` を置き換える。`{{`・`}}` は文字としての `{`・`}`。
fn substitute(text: &str, lookup: &dyn Lookup, locale: Option<&str>) -> Result<String, String> {
    if !text.contains(['{', '}']) {
        return Ok(text.to_string());
    }
    let unbalanced =
        || "{ と } の対応を確かめてください（文字としては {{ と }} と書きます）".to_string();
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['{', '}']) {
        out.push_str(&rest[..at]);
        let brace = &rest[at..at + 1];
        rest = &rest[at + 1..];
        if rest.starts_with(brace) {
            out.push_str(brace);
            rest = &rest[1..];
            continue;
        }
        if brace == "}" {
            return Err(unbalanced());
        }
        let end = rest.find(['{', '}']).ok_or_else(unbalanced)?;
        if &rest[end..end + 1] == "{" {
            return Err(unbalanced());
        }
        let name = &rest[..end];
        let value = lookup
            .value(name, locale)
            .ok_or_else(|| format!("引数「{name}」は宣言にありません"))?;
        out.push_str(&value);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

type Located = (String, String);

/// ひな形の画面の、置き換える場所すべてに `substitute` を当てる。エラーは（場所、内容）。
fn substitute_screen(screen: &mut Value, lookup: &dyn Lookup) -> Result<(), Located> {
    let apply = |value: &mut Value, locale: Option<&str>| -> Result<(), String> {
        if let Some(text) = value.as_str() {
            *value = Value::String(substitute(text, lookup, locale)?);
        }
        Ok(())
    };
    let translations = |value: Option<&mut Value>| -> Result<(), String> {
        for (locale, text) in value.and_then(Value::as_object_mut).into_iter().flatten() {
            apply(text, Some(locale.as_str()))?;
        }
        Ok(())
    };
    let binding = |owner: &mut Value| -> Result<(), String> {
        match owner
            .get_mut("binding")
            .and_then(|b| b.get_mut("externalName"))
        {
            Some(name) => apply(name, None),
            None => Ok(()),
        }
    };
    (|| {
        apply(&mut screen["name"], None)?;
        translations(screen.get_mut("nameTranslations"))
    })()
    .map_err(|problem| ("画面名".to_string(), problem))?;
    for object in screen["objects"].as_array_mut().unwrap() {
        let part = format!(
            "部品「{}」",
            object
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_else(|| object["id"].as_str().unwrap())
        );
        let shape = &mut object["shape"];
        (|| {
            binding(shape)?;
            match shape["type"].as_str().unwrap() {
                "text" => {
                    if let Some(text) = shape.get_mut("text") {
                        apply(text, None)?;
                    }
                    translations(shape.get_mut("textTranslations"))?;
                }
                // 配置ごとの文言（#345）。空になった原文は「文字を出さない」なので訳も外し、
                // 空になった訳はその言語だけ外して原文を出す。
                "symbol" => {
                    let values = shape.get_mut("textValues").and_then(Value::as_object_mut);
                    for owner in values.into_iter().flat_map(|map| map.values_mut()) {
                        apply(&mut owner["text"], None)?;
                        translations(owner.get_mut("textTranslations"))?;
                        drop_blank_translations(owner);
                    }
                }
                "navButton" => {
                    if let Some(label) = shape.get_mut("label") {
                        apply(label, None)?;
                    }
                }
                // 警報の一覧の見出し。空になったら既定の見出しを出す。
                "eventList" => {
                    if let Some(title) = shape.get_mut("title") {
                        apply(&mut title["text"], None)?;
                        translations(title.get_mut("textTranslations"))?;
                        drop_blank_translations(title);
                    }
                }
                "table" => {
                    for row in shape["cells"].as_array_mut().unwrap() {
                        for cell in row.as_array_mut().unwrap() {
                            if let Some(text) = cell.get_mut("text") {
                                apply(text, None)?;
                            }
                            binding(cell)?;
                        }
                    }
                }
                _ => {}
            }
            // 図形の中の文字（面の図形の `label` はオブジェクト。画面切替ボタンの
            // `label` は文字列で、上で済んでいる）。
            if let Some(label) = shape.get_mut("label").filter(|label| label.is_object()) {
                if let Some(text) = label.get_mut("text") {
                    apply(text, None)?;
                }
                translations(label.get_mut("textTranslations"))?;
                binding(label)?;
            }
            Ok(())
        })()
        .map_err(|problem: String| (part, problem))?;
    }
    Ok(())
}

/// 置き換えた後の、配置ごとの文言 1 つを保存の決まりに合わせる。TS の
/// `dropBlankTranslations` と同じ。
fn drop_blank_translations(owner: &mut Value) {
    let hidden = owner["text"] == "";
    let Some(map) = owner
        .get_mut("textTranslations")
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    // 空白の範囲は schema の訳の決まり（`shapeTextTranslations`）と同じ。
    map.retain(|_, text| {
        !hidden
            && !text
                .as_str()
                .unwrap()
                .chars()
                .all(|c| c.is_whitespace() || c == '\u{feff}')
    });
    if map.is_empty() {
        owner.as_object_mut().unwrap().remove("textTranslations");
    }
}

/// 展開後の schema の検査のエラーに、どのひな形の何行目かを添える。
pub(crate) fn locate(origins: &[Option<(String, usize)>], path: &str, message: &str) -> String {
    let origin = path
        .strip_prefix("/screens/")
        .and_then(|rest| rest.split('/').next()?.parse::<usize>().ok())
        .and_then(|index| origins.get(index)?.as_ref());
    match origin {
        Some((title, number)) => {
            format!("ひな形「{title}」の {number} 行目の展開後: {path} {message}")
        }
        None => format!("ひな形の展開後: {path} {message}"),
    }
}

#[cfg(test)]
mod tests {
    use super::{derive_id, used_equipment};
    use crate::Project;
    use serde_json::Value;

    const SAMPLE: &str = include_str!("../../../examples/screen-template.project.json");

    /// 契約ケースの `edits` を当てる。`value` が無い項目は消す。配列の末尾は `-`。
    fn edit(document: &mut Value, edits: &Value) {
        for item in edits.as_array().unwrap() {
            let path = item["path"].as_str().unwrap();
            let (parent, key) = path.rsplit_once('/').unwrap();
            let parent = document.pointer_mut(parent).unwrap();
            match (parent, item.get("value")) {
                (Value::Array(items), Some(value)) if key == "-" => items.push(value.clone()),
                (Value::Array(items), Some(value)) => {
                    items[key.parse::<usize>().unwrap()] = value.clone()
                }
                (Value::Array(items), None) => {
                    items.remove(key.parse().unwrap());
                }
                (Value::Object(map), Some(value)) => {
                    map.insert(key.into(), value.clone());
                }
                (Value::Object(map), None) => {
                    map.remove(key).unwrap();
                }
                _ => panic!("{path}"),
            }
        }
    }

    /// ページごとの、画面切替ボタンの行き先（画面の id、無ければ null）。
    fn nav_targets(screen: &Value) -> Vec<&Value> {
        screen["objects"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|object| object["shape"]["type"] == "navButton")
            .map(|object| &object["shape"]["target"]["screenId"])
            .collect()
    }

    /// ページごとの、画面の一覧に並ぶ画面の id。
    fn page_lists(screen: &Value) -> Vec<&Value> {
        screen["objects"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|object| object["shape"]["type"] == "pageList")
            .map(|object| &object["shape"]["screenIds"])
            .collect()
    }

    /// ページの部品の数、グループごとの部品の数、配管の接続の端の数。
    fn contents(screen: &Value) -> Value {
        let objects = screen["objects"].as_array().unwrap();
        let groups: Vec<usize> = screen["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|group| group["memberIds"].as_array().unwrap().len())
            .collect();
        let connections: usize = objects
            .iter()
            .filter_map(|object| object["shape"].get("connections"))
            .map(|ends| ends.as_object().unwrap().len())
            .sum();
        serde_json::json!({ "objects": objects.len(), "groups": groups, "connections": connections })
    }

    #[test]
    fn shared_screen_template_contract() {
        let base: Value = serde_json::from_str(SAMPLE).unwrap();
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../examples/screen-template-cases.json"))
                .unwrap();
        for case in cases {
            let mut input = base.clone();
            edit(&mut input, &case["edits"]);
            let parsed = Project::from_json(&input.to_string());
            assert_eq!(
                parsed.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{} {:?}",
                case["name"],
                parsed.as_ref().err()
            );
            match parsed {
                Ok(project) => {
                    assert_eq!(
                        project.as_value()["screens"].as_array().unwrap().len() as u64,
                        case["screens"].as_u64().unwrap(),
                        "{}",
                        case["name"]
                    );
                    assert_eq!(project.saved_value(), &input, "{}", case["name"]);
                    if let Some(expected) = case.get("equipment") {
                        let pages: Vec<Vec<&str>> = project.as_value()["screens"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|screen| {
                                let mut used = Vec::new();
                                used_equipment(&screen["objects"], &mut used);
                                used
                            })
                            .collect();
                        assert_eq!(&serde_json::json!(pages), expected, "{}", case["name"]);
                    }
                    if let Some(expected) = case.get("pageLists") {
                        let pages: Vec<Vec<&Value>> = project.as_value()["screens"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(page_lists)
                            .collect();
                        assert_eq!(&serde_json::json!(pages), expected, "{}", case["name"]);
                    }
                    if let Some(expected) = case.get("eventTitles") {
                        let pages: Vec<Vec<&Value>> = project.as_value()["screens"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|screen| {
                                screen["objects"]
                                    .as_array()
                                    .unwrap()
                                    .iter()
                                    .filter(|object| object["shape"]["type"] == "eventList")
                                    .map(|object| &object["shape"]["title"])
                                    .collect()
                            })
                            .collect();
                        assert_eq!(&serde_json::json!(pages), expected, "{}", case["name"]);
                    }
                    if let Some(expected) = case.get("navTargets") {
                        let pages: Vec<Vec<&Value>> = project.as_value()["screens"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(nav_targets)
                            .collect();
                        assert_eq!(&serde_json::json!(pages), expected, "{}", case["name"]);
                    }
                    if let Some(expected) = case.get("contents") {
                        let pages: Vec<Value> = project.as_value()["screens"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(contents)
                            .collect();
                        assert_eq!(&serde_json::json!(pages), expected, "{}", case["name"]);
                    }
                    // 展開後の Project は、ひな形の無い普通の Project として読める
                    // （Runtime と host は展開後を読み直す）。
                    let plain = Project::from_json(&project.as_value().to_string())
                        .unwrap_or_else(|error| panic!("{} {error}", case["name"]));
                    assert_eq!(plain.as_value(), project.as_value(), "{}", case["name"]);
                    assert_eq!(
                        Project::from_json(&project.to_json()).unwrap(),
                        project,
                        "{}",
                        case["name"]
                    );
                }
                Err(error) => {
                    if let Some(expected) = case["error"].as_str() {
                        assert!(error.contains(expected), "{} {error}", case["name"]);
                    }
                }
            }
        }
    }

    /// 配置ごとの文言（#345）。TS の `symbol-text.test.ts` も同じケースを読む。
    #[test]
    fn shared_symbol_text_argument_contract() {
        let base: Value = serde_json::from_str(include_str!(
            "../../../examples/symbol-text-argument.project.json"
        ))
        .unwrap();
        let cases: Vec<Value> = serde_json::from_str(include_str!(
            "../../../examples/symbol-text-argument-cases.json"
        ))
        .unwrap();
        for case in cases {
            let name = &case["name"];
            let mut input = base.clone();
            edit(&mut input, &case["edits"]);
            let parsed = Project::from_json(&input.to_string());
            assert_eq!(
                parsed.is_ok(),
                case["valid"].as_bool().unwrap(),
                "{name} {:?}",
                parsed.as_ref().err()
            );
            match parsed {
                Ok(project) => {
                    assert_eq!(project.saved_value(), &input, "{name}");
                    if let Some(expected) = case.get("firstPage") {
                        let page = &project.as_value()["screens"][1];
                        assert_eq!(
                            &page["objects"][0]["shape"]["textValues"], expected,
                            "{name}"
                        );
                    }
                    // 展開後も、そのまま普通の Project として読める。
                    Project::from_json(&project.as_value().to_string())
                        .unwrap_or_else(|error| panic!("{name} {error}"));
                }
                Err(error) => {
                    if let Some(expected) = case["error"].as_str() {
                        assert!(error.contains(expected), "{name} {error}");
                    }
                }
            }
        }
    }

    /// 改行は、配置の値でも訳でも LF にそろえてから検査する。
    #[test]
    fn symbol_text_values_normalize_newlines() {
        let mut input: Value = serde_json::from_str(include_str!(
            "../../../examples/symbol-text-argument.project.json"
        ))
        .unwrap();
        let values = &mut input["screens"][0]["objects"][1]["shape"]["textValues"];
        let value = values.as_object_mut().unwrap().values_mut().next().unwrap();
        value["text"] = "a\r\nb\u{2028}c".into();
        value["textTranslations"] = serde_json::json!({ "en": "d\re" });
        let project = Project::from_json(&input.to_string()).unwrap();
        let values = &project.saved_value()["screens"][0]["objects"][1]["shape"]["textValues"];
        let value = values.as_object().unwrap().values().next().unwrap();
        assert_eq!(value["text"], "a\nb\nc");
        assert_eq!(value["textTranslations"]["en"], "d\ne");
    }

    /// 展開の結果そのもの。TS も同じファイルと比べる。作り直すときは
    /// `SCADA_BLESS_SCREEN_TEMPLATE=1 cargo test -p scada-model screen_template` の後に prettier。
    #[test]
    fn sample_expands_to_the_shared_result() {
        let project = Project::from_json(SAMPLE).unwrap();
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/screen-template.expanded.json"
        );
        if std::env::var_os("SCADA_BLESS_SCREEN_TEMPLATE").is_some() {
            std::fs::write(
                path,
                serde_json::to_string_pretty(project.as_value()).unwrap() + "\n",
            )
            .unwrap();
        }
        let expected: Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(project.as_value(), &expected);
        assert!(project.as_value()["screens"]
            .as_array()
            .unwrap()
            .iter()
            .all(|screen| screen.get("template").is_none()));
        // 展開後の Project は、ひな形の無い普通の Project として読める。
        let plain = Project::from_json(&expected.to_string()).unwrap();
        assert_eq!(plain.as_value(), &expected);
        assert_eq!(plain.saved_value(), &expected);
    }

    #[test]
    fn read_bindings_come_from_the_pages() {
        let project = Project::from_json(SAMPLE).unwrap();
        let names: Vec<String> = project
            .text_bindings()
            .into_iter()
            .map(|binding| binding.external_name)
            .collect();
        assert_eq!(
            names,
            [
                "LINE1.AN1.RUN",
                "LINE1.AN1.PV",
                "LINE1.AN2.RUN",
                "LINE1.AN2.PV",
                "LINE1.AN3.RUN",
                "LINE1.AN3.PV"
            ]
        );
    }

    #[test]
    fn derived_ids_keep_the_uuid_v7_form_and_differ_by_row_and_source() {
        let rows = [
            "019c0536-0000-7000-8000-000000000101",
            "019c0536-0000-7000-8000-000000000102",
        ];
        let ids = [
            "019c0536-0000-7000-8000-000000000031",
            "019c0536-0000-7000-8000-000000000032",
        ];
        let mut seen = std::collections::HashSet::new();
        for row in rows {
            for id in ids {
                let derived = derive_id(row, id);
                let bytes = derived.as_bytes();
                assert_eq!(derived.len(), 36);
                assert_eq!(bytes[14], b'7', "{derived}");
                assert!(b"89ab".contains(&bytes[19]), "{derived}");
                assert!(seen.insert(derived));
            }
        }
        assert_eq!(derive_id(rows[0], ids[0]), derive_id(rows[0], ids[0]));
    }
}
