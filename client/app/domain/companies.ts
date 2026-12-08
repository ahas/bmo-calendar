import type { Company } from "../../shared/types";

// The companies the reader reads (`docs/api.md`, 「Companies」): those the account service's relations let it
// view, its own among them. Most read their own company alone; a reader given more chooses among them.

/** Whether the reader chooses a company: it reads more than one. */
export function choosesAmong(companies: readonly Company[]): boolean {
  return companies.length > 1;
}

/** The company first chosen: the reader's own, else the first listed; none where none is listed. */
export function firstCompany(companies: readonly Company[]): string | null {
  return (companies.find((company) => company.own) ?? companies[0])?.id ?? null;
}

/** The company the organization realm is read in: the one chosen, else the reader's own; none where the
 *  companies could not be read. */
export function currentCompany(companies: readonly Company[], chosen: string | null): Company | null {
  return companies.find((company) => company.id === chosen) ?? companies.find((company) => company.own) ?? null;
}

/**
 * Whether the reader books in the company read: only in the reader's own (`docs/api.md`, 「Resources and
 * bookings」), so not while the reader reads another. Where the companies could not be read and none
 * is chosen, the reads naming none are the reader's own company's, and the service refuses the rest.
 */
export function booksIn(companies: readonly Company[], chosen: string | null): boolean {
  const current = currentCompany(companies, chosen);

  return current ? current.own : chosen === null;
}

/**
 * Whether the reader writes in the organization realm of the company read (`docs/api.md`, 「Companies」), as
 * the relations grant it; nobody writes in the platform's own. Where the
 * companies could not be read and none is chosen, the reads naming none are the reader's own company's.
 */
export function writesIn(companies: readonly Company[], chosen: string | null): boolean {
  const current = currentCompany(companies, chosen);

  return current ? current.writes : chosen === null;
}

/** The company an address names in its `company` query, or none where it names none (`docs/design.md`, 「The
 *  console」). */
export function addressedCompany(query: Record<string, unknown>): string | null {
  const named = query.company;

  return typeof named === "string" && named !== "" ? named : null;
}

/** The query naming a company, empty where none is named, for an address kept on the same company. */
export function companyQuery(company: string | null): Record<string, string> {
  return company === null ? {} : { company };
}
