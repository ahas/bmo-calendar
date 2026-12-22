import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import { useIsland } from "bmo-ui/app/domain/island";
import { relayAddress } from "bmo-ui/app/domain/relay";

import { choosesAmong, booksIn, currentCompany, firstCompany, writesIn } from "../domain/companies";
import { companyLead } from "../domain/company-face";
import { createAppComposable } from "./shared";
import { SERVICE, useCalendarApi } from "./useCalendarApi";

import type { CompanyLead } from "../domain/company-face";
import type { Company } from "../../shared/types";

// The reader's choice of company (`docs/design.md`, 「The console」): the company the screen's address names,
// among the companies the reader reads, read once for both of the bundle's screens while the console stands;
// an address naming none, or one the reader does not read, reads its own. A reader of one company is offered
// no choice and sends none, whatever the address names. Whether the reader writes in its
// organization realm, makes, changes and retires resources, and books, is the company read's.

const _useCompanies = () => {
  const { t } = useI18n();
  const island = useIsland(t);
  const { api, company } = useCalendarApi();

  const companies = ref<Company[]>([]);
  const companiesRead = ref(false);
  // How many times the company read has changed from one the reads already stood on; what holds rows of the
  // organization realm reads them again on each.
  const switches = ref(0);
  // The company the screen's address names, none where it names none.
  const asked = ref<string | null>(null);

  const chooses = computed(() => choosesAmong(companies.value));
  /** The company the organization realm is read in: the one chosen, else the reader's own. */
  const current = computed(() => currentCompany(companies.value, company.value));
  /** Whether the reader makes, changes and retires the current company's resources. */
  const manages = computed(() => current.value?.manages ?? false);
  /** Whether the reader books in the current company (`booksIn`). */
  const books = computed(() => booksIn(companies.value, company.value));
  /** Whether the reader writes in the current company's organization realm (`writesIn`). */
  const writes = computed(() => writesIn(companies.value, company.value));

  // The first choice, the reader's own company, is what a read naming none already read: no change.
  function setCompany(next: string | null): void {
    if (next === company.value) return;

    const quiet = company.value === null && companies.value.find((one) => one.own)?.id === next;

    company.value = next;

    if (!quiet) switches.value += 1;
  }

  // The company read as the address asks: before the companies are read, the one it names, which the read
  // then settles; once they are, the one it names where a reader who chooses reads it, else its own, and none
  // for anyone else, a list that did not answer among them, as a read naming none reads.
  function settle(): void {
    if (!companiesRead.value) setCompany(asked.value);
    else if (!choosesAmong(companies.value)) setCompany(null);
    else setCompany(companies.value.some((one) => one.id === asked.value) ? asked.value : firstCompany(companies.value));
  }

  let reading: Promise<void> | null = null;

  async function read(): Promise<void> {
    try {
      companies.value = await api.companies();
    } catch {
      // A list that did not answer leaves the reader on its own company (`settle`), and says so.
      island.say({ key: "calendar-companies", tone: "error", title: t("calendar.error.companies_failed") });
    } finally {
      companiesRead.value = true;
      reading = null;
      settle();
    }
  }

  /** The companies read, once for the console's stay. */
  function loadCompanies(): Promise<void> {
    if (reading) return reading;
    if (companiesRead.value) return Promise.resolve();

    reading = read();

    return reading;
  }

  /** The company the screen's address names, which the company read follows. */
  function followAddress(id: string | null): void {
    asked.value = id;
    settle();
  }

  /** What a company's row leads with: its picture where it keeps one, the organization's mark where it keeps none. */
  function leadOf(id: string): CompanyLead | undefined {
    const one = companies.value.find((each) => each.id === id);

    return one === undefined ? undefined : companyLead(one, (path) => relayAddress(SERVICE, path));
  }

  return { leadOf, companies, companiesRead, chooses, company, current, manages, books, writes, switches, loadCompanies, followAddress };
};

export const useCompanies = createAppComposable(_useCompanies);
