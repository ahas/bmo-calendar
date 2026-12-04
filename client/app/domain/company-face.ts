// What a company leads with where it is shown or chosen (`docs/design.md`, 「The console」): its picture as a
// face where it keeps one, at the address the road module answers for it, and the organization's mark at the
// same size where it keeps none.

import { REALM_ICON } from "./colors";

import type { AvatarProps } from "@nuxt/ui";

/** What a company leads with: its picture as a face, where it keeps one; its mark otherwise. */
export type CompanyLead = { avatar: AvatarProps } | { icon: string };

/** A company as the lead reads it: its name and its picture's address where it keeps one. */
export interface CompanyLeadSource {
  name: string;
  picture?: string | null;
}

/** What a company leads with: its picture as a face, at the address `at` makes of it, where it keeps one; the organization's mark otherwise. */
export function companyLead(company: CompanyLeadSource, at: (path: string) => string): CompanyLead {
  const picture = typeof company.picture === "string" && company.picture !== "" ? company.picture : null;

  if (picture !== null) return { avatar: { src: at(picture), alt: company.name } };

  return { icon: REALM_ICON.organization };
}