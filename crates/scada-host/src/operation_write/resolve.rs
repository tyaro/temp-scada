//! Steps 1 and 3 of the operation write (operation stage-3 design §4): the
//! request's shape, and its resolution against the applied Project (§3).
//! Pure: nothing here reads the clock, the auth state or the Hub.
use scada_model::Project;
use serde::Deserialize;
use serde_json::{json, Value};

use super::condition::{condition_of, Condition};
use super::reason;

/// Upper bound of every id of a request, in characters (§4 "要求").
pub const MAX_ID_CHARS: usize = 128;
/// Upper bound of the typed input text. The design leaves it open; a text
/// longer than any number a slot can take is a malformed request, not a
/// value to record.
pub const MAX_INPUT_CHARS: usize = 128;

/// The `operation_write` request (§4 "要求"). The external name is never
/// sent: the host resolves it from the applied Project.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OperationWriteRequest {
    pub project_id: String,
    /// The applied Project's `projectDigest` the confirmation was built from.
    pub project_digest: String,
    pub screen_id: String,
    pub object_id: String,
    pub equipment_id: String,
    pub slot_name: String,
    /// A button of the slot's `write.buttons`; exactly one of this and
    /// `input` is given.
    #[serde(default)]
    pub button_index: Option<u64>,
    /// The typed text of the slot's `write.input`, as typed (§3).
    #[serde(default)]
    pub input: Option<String>,
    /// The value the confirmation showed.
    pub expected_value: Value,
    /// The pressed cell of a screen table (screen-write-entry §5.3, #312
    /// W3b). Step 3 checks that the placement is a table whose cell shows
    /// this equipment's slot (`equipmentSlot`). Never recorded: the
    /// placement and the slot identify the write.
    #[serde(default)]
    pub cell: Option<CellRef>,
    /// What the confirmation's values were read from (§7.1 の 7 of the
    /// terminal connection design): required; a request without it, or
    /// with a part of it missing, is `invalid_request` (the screen and the
    /// host are one version, so there is no compatible default).
    #[serde(default)]
    pub hub: Option<HubBinding>,
}

/// The server's start, the Hub and its generation of the values a
/// confirmation was opened on (the `hub` of the read frame, §3.2), never
/// asked again for the write. Step 4 and the server's relay refuse the
/// write (`hub_mismatch`) unless all three are still the server's.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HubBinding {
    #[serde(default)]
    pub instance_id: String,
    #[serde(default)]
    pub hub_id: String,
    #[serde(default)]
    pub generation: Option<u64>,
}

/// A well-formed [`HubBinding`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bound {
    pub instance_id: scada_server::InstanceId,
    pub hub_id: String,
    pub generation: u64,
}

impl HubBinding {
    /// The binding when every part is given and the `instanceId` is one.
    pub fn bound(&self) -> Option<Bound> {
        let instance_id = self.instance_id.trim().parse().ok()?;
        let chars = self.hub_id.trim().chars().count();
        if chars == 0 || chars > MAX_ID_CHARS {
            return None;
        }
        Some(Bound {
            instance_id,
            hub_id: self.hub_id.trim().to_owned(),
            generation: self.generation?,
        })
    }
}

/// A cell of a screen table, by its row and column (from 0).
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CellRef {
    pub row: u64,
    pub column: u64,
}

/// Step 1: whether the request is well formed. A malformed request is
/// refused with `invalid_request` and never recorded (§4); the detail is for
/// the log only.
pub fn check_shape(request: &OperationWriteRequest) -> Result<(), &'static str> {
    for (name, id) in [
        ("projectId", &request.project_id),
        ("projectDigest", &request.project_digest),
        ("screenId", &request.screen_id),
        ("objectId", &request.object_id),
        ("equipmentId", &request.equipment_id),
        ("slotName", &request.slot_name),
    ] {
        let chars = id.chars().count();
        if chars == 0 || chars > MAX_ID_CHARS {
            return Err(name);
        }
    }
    if request.hub.as_ref().and_then(HubBinding::bound).is_none() {
        return Err("hub");
    }
    match (&request.button_index, &request.input) {
        (Some(_), None) => Ok(()),
        (None, Some(input)) if input.chars().count() <= MAX_INPUT_CHARS => Ok(()),
        (None, Some(_)) => Err("input"),
        _ => Err("buttonIndex/input"),
    }
}

