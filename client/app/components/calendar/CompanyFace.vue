<template>
  <!-- A company's face where it stands beside words in a row: its picture drawn small where it keeps one, the
       organization's mark at the same size where it keeps none, and nothing where no company is named. -->
  <UAvatar v-if="face !== undefined" v-bind="face" :size="props.size" data-company-face />
  <UIcon v-else-if="mark !== undefined" :name="mark" class="shrink-0" :class="MARK_SIZE[props.size]" data-company-face-mark />
</template>

<script setup lang="ts">
import { computed } from "vue";

import type { CompanyLead } from "../../domain/company-face";

interface Props {
  /** What the company leads with, where a company is named; nothing is drawn where it is none. */
  lead: CompanyLead | undefined;
  /** The size the face stands at, as the layer's avatar sizes name it; the mark stands at the same size. */
  size?: "3xs" | "2xs" | "xs" | "sm";
}

const props = withDefaults(defineProps<Props>(), { size: "2xs" });

// The lead's own parts, read by what the company leads with: the face where it keeps a picture, the mark otherwise.
const face = computed(() => (props.lead !== undefined && "avatar" in props.lead ? props.lead.avatar : undefined));
const mark = computed(() => (props.lead !== undefined && "icon" in props.lead ? props.lead.icon : undefined));

// The mark's classes at each avatar size, so a row's face and its mark stand the same height.
const MARK_SIZE: Record<NonNullable<Props["size"]>, string> = {
  "3xs": "size-4",
  "2xs": "size-5",
  xs: "size-6",
  sm: "size-7"
};
</script>