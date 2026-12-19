import {
  isAreaShape,
  type Project,
  type ProjectLocale,
  type ProjectTranslations,
  type ScreenObject,
} from "./project";
import type { SlotStateDisplay, SlotStateLabel } from "./equipment";
import type { EquipmentContext } from "./symbol-slots";

function displayState<T extends SlotStateDisplay>(
  display: T,
  locale: ProjectLocale,
): T {
  function translate<R extends SlotStateLabel>(row: R): R {
    const text = row.textTranslations?.[locale];
    return text ? { ...row, text } : row;
  }
  return {
    ...display,
    rows: display.rows.map(translate),
    otherwise: translate(display.otherwise),
  };
}

function displayObject(
  object: ScreenObject,
  locale: ProjectLocale,
): ScreenObject {
  if (!("width" in object)) return object;
  const shape = object.shape;
  if (shape.type === "text" && shape.stateDisplay)
    return {
      ...object,
      shape: {
        ...shape,
        stateDisplay: displayState(shape.stateDisplay, locale),
      },
    };
  if (isAreaShape(shape) && shape.label?.stateDisplay)
    return {
      ...object,
      shape: {
        ...shape,
        label: {
          ...shape.label,
          stateDisplay: displayState(shape.label.stateDisplay, locale),
        },
      },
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
      slots: type.slots.map((slot) =>
        slot.stateDisplay
          ? { ...slot, stateDisplay: displayState(slot.stateDisplay, locale) }
          : slot,
      ),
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