/// The Project applied on this terminal (§4-3): the one the host read from
/// the saved file, with its id and `projectDigest`.
#[derive(Clone, Copy, Debug)]
pub struct AppliedProject<'a> {
    pub id: &'a str,
    pub digest: &'a str,
    pub project: &'a Project,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotType {
    Bool,
    Number,
    State,
}

/// A value the Project resolves to: a button's fixed value or a parsed input.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WriteValue {
    Bool(bool),
    Number(f64),
}

impl WriteValue {
    pub fn to_json(self) -> Value {
        match self {
            Self::Bool(value) => json!(value),
            Self::Number(value) => json!(value),
        }
    }
}

/// A request resolved against the applied Project.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub equipment_code: String,
    pub slot_type: SlotType,
    /// The slot's external name.
    pub tag: String,
    pub value: WriteValue,
    /// Whether the value has a non-zero fraction as entered, before the
    /// rounding to `f64` (an input like `1.00000000000000001` reads as 1.0):
    /// an integer tag refuses it (§4.2 `type_mismatch`).
    pub fractional: bool,
}

/// What resolution learned before it stopped, for the record of a refusal.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Known {
    pub equipment_code: Option<String>,
    pub tag: Option<String>,
    pub value: Option<WriteValue>,
}

/// The part of step 3 before the value (§4-3): the Project, the equipment,
/// the pressed placement, the slot and its `write`, and the slot's
/// `write.when`. What the write checks next (the condition, then the value)
/// starts from it.
#[derive(Clone, Debug)]
pub struct Target<'p> {
    doc: &'p Value,
    equipment: &'p Value,
    placement: &'p Value,
    slot: &'p Value,
    write: &'p Value,
    slot_type: SlotType,
    /// The slot's `write.when`, checked after step 2 and before the value
    /// (instrument-faceplate §2).
    pub condition: Option<Condition>,
}

/// Step 3: resolve the request against the applied Project (§4-3, §3).
/// Returns the §4 refusal code of the first check that fails; `known`
/// keeps what was resolved up to it. The write checks `write.when` between
/// [`resolve_target`] and [`resolve_value`]; this pure whole leaves it out.
pub fn resolve(
    applied: &AppliedProject<'_>,
    request: &OperationWriteRequest,
    known: &mut Known,
) -> Result<Resolved, &'static str> {
    let target = resolve_target(applied, request, known)?;
    resolve_value(&target, request, known)
}

/// The first part of step 3: everything up to the slot's `write`.
pub fn resolve_target<'p>(
    applied: &AppliedProject<'p>,
    request: &OperationWriteRequest,
    known: &mut Known,
) -> Result<Target<'p>, &'static str> {
    resolve_target_for(applied, request, None, known)
}

