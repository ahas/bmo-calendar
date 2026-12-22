<template>
  <!-- A company's face where it stands beside words in a row: its picture drawn small where it keeps one, the
       organization's mark at the same size where it keeps none, and nothing where no company is named. -->
  <UAvatar v-if="face !== undefined" v-bind="face" size="3xs" data-company-face />
  <UIcon v-else-if="mark !== undefined" :name="mark" class="size-4 shrink-0" data-company-face-mark />
</template>

<script setup lang="ts">
import { computed } from "vue";

import type { CompanyLead } from "../../domain/company-face";

interface Props {
  /** What the company leads with, where a company is named; nothing is drawn where it is none. */
  lead: CompanyLead | undefined;
}

const props = defineProps<Props>();

// The lead's own parts, read by what the company leads with: the face where it keeps a picture, the mark otherwise.
const face = computed(() => (props.lead !== undefined && "avatar" in props.lead ? props.lead.avatar : undefined));
const mark = computed(() => (props.lead !== undefined && "icon" in props.lead ? props.lead.icon : undefined));
</script>