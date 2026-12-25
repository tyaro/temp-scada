import {
  isAreaShape,
  type Project,
  type ProjectLocale,
  type ProjectTranslations,
  type ScreenObject,
} from "./project";
import type { EquipmentSlot, SlotStateLabel } from "./equipment";
import type { EquipmentContext } from "./symbol-slots";

function translatedRow<R extends SlotStateLabel>(
  row: R,
  locale: ProjectLocale,
): R {
  const text = row.textTranslations?.[locale];
  return text ? { ...row, text } : row;
}

function displayWords<
  T extends Pick<EquipmentSlot, "stateDisplay" | "boolDisplay">,
>(owner: T, locale: ProjectLocale): T {
  const state = owner.stateDisplay;
  if (state)
    return {
      ...owner,
      stateDisplay: {
        ...state,
        rows: state.rows.map((row) => translatedRow(row, locale)),
        otherwise: translatedRow(state.otherwise, locale),
      },
    };
  const bool = owner.boolDisplay;
  if (bool)
    return {
      ...owner,
      boolDisplay: {
        ...bool,
        true: translatedRow(bool.true, locale),
        false: translatedRow(bool.false, locale),
      },
    };
  return owner;
}

function displayObject(
  object: ScreenObject,
  locale: ProjectLocale,
): ScreenObject {
  if (!("width" in object)) return object;
  const shape = object.shape;
  // 配置ごとの文言（#345）。訳の無い値は原文のまま（定義の訳へは戻らない）。
  if (shape.type === "symbol" && shape.textValues)
    return {
      ...object,
      shape: {
        ...shape,
        textValues: Object.fromEntries(
          Object.entries(shape.textValues).map(([id, value]) => [
            id,
            { ...value, text: value.textTranslations?.[locale] ?? value.text },
          ]),
        ),
      },
    };
  if (shape.type === "eventList") {
    const text = shape.title?.textTranslations?.[locale];
    return text
      ? { ...object, shape: { ...shape, title: { ...shape.title, text } } }
      : object;
  }
  if (shape.type === "table")
    return {
      ...object,
      shape: {
        ...shape,
        cells: shape.cells.map((row) =>
          row.map((cell) => displayWords(cell, locale)),
        ),
      },
    };
  if (shape.type === "text" && (shape.stateDisplay || shape.boolDisplay))
    return { ...object, shape: displayWords(shape, locale) };
  if (
    isAreaShape(shape) &&
    shape.label &&
    (shape.label.stateDisplay || shape.label.boolDisplay)
  )
    return {
      ...object,
      shape: { ...shape, label: displayWords(shape.label, locale) },
    };
  if (
    shape.type === "text" &&
    !shape.binding &&
    !shape.slotBinding &&
    !shape.equipmentProperty
  ) {
    const text = shape.textTranslations?.[locale];
    if (text) return { ...object, shape: { ...shape, text } } as ScreenObject;
  }
  if (isAreaShape(shape) && shape.label && !shape.label.binding) {
    const text = shape.label.textTranslations?.[locale];
    if (text)
      return {
        ...object,
        shape: { ...shape, label: { ...shape.label, text } },
      } as ScreenObject;
  }
  return object;
}

function names<
  T extends { name: string; nameTranslations?: ProjectTranslations },
>(items: T[] | undefined, locale: ProjectLocale) {
  return items?.map((item) => {
    const name = item.nameTranslations?.[locale];
    return name ? { ...item, name } : item;
  });
}

export function displayEquipment(
  context: EquipmentContext,
  locale: ProjectLocale,
): EquipmentContext {
  return {
    ...context,
    equipment: names(context.equipment, locale),
    equipmentTypes: names(context.equipmentTypes, locale)?.map((type) => ({
      ...type,
      slots: type.slots.map((slot) => displayWords(slot, locale)),
    })),
  };
}

/** Render-only view. Keep service commands, file contents and signal bindings tied to the source Project. */
export function displayProject(
  project: Project,
  locale: ProjectLocale,
): Project {
  if (
    !project.localization?.locales.includes(locale) ||
    locale === project.localization.defaultLocale
  )
    return project;
  const owner = <T extends { objects: ScreenObject[] }>(item: T) => ({
    ...item,
    objects: item.objects.map((object) => displayObject(object, locale)),
  });
  return {
    ...project,
    ...displayEquipment(
      { equipment: project.equipment, equipmentTypes: project.equipmentTypes },
      locale,
    ),
    screens: project.screens.map(owner),
    symbols: project.symbols.map(owner),
  };
}