/// [`resolve_target`] for a pressed placement (`batch_row` is `None`) or
/// for the row `batch_row` of a screen table's batch (screen-write-entry
/// §6): the placement is then a table with `select` and `actions` whose row
/// shows the request's equipment.
pub(super) fn resolve_target_for<'p>(
    applied: &AppliedProject<'p>,
    request: &OperationWriteRequest,
    batch_row: Option<u64>,
    known: &mut Known,
) -> Result<Target<'p>, &'static str> {
    if request.project_id != applied.id || request.project_digest != applied.digest {
        return Err(reason::PROJECT_CHANGED);
    }
    let doc = applied.project.as_value();
    let equipment = items(&doc["equipment"])
        .find(|item| item["id"] == request.equipment_id.as_str())
        .ok_or(reason::UNKNOWN_EQUIPMENT)?;
    known.equipment_code = equipment["code"].as_str().map(str::to_owned);
    // The pressed placement must be on that screen and show this equipment
    // (a table: its pressed cell shows this equipment's slot).
    let placement = items(&doc["screens"])
        .find(|screen| screen["id"] == request.screen_id.as_str())
        .and_then(|screen| {
            items(&screen["objects"]).find(|object| object["id"] == request.object_id.as_str())
        })
        .filter(|object| match batch_row {
            None => placement_matches(object, request),
            Some(row) => {
                request.cell.is_none()
                    && object["shape"].get("select").is_some()
                    && table_row_equipment(object, row) == Some(request.equipment_id.as_str())
            }
        })
        .ok_or(reason::INVALID_REQUEST)?;
    let kind = items(&doc["equipmentTypes"])
        .find(|kind| kind["id"] == equipment["typeId"])
        .ok_or(reason::UNKNOWN_SLOT)?;
    let slot = items(&kind["slots"])
        .find(|slot| slot["name"] == request.slot_name.as_str())
        .ok_or(reason::UNKNOWN_SLOT)?;
    let slot_type = match slot["type"].as_str() {
        Some("bool") => SlotType::Bool,
        Some("number") => SlotType::Number,
        Some("state") => SlotType::State,
        _ => return Err(reason::UNKNOWN_SLOT),
    };
    let write = slot
        .get("write")
        .filter(|write| write.is_object())
        .ok_or(reason::NO_WRITE_DEF)?;
    Ok(Target {
        doc,
        equipment,
        placement,
        slot,
        write,
        slot_type,
        condition: condition_of(kind, equipment, slot),
    })
}

/// What a tag is placed with (#315 T1, equipment tag-out §6): the
/// equipment's code and the external names its writable slots resolve to
/// in the applied Project, as this terminal states them to the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagTargets {
    pub equipment_code: String,
    pub targets: Vec<String>,
}

/// Resolves a tag's equipment against the applied Project. Another Project
/// (id or digest) is `project_changed`, an equipment not in it
/// `unknown_equipment`. The targets are the bound external names of the
/// type's slots with a `write`, in slot order and without repeats; a slot
/// without a binding cannot be written and adds none. An equipment without
/// a code is named by its id.
pub fn tag_targets(
    applied: &AppliedProject<'_>,
    project_id: &str,
    project_digest: &str,
    equipment_id: &str,
) -> Result<TagTargets, &'static str> {
    if project_id != applied.id || project_digest != applied.digest {
        return Err(reason::PROJECT_CHANGED);
    }
    let doc = applied.project.as_value();
    let equipment = items(&doc["equipment"])
        .find(|item| item["id"] == equipment_id)
        .ok_or(reason::UNKNOWN_EQUIPMENT)?;
    let equipment_code = equipment["code"]
        .as_str()
        .filter(|code| !code.trim().is_empty())
        .unwrap_or(equipment_id)
        .to_owned();
    let kind = items(&doc["equipmentTypes"]).find(|kind| kind["id"] == equipment["typeId"]);
    let mut targets: Vec<String> = Vec::new();
    for slot in kind.into_iter().flat_map(|kind| items(&kind["slots"])) {
        if !slot.get("write").is_some_and(Value::is_object) {
            continue;
        }
        let target = items(&equipment["bindings"])
            .find(|binding| binding["slotName"] == slot["name"])
            .and_then(|binding| binding["externalName"].as_str())
            .filter(|name| !name.trim().is_empty());
        if let Some(target) = target {
            if !targets.iter().any(|t| t == target) {
                targets.push(target.to_owned());
            }
        }
    }
    Ok(TagTargets {
        equipment_code,
        targets,
    })
}

