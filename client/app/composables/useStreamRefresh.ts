import { onBeforeUnmount } from "vue";
import { useI18n } from "vue-i18n";
import { useIsland } from "bmo-ui/app/domain/island";

import { BOOKING_ICON } from "../domain/bookings";

import type { CalendarStreamEvent } from "../domain/stream";

/** A burst of changes the stream tells of is gathered before what is shown is read again. */
const GATHER_MS = 400;

// What both screens do with the stream: gather a burst into one read, and say a keeper's decision on one of
// the reader's bookings.
export function useStreamRefresh(refresh: () => void) {
  const { t } = useI18n();
  const island = useIsland(t);
  let gathering: ReturnType<typeof setTimeout> | null = null;

  function gatherRefresh(): void {
    if (gathering !== null) clearTimeout(gathering);

    gathering = setTimeout(() => {
      gathering = null;
      refresh();
    }, GATHER_MS);
  }

  function ringDecision(data: Extract<CalendarStreamEvent, { kind: "booking.decided" }>["data"]): void {
    const approved = data.state === "booked";

    island.say({
      key: `calendar-booking-${data.bookingId}`,
      tone: approved ? "success" : "warning",
      icon: BOOKING_ICON,
      title: t(approved ? "calendar.message.booking_approved" : "calendar.message.booking_refused"),
      description: data.title
    });
  }

  onBeforeUnmount(() => {
    if (gathering !== null) clearTimeout(gathering);
  });

  return { gatherRefresh, ringDecision };
}
