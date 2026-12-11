import { inject } from "vue";
import { useI18n } from "vue-i18n";
import { useIsland } from "bmo-ui/app/domain/island";

import { createPeople } from "../domain/people";
import { createAppComposable } from "./shared";

import type { ConsolePeople } from "../domain/people";

// The console's people directory as the screens read it (`domain/people.ts`).

/** The key the console offers its people directory under. */
export const PEOPLE_KEY = "bmo-console-people";

export type { ConsolePerson, ConsolePeople } from "../domain/people";

const _usePeople = () => {
  const { t } = useI18n();
  const island = useIsland(t);
  const directory = inject<ConsolePeople | null>(PEOPLE_KEY, null);

  return createPeople(directory, {
    unknown: (key) => t("calendar.label.unknown_person", { key }),
    failed: (words) => island.say({ key: words, tone: "error", title: t(words) })
  });
};

export const usePeople = createAppComposable(_usePeople);