/// The rest of step 3: the button or the typed value, the slot's tag and
/// the value the confirmation showed.
pub fn resolve_value(
    target: &Target<'_>,
    request: &OperationWriteRequest,
    known: &mut Known,
) -> Result<Resolved, &'static str> {
    let Target {
        doc,
        equipment,
        placement,
        slot,
        write,
        slot_type,
        ..
    } = *target;
    let mut fractional = false;
    let value = match (request.button_index, request.input.as_deref()) {
        (Some(index), _) => {
            let button = usize::try_from(index)
                .ok()
                .and_then(|index| write["buttons"].as_array()?.get(index))
                .ok_or(reason::INVALID_BUTTON)?;
            button_value(slot_type, &button["value"]).ok_or(reason::INVALID_BUTTON)?
        }
        (None, Some(text)) => {
            let input = write
                .get("input")
                .filter(|input| slot_type == SlotType::Number && input.is_object())
                .ok_or(reason::INVALID_VALUE)?;
            let decimals = scale_decimals(slot).or_else(|| match request.cell {
                Some(cell) => cell_decimals(placement, cell),
                None => slot_decimals(doc, placement, &request.slot_name),
            });
            let value = parse_input(text, decimals)?;
            fractional = has_fraction(text);
            let (Some(min), Some(max)) = (input["min"].as_f64(), input["max"].as_f64()) else {
                return Err(reason::INVALID_VALUE);
            };
            if value < min || value > max {
                known.value = Some(WriteValue::Number(value));
                return Err(reason::OUT_OF_RANGE);
            }
            WriteValue::Number(value)
        }
        (None, None) => return Err(reason::INVALID_REQUEST),
    };
    if let WriteValue::Number(number) = value {
        fractional |= number.fract() != 0.0;
    }
    known.value = Some(value);
    let tag = items(&equipment["bindings"])
        .find(|binding| binding["slotName"] == request.slot_name.as_str())
        .and_then(|binding| binding["externalName"].as_str())
        .ok_or(reason::UNBOUND)?;
    known.tag = Some(tag.to_owned());
    if !matches_expected(value, &request.expected_value) {
        return Err(reason::PROJECT_CHANGED);
    }
    Ok(Resolved {
        equipment_code: known.equipment_code.clone().unwrap_or_default(),
        slot_type,
        tag: tag.to_owned(),
        value,
        fractional,
    })
}

pub(super) fn items(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

/// Whether the pressed placement shows the request's equipment (§4-3).
/// Without `cell` it is a Symbol placement linked to the equipment; with
/// `cell` it is a screen table whose cell has `press: "write"` and an
/// `equipmentSlot` of the request's equipment and slot (screen-write-entry
/// §5.3).
fn placement_matches(object: &Value, request: &OperationWriteRequest) -> bool {
    let Some(cell) = request.cell else {
        return object["shape"]["equipmentId"] == request.equipment_id.as_str();
    };
    table_cell(object, cell).is_some_and(|found| {
        let target = &found["equipmentSlot"];
        // Only a write entry (`press: "write"`), as on the screen: a
        // display-only cell of the same slot is not one (#472 review).
        found["press"] == "write"
            && target["equipmentId"] == request.equipment_id.as_str()
            && target["slotName"] == request.slot_name.as_str()
    })
}

/// The equipment of a screen table's row (screen-write-entry §6): the
/// equipment of its `equipmentSlot` cells (the Project check allows one per
/// row); `None` when the placement is not a table, the row is out of it or
/// it has no such cell (a row that cannot be selected).
pub(super) fn table_row_equipment(object: &Value, row: u64) -> Option<&str> {
    let shape = &object["shape"];
    if shape["type"] != "table" {
        return None;
    }
    shape["cells"]
        .as_array()?
        .get(usize::try_from(row).ok()?)?
        .as_array()?
        .iter()
        .find_map(|cell| cell["equipmentSlot"]["equipmentId"].as_str())
}

/// The cell of a screen table placement; `None` when it is not a table or
/// the cell is out of the table.
fn table_cell(object: &Value, cell: CellRef) -> Option<&Value> {
    let shape = &object["shape"];
    if shape["type"] != "table" {
        return None;
    }
    let row = usize::try_from(cell.row).ok()?;
    let column = usize::try_from(cell.column).ok()?;
    shape["cells"].as_array()?.get(row)?.as_array()?.get(column)
}

/// The input decimals of a table cell (#312 W3b): the cell's own
/// `format.decimals`, as the Symbol Texts' format is for a placement. The
/// TS `inputDecimals` matches it.
fn cell_decimals(placement: &Value, cell: CellRef) -> Option<u32> {
    table_cell(placement, cell)?["format"]["decimals"]
        .as_f64()
        .filter(|d| d.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(d))
        .map(|d| d as u32)
}

/// A button's value by the slot type (§3). The Project was checked when it
/// was applied, so a mismatch here means a value this host cannot send.
pub(super) fn button_value(slot_type: SlotType, value: &Value) -> Option<WriteValue> {
    match slot_type {
        SlotType::Bool => value.as_bool().map(WriteValue::Bool),
        SlotType::Number => value
            .as_f64()
            .filter(|n| n.is_finite())
            .map(WriteValue::Number),
        SlotType::State => value
            .as_f64()
            .filter(|n| n.fract() == 0.0 && (0.0..=f64::from(i32::MAX)).contains(n))
            .map(WriteValue::Number),
    }
}

/// `scale.decimals` of the equipment-type slot: when present it is the input
/// decimal limit and the placement's display formats are not consulted
/// (docs/design/runtime/instrument-faceplate.md). The TS `inputDecimals` matches it.
pub fn scale_decimals(slot: &Value) -> Option<u32> {
    slot["scale"]["decimals"]
        .as_f64()
        .filter(|d| d.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(d))
        .map(|d| d as u32)
}

/// The decimals of the slot's numeric format (§3, numeric format 1-B). A
/// slot has no format of its own: it is the `format.decimals` of the Texts
/// that show the slot (`slotBinding`) in the placement's shared Symbol. When
/// several show it, the largest is the limit (the operator can see that
/// many digits); none means the input digits are not limited.
pub fn slot_decimals(doc: &Value, placement: &Value, slot_name: &str) -> Option<u32> {
    let symbol_id = placement["shape"]["symbolId"].as_str()?;
    let symbol = items(&doc["symbols"]).find(|symbol| symbol["id"] == symbol_id)?;
    let mut decimals = None;
    collect_decimals(&symbol["objects"], slot_name, &mut decimals);
    decimals
}

fn collect_decimals(value: &Value, slot_name: &str, decimals: &mut Option<u32>) {
    match value {
        Value::Object(map) => {
            if map
                .get("slotBinding")
                .is_some_and(|binding| binding["slotName"] == slot_name)
            {
                if let Some(found) = map
                    .get("format")
                    .and_then(|format| format["decimals"].as_f64())
                    // `2.0` is a valid integer in the schema too.
                    .filter(|d| d.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(d))
                    .map(|d| d as u32)
                {
                    *decimals = Some(decimals.map_or(found, |d| d.max(found)));
                }
            }
            for child in map.values() {
                collect_decimals(child, slot_name, decimals);
            }
        }
        Value::Array(list) => {
            for child in list {
                collect_decimals(child, slot_name, decimals);
            }
        }
        _ => {}
    }
}

/// Read a typed input (§3): half-width decimal only — an optional `-`, the
/// integer digits, and an optional `.` with fraction digits. Full-width
/// digits, separators, exponents, `NaN` and `Infinity` are `invalid_value`,
/// and so are more fraction digits than `decimals` (never rounded). A
/// number too large for `f64` is `out_of_range`.
pub fn parse_input(text: &str, decimals: Option<u32>) -> Result<f64, &'static str> {
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let (integer, fraction) = match unsigned.split_once('.') {
        Some((integer, fraction)) => (integer, Some(fraction)),
        None => (unsigned, None),
    };
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    if !digits(integer) || fraction.is_some_and(|fraction| !digits(fraction)) {
        return Err(reason::INVALID_VALUE);
    }
    let places = fraction.map_or(0, str::len);
    if decimals.is_some_and(|limit| places > limit as usize) {
        return Err(reason::INVALID_VALUE);
    }
    let value: f64 = text.parse().map_err(|_| reason::INVALID_VALUE)?;
    if !value.is_finite() {
        return Err(reason::OUT_OF_RANGE);
    }
    Ok(value)
}

/// Whether a typed input (already checked by [`parse_input`]) has a
/// non-zero fraction digit.
fn has_fraction(text: &str) -> bool {
    text.split_once('.')
        .is_some_and(|(_, fraction)| fraction.bytes().any(|b| b != b'0'))
}

/// Whether the resolved value is the one the confirmation showed.
pub(super) fn matches_expected(value: WriteValue, expected: &Value) -> bool {
    match value {
        WriteValue::Bool(value) => expected.as_bool() == Some(value),
        WriteValue::Number(value) => expected.is_number() && expected.as_f64() == Some(value),
    }
}
